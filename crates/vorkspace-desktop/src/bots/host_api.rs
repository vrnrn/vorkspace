//! Everything `Bots` needs from the workspace that hosts it. The shell implements
//! this, so Bots never depends on the shell itself.
use serde_json::Value;
use vorkspace_core::session_groups::Groups;
use vorkui::{App, Entity, Window};

/// A new session for work a Bot delegates.
pub(crate) struct TaskRequest {
    pub(crate) project: String,
    pub(crate) provider: vorkspace_core::provider::Kind,
    pub(crate) settings: vorkspace_core::agent::Settings,
    pub(crate) title: String,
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
    fn projects(&self, cx: &App) -> Vec<String>;
    fn create_task(
        &self,
        request: TaskRequest,
        cx: &mut App,
    ) -> async_channel::Receiver<Result<i64, String>>;
    /// Open a task's conversation in the background.
    fn task_view(&self, id: i64, cx: &mut App)
    -> Option<Entity<crate::conversation::Conversation>>;
    /// Show a task in the workspace.
    fn show_task(&self, id: i64, cx: &mut App);
}
