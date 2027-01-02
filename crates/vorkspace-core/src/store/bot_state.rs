//! Where Bot state meets the store. The Bot types stay below it, so these live here.
use super::Store;
use crate::bot::{merge_roster_value, new_id, Roster, COLOR_CHIEF};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[path = "filesystem.rs"]
pub(crate) mod filesystem;

/// Where a new workspace's setup was left. Finishing or skipping removes it
/// from the workspace settings, and that removal is the last thing setup saves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SetupStep {
    #[default]
    Name,
    Chief,
}

impl Store {
    fn has_bot_roster(&self) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key='bot-roster')",
                [],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())
    }

    /// The first roster and its Home selection are one publication. An existing
    /// empty roster is deliberate, including after removing the last Bot.
    pub fn initialize_main_bot(&self, project: Option<&str>) -> Result<(), String> {
        if self.has_bot_roster()? {
            return Ok(());
        }
        let tx = self.write_transaction()?;
        if self.has_bot_roster()? {
            return Ok(());
        }
        let saved = self.ui_state()?;
        // Only a workspace nobody has used yet starts with the setup steps.
        // Every other one, including one without this field, is past them.
        let new = saved.is_none() && self.sessions()?.is_empty();
        let mut workspace = saved
            .map(|raw| serde_json::from_str::<serde_json::Value>(&raw))
            .transpose()
            .map_err(|error| format!("Cannot open the workspace settings: {error}"))?
            .unwrap_or_else(|| serde_json::json!({}));
        let fields = workspace
            .as_object_mut()
            .ok_or("Invalid workspace settings")?;
        if fields.contains_key("main_bot") {
            return Ok(());
        }
        let mut roster = Roster {
            filesystem: project.into_iter().map(String::from).collect(),
            ..Roster::default()
        };
        let mut chief = roster.draft();
        chief.name = "Chief".into();
        chief.shape = "hex".into();
        chief.color = COLOR_CHIEF;
        fields.insert("main_bot".into(), roster.create(chief)?.id.clone().into());
        if new {
            fields.insert("setup".into(), serde_json::json!(SetupStep::default()));
        }
        // A new identity has no session, work, or derived home to publish.
        self.save_setting(
            "bot-roster",
            &serde_json::to_string(&roster).map_err(|e| e.to_string())?,
        )?;
        self.save_ui_state(&workspace.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }
}

