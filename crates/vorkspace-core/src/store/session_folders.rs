//! Project folder membership and publication against the current saved groups.
use super::{sessions, Store};
use crate::session_groups::{FolderDestination, Groups};

impl Store {
    pub fn groups(&self, cwd: &str) -> Result<Groups, String> {
        self.groups_from(self.setting(&format!("groups:{cwd}"))?.as_deref())
    }

    fn groups_from(&self, saved: Option<&str>) -> Result<Groups, String> {
        if let Some(saved) = saved {
            let decoded = serde_json::from_str(saved);
            return decoded.map_err(|error| error.to_string());
        }
        Ok(Groups::default())
    }

    /// Merge with the latest project folders across independent stores.
    pub fn edit_groups(
        &self,
        cwd: &str,
        edit: impl FnOnce(&mut Groups) -> Result<(), String>,
    ) -> Result<(), String> {
        let key = format!("groups:{cwd}");
        let tx = self.write_transaction()?;
        let mut groups = self.groups(cwd)?;
        edit(&mut groups)?;
        self.save_setting(&key, &sessions::encode(&groups)?)?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// App-requested moves recheck the current Bot's access in the write transaction.
    pub fn move_bot_folder_member(
        &self,
        caller: i64,
        session: i64,
        project: &str,
        destination: FolderDestination,
    ) -> Result<(), String> {
        self.edit_groups(project, |groups| {
            self.check_app_target(caller, session, project)?;
            groups.move_sessions(&[session], destination)
        })
    }

    /// Scope checks and folder changes share a single write transaction.
    pub fn move_sessions_to_folder(
        &self,
        project: &str,
        sessions: &[i64],
        destination: FolderDestination,
    ) -> Result<(), String> {
        if sessions.is_empty() {
            return Ok(());
        }
        self.edit_groups(project, |groups| {
            for &id in sessions {
                let summary = self.session(id)?;
                if summary.is_none_or(|session| session.cwd != project) {
                    return Err(
                        "A selected conversation is outside this project or was removed.".into(),
                    );
                }
            }
            groups.move_sessions(sessions, destination)
        })
    }

    pub(super) fn remove_folder_members(
        &self,
        project: &str,
        sessions: &[i64],
    ) -> Result<(), String> {
        let key = format!("groups:{project}");
        if let Some(saved) = self.setting(&key)? {
            let mut groups = self.groups_from(Some(&saved))?;
            groups.remove_sessions(sessions);
            self.save_setting(&key, &sessions::encode(&groups)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_moves_are_atomic_for_selected_sessions_and_scoped_to_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("folders.db");
        let store = Store::open_vorkspace(&path).unwrap();
        let first = store.create("codex", "/alpha").unwrap().id;
        let second = store.create("omp", "/alpha").unwrap().id;
        let unrelated = store.create("codex", "/beta").unwrap().id;
        for (project, id) in [("/alpha", first), ("/beta", unrelated)] {
            store
                .edit_groups(project, |groups| {
                    let folder = groups.create_folder(&[id], "same-id".into()).unwrap();
                    groups.rename_folder(&folder, "Same name");
                    Ok(())
                })
                .unwrap();
        }
        let peer = Store::open_vorkspace(&path).unwrap();
        assert!(peer
            .move_sessions_to_folder(
                "/alpha",
                &[first, unrelated],
                FolderDestination::New("Mixed selection".into()),
            )
            .is_err());
        assert_eq!(
            store.groups("/alpha").unwrap().folder_of(first).unwrap().id,
            "same-id"
        );
        assert_eq!(
            store
                .groups("/beta")
                .unwrap()
                .folder_of(unrelated)
                .unwrap()
                .id,
            "same-id"
        );
        peer.move_sessions_to_folder(
            "/alpha",
            &[first, second],
            FolderDestination::New("New group".into()),
        )
        .unwrap();
        let groups = store.groups("/alpha").unwrap();
        assert_eq!(groups.folders.len(), 1);
        assert_eq!(groups.folders[0].name, "New group");
        assert_eq!(groups.folders[0].session_ids, [first, second]);
        peer.move_sessions_to_folder("/alpha", &[second], FolderDestination::Unfiled)
            .unwrap();
        assert_eq!(
            store.groups("/alpha").unwrap().folders[0].session_ids,
            [first]
        );
        assert_eq!(
            store.groups("/beta").unwrap().folders[0].session_ids,
            [unrelated]
        );
    }
}
