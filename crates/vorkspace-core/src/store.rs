//! Persistence for sessions, agent execution, and application state.
mod agent_configuration;
#[cfg(test)]
mod database_tests;
pub use crate::database::{initialization_file, DATA_FORMAT};
pub use agent_configuration::ProviderSource;
mod app_commands;
pub use app_commands::AppCommandAdmission;
mod attachments;
mod bot_documents;
mod bot_evidence;
mod bot_main;
pub use bot_evidence::{BotEvidenceSource, BotWorkEvidence};
pub use bot_main::team::{HireDecision, HireProposal, Team, TeamSize};
mod bot_goals;
pub use bot_goals::{
    is_bot_goal_message, BotGoal, BotGoalApprovedExcerpt, BotGoalDispatch, BotGoalDraft,
    BotGoalMember, BotGoalMemberStatus, BotGoalReadPage, BotGoalState, BotGoalView,
};
mod bot_work;
mod work;
pub use bot_work::{
    BotRequestCursor, BotRequestPage, BotRequestProgress, BotRequestSummary, BotWorkDelivery,
    BotWorkKind, BotWorkPage, BotWorkRecord,
};
pub(crate) mod bot_state;

pub use bot_state::root as bot_root;
mod composer_draft;
pub use composer_draft::ComposerDraft;
mod local_submissions;
pub use local_submissions::{
    SubmissionClaim, SubmissionInput, SubmissionOwner, SubmissionReceipt, SubmissionReservation,
};

mod peer_history;
mod session_folders;
mod session_metadata;
pub use session_metadata::SessionSidebarMetadata;
mod history_diagnostics;
mod sessions;
pub use sessions::project;
pub use sessions::{IndexedHistoryCursor, IndexedHistoryPage};
mod turn_history;
pub use turn_history::{Prompt, TurnHistory};

use crate::transcript::{Row, Transcript};
use rusqlite::{params, Connection};
use std::{cell::RefCell, collections::HashMap, path::Path};

pub use crate::session::Session;

pub type Database = std::sync::Arc<std::sync::Mutex<Store>>;

pub fn locked(store: &Database) -> Result<std::sync::MutexGuard<'_, Store>, String> {
    store
        .lock()
        .map_err(|_| "Native session store unavailable".into())
}

fn data_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("PRAGMA data_version", [], |row| row.get(0))
}

/// Another process can still own the turn even when this window is idle.
#[derive(Debug)]
pub enum CardDelivery {
    WaitingForTurn,
    Current,
    Posted(AppendedCards),
}

/// The committed suffix lets an up-to-date reader append without reloading a chat.
#[derive(Debug)]
pub struct AppendedCards {
    pub from: i64,
    pub to: i64,
    pub start: usize,
    pub rows: Vec<Row>,
}

/// Rows, historical turn metadata, and revision from one local read snapshot.
pub struct LoadedHistory {
    pub transcript: Transcript,
    pub turns: std::collections::HashMap<usize, crate::agent::TurnInfo>,
    /// A damaged preference record must still leave saved messages readable.
    pub settings: Result<Option<crate::agent::Settings>, String>,
    /// Binding from the same scalar observation, available when preferences decode.
    pub binding: Option<LocalAgentBinding>,
    pub revision: i64,
}

/// The local provider thread observed with its conversation preferences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAgentBinding {
    pub project: String,
    pub provider: String,
    pub provider_id: Option<String>,
}

pub struct Store {
    conn: Connection,
    path: std::path::PathBuf,
    schema_cookie: std::cell::Cell<i64>,
    loaded_revisions: RefCell<HashMap<i64, i64>>,
    read_only: bool,
    #[cfg(any(test, feature = "test-support"))]
    setting_write_failure: RefCell<Option<(String, String)>>,
    project_deletions: std::collections::HashSet<String>,
    #[cfg(any(test, feature = "test-support"))]
    test_directory: Option<std::sync::Arc<tempfile::TempDir>>,
}
impl Store {
    /// Runtime admission guard held until the project deletion publishes its result.
    pub fn begin_project_deletion(&mut self, path: &str) -> Result<(), String> {
        let key = crate::files::path_key(path);
        if !self.project_deletions.insert(key) {
            return Err("Folder removal is already in progress.".into());
        }
        Ok(())
    }
    pub fn end_project_deletion(&mut self, path: &str) {
        self.project_deletions.remove(&crate::files::path_key(path));
    }
    fn check_project_creation(&self, path: &str) -> Result<(), String> {
        let key = crate::files::path_key(path);
        if self.project_deletions.iter().any(|root| {
            std::path::Path::new(&key).starts_with(std::path::Path::new(root))
                || match (std::fs::canonicalize(&key), std::fs::canonicalize(root)) {
                    (Ok(path), Ok(root)) => path.starts_with(root),
                    _ => false,
                }
        }) {
            return Err("This folder is being removed. Try again afterward.".into());
        }
        Ok(())
    }
    /// SQLite changes this connection-local value when another connection commits.
    pub fn data_version(&self) -> Result<i64, String> {
        data_version(&self.conn).map_err(|e| e.to_string())
    }

    /// The selected desktop or isolated-development database.
    pub fn database_path(&self) -> &Path {
        &self.path
    }
    pub fn data_dir(&self) -> Option<&Path> {
        (self.path != Path::new(":memory:"))
            .then(|| self.path.parent())
            .flatten()
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_context_usage(&self, id: i64, usage: &crate::context::Usage) -> Result<(), String> {
        self.update_session(
            "UPDATE sessions SET context_used=?2,context_window=?3 WHERE id=?1",
            params![id, usage.used, usage.window],
        )
    }
    pub fn save_ui_state(&self, state: &str) -> Result<(), String> {
        self.save_ui_state_with_hires(state).map(drop)
    }
    pub fn sessions(&self) -> Result<Vec<Session>, String> {
        let mut sessions = self.read_sessions()?;
        sessions.sort_by_key(|session| {
            (
                std::cmp::Reverse(session.updated_at),
                std::cmp::Reverse(session.id),
            )
        });
        Ok(sessions)
    }

    pub fn load_local_history(&self, session: i64) -> Result<LoadedHistory, String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let revision = self.session_history_revision(session)?;
        let (binding, settings) = {
            match self.agent_configuration(session) {
                Ok(Some((binding, settings))) => (Some(binding), Ok(Some(settings))),
                Ok(None) => (None, Ok(None)),
                Err(error) => (None, Err(error)),
            }
        };
        let mut turns = Default::default();
        let transcript = self.project_history(session, Some(&mut turns))?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(LoadedHistory {
            transcript,
            turns,
            settings,
            binding,
            revision,
        })
    }

    #[track_caller]
    pub fn write_rows(&mut self, session: i64, start: usize, rows: &[Row]) -> Result<(), String> {
        self.write_history_rows(self.write_transaction()?, session, start, rows, None, None)
    }
    /// Deletes the conversation and its settings.
    pub fn delete(&mut self, id: i64) -> Result<(), String> {
        self.delete_checked(id)
    }
    pub fn provider_id(&self, id: i64, provider_id: &str) -> Result<(), String> {
        self.update_session(
            "UPDATE sessions SET provider_session_id=?2 WHERE id=?1",
            params![id, provider_id],
        )
    }

    pub fn title(&self, id: i64, title: &str) -> Result<(), String> {
        self.update_session(
            "UPDATE sessions SET title=?2 WHERE id=?1",
            params![id, title],
        )
    }
}

#[cfg(test)]
mod tests;
