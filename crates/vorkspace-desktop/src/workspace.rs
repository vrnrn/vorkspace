//! Viewport state: closing a tab never deletes or stops a session.
//! A title tab is keyed by one of its panes; a tab holding more than one
//! pane keeps its split tree in `layouts` and its last focused pane in
//! `focused`. `active` is the focused pane, or None on Home.
mod panes;
pub(crate) use panes::AppPane;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use vorkspace_model::pane_layout::{Edge, PaneNode, SplitDir, leaf, spot};

/// A tab is keyed by one of its panes, including for non-session surfaces.
pub(crate) type TabId = i64;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Workspace {
    pub tabs: Vec<TabId>,
    pub app_panes: HashMap<i64, AppPane>,
    pub scope_focus: HashMap<String, TabId>,
    pub active: Option<i64>,
    /// Display projection only. The saved roster is the authority for access.
    pub projects: Vec<String>,
    #[serde(skip)]
    pub filesystem_managed: bool,
    /// Projects hidden by versions that could archive them. Restoring lists them again.
    #[serde(rename = "project_archive", skip_serializing)]
    formerly_archived: HashMap<String, bool>,
    /// Explicit native removals suppress stale project lists.
    pub deleted_projects: HashSet<String>,
    pub project: String,
    /// The main Bot coordinates ordinary requests and can lead optional team reviews.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_bot: Option<String>,
    /// Last focused open session in each project, independent of tab order.
    pub project_focus: HashMap<String, i64>,
    pub recent_files: HashMap<String, Vec<String>>,
    pub sidebar_visible: bool,
    pub project_rail_open: bool,
    pub task_panel_open: bool,
    pub project_rail_width: f32,
    /// Shared width for project tools and Bot details, independent of visibility.
    pub right_panel_width: f32,
    pub file_panes: std::collections::HashMap<i64, crate::file_tools::file_pane::FilePaneState>,
    /// Independent file panes use negative IDs in the layout tree. Their
    /// originating session supplies the project and Add to Chat.
    pub file_owners: HashMap<i64, i64>,
    /// Split trees of tabs with more than one pane, by tab key.
    pub layouts: HashMap<i64, PaneNode>,
    /// The pane each split tab returns to when it is activated.
    pub focused: HashMap<i64, i64>,
    pub preferences: vorkspace_ui::preferences::Preferences,
    pub session_filters: vorkspace_core::session_filters::Filters,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            app_panes: HashMap::new(),
            scope_focus: HashMap::new(),
            active: None,
            projects: Vec::new(),
            filesystem_managed: false,
            formerly_archived: HashMap::new(),
            deleted_projects: HashSet::new(),
            project: String::new(),
            main_bot: None,
            project_focus: HashMap::new(),
            recent_files: HashMap::new(),
            sidebar_visible: true,
            project_rail_open: true,
            task_panel_open: true,
            project_rail_width: 200.,
            right_panel_width: crate::file_tools::explorer::WIDTH_DEFAULT,
            file_panes: Default::default(),
            file_owners: Default::default(),
            layouts: Default::default(),
            focused: Default::default(),
            preferences: vorkspace_ui::preferences::Preferences::default(),
            session_filters: Default::default(),
        }
    }
}
impl Workspace {
    #[cfg(test)]
    pub fn restore(saved: Option<&str>, sessions: &[(i64, String)], cwd: &str) -> Self {
        Self::restore_with_sessions(
            saved,
            sessions.iter().map(|(id, path)| (*id, path.as_str())),
            cwd,
        )
        .unwrap()
    }

    pub(crate) fn restore_sessions(
        saved: Option<&str>,
        sessions: &[vorkspace_core::store::Session],
        cwd: &str,
    ) -> Result<Self, String> {
        Self::restore_with_sessions(
            saved,
            sessions.iter().map(|row| (row.id, row.cwd.as_str())),
            cwd,
        )
    }

