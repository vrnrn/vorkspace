//! Everything `Bots` needs from the workspace that hosts it. The shell implements
//! this, so Bots never depends on the shell itself.
use serde_json::Value;
use vorkspace_core::session_groups::Groups;
use vorkui::{App, Window};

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
}
