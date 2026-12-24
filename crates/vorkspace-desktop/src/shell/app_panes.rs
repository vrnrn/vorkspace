//! App resources use the workspace's existing tab, layout, and focus owner.
//! Entities own drafts and asynchronous work; pane descriptors own identity.
use super::*;
use crate::workspace::AppPane;

/// Render after Shell releases its entity lease. Bot controls read workspace
/// state through BotsHost, so rendering them inline from Shell is reentrant.
pub(super) struct BotPaneView {
    manager: Entity<crate::bots::Bots>,
    bot: String,
    width: f32,
    wide: bool,
    _changed: Subscription,
}

impl Render for BotPaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = self.width >= crate::bots::ISLAND_BREAKPOINT;
        let resized = wide != self.wide;
        self.wide = wide;
        self.manager.update(cx, |manager, cx| {
            if resized {
                manager.collapse_island(&self.bot);
            }
            manager.render_bot_pane(&self.bot, self.width, window, cx)
        })
    }
}

impl Shell {
    pub(super) fn prepare_app_view(
        &mut self,
        pane: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prepare_app_selection(pane, cx);
        if self.pages.settings.is_some() {
            self.close_settings(window, cx);
        }
    }

    pub(super) fn prepare_app_selection(&mut self, pane: Option<i64>, cx: &mut Context<Self>) {
        if let Some(pane) = pane {
            self.restore_app_layout_scope(pane, cx);
        }
        self.sidebar.selected_sessions.clear();
        self.sidebar.selection_anchor = None;
        self.sidebar.target = None;
        self.sidebar.context_selection = false;
        self.leave_app_search(cx);
        self.close_menu(cx);
        self.navigation_revision += 1;
        self.files.focused = false;
        self.pending_composer_focus = None;
    }

    fn bot_pane_body(
        &mut self,
        pane: i64,
        bot: String,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let manager = self.bots.clone()?;
        let view = self.pages.bot_pane_views.entry(pane).or_insert_with(|| {
            cx.new_entity(|cx| BotPaneView {
                _changed: cx.observe(&manager, |_, _, cx| cx.notify()),
                manager,
                bot,
                width: 0.,
                wide: false,
            })
        });
        Some(view.clone().into_any_element())
    }
    pub(super) fn refresh_bot_document(
        &mut self,
        saved: &crate::bots::DocumentSaved,
        cx: &mut Context<Self>,
    ) {
        let Some(manager) = &self.bots else {
            return;
        };
        for view in self.pages.bot_document_tabs.values() {
            let (bot, document) = view.read(cx).reference();
            if bot != saved.bot || document != saved.id {
                continue;
            }
            if let Some(source) = manager.read(cx).document_for_pane(bot, document, cx) {
                view.update(cx, |view, cx| view.set_document(source, cx));
            } else {
                view.update(cx, |view, cx| view.clear_document(cx));
            }
        }
    }
    /// Reopening a saved mixed layout prepares every leaf before displaying it.
    /// Opening each resource may notify navigation, so retain the caller's final
    /// focus and avoid recursively preparing the same tree.
    pub(super) fn prepare_tab_views(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes.preparing_panes {
            return;
        }
        let Some(tab) = self.workspace.tab_of(id) else {
            return;
        };
        self.panes.preparing_panes = true;
        for leaf in self.workspace.layout(tab).leaf_ids() {
            let ready = match self.workspace.app_panes.get(&leaf) {
                Some(AppPane::BotDocument { .. }) => {
                    self.pages.bot_document_tabs.contains_key(&leaf)
                }

                Some(AppPane::Search) => {
                    let cwd = self
                        .app_layout_scope(leaf, cx)
                        .map_or_else(|| self.workspace.project.as_str(), |root| root);
                    self.pages
                        .search
                        .as_ref()
                        .or(self.pages.parked_search.as_ref())
                        .is_some_and(|search| self.search_available(search, cwd, cx))
                }
                Some(AppPane::Bot(_) | AppPane::Files { .. }) => true,
                None => {
                    if let Some(owner) = self.workspace.session_for_pane(leaf) {
                        self.ensure_session(owner, cx);
                    }
                    true
                }
            };
            if !ready {
                self.open_app_pane(leaf, window, cx);
            }
        }
        self.panes.preparing_panes = false;
    }
    pub(super) fn update_app_pane_visibility(
        &mut self,
        shown: &HashSet<i64>,
        visible_chats: HashSet<vorkui::EntityId>,
        cx: &mut Context<Self>,
    ) -> HashSet<vorkui::EntityId> {
        let visible = |content: &AppPane| {
            self.workspace
                .app_panes
                .iter()
                .any(|(id, pane)| shown.contains(id) && pane.same_resource(content))
        };
        self.sync_search_visibility(visible(&AppPane::Search), cx);
        for (id, view) in &self.pages.bot_document_tabs {
            view.update(cx, |v, cx| {
                v.set_active(self.window.visible && shown.contains(id), cx)
            });
        }
        self.sync_file_pane_visibility(shown, cx);
        if let Some(manager) = self.bots.clone() {
            let visible: HashSet<String> = shown
                .iter()
                .filter(|_| self.window.visible)
                .filter_map(|id| match self.workspace.app_panes.get(id) {
                    Some(AppPane::Bot(id)) => Some(id.clone()),
                    _ => None,
                })
                .collect();
            return manager.update(cx, |manager, cx| {
                manager.set_visible_panes(visible, visible_chats, cx)
            });
        }
        HashSet::new()
    }

