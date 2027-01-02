use super::*;
use vorkspace_core::{
    agent::{AccessMode, BotContext, TurnInfo},
    store::{IndexedHistoryCursor, Session},
};

// Settings on disk deliberately exclude per-turn state. Carry just the fields
// needed to launch. Only the runner can mint bridge credentials and prompt IDs.
#[derive(Serialize, Deserialize)]
pub(super) struct Start {
    pub id: String,
    pub input: TurnInput,
    pub binary: Option<PathBuf>,
    turn_model: Option<TurnInfo>,
    disable_claude_hooks: bool,
    bot: Option<BotContext>,
    internal_message: bool,
    peer_hop: u8,
    habit_run_id: Option<String>,
    attachments: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    codex_skills: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    codex_review: bool,
}

impl Start {
    pub fn new(id: String, mut input: TurnInput) -> Self {
        let settings = &mut input.settings;
        Self {
            id,
            binary: provider::resolve(provider::Kind::from_id(&input.summary.provider)),
            turn_model: settings.turn_model.take(),
            disable_claude_hooks: settings.disable_claude_hooks,
            bot: settings.bot.take(),
            internal_message: settings.internal_message,
            peer_hop: settings.peer_hop,
            habit_run_id: settings.habit_run_id.take(),
            attachments: std::mem::take(&mut settings.attachments),
            codex_skills: std::mem::take(&mut settings.codex_skills),
            codex_review: settings.codex_review,
            input,
        }
    }
    pub fn unpack(self) -> (ActiveRun, TurnInput, Option<PathBuf>) {
        let mut input = self.input;
        let settings = &mut input.settings;
        settings.turn_model = self.turn_model;
        settings.disable_claude_hooks = self.disable_claude_hooks;
        settings.bot = self.bot;
        settings.internal_message = self.internal_message;
        settings.peer_hop = self.peer_hop;
        settings.habit_run_id = self.habit_run_id;
        settings.attachments = self.attachments;
        settings.codex_skills = self.codex_skills;
        settings.codex_review = self.codex_review;
        let meta = ActiveRun {
            id: self.id,
            session: input.summary.id,
            message_id: input.message_id.clone(),
            provider: input.summary.provider.clone(),
            provider_id: input.summary.provider_id.clone(),
            model: settings
                .turn_model
                .as_ref()
                .and_then(|t| t.model_id.clone())
                .or_else(|| settings.model.clone()),
            model_label: settings.turn_model.as_ref().map(|t| t.model.clone()),
            bot: settings.bot.as_ref().map(|ctx| ctx.id.clone()),
            habit_run_id: settings.habit_run_id.clone(),
            access: if settings.plan {
                AccessMode::ReadOnly
            } else {
                settings.access
            },
            started_at: settings
                .turn_model
                .as_ref()
                .and_then(|t| t.started_at)
                .unwrap_or_else(vorkspace_core::time::now_ms),
        };
        (meta, input, self.binary)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActiveRun {
    pub id: String,
    pub session: i64,
    pub message_id: String,
    pub provider: String,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub model_label: Option<String>,
    pub bot: Option<String>,
    pub habit_run_id: Option<String>,
    pub started_at: u64,
    pub access: AccessMode,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Start(Box<Start>),
    Attach(String),
    Stop(String),
    StopTool {
        run: String,
        pid: u32,
        identity: String,
    },
    List,
    Agents,
    /// Every saved session, then each change to one. Keeps the runner open.
    Watch,
    Read(Query),
}

/// What a window on another Mac can ask for. The relay forwards nothing else.
#[derive(Serialize, Deserialize)]
pub(super) enum Query {
    History {
        session: i64,
        cursor: Option<IndexedHistoryCursor>,
        turns: usize,
    },
}

/// A session and the revision of its saved history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSession {
    pub session: Session,
    pub revision: i64,
}

/// A new watcher always starts from `All`, so one that fell behind or lost its
/// connection watches again instead of replaying what it missed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Feed {
    All(Vec<SavedSession>),
    Changed {
        saved: Vec<SavedSession>,
        removed: Vec<i64>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) enum Output {
    Replaced,
    Update(Box<Update>),
    Operator {
        session: i64,
        request_id: String,
        action: String,
        input: serde_json::Value,
        peer_hop: u8,
        #[serde(default)]
        peer_request: Option<String>,
        #[serde(default)]
        request_origin: Option<vorkspace_core::bot::RequestOrigin>,
    },
}

#[derive(Serialize, Deserialize)]
pub(super) enum Input {
    Control(Control),
    Reply(String, Result<serde_json::Value, String>),
}

#[derive(Serialize, Deserialize)]
pub(super) struct Root {
    pub run: String,
    pub pid: u32,
    pub identity: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use vorkspace_core::{
        agent::Settings,
        bot::{Bot, InitialConfiguration},
        store::Store,
    };

