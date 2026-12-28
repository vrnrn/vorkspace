//! Non-session pane identities. Layout IDs belong to the workspace; they are
//! never sent to the session store or used as synthetic conversations.
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum AppPane {
    Bot(String),
    BotDocument {
        bot: String,
        document: String,
    },
    Search,
    Board,
    Sessions,
    Files {
        project: String,
        bot: Option<String>,
    },
}

impl AppPane {
    /// Only standalone files constrain the project's split layout.
    pub fn layout_project(&self) -> Option<&str> {
        match self {
            Self::Files { project, .. } => Some(project),
            _ => None,
        }
    }
    pub fn file_bot(&self) -> Option<&str> {
        match self {
            Self::Files { bot, .. } => bot.as_deref(),
            _ => None,
        }
    }

    pub fn same_resource(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Files { project: a, bot: x }, Self::Files { project: b, bot: y }) => {
                x == y && vorkspace_core::files::path_key(a) == vorkspace_core::files::path_key(b)
            }
            _ => self == other,
        }
    }
}

impl Workspace {
    /// Detached files and app views share one collision-free layout ID space.
    /// Retained descriptors reserve IDs even after a tab closes.
    pub fn fresh_pane_id(&self) -> Option<i64> {
        self.app_panes
            .keys()
            .chain(self.file_owners.keys())
            .chain(self.tabs.iter())
            .chain(self.layouts.keys())
            .copied()
            .chain(self.layouts.values().flat_map(|layout| layout.leaf_ids()))
            .chain(self.scope_focus.values().copied())
            .min()
            .unwrap_or(0)
            .min(0)
            .checked_sub(1)
    }

    pub fn app_pane(&mut self, content: AppPane) -> Option<i64> {
        if let Some(id) = self
            .app_panes
            .iter()
            .find_map(|(&id, pane)| pane.same_resource(&content).then_some(id))
        {
            return Some(id);
        }
        let id = self.fresh_pane_id()?;
        self.app_panes.insert(id, content);
        Some(id)
    }

    pub(super) fn retain_app_panes(&mut self) {
        self.app_panes.retain(|id, pane| {
            *id < 0
                && !self.file_owners.contains_key(id)
                && (!matches!(pane, AppPane::Files { .. })
                    || self.file_panes.get(id).is_some_and(|r| !r.tabs.is_empty()))
        });
    }

    pub fn counts_toward_pane_limit(&self, id: i64) -> bool {
        !self.file_owners.contains_key(&id)
            && self
                .app_panes
                .get(&id)
                .is_none_or(|pane| !matches!(pane, AppPane::Files { .. }))
    }
}
