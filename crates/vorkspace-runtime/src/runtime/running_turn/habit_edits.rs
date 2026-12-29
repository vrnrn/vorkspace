//! A scheduled check owns the input that started it. Only matching writes
//! witnessed by this runner may replace that input as the next baseline.
use super::*;
use std::{ops::RangeInclusive, path::Path, time::UNIX_EPOCH};
use vorkspace_core::{
    bot::habits::{self, FileChange},
    files::FileSnapshot,
};

pub(super) struct Edits {
    condition: FileChange,
    started: HashMap<String, Option<u64>>,
    writes: Vec<RangeInclusive<u64>>,
}

impl Edits {
    pub(super) fn for_run(bot: &BotContext, session: i64, key: &str) -> Option<Box<Self>> {
        let (id, at) = habits::submission_occurrence(session, key)?;
        let condition = habits::load(&bot.root, &bot.id)
            .ok()?
            .into_iter()
            .find(|h| {
                h.id == id && h.running_since == Some(at) && h.running_session == Some(session)
            })?
            .only_when_changed?;
        condition.in_flight.as_ref()?;
        condition.assigned_project(&bot.projects).ok()?;
        Some(Box::new(Self {
            condition,
            started: HashMap::new(),
            writes: Vec::new(),
        }))
    }

    /// Remember times only. Opening a remote folder from inside a streaming
    /// event would delay interrupts and the provider's next tool.
    pub(super) fn observe(&mut self, tool: &ToolCall, cwd: &Path, item_at: Option<u64>) {
        let Some(input) = self.condition.in_flight.as_ref() else {
            return;
        };
        let admitted = input.observed_at;
        let now = vorkspace_core::time::now_ms();
        let end = item_at
            .filter(|at| (admitted..=now).contains(at))
            .unwrap_or(now);
        if tool.state == ToolState::Running {
            self.started.entry(tool.id.clone()).or_insert(Some(end));
            return;
        }
        let start = match self.started.insert(tool.id.clone(), None) {
            // Some CLIs replay all completed items at the end of the turn.
            Some(None) => return,
            previous => previous.flatten(),
        };
        if let Some(start) = self.condition.write_start(tool, cwd, start) {
            self.writes.push(start..=end);
        }
    }

    pub(super) fn output(&self, store: &Database, now: u64) -> Option<FileSnapshot> {
        if self.writes.is_empty() {
            return None;
        }
        let projects = locked(store).ok()?.filesystem_roots().ok()?;
        self.condition.written_during(&projects, now, |modified| {
            modified.duration_since(UNIX_EPOCH).is_ok_and(|time| {
                let ms = time.as_millis() as u64;
                self.writes.iter().any(|range| range.contains(&ms))
            })
        })
    }
}

#[cfg(test)]
mod tests;