    fn restore_with_sessions<'a>(
        saved: Option<&str>,
        sessions: impl Iterator<Item = (i64, &'a str)>,
        cwd: &str,
    ) -> Result<Self, String> {
        let mut state: Self = saved
            .map(serde_json::from_str)
            .transpose()
            .map_err(|error| format!("Cannot open the workspace settings: {error}"))?
            .unwrap_or_default();
        let mut formerly_archived: Vec<_> = std::mem::take(&mut state.formerly_archived)
            .into_iter()
            .filter_map(|(path, archived)| archived.then_some(path))
            .collect();
        formerly_archived.sort();
        for path in formerly_archived {
            state.add_project(&path);
        }
        if state.project.is_empty() {
            state.project = cwd.into();
        }
        let mut first_in_project = None;
        let sessions: HashMap<_, _> = sessions
            .inspect(|&(id, path)| {
                if path == cwd && first_in_project.is_none() {
                    first_in_project = Some(id);
                }
            })
            .collect();
        state.file_owners.retain(|id, owner| {
            *id < 0
                && sessions.contains_key(owner)
                && state.file_panes.get(id).is_some_and(|r| !r.tabs.is_empty())
        });
        state.retain_app_panes();
        let mut seen = HashSet::new();
        let mut layouts = std::mem::take(&mut state.layouts);
        let mut focused = std::mem::take(&mut state.focused);
        for tab in std::mem::take(&mut state.tabs) {
            let layout = layouts.remove(&tab).unwrap_or_else(|| leaf(tab));
            let held_focus = state
                .active
                .is_some_and(|id| layout.contains(id) && !seen.contains(&id));
            let Some(layout) = layout.retain(&mut |id| {
                (sessions.contains_key(&id)
                    || state.file_owners.contains_key(&id)
                    || state.app_panes.contains_key(&id))
                    && seen.insert(id)
            }) else {
                continue;
            };
            let key = if layout.contains(tab) {
                tab
            } else {
                layout.first_leaf()
            };
            if held_focus && state.active.is_some_and(|id| !layout.contains(id)) {
                // A retired or missing pane must not move focus to another tab.
                state.active = Some(
                    focused
                        .get(&tab)
                        .copied()
                        .filter(|id| layout.contains(*id))
                        .unwrap_or(key),
                );
            }
            state.tabs.push(key);
            for entry in state.scope_focus.values_mut() {
                if *entry == tab {
                    *entry = key;
                }
            }
            if layout.is_split() {
                if let Some(pane) = focused.remove(&tab).filter(|id| layout.contains(*id)) {
                    state.focused.insert(key, pane);
                }
                state.layouts.insert(key, layout);
            }
        }
        state.scope_focus.retain(|_, tab| state.tabs.contains(tab));
        // A saved Home selection deliberately has no active pane, even
        // when the tab strip still holds conversations.
        if state.active.is_some_and(|id| state.tab_of(id).is_none()) {
            state.active = state
                .project_focus
                .get(&state.project)
                .copied()
                .filter(|id| {
                    state.tab_of(*id).is_some()
                        && state
                            .session_for_pane(*id)
                            .and_then(|owner| sessions.get(&owner))
                            .is_some_and(|path| *path == state.project)
                })
                .or_else(|| {
                    state
                        .tabs
                        .iter()
                        .rev()
                        .map(|tab| state.tab_focus(*tab))
                        .find(|id| {
                            state
                                .session_for_pane(*id)
                                .and_then(|owner| sessions.get(&owner))
                                .is_some_and(|path| *path == state.project)
                        })
                })
                .or_else(|| {
                    state
                        .tabs
                        .iter()
                        .rev()
                        .flat_map(|tab| state.layout(*tab).leaf_ids())
                        .find(|id| {
                            state
                                .app_panes
                                .get(id)
                                .and_then(AppPane::layout_project)
                                .is_some_and(|folder| {
                                    vorkspace_core::files::path_key(folder)
                                        == vorkspace_core::files::path_key(&state.project)
                                })
                        })
                });
        }
        if saved.is_none()
            && let Some(id) = first_in_project
        {
            state.open(id);
        }
        state.project_rail_width = if state.project_rail_width.is_finite() {
            state.project_rail_width.clamp(180., 360.).round()
        } else {
            200.
        };
        state.right_panel_width = state
            .right_panel_width
            .clamp(
                crate::file_tools::explorer::WIDTH_MIN,
                crate::file_tools::explorer::WIDTH_MAX,
            )
            .round();
        state.file_panes.retain(|id, file_pane| {
            (sessions.contains_key(id)
                || state.file_owners.contains_key(id)
                || state.app_panes.contains_key(id))
                && !file_pane.tabs.is_empty()
        });
        state.projects.retain(|p| {
            !state
                .deleted_projects
                .contains(&vorkspace_core::files::path_key(p))
        });
        if state
            .deleted_projects
            .contains(&vorkspace_core::files::path_key(&state.project))
        {
            state.project = state.projects.first().cloned().unwrap_or_default();
            state.active = None;
        }
        if state.is_project_available(cwd) {
            state.add_project(cwd);
        }
        let open: HashSet<_> = state.open_sessions().into_iter().collect();
        let file_owners = &state.file_owners;
        state.project_focus.retain(|project, id| {
            open.contains(id)
                && sessions
                    .get(file_owners.get(id).unwrap_or(id))
                    .is_some_and(|path| *path == project)
        });
        if let Some(active) = state.active {
            if let Some(&project) = state
                .session_for_pane(active)
                .and_then(|id| sessions.get(&id))
            {
                if state.is_project_available(project) {
                    state.project = project.to_owned();
                    state.project_focus.insert(project.to_owned(), active);
                } else {
                    state.active = None;
                }
            } else if state
                .app_panes
                .get(&active)
                .and_then(AppPane::layout_project)
                .is_some_and(|project| !project.is_empty() && !state.is_project_available(project))
            {
                state.active = None;
            }
        }
        if let Some(active) = state.active {
            for layout in state.layouts.values_mut() {
                layout.show(active);
            }
        }
        if state.is_project_available(&state.project) {
            state.add_project(&state.project.clone());
        } else {
            state.project = state.projects.first().cloned().unwrap_or_default();
        }
        Ok(state)
    }
    /// Project deletion owns conversations, never their unrelated neighbours
    /// in a split. Apply the same change to the commit and the live layout.
    #[cfg(test)]
    pub fn remove_project(&mut self, path: &str, ids: &[i64]) {
        use vorkspace_core::files::path_key;
        let key = path_key(path);
        let selected = path_key(&self.project) == key;
        for &id in ids {
            self.take_out(id);
            self.file_panes.remove(&id);
        }
        self.projects.retain(|p| path_key(p) != key);
        self.scope_focus.remove(&key);
        self.project_focus.retain(|p, _| path_key(p) != key);
        self.recent_files.retain(|p, _| path_key(p) != key);
        self.deleted_projects.insert(key);
        if selected {
            self.project = self.projects.first().cloned().unwrap_or_default();
        }
    }

