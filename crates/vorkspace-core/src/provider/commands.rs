//! Provider-owned commands. Local composer commands never become ordinary prompts.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NativeCommand {
    pub name: String,
    pub description: String,
    pub invocation: String,
    pub source: Kind,
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill_path: Option<String>,
    pub aliases: Vec<String>,
    pub input_hint: Option<String>,
    pub subcommands: Vec<NativeSubcommand>,
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NativeSubcommand {
    pub name: String,
    pub description: Option<String>,
    pub usage: Option<String>,
}

pub fn native_invocation(kind: Kind, name: &str) -> String {
    if matches!(name, "plan" | "compact") {
        format!("{}:{name}", kind.id())
    } else {
        name.into()
    }
}

pub fn native_prompt(kind: Kind, text: &str) -> String {
    let leading = text.len() - text.trim_start().len();
    let body = &text[leading..];
    let end = body.find(char::is_whitespace).unwrap_or(body.len());
    let prefix = format!("/{}:", kind.id());
    if let Some(name) = body[..end]
        .strip_prefix(prefix.as_str())
        .filter(|name| matches!(*name, "plan" | "compact"))
    {
        return format!("{}/{}{}", &text[..leading], name, &body[end..]);
    }
    text.into()
}

/// A leading slash must survive context assembly and attachment handling.
/// A path such as /tmp/file is still ordinary message text in Claude.
pub fn is_native_command(kind: Kind, text: &str) -> bool {
    let Some(body) = text.trim_start().strip_prefix('/') else {
        return false;
    };
    match kind {
        Kind::Omp => true,
        Kind::Claude => {
            let name = body.split(char::is_whitespace).next().unwrap_or_default();
            !name.is_empty()
                && !name.contains('\\')
                && (!name.contains('/') || crate::composer::namespaced_command(name))
        }
        _ => false,
    }
}

/// Claude and omp own slash arguments, including @file-like text. Prepending mention
/// context would turn a command into normal text.
pub fn prepare_prompt(
    kind: Kind,
    text: &str,
    cwd: &str,
    attachments: &[PathBuf],
) -> Result<String, String> {
    let text = native_prompt(kind, text);
    if is_native_command(kind, &text) {
        crate::composer::validate_attachments(attachments)?;
        return Ok(if kind == Kind::Claude {
            text.trim_start().to_owned()
        } else {
            text
        });
    }
    crate::composer::prepare_prompt(&text, cwd, attachments)
}

pub(super) fn parse_commands(kind: Kind, rows: &Value) -> Vec<NativeCommand> {
    let mut seen = std::collections::HashSet::new();
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let claude = kind == Kind::Claude;
            let name = row
                .as_str()
                .or_else(|| row["name"].as_str())?
                .trim_start_matches('/');
            if name.is_empty()
                || name
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
                || (name.contains('/') && !(claude && crate::composer::namespaced_command(name)))
                || !seen.insert(name.to_owned())
            {
                return None;
            }
            Some(NativeCommand {
                name: name.into(),
                description: row["menuDescription"]
                    .as_str()
                    .filter(|s| claude && !s.is_empty())
                    .or_else(|| row["description"].as_str())
                    .unwrap_or("")
                    .into(),
                invocation: native_invocation(kind, name),
                source: kind,
                origin: row["source"]
                    .as_str()
                    .or_else(|| (claude && row["builtin"] == true).then_some("builtin"))
                    .map(str::to_owned),
                skill_path: None,
                aliases: row["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|alias| {
                        !alias.is_empty()
                            && !alias
                                .chars()
                                .any(|c| c.is_whitespace() || matches!(c, '/' | '\\'))
                    })
                    .map(str::to_owned)
                    .collect(),
                input_hint: row["input"]["hint"]
                    .as_str()
                    .or_else(|| {
                        row["argumentHint"]
                            .as_str()
                            .filter(|s| claude && !s.is_empty())
                    })
                    .map(str::to_owned),
                subcommands: row["subcommands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|subcommand| {
                        let name = subcommand["name"]
                            .as_str()
                            .filter(|name| !name.is_empty())?;
                        Some(NativeSubcommand {
                            name: name.into(),
                            description: subcommand["description"].as_str().map(str::to_owned),
                            usage: subcommand["usage"].as_str().map(str::to_owned),
                        })
                    })
                    .collect(),
            })
        })
        .collect()
}

