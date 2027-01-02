//! The desktop folder list is independent of layout, session history and the
//! currently selected conversation. Only the settings writer changes it.
use super::{Roster, Store};
use rusqlite::OptionalExtension;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn canonical(path: &Path) -> Result<String, String> {
    if !path.is_absolute() {
        return Err("Choose an absolute folder path.".into());
    }
    let path = path
        .canonicalize()
        .map_err(|error| format!("Cannot open {}: {error}", path.display()))?;
    if !path.is_dir() || path.parent().is_none() {
        return Err("Choose a folder inside a volume.".into());
    }
    path.into_os_string()
        .into_string()
        .map_err(|_| "This folder name cannot be represented as text.".into())
}

pub(crate) fn canonical_folders(folders: Vec<PathBuf>) -> Result<Vec<String>, String> {
    let mut saved: Vec<String> = Vec::new();
    for folder in folders {
        let folder = canonical(&folder)?;
        if !saved.contains(&folder) {
            saved.push(folder);
        }
    }
    Ok(saved)
}

/// The saved folder list, detached from the store. Looking at folders can
/// hang on a disconnected volume, so do it without holding the database.
pub struct SharedFolders {
    saved: Vec<String>,
    #[cfg(any(test, feature = "test-support"))]
    fixtures: Vec<String>,
}

impl SharedFolders {
    fn resolve(&self, path: &Path) -> Result<String, String> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(path) = path.to_str().filter(|path| {
            self.fixtures
                .iter()
                .any(|root| Path::new(path).starts_with(root))
        }) {
            return Ok(path.to_owned());
        }
        canonical(path)
    }

    fn still_granted(&self, root: &str) -> bool {
        // A root that was replaced with a symlink must never silently grant the
        // target, even when it no longer exists at application launch.
        self.resolve(Path::new(root))
            .is_ok_and(|actual| actual == root)
    }

    pub fn first_available(&self) -> Result<&str, String> {
        self.saved
            .iter()
            .find(|root| self.still_granted(root))
            .map(String::as_str)
            .ok_or_else(|| "Add an available folder in Settings → Filesystem.".into())
    }

    /// A missing folder stays visible in Settings but is never forwarded to
    /// a provider.
    pub fn available(mut self) -> AvailableFolders {
        let roots = std::mem::take(&mut self.saved);
        let available = roots
            .iter()
            .filter(|root| self.still_granted(root))
            .cloned()
            .collect();
        self.saved = roots;
        AvailableFolders {
            available,
            shared: self,
        }
    }
}

pub struct AvailableFolders {
    available: Vec<String>,
    shared: SharedFolders,
}

