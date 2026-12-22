use super::*;
pub(crate) use crate::bots::host_api::BotSession;
use crate::bots::host_api::BotsHost;
use serde_json::Value;
use vorkspace_core::session_groups::Groups;
impl Shell {
    pub(super) fn include_bot_projects(&mut self, roster: &crate::bots::SharedRoster) -> bool {
        let Some(roster) = roster.committed() else {
            return false;
        };
        let before = self.workspace.projects.len();
        for bot in &roster.bots {
            if bot.is_minion() {
                continue;
            }
            for path in &bot.projects {
                if !self.workspace.projects.contains(path)
                    && self.workspace.is_project_available(path)
                {
                    self.workspace.add_project(path);
                }
            }
        }
        self.workspace.projects.len() != before
    }

    #[cfg(test)]
    pub(crate) fn bot_manager(&self) -> Entity<crate::bots::Bots> {
        self.bots.as_ref().unwrap().clone()
    }
    /// Project selection does not change the meaning of a Bot's links.
    pub(super) fn active_bot_projects<'a>(&'a self, cx: &'a App) -> &'a [String] {
        let Some(pane) = self
            .workspace
            .active
            .and_then(|id| self.workspace.app_panes.get(&id))
        else {
            return &[];
        };
        let (crate::workspace::AppPane::Bot(id)
        | crate::workspace::AppPane::BotDocument { bot: id, .. }) = &pane.content
        else {
            return &[];
        };
        self.bots
            .as_ref()
            .and_then(|bots| bots.read(cx).roster.get(id))
            .map_or(&[], |bot| &bot.projects)
    }

    pub(super) fn reachable_link(&self, path: String, checkout: &str, cx: &App) -> String {
        let chats = self
            .sessions
            .values()
            .chain(self.bots.iter().flat_map(|bots| bots.read(cx).open_chats()));
        let mut folders = self.active_bot_projects(cx).to_vec();
        folders.push(checkout.to_owned());
        folders.extend(self.workspace.projects.iter().cloned());
        folders.extend(
            chats.filter_map(|chat| chat.read(cx).transcript.read(cx).file_link_base.clone()),
        );
        folders.retain(|folder| !folder.is_empty());
        crate::file_link::reroot(&path, &folders, |candidate| candidate.exists()).unwrap_or(path)
    }

