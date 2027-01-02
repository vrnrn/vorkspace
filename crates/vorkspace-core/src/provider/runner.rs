//! Provider process admission, control, batching, and settlement.
use super::*;
use std::collections::HashSet;

#[path = "filesystem.rs"]
mod filesystem;

const BATCH_BYTES: usize = 64 * 1024;

/// A tool's output changes in place between publications. Record its first
/// position in the batch, then materialize the latest snapshot once.
#[derive(Default)]
struct Batch {
    events: Vec<Event>,
    updates: Vec<(usize, String)>,
    queued: HashSet<String>,
    bytes: usize,
}

impl Batch {
    fn push(&mut self, event: Event) {
        self.bytes = self.bytes.saturating_add(match &event {
            Event::Text(text) | Event::Reasoning(text) | Event::Status(text) => text.len(),
            Event::Tool(tool) => tool.input.len() + tool.output.len(),
            Event::Approval(approval) => approval.detail.len(),
            Event::Question(question) => question.items.iter().map(|q| q.prompt.len()).sum(),
            _ => 64,
        });
        // Output updates have a position even before take() builds their
        // events. Never merge text across an intervening tool update.
        let adjacent = self
            .updates
            .last()
            .is_none_or(|(at, _)| *at < self.events.len());
        match (self.events.last_mut(), &event) {
            // A run of text often stays a single event until publication.
            (None, Event::Text(_) | Event::Reasoning(_)) => self.events = vec![event],
            (Some(Event::Text(before)), Event::Text(text))
            | (Some(Event::Reasoning(before)), Event::Reasoning(text))
                if adjacent =>
            {
                before.push_str(text);
            }
            _ => self.events.push(event),
        }
    }

    fn extend(&mut self, events: impl IntoIterator<Item = Event>) {
        for event in events {
            self.push(event);
        }
    }

    fn tool_output(&mut self, id: String, bytes: usize) {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.updates.last().is_some_and(|(_, last)| last == &id) {
            return;
        }
        if self.queued.insert(id.clone()) {
            self.updates.push((self.events.len(), id));
        }
    }

    fn is_empty(&self) -> bool {
        self.events.is_empty() && self.updates.is_empty()
    }

    fn take(&mut self, protocol: &Protocol) -> Vec<Event> {
        self.bytes = 0;
        self.queued.clear();
        let events = std::mem::take(&mut self.events);
        if self.updates.is_empty() {
            return events;
        }
        let mut result = Vec::with_capacity(events.len() + self.updates.len());
        let mut events = events.into_iter();
        let mut consumed = 0;
        for (at, id) in self.updates.drain(..) {
            result.extend(events.by_ref().take(at - consumed));
            consumed = at;
            if let Some(tool) = protocol.tool_snapshot(&id) {
                result.push(Event::Tool(Box::new(tool)));
            }
        }
        result.extend(events);
        result
    }
}

/// Stream at bounded memory cost. `emit` implements backpressure and must observe
/// cancellation while waiting for the viewport. Errors are returned after reaping.
pub fn run(
    request: Request,
    cancel: Arc<AtomicBool>,
    emit: impl FnMut(Vec<Event>) -> Result<(), String>,
) -> Result<(), String> {
    run_with_controls(request, cancel, None, emit)
}
pub fn run_with_controls(
    request: Request,
    cancel: Arc<AtomicBool>,
    controls: Option<mpsc::Receiver<Control>>,
    emit: impl FnMut(Vec<Event>) -> Result<(), String>,
) -> Result<(), String> {
    run_operation(request, cancel, controls, Operation::Turn, emit).map(|_| ())
}

pub(crate) fn catalog_for(kind: Kind) -> Result<Value, String> {
    let binary = resolve(kind).ok_or_else(|| {
        format!(
            "{} CLI not installed. Sign in with {}.",
            kind.label(),
            kind.login_hint()
        )
    })?;
    let cwd = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or(std::env::current_dir().map_err(|e| e.to_string())?);
    run_operation(
        Request {
            kind,
            binary,
            cwd,
            prompt: String::new(),
            provider_id: None,
            model: None,
            settings: Settings {
                access: AccessMode::ReadOnly,
                ..Default::default()
            },
        },
        Arc::new(AtomicBool::new(false)),
        None,
        Operation::Catalog,
        |_| Ok(()),
    )?
    .ok_or_else(|| format!("{} returned no model catalog", kind.label()))
}

pub(super) enum Operation {
    Turn,
    Catalog,
    Compact,
    Commands,
}

/// A claim precedes the first byte. Written means the CLI may have seen
/// input. Only its acknowledgement admits a prompt to the conversation.
pub enum SessionStep<'a> {
    Claim,
    Written,
    Rejected,
    MissingSession,
    Prompt(&'a Settings, Option<&'a str>),
    Input(&'a crate::agent::LiveInput),
    /// Observe timing before the display batch can combine both ends of a
    /// fast edit. Consumers must not do file IO in this callback.
    HabitTool(&'a ToolCall, &'a std::path::Path, Option<u64>),
    /// A hint for the next draft, separate from the completed reply.
    PromptSuggestion(String),
    Events(Vec<Event>),
}