impl Store {
    pub fn shared_folders(&self) -> Result<SharedFolders, String> {
        Ok(SharedFolders {
            saved: self.filesystem_roots()?,
            #[cfg(any(test, feature = "test-support"))]
            fixtures: self.fixture_folders.borrow().clone(),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn share_for_test(&self, roots: &[impl AsRef<str>]) -> Result<(), String> {
        let roots: Vec<_> = roots.iter().map(|r| r.as_ref().to_owned()).collect();
        self.fixture_folders.borrow_mut().clone_from(&roots);
        let mut roster = Roster::load(self)?;
        roster.filesystem = roots;
        roster.save(self)
    }

    /// Every team's folders. Saved choices include offline ones, so they can
    /// still be removed.
    pub fn filesystem_roots(&self) -> Result<Vec<String>, String> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT json_object('bots', json('[]'), 'hidden_sessions', json('[]'),
                    'filesystem', json(COALESCE(json_extract(value, '$.filesystem'), '[]')),
                    'teams', json(COALESCE(json_extract(value, '$.teams'), '[]')))
                 FROM settings WHERE key = 'bot-roster'",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(raw) = raw else {
            return Ok(Vec::new());
        };
        let roster: Roster =
            serde_json::from_str(&raw).map_err(|e| format!("Cannot read shared folders: {e}"))?;
        Ok(roster.all_folders())
    }

    /// One team's folders. `None` is the first team.
    fn team_folders(&self, team: Option<&str>) -> Result<SharedFolders, String> {
        Ok(SharedFolders {
            saved: Roster::load(self)?.folders(team).to_vec(),
            ..self.shared_folders()?
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn available_filesystem(&self) -> Result<Vec<String>, String> {
        Ok(self.shared_folders()?.available().available)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn bind_filesystem_for_test(
        &self,
        session: &crate::session::Session,
        settings: &mut crate::agent::Settings,
    ) -> Result<(), String> {
        let folders = self.shared_folders()?.available();
        self.bind_filesystem(session, settings, folders)
    }

    /// Apply an edit to the latest saved list. A stale window adding a new
    /// folder must not implicitly restore one removed in a different window.
    pub fn update_filesystem(
        &self,
        add: Vec<PathBuf>,
        remove: Option<String>,
    ) -> Result<Roster, String> {
        self.update_team_folders(None, add, remove)
    }

    /// The same edit for one team. `None` is the first team.
    pub fn update_team_folders(
        &self,
        team: Option<&str>,
        add: Vec<PathBuf>,
        remove: Option<String>,
    ) -> Result<Roster, String> {
        self.edit_team_with(team, add, remove.into_iter().collect(), |_| Ok(()))
    }

    /// Folder changes and anything else about the team are saved together.
    pub(in crate::store) fn edit_team_with(
        &self,
        team: Option<&str>,
        add: Vec<PathBuf>,
        remove: Vec<String>,
        edit: impl FnOnce(&mut Roster) -> Result<(), String>,
    ) -> Result<Roster, String> {
        let add = canonical_folders(add)?;
        let tx = self.write_transaction()?;
        let previous = Roster::load(self)?;
        let mut next = previous.clone();
        edit(&mut next)?;
        let roots = match team {
            None => &mut next.filesystem,
            Some(id) => {
                let team = next.teams.iter_mut().find(|team| team.id == id);
                &mut team.ok_or("This team was removed.")?.folders
            }
        };
        for remove in remove {
            // Each live CLI has the whole set. Its process permissions cannot
            // be changed after launch. Don't claim a revocation has taken
            // effect while any CLI can still be using the previous set.
            if roots.contains(&remove) {
                let active: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM local_submissions
                        WHERE phase IN ('reserved','dispatching','accepted'))",
                        [],
                        |row| row.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                if active {
                    return Err("Finish or stop active sessions before removing a shared folder. The running sessions still have access.".into());
                }
            }
            roots.retain(|path| *path != remove);
        }
        for path in add {
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
        next.sync_filesystem();
        let encoded = serde_json::to_string(&next).map_err(|e| e.to_string())?;
        self.save_setting("bot-roster", &encoded)?;
        tx.commit().map_err(|e| e.to_string())?;
        next.refresh_changed_homes(self, &previous);
        Ok(next.with_baseline(Some(Arc::new(encoded))))
    }

    /// Bind the settings only after reserving this turn. The existing
    /// submission lifecycle then keeps the grant stable while the CLI owns it.
    pub fn bind_filesystem(
        &self,
        session: &crate::session::Session,
        settings: &mut crate::agent::Settings,
        folders: AvailableFolders,
    ) -> Result<(), String> {
        settings.filesystem_roots = None;
        if self.filesystem_roots()? != folders.shared.saved {
            return Err("The shared folders just changed. Try again.".into());
        }
        let cwd = Path::new(&session.cwd);
        let roster = Roster::load(self)?;
        // A Bot and its sessions get their own team's folders. One of the
        // user's sessions gets those of the team whose folder it is in.
        let owner = match &settings.bot {
            Some(bot) => roster.get(&bot.id),
            None => roster.of_task(session.id),
        };
        let team = match owner {
            Some(owner) => roster.team_id(&owner.id),
            None => {
                let path = folders.shared.resolve(cwd)?;
                roster.team_for_path(Path::new(&path)).flatten()
            }
        };
        let granted = roster.folders(team);
        let mut roots = folders.available;
        roots.retain(|root| granted.contains(root));
        let mut own_home = false;
        if let Some(bot) = &mut settings.bot {
            let owner = roster
                .get(&bot.id)
                .ok_or("This Bot is no longer available.")?;
            if !owner.owns_internal_session(session.id) {
                return Err("This conversation no longer belongs to this Bot.".into());
            }
            let root = super::root(self);
            if bot.root != root {
                return Err(
                    "This Bot’s storage location has changed. Reopen its conversation.".into(),
                );
            }
            // A Bot can always use its own app-managed memory directory.
            // Older conversations with unrelated cwd still need an explicit grant.
            let home = crate::bot::home::codex_cwd(&root, &bot.id, cwd)?;
            if let Some(data) = root.parent().and_then(|p| p.canonicalize().ok()) {
                let expected = data.join("bots").join(&bot.id);
                own_home =
                    home == expected && expected.canonicalize().ok().as_ref() == Some(&expected);
            }
            bot.projects.clone_from(&roots);
        }
        if !own_home {
            let path = folders.shared.resolve(cwd)?;
            if !roots.iter().any(|root| Path::new(&path).starts_with(root)) {
                return Err(
                    "To continue this session, add its folder in Settings → Filesystem.".into(),
                );
            }
        }
        settings.filesystem_roots = Some(roots);
        Ok(())
    }

    /// Ordinary tabs, splits and provider handoffs use the same grant check.
    /// Hold the write transaction through insertion so another window cannot
    /// withdraw the selected folder between checking it and saving the tab.
    pub fn create_direct_session(
        &self,
        provider: &str,
        cwd: &str,
        title: Option<&str>,
        settings: &crate::agent::Settings,
    ) -> Result<crate::session::Session, String> {
        let tx = self.write_transaction()?;
        let cwd = self.working_directory(Some(cwd))?;
        let session = self.create_configured(provider, &cwd, title, settings)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(session)
    }

    /// Choose the first available directory when omitted. A supplied folder
    /// may be an unambiguous top-level name or a directory nested in a grant.
    pub fn working_directory(&self, requested: Option<&str>) -> Result<String, String> {
        directory_in(self.shared_folders()?, requested)
    }

    /// The same choice, within the folders of this Bot's team.
    pub(in crate::store) fn bot_directory(
        &self,
        bot: &crate::bot::Bot,
        requested: Option<&str>,
    ) -> Result<String, String> {
        directory_in(self.team_folders(bot.team.as_deref())?, requested)
    }
}

fn directory_in(folders: SharedFolders, requested: Option<&str>) -> Result<String, String> {
    let Some(requested) = requested else {
        return folders.first_available().map(str::to_owned);
    };
    let path = Path::new(requested);
    if !path.is_absolute() {
        let mut matches = folders.saved.iter().filter(|root| {
            Path::new(root)
                .file_name()
                .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(requested))
                && folders.still_granted(root)
        });
        return match (matches.next(), matches.next()) {
            (Some(root), None) => Ok(root.clone()),
            _ => Err("Choose a shared folder by its absolute path.".into()),
        };
    }
    // Look only at the folder this is in. Another one being offline has
    // nothing to do with it.
    let resolved = folders.resolve(path)?;
    if folders
        .saved
        .iter()
        .any(|root| Path::new(&resolved).starts_with(root) && folders.still_granted(root))
    {
        return Ok(resolved);
    }
    if folders.saved.is_empty() {
        folders.first_available()?;
    }
    Err("This directory is outside the folders in Settings → Filesystem.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn settings_propagate_to_existing_new_and_stale_editors_and_survive_reopen() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().canonicalize().unwrap();
        let db_path = folder.join("data.sqlite");
        let db = Store::test(&db_path).unwrap();
        let mut old = Roster::default();
        for name in ["Chief", "River"] {
            let mut bot = old.draft();
            bot.name = name.into();
            old.create(bot).unwrap();
        }
        old.save(&db).unwrap();
        // Old per-Bot authority must not become an app-wide grant.
        let mut stale = Roster::load(&db).unwrap();
        assert!(stale.bots.iter().all(|bot| bot.projects.is_empty()));
        let roots = vec![folder.to_str().unwrap().to_owned()];
        let mut current = db
            .update_filesystem(vec![folder.clone(), folder.join(".")], None)
            .unwrap();
        assert!(current.bots.iter().all(|bot| bot.projects == roots));
        let mut teammate = stale.draft();
        teammate.name = "Aster".into();
        stale.create(teammate).unwrap();
        stale.save(&db).unwrap();
        current.bots[0].projects.push("/untrusted".into());
        current.bots[0].name = "Lead".into();
        current.save(&db).unwrap();
        let before_remove = Roster::load(&db).unwrap();
        assert_eq!(before_remove.bots.len(), 3);
        assert!(before_remove.bots.iter().all(|bot| bot.projects == roots));
        db.update_filesystem(vec![], Some(roots[0].clone()))
            .unwrap();
        stale.bots[1].name = "Riley".into();
        stale.save(&db).unwrap();
        drop(db);
        let reopened = Store::test(&db_path).unwrap();
        reopened
            .initialize_main_bot(Some(roots[0].as_str()))
            .unwrap();
        let after = Roster::load(&reopened).unwrap();
        assert_eq!(after.bots[1].name, "Riley");
        assert!(after.bots.iter().all(|bot| bot.projects.is_empty()));
        assert!(reopened.available_filesystem().unwrap().is_empty());
        assert!(reopened.working_directory(None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn canonical_folder_checks_handle_subfolders_bad_batches_offline_roots_and_symlink_changes() {
        use std::os::unix::fs::symlink;
        let db = Store::test(Path::new(":memory:")).unwrap();
        db.initialize_main_bot(None).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let a = root.join("team");
        let b = root.join("team-other");
        fs::create_dir_all(a.join("src")).unwrap();
        fs::create_dir(&b).unwrap();
        symlink(&a, root.join("alias")).unwrap();
        assert!(db
            .update_filesystem(vec![a.clone(), root.join("missing")], None)
            .is_err());
        assert!(db.filesystem_roots().unwrap().is_empty());
        db.update_filesystem(vec![a.clone(), root.join("alias")], None)
            .unwrap();
        assert_eq!(db.filesystem_roots().unwrap(), [a.to_str().unwrap()]);
        assert_eq!(
            db.working_directory(Some("team")).unwrap(),
            a.to_str().unwrap()
        );
        let child = a.join("src");
        assert_eq!(
            db.working_directory(child.to_str()).unwrap(),
            child.to_str().unwrap()
        );
        symlink(&b, a.join("outside")).unwrap();
        for forbidden in [&b, &a.join("outside"), &a.join("../team-other")] {
            assert!(db.working_directory(forbidden.to_str()).is_err());
        }
        fs::rename(&a, root.join("backup")).unwrap();
        assert!(db.working_directory(None).is_err());
        symlink(&b, &a).unwrap();
        assert!(db.working_directory(None).is_err());
        assert_eq!(db.filesystem_roots().unwrap().len(), 1);
        db.update_filesystem(vec![], Some(a.to_str().unwrap().to_owned()))
            .unwrap();
        assert!(db.filesystem_roots().unwrap().is_empty());
    }

    #[test]
    fn direct_sessions_cannot_reuse_a_removed_folder_for_a_split_or_handoff() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let db = Store::test(&base.join("db.sqlite")).unwrap();
        db.initialize_main_bot(None).unwrap();
        let parent = base.join("shared");
        let nested = parent.join("src");
        fs::create_dir_all(&nested).unwrap();
        let cwd = nested.to_str().unwrap();
        let create = |title| db.create_direct_session("codex", cwd, title, &Default::default());
        assert!(create(None).is_err());
        db.update_filesystem(vec![parent.clone()], None).unwrap();
        let session = create(None).unwrap();
        assert_eq!(session.cwd, cwd);
        db.update_filesystem(vec![], Some(parent.to_str().unwrap().into()))
            .unwrap();
        assert!(create(None).is_err());
        assert!(create(Some("Handoff")).is_err());
        assert_eq!(db.sessions().unwrap().len(), 1);
        assert_eq!(db.session(session.id).unwrap().unwrap().cwd, cwd);
        db.update_filesystem(vec![nested.clone()], None).unwrap();
        assert!(create(Some("Handoff")).is_ok());
    }

    #[test]
    fn live_reservations_block_removal_and_old_sessions_cannot_restore_access() {
        use crate::{agent::Settings, store::SubmissionInput};
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let (a, b) = (base.join("a"), base.join("b"));
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let db = Store::test(&base.join("db.sqlite")).unwrap();
        db.initialize_main_bot(None).unwrap();
        db.update_filesystem(vec![a.clone(), b.clone()], None)
            .unwrap();
        let session = db.create("codex", a.to_str().unwrap()).unwrap();
        let mut settings = Settings {
            filesystem_roots: Some(vec!["/stale".into()]),
            ..Default::default()
        };
        db.reserve_local_submission(
            session.id,
            SubmissionInput {
                attempt_id: "live".into(),
                user_turn_id: "message".into(),
                payload_json: "{}".into(),
                user_turn: None,
            },
        )
        .unwrap();
        db.bind_filesystem_for_test(&session, &mut settings)
            .unwrap();
        assert_eq!(
            settings.filesystem_roots.as_ref().unwrap(),
            &db.filesystem_roots().unwrap()
        );
        assert!(db
            .update_filesystem(vec![], Some(b.to_str().unwrap().into()))
            .is_err());
        assert_eq!(db.filesystem_roots().unwrap().len(), 2);
        db.dispatch_local_submission("live").unwrap();
        assert!(db
            .update_filesystem(vec![], Some(a.to_str().unwrap().into()))
            .is_err());
        db.settle_local_submission("live", "failed", None).unwrap();
        db.update_filesystem(vec![], Some(a.to_str().unwrap().into()))
            .unwrap();
        assert!(db
            .bind_filesystem_for_test(&session, &mut settings)
            .is_err());
        assert!(settings.filesystem_roots.is_none());
        assert!(db.load(session.id).is_ok());
        let stale_json = serde_json::json!({"filesystem_roots":["/untrusted"]});
        assert!(serde_json::from_value::<Settings>(stale_json)
            .unwrap()
            .filesystem_roots
            .is_none());
    }

    #[test]
    fn a_bot_home_is_private_and_follows_the_shared_folders() {
        use crate::agent::Settings;
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let db = Store::test(&base.join("db.sqlite")).unwrap();
        db.initialize_main_bot(None).unwrap();
        let root = super::super::root(&db);
        let mut roster = Roster::load(&db).unwrap();
        let bot = &mut roster.bots[0];
        let alias = crate::bot::home::ensure(&root, bot).unwrap();
        let session = db.create("codex", alias.to_str().unwrap()).unwrap();
        bot.session_id = Some(session.id);
        let mut settings = Settings {
            bot: Some(bot.launch_context(root, "unused".into())),
            ..Default::default()
        };
        roster.save(&db).unwrap();
        db.bind_filesystem_for_test(&session, &mut settings)
            .unwrap();
        assert_eq!(settings.filesystem_roots, Some(vec![]));
        let a = base.join("a");
        let b = base.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        db.update_filesystem(vec![a.clone(), b.clone()], None)
            .unwrap();
        db.bind_filesystem_for_test(&session, &mut settings)
            .unwrap();
        assert_eq!(settings.bot.as_ref().unwrap().projects.len(), 2);
        let other = db.create("claude", alias.to_str().unwrap()).unwrap();
        assert!(db.bind_filesystem_for_test(&other, &mut settings).is_err());
        db.update_filesystem(vec![], Some(a.to_str().unwrap().into()))
            .unwrap();
        db.bind_filesystem_for_test(&session, &mut settings)
            .unwrap();
        assert_eq!(settings.bot.unwrap().projects, [b.to_str().unwrap()]);
    }
}