    pub fn restore_project(&mut self, path: &str) {
        self.deleted_projects
            .remove(&vorkspace_core::files::path_key(path));
        self.add_project(path);
    }
    pub(crate) fn is_project_available(&self, path: &str) -> bool {
        let key = vorkspace_core::files::path_key(path);
        !path.is_empty() && !self.deleted_projects.contains(&key)
    }

    pub(crate) fn has_project(&self, path: &str) -> bool {
        let key = vorkspace_core::files::path_key(path);
        self.projects
            .iter()
            .any(|p| vorkspace_core::files::path_key(p) == key)
    }

    /// Never infer authority from an open session, a window layout, or a last
    /// working directory. Selection and access are independent.
    pub(crate) fn shared_folder(&self, path: &str) -> bool {
        if !self.filesystem_managed {
            return true;
        }
        Self::within_roots(&self.projects, path)
    }

    fn within_roots(roots: &[String], path: &str) -> bool {
        let path = std::path::Path::new(path);
        !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            && roots.iter().any(|root| path.starts_with(root))
    }

    pub(crate) fn apply_filesystem(&mut self, roots: &[String]) -> bool {
        if self.filesystem_managed && self.projects == roots {
            return false;
        }
        self.filesystem_managed = true;
        self.projects = roots.to_vec();
        self.deleted_projects.retain(|key| {
            !roots
                .iter()
                .any(|r| vorkspace_core::files::path_key(r) == *key)
        });
        if !self.shared_folder(&self.project) {
            self.project = roots.first().cloned().unwrap_or_default();
        }
        // Leave conversation history intact. Withdraw only files from folders
        // that have lost access, including files in a separate split pane.
        let mut empty = Vec::new();
        for (&id, pane) in &mut self.file_panes {
            let mut index = 0;
            let mut active = 0;
            pane.tabs.retain(|tab| {
                let keep = Self::within_roots(roots, &tab.file_path());
                if keep && index < pane.active {
                    active += 1;
                }
                index += 1;
                keep
            });
            if pane.tabs.is_empty() {
                empty.push(id);
            } else {
                pane.active = active.min(pane.tabs.len() - 1);
                if let Some(AppPane::Files { project, .. }) = self.app_panes.get_mut(&id)
                    && !Self::within_roots(roots, project)
                {
                    let path = pane.tabs[pane.active].file_path();
                    if let Some(root) = roots
                        .iter()
                        .find(|root| std::path::Path::new(&path).starts_with(root))
                    {
                        project.clone_from(root);
                    }
                }
            }
        }
        for id in empty {
            self.file_panes.remove(&id);
            if self.file_owners.remove(&id).is_some()
                || matches!(self.app_panes.get(&id), Some(AppPane::Files { .. }))
            {
                self.take_out(id);
                self.app_panes.remove(&id);
            }
        }
        true
    }

