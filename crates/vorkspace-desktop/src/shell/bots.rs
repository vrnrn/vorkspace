use super::*;
use crate::bots::host_api::{BotsHost, PreparedSession};
use serde_json::Value;
use vorkspace_core::session_groups::Groups;
impl Shell {
    pub(super) fn several_teams(&self, cx: &App) -> bool {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        roster.is_some_and(|roster| !roster.teams.is_empty())
    }

    /// A team’s name, once there is more than one to tell apart.
    pub(super) fn team_tag(&self, team: Option<&str>, cx: &App) -> Option<String> {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed()?;
        (!roster.teams.is_empty()).then(|| roster.team_label(team).to_owned())
    }

    /// The same for the team a Bot works in.
    pub(super) fn bot_team_tag(&self, bot: &str, cx: &App) -> Option<String> {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed()?;
        roster.get(bot)?;
        self.team_tag(roster.team_id(bot), cx)
    }

    pub(super) fn include_bot_projects(
        &mut self,
        roster: &crate::bots::SharedRoster,
        cx: &App,
    ) -> bool {
        let Some(roster) = roster.committed() else {
            return false;
        };
        let changed = self.workspace.apply_filesystem(&roster.all_folders());
        if changed {
            self.files.mounted.retain(|id, pane| {
                self.workspace
                    .file_panes
                    .get(id)
                    .is_some_and(|state| state.tabs == pane.read(cx).state.tabs)
            });
            if self
                .files
                .slide
                .as_ref()
                .is_some_and(|(id, _, _)| !self.files.mounted.contains_key(id))
            {
                self.files.slide = None;
            }
            self.quick_open = None;
        }
        changed
    }

    #[cfg(test)]
    pub(crate) fn show_home_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_home(window, cx);
    }

    #[cfg(test)]
    pub(crate) fn show_board_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_board(None, window, cx);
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
    fn install_work_session(&self, prepared: PreparedSession, cx: &mut App) {
        let PreparedSession {
            summary,
            settings,
            mut install,
        } = prepared;
        let _ = self.update(cx, |shell, cx| {
            let id = summary.id;
            if let Some(view) = shell.install_prepared(summary, &install, cx) {
                view.update(cx, |view, cx| view.install_transfer(settings, cx));
                shell.publish_prepared(&view, Some(&mut install), cx);
                shell.directory.promote(id);
            }
        });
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
