//! Prefer visible chats when the optional Codex process pool is enabled.
use super::*;

impl Shell {
    pub(crate) fn keep_visible_idle_agents(&self, cx: &mut Context<Self>) {
        let mut ids = HashSet::new();
        let limit = self.workspace.preferences.idle_agents as usize;
        if limit != 0
            && self.pages.settings.is_none()
            && let Some(tab) = self.workspace.active_tab()
        {
            for pane in self.workspace.layout(tab).leaf_ids() {
                if let Some(id) = self.workspace.session_for_pane(pane) {
                    ids.insert(id);
                }
            }
        }
        crate::conversation::turn_driver::idle(limit, ids, cx);
    }
}
