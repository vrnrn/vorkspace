//! Sidebar session rows and keyboard stepping.
use super::*;

impl Shell {
    pub(super) fn sidebar_session_ids(&self, cx: &App) -> Vec<i64> {
        self.filtered_rail_sessions(cx)
    }

    /// Resolve scope and filters once before projecting the visible cards.
    pub(super) fn filtered_rail_sessions(&self, cx: &App) -> Vec<i64> {
        let filters = self.effective_session_filters();
        let start = filters.time.start(vorkspace_core::time::now_ms());
        let bots = self.bots.as_ref().map(|bots| bots.read(cx));
        let bot_sessions: HashSet<i64> = bots
            .into_iter()
            .flat_map(|bots| bots.roster.internal_session_ids())
            .collect();
        // Folder access controls new work. History from nested folders and
        // removed roots remains readable, without adding a folder back.
        let legacy_roots = (!self.workspace.filesystem_managed).then(|| {
            self.workspace
                .projects
                .iter()
                .map(|p| vorkspace_core::files::path_key(p))
                .collect::<HashSet<_>>()
        });
        let mut ids: Vec<_> = self
            .directory
            .ordered()
            .iter()
            .copied()
            .filter(|&id| {
                let s = self.session_metadata(id, cx);
                (s.summary.has_messages || s.busy || self.directory.assignment(id).is_some())
                    && legacy_roots.as_ref().is_none_or(|roots| {
                        roots.contains(&vorkspace_core::files::path_key(&s.summary.cwd))
                    })
                    && !bot_sessions.contains(&id)
                    && filters.matches(
                        s.summary,
                        vorkspace_core::session_filters::Status {
                            working: s.responding(),
                            needs_approval: s.needs_approval(),
                            done: self.unseen_finished.contains(&id),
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
                            .is_some_and(|folders| folders.matches(id, &self.sidebar.query)))
            })
            .collect();
        ids.sort_by_cached_key(|id| {
            let s = self.session_metadata(*id, cx);
            std::cmp::Reverse((
                s.responding() || s.needs_approval(),
                s.summary.pinned,
                s.summary.updated_at,
                *id,
            ))
        });
        ids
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
