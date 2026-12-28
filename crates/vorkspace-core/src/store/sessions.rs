//! Session identity, persistence, and transcript projection.
mod agent;
pub(super) mod blocks;
mod history_window;
mod incremental;
pub use history_window::{IndexedHistoryCursor, IndexedHistoryPage};
mod receipts;
#[cfg(test)]
use receipts::project_turns;
use receipts::{record_projected_turn, turn_key};
mod search;
mod settings;
#[cfg(any(test, feature = "test-support"))]
mod test_support;
#[cfg(test)]
mod tests;

use super::{LocalAgentBinding, Session, Store, TurnHistory};
use crate::{
    agent::Settings,
    context::Usage,
    transcript::{Row, Transcript},
};
#[cfg(test)]
use rusqlite::Connection;
use rusqlite::{params, OptionalExtension};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn sql<T>(result: rusqlite::Result<T>) -> Result<T, String> {
    result.map_err(|e| e.to_string())
}
#[cfg(test)]
thread_local! {
    static HISTORY_READ_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HISTORY_ENCODE_BYTES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, String> {
    #[cfg(test)]
    HISTORY_READ_BYTES.with(|count| count.set(count.get() + raw.len()));
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
pub(super) fn encode<T: serde::Serialize>(value: &T) -> Result<String, String> {
    let encoded = serde_json::to_string(value).map_err(|e| e.to_string())?;
    #[cfg(test)]
    HISTORY_ENCODE_BYTES.with(|count| count.set(count.get() + encoded.len()));
    Ok(encoded)
}
/// `sessions.archived` is left alone: older versions wrote it and still read it.
fn read_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        id: row.get(0)?,
        title: row.get(1)?,
        provider: row.get(2)?,
        cwd: row.get(3)?,
        provider_id: row.get(4)?,
        updated_at: row.get::<_, i64>(5)?.max(0) as u64,
        has_messages: row.get(6)?,
        pinned: row.get(7)?,
    })
}

impl Store {
    pub fn open_vorkspace(path: &Path) -> Result<Self, String> {
        Self::open_database(path, crate::database::Access::Create)
    }
    pub fn open_existing(path: &Path) -> Result<Self, String> {
        Self::open_database(path, crate::database::Access::Existing)
    }
    /// Live data can be published before its next checkpoint. Keep the
    /// provider's interrupt loop responsive while another writer holds SQLite.
    pub fn begin_streaming(&self) -> Result<(), String> {
        sql(self.conn.busy_timeout(std::time::Duration::from_millis(24)))
    }

    /// Only the runner's per-turn connection uses this policy, after the
    /// provider has finished. Wait for SQLite's other writer without giving
    /// up a detached reply or resubmitting anything to the provider.
    pub fn begin_settlement(&self) -> Result<(), String> {
        sql(self.conn.busy_handler(Some(|tries| {
            let delay = [8, 16, 32, 64, 128, 250]
                .get(tries as usize)
                .copied()
                .unwrap_or(500);
            std::thread::sleep(std::time::Duration::from_millis(delay));
            true
        })))
    }

    pub fn read_vorkspace(path: &Path) -> Result<Self, String> {
        Self::open_database(path, crate::database::Access::ReadOnly)
    }
    fn open_database(path: &Path, access: crate::database::Access) -> Result<Self, String> {
        use crate::database::{open, Access};
        let path = if path == Path::new(":memory:") {
            path.to_owned()
        } else {
            std::path::absolute(path).map_err(|error| error.to_string())?
        };
        let read_only = matches!(access, Access::ReadOnly);
        let conn = open(&path, access)?;
        let cookie = sql(conn.pragma_query_value(None, "schema_version", |row| row.get(0)))?;
        let store = Self {
            conn,
            path,
            #[cfg(any(test, feature = "test-support"))]
            test_directory: None,
            schema_cookie: std::cell::Cell::new(cookie),
            loaded_revisions: Default::default(),
            read_only,
            #[cfg(any(test, feature = "test-support"))]
            setting_write_failure: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            fixture_folders: Default::default(),
        };
        Ok(store)
    }
    /// Recheck after acquiring the writer, since another launch may have
    /// opened the same fresh database since the initial workspace read.
    pub fn initial_sessions(&self, cwd: &str) -> Result<Vec<Session>, String> {
        let tx = self.write_transaction()?;
        let mut sessions = self.sessions()?;
        if sessions.is_empty() {
            sessions.push(self.create("codex", cwd)?);
        }
        sql(tx.commit())?;
        Ok(sessions)
    }

