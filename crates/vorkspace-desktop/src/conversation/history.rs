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
            return match store.indexed_history_page(id, None, 10) {
                Ok(page) => {
                    let settings = store.agent_preferences(id);
                    let revision = page.revision;
                    let rows = if page.before.is_some() {
                        InitialRows::Window(Box::new(page))
                    } else {
                        InitialRows::Complete(page.rows, page.turns)
                    };
                    Self {
                        revision,
                        rows: Ok(rows),
                        settings,
                    }
                }
                Err(error) => Self {
                    revision: 0,
                    rows: Err(error),
                    settings: store.agent_preferences(id),
                },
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
        self.history_loaded()
            && !self.history_loading()
            && !self.turn_in_flight()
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

        suspended
    }
    /// Restore only the payload. A history cache miss must not replace live
    /// settings, composer text, attachments or provider controls.
    pub(super) fn reload_history(&mut self, cx: &mut Context<Self>) {
        if self.history_loading() || !self.history_unloaded {
            return;
        }
        self.history_read = history::ReadState::Reading;
        let id = self.summary.id;
        let store = self.store.clone();
        let anchor = self.transcript.read(cx).suspended_anchor();
        let work = cx.background_executor().spawn(async move {
            let history = locked(&store)?.load_local_history(id)?;
            Ok::<_, String>((
                crate::transcript::PreparedHistory::for_restore(history.transcript.rows, anchor),
                history.turns,
                history.revision,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.history_read = history::ReadState::Idle;
                match result {
                    Ok((history, turns, rev)) => {
                        let partial = this.history_partial;
                        this.transcript.update(cx, |view, cx| {
                            view.turns = turns;
                            if partial {
                                view.complete_storage_history(history, cx);
                            } else {
                                view.restore_prepared_history(history, cx);
                            }
                        });
                        this.loaded_history_revision = Some(rev);
                        this.history_unloaded = false;
                        this.history_partial = false;
                        this.status = "Ready".into();
                        if let Some((row, query)) = this.pending_search.take() {
                            this.reveal_search(row, query, cx);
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