pub fn supports_compact(kind: Kind) -> bool {
    matches!(kind, Kind::Codex | Kind::Claude | Kind::Omp)
}

/// Compaction owns the provider transport, but creates no user or assistant turn.
pub fn compact(
    mut request: Request,
    cancel: Arc<AtomicBool>,
    emit: impl FnMut(SessionStep<'_>) -> Result<(), String>,
) -> Result<(), String> {
    if !supports_compact(request.kind) {
        return Err(format!(
            "Context compaction is not supported by the native {} transport.",
            request.kind.label()
        ));
    }
    if request.provider_id.is_none() {
        return Err("Send a message before compacting this chat.".into());
    }
    request.prompt = "/compact".into();
    request.settings.attachments.clear();
    runner::drive(request, cancel, None, Operation::Compact, emit).map(|_| ())
}

/// Isolated command discovery never submits an empty prompt or resumes a session.
pub fn discover_commands(
    mut request: Request,
    cancel: Arc<AtomicBool>,
) -> Result<Vec<NativeCommand>, String> {
    if !request.kind.is_supported() {
        return Ok(Vec::new());
    }
    if request.kind == Kind::Claude {
        request.settings = Settings {
            // Match the actual Bot's --add-dir list. Discovery still gets no
            // bridge credentials, prior messages, hooks or session binding.
            bot: request.settings.bot.take(),
            filesystem_roots: request.settings.filesystem_roots.take(),
            access: AccessMode::ReadOnly,
            disable_claude_hooks: true,
            ..Default::default()
        };
        request.model = None;
    }
    request.provider_id = None;
    request.prompt.clear();
    request.settings.attachments.clear();
    request.settings.codex_skills.clear();
    let mut commands = Vec::new();
    run_operation(
        request,
        cancel.clone(),
        None,
        Operation::Commands,
        |events| {
            for event in events {
                if let Event::Commands(discovered) = event {
                    commands = discovered;
                }
            }
            Ok(())
        },
    )?;
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped".into());
    }
    Ok(commands)
}