    /// Reserve database-wide checks for the explicit diagnostic command.
    pub fn check_data(&self) -> Result<usize, String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        let result: String = sql(tx.query_row("PRAGMA quick_check(1)", [], |row| row.get(0)))?;
        if result != "ok" {
            return Err(result);
        }
        if sql(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_foreign_key_check)",
            [],
            |row| row.get::<_, bool>(0),
        ))? {
            return Err("An entry refers to a missing record.".into());
        }
        sql(tx.query_row("SELECT count(*) FROM sessions", [], |row| row.get(0)))
    }
    pub(super) fn write_transaction(&self) -> Result<rusqlite::Transaction<'_>, String> {
        self.require_writable()?;
        sql(rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        ))
    }

    pub(super) fn require_writable(&self) -> Result<(), String> {
        if self.read_only {
            Err("This vorkspace store is read-only".into())
        } else {
            Ok(())
        }
    }
    pub(super) fn update_session(
        &self,
        statement: &str,
        values: impl rusqlite::Params,
    ) -> Result<(), String> {
        self.require_writable()?;
        if sql(self.conn.execute(statement, values))? != 1 {
            return Err("Session no longer exists".into());
        }
        Ok(())
    }

    pub(super) fn read_sessions(&self) -> Result<Vec<Session>, String> {
        let mut query = sql(self.conn.prepare(
            "SELECT id,title,harness,cwd,provider_session_id,updated_at,has_messages,pinned
             FROM sessions",
        ))?;
        let rows = sql(query.query_map([], read_session))?;
        sql(rows.collect())
    }

    pub fn session(&self, id: i64) -> Result<Option<Session>, String> {
        sql(self
            .conn
            .query_row(
                "SELECT id,title,harness,cwd,provider_session_id,updated_at,has_messages,pinned
             FROM sessions WHERE id=?1",
                [id],
                read_session,
            )
            .optional())
    }
    pub fn create(&self, provider: &str, cwd: &str) -> Result<Session, String> {
        self.create_configured(provider, cwd, None, &Settings::default())
    }

    pub fn create_configured(
        &self,
        provider: &str,
        cwd: &str,
        title: Option<&str>,
        settings: &Settings,
    ) -> Result<Session, String> {
        self.require_writable()?;
        let label = crate::kind::Kind::require(provider)?.label();
        let now = crate::time::now_ms().min(i64::MAX as u64) as i64;
        let title = title
            .map(str::to_owned)
            .unwrap_or_else(|| format!("New {label} session"));
        let preferences = encode(settings)?;
        let id = sql(self.conn.query_row(
            "INSERT INTO sessions(cwd,harness,title,created_at,updated_at,preferences)
             VALUES(?1,?2,?3,?4,?4,?5) RETURNING id",
            params![cwd, provider, title, now, preferences],
            |row| row.get(0),
        ))?;
        Ok(Session {
            id,
            title,
            provider: provider.into(),
            cwd: cwd.into(),
            provider_id: None,
            has_messages: false,
            updated_at: now as u64,
            pinned: false,
        })
    }
    pub fn context_usage(&self, id: i64) -> Result<Option<Usage>, String> {
        let (used, window) = sql(self.conn.query_row(
            "SELECT context_used,context_window FROM sessions WHERE id=?1",
            [id],
            |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, Option<i64>>(1)?)),
        ))?;
        Ok(used.filter(|u| *u >= 0).map(|used| Usage {
            used: used as u64,
            window: window.filter(|w| *w > 0).map(|w| w as u64),
        }))
    }
    pub(super) fn change_provider(&self, id: i64, provider: &str) -> Result<(), String> {
        crate::kind::Kind::require(provider)?;
        self.require_writable()?;
        sql(self.conn.execute(
            "UPDATE sessions SET harness=?2,provider_session_id=NULL,context_used=NULL,context_window=NULL,preferences='{}' WHERE id=?1 AND harness<>?2",
            params![id, provider],
        ))?;
        Ok(())
    }
    /// Replace a session title only when its stored value matches the expected title.
    pub fn replace_title(&self, id: i64, expected: &str, title: &str) -> Result<bool, String> {
        self.require_writable()?;
        sql(self.conn.execute(
            "UPDATE sessions SET title=?3 WHERE id=?1 AND title=?2",
            params![id, expected, title],
        ))
        .map(|n| n == 1)
    }
    pub fn set_pinned(&self, ids: &[i64], pinned: bool) -> Result<(), String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        for id in ids {
            self.update_session(
                "UPDATE sessions SET pinned=?2 WHERE id=?1",
                params![id, pinned],
            )?;
        }
        sql(tx.commit())
    }
    pub(crate) fn draft_sessions(&self) -> Result<HashSet<i64>, String> {
        let mut query = sql(self.conn.prepare("SELECT session_id FROM unsent_drafts"))?;
        let ids = sql(query.query_map([], |row| row.get(0)))?;
        sql(ids.collect())
    }
    pub fn ui_state(&self) -> Result<Option<String>, String> {
        self.setting("workspace")
    }
    pub(crate) fn delete_checked(&self, id: i64) -> Result<(), String> {
        let tx = self.write_transaction()?;
        self.delete_sessions(tx, &[id])
    }

    pub(super) fn delete_sessions(
        &self,
        tx: rusqlite::Transaction<'_>,
        ids: &[i64],
    ) -> Result<(), String> {
        let mut projects = HashMap::<String, Vec<i64>>::new();
        let mut linked = false;
        for &id in ids {
            if self.local_turn_active(id)? {
                return Err(
                    "Stop the active turn before removing its conversation or folder.".into(),
                );
            }
            if let Some(project) = sql(tx
                .query_row("SELECT cwd FROM sessions WHERE id=?1", [id], |row| {
                    row.get(0)
                })
                .optional())?
            {
                projects.entry(project).or_default().push(id);
            }
            self.delete_local_submissions(id)?;
            linked |= self.delete_session_settings(id)?;
            sql(tx.execute("DELETE FROM sessions WHERE id=?1", [id]))?;
        }
        if linked {
            self.prune_empty_bot_requests()?;
        }
        for (project, ids) in projects {
            self.remove_folder_members(&project, &ids)?;
        }
        sql(tx.commit())?;
        for id in ids {
            self.loaded_revisions.borrow_mut().remove(id);
        }
        Ok(())
    }
}