    #[test]
    fn project_review_mode_crosses_the_runner_boundary_but_is_never_a_saved_preference() {
        let store = Store::test(Path::new(":memory:")).unwrap();
        let input = TurnInput {
            compact: false,
            summary: store.create("codex", "/project").unwrap(),
            prompt: "/review Check @parser.rs".into(),
            message_id: "review".into(),
            settings: Settings {
                codex_review: true,
                ..Default::default()
            },
        };
        let value = serde_json::to_value(Start::new("review".into(), input)).unwrap();
        assert_eq!(value["codex_review"], true);
        assert!(value["input"]["settings"].get("codex_review").is_none());
        let decoded: Start = serde_json::from_value(value).unwrap();
        let (_, input, _) = decoded.unpack();
        assert!(input.settings.codex_review);
        assert_eq!(input.prompt, "/review Check @parser.rs");
    }

    #[test]
    fn bot_turn_and_compaction_wire_carry_only_the_launch_context() {
        let store = Store::test(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/bot/home").unwrap();
        let bot = Bot {
            id: "compass".into(),
            name: "Compass".into(),
            projects: vec!["/primary".into(), "/secondary".into()],
            initial_configuration: Some(Box::new(InitialConfiguration {
                provider: "claude".into(),
                settings: Settings {
                    model: Some("setup-only".into()),
                    ..Default::default()
                },
                soul: Some("Keep careful notes.".into()),
            })),
            ..Default::default()
        };
        let launch = bot.launch_context("/bot/data".into(), "/Applications/Vorkspace App".into());
        for compact in [false, true] {
            let skills = if compact {
                vec![]
            } else {
                vec![("review".into(), "skill://private/review".into())]
            };
            let input = TurnInput {
                compact,
                summary: summary.clone(),
                prompt: "Work.".into(),
                message_id: "message-id".into(),
                settings: Settings {
                    bot: Some(launch.clone()),
                    codex_skills: skills.clone(),
                    access: AccessMode::AutoAcceptEdits,
                    environment: [("VORKSPACE_APP_TOKEN".to_owned(), "gui-token".to_owned())]
                        .into(),
                    native_prompt_id: Some("gui-prompt-id".into()),
                    ..Default::default()
                },
            };
            let start = Start::new("run-id".into(), input);
            let frame = wire::encode(&Request::Start(Box::new(start))).unwrap();
            let payload = std::str::from_utf8(&frame[4..]).unwrap();
            assert!(!payload.contains("gui-token"));
            assert!(!payload.contains("gui-prompt-id"));
            let value: Value = serde_json::from_str(payload).unwrap();
            assert!(value["Start"].get("idle").is_none());
            assert_eq!(
                value["Start"]["bot"],
                json!({
                    "id": "compass",
                    "name": "Compass",
                    "projects": ["/primary", "/secondary"],
                    "initial_soul": "Keep careful notes.",
                    "root": "/bot/data",
                    "executable": "/Applications/Vorkspace App",
                })
            );
            assert!(value["Start"]["input"]["settings"].get("bot").is_none());
            assert!(
                value["Start"]["input"]["settings"]
                    .get("codex_skills")
                    .is_none()
            );
            let Request::Start(decoded) = serde_json::from_str(payload).unwrap() else {
                panic!("Expected a Start request")
            };
            let (active, input, _) = decoded.unpack();
            assert_eq!(active.bot.as_deref(), Some("compass"));
            assert_eq!(active.id, "run-id");
            assert_eq!(active.message_id, "message-id");
            assert_eq!(active.access, AccessMode::AutoAcceptEdits);
            assert_eq!(input.compact, compact);
            assert_eq!(input.settings.bot, Some(launch.clone()));
            assert_eq!(input.settings.codex_skills, skills);
            assert!(input.settings.environment.is_empty());
            assert!(input.settings.native_prompt_id.is_none());
        }
    }
}