pub fn run_session(
    request: Request,
    cancel: Arc<AtomicBool>,
    controls: mpsc::Receiver<Control>,
    emit: impl FnMut(SessionStep<'_>) -> Result<(), String>,
) -> Result<(), String> {
    drive(request, cancel, Some(controls), Operation::Turn, emit).map(|_| ())
}

pub(super) fn run_operation(
    request: Request,
    cancel: Arc<AtomicBool>,
    controls: Option<mpsc::Receiver<Control>>,
    operation: Operation,
    mut emit: impl FnMut(Vec<Event>) -> Result<(), String>,
) -> Result<Option<Value>, String> {
    drive(request, cancel, controls, operation, |step| match step {
        SessionStep::Events(events) => emit(events),
        _ => Ok(()),
    })
}
pub(super) fn drive(
    mut request: Request,
    cancel: Arc<AtomicBool>,
    controls: Option<mpsc::Receiver<Control>>,
    operation: Operation,
    mut emit: impl FnMut(SessionStep<'_>) -> Result<(), String>,
) -> Result<Option<Value>, String> {
    let probe = matches!(operation, Operation::Catalog);
    let compact = matches!(operation, Operation::Compact);
    let command_probe = matches!(operation, Operation::Commands);
    if !request.kind.is_supported() {
        return Err("Unknown provider.".into());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    if request.kind == Kind::Codex {
        if let Some(bot) = &request.settings.bot {
            request.cwd = crate::bot::home::codex_cwd(&bot.root, &bot.id, &request.cwd)?;
        }
    }
    if compact {
        for key in crate::shell_env::OPERATOR_ENV {
            request.settings.environment.remove(key);
        }
    }
    let claude_resume_id = if request.kind == Kind::Claude {
        request.provider_id.clone()
    } else {
        None
    };
    let claude_new_session =
        (request.kind == Kind::Claude && !command_probe && claude_resume_id.is_none())
            .then(lifecycle::claude_session_id);
    let scratch = request
        .settings
        .filesystem_roots
        .as_ref()
        .map(|_| tempfile::Builder::new().prefix("vorkspace-cli-").tempdir())
        .transpose()
        .map_err(|e| format!("Cannot create temporary files for this session: {e}"))?;
    let mut command = provider_command(
        &request,
        claude_new_session.as_deref(),
        probe,
        command_probe,
        scratch.as_ref().map(|dir| dir.path()),
    )?;
    let suggest = request.kind == Kind::Claude
        && matches!(operation, Operation::Turn)
        && !request.settings.internal_message
        && request.settings.habit_run_id.is_none()
        && !request.settings.plan;
    if suggest {
        command.args(["--print", "--prompt-suggestions"]);
    }
    // Keep the private file alive through startup, including a delayed resume.
    // Bot instructions never enter argv, the slash arguments or saved settings.
    let notice = (request.kind == Kind::Claude && filesystem::external(&request))
        .then_some(filesystem::NOTICE);
    let _context = if let Some(mut context) = request
        .settings
        .claude_command_context
        .take()
        .filter(|_| request.kind == Kind::Claude && matches!(operation, Operation::Turn))
    {
        if let Some(notice) = notice {
            context.push_str("\n\n");
            context.push_str(notice);
        }
        let mut file = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
        file.write_all(context.as_bytes())
            .map_err(|e| e.to_string())?;
        command
            .arg("--append-system-prompt-file")
            .arg(file.path())
            .args(["--system-prompt-snapshot", "off"]);
        Some(file)
    } else {
        // The CLI takes either a file or text, never both.
        if let Some(notice) = notice.filter(|_| !probe && !command_probe) {
            command.args(["--append-system-prompt", notice]);
        }
        None
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("Stopped".into());
    }
    let mut wire = transport::Wire::spawn(&mut command, &request)?;
    let mut protocol = Protocol::new(request);
    let mut pending = Batch::default();
    if let Some(id) = claude_new_session {
        protocol.request.provider_id = Some(id.clone());
        pending.push(Event::SessionId(id));
    }
    wire.stdin.cancel = Some(cancel.clone());
    protocol.probe = probe;
    protocol.compact = compact;
    protocol.command_probe = command_probe;
    let mut operation = RunningOperation {
        wire: &mut wire,
        pending: &mut pending,
        cancel: &cancel,
        controls: &controls,
        emit: &mut emit,
        claude_resume_id: claude_resume_id.as_deref(),
    };
    let result = operation
        .startup(&mut protocol)
        .and_then(|()| operation.run(&mut protocol));
    let result = operation.finish(&mut protocol, result);
    if result.is_ok() && !probe && !command_probe {
        match protocol.request.kind {
            Kind::Omp => wire.finish_omp()?,
            Kind::Claude => {
                // Claude can send its suggestion while flushing usage on exit.
                // Never extend the existing flush deadline for an optional hint.
                wire.close_input(Duration::from_secs(2), |line| {
                    if suggest && line.len() <= 16 * 1024 {
                        if let Ok(value) = serde_json::from_slice(line) {
                            protocol.observe_claude_suggestion(&value);
                        }
                    }
                });
                if let Some(text) = protocol
                    .claude_suggestion
                    .filter(|_| suggest && !cancel.load(Ordering::Acquire))
                {
                    let _ = emit(SessionStep::PromptSuggestion(text));
                }
            }
            _ => {}
        }
    }
    result
}

fn provider_command(
    request: &Request,
    session: Option<&str>,
    probe: bool,
    command_probe: bool,
    scratch: Option<&std::path::Path>,
) -> Result<Command, String> {
    if std::env::var_os("VORKSPACE_NATIVE_TRACE").is_some() {
        unsafe {
            let mut signals = std::mem::zeroed();
            libc::pthread_sigmask(libc::SIG_SETMASK, std::ptr::null(), &mut signals);
            eprintln!(
                "provider-launch sigchld_blocked={}",
                libc::sigismember(&signals, libc::SIGCHLD)
            );
        }
    }

    let mut command = filesystem::command(request, scratch)?;
    if request.kind == Kind::Claude {
        crate::shell_env::apply_claude_env(&mut command);
    }
    request.apply_environment(&mut command, !probe && !command_probe);
    match request.kind {
        Kind::Codex => {
            command.arg("app-server");
            crate::visual_bridge::configure_codex(&mut command, &request.settings.environment);
        }
        Kind::Claude => {
            claude_arguments(&mut command, request);
            claude_settings(&mut command, request, session);
            if command_probe {
                // Collect local commands without connecting external servers or saving history.
                command
                    .args(["--no-session-persistence", "--strict-mcp-config"])
                    .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
            }
        }
        Kind::Omp => {
            omp::configure(&mut command, request, probe || command_probe);
        }
        _ => return Err("Unknown provider.".into()),
    }
    command
        .current_dir(&request.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::isolate(&mut command);

    Ok(command)
}

fn claude_arguments(command: &mut Command, request: &Request) {
    command.args([
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--include-partial-messages",
        "--replay-user-messages",
        "--permission-prompt-tool",
        "stdio",
    ]);
    // Claude Code offers its to-do list to other apps only on request.
    let settings = &request.settings;
    command.env("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1");
    let mode = if settings.plan {
        "plan"
    } else {
        settings.access.claude()
    };
    command.args(["--permission-mode", mode]);
    if settings.access == AccessMode::ReadOnly {
        command.args([
            "--tools",
            "Read,Glob,Grep,Bash",
            "--allowedTools",
            "Read,Glob,Grep,Bash(pwd),Bash(ls *),Bash(rg *)",
        ]);
    }
    request.add_shared_directories(command);
    if let Some(server) = crate::visual_bridge::mcp_server(&settings.environment) {
        command.args([
            "--mcp-config",
            &json!({"mcpServers":{"vorkspace_visual":server}}).to_string(),
        ]);
    }
    if mode == "bypassPermissions" {
        command.arg("--allow-dangerously-skip-permissions");
    }
}

fn claude_settings(command: &mut Command, request: &Request, session: Option<&str>) {
    let settings = &request.settings;
    let mut config = json!({});
    if settings.disable_claude_hooks {
        config["disableAllHooks"] = true.into();
    }
    if settings.fast {
        config["fastMode"] = true.into();
    }
    if settings.thinking == Some(true) {
        config["alwaysThinkingEnabled"] = true.into();
    }
    if let Some(effort) = settings.effort.as_deref().filter(|e| *e != "ultrathink") {
        let effort = if effort == "ultracode" {
            config["ultracode"] = true.into();
            "xhigh"
        } else if effort == "xhigh"
            && request.model.as_deref().is_some_and(|m| {
                matches!(
                    m,
                    "claude-opus-4-6"
                        | "claude-sonnet-4-6"
                        | "claude-opus-4-5"
                        | "claude-haiku-4-5"
                        | "claude-opus-4-1"
                        | "claude-opus-4-0"
                        | "claude-sonnet-4-0"
                        | "claude-sonnet-4-5"
                )
            })
        {
            "max"
        } else if effort == "max" && request.model.as_deref() == Some("claude-sonnet-4-6") {
            "high"
        } else {
            effort
        };
        command.args(["--effort", effort]);
    }
    command.args(["--settings", &config.to_string()]);
    command.arg("--setting-sources=user,project,local");
    if let Some(id) = &request.provider_id {
        command.args(["--resume", id]);
    } else if let Some(id) = session {
        command.args(["--session-id", id]);
    }
    if let Some(model) = &request.model {
        let model = if settings.long_context == Some(true) && !model.ends_with("[1m]") {
            format!("{model}[1m]")
        } else {
            model.clone()
        };
        command.args(["--model", &model]);
    }
}

impl Protocol {
    // Only a negative resume reply for this exact ID can end a binding. A
    // transport failure, an auth error or a later tool result is not evidence.
    fn missing_resume(
        &self,
        value: &Value,
        claude_resume_id: Option<&str>,
        prompt_confirmed: bool,
    ) -> bool {
        match self.request.kind {
            Kind::Codex => {
                !self.prompted
                    && self.request.provider_id.as_ref().is_some_and(|id| {
                        value.get("method").is_none()
                            && value["id"] == CODEX_THREAD_RPC
                            && value["error"]["code"] == -32600
                            && value["error"]["message"]
                                == format!("no rollout found for thread id {id}")
                    })
            }
            Kind::Claude => {
                // Claude can return its resume error after receiving the user
                // frame. Require the original resumed ID and no acceptance.
                !prompt_confirmed
                    && !self.ready()
                    && !self.compact_confirmed
                    && claude_resume_id.is_some_and(|id| claude::missing_resume(value, id))
            }
            _ => false,
        }
    }

    fn omp_missing_resume(&self, diagnostic: &str) -> bool {
        self.request.kind == Kind::Omp
            && !self.prompted
            && self.request.provider_id.as_ref().is_some_and(|id| {
                diagnostic.lines().next()
                    == Some(format!("Error: Session \"{id}\" not found.").as_str())
            })
    }

    fn startup(&mut self, mut stdin: &mut impl Write) -> Result<(), String> {
        if self.request.kind == Kind::Omp {
            self.omp_start(&mut stdin)?;
        } else if self.request.kind == Kind::Codex {
            write_json(
                &mut stdin,
                json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"vorkspace_native","title":"vorkspace Native","version":env!("CARGO_PKG_VERSION")},"capabilities":{"experimentalApi":true}}}),
            )?;
        } else {
            write_json(
                &mut stdin,
                json!({"type":"control_request","request_id":"native-init","request":{"subtype":"initialize"}}),
            )?;
        }

        Ok(())
    }
}

