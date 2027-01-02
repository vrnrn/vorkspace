//! Sidebar session rows and keyboard stepping.
use super::*;

#[derive(Default)]
pub(super) struct SidebarActivity {
    pub working: usize,
    pub unread: usize,
    pub result: Option<Completion>,
}

impl SidebarActivity {
    pub fn label(&self) -> String {
        match (self.working, self.result) {
            (0, None) => "Sessions".into(),
            (0, Some(Completion::Done)) => format!("Sessions, {} finished", self.unread),
            (0, Some(result)) => format!("Sessions, {} to read, {}", self.unread, result.label()),
            (working, _) => format!("Sessions, {working} working"),
        }
    }
}

impl Shell {
    /// Both sidebar sizes use the same filters as the list. A count doesn't
    /// need a sorted copy of the full directory on each frame.
    pub(super) fn sidebar_activity(&self, cx: &App) -> SidebarActivity {
        let mut activity = SidebarActivity::default();
        for (id, s) in self.matching_sessions(cx, |id| {
            self.sessions.contains_key(&id) || self.workspace.unseen_finished.contains_key(&id)
        }) {
            activity.working += usize::from(s.responding() || s.needs_approval());
            if let Some(&result) = self.workspace.unseen_finished.get(&id) {
                activity.unread += 1;
                activity.result = Some(activity.result.map_or(result, |old| old.min(result)));
            }
        }
        activity
    }

    pub(super) fn sidebar_session_ids(&self, cx: &App) -> Vec<i64> {
        self.sorted_sessions(cx, |_| true)
    }

    /// Limit the right panel to sessions belonging to the Bot in view, or
    /// personal sessions when no Bot is selected.
    pub(super) fn rail_session_ids(&self, cx: &App) -> Vec<i64> {
        let scope = self.task_scope(cx);
        let owners = self
            .app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()
            .map(|roster| roster.task_owners())
            .unwrap_or_default();
        self.sorted_sessions(cx, |id| owners.get(&id).copied() == scope.as_deref())
    }

    fn sorted_sessions(&self, cx: &App, include: impl Fn(i64) -> bool) -> Vec<i64> {
        let mut entries: Vec<_> = self
            .matching_sessions(cx, include)
            .map(|(id, s)| {
                (
                    s.responding() || s.needs_approval(),
                    s.summary.pinned,
                    s.summary.updated_at,
                    id,
                )
            })
            .collect();
        entries.sort_unstable();
        entries.into_iter().rev().map(|(_, _, _, id)| id).collect()
    }

    fn matching_sessions<'a>(
        &'a self,
        cx: &'a App,
        include: impl Fn(i64) -> bool + 'a,
    ) -> impl Iterator<Item = (i64, session_loading::Metadata<'a>)> + 'a {
        let filters = self.effective_session_filters();
        let start = filters.time.start(vorkspace_core::time::now_ms());
        let bots = self.bots.as_ref().map(|bots| bots.read(cx));
        let bot_sessions: HashSet<i64> = bots
            .into_iter()
            .flat_map(|bots| bots.roster.internal_session_ids())
            .collect();
        // Folder access controls new work. History from nested folders and
        // removed roots remains readable, without adding a folder back.
        self.directory
            .ordered()
            .iter()
            .copied()
            .filter_map(move |id| {
                if !include(id) || bot_sessions.contains(&id) {
                    return None;
                }
                let s = self.session_metadata(id, cx);
                let result = self.workspace.unseen_finished.get(&id).copied();
                ((s.summary.has_messages || s.busy || self.directory.assignment(id).is_some())
                    && filters.matches(
                        s.summary,
                        vorkspace_core::session_filters::Status {
                            working: s.responding(),
                            needs_approval: s.needs_approval(),
                            done: result == Some(Completion::Done),
                            failed: result == Some(Completion::Failed),
                            unconfirmed: result == Some(Completion::Unconfirmed),
                        },
                        start,
                    )
                    && (self.sidebar.query.is_empty()
                        || s.display_title()
                            .to_lowercase()
                            .contains(&self.sidebar.query)
                        || self
                            .sidebar
                            .groups
                            .get(&s.summary.cwd)
                            .is_some_and(|folders| folders.matches(id, &self.sidebar.query))))
                .then_some((id, s))
            })
    }
    /// `Session: Previous/Next` opens the sidebar's neighbour of the active
    /// session; `in_tab` swaps it into the current tab instead.
    pub(super) fn step_session(
        &mut self,
        step: isize,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() {
            return;
        }
        let ids = self.sidebar_navigation_ids(cx);
        let current = self.workspace.active;
        let Some(next) = adjacent(&ids, current.as_ref(), step) else {
            return;
        };
        if Some(next) == current {
            return;
        }
        self.leave_settings(window, cx);
        if in_tab
            && self.workspace.tab_of(next).is_none()
            && let Some(active) = current
            && self.pane_in_scope(next, cx)
            && !self.deleting.contains(&next)
            && self.ensure_session(next, cx).is_some()
        {
            let previous_tab = self.workspace.tab_of(active);
            self.workspace.swap_session(active, next);
            if let Some((from, to)) = previous_tab.zip(self.workspace.tab_of(next)) {
                self.replace_title_tab_key(from, to);
            }
        }
        self.open(next, window, cx);
    }
    /// `Project: Previous/Next` along the project rail.
    pub(super) fn step_project(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() {
            return;
        }
        if let Some(next) = adjacent(
            &self.workspace.projects,
            Some(&self.workspace.project),
            step,
        ) && next != self.workspace.project
        {
            self.leave_settings(window, cx);
            self.select_project(next, window, cx);
        }
    }
}