impl Roster {
    pub fn load(store: &Store) -> Result<Self, String> {
        let raw = store.setting("bot-roster")?;
        let roster = Self::decode(raw.as_deref())?;
        let mut ids = HashSet::new();
        for bot in &roster.bots {
            if !crate::bot::files::valid_id(&bot.id) || !ids.insert(&bot.id) {
                return Err("Cannot read Bot roster: invalid or duplicate Bot ID".into());
            }
        }
        Ok(roster.with_baseline(raw.map(Arc::new)))
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn save(&self, store: &Store) -> Result<(), String> {
        self.clone().save_snapshot(store).map(|_| ())
    }

    /// Returns the roster actually committed, including concurrent edits from
    /// other writers. The caller's queued snapshots keep their local baseline.
    pub fn save_snapshot(mut self, store: &Store) -> Result<Self, String> {
        self.sync_filesystem();
        let value = Arc::new(serde_json::to_string(&self).map_err(|e| e.to_string())?);
        let lineage = Arc::clone(&self.storage_baseline);
        let mut baseline = lineage.lock().map_err(|e| e.to_string())?;
        let tx = store.write_transaction()?;
        let current = store.setting("bot-roster")?;

        let (snapshot, encoded, previous) = if current.as_ref() == Some(value.as_ref()) {
            (self, Arc::clone(&value), None)
        } else {
            let previous = Self::decode(current.as_deref())?;
            // Ordered saves only need the previous roster for deletions and
            // the derived homes. Reconcile when another writer changed it.
            let merged = if current.as_ref() == baseline.as_deref() {
                None
            } else {
                self.merge(baseline.as_deref().map(String::as_str), &previous)?
            };
            let (mut snapshot, mut encoded) = if let Some(merged) = merged {
                let encoded = serde_json::to_string(&merged).map_err(|e| e.to_string())?;
                (merged, Arc::new(encoded))
            } else {
                (self, Arc::clone(&value))
            };
            if snapshot.retire_finished() {
                encoded = Arc::new(serde_json::to_string(&snapshot).map_err(|e| e.to_string())?);
            }
            let previous = if current.as_ref() == Some(encoded.as_ref()) {
                None
            } else {
                for old in &previous.bots {
                    let current = snapshot.get(&old.id);
                    if let Some(session) = old.session_id {
                        if current.and_then(|bot| bot.session_id) != Some(session) {
                            store.retire_chat_decisions(session)?;
                        }
                        if current.is_none() {
                            store.delete_bot_peer_evidence_session(session)?;
                        }
                    }
                    if current.is_none() {
                        tx.execute("DELETE FROM bot_documents WHERE bot_id=?1", [&old.id])
                            .map_err(|e| e.to_string())?;
                    }
                }
                store.save_setting("bot-roster", &encoded)?;
                Some(previous)
            };
            (snapshot, encoded, previous)
        };
        if let Some(previous) = &previous {
            store.sync_work_sessions(previous, &snapshot)?;
            store.index_bot_work(previous, &snapshot)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        *baseline = Some(value);
        drop(baseline);
        let snapshot = snapshot.with_baseline(Some(encoded));
        if let Some(previous) = previous {
            snapshot.refresh_changed_homes(store, &previous);
        }
        Ok(snapshot)
    }

    fn decode(raw: Option<&str>) -> Result<Self, String> {
        let mut roster: Self = raw
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| format!("Cannot read Bot roster: {e}"))?
            .unwrap_or_default();
        roster.sync_filesystem();
        Ok(roster)
    }

    fn with_baseline(mut self, raw: Option<Arc<String>>) -> Self {
        self.storage_baseline = Arc::new(Mutex::new(raw));
        self
    }

    fn merge(&self, base: Option<&str>, remote: &Self) -> Result<Option<Self>, String> {
        let as_value = |s: &Self| serde_json::to_value(s).map_err(|e| e.to_string());
        let base = match base {
            Some(raw) => serde_json::from_str(raw).map_err(|e| e.to_string())?,
            None => as_value(&Self::default())?,
        };
        let local = as_value(self)?;
        let merged = merge_roster_value(
            Some(&base),
            Some(&local),
            Some(&as_value(remote)?),
            "roster",
        )?
        .ok_or("Cannot remove the Bot roster")?;
        if merged == local {
            return Ok(None);
        }
        let mut next: Self = serde_json::from_value(merged).map_err(|e| e.to_string())?;
        next.sync_filesystem();
        Ok(Some(next))
    }

    // SESSION.md contains a runnable resume command with the assigned folders.
    // Only update that derived file after the assignment actually commits.
    fn refresh_changed_homes(&self, store: &Store, previous: &Self) {
        for bot in &self.bots {
            let Some(id) = bot.session_id else { continue };
            if previous.get(&bot.id).is_none_or(|old| {
                old.session_id != Some(id) || (old.projects == bot.projects && old.name == bot.name)
            }) {
                continue;
            }
            let saved = (|| {
                let Some(session) = store.session(id)? else {
                    return Ok(());
                };
                crate::bot::home::refresh_session(&root(store), bot, &session)
            })();
            if let Err(error) = saved {
                // The roster is already saved. Never retry it as a failed write.
                eprintln!("Could not update Bot SESSION.md: {error}");
            }
        }
    }

    /// Start a new editor with its own save lineage. Ordinary clones keep the
    /// same lineage for the editor's ordered in-flight saves.
    pub fn fork(&self) -> Self {
        self.clone()
            .with_baseline(self.storage_baseline.lock().unwrap().clone())
    }

    /// Incorporates committed changes while preserving this editor's local
    /// edits. Use the published snapshot directly, after all saves of this
    /// editor's lineage have completed.
    pub fn rebase_onto(&mut self, committed: &Self) -> Result<bool, String> {
        let remote = committed
            .storage_baseline
            .lock()
            .map_err(|e| e.to_string())?
            .clone();
        let merged = {
            let base = self.storage_baseline.lock().map_err(|e| e.to_string())?;
            if *base == remote {
                return Ok(false);
            }
            // Most publications come from Bots working, while nobody is
            // editing here. Without local edits there is nothing to merge.
            let encoded = serde_json::to_string(self).map_err(|e| e.to_string())?;
            if base.as_deref().is_some_and(|base| *base == encoded) {
                drop(base);
                self.bots.clone_from(&committed.bots);
                self.hidden_sessions.clone_from(&committed.hidden_sessions);
                self.filesystem.clone_from(&committed.filesystem);
                self.team_name.clone_from(&committed.team_name);
                self.team_defaults.clone_from(&committed.team_defaults);
                self.teams.clone_from(&committed.teams);
                *self.storage_baseline.lock().map_err(|e| e.to_string())? = remote;
                return Ok(true);
            }
            self.merge(base.as_deref().map(String::as_str), committed)?
        };
        let changed = merged.is_some();
        if let Some(next) = merged {
            *self = next;
        }
        *self.storage_baseline.lock().map_err(|e| e.to_string())? = remote;
        Ok(changed)
    }
}

pub fn root(store: &Store) -> PathBuf {
    store
        .data_dir()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("vorkspace-test-{}", new_id())))
        .join("bots")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(db: &Store) -> Option<serde_json::Value> {
        let raw = db.ui_state().unwrap().unwrap();
        let workspace: serde_json::Value = serde_json::from_str(&raw).unwrap();
        workspace.get("setup").cloned()
    }

    #[test]
    fn only_an_unused_workspace_starts_with_setup() {
        let store = || Store::test(Path::new(":memory:")).unwrap();
        let new = store();
        new.initialize_main_bot(None).unwrap();
        assert_eq!(setup(&new), Some("name".into()));
        let mut roster = Roster::load(&new).unwrap();
        let chief = &roster.bots[0];
        assert_eq!((chief.shape.as_str(), chief.color), ("hex", 0xe9e6df));
        // Teammates keep choosing from their own colors.
        let teammate = roster.draft();
        assert_eq!(teammate.shape, "circle");
        assert_eq!(teammate.color, crate::bot::COLORS_BOT[0]);
        // A later launch neither repeats nor advances setup, nor restyles Chief.
        roster.bots[0].shape = "tv".into();
        roster.bots[0].color = 0x459cf7;
        roster.save(&new).unwrap();
        new.initialize_main_bot(None).unwrap();
        assert_eq!(setup(&new), Some("name".into()));
        let chief = &Roster::load(&new).unwrap().bots[0];
        assert_eq!((chief.shape.as_str(), chief.color), ("tv", 0x459cf7));

        let with_settings = store();
        with_settings
            .save_ui_state(r#"{"preferences":{"sounds":false}}"#)
            .unwrap();
        with_settings.initialize_main_bot(None).unwrap();
        assert_eq!(setup(&with_settings), None);

        let with_session = store();
        with_session.create("codex", "/repo").unwrap();
        with_session.initialize_main_bot(None).unwrap();
        assert_eq!(setup(&with_session), None);

        let with_bots = store();
        Roster::default().save(&with_bots).unwrap();
        with_bots.initialize_main_bot(None).unwrap();
        assert!(with_bots.ui_state().unwrap().is_none());
    }
}
