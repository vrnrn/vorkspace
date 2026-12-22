//! The session index holds only metadata. Transcripts load on demand.
use super::*;
use vorkspace_core::store::SessionSidebarMetadata;

#[derive(Clone, PartialEq)]
pub(super) struct SessionRecord {
    pub summary: Session,
    /// A missing lookup differs from a known session in its main checkout.
    pub checkout: Option<Option<String>>,
    pub draft: bool,
}

impl SessionRecord {
    pub fn worktree(&self) -> Option<&str> {
        self.checkout.as_ref().and_then(Option::as_deref)
    }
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
                        checkout: metadata.worktrees.get(&summary.id).cloned(),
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

    pub(super) fn set_session_worktree(
        &self,
        id: i64,
        path: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .session_record(id, cx)
            .is_some_and(|record| record.checkout.as_ref() != Some(&path))
        {
            self.edit_session_record(id, cx, |row| row.checkout = Some(path));
        }
    }

    #[cfg(test)]
    pub(super) fn seed_session_summary(&self, summary: Session, cx: &mut Context<Self>) {
        self.put_session_record(
            SessionRecord {
                summary,
                checkout: None,
                draft: false,
            },
            cx,
        );
    }
}
