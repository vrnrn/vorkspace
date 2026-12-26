//! Bot app actions recheck project access before applying changes to live panes.
use super::*;
impl Shell {
    pub(super) fn app_caller_allowed(&self, caller: i64, project: &str, cx: &App) -> bool {
        self.bots
            .as_ref()
            .is_some_and(|bots| bots.read(cx).app_project_allowed(caller, project, cx))
    }
    pub(super) fn check_live_app_target(&self, id: i64, cx: &App) -> Result<(), String> {
        if self
            .bots
            .as_ref()
            .is_some_and(|bots| bots.read(cx).protected_app_target(id))
        {
            return Err(
                "Bot, habit and hidden conversations are protected from app commands".into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
