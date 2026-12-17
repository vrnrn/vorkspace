//! Explains a refused turn save. A running turn saves against the history it
//! loaded; another writer can change that history first. The store remembers
//! where recent history writes came from, in memory only, and when a turn's
//! baseline check fails it appends one line to `diagnostics/history-refusals.jsonl`
//! naming the first differing row and those recent writers. No message text is
//! recorded: rows are described by role, flags, timestamps and length.
use super::{Store, TurnHistory};
use crate::transcript::Row;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::panic::Location;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Recent writes kept per conversation, enough to cover one refused turn.
const WRITES_PER_SESSION: usize = 16;
/// Conversations tracked at once; the least recently written one is dropped.
const SESSIONS: usize = 64;
/// The log rotates to a single previous file past this size.
const LOG_LIMIT: u64 = 512 * 1024;
const LOG_NAME: &str = "history-refusals.jsonl";
const PREVIOUS_LOG_NAME: &str = "history-refusals.1.jsonl";

struct HistoryWrite {
    at: u64,
    site: &'static Location<'static>,
}

#[derive(Default)]
struct Recent {
    sessions: HashMap<(String, String), VecDeque<HistoryWrite>>,
    order: VecDeque<(String, String)>,
}

fn recent() -> &'static Mutex<Recent> {
    static RECENT: OnceLock<Mutex<Recent>> = OnceLock::new();
    RECENT.get_or_init(Mutex::default)
}

impl Store {
    fn diagnostics_key(&self, id: i64) -> Option<(String, String)> {
        let session = self.persisted_session_id(id).ok()?;
        Some((self.path.to_string_lossy().into_owned(), session))
    }

    /// Record a history change for `id` at the caller's source location. Entry
    /// points carry `#[track_caller]`, so the site names the app code that
    /// asked for the write, such as a running turn or a chat view.
    #[track_caller]
    pub(super) fn note_history_write(&self, id: i64) {
        let site = Location::caller();
        let Some(key) = self.diagnostics_key(id) else {
            return;
        };
        let mut recent = recent().lock().unwrap_or_else(|e| e.into_inner());
        let Recent { sessions, order } = &mut *recent;
        if let Some(at) = order.iter().position(|k| *k == key) {
            order.remove(at);
        } else if order.len() >= SESSIONS {
            if let Some(old) = order.pop_front() {
                sessions.remove(&old);
            }
        }
        order.push_back(key.clone());
        let writes = sessions.entry(key).or_default();
        if writes.len() >= WRITES_PER_SESSION {
            writes.pop_front();
        }
        writes.push_back(HistoryWrite {
            at: crate::time::now_ms(),
            site,
        });
    }

    /// Append the reason a turn writer's baseline no longer matches. Failing
    /// to record is never an error for the caller; the refusal still stands.
    pub(super) fn record_history_refusal(
        &self,
        id: i64,
        operation: &str,
        writer: &TurnHistory,
        current_version: Option<(i64, i64)>,
        saved: &[Row],
    ) {
        let Some(root) = self.data_dir() else {
            return;
        };
        let entry = self.history_refusal(id, operation, writer, current_version, saved);
        if let Err(error) = append(&root.join("diagnostics"), &entry) {
            eprintln!("Could not record a refused history write: {error}");
        }
    }

    fn history_refusal(
        &self,
        id: i64,
        operation: &str,
        writer: &TurnHistory,
        current_version: Option<(i64, i64)>,
        saved: &[Row],
    ) -> Value {
        let saved_prints: Vec<_> = TurnHistory::fingerprints(saved).collect();
        let first = writer
            .rows
            .iter()
            .zip(&saved_prints)
            .position(|(a, b)| a != b)
            .or_else(|| {
                (writer.rows.len() != saved_prints.len())
                    .then(|| writer.rows.len().min(saved_prints.len()))
            });
        let describe = |at: usize| {
            saved.get(at).map(|row| {
                json!({"role": row.role, "first": row.first, "sentAt": row.sent_at,
                       "length": row.text.len(), "print": short(&saved_prints[at])})
            })
        };
        let key = self.diagnostics_key(id);
        let writes: Vec<Value> = key
            .and_then(|key| {
                let recent = recent().lock().unwrap_or_else(|e| e.into_inner());
                recent.sessions.get(&key).map(|writes| {
                    writes
                        .iter()
                        .map(|w| json!({"at": w.at, "site": format!("{}:{}", w.site.file(), w.site.line())}))
                        .collect()
                })
            })
            .unwrap_or_default();
        json!({
            "at": crate::time::now_ms(),
            "session": self.persisted_session_id(id).ok(),
            "operation": operation,
            "writerVersion": writer.version,
            "currentVersion": current_version,
            "writerRows": writer.rows.len(),
            "savedRows": saved.len(),
            "firstDifference": first.map(|at| json!({
                "row": at,
                "writerPrint": writer.rows.get(at).map(short),
                "saved": describe(at),
                "savedBefore": at.checked_sub(1).and_then(describe),
            })),
            "recentWrites": writes,
        })
    }
}

fn short(print: &[u8; 32]) -> String {
    print[..6].iter().map(|b| format!("{b:02x}")).collect()
}

fn append(dir: &Path, entry: &Value) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    let path = dir.join(LOG_NAME);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        std::fs::rename(&path, dir.join(PREVIOUS_LOG_NAME))?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut line = serde_json::to_vec(entry).map_err(std::io::Error::other)?;
    line.push(b'\n');
    options.open(path)?.write_all(&line)
}
