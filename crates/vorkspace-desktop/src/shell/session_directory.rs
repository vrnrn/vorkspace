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
    pub rows: HashMap<i64, SessionRecord>,
}

impl SessionDirectory {
    pub(super) fn new(
        sessions: &[Session],
        metadata: &SessionSidebarMetadata,
        internal: &HashSet<i64>,
    ) -> Self {
        let rows = sessions
            .iter()
            .filter(|row| !internal.contains(&row.id))
            .map(|summary| {
                (
                    summary.id,
                    SessionRecord {
                        summary: summary.clone(),
                        draft: metadata.drafts.contains(&summary.id),
                    },
                )
            })
            .collect();
        Self { rows }
    }
}

impl Shell {
    pub(super) fn session_record<'a>(&'a self, id: i64, cx: &'a App) -> Option<&'a SessionRecord> {
        self.directory.read(cx).rows.get(&id)
    }

    pub(super) fn session_summary<'a>(&'a self, id: i64, cx: &'a App) -> Option<&'a Session> {
        self.session_record(id, cx)
            .map(|record| &record.summary)
            .or_else(|| self.sessions.get(&id).map(|view| &view.read(cx).summary))
    }

    pub(super) fn has_session(&self, id: i64, cx: &App) -> bool {
        self.session_summary(id, cx).is_some()
    }

    pub(super) fn put_session_record(&self, record: SessionRecord, cx: &mut Context<Self>) {
        self.directory.update(cx, |directory, _| {
            directory.rows.insert(record.summary.id, record);
        });
    }

    pub(super) fn edit_session_record(
        &self,
        id: i64,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut SessionRecord),
    ) {
        self.directory.update(cx, |directory, _| {
            if let Some(record) = directory.rows.get_mut(&id) {
                edit(record);
            }
        });
    }
}
