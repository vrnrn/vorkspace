//! All title-strip commands operate on the same visible, ordered snapshot.
use super::*;
use crate::workspace::TabId;
use vorkspace_core::files::path_key;

impl Shell {
    /// Keep hover on the same slot when its pane changes.
    pub(super) fn replace_title_tab_key(&mut self, from: i64, to: i64) {
        if let Some(pane) = self.tabs.file_focus.remove(&from) {
            self.tabs.file_focus.insert(to, pane);
        }
        if self.tabs.hover == Some(from) {
            self.tabs.hover = Some(to);
        }
    }

    pub(super) fn tab_scope(&self) -> String {
        path_key(&self.workspace.project)
    }

    // Project selection changes the explorer and the target for new sessions.
    // It never hides another project's open tabs.
    pub(super) fn visible_tabs(&self, cx: &App) -> Vec<TabId> {
        self.workspace
            .tabs
            .iter()
            .filter(|tab| {
                let id = **tab;
                self.available_tab_focus(id, cx).is_some()
            })
            .cloned()
            .collect()
    }

    pub(super) fn prune_deleted_bot_tabs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(bots) = self.bots.as_ref().map(|bots| bots.read(cx)) else {
            return false;
        };
        // Unavailable and disabled rosters are not deletions.
        if !bots.roster_loaded {
            return false;
        }
        let missing = self
            .workspace
            .app_panes
            .iter()
            .filter_map(|(&pane, state)| match state {
                crate::workspace::AppPane::Bot(id)
                | crate::workspace::AppPane::BotDocument { bot: id, .. }
                    if bots.confirmed_missing(id, cx) =>
                {
                    Some(pane)
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let before = self.workspace.unread_outcomes.len();
        self.workspace.unread_outcomes.retain(|id, _| {
            self.directory.get(*id).is_some()
                || self.sessions.contains_key(id)
                || bots.roster.of_session(*id).is_some()
        });
        let changed = !missing.is_empty() || self.workspace.unread_outcomes.len() != before;
        for pane in missing {
            // Remove only this leaf; unrelated sessions and drafts in the same
            // tab retain their layout and ownership.
            if !self.workspace.close_pane(pane) {
                self.workspace.close(pane);
            }
            self.release_app_pane(pane, cx);
            self.workspace.app_panes.remove(&pane);
        }
        if changed {
            self.update_chat_visibility(cx);
            self.invalidate_chrome(cx);
        }
        changed
    }

    pub(super) fn available_tab_focus(&self, tab: i64, cx: &App) -> Option<i64> {
        let available = |id| {
            self.workspace
                .app_panes
                .get(&id)
                .is_none_or(|pane| self.app_pane_available(pane, cx))
        };
        let focus = self.workspace.tab_focus(tab);
        if available(focus) {
            Some(focus)
        } else {
            self.workspace
                .layout(tab)
                .leaf_ids()
                .into_iter()
                .find(|&id| available(id))
        }
    }

    /// The active tab follows live focus; other tabs keep their last displayed
    /// pane instead of borrowing the currently selected tab's preview focus.
    pub(super) fn tab_file_focused(&self, tab: i64) -> bool {
        if self.workspace.active_tab() == Some(tab) {
            self.files.focused
        } else {
            let pane = self.workspace.tab_focus(tab);
            self.tabs.file_focus.get(&tab) == Some(&pane)
                && self.workspace.file_panes.contains_key(&pane)
        }
    }

    pub(super) fn remember_title_tab_file_focus(&mut self) {
        if let Some(tab) = self.workspace.active_tab() {
            let pane = self.workspace.tab_focus(tab);
            if self.files.focused && self.workspace.file_panes.contains_key(&pane) {
                self.tabs.file_focus.insert(tab, pane);
            } else {
                self.tabs.file_focus.remove(&tab);
            }
        }
    }

    pub(super) fn remember_active_title_tab(&mut self) {
        if let Some(tab) = self.workspace.active_tab() {
            self.workspace.scope_focus.insert(self.tab_scope(), tab);
        }
    }

    pub(super) fn bot_opened(&mut self, id: String, cx: &mut Context<Self>) {
        if !self
            .bots
            .as_ref()
            .is_some_and(|m| m.read(cx).active.as_deref() == Some(&id))
        {
            return;
        }
        let bot = crate::workspace::AppPane::Bot(id);
        self.prepare_app_selection(self.app_pane_id(&bot), cx);
        self.admit_app_pane(bot);
        self.reveal_active_tab(cx);
        self.publish_layout(cx);
        cx.notify();
    }

    pub(super) fn open_title_tab(
        &mut self,
        tab: &TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = *tab;
        let Some(focus) = self.available_tab_focus(id, cx) else {
            return;
        };
        let file_focused = self.tab_file_focused(id);
        self.open(focus, window, cx);
        if file_focused
            && self.pages.settings.is_none()
            && self.workspace.active == Some(focus)
            && let Some(file_pane) = self.active_file_pane(cx)
        {
            self.files.focused = true;
            file_pane.update(cx, |r, cx| r.focus_active(window, cx));
        }
    }
    pub(super) fn tab_matches_selection(&self, tab: i64, cx: &App) -> bool {
        self.workspace.layouts.get(&tab).map_or_else(
            || self.pane_in_scope(tab, cx),
            |layout| {
                layout
                    .leaf_ids()
                    .into_iter()
                    .all(|id| self.pane_in_scope(id, cx))
            },
        )
    }

    pub(super) fn restore_scope_tab(
        &mut self,
        allow_bot: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = self.workspace.scope_focus.get(&self.tab_scope()).cloned();
        if let Some(tab) = tab.filter(|tab| {
            (allow_bot || !self.is_bot_pane(self.workspace.tab_focus(*tab)))
                && self.tab_matches_selection(*tab, cx)
                && self.visible_tabs(cx).contains(tab)
        }) {
            self.open_title_tab(&tab, window, cx);
            return true;
        }
        false
    }

    /// A tab is safe to clear only while it still represents the exact
    /// assignment the Bot reported. Later manual turns are user sessions.
    pub(super) fn finished_bot_tabs(&self, tabs: &[TabId], cx: &App) -> Vec<TabId> {
        use vorkspace_core::bot::TaskOutcome;

        let Some(roster) = self.app_core.read(cx).bot_roster.read(cx).committed() else {
            return Vec::new();
        };
        // Only recent results carry a delivery receipt and completion time.
        // Older summaries cannot distinguish follow-ups, so keep those open.
        let finished = roster
            .bots
            .iter()
            .flat_map(|bot| &bot.tasks)
            .filter_map(|task| {
                let result = task.result.as_ref()?;
                (result.delivered && result.outcome == TaskOutcome::Done)
                    .then_some((task.session, result.finished_at))
            })
            .collect::<HashMap<_, _>>();
        let active = self.workspace.active_tab();
        tabs.iter()
            .copied()
            .filter(|id| {
                let Some(&when) = finished.get(id) else {
                    return false;
                };
                if Some(*id) == active
                    || self.workspace.layouts.contains_key(id)
                    || self
                        .workspace
                        .file_panes
                        .get(id)
                        .is_some_and(|f| !f.tabs.is_empty())
                    || self.workspace.unread_outcomes.contains_key(id)
                    || self.directory.assignment(*id).is_some()
                    || self.deleting.contains(id)
                {
                    return false;
                }
                let Some(row) = self.directory.get(*id) else {
                    return false;
                };
                let metadata = self.session_metadata(*id, cx);
                let summary = metadata.summary;
                summary.has_messages
                    && !summary.pinned
                    && summary.updated_at <= when
                    && !row.draft
                    && !metadata.has_saved_draft()
                    && !metadata.needs_approval()
                    && !self
                        .sessions
                        .get(id)
                        .is_some_and(|chat| chat.peek(cx).turn_in_flight())
            })
            .collect()
    }

    pub(super) fn run_title_tab_menu(
        &mut self,
        tab: TabId,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.visible_tabs(cx);
        let Some(index) = tabs.iter().position(|entry| *entry == tab) else {
            return;
        };
        match action {
            "close" => return self.close(tab, window, cx),
            "finished-bots" => {
                // A new draft, message or turn can arrive while the menu is open.
                let finished = self.finished_bot_tabs(&tabs, cx);
                return self.close_title_tabs(&finished, None, window, cx);
            }
            "split-right" => return self.split_with_tab(tab, Edge::Right, window, cx),
            "split-down" => return self.split_with_tab(tab, Edge::Bottom, window, cx),
            _ => {}
        }
        let closing = tabs
            .into_iter()
            .enumerate()
            .filter(|(ix, entry)| match action {
                "others" => *entry != tab,
                "right" => *ix > index,
                "left" => *ix < index,
                "all" => true,
                _ => false,
            })
            .map(|(_, entry)| entry)
            .collect::<Vec<_>>();
        self.close_title_tabs(&closing, (action == "others").then_some(tab), window, cx);
    }

    pub(super) fn close_title_tabs(
        &mut self,
        tabs: &[TabId],
        preferred: Option<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.visible_tabs(cx);
        let closing: HashSet<_> = tabs
            .iter()
            .filter(|tab| self.workspace.tabs.contains(tab))
            .cloned()
            .collect();
        if closing.is_empty() {
            return;
        }
        let active = self.workspace.active_tab();
        let replace = active.as_ref().is_some_and(|tab| closing.contains(tab));
        let next = if replace {
            preferred
                .filter(|tab| before.contains(tab) && !closing.contains(tab))
                .or_else(|| {
                    let index = before.iter().position(|tab| Some(tab) == active.as_ref())?;
                    // Browsers select the next tab to the right, then the one to the left.
                    before[index + 1..]
                        .iter()
                        .chain(before[..index].iter().rev())
                        .find(|tab| !closing.contains(*tab))
                        .cloned()
                })
        } else {
            None
        };
        self.navigation_revision += 1;
        self.close_menu(cx);
        self.tabs.drag = None;
        self.tabs.hover = None;
        self.cancel_pane_drag(cx);
        let session_active = self.workspace.active;
        for tab in &closing {
            let id = *tab;
            for pane in self.workspace.layout(id).leaf_ids() {
                self.release_app_pane(pane, cx);
            }
            self.workspace.close(id);
        }
        if replace {
            self.leave_app_search(cx);
            if let Some(bots) = self.bots.clone() {
                bots.update(cx, |m, cx| m.close(cx));
            }
            self.workspace.active = None;
            self.files.focused = false;
            self.files.slide = None;
            self.panes.motion = None;
            if let Some(tab) = next {
                self.open_behind_settings(window, cx, |this, window, cx| {
                    this.open_title_tab(&tab, window, cx)
                });
            }
        } else {
            self.workspace.active =
                session_active.filter(|id| self.workspace.tab_of(*id).is_some());
        }
        self.history
            .prune(&self.workspace.open_sessions(), self.workspace.active);
        if self.workspace.active.is_none() && !self.bot_active() {
            self.focus_active(window, cx);
        }
        self.publish_layout(cx);
        cx.notify();
    }

    pub(super) fn reorder_title_tab(&mut self, tab: &TabId, to: usize, cx: &App) {
        self.reorder_tabs(self.visible_tabs(cx), tab, to);
    }

    /// Keep tabs outside the caller's view in their existing slots.
    pub(super) fn reorder_tabs(&mut self, mut visible: Vec<TabId>, tab: &TabId, to: usize) {
        let Some(from) = visible.iter().position(|entry| entry == tab) else {
            return;
        };
        let entry = visible.remove(from);
        visible.insert(to.min(visible.len()), entry);
        let set: HashSet<_> = visible.iter().cloned().collect();
        let mut ordered = visible.into_iter();
        for entry in &mut self.workspace.tabs {
            if set.contains(entry) {
                *entry = ordered.next().unwrap();
            }
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod interaction_tests;