    pub fn add_project(&mut self, path: &str) {
        if self.filesystem_managed {
            return;
        }
        let key = vorkspace_core::files::path_key(path);
        if path.is_empty() || self.deleted_projects.contains(&key) {
            return;
        }
        if !self.has_project(path) {
            self.projects.push(path.into());
        }
    }

    pub fn session_for_pane(&self, id: i64) -> Option<i64> {
        self.file_owners
            .get(&id)
            .copied()
            // Only an app descriptor
            // identifies a leaf without a session owner.
            .or_else(|| (!self.app_panes.contains_key(&id)).then_some(id))
    }
    /// Focus a session, opening it as its own tab unless a tab holds it.
    pub fn open(&mut self, id: i64) {
        match self.tab_of(id) {
            Some(tab) => {
                if let Some(layout) = self.layouts.get_mut(&tab) {
                    layout.show(id);
                    self.focused.insert(tab, id);
                }
            }
            None => {
                self.tabs.push(id);
            }
        }
        self.active = Some(id);
    }
    /// Close the whole title tab holding `id`; its sessions keep running.
    pub fn close(&mut self, id: i64) {
        let Some(tab) = self.tab_of(id) else {
            return;
        };
        let ix = self.tabs.iter().position(|t| *t == tab).unwrap_or(0);
        let layout = self.layout(tab);
        self.tabs.remove(ix);
        self.scope_focus.retain(|_, entry| *entry != tab);
        self.layouts.remove(&tab);
        self.focused.remove(&tab);
        self.project_focus.retain(|_, id| !layout.contains(*id));
        if self
            .active
            .is_some_and(|active| self.tab_of(active).is_none())
        {
            self.active = self
                .tabs
                .get(ix)
                .or_else(|| self.tabs.last())
                .map(|tab| self.tab_focus(*tab));
        }
    }
    /// The title tab holding a session.
    pub fn tab_of(&self, id: i64) -> Option<i64> {
        self.tabs.iter().copied().find(|tab| {
            *tab == id
                || self
                    .layouts
                    .get(tab)
                    .is_some_and(|layout| layout.contains(id))
        })
    }
    pub fn active_tab(&self) -> Option<i64> {
        self.active.and_then(|id| self.tab_of(id))
    }
    pub fn layout(&self, tab: i64) -> PaneNode {
        self.layouts.get(&tab).cloned().unwrap_or_else(|| leaf(tab))
    }
    /// Every pane shown in some tab, including app and file panes.
    pub fn open_sessions(&self) -> Vec<i64> {
        self.tabs
            .iter()
            .flat_map(|tab| self.layout(*tab).leaf_ids())
            .collect()
    }
    /// The pane a tab activates.
    pub fn tab_focus(&self, tab: i64) -> i64 {
        self.focused
            .get(&tab)
            .copied()
            .filter(|id| self.layouts.get(&tab).is_some_and(|l| l.contains(*id)))
            .unwrap_or(tab)
    }
    /// Store a tab's tree, rekeying it when its key session left and
    /// dropping the tree once a single pane remains.
    fn set_layout(&mut self, tab: i64, layout: PaneNode) -> i64 {
        let Some(ix) = self.tabs.iter().position(|t| *t == tab) else {
            return tab;
        };
        let focus = self.focused.remove(&tab);
        self.layouts.remove(&tab);
        let key = if layout.contains(tab) {
            tab
        } else {
            layout.first_leaf()
        };
        self.tabs[ix] = key;
        for entry in self.scope_focus.values_mut() {
            if *entry == tab {
                *entry = key;
            }
        }
        if layout.is_split() {
            if let Some(focus) = focus.filter(|id| layout.contains(*id)) {
                self.focused.insert(key, focus);
            }
            self.layouts.insert(key, layout);
        }
        key
    }
    /// Take a session out of whichever tab holds it. A tab left empty
    /// closes; the active session moves to a neighbouring pane.
    fn take_out(&mut self, id: i64) {
        let Some(tab) = self.tab_of(id) else {
            return;
        };
        let layout = self.layout(tab);
        self.project_focus.retain(|_, focus| *focus != id);
        match layout.remove(id) {
            Some(rest) => {
                let next = layout.sibling(id).unwrap_or_else(|| rest.first_leaf());
                let key = self.set_layout(tab, rest);
                if self.active == Some(id) {
                    self.active = Some(next);
                }
                if self.layouts.contains_key(&key) && self.focused.get(&key) == Some(&id) {
                    self.focused.insert(key, next);
                }
            }
            None => self.close(id),
        }
    }
    /// Close one pane of a split tab. False when it is the tab's only pane.
    pub fn close_pane(&mut self, id: i64) -> bool {
        let Some(tab) = self.tab_of(id) else {
            return false;
        };
        if !self.layout(tab).is_split() {
            return false;
        }
        self.take_out(id);
        if let Some(active) = self.active
            && let Some(tab) = self.tab_of(active)
            && self.layouts.contains_key(&tab)
        {
            self.focused.insert(tab, active);
        }
        true
    }
    /// cmd-d: a new session beside the focused pane.
    pub fn split(&mut self, new: i64, dir: SplitDir) {
        let Some(focused) = self.active else {
            self.open(new);
            return;
        };
        let Some(tab) = self.tab_of(focused) else {
            self.open(new);
            return;
        };
        self.take_out(new);
        let tab = self.tab_of(focused).unwrap_or(tab);
        let key = self.set_layout(tab, self.layout(tab).split_pane(focused, dir, new));
        self.focused.insert(key, new);
        self.active = Some(new);
    }
    /// A pane, tab-strip session or sidebar session dropped on a pane edge.
    pub fn place(&mut self, id: i64, target: i64, edge: Edge) {
        if id == target || self.tab_of(target).is_none() {
            return;
        }
        let same = self.tab_of(id) == self.tab_of(target);
        if !same {
            self.take_out(id);
        }
        let Some(tab) = self.tab_of(target) else {
            return;
        };
        let key = self.set_layout(tab, self.layout(tab).place_pane(id, target, edge));
        self.focused.insert(key, id);
        self.active = Some(id);
    }
    /// One of several panes sharing a spot, dropped on a pane edge.
    pub fn pull_out(&mut self, id: i64, target: i64, edge: Edge) {
        let Some(tab) = self
            .tab_of(id)
            .filter(|tab| self.tab_of(target) == Some(*tab))
        else {
            return;
        };
        let key = self.set_layout(tab, self.layout(tab).pull_out(id, target, edge));
        self.focused.insert(key, id);
        self.active = Some(id);
    }
    /// Panes dropped on another pane's title share its spot. `id` is in front.
    pub fn join(&mut self, ids: &[i64], id: i64, target: i64) {
        let Some(tab) = self.tab_of(target).filter(|_| !ids.contains(&target)) else {
            return;
        };
        for &moving in ids {
            if self.tab_of(moving) != Some(tab) {
                self.take_out(moving);
            }
        }
        let Some(tab) = self.tab_of(target) else {
            return;
        };
        let key = self.set_layout(tab, self.layout(tab).join(ids, id, target));
        self.focused.insert(key, id);
        self.active = Some(id);
    }
    /// The panes that move with `id`: every pane in its spot.
    pub fn spot(&self, id: i64) -> Vec<i64> {
        let tabs = self
            .tab_of(id)
            .map(|tab| self.layout(tab).spot_tabs(id))
            .unwrap_or_default();
        if tabs.is_empty() { vec![id] } else { tabs }
    }
    /// A whole title tab dropped on a pane edge: its tree moves intact.
    pub fn place_tab(&mut self, source: i64, target: i64, edge: Edge) {
        let Some(target_tab) = self.tab_of(target) else {
            return;
        };
        if source == target_tab || !self.tabs.contains(&source) {
            return;
        }
        let incoming = self.layout(source);
        let focus = self.tab_focus(source);
        self.tabs.retain(|t| *t != source);
        self.layouts.remove(&source);
        self.focused.remove(&source);
        let key = self.set_layout(
            target_tab,
            self.layout(target_tab).place_layout(incoming, target, edge),
        );
        for tab in self.scope_focus.values_mut() {
            if *tab == source {
                *tab = key;
            }
        }
        self.focused.insert(key, focus);
        self.active = Some(focus);
    }
    /// A spot dragged onto the tab strip becomes its own tab at `to`.
    pub fn detach_spot(&mut self, id: i64, to: usize) {
        let ids = self.spot(id);
        let Some(tab) = self.tab_of(id) else {
            return;
        };
        if self.layout(tab).leaf_ids().len() == ids.len() {
            return;
        }
        for other in ids.iter().filter(|other| **other != id) {
            self.take_out(*other);
        }
        self.detach(id, to);
        self.set_layout(id, spot(id, ids));
        self.open(id);
    }
    /// A pane dragged onto the tab strip becomes its own tab at `to`.
    pub fn detach(&mut self, id: i64, to: usize) {
        if !self
            .tab_of(id)
            .is_some_and(|tab| self.layout(tab).is_split())
        {
            return;
        }
        self.take_out(id);
        self.tabs.insert(to.min(self.tabs.len()), id);
        self.active = Some(id);
    }
    /// Show `to` in `from`'s pane (Session: Next/Previous in tab).
    pub fn swap_session(&mut self, from: i64, to: i64) {
        if self.tab_of(to).is_some() {
            return;
        }
        let Some(tab) = self.tab_of(from) else {
            return;
        };
        let key = self.set_layout(tab, self.layout(tab).replace_leaf(from, to));
        if self.layouts.contains_key(&key) {
            self.focused.insert(key, to);
        }
    }
    /// cmd-opt-arrows within the active tab.
    pub fn neighbor(&self, dir: Edge) -> Option<i64> {
        let active = self.active?;
        self.layout(self.tab_of(active)?).neighbor(active, dir)
    }
    pub fn place_sash(&mut self, tab: i64, path: &[usize], index: usize, boundary: f32) {
        if let Some(layout) = self.layouts.get_mut(&tab) {
            layout.place_sash(path, index, boundary);
        }
    }
    pub fn sash_range(&self, tab: i64, path: &[usize], index: usize) -> Option<(f32, f32, f32)> {
        self.layouts.get(&tab)?.sash_range(path, index)
    }
}

