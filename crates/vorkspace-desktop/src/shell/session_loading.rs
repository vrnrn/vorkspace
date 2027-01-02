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
        if !matches!(change, SessionChanged::Draft) {
            self.publish_task(id, cx);
        }
        if matches!(change, SessionChanged::Progress) {
            self.task_panel_frame.update(cx, |_, cx| cx.notify());
            return;
        }
        let Some(view) = self.sessions.get(&id) else {
            return;
        };
        let settled = view.clone();
        let view = view.read(cx);
        let record = self.directory.get(id);
        let previous = record.map(|record| &record.summary);
        let summary_changed = previous != Some(&view.summary);
        let project_changed = previous.is_none_or(|summary| summary.cwd != view.summary.cwd);
        let needs_approval = matches!(change, SessionChanged::Attention) && view.needs_approval();
        let draft = view.has_saved_draft();
        let blank = !view.summary.has_messages;
        let draft_changed = record.is_some_and(|row| row.draft) != draft;
        if (summary_changed || draft_changed)
            && self.app_core.read(cx).session_installs.permits(id, None)
        {
            self.directory.set(view.summary.clone(), draft);
        }

        if matches!(change, SessionChanged::Settled) {
            // Ticket changes and checklist edits have their own notifications.
            self.refresh_analytics(cx);
        }
        use SessionChanged::*;
        let run_changed = matches!(change, Turn | Settled | Loaded);
        if matches!(change, Settled)
            && let Some(bots) = &self.bots
        {
            bots.update(cx, |bots, cx| {
                bots.recovered_habit_settled(id, cx);
                bots.task_settled(&settled, cx);
            });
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
        let saved = self.directory.get(id);
        Metadata {
            summary: live
                .map(|chat| &chat.summary)
                .or_else(|| saved.map(|row| &row.summary))
                .expect("available session"),
            busy: live.is_some_and(Conversation::responding),
            live,
            draft: saved.is_some_and(|row| row.draft),
        }
    }
    /// Replace a fixture chat's saved history and open it as a user would.
    #[cfg(test)]
    pub(crate) fn seed_chat_for_test(
        &mut self,
        id: i64,
        rows: &[vorkspace_core::transcript::Row],
        cx: &mut Context<Self>,
    ) -> Entity<Conversation> {
        locked(&self.store)
            .unwrap()
            .write_rows(id, 0, rows)
            .unwrap();
        let mut summary = self.session_metadata(id, cx).summary.clone();
        summary.has_messages = true;
        self.release_live_session(id, cx);
        self.directory.set(summary, false);
        let view = self.ensure_session(id, cx).unwrap();
        self.publish_layout(cx);
        view
    }
    #[cfg(test)]
    pub(super) fn add(&mut self, summary: Session, cx: &mut Context<Self>) {
        if !self.workspace.has_project(&summary.cwd) {
            self.workspace.projects.push(summary.cwd.clone());
        }
        self.add_loaded(summary, cx);
    }

    pub(super) fn install_prepared(
        &mut self,
        summary: Session,
        install: &crate::session_install::Install,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        if self.sessions.contains_key(&summary.id) {
            return None;
        }
        let view = self.add_loaded_with_install(summary, Some(install), cx)?;
        Some(view)
    }

    pub(super) fn session_install_failed(&mut self, cx: &mut Context<Self>) {
        self.error
            .get_or_insert_with(|| "The new session could not be opened in this window.".into());
        cx.notify();
    }

    pub(super) fn publish_prepared(
        &mut self,
        view: &Entity<Conversation>,
        install: Option<&mut crate::session_install::Install>,
        cx: &mut Context<Self>,
    ) {
        let view = view.read(cx);
        self.directory
            .set(view.summary.clone(), view.has_saved_draft());
        if let Some(install) = install {
            install.expose();
        }
    }

    /// Loading history must not turn every session directory into a rail project.
    pub(super) fn add_loaded(
        &mut self,
        summary: Session,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        self.add_loaded_with_install(summary, None, cx)
    }

    fn add_loaded_with_install(
        &mut self,
        summary: Session,
        install: Option<&crate::session_install::Install>,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        let id = summary.id;
        if let Some(view) = self.sessions.get(&id) {
            return Some(view.clone());
        }
        let record = self.directory.get(id);
        let draft = record.is_some_and(|record| record.draft);
        let known = record.is_some();
        if !self.can_open_session(id, install, cx) {
            return None;
        }
        if install.is_none() && !known {
            self.directory.set(summary.clone(), false);
        }
        self.session_marks.insert(
            id,
            cx.new_entity(|_| SessionMark::new(summary.provider.clone())),
        );
        self.tab_marks.insert(
            id,
            cx.new_entity(|_| SessionMark::tab(summary.provider.clone())),
        );
        let existing = self
            .bot_conversations
            .borrow()
            .get(&id)
            .and_then(|view| view.upgrade());
        let new_view = existing.is_none();
        let view = existing.unwrap_or_else(|| {
            cx.new_entity(|cx| Conversation::new(summary, self.store.clone(), cx))
        });
        view.update(cx, |view, cx| {
            view.draft_hint = draft;
            view.assignment = self.directory.assignment(id).cloned();
            view.transcript.update(cx, |transcript, cx| {
                // Use the Bot that delegated this exact session. The task
                // itself may already have a different owner.
                transcript.assignment_owner = self
                    .app_core
                    .read(cx)
                    .bot_roster
                    .read(cx)
                    .committed()
                    .and_then(|team| team.of_task(id))
                    .map(|bot| bot.label().into());
                transcript.apply_preferences(&self.workspace.preferences, cx);
                if new_view {
                    transcript.visible(false, cx);
                }
            });
        });
        self.observations.push(
            cx.subscribe(&view, move |this, _, event: &SessionChanged, cx| {
                this.session_changed(id, *event, cx);
            }),
        );
        self.observations
            .push(cx.subscribe(&view, |this, _, transfer: &Transfer, cx| {
                this.transfer_response(transfer.clone(), cx)
            }));
        self.sessions.insert(id, view.clone());
        self.directory.track(id);
        Some(view)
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

    pub(super) fn restore_session_views(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self
            .workspace
            .active
            .and_then(|id| self.workspace.session_for_pane(id))
        {
            self.ensure_session(id, cx);
        }
        for run in crate::conversation::turn_driver::active(cx) {
            if run.bot.is_none()
                && let Some(view) = self.ensure_session(run.session, cx)
            {
                view.update(cx, |view, cx| view.load(cx));
            }
        }
        if let Some(id) = self.workspace.active {
            self.history.record(id);
        }
    }

    pub(super) fn release_live_session(&mut self, id: i64, cx: &mut Context<Self>) {
        self.sessions.remove(&id);
        self.session_history.forget(id);
        self.release_session_notice(id, cx);
    }
}

