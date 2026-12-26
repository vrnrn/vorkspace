//! Persistent Bot identity and report metadata. Document bodies live in the Store.
use crate::project_appearance::COLORS;
use serde::{Deserialize, Serialize};

pub const COLORS_BOT: [u32; 9] = [
    COLORS[1], COLORS[2], COLORS[3], COLORS[4], COLORS[5], COLORS[6], COLORS[7], COLORS[8],
    0x8b63e9,
];
pub const DEFAULT_SOUL: &str =
    "# Soul\n\n## Standing instructions\n- (Add anything it should always keep in mind.)\n";
pub use crate::session::new_id;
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
    /// Ordered project roots. The first one is the default for project actions.
    pub projects: Vec<String>,
    pub habit_sessions: Vec<i64>,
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
    pub id: String,
    /// The Bot that asked.
    pub from: String,
    pub hop: u8,
    /// Older builds tracked open requests by time. They have no task links.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<u64>,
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
/// A Bot's claim on an ordinary session. The session owns the conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTask {
    pub session: i64,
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
            initial_configuration: None,
            shape: "squircle".into(),
            color: COLORS_BOT[0],
            projects: Vec::new(),
            habit_sessions: Vec::new(),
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