    /// A global pane can share a tab with a project-bound session or file.
    pub(super) fn restore_app_layout_scope(&mut self, pane: i64, cx: &mut Context<Self>) {
        if let Some(project) = self.app_layout_scope(pane, cx).map(str::to_owned)
            && self.route_project(&project, cx)
        {
            self.workspace.project = project;
        }
    }

    pub(super) fn pane_project<'a>(&'a self, pane: i64, cx: &'a App) -> Option<&'a str> {
        if let Some(owner) = self.workspace.session_for_pane(pane) {
            return self
                .session_summary(owner, cx)
                .map(|summary| summary.cwd.as_str());
        }
        self.workspace
            .app_panes
            .get(&pane)
            .and_then(AppPane::layout_project)
    }

    pub(super) fn focused_folder<'a>(&'a self, cx: &'a App) -> &'a str {
        self.workspace
            .active
            .and_then(|id| {
                self.workspace
                    .file_panes
                    .get(&id)
                    .filter(|state| state.chat_hidden)
                    .and_then(|state| state.tabs.get(state.active))
                    .map(|tab| tab.cwd.as_str())
                    .or_else(|| {
                        self.workspace
                            .app_panes
                            .get(&id)
                            .and_then(AppPane::layout_project)
                    })
                    .or_else(|| self.pane_project(id, cx))
                    .or_else(|| self.app_layout_scope(id, cx))
            })
            .unwrap_or(&self.workspace.project)
    }

    pub(super) fn app_layout_scope<'a>(&'a self, pane: i64, cx: &'a App) -> Option<&'a str> {
        self.tab_layout_scope(self.workspace.tab_of(pane).unwrap_or(pane), cx)
    }

    pub(super) fn tab_layout_scope<'a>(&'a self, tab: i64, cx: &'a App) -> Option<&'a str> {
        let scope = |id| self.pane_project(id, cx);
        match self.workspace.layouts.get(&tab) {
            Some(layout) => layout.leaf_ids().into_iter().find_map(scope),
            None => scope(tab),
        }
    }

    pub(super) fn app_pane_id(&self, content: &AppPane) -> Option<i64> {
        self.workspace.app_panes.iter().find_map(|(&id, pane)| {
            (pane.same_resource(content) && self.workspace.tab_of(id).is_some()).then_some(id)
        })
    }

    pub(super) fn close_app_resource(
        &mut self,
        content: AppPane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.app_pane_id(&content) {
            self.close_pane(id, window, cx);
        }
    }

    pub(super) fn admit_app_pane(&mut self, content: AppPane) -> Option<i64> {
        let id = self.workspace.app_pane(content)?;
        self.workspace.open(id);
        self.remember_active_title_tab();
        Some(id)
    }

