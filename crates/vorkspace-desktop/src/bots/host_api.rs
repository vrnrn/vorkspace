//! Everything `Bots` needs from the workspace that hosts it. The shell implements
//! this, so Bots never depends on the shell itself.
use serde_json::Value;
use vorkspace_core::session_groups::Groups;
use vorkui::{App, Entity, Window};

/// The database owns the session. Only its preparing window has this ticket
/// to install the first view without changing the selected conversation.
pub(crate) struct PreparedSession {
    pub(crate) summary: vorkspace_core::store::Session,
    pub(crate) settings: vorkspace_core::agent::Settings,
    pub(crate) install: crate::session_install::Install,
}

pub(crate) trait BotsHost {
    fn groups(&self, project: &str, cx: &App) -> Groups;
    fn apply_groups(&self, project: String, cx: &mut App);
    fn begin_session_install(&self, cx: &App) -> Option<crate::session_install::Install>;
    fn workspace_action(
        &self,
        caller: i64,
        project: &str,
        action: &str,
        input: &Value,
        window: &mut Window,
        cx: &mut App,
    ) -> vorkui::Result<Result<Value, String>>;
    fn install_work_session(&self, prepared: PreparedSession, cx: &mut App);
    /// Open a task's conversation in the background.
    fn task_view(&self, id: i64, cx: &mut App)
    -> Option<Entity<crate::conversation::Conversation>>;
    /// Show a task in the workspace.
    fn show_task(&self, id: i64, cx: &mut App);
}
