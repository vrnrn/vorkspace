//! Streaming rows flush at a bounded cadence. Delivery and settlement flush immediately.
use super::*;
use std::time::Instant;
// SQLite stores each message as a block. Reattaching reads the runner's
// current in-memory tail, even between these ordinary text checkpoints.
// Every save rewrites several index and bookkeeping pages however little text is
// new, so the interval decides how much a streaming turn writes to disk. It is
// also how much displayed text a runner crash can lose.
const SAVE_INTERVAL: Duration = Duration::from_secs(3);
pub(super) struct PendingSave {
    from: Option<usize>,
    context_dirty: bool,
    last_flush: Instant,
    pub(super) writer: Option<vorkspace_core::store::TurnHistory>,
}
impl PendingSave {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            from: None,
            context_dirty: false,
            last_flush: now,
            writer: None,
        }
    }
    pub(super) fn changed(&mut self, row: usize) {
        self.from = Some(self.from.map_or(row, |old| old.min(row)));
    }
    pub(super) fn context_changed(&mut self) {
        self.context_dirty = true;
    }
    pub(super) fn due(&self, boundary: bool, now: Instant) -> bool {
        (self.from.is_some() || self.context_dirty)
            && (boundary || now.saturating_duration_since(self.last_flush) >= SAVE_INTERVAL)
    }
    pub(super) fn flush(
        &mut self,
        store: &Database,
        source: &vorkspace_core::store::ProviderSource,
        transcript: &Transcript,
        context: &vorkspace_core::context::Usage,
        now: Instant,
    ) -> Result<(), String> {
        if self.from.is_none() && !self.context_dirty {
            return Ok(());
        }
        // Bound retries even if storage remains unavailable during a stream.
        self.last_flush = now;
        let store = locked(store)?;
        if let Some(from) = self.from {
            self.write(&store, source.session, from, &transcript.rows, None)?;
            self.from = None;
        }
        if self.context_dirty {
            store.save_context_usage_if_owner(source, context)?;
        }
        self.context_dirty = false;
        Ok(())
    }
    pub(super) fn unsaved_rows(&self) -> bool {
        self.from.is_some()
    }

    pub(super) fn write(
        &mut self,
        store: &Store,
        session: i64,
        from: usize,
        rows: &[Row],
        prompt: Option<vorkspace_core::store::Prompt<'_>>,
    ) -> Result<(), String> {
        let writer = self.writer.as_mut().ok_or("No active history writer")?;
        store.write_turn_rows(session, from, rows, prompt, writer)
    }
    pub(super) fn receipt(
        &mut self,
        store: &Database,
        session: i64,
        at: usize,
        info: vorkspace_core::agent::TurnInfo,
    ) -> Result<(), String> {
        let writer = self.writer.as_mut().ok_or("No active history writer")?;
        locked(store)?.save_turn_info(session, writer.offset + at, &info, writer)
    }
    pub(super) fn accept(
        &mut self,
        store: &Database,
        session: i64,
        from: usize,
        transcript: &Transcript,
        prompt: vorkspace_core::store::Prompt<'_>,
        now: Instant,
    ) -> Result<(), String> {
        let from = self.from.map_or(from, |old| old.min(from));
        self.last_flush = now;
        self.write(
            &*locked(store)?,
            session,
            from,
            &transcript.rows,
            Some(prompt),
        )?;
        self.from = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