/// The window's selected chats and its bounded cache of inactive histories.
#[derive(Default)]
pub(super) struct SessionHistory {
    selected: HashSet<i64>,
    recency: HashMap<i64, u64>,
    clock: u64,
}

impl SessionHistory {
    pub(super) fn selected(&self) -> &HashSet<i64> {
        &self.selected
    }

    fn forget(&mut self, id: i64) {
        self.selected.remove(&id);
        self.recency.remove(&id);
    }

    fn record_visible(&mut self, id: i64) {
        self.clock += 1;
        self.recency.insert(id, self.clock);
    }

    pub(super) fn update_visibility(
        &mut self,
        sessions: &HashMap<i64, Entity<Conversation>>,
        selected: HashSet<i64>,
        bot_chats: &HashSet<vorkui::EntityId>,
        window_visible: bool,
        cx: &mut App,
    ) {
        for id in self.selected.difference(&selected) {
            if let Some(view) = sessions.get(id)
                && !bot_chats.contains(&view.entity_id())
            {
                view.read(cx)
                    .transcript
                    .clone()
                    .update(cx, |t, cx| t.visible(false, cx));
            }
        }
        // A minimized window keeps the selected panes and history budget.
        // Only the selected panes in a visible window paint live updates.
        for &id in &selected {
            let view = &sessions[&id];
            if !bot_chats.contains(&view.entity_id()) {
                view.read(cx)
                    .transcript
                    .clone()
                    .update(cx, |t, cx| t.visible(window_visible, cx));
            }
            if !self.selected.contains(&id) {
                self.record_visible(id);
                view.update(cx, |v, cx| v.load(cx));
            }
        }
        self.selected = selected;
    }

    pub(super) fn trim(&self, sessions: &HashMap<i64, Entity<Conversation>>, cx: &mut App) {
        const INACTIVE_COUNT: usize = 4;
        const INACTIVE_BYTES: usize = 16 * 1024 * 1024;
        let mut inactive: Vec<_> = sessions
            .iter()
            .filter(|&(&id, _)| !self.selected.contains(&id))
            .filter_map(|(&id, view)| {
                let chat = view.read(cx);
                chat.can_unload_history(cx).then(|| {
                    (
                        id,
                        self.recency.get(&id).copied().unwrap_or(0),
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
            sessions[&id].update(cx, |chat, cx| chat.unload_history(cx));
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
            if sessions[&id].update(cx, |chat, cx| chat.unload_history(cx)) {
                count -= 1;
                bytes = bytes.saturating_sub(weight);
            }
        }
    }
}

#[cfg(test)]
mod tests;
