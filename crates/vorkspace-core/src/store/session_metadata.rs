//! Small sidebar metadata can be gathered before the UI constructs chat entities.
use super::Store;
use crate::session_groups;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Default)]
pub struct SessionSidebarMetadata {
    pub drafts: HashSet<i64>,
    pub groups: HashMap<String, session_groups::Groups>,
}

impl Store {
    /// Reads no transcript bodies or full agent settings. Call this on a loader
    /// thread, before handing the snapshot to the interactive shell.
    pub fn session_sidebar_metadata(&self, projects: &[String]) -> SessionSidebarMetadata {
        SessionSidebarMetadata {
            drafts: self.draft_sessions().unwrap_or_default(),
            groups: projects
                .iter()
                .filter_map(|project| {
                    self.groups(project)
                        .ok()
                        .map(|groups| (project.clone(), groups))
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn sidebar_fields_stay_readable_when_a_provider_option_is_damaged() {
        let store = Store::test(Path::new(":memory:")).unwrap();
        let first = store.create("codex", "/project").unwrap();
        let second = store.create("claude", "/other").unwrap();
        store
            .conn
            .execute_batch("UPDATE sessions SET preferences=json_set(preferences,'$.effort',1)")
            .unwrap();
        assert!(store.agent_preferences(first.id).is_err());
        assert!(store.agent_preferences(second.id).is_err());
        let snapshot = store.session_sidebar_metadata(&["/work/first".into()]);
        assert!(snapshot.groups.contains_key("/work/first"));
        assert!(!snapshot.groups.contains_key("/work/second"));
    }
}
