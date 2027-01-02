//! Durable work in Vorkspace. A session is one way of making progress on a
//! ticket. Finishing or removing a conversation never closes its ticket.
use crate::bot_model::RequestOrigin;
use serde::{Deserialize, Serialize};
/// Bot ID, committed session and the prompt taken from its queue.
pub type ReadySession = (String, crate::bot_model::BotTask, String);

/// Canonical task numbers have no sign, padding or path suffix.
pub fn is_ticket_id(id: &str) -> bool {
    id.strip_prefix("T-")
        .is_some_and(|number| !number.starts_with(['0', '+']) && number.parse::<u64>().is_ok())
}

/// The Start button sends only the generated ID. The Bot reads the saved
/// requirements from the ticket, so edits do not leave a stale prompt.
pub fn start_request(id: &str) -> String {
    format!("Please start {id}. Work from the requirements on that ticket and let me know what you tested.")
}

/// The confirmed source of a teammate's reply. Recovery and interrupted
/// turns never claim an ordinary startup acknowledgement.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReplySource {
    pub end_row: Option<usize>,
    pub revision: Option<i64>,
    pub completed: bool,
}

/// Sessions and teammate assignments one message from the user can start.
/// Working limits bound how many run at once, not how long this goes on.
pub const RUNS_PER_REQUEST: i64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionLimits {
    pub global: usize,
    pub per_bot: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            global: 6,
            per_bot: 3,
        }
    }
}

impl ExecutionLimits {
    pub fn validate(self) -> Result<Self, String> {
        if !(1..=64).contains(&self.global) || !(1..=64).contains(&self.per_bot) {
            return Err("Choose between 1 and 64 working sessions.".into());
        }
        Ok(self)
    }
}

macro_rules! choices {
    ($name:ident, $count:expr, $($variant:ident => $id:literal, $label:literal);+ $(;)?) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Hash, PartialOrd, Ord)]
        pub enum $name {
            $(#[serde(rename = $id)] $variant),+
        }
        impl $name {
            pub const ALL: [Self; $count] = [$(Self::$variant),+];
            pub fn id(self) -> &'static str {
                match self { $(Self::$variant => $id),+ }
            }
            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
        }
    }
}

choices!(Status, 7,
    Todo => "todo", "To do";
    InProgress => "in-progress", "In progress";
    Blocked => "blocked", "Blocked";
    NeedsInput => "needs-input", "Needs input";
    InReview => "in-review", "In review";
    Done => "done", "Done";
    Cancelled => "cancelled", "Cancelled";
);

choices!(Priority, 4,
    Low => "low", "Low";
    Normal => "normal", "Normal";
    High => "high", "High";
    Urgent => "urgent", "Urgent";
);

impl Status {
    pub fn closed(self) -> bool {
        matches!(self, Self::Done | Self::Cancelled)
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub tickets: Vec<Ticket>,
    pub epics: Vec<Epic>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Epic {
    pub id: String,
    pub title: String,
    pub description: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub revision: u64,
    pub origin: Option<RequestOrigin>,
    /// Absent for the first team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub id: String,
    /// The owner's team, which outlasts an archived owner. Absent for the
    /// first team.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    pub title: String,
    pub description: String,
    pub owner: String,
    pub epic: Option<String>,
    pub status: Status,
    pub priority: Priority,
    pub criteria: Vec<String>,
    pub dependencies: Vec<String>,
    pub artifacts: Vec<String>,
    /// Saved as separate rows, so a note never rewrites the history and a
    /// list never reads it. Filled in only where the history is needed.
    #[serde(skip)]
    pub log: Vec<Entry>,
    /// How many log entries exist, including those not loaded here.
    #[serde(default)]
    pub entries: u64,
    #[serde(skip)]
    pub(crate) unsaved: usize,
    pub sessions: Vec<WorkSession>,
    pub created_at: u64,
    pub updated_at: u64,
    /// Counts edits to the fields above the log, so an open editor is only
    /// interrupted by something it could overwrite.
    pub revision: u64,
    pub origin: Option<RequestOrigin>,
    /// Where the status returns once an open question is answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_from: Option<Status>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    pub actor: String,
    pub text: String,
    pub session: Option<i64>,
    /// The owner's chat can report on several sessions at once. Keep its
    /// prose separate from the state changes of an individual session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_from: Option<i64>,
}

impl Entry {
    pub(crate) const REPORT_PREVIEW_CHARS: usize = 2048;

    pub fn long_report(&self) -> bool {
        self.report_from.is_some()
            && self.text.len() > Self::REPORT_PREVIEW_CHARS
            && self.text.chars().nth(Self::REPORT_PREVIEW_CHARS).is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSession {
    pub id: i64,
    pub bot: String,
    pub title: String,
    pub provider: String,
    pub state: String,
}

impl WorkSession {
    pub fn active(&self) -> bool {
        matches!(self.state.as_str(), "Queued" | "Running")
    }
}

impl Ticket {
    /// The board asks the owner to begin work. Additional sessions on a
    /// running task are coordinated by the owner in the original conversation.
    pub fn can_start(&self) -> bool {
        match self.status {
            Status::Todo => !self.sessions.iter().any(WorkSession::active),
            Status::InProgress => self
                .sessions
                .iter()
                .all(|s| matches!(s.state.as_str(), "Failed" | "Stopped" | "Removed")),
            _ => false,
        }
    }

    /// Why a queued session on this ticket cannot start yet.
    pub fn waiting_on(&self, tickets: &[Ticket]) -> Option<String> {
        match self.status {
            Status::Blocked => return Some(format!("{} is blocked", self.id)),
            Status::NeedsInput => return Some("Waiting for your reply".into()),
            _ => {}
        }
        self.waiting_on_dependency(tickets)
    }

    /// A dependency must be complete before a task can start or close.
    pub fn waiting_on_dependency(&self, tickets: &[Ticket]) -> Option<String> {
        self.dependencies.iter().find_map(|id| {
            match tickets.iter().find(|t| t.id == *id).map(|t| t.status) {
                Some(Status::Done) => None,
                Some(Status::Cancelled) => Some(format!(
                    "{id} was cancelled. Remove it from this task’s dependencies"
                )),
                _ => Some(format!("Waiting on {id}")),
            }
        })
    }

    pub(crate) fn append(&mut self, actor: &str, text: String, session: Option<i64>) {
        self.record(actor, text, session, None);
    }

    pub(crate) fn append_report(&mut self, actor: &str, text: String, chat: Option<i64>) {
        self.record(actor, text, None, chat);
    }

    fn record(
        &mut self,
        actor: &str,
        text: String,
        session: Option<i64>,
        report_from: Option<i64>,
    ) {
        self.updated_at = crate::time::now_ms().max(self.updated_at.saturating_add(1));
        self.log.push(Entry {
            at: self.updated_at,
            actor: actor.to_owned(),
            text,
            session,
            report_from,
        });
        self.entries += 1;
        self.unsaved += 1;
    }
}
