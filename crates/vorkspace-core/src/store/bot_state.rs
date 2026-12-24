//! Where Bot state meets the store. The Bot types stay below it, so these live here.
use super::Store;
use crate::bot::{merge_roster_value, new_id, Roster};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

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
    pub fn save_snapshot(self, store: &Store) -> Result<Self, String> {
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
            let (snapshot, encoded) = if let Some(merged) = merged {
                let encoded = serde_json::to_string(&merged).map_err(|e| e.to_string())?;
                (merged, Arc::new(encoded))
            } else {
                (self, Arc::clone(&value))
            };
            let previous = if current.as_ref() == Some(encoded.as_ref()) {
                None
            } else {
                for removed in previous
                    .bots
                    .iter()
                    .filter(|old| snapshot.get(&old.id).is_none())
                {
                    tx.execute("DELETE FROM bot_documents WHERE bot_id=?1", [&removed.id])
                        .map_err(|e| e.to_string())?;
                }
                store.save_setting("bot-roster", &encoded)?;
                Some(previous)
            };
            (snapshot, encoded, previous)
        };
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
        let roster = raw
            .map(serde_json::from_str)
            .transpose()
            .map_err(|e| format!("Cannot read Bot roster: {e}"))?
            .unwrap_or_default();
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
        serde_json::from_value(merged)
            .map(Some)
            .map_err(|e| e.to_string())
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