struct RunningOperation<'a, F> {
    wire: &'a mut transport::Wire,
    pending: &'a mut Batch,
    cancel: &'a Arc<AtomicBool>,
    controls: &'a Option<mpsc::Receiver<Control>>,
    emit: &'a mut F,
    claude_resume_id: Option<&'a str>,
}

impl<F: FnMut(SessionStep<'_>) -> Result<(), String>> RunningOperation<'_, F> {
    fn startup(&mut self, protocol: &mut Protocol) -> Result<(), String> {
        protocol
            .startup(&mut self.wire.stdin)
            .or_else(|error| self.resume_write_failed(protocol, error, false))
    }

    fn send_prompt(&mut self, protocol: &mut Protocol) -> Result<(), String> {
        if let Some(frame) = protocol.opening_prompt.take() {
            if self.cancel.load(Ordering::Acquire) {
                return Err("Stopped".into());
            }
            if protocol.prompted {
                return Err("The provider tried to start the same prompt twice.".into());
            }
            let bytes = encode_frame(&frame)?;
            drop(frame);
            (self.emit)(SessionStep::Claim)?;
            if let Err(error) = self.wire.stdin.write_all(&bytes) {
                let wrote_bytes = self.wire.stdin.wrote_bytes;
                if wrote_bytes {
                    (self.emit)(SessionStep::Written)?;
                }
                return if protocol.request.kind == Kind::Claude {
                    self.resume_write_failed(protocol, error.to_string(), wrote_bytes)
                } else {
                    Err(error.to_string())
                };
            }
            protocol.prompted = true;
            (self.emit)(SessionStep::Written)?;
            // Release the opening prompt once it has been written.
            protocol.request.prompt = String::new();
        }
        Ok(())
    }

    fn resume_write_failed(
        &mut self,
        protocol: &Protocol,
        write_error: String,
        prompt_may_have_been_written: bool,
    ) -> Result<(), String> {
        let resume_can_be_missing = match protocol.request.kind {
            Kind::Claude => self.claude_resume_id.is_some(),
            Kind::Omp => protocol.request.provider_id.is_some(),
            _ => false,
        };
        if !self.wire.stdin.broken() || !resume_can_be_missing || protocol.prompted {
            return Err(write_error);
        }

        // A CLI can report a missing conversation and close stdin before even
        // reading initialization. Inspect the existing output without sending
        // anything else or masking an unrelated transport failure.
        let deadline = Instant::now() + Duration::from_millis(500);
        while !self.cancel.load(Ordering::Acquire) {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break;
            };
            let missing = match self.wire.recv_timeout(left.min(TICK)) {
                Ok(Ok(line)) => match Self::parse_line(&line) {
                    Ok(Some(value)) => {
                        protocol.missing_resume(&value, self.claude_resume_id, false)
                    }
                    Ok(None) => false,
                    Err(_) => break,
                },
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if protocol.request.kind != Kind::Omp {
                        break;
                    }
                    let diagnostic = self.wire.exit_diagnostic();
                    if !protocol.omp_missing_resume(&diagnostic) {
                        break;
                    }
                    true
                }
                Ok(Err(_)) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => false,
            };
            if missing {
                if prompt_may_have_been_written {
                    (self.emit)(SessionStep::Rejected)?;
                }
                return self.missing_session();
            }
        }
        Err(write_error)
    }

    fn run(&mut self, protocol: &mut Protocol) -> Result<Option<Value>, String> {
        let visual_bridge =
            crate::visual_bridge::configured(&protocol.request.settings.environment);
        let started = Instant::now();
        let mut last_emit = started;
        self.send_prompt(protocol)?;
        let mut prompt_confirmed = false;
        let mut ready_emitted = false;
        let mut interrupted = false;

        loop {
            if self.cancel.load(Ordering::Relaxed) && !interrupted {
                interrupted = true;
                self.wire.begin_stop();
                if !protocol.interrupt(&mut self.wire.stdin)? {
                    return Err("Stopped".into());
                }
                if protocol.compact {
                    return Err("Stopped".into());
                }
            }
            if !interrupted {
                if protocol.request.kind == Kind::Codex
                    && !protocol.prompted
                    && !protocol.compact
                    && !protocol.probe
                    && !protocol.command_probe
                    && started.elapsed() > Duration::from_secs(45)
                {
                    return Err("Codex did not finish starting. No message was sent.".into());
                }
                self.drain_controls(protocol)?;
                if let Some(error) = protocol.expire_input() {
                    self.pending.push(error);
                }
                self.pending
                    .extend(protocol.lifecycle_tick(started, &mut self.wire.stdin)?);
                self.send_prompt(protocol)?;
            }
            if interrupted && protocol.request.kind == Kind::Omp {
                let _ = protocol.omp_tick(&mut self.wire.stdin);
            }
            if interrupted && (protocol.done || self.wire.stdin.expired()) {
                return Err("Stopped".into());
            }
            match self.wire.recv_timeout(TICK) {
                Ok(Ok(line)) => {
                    let Some(value) = Self::parse_line(&line)? else {
                        continue;
                    };
                    self.receive_frame(protocol, value, interrupted, prompt_confirmed)?;
                }
                Ok(Err(error)) => return Err(error),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if interrupted {
                        return Err("Stopped".into());
                    }
                    let error = self.wire.exit_diagnostic();
                    if protocol.omp_missing_resume(&error) {
                        return self.missing_session();
                    }
                    if protocol.request.kind == Kind::Codex {
                        return Err(codex::exit_message(&error));
                    }
                    return Err(format!(
                        "Provider exited before completing the turn. {error}"
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if protocol.prompted && !protocol.compact && !interrupted {
                // Some providers start returning work before they accept live
                // follow-ups. An opening RPC write alone proves neither.
                if !prompt_confirmed
                    && (protocol.ready()
                        || protocol.done
                        || protocol.begun
                        || self.pending.events.iter().any(|e| {
                            matches!(
                                e,
                                Event::Reasoning(_)
                                    | Event::Tool(_)
                                    | Event::Approval(_)
                                    | Event::Question(_)
                            )
                        }))
                {
                    prompt_confirmed = true;
                    (self.emit)(SessionStep::Prompt(
                        &protocol.request.settings,
                        protocol.request.provider_id.as_deref(),
                    ))?;
                }
                if !ready_emitted && protocol.live_input_ready() && !protocol.done {
                    ready_emitted = true;
                    self.pending.push(Event::Ready);
                }
            }
            if protocol.done {
                if !protocol.prompted
                    && !protocol.compact
                    && !protocol.probe
                    && !protocol.command_probe
                    && !interrupted
                {
                    return Err("The provider ended the turn before the message was sent.".into());
                }
                if interrupted {
                    return Err("Stopped".into());
                }
                if protocol.request.kind == Kind::Claude
                    && protocol.claude_result_seen
                    && !protocol.compact
                    && protocol.pending_input.is_none()
                {
                    if let Some(context) = self.claude_context(protocol) {
                        // Publish the snapshot and Done in one batch, in that order.
                        let at = self
                            .pending
                            .events
                            .iter()
                            .rposition(|e| matches!(e, Event::Done))
                            .unwrap_or(self.pending.events.len());
                        self.pending.events.insert(at, context);
                    }
                }
                return Ok(protocol.catalog_result.take());
            }
            // A visual can arrive while its provider is blocked awaiting the
            // tool reply. Give it the same cadence as ordinary publication.
            let tick = last_emit.elapsed() >= TICK;
            if (!self.pending.is_empty() && (tick || self.pending.bytes >= BATCH_BYTES))
                || (visual_bridge && tick)
            {
                // A cancelled UI publication can race Stop. Return to the
                // interrupt path and drain its reply before dropping the child.
                let published = (self.emit)(SessionStep::Events(self.pending.take(protocol)));
                if !self.cancel.load(Ordering::Acquire) {
                    published?;
                }
                last_emit = Instant::now();
            }
            if protocol.probe
                && protocol.request.kind == Kind::Omp
                && started.elapsed() > Duration::from_secs(45)
            {
                return Err("Model discovery timed out".into());
            }
        }
    }

    /// Only after a successful result. A slow, unsupported or closed control
    /// stream leaves the original usage intact and cannot fail the turn.
    fn claude_context(&mut self, protocol: &mut Protocol) -> Option<Event> {
        let until = Instant::now() + Duration::from_millis(200);
        if !self.wire.stdin.try_final_request(json!({
            "type": "control_request", "request_id": claude::context::REQUEST_ID,
            "request": {"subtype": "get_context_usage", "detail": "summary"}
        })) {
            return None;
        }
        while !self.cancel.load(Ordering::Acquire) {
            let left = until.checked_duration_since(Instant::now())?;
            let line = match self.wire.recv_timeout(left.min(TICK)) {
                Ok(Ok(line)) => line,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                _ => return None,
            };
            let value = Self::parse_line(&line).ok()??;
            protocol.observe_claude_suggestion(&value);
            let reply = &value["response"];
            if value["type"] == "control_response"
                && reply["request_id"] == claude::context::REQUEST_ID
            {
                return (reply["subtype"] == "success")
                    .then(|| claude::context::summary(&reply["response"]))
                    .flatten();
            }
        }
        None
    }

    fn finish(
        &mut self,
        protocol: &mut Protocol,
        result: Result<Option<Value>, String>,
    ) -> Result<Option<Value>, String> {
        // A cancelled publication may exit the loop before it sends Stop.
        if self.cancel.load(Ordering::Acquire) {
            if protocol.interrupt_id.is_none() && !protocol.done && !self.wire.stdin.broken() {
                self.wire.begin_stop();
                let _ = protocol.interrupt(&mut self.wire.stdin);
            }
        } else if result.is_err() {
            if let Some(limit) = protocol.claude_usage_limit.take() {
                self.pending.push(Event::UsageLimited(limit));
            }
        }
        // Even a broken stdin can have a definitive reply waiting on stdout.
        if protocol.pending_input.is_some() {
            self.read_last_input_reply(protocol);
        }
        if !self.pending.is_empty() {
            let published = (self.emit)(SessionStep::Events(self.pending.take(protocol)));
            if result.is_ok() {
                published?;
            }
        }
        result
    }

    // Turn completion and a live input reply can cross in either order.
    // Await only that reply, within the remaining Stop budget.
    fn read_last_input_reply(&mut self, protocol: &mut Protocol) {
        let until = self.wire.stdin.reply_deadline();
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            let Ok(Ok(line)) = self.wire.recv_timeout(left) else {
                break;
            };
            if let Ok(Some(value)) = Self::parse_line(&line) {
                if let Some(events) = protocol.input_response(&value) {
                    self.pending.extend(events);
                    if protocol.pending_input.is_none() {
                        break;
                    }
                }
            }
        }
    }

    fn drain_controls(&mut self, protocol: &mut Protocol) -> Result<(), String> {
        if let Some(controls) = self.controls {
            while let Ok(control) = controls.try_recv() {
                if let Decision::Send(message) = control.decision {
                    let id = message.id.clone();
                    self.wire.stdin.wrote_bytes = false;
                    match protocol.send_input(
                        message,
                        &mut self.wire.stdin,
                        self.cancel,
                        |message| (self.emit)(SessionStep::Input(message)),
                    ) {
                        Ok(()) => {}
                        Err(error) if self.wire.stdin.broken() => {
                            self.pending.push(Event::InputFailed {
                                id,
                                error: error.clone(),
                                uncertain: self.wire.stdin.wrote_bytes,
                            });
                            return Err(error);
                        }
                        Err(error) => self.pending.push(Event::InputFailed {
                            id,
                            error,
                            uncertain: false,
                        }),
                    }
                } else {
                    self.pending
                        .extend(protocol.respond(control, &mut self.wire.stdin)?);
                }
            }
        }

        Ok(())
    }

    fn parse_line(line: &[u8]) -> Result<Option<Value>, String> {
        let value: Value = match serde_json::from_slice(line) {
            Ok(value) => value,
            // Some CLIs print startup banners before their NDJSON stream.
            Err(_)
                if !line
                    .iter()
                    .copied()
                    .find(|b| !b.is_ascii_whitespace())
                    .is_some_and(|b| b == b'{') =>
            {
                return Ok(None);
            }
            Err(e) => return Err(format!("Invalid provider JSON: {e}")),
        };
        if std::env::var_os("VORKSPACE_NATIVE_TRACE").is_some() {
            let method = value["method"].as_str().unwrap_or("");
            let item = &value["params"]["item"];
            if !method.is_empty() && !method.ends_with("Delta") && !method.ends_with("/delta") {
                eprintln!(
                    "provider-frame method={method} type={} status={} id={} output_bytes={} keys={:?}",
                    item["type"],
                    item["status"],
                    item["id"],
                    item["aggregatedOutput"].as_str().map_or(0, str::len),
                    value["params"]
                        .as_object()
                        .map(|o| o.keys().collect::<Vec<_>>())
                );
            }
        }

        Ok(Some(value))
    }

    fn missing_session<T>(&mut self) -> Result<T, String> {
        if self.cancel.load(Ordering::Acquire) {
            return Err("Stopped".into());
        }
        (self.emit)(SessionStep::MissingSession)?;
        Err("The provider could not find this session. Send again to start fresh here.".into())
    }

    fn receive_frame(
        &mut self,
        protocol: &mut Protocol,
        value: Value,
        interrupted: bool,
        prompt_confirmed: bool,
    ) -> Result<(), String> {
        let mut stdin = &mut self.wire.stdin;
        if interrupted {
            let reply_id = value["id"].as_str();
            let turn_id = value["params"]["turnId"]
                .as_str()
                .or_else(|| value["params"]["turn"]["id"].as_str());
            let terminal = matches!(
                value["method"].as_str(),
                Some("turn/completed" | "turn/aborted")
            ) && (turn_id.is_none() || turn_id == protocol.active_turn.as_deref());
            let codex_ack = protocol.request.kind == Kind::Codex
                && (reply_id.is_some() && reply_id == protocol.interrupt_id.as_deref() || terminal);
            let claude_end = protocol.request.kind == Kind::Claude && value["type"] == "result";
            if codex_ack || (claude_end && protocol.pending_input.is_none()) {
                protocol.done = true;
                return Ok(());
            }
        }
        if !interrupted && protocol.missing_resume(&value, self.claude_resume_id, prompt_confirmed)
        {
            if protocol.prompted {
                (self.emit)(SessionStep::Rejected)?;
            }
            return self.missing_session();
        }
        // Only an explicit negative reply to the opening RPC establishes
        // refusal. A broken pipe, unrelated error or late turn failure cannot.
        let refused = protocol.prompted
            && !protocol.ready()
            && match protocol.request.kind {
                Kind::Codex => {
                    value["id"] == CODEX_TURN_RPC
                        && value.get("method").is_none()
                        && !value["error"].is_null()
                }
                Kind::Omp => {
                    value["type"] == "response"
                        && value["command"]
                            == (if protocol.compact {
                                "compact"
                            } else {
                                "prompt"
                            })
                        && value["id"] == protocol.omp.prompt_id
                        && value["success"] == false
                }
                Kind::Claude => {
                    value["type"] == "result"
                        && value["is_error"] == true
                        && value["num_turns"] == 0
                        && !protocol.begun
                }
                Kind::Unsupported => false,
            };
        // Codex records item times independently of when the reader was
        // scheduled. Synthetic tool snapshots at turn end have no new timing.
        let item_at = if protocol.request.settings.habit_run_id.is_some()
            && protocol.request.kind == Kind::Codex
        {
            match value["method"].as_str() {
                Some("item/started") => value["params"]["startedAtMs"].as_u64(),
                Some("item/completed") => value["params"]["completedAtMs"].as_u64(),
                _ => None,
            }
        } else {
            None
        };
        let events = match protocol.decode_frame(value, &mut stdin) {
            Ok(DecodedFrame::Events(events)) => events,
            Ok(DecodedFrame::ToolOutput { id, bytes }) => {
                if !interrupted {
                    self.pending.tool_output(id, bytes);
                }
                Vec::new()
            }
            Err(_) if interrupted => return Err("Stopped".into()),
            Err(error) => {
                if refused {
                    (self.emit)(SessionStep::Rejected)?;
                }
                return Err(error);
            }
        };

        self.deliver_events(protocol, events, interrupted, item_at)?;
        if !interrupted {
            self.send_prompt(protocol)?;
        }
        Ok(())
    }

    fn deliver_events(
        &mut self,
        protocol: &mut Protocol,
        events: Vec<Event>,
        interrupted: bool,
        item_at: Option<u64>,
    ) -> Result<(), String> {
        let mut stdin = &mut self.wire.stdin;
        for event in events {
            if self.controls.is_none() || interrupted {
                if let Event::Approval(approval) = &event {
                    protocol.respond(
                        Control {
                            id: approval.id.clone(),
                            decision: Decision::Deny,
                        },
                        &mut stdin,
                    )?;
                }
                if let Event::Question(question) = &event {
                    protocol.respond(
                        Control {
                            id: question.id.clone(),
                            decision: Decision::Deny,
                        },
                        &mut stdin,
                    )?;
                }
            }
            if interrupted && !event.is_receipt() {
                continue;
            }
            match &event {
                Event::SessionId(id) => protocol.request.provider_id = Some(id.clone()),
                Event::Tool(tool) if protocol.request.settings.habit_run_id.is_some() => {
                    (self.emit)(SessionStep::HabitTool(tool, &protocol.request.cwd, item_at))?;
                }
                _ => {}
            }
            self.pending.push(event);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_and_omp_use_shared_folders_in_ordinary_sessions_and_keep_read_only_tools() {
        let request = Request {
            kind: Kind::Claude,
            cwd: "/shared/one".into(),
            binary: "unused".into(),
            prompt: "Check".into(),
            provider_id: None,
            model: None,
            settings: Settings {
                access: AccessMode::ReadOnly,
                filesystem_roots: Some(vec!["/shared/one".into(), "/shared/two".into()]),
                ..Default::default()
            },
        };
        let mut command = Command::new(&request.binary);
        claude_arguments(&mut command, &request);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy())
            .collect();
        assert!(args.windows(2).any(|v| v == ["--add-dir", "/shared/two"]));
        assert!(!args.iter().any(|arg| arg == "/shared/one"));
        let mut omp = Command::new(&request.binary);
        omp::configure(&mut omp, &request, true);
        let omp_args: Vec<_> = omp.get_args().map(|arg| arg.to_string_lossy()).collect();
        assert!(omp_args
            .windows(2)
            .any(|v| v == ["--add-dir", "/shared/two"]));
        assert!(!omp_args.iter().any(|arg| arg == "/shared/one"));
        assert!(omp_args.iter().any(|arg| arg == "--no-tools"));
        assert!(args.windows(2).any(|v| v == ["--permission-mode", "plan"]));
        assert!(args
            .windows(2)
            .any(|v| v == ["--tools", "Read,Glob,Grep,Bash"]));
    }

    fn claude_missing_result(id: &str) -> Value {
        json!({
            "type": "result",
            "is_error": true,
            "num_turns": 0,
            "session_id": id,
            "parent_tool_use_id": null,
            "errors": [format!("No conversation found with session ID: {id}")]
        })
    }

    #[test]
    fn early_resume_refusal_survives_a_broken_pipe() {
        let id = "original-thread";
        for (kind, opening_prompt) in [
            (Kind::Omp, false),
            (Kind::Claude, false),
            (Kind::Claude, true),
        ] {
            for exact in [true, false] {
                let reported = if exact { id } else { "another-thread" };
                let script = if kind == Kind::Claude {
                    format!("printf '%s\\n' '{}'", claude_missing_result(reported))
                } else {
                    format!("printf '%s\\n' 'Error: Session \"{reported}\" not found.' >&2")
                };
                let request = Request {
                    kind,
                    binary: "/bin/sh".into(),
                    cwd: std::env::temp_dir(),
                    prompt: "Continue".into(),
                    provider_id: Some(id.into()),
                    model: None,
                    settings: Settings::default(),
                };
                let mut command = Command::new(&request.binary);
                command
                    .args(["-c", &script])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                process::isolate(&mut command);
                let mut wire = transport::Wire::spawn(&mut command, &request).unwrap();
                assert!(process::wait_for_exit(&wire.child, Duration::from_secs(5)));

                let mut protocol = Protocol::new(request);
                let cancel = Arc::new(AtomicBool::new(false));
                let mut pending = Batch::default();
                let mut observed = Vec::new();
                let mut emit = |step: SessionStep<'_>| {
                    observed.push(match step {
                        SessionStep::Claim => "claim",
                        SessionStep::MissingSession => "missing",
                        _ => "unexpected",
                    });
                    Ok(())
                };
                let mut operation = RunningOperation {
                    wire: &mut wire,
                    pending: &mut pending,
                    cancel: &cancel,
                    controls: &None,
                    emit: &mut emit,
                    claude_resume_id: (kind == Kind::Claude).then_some(id),
                };
                let error = if opening_prompt {
                    protocol.claude_prompt().unwrap();
                    operation.send_prompt(&mut protocol)
                } else {
                    operation.startup(&mut protocol)
                }
                .unwrap_err();
                let mut expected = Vec::new();
                if opening_prompt {
                    expected.push("claim");
                }
                if exact {
                    expected.push("missing");
                    assert!(error.contains("Send again to start fresh"), "{error}");
                } else {
                    assert!(error.contains("closed its input stream"), "{error}");
                }
                assert_eq!(observed, expected);
            }
        }
    }

    #[test]
    fn claude_context_summary_is_optional_and_never_replaces_the_result() {
        use std::os::unix::fs::PermissionsExt;
        for (subtype, expected) in [("success", 900), ("error", 525)] {
            let directory = tempfile::tempdir().unwrap();
            let binary = directory.path().join("claude-fixture");
            let reply = json!({"type":"control_response","response":{
                "request_id":"native-context","subtype":subtype,"response":{
                    "totalTokens":900,"maxTokens":20000,
                    "categories":[{"kind":"used","id":"messages","name":"Messages","tokens":900}]
                }
            }});
            std::fs::write(&binary,format!(r#"#!/bin/sh
IFS= read -r initialize || exit 1
printf '%s\n' '{{"type":"control_response","response":{{"request_id":"native-init","subtype":"success"}}}}'
IFS= read -r prompt || exit 2
printf '%s\n' '{{"type":"result","result":"Complete","usage":{{"input_tokens":500,"output_tokens":25}},"modelUsage":{{"model":{{"contextWindow":20000}}}}}}'
IFS= read -r request || exit 3
printf '%s' "$request" > request.json
printf '%s\n' '{reply}'
"#)).unwrap();
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut seen = Vec::new();
            run(
                Request {
                    kind: Kind::Claude,
                    binary,
                    cwd: directory.path().to_owned(),
                    prompt: "Check the work".into(),
                    provider_id: None,
                    model: None,
                    settings: Settings::default(),
                },
                Arc::new(AtomicBool::new(false)),
                |events| {
                    seen.extend(events);
                    Ok(())
                },
            )
            .unwrap();
            let request: Value = serde_json::from_slice(
                &std::fs::read(directory.path().join("request.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                request["request"],
                json!({"subtype":"get_context_usage","detail":"summary"})
            );
            assert!(seen
                .iter()
                .any(|e| matches!(e,Event::Text(text) if text=="Complete")));
            assert!(matches!(seen.last(), Some(Event::Done)));
            let reading = seen
                .iter()
                .rev()
                .find_map(|e| match e {
                    Event::Context { breakdown, .. } => breakdown.as_deref(),
                    _ => None,
                })
                .unwrap();
            assert_eq!(reading.used(), expected);
            assert_eq!(reading.estimated, subtype == "success");
        }
    }

    #[test]
    fn claude_resume_refusal_after_initialization_is_rejected_and_missing() {
        use std::os::unix::fs::PermissionsExt;

        let directory = tempfile::tempdir().unwrap();
        let binary = directory.path().join("claude-fixture");
        let refusal = claude_missing_result("original-thread");
        std::fs::write(
            &binary,
            format!(
                r#"#!/bin/sh
IFS= read -r initialize || exit 1
printf '%s\n' '{{"type":"control_response","response":{{"request_id":"native-init","subtype":"success"}}}}'
IFS= read -r prompt || exit 2
printf '%s\n' '{refusal}'
"#,
            ),
        )
        .unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (_controls, input) = mpsc::channel();
        let mut observed = Vec::new();
        let error = run_session(
            Request {
                kind: Kind::Claude,
                binary,
                cwd: directory.path().to_owned(),
                prompt: "Continue".into(),
                provider_id: Some("original-thread".into()),
                model: None,
                settings: Settings::default(),
            },
            Arc::new(AtomicBool::new(false)),
            input,
            |step| {
                match step {
                    SessionStep::Claim => observed.push("claim"),
                    SessionStep::Written => observed.push("written"),
                    SessionStep::Rejected => observed.push("rejected"),
                    SessionStep::MissingSession => observed.push("missing"),
                    SessionStep::Prompt(..) => observed.push("accepted"),
                    _ => {}
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.contains("Send again to start fresh"), "{error}");
        assert_eq!(observed, ["claim", "written", "rejected", "missing"]);
    }

    #[test]
    fn claude_missing_resume_requires_exact_evidence_for_the_original_unaccepted_session() {
        let mut protocol = Protocol::new(Request {
            kind: Kind::Claude,
            binary: PathBuf::new(),
            cwd: PathBuf::new(),
            prompt: String::new(),
            provider_id: Some("later-reported-thread".into()),
            model: None,
            settings: Settings::default(),
        });
        let resumed = Some("original-thread");
        let refusal = claude_missing_result("original-thread");
        protocol.prompted = true;
        assert!(protocol.missing_resume(&refusal, resumed, false));
        assert!(!protocol.missing_resume(&refusal, None, false));
        assert!(!protocol.missing_resume(&refusal, resumed, true));
        assert!(!protocol.missing_resume(
            &claude_missing_result("later-reported-thread"),
            resumed,
            false
        ));
        for (field, value) in [
            ("is_error", json!(false)),
            ("num_turns", json!(1)),
            ("session_id", Value::Null),
            ("parent_tool_use_id", json!("child-tool")),
            ("errors", Value::Null),
            ("errors", json!(["Session is busy"])),
            ("errors", json!(["Sign in first"])),
        ] {
            let mut other = refusal.clone();
            other[field] = value;
            assert!(!protocol.missing_resume(&other, resumed, false), "{other}");
        }
        protocol.claude_prompt_sent = true;
        protocol.input_ready = true;
        assert!(!protocol.missing_resume(&refusal, resumed, false));
        protocol.input_ready = false;
        protocol.compact_confirmed = true;
        assert!(!protocol.missing_resume(&refusal, resumed, false));
    }

    #[test]
    fn repeated_output_in_a_batch_publishes_once_at_its_first_position() {
        let mut protocol = Protocol::new(Request {
            kind: Kind::Codex,
            binary: PathBuf::new(),
            cwd: PathBuf::new(),
            prompt: String::new(),
            provider_id: None,
            model: None,
            settings: Settings::default(),
        });
        let mut call = ToolCall::new("running", "commandExecution");
        call.set_output("latest output");
        protocol.tools.insert(call.id.clone(), call.clone());
        let second = ToolCall::new("second", "commandExecution");
        protocol.tools.insert(second.id.clone(), second.clone());
        let mut batch = Batch::default();
        batch.push(Event::Text("be".into()));
        batch.push(Event::Text("fore".into()));
        batch.tool_output("running".into(), 6);
        batch.push(Event::Text("after".into()));
        batch.tool_output("running".into(), 7);
        batch.push(Event::Text(" ✓".into()));
        batch.tool_output("second".into(), 11);
        batch.tool_output("running".into(), 13);
        batch.extend([
            Event::Reasoning("step".into()),
            Event::Reasoning("\nnext".into()),
            Event::Text("new".into()),
            Event::BeginAssistant,
            Event::Text("answer".into()),
        ]);
        assert_eq!(
            batch.bytes,
            6 + 6 + 5 + 7 + " ✓".len() + 11 + 13 + 9 + 3 + 64 + 6
        );
        assert_eq!(
            batch.take(&protocol),
            [
                Event::Text("before".into()),
                Event::Tool(Box::new(call)),
                Event::Text("after ✓".into()),
                Event::Tool(Box::new(second)),
                Event::Reasoning("step\nnext".into()),
                Event::Text("new".into()),
                Event::BeginAssistant,
                Event::Text("answer".into()),
            ]
        );
        assert!(batch.is_empty());
        assert_eq!(batch.bytes, 0);
    }
}