impl Protocol {
    pub(super) fn command_updates(&self, v: &Value) -> Option<Vec<NativeCommand>> {
        match self.request.kind {
            Kind::Claude => self.claude_session_commands(v),
            Kind::Omp if v["type"] == "available_commands_update" => {
                Some(parse_commands(Kind::Omp, v.get("commands")?))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_escape_only_rewrites_reserved_leading_commands() {
        assert_eq!(
            native_prompt(Kind::Omp, " /omp:compact tail"),
            " /compact tail"
        );
        assert_eq!(
            native_prompt(Kind::Omp, "/omp:custom tail"),
            "/omp:custom tail"
        );
    }
    #[test]
    fn catalogs_validate_deduplicate_and_preserve_provider_ownership() {
        let commands = parse_commands(
            Kind::Omp,
            &json!([{"name":"compact"},{"name":"compact"},{"name":"bad/name"},{"name":"custom","description":"Run custom","source":"builtin","aliases":["c","bad/name"],"input":{"hint":"<target>"},"subcommands":[{"name":"list","usage":"list [filter]"}]}]),
        );
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].invocation, "omp:compact");
        assert_eq!(commands[1].description, "Run custom");
        assert_eq!(commands[1].aliases, vec!["c"]);
        assert_eq!(commands[1].input_hint.as_deref(), Some("<target>"));
        assert_eq!(
            commands[1].subcommands[0].usage.as_deref(),
            Some("list [filter]")
        );
    }
    #[test]
    fn raw_provider_commands_preserve_their_arguments_without_local_expansion() {
        assert!(is_native_command(Kind::Claude, "  /plugin:review @path"));
        assert!(!is_native_command(Kind::Claude, "/tmp/file @path"));
        assert!(is_native_command(Kind::Claude, "/apps/web:review @path"));
        assert!(!is_native_command(Kind::Claude, "/../project:review @path"));
        let namespaced = parse_commands(
            Kind::Claude,
            &json!(["apps/web:review", "../project:review", "/bad/name"]),
        );
        assert_eq!(namespaced.len(), 1);
        assert_eq!(namespaced[0].invocation, "apps/web:review");
        assert!(!is_native_command(Kind::Claude, "/"));
        assert!(!is_native_command(Kind::Codex, "/help"));
        assert_eq!(
            prepare_prompt(Kind::Claude, " /claude:plan  @foo", "", &[]).unwrap(),
            "/plan  @foo"
        );
        assert_eq!(
            prepare_prompt(
                Kind::Omp,
                "/omp:plan @missing-file",
                "/missing-project",
                &[]
            )
            .unwrap(),
            "/plan @missing-file"
        );
    }
    #[test]
    fn omp_command_probe_never_starts_or_resumes_a_user_prompt() {
        let kind = Kind::Omp;
        let mut protocol = Protocol::new(Request {
            kind,
            binary: "unused".into(),
            cwd: "/tmp".into(),
            prompt: String::new(),
            provider_id: None,
            model: None,
            settings: Settings::default(),
        });
        protocol.command_probe = true;
        let mut output = Vec::new();
        protocol.omp_start(&mut output).unwrap();
        let wire = String::from_utf8(output).unwrap();
        assert!(wire.contains("get_available_commands"));
        assert!(!wire.contains("native-state"));
        assert!(!wire.contains("native-prompt"));
        let events = protocol.frame(json!({"id":"native-commands","type":"response","success":true,"data":{"commands":[]}}), &mut Vec::new()).unwrap();
        assert_eq!(events, vec![Event::Commands(Vec::new())]);
        assert!(protocol.done);
    }
    #[test]
    fn omp_compaction_is_an_rpc_and_its_acknowledgement_reports_context() {
        let kind = Kind::Omp;
        let mut protocol = Protocol::new(Request {
            kind,
            binary: "unused".into(),
            cwd: "/tmp".into(),
            prompt: "/compact".into(),
            provider_id: Some("session".into()),
            model: None,
            settings: Settings::default(),
        });
        protocol.compact = true;
        let mut output = Vec::new();
        protocol
            .frame(
                json!({"type":"response","id":"native-state","success":true,"data":{"sessionId":"session"}}),
                &mut output,
            )
            .unwrap();
        protocol
            .frame(
                json!({"type":"response","id":"native-fast","success":true}),
                &mut output,
            )
            .unwrap();
        let wire = String::from_utf8(output).unwrap();
        assert!(wire.contains("native-compact"));
        assert!(!wire.contains("native-prompt"));
        let mut output = Vec::new();
        let compacted = protocol.frame(json!({"type":"response","id":"native-compact","success":true,"data":{"summary":"Brief", "firstKeptEntryId":"item", "tokensBefore":400}}), &mut output).unwrap();
        assert!(compacted.is_empty());
        assert!(!protocol.done);
        assert!(String::from_utf8(output)
            .unwrap()
            .contains("get_session_stats"));
        let events = protocol.frame(json!({"type":"response","id":"native-stats","success":true,"data":{"contextUsage":{"tokens":42}}}), &mut Vec::new()).unwrap();
        assert!(events.contains(&Event::Context {
            breakdown: None,
            used: Some(42),
            window: None
        }));
        assert!(events.contains(&Event::Done));
        assert!(protocol.done);
    }
    #[test]
    fn codex_compaction_resumes_without_starting_a_prompt_turn() {
        let mut protocol = Protocol::new(Request {
            kind: Kind::Codex,
            binary: "unused".into(),
            cwd: "/tmp".into(),
            prompt: "/compact".into(),
            provider_id: Some("thread".into()),
            model: None,
            settings: Settings::default(),
        });
        protocol.compact = true;
        let mut output = Vec::new();
        protocol
            .frame(
                json!({"id":2,"result":{"thread":{"id":"thread"}}}),
                &mut output,
            )
            .unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(output.contains("thread/compact/start"));
        assert!(!output.contains("turn/start"));
    }
}
