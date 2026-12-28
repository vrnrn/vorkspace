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

fn still_granted(root: &str) -> bool {
    // A root that was replaced with a symlink must never silently grant the
    // target, even when it no longer exists at application launch.
    canonical(Path::new(root)).is_ok_and(|actual| actual == root)
}

impl Store {
    /// A pre-upgrade roster may contain independent assignments. Giving their
    /// union to everyone would widen access without a user decision. Existing
    /// conversations remain available and never turn their cwd into a grant.
    pub fn initialize_filesystem(&self) -> Result<(), String> {
        if self.configured_filesystem()?.is_none() {
            self.update_filesystem(Vec::new(), None)?;
        }
        Ok(())
    }

    /// Saved choices include offline folders, so they can still be removed.
    pub fn filesystem_roots(&self) -> Result<Vec<String>, String> {
        Ok(self.configured_filesystem()?.unwrap_or_default())
    }

    pub fn configured_filesystem(&self) -> Result<Option<Vec<String>>, String> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT json_extract(value, '$.filesystem') FROM settings WHERE key = 'bot-roster'",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        raw.map(|roots| {
            serde_json::from_str(&roots).map_err(|e| format!("Cannot read shared folders: {e}"))
        })
        .transpose()
    }

    /// Used off the UI thread at point of use. A missing folder stays visible
    /// in Settings but is never forwarded to a provider.
    pub fn available_filesystem(&self) -> Result<Option<Vec<String>>, String> {
        Ok(self.configured_filesystem()?.map(|mut roots| {
            roots.retain(|root| still_granted(root));
            roots
        }))
    }

    /// Apply an edit to the latest saved list. A stale window adding a new
    /// folder must not implicitly restore one removed in a different window.
    pub fn update_filesystem(
        &self,
        add: Vec<PathBuf>,
        remove: Option<String>,
    ) -> Result<Roster, String> {
        let add = add
            .into_iter()
            .map(|path| canonical(&path))
            .collect::<Result<Vec<_>, _>>()?;
        let tx = self.write_transaction()?;
        let previous = Roster::load(self)?;
        let mut next = previous.clone();
        let roots = next.filesystem.get_or_insert_with(Vec::new);
        if let Some(remove) = remove {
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
    ) -> Result<(), String> {
        settings.filesystem_roots = None;
        let Some(mut roots) = self.available_filesystem()? else {
            return Ok(());
        };
        let cwd = Path::new(&session.cwd);
        let mut own_home = false;
        if let Some(bot) = &mut settings.bot {
            let roster = Roster::load(self)?;
            let owner = roster
                .get(&bot.id)
                .ok_or("This Bot is no longer available.")?;
            if owner.session_id != Some(session.id) && !owner.habit_sessions.contains(&session.id) {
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
            if settings.team_review {
                let [requested] = bot.projects.as_slice() else {
                    return Err("Choose one folder for this team review.".into());
                };
                let path = canonical(Path::new(requested))?;
                if !roots.iter().any(|root| Path::new(&path).starts_with(root)) {
                    return Err("This review folder is no longer shared.".into());
                }
                roots = vec![path];
            }
            bot.projects.clone_from(&roots);
        }
        if !own_home {
            let path = canonical(cwd)?;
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
        let cwd = if self.configured_filesystem()?.is_some() {
            self.working_directory(Some(cwd))?
        } else {
            cwd.to_owned()
        };
        let session = self.create_configured(provider, &cwd, title, settings)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(session)
    }

    /// Choose the first available directory when omitted. A supplied folder
    /// may be an unambiguous top-level name or a directory nested in a grant.
    pub fn working_directory(&self, requested: Option<&str>) -> Result<String, String> {
        let roots = self.available_filesystem()?.unwrap_or_default();
        let default = roots
            .first()
            .ok_or("Add an available folder in Settings → Filesystem.")?;
        let requested = requested.unwrap_or(default);
        let path = Path::new(requested);
        if !path.is_absolute() {
            let mut matches = roots.iter().filter(|root| {
                Path::new(root)
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(requested))
            });
            return match (matches.next(), matches.next()) {
                (Some(root), None) => Ok(root.clone()),
                _ => Err("Choose a shared folder by its absolute path.".into()),
            };
        }
        let resolved = canonical(path)?;
        if roots
            .iter()
            .any(|root| Path::new(&resolved).starts_with(root))
        {
            return Ok(resolved);
        }
        Err("This directory is outside the folders in Settings → Filesystem.".into())
    }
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
            let mut bot = old.draft(vec![format!("/private-{name}")]);
            bot.name = name.into();
            old.create(bot).unwrap();
        }
        old.save(&db).unwrap();
        // Old per-Bot authority must not become an app-wide grant.
        db.initialize_filesystem().unwrap();
        let mut stale = Roster::load(&db).unwrap();
        assert!(stale.bots.iter().all(|bot| bot.projects.is_empty()));
        let roots = vec![folder.to_str().unwrap().to_owned()];
        let mut current = db
            .update_filesystem(vec![folder.clone(), folder.join(".")], None)
            .unwrap();
        assert!(current.bots.iter().all(|bot| bot.projects == roots));
        let mut teammate = stale.draft(vec!["/private".into()]);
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
        reopened.initialize_filesystem().unwrap();
        let after = Roster::load(&reopened).unwrap();
        assert_eq!(after.bots[1].name, "Riley");
        assert!(after.bots.iter().all(|bot| bot.projects.is_empty()));
        assert_eq!(reopened.available_filesystem().unwrap(), Some(vec![]));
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
        db.bind_filesystem(&session, &mut settings).unwrap();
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
        assert!(db.bind_filesystem(&session, &mut settings).is_err());
        assert!(settings.filesystem_roots.is_none());
        assert!(db.load(session.id).is_ok());
        let stale_json = serde_json::json!({"filesystem_roots":["/untrusted"]});
        assert!(serde_json::from_value::<Settings>(stale_json)
            .unwrap()
            .filesystem_roots
            .is_none());
    }

    #[test]
    fn a_bot_home_is_private_and_review_scope_never_inherits_every_shared_folder() {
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
        db.bind_filesystem(&session, &mut settings).unwrap();
        assert_eq!(settings.filesystem_roots, Some(vec![]));
        let a = base.join("a");
        let b = base.join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        db.update_filesystem(vec![a.clone(), b.clone()], None)
            .unwrap();
        db.bind_filesystem(&session, &mut settings).unwrap();
        assert_eq!(settings.bot.as_ref().unwrap().projects.len(), 2);
        let other = db.create("claude", alias.to_str().unwrap()).unwrap();
        assert!(db.bind_filesystem(&other, &mut settings).is_err());
        settings.team_review = true;
        settings.bot.as_mut().unwrap().projects = vec![a.to_str().unwrap().into()];
        db.bind_filesystem(&session, &mut settings).unwrap();
        assert_eq!(
            settings.filesystem_roots,
            Some(vec![a.to_str().unwrap().into()])
        );
        db.update_filesystem(vec![], Some(a.to_str().unwrap().into()))
            .unwrap();
        assert!(db.bind_filesystem(&session, &mut settings).is_err());
        settings.team_review = false;
        db.bind_filesystem(&session, &mut settings).unwrap();
        assert_eq!(settings.bot.unwrap().projects, [b.to_str().unwrap()]);
    }
}