/// Back/Forward history of visited tabs. Closed tabs are
/// pruned rather than reopened by Back, and a new visit discards Forward.
#[derive(Default)]
pub(crate) struct VisitHistory {
    pub back: Vec<i64>,
    pub forward: Vec<i64>,
    current: Option<i64>,
}
impl VisitHistory {
    fn push(&mut self, id: i64) {
        if self.back.last() != Some(&id) {
            self.back.push(id);
        }
        if self.back.len() > 50 {
            self.back.remove(0);
        }
    }
    pub fn record(&mut self, id: i64) {
        if self.current == Some(id) {
            return;
        }
        if let Some(current) = self.current {
            self.push(current);
        }
        self.current = Some(id);
        self.forward.clear();
    }
    pub fn step(&mut self, direction: isize) -> Option<i64> {
        let target = if direction < 0 {
            let target = self.back.pop()?;
            if let Some(current) = self.current {
                self.forward.insert(0, current);
            }
            target
        } else {
            if self.forward.is_empty() {
                return None;
            }
            let target = self.forward.remove(0);
            if let Some(current) = self.current {
                self.push(current);
            }
            target
        };
        self.current = Some(target);
        Some(target)
    }
    pub fn prune(&mut self, tabs: &[i64], active: Option<i64>) {
        self.back.retain(|id| tabs.contains(id));
        self.forward.retain(|id| tabs.contains(id));
        if self.current.is_none_or(|id| !tabs.contains(&id)) {
            self.current = active;
        }
        while self
            .back
            .last()
            .copied()
            .is_some_and(|id| Some(id) == self.current)
        {
            self.back.pop();
        }
        while self
            .forward
            .first()
            .copied()
            .is_some_and(|id| Some(id) == self.current)
        {
            self.forward.remove(0);
        }
    }
}
pub(crate) fn project_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .filter(|n| !n.is_empty())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.into())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_app_panes;