    pub(super) fn pane_title(&self, id: i64, cx: &App) -> String {
        let Some(pane) = self.workspace.app_panes.get(&id) else {
            return self
                .workspace
                .session_for_pane(id)
                .filter(|id| self.has_session(*id, cx))
                .map(|id| self.session_metadata(id, cx).display_title())
                .unwrap_or_default();
        };
        match pane {
            AppPane::Bot(bot) => self
                .bots
                .as_ref()
                .and_then(|view| view.read(cx).presentation_bot(bot))
                .map(|bot| bot.label())
                .unwrap_or_else(|| "Bot".into()),
            AppPane::BotDocument { .. } => self
                .pages
                .bot_document_tabs
                .get(&id)
                .map(|view| view.read(cx).title())
                .unwrap_or_else(|| "Document".into()),
            AppPane::Search => "Search".into(),
            AppPane::Files { .. } => self
                .workspace
                .file_panes
                .get(&id)
                .and_then(|state| state.tabs.get(state.active))
                .map_or_else(|| "Files".into(), |tab| tab.label()),
        }
    }

    pub(super) fn pane_icon(&self, id: i64) -> &'static str {
        match self.workspace.app_panes.get(&id) {
            Some(AppPane::Bot(_)) => "bot",
            Some(AppPane::BotDocument { .. } | AppPane::Files { .. }) => "file",
            Some(AppPane::Search) => "search",
            None => "file",
        }
    }

    pub(super) fn pane_in_scope(&self, id: i64, cx: &App) -> bool {
        if let Some(pane) = self.workspace.app_panes.get(&id) {
            return pane.layout_project().is_none_or(|project| {
                vorkspace_core::files::path_key(project)
                    == vorkspace_core::files::path_key(&self.workspace.project)
            });
        }
        self.workspace.session_for_pane(id).is_some_and(|owner| {
            self.has_session(owner, cx)
                && self.session_metadata(owner, cx).summary.cwd == self.workspace.project
        })
    }

    pub(super) fn app_pane_available(&self, pane: &AppPane, cx: &App) -> bool {
        match pane {
            AppPane::Bot(id) | AppPane::BotDocument { bot: id, .. } => {
                self.workspace.preferences.bots
                    && self
                        .bots
                        .as_ref()
                        .is_some_and(|m| m.read(cx).roster.get(id).is_some())
            }

            _ => true,
        }
    }

    pub(super) fn open_app_pane(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.workspace.app_panes.get(&id).cloned() else {
            return;
        };
        if let Some(project) = self.app_layout_scope(id, cx).map(str::to_owned)
            && !self.allow_project_entry(&project, cx)
        {
            return;
        }
        if let Some(project) = pane.layout_project()
            && !self.route_project(project, cx)
        {
            return;
        }
        if !self.app_pane_available(&pane, cx) {
            self.prepare_app_view(Some(id), window, cx);
            self.workspace.open(id);
            self.finish_app_pane_open(window, cx);
            return;
        }
        match pane {
            AppPane::BotDocument { bot, document } => {
                self.open_bot_document(bot, document, window, cx)
            }
            AppPane::Bot(bot) => {
                self.prepare_app_view(Some(id), window, cx);
                self.workspace.open(id);
                self.remember_active_title_tab();
                if let Some(manager) = self.bots.clone() {
                    manager.update(cx, |manager, cx| {
                        manager.open_workspace_pane(&bot, window, cx)
                    });
                }
                self.finish_app_pane_open(window, cx);
            }
            AppPane::Search => self.restore_app_search(window, cx),
            AppPane::Files { .. } => self.open_standalone_files(id, window, cx),
        }
    }

    pub(super) fn app_pane_body(
        &mut self,
        id: i64,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pane = self.workspace.app_panes.get(&id)?.clone();
        if !self.app_pane_available(&pane, cx) {
            return Some(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .text_color(content(0.55))
                    .child("This pane is unavailable")
                    .child("Enable its feature in Settings, or close the pane.")
                    .into_any_element(),
            );
        }
        Some(match pane {
            AppPane::BotDocument { .. } => self
                .pages
                .bot_document_tabs
                .get(&id)?
                .clone()
                .into_any_element(),

            AppPane::Files { .. } => return None,
            AppPane::Search => self
                .pages
                .search
                .as_ref()
                .or(self.pages.parked_search.as_ref())?
                .view
                .clone()
                .into_any_element(),
            AppPane::Bot(bot) => self.bot_pane_body(id, bot, cx)?,
        })
    }

    /// Pages make responsive choices from the same allocation that the pane
    /// tree paints, including an in-progress split or sash resize.
    pub(super) fn set_app_pane_width(&mut self, id: i64, width: f32, cx: &mut Context<Self>) {
        let Some(AppPane::Bot(bot)) = self.workspace.app_panes.get(&id) else {
            return;
        };
        self.bot_pane_body(id, bot.clone(), cx);
        if let Some(view) = self.pages.bot_pane_views.get(&id) {
            view.update(cx, |view, cx| {
                if view.width != width {
                    view.width = width;
                    cx.notify();
                }
            });
        }
    }

    pub(super) fn finish_app_pane_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_active_tab(cx);
        self.update_chat_visibility(cx);
        self.invalidate_chrome(cx);
        self.focus_active(window, cx);
        self.persist(cx);
        cx.notify();
    }

    pub(super) fn release_app_pane(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.workspace.file_panes.contains_key(&id) && !self.files.mounted.contains_key(&id) {
            self.workspace.file_owners.remove(&id);
        }
        if self
            .workspace
            .app_panes
            .get(&id)
            .is_some_and(|pane| matches!(pane, AppPane::Files { .. }))
            && !self.workspace.file_panes.contains_key(&id)
        {
            self.workspace.app_panes.remove(&id);
        }
        self.pages.bot_pane_views.remove(&id);
        if let Some(view) = self.pages.bot_document_tabs.remove(&id) {
            view.update(cx, |v, cx| v.set_active(false, cx));
        }
    }

    fn open_bot_document(
        &mut self,
        bot: String,
        document: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prepare_app_view(
            self.app_pane_id(&AppPane::BotDocument {
                bot: bot.clone(),
                document: document.clone(),
            }),
            window,
            cx,
        );
        let Some(id) = self.admit_app_pane(AppPane::BotDocument {
            bot: bot.clone(),
            document: document.clone(),
        }) else {
            return;
        };
        if !self.pages.bot_document_tabs.contains_key(&id) {
            let initial = self
                .bots
                .as_ref()
                .and_then(|m| m.read(cx).document_for_pane(&bot, &document, cx));
            let view =
                cx.new_entity(|cx| crate::bots::BotDocumentPane::new(bot, document, initial, cx));
            // VorkUI removes this weak observer when the document pane is released.
            cx.observe(&view, |this, _, cx| {
                this.invalidate_chrome(cx);
                cx.notify();
            })
            .detach();
            self.pages.bot_document_tabs.insert(id, view);
        }
        self.finish_app_pane_open(window, cx);
    }

    pub(super) fn open_bot_workspace_pane(
        &mut self,
        request: crate::bots::OpenWorkspacePane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::bots::OpenWorkspacePane { bot, document } = request;
        let target = self.app_pane_id(&AppPane::Bot(bot.clone()));
        self.open_bot_document(bot.clone(), document.clone(), window, cx);
        let opened = self.app_pane_id(&AppPane::BotDocument { bot, document });
        let Some(id) = opened.filter(|id| self.workspace.active == Some(*id)) else {
            return;
        };
        if let Some(target) =
            target.filter(|target| *target != id && self.workspace.tab_of(*target).is_some())
            && self.workspace.tab_of(id) != self.workspace.tab_of(target)
            && self.placement_project_fits(DragSource::Pane(id), target, cx)
            && self.placement_allowed(DragSource::Pane(id), target, Edge::Right)
        {
            self.workspace.place(id, target, Edge::Right);
            self.fit_active_pane_width();
            self.open(id, window, cx);
        }
    }
}

#[cfg(test)]
mod tests;
