//! Keep the history index independent of the much larger interactive chat state.
use super::*;

pub(super) struct Metadata<'a> {
    pub summary: &'a Session,
    pub busy: bool,
    live: Option<&'a Conversation>,
    draft: bool,
}
impl Metadata<'_> {
    pub(super) fn display_title(&self) -> String {
        vorkspace_core::session::display_title(&self.summary.title, &self.summary.provider)
            .replace('\n', " ")
    }
    pub(super) fn needs_approval(&self) -> bool {
        self.live.is_some_and(Conversation::needs_approval)
    }
    pub(super) fn responding(&self) -> bool {
        self.live
            .map_or(self.busy, |live| !live.is_stopping() && self.busy)
    }
    pub(super) fn has_saved_draft(&self) -> bool {
        self.live.map_or(self.draft, Conversation::has_saved_draft)
    }
}

impl Shell {
    pub(super) fn session_changed(
        &mut self,
        id: i64,
        change: SessionChanged,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.sessions.get(&id) else {
            return;
        };
        let view = view.read(cx);
        let record = self.session_record(id, cx);
        let previous = record.map(|record| &record.summary);
        let summary_changed = previous != Some(&view.summary);
        let project_changed = previous.is_none_or(|summary| summary.cwd != view.summary.cwd);
        let needs_approval = matches!(change, SessionChanged::Attention) && view.needs_approval();
        let draft = view.has_saved_draft();
        let blank = !view.summary.has_messages;
        let draft_changed = record.is_some_and(|row| row.draft) != draft;
        if (summary_changed || draft_changed)
            && self
                .app_core
                .as_ref()
                .is_none_or(|core| core.read(cx).session_installs.permits(id, None))
        {
            self.put_session_record(
                SessionRecord {
                    summary: view.summary.clone(),
                    draft,
                },
                cx,
            );
        }

        use SessionChanged::*;
        let run_changed = matches!(change, Turn | Settled | Loaded);
        if matches!(change, Settled)
            && let Some(bots) = &self.bots
        {
            bots.update(cx, |bots, cx| bots.recovered_habit_settled(id, cx));
        }
        let attention_changed = change.affects_attention();
        if summary_changed || run_changed || matches!(change, History) {
            self.sync_search_session(id, cx);
        }
        if matches!(change, Settled) || needs_approval {
            self.refresh_files(cx);
        }
        if summary_changed || attention_changed {
            self.refresh_session_mark(id, cx);
        }
        if attention_changed {
            self.notification_session_changed(id, cx);
        }
        if run_changed || project_changed {
            self.update_chat_visibility(cx);
        }
        if summary_changed || attention_changed {
            self.invalidate_chrome(cx);
            cx.notify();
        } else if draft_changed
            && blank
            && let Some(tab) = self.workspace.tab_of(id)
            && !self.workspace.layout(tab).is_split()
            && self.visible_tabs(cx).len() == 1
        {
            self.tabs_frame.update(cx, |_, cx| cx.notify());
        }
    }

    pub(super) fn session_metadata<'a>(&'a self, id: i64, cx: &'a App) -> Metadata<'a> {
        // The subscriptions above invalidate tabs and the rail on metadata
        // changes. Streaming text and individual keystrokes stay in the chat.
        let live = self.sessions.get(&id).map(|view| view.peek(cx));
        Metadata {
            summary: live.map_or_else(
                || self.session_summary(id, cx).expect("available session"),
                |v| &v.summary,
            ),
            busy: live.is_some_and(Conversation::responding),
            live,
            draft: self.session_record(id, cx).is_some_and(|row| row.draft),
        }
    }
    /// Opening a chat materializes its view. Restored background tabs stay metadata-only.
    pub(super) fn ensure_session(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        if let Some(view) = self.sessions.get(&id) {
            return Some(view.clone());
        }
        let summary = self.session_summary(id, cx)?.clone();
        self.add_loaded(summary, cx)
    }
    pub(super) fn trim_session_histories(&self, cx: &mut Context<Self>) {
        const INACTIVE_COUNT: usize = 4;
        const INACTIVE_BYTES: usize = 16 * 1024 * 1024;
        let mut inactive: Vec<_> = self
            .sessions
            .iter()
            .filter(|&(&id, _)| !self.visible_chats.contains(&id))
            .filter_map(|(&id, view)| {
                let chat = view.read(cx);
                chat.can_unload_history(cx).then(|| {
                    (
                        id,
                        self.history_recency.get(&id).copied().unwrap_or(0),
                        chat.history_weight(cx),
                    )
                })
            })
            .collect();
        // A single oversized conversation cannot displace the warm set.
        inactive.retain(|&(id, _, weight)| {
            if weight <= INACTIVE_BYTES {
                return true;
            }
            self.sessions[&id].update(cx, |chat, cx| chat.unload_history(cx));
            false
        });
        let mut count = inactive.len();
        let mut bytes = inactive
            .iter()
            .fold(0usize, |sum, &(_, _, weight)| sum.saturating_add(weight));
        if count <= INACTIVE_COUNT && bytes <= INACTIVE_BYTES {
            return;
        }
        inactive.sort_unstable_by_key(|&(id, recency, _)| (recency, id));
        for (id, _, weight) in inactive {
            if count <= INACTIVE_COUNT && bytes <= INACTIVE_BYTES {
                break;
            }
            if self.sessions[&id].update(cx, |chat, cx| chat.unload_history(cx)) {
                count -= 1;
                bytes = bytes.saturating_sub(weight);
            }
        }
    }
}

#[cfg(test)]
mod tests;