    pub(super) fn bot_active(&self, _cx: &App) -> bool {
        self.workspace.active.is_some_and(|id| self.is_bot_pane(id))
    }
    /// A Bot pane: the surface a project click leaves behind.
    pub(crate) fn is_bot_pane(&self, id: i64) -> bool {
        self.workspace
            .app_panes
            .get(&id)
            .is_some_and(|pane| matches!(pane.content, crate::workspace::AppPane::Bot(_)))
    }
    pub(super) fn workspace_bot_context(&self) -> Option<String> {
        if !self.workspace.preferences.bots {
            return None;
        }
        let tab = self.workspace.active_tab()?;
        let mut leaves = self.workspace.layout(tab).leaf_ids();
        if let Some(active) = self.workspace.active {
            leaves.sort_by_key(|id| *id != active);
        }
        leaves
            .iter()
            .find_map(|id| match &self.workspace.app_panes.get(id)?.content {
                crate::workspace::AppPane::Bot(id) => Some(id.clone()),
                _ => None,
            })
    }
    pub(crate) fn bot_session_views(&self, cx: &App) -> Vec<BotSession> {
        self.order
            .iter()
            .map(|&id| {
                let metadata = self.session_metadata(id, cx);
                BotSession {
                    id,
                    title: metadata.summary.title.clone(),
                    cwd: metadata.summary.cwd.clone(),
                    busy: metadata.busy,
                    has_messages: metadata.summary.has_messages,
                    needs_input: metadata.needs_approval(),
                }
            })
            .collect()
    }
    pub(crate) fn bot_session_entity(&self, id: i64) -> Option<Entity<Conversation>> {
        self.sessions.get(&id).cloned().or_else(|| {
            self.bot_conversations
                .borrow()
                .get(&id)
                .and_then(|v| v.upgrade())
        })
    }
    pub(crate) fn bot_ensure_session(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> Option<Entity<Conversation>> {
        self.ensure_session(id, cx)
    }
    #[cfg(test)]
    pub(crate) fn bot_install(
        &mut self,
        summary: Session,
        settings: vorkspace_core::agent::Settings,
        prompt: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let view = self
            .add_loaded(summary, cx)
            .ok_or("Could not open the new session")?;
        view.update(cx, |v, cx| {
            v.install_transfer(settings, Some(prompt), cx);
        });
        self.publish_prepared(&view, None, cx);
        self.invalidate_chrome(cx);
        Ok(())
    }
    pub(crate) fn bot_groups(&self, project: &str) -> vorkspace_core::session_groups::Groups {
        self.sidebar
            .groups
            .get(project)
            .map(|index| index.saved().clone())
            .unwrap_or_default()
    }
}

/// The shell's half of the contract `Bots` depends on.
impl BotsHost for gpui::WeakEntity<Shell> {
    fn projects(&self, cx: &App) -> Vec<String> {
        self.upgrade()
            .map(|shell| shell.read(cx).workspace.projects.clone())
            .unwrap_or_default()
    }
    fn remove_worktree(
        &self,
        project: String,
        path: String,
        done: crate::bots::host_api::WorktreeRemoved,
        cx: &mut App,
    ) {
        let Some(shell) = self.upgrade() else {
            return done(Err("The workspace is closed.".into()), cx);
        };
        shell.update(cx, |shell, cx| {
            shell.remove_worktree(
                project,
                path,
                settings::Removal::Safe,
                Box::new(move |_, result, cx| done(result, cx)),
                cx,
            )
        });
    }
    fn session_views(&self, cx: &App) -> Vec<BotSession> {
        self.upgrade()
            .map(|shell| shell.read(cx).bot_session_views(cx))
            .unwrap_or_default()
    }
    fn session_entity(&self, id: i64, cx: &App) -> Option<Entity<Conversation>> {
        self.upgrade()
            .and_then(|shell| shell.read(cx).bot_session_entity(id))
    }
    fn ensure_session(&self, id: i64, cx: &mut App) -> Option<Entity<Conversation>> {
        self.upgrade()
            .and_then(|shell| shell.update(cx, |shell, cx| shell.bot_ensure_session(id, cx)))
    }
    fn groups(&self, project: &str, cx: &App) -> Groups {
        self.upgrade()
            .map(|shell| shell.read(cx).bot_groups(project))
            .unwrap_or_default()
    }
    fn apply_groups(&self, project: String, cx: &mut App) {
        let _ = self.update(cx, |shell, cx| shell.publish_groups(project, cx));
    }
    fn placement(
        &self,
        caller: i64,
        project: &str,
        input: &Value,
        cx: &App,
    ) -> Result<Option<(i64, Edge)>, String> {
        self.upgrade()
            .ok_or_else(|| "Workspace is unavailable".to_string())
            .and_then(|shell| shell.read(cx).app_placement(caller, project, input, cx))
    }
    fn begin_session_install(&self, cx: &App) -> Option<crate::session_install::Install> {
        Some(self.upgrade()?.read(cx).session_install(cx))
    }
    fn install_start(
        &self,
        caller: i64,
        start: AppStart,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Result<Result<i64, String>> {
        self.update(cx, |shell, cx| {
            shell.app_install_start(caller, start, window, cx)
        })
    }
    fn session_action(
        &self,
        caller: i64,
        id: i64,
        project: &str,
        action: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Result<Result<Value, String>> {
        self.update(cx, |shell, cx| {
            shell.app_session_action(caller, id, project, action, window, cx)
        })
    }
    fn workspace_action(
        &self,
        caller: i64,
        project: &str,
        action: &str,
        input: &Value,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Result<Result<Value, String>> {
        self.update(cx, |shell, cx| {
            shell.app_workspace_action(caller, project, action, input, window, cx)
        })
    }
    fn notes_action(
        &self,
        caller: i64,
        projects: &[String],
        action: &str,
        input: &Value,
        _window: &mut Window,
        cx: &mut App,
    ) -> gpui::Result<Result<Value, String>> {
        self.update(cx, |shell, cx| {
            shell.app_notes_action(caller, projects, action, input, true, cx)
        })
    }
}
