//! Release inactive transcript payloads while the composer and provider live on.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ReadState {
    #[default]
    Idle,
    Reading,
    Failed,
}

type Receipts = std::collections::HashMap<usize, vorkspace_core::agent::TurnInfo>;
pub(super) enum InitialHistory {
    Complete(crate::transcript::PreparedHistory, Receipts),
    Window(
        Box<vorkspace_core::store::IndexedHistoryPage>,
        crate::transcript::PreparedHistory,
    ),
}
pub(super) enum InitialRows {
    Complete(Vec<vorkspace_core::transcript::Row>, Receipts),
    Window(Box<vorkspace_core::store::IndexedHistoryPage>),
}

pub(super) struct InitialRead {
    pub(super) rows: Result<InitialRows, String>,
    pub(super) settings: Result<Option<Settings>, String>,
    pub(super) revision: i64,
}

impl InitialRows {
    pub(super) fn interrupted(&self) -> bool {
        let rows = match self {
            Self::Complete(rows, _) => rows,
            Self::Window(page) => &page.rows,
        };
        rows.last().is_some_and(|row| row.role == "error")
            && rows
                .iter()
                .rev()
                .find(|row| row.first && row.ends_response())
                .is_some_and(|row| row.role == "user")
    }

    /// The recent turns, or everything when that is all there is.
    fn recent(store: &vorkspace_core::store::Store, id: i64) -> Result<(Self, i64), String> {
        let page = store.indexed_history_page(id, None, 10)?;
        let revision = page.revision;
        let rows = if page.before.is_some() {
            Self::Window(Box::new(page))
        } else {
            Self::Complete(page.rows, page.turns)
        };
        Ok((rows, revision))
    }

    /// Parse on the loader, before handing the result to the interface.
    pub(super) fn prepare(self, anchor: Option<usize>) -> InitialHistory {
        use crate::transcript::PreparedHistory;
        match self {
            Self::Complete(rows, turns) => {
                InitialHistory::Complete(PreparedHistory::for_restore(rows, anchor), turns)
            }
            Self::Window(mut page) => {
                let rows = std::mem::take(&mut page.rows);
                InitialHistory::Window(page, PreparedHistory::new(rows))
            }
        }
    }
}

impl InitialRead {
    pub(super) fn read(store: &Database, id: i64, paged: bool) -> Self {
        let store = match locked(store) {
            Ok(store) => store,
            Err(error) => {
                return Self {
                    rows: Err(error.clone()),
                    settings: Err(error),
                    revision: 0,
                };
            }
        };
        if paged {
            let settings = store.agent_preferences(id);
            let (rows, revision) = match InitialRows::recent(&store, id) {
                Ok((rows, revision)) => (Ok(rows), revision),
                Err(error) => (Err(error), 0),
            };
            return Self {
                rows,
                settings,
                revision,
            };
        }
        match store.load_local_history(id) {
            Ok(history) => Self {
                revision: history.revision,
                rows: Ok(InitialRows::Complete(
                    history.transcript.rows,
                    history.turns,
                )),
                settings: history.settings,
            },
            Err(error) => Self {
                revision: 0,
                rows: Err(error),
                settings: store.agent_preferences(id),
            },
        }
    }
}

impl Conversation {
    pub(super) fn notify_history_loaded(&mut self, cx: &mut Context<Self>) {
        // A Habit or report can be the first message, even in a chat that
        // was already open when the report arrived.
        if self.settings.bot.is_some() && self.bot_row_count(cx) > 0 {
            self.summary.has_messages = true;
        }
        self.arm_limit_reset(cx);
        cx.emit(SessionChanged::Loaded);
        cx.notify();
    }

    pub(super) fn history_loading(&self) -> bool {
        self.history_read == ReadState::Reading
    }

    pub(super) fn history_load_failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.history_read = ReadState::Failed;
        self.status = error;
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn history_ready(&self) -> bool {
        self.loaded
            && !self.history_unloaded
            && !self.history_partial
            && self.history_read == ReadState::Idle
    }
    pub(crate) fn needs_history_restore(&self) -> bool {
        self.history_unloaded
            || self.history_partial
            || self.history_loading()
            || (!self.loaded && self.summary.has_messages)
    }

