use super::*;
use crate::bots::host_api::{BotsHost, TaskRequest};
use serde_json::Value;
use vorkspace_core::session_groups::Groups;
impl Shell {
    pub(super) fn include_bot_projects(&mut self, roster: &crate::bots::SharedRoster) -> bool {
        let Some(roster) = roster.committed() else {
            return false;
        };
        let before = self.workspace.projects.len();
        for bot in &roster.bots {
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
    pub(super) fn bot_active(&self) -> bool {
        self.workspace.active.is_some_and(|id| self.is_bot_pane(id))
    }
    /// A Bot pane: the surface a project click leaves behind.
    pub(crate) fn is_bot_pane(&self, id: i64) -> bool {
        self.workspace
            .app_panes
            .get(&id)
            .is_some_and(|pane| matches!(pane, crate::workspace::AppPane::Bot(_)))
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
            .find_map(|id| match self.workspace.app_panes.get(id)? {
                crate::workspace::AppPane::Bot(id) => Some(id.clone()),
                _ => None,
            })
    }
    #[cfg(test)]
    pub(crate) fn bot_session_entity(&self, id: i64) -> Option<Entity<Conversation>> {
        self.sessions.get(&id).cloned().or_else(|| {
            self.bot_conversations
                .borrow()
                .get(&id)
                .and_then(|v| v.upgrade())
        })
    }
    #[cfg(test)]
    pub(crate) fn register_test_session(&mut self, summary: Session, cx: &mut Context<Self>) {
        let view = self
            .add_loaded(summary, cx)
            .expect("fixture session should open");
        self.publish_prepared(&view, None, cx);
    }
    pub(crate) fn bot_groups(&self, project: &str) -> vorkspace_core::session_groups::Groups {
        self.sidebar
            .groups
            .get(project)
            .map(|index| index.saved().clone())
            .unwrap_or_default()
    }
}

impl Shell {
    /// Create a delegated session without taking the user anywhere.
    fn create_task(
        &mut self,
        request: TaskRequest,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<i64, String>> {
        let (send, receive) = async_channel::bounded(1);
        let store = self.store.clone();
        let mut install = self.session_install(cx);
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let summary = db.create_configured(
                request.provider.id(),
                &request.project,
                Some(&request.title),
                &request.settings,
            )?;
            install.track(summary.id);
            Ok::<_, String>((summary, request.settings, install))
        });
        cx.spawn(async move |this, cx| {
            let result = match work.await {
                Ok((summary, settings, mut install)) => this
                    .update(cx, |this, cx| {
                        let id = summary.id;
                        let view = this
                            .install_prepared(summary, &install, cx)
                            .ok_or("The task could not be opened in this window")?;
                        view.update(cx, |view, cx| view.install_transfer(settings, cx));
                        this.publish_prepared(&view, Some(&mut install), cx);
                        this.directory.promote(id);
                        Ok(id)
                    })
                    .unwrap_or_else(|error| Err(error.to_string())),
                Err(error) => Err(error),
            };
            let _ = send.try_send(result);
        })
        .detach();
        receive
    }

    fn show_task(&mut self, id: i64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |this, window, cx| {
                this.leave_settings(window, cx);
                this.open(id, window, cx);
            });
        })
        .detach();
    }

    /// Tell the owning Bot's cards what its task is doing.
    pub(super) fn publish_task(&self, id: i64, cx: &mut Context<Self>) {
        let roster = self.app_core.read(cx).bot_roster.clone();
        if roster.read(cx).task_owner(id).is_none() {
            return;
        }
        let Some(view) = self.sessions.get(&id) else {
            return;
        };
        let view = view.read(cx);
        if !view.turn_in_flight() {
            return;
        }
        let live = crate::bots::LiveTask {
            needs_you: view.needs_approval(),
            detail: view.progress_line(cx),
            steps: view.progress_steps(cx),
        };
        roster.update(cx, |roster, cx| roster.publish_task(id, live, cx));
    }
}

/// The shell's half of the contract `Bots` depends on.
impl BotsHost for vorkui::WeakEntity<Shell> {
    fn projects(&self, cx: &App) -> Vec<String> {
        self.upgrade()
            .map(|shell| shell.read(cx).workspace.projects.clone())
            .unwrap_or_default()
    }
    fn create_task(
        &self,
        request: TaskRequest,
        cx: &mut App,
    ) -> async_channel::Receiver<Result<i64, String>> {
        self.update(cx, |shell, cx| shell.create_task(request, cx))
            .unwrap_or_else(|error| {
                let (send, receive) = async_channel::bounded(1);
                let _ = send.try_send(Err(error.to_string()));
                receive
            })
    }
    fn task_view(&self, id: i64, cx: &mut App) -> Option<Entity<Conversation>> {
        self.update(cx, |shell, cx| shell.ensure_session(id, cx))
            .ok()
            .flatten()
    }
    fn show_task(&self, id: i64, cx: &mut App) {
        let _ = self.update(cx, |shell, cx| shell.show_task(id, cx));
    }
    fn groups(&self, project: &str, cx: &App) -> Groups {
        self.upgrade()
            .map(|shell| shell.read(cx).bot_groups(project))
            .unwrap_or_default()
    }
    fn apply_groups(&self, project: String, cx: &mut App) {
        let _ = self.update(cx, |shell, cx| shell.publish_groups(project, cx));
    }
    fn begin_session_install(&self, cx: &App) -> Option<crate::session_install::Install> {
        Some(self.upgrade()?.read(cx).session_install(cx))
    }
    fn workspace_action(
        &self,
        caller: i64,
        project: &str,
        action: &str,
        input: &Value,
        window: &mut Window,
        cx: &mut App,
    ) -> vorkui::Result<Result<Value, String>> {
        self.update(cx, |shell, cx| {
            shell.app_workspace_action(caller, project, action, input, window, cx)
        })
    }
}
