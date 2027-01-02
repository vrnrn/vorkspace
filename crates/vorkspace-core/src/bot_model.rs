//! Persistent Bot identity and report metadata. Document bodies live in the Store.
use crate::project_appearance::COLORS;
use serde::{Deserialize, Serialize};

pub const COLORS_BOT: [u32; 9] = [
    COLORS[1], COLORS[2], COLORS[3], COLORS[4], COLORS[5], COLORS[6], COLORS[7], COLORS[8],
    0x8b63e9,
];
/// The off-white Chief wears in a new workspace, as on the website. It stays
/// out of `COLORS_BOT` so no teammate is given it automatically.
pub const COLOR_CHIEF: u32 = 0xe9e6df;
pub const DEFAULT_SOUL: &str =
    "# Soul\n\n## Standing instructions\n- (Add anything it should always keep in mind.)\n";
pub use crate::session::new_id;

/// An app-confirmed originating message. Absence means ownership is unknown;
/// older work is never associated by its title or timestamp.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestOrigin {
    pub session: i64,
    pub message_id: String,
}

impl RequestOrigin {
    pub fn valid(&self) -> bool {
        crate::session::valid_id(self.session)
            && !self.message_id.is_empty()
            && self.message_id.len() <= 512
            && self
                .message_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-:".contains(&c))
    }
}
fn default_bot_shape() -> String {
    "squircle".into()
}
fn is_default_shape(shape: &str) -> bool {
    shape.is_empty() || shape == "squircle"
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bot {
    pub id: String,
    pub session_id: Option<i64>,
    pub name: String,
    /// A short, public description shown to other Bots. Private notes stay private.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub specialty: String,
    /// Absent for the workspace's first team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    /// Who created this Bot, for display only. Grants no access or authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Committed setup choices remain durable until the backing session owns
    /// them. Publishing its session ID clears this bootstrap configuration.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_configuration: Option<Box<InitialConfiguration>>,
    #[serde(
        default = "default_bot_shape",
        skip_serializing_if = "is_default_shape"
    )]
    pub shape: String,
    pub color: u32,
    /// Projection of the shared filesystem roots, filled in when the roster
    /// loads and never stored. The first is the default working folder.
    #[serde(skip)]
    pub projects: Vec<String>,
    pub habit_sessions: Vec<i64>,
    /// Finished sessions beyond the recent ones. Their conversations and
    /// tickets hold the details. This keeps who ran them and how they ended.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub past_tasks: Vec<PastTask>,
    /// Work this Bot delegated, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<BotTask>,
    /// Requests from other Bots that this one still owes an answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<PeerAsk>,
    pub seen_rows: usize,
}
/// Another Bot's request. It leaves the roster once its answer has arrived.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerAsk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    pub id: String,
    /// Presentation and assignment wording only; grants no additional authority.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub main_assignment: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_origin: Option<RequestOrigin>,
    /// The Bot that asked.
    pub from: String,
    pub hop: u8,
    pub state: AskState,
    /// What the Bot said about each finished task while others still ran.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<String>,
    /// The latest task-result turn already included in reports. A repeated
    /// load of that turn must not append it twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_report: Option<String>,
    /// Starting work and reporting its outcome are two separate deliveries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acknowledgement: Option<String>,
    /// Written, but not yet received by the Bot that asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The exact saved answer boundary, before a later continuation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_end_row: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_history_revision: Option<i64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AskState {
    /// The turn that received it has not ended.
    New,
    /// That turn ended, but tasks started for it are still running.
    Delegated,
    Finished,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PastTask {
    pub session: i64,
    pub title: String,
    pub outcome: TaskOutcome,
}
/// A Bot's working session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    /// Present only until a slot becomes available. Taking this under the
    /// database writer prevents a second window from starting the same work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_prompt: Option<String>,
    pub session: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_origin: Option<RequestOrigin>,
    pub title: String,
    pub started_at: u64,
    /// The latest instructions handed to this task. Used for crash recovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// The specific peer request that started this work, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_request: Option<String>,
    /// A task result continues the caller's forwarding depth.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub peer_hop: u8,
    /// Absent while the Bot waits for this task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TaskResult>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskResult {
    pub outcome: TaskOutcome,
    pub finished_at: u64,
    /// The first line of the answer or error, for rows and cards.
    pub summary: String,
    /// The end of this task turn, before a later continuation or user turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_row: Option<usize>,
    /// The display's observed revision, used only when no durable result source
    /// was captured by submission settlement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_revision: Option<i64>,
    /// Shared by exactly the results offered to the provider in one message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    /// The Bot has received this result.
    pub delivered: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskOutcome {
    Done,
    Failed,
    Stopped,
}
fn is_zero(value: &u8) -> bool {
    *value == 0
}
impl Default for Bot {
    fn default() -> Self {
        Self {
            id: new_id(),
            session_id: None,
            name: String::new(),
            specialty: String::new(),
            team: None,
            created_by: None,
            initial_configuration: None,
            shape: "squircle".into(),
            color: COLORS_BOT[0],
            projects: Vec::new(),
            habit_sessions: Vec::new(),
            past_tasks: Vec::new(),
            tasks: Vec::new(),
            asks: Vec::new(),
            seen_rows: 0,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InitialConfiguration {
    pub provider: String,
    pub settings: crate::agent::Settings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub created_at: u64,
    pub updated_at: u64,
}