    pub(crate) fn history_loaded(&self) -> bool {
        self.loaded && !self.history_unloaded && !self.history_partial
    }
    pub(crate) fn history_weight(&self, cx: &vorkui::App) -> usize {
        self.transcript.read(cx).history_weight()
    }
    pub(crate) fn can_unload_history(&self, cx: &vorkui::App) -> bool {
        self.loaded
            && !self.history_unloaded
            && !self.history_loading()
            && !self.turn_in_flight()
            // Loading a background follow-up emits Loaded before its next
            // send attempt. Evicting it here would start that read all over.
            && self.assignment.as_ref().is_none_or(|a| a.state != AssignmentState::Running)
            && self.status == "Ready"
            && self.settings.bot.is_none()
            && self.settings.usage_limit.is_none()
            && !self.turn.connected()
            && !self.needs_approval()
            && !self.attaching
            && !self.composer_draft.submitting()
            && self.attachments.is_empty()
            && self.input.read(cx).content.is_empty()
            && !self.input.read(cx).is_composing()
            && self.pending_search.is_none()
            && self.response_request.is_none()
            && self.response_menu.is_none()
            && self.transcript.read(cx).can_suspend_history()
    }

    pub(crate) fn unload_history(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_unload_history(cx) {
            return false;
        }
        let suspended = self
            .transcript
            .update(cx, |view, cx| view.suspend_history(cx));
        self.history_unloaded = suspended;
        self.history_partial &= !suspended;
        suspended
    }
    /// Reading history must not hide why the last turn ended.
    pub(super) fn history_status_ready(&mut self) {
        if !matches!(
            self.turn.state,
            TurnState::Settled(TurnOutcome::Failed | TurnOutcome::Cancelled)
        ) {
            self.status = "Ready".into();
        }
    }
    /// Restore only the payload. A history cache miss must not replace live
    /// settings, composer text, attachments or provider controls.
    /// A view left at its tail needs its recent turns. One left higher up needs
    /// the rows it was showing.
    pub(super) fn reload_history(&mut self, complete: bool, cx: &mut Context<Self>) {
        if self.history_loading() || !self.history_unloaded {
            return;
        }
        self.history_read = history::ReadState::Reading;
        let id = self.summary.id;
        let store = self.store.clone();
        let anchor = self.transcript.read(cx).suspended_anchor();
        // A failed read leaves the window in place, where it still needs the rest.
        let paged = !complete && anchor.is_none() && !self.history_partial;
        let work = cx.background_executor().spawn(async move {
            let store = locked(&store)?;
            let (rows, revision) = if paged {
                InitialRows::recent(&store, id)?
            } else {
                let history = store.load_local_history(id)?;
                let rows = InitialRows::Complete(history.transcript.rows, history.turns);
                (rows, history.revision)
            };
            drop(store);
            Ok::<_, String>((rows.prepare(anchor), revision))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.history_read = history::ReadState::Idle;
                let complete_requested = std::mem::take(&mut this.complete_history_requested);
                match result {
                    Ok((history, rev)) => {
                        let expanding = this.history_partial;
                        this.history_partial = matches!(history, InitialHistory::Window(..));
                        let store = this.store.clone();
                        this.transcript.update(cx, |view, cx| match history {
                            InitialHistory::Complete(history, turns) => {
                                view.turns = turns;
                                if expanding {
                                    view.complete_storage_history(history, cx);
                                } else {
                                    view.restore_prepared_history(history, cx);
                                }
                            }
                            InitialHistory::Window(page, prepared) => {
                                view.restore_storage_history(*page, prepared, store, id, cx);
                            }
                        });
                        this.loaded_history_revision = Some(rev);
                        this.history_unloaded = false;
                        this.history_status_ready();
                        if let Some((row, query)) = this.pending_search.take() {
                            this.reveal_search(row, query, cx);
                        }
                        if this.history_partial && complete_requested {
                            this.load_complete(cx);
                        }
                    }
                    Err(error) => this.history_load_failed(error, cx),
                }
                this.notify_history_loaded(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
