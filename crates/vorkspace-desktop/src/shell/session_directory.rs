//! The session index holds only metadata. Transcripts load on demand.
use super::*;
use vorkspace_core::store::SessionSidebarMetadata;

#[derive(Clone, PartialEq)]
pub(super) struct SessionRecord {
    pub summary: Session,
    pub draft: bool,
}

#[derive(Default)]
pub(super) struct SessionDirectory {
    rows: HashMap<i64, SessionRecord>,
    order: Vec<i64>,
}

impl SessionDirectory {
    pub(super) fn new(
        sessions: &[Session],
        metadata: &SessionSidebarMetadata,
        internal: &HashSet<i64>,
    ) -> Self {
        let mut directory = Self::default();
        for summary in sessions.iter().filter(|row| !internal.contains(&row.id)) {
            directory.order.push(summary.id);
            directory.set(summary.clone(), metadata.drafts.contains(&summary.id));
        }
        directory
    }

    pub(super) fn ordered(&self) -> &[i64] {
        &self.order
    }

    pub(super) fn summaries(&self) -> impl ExactSizeIterator<Item = &Session> {
        self.rows.values().map(|row| &row.summary)
    }

    pub(super) fn get(&self, id: i64) -> Option<&SessionRecord> {
        self.rows.get(&id)
    }

    pub(super) fn set(&mut self, summary: Session, draft: bool) {
        self.rows
            .insert(summary.id, SessionRecord { summary, draft });
    }

    pub(super) fn edit(&mut self, id: i64, edit: impl FnOnce(&mut SessionRecord)) {
        if let Some(record) = self.rows.get_mut(&id) {
            edit(record);
        }
    }

    pub(super) fn track(&mut self, id: i64) {
        if !self.order.contains(&id) {
            self.order.push(id);
        }
    }

    pub(super) fn promote(&mut self, id: i64) {
        self.order.retain(|&other| other != id);
        self.order.insert(0, id);
    }

    pub(super) fn remove(&mut self, ids: &HashSet<i64>) {
        for id in ids {
            self.rows.remove(id);
        }
        self.order.retain(|id| !ids.contains(id));
    }
}

impl Shell {
    pub(super) fn session_summary<'a>(&'a self, id: i64, cx: &'a App) -> Option<&'a Session> {
        self.directory
            .get(id)
            .map(|record| &record.summary)
            .or_else(|| self.sessions.get(&id).map(|view| &view.read(cx).summary))
    }

    pub(super) fn has_session(&self, id: i64, cx: &App) -> bool {
        self.session_summary(id, cx).is_some()
    }
}
