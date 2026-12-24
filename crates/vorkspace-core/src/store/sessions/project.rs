//! Project removal only owns the confirmed sessions in this exact folder.
use super::{sql, Session, Store};
use crate::{
    bot::Roster,
    files::{is_equal_or_inside as within, path_key},
};
use std::{collections::HashSet, path::Path};

pub fn session_ids<'a>(
    path: &str,
    sessions: impl IntoIterator<Item = &'a Session>,
) -> Result<Vec<i64>, String> {
    if !Path::new(path).is_absolute()
        || Path::new(path).components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return Err("Open the project using its absolute folder path first.".into());
    }
    let key = path_key(path);
    let mut ids = Vec::new();
    for session in sessions {
        if path_key(&session.cwd) == key {
            ids.push(session.id);
        } else if within(&session.cwd, path) {
            return Err("A conversation uses a nested project. Remove it separately first.".into());
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

pub fn check_bots(roster: &Roster, path: &str, ids: &[i64]) -> Result<(), String> {
    if let Some(bot) = roster
        .bots
        .iter()
        .find(|bot| bot.projects.iter().any(|p| within(p, path)))
    {
        return Err(format!(
            "Remove this folder from {}’s Bot settings before deleting the project.",
            bot.name
        ));
    }
    if roster.bots.iter().any(|bot| {
        bot.session_id.is_some_and(|id| ids.contains(&id))
            || bot.habit_sessions.iter().any(|id| ids.contains(id))
    }) || roster.hidden_sessions.iter().any(|id| ids.contains(id))
    {
        return Err("A Bot is associated with this project's conversations; remove that association separately first.".into());
    }
    Ok(())
}

impl Store {
    /// Read the confirmed set and its owners in the same snapshot as the deletion.
    /// A concurrent commit invalidates the snapshot before the first write.
    pub fn delete_project(&self, path: &str, expected: &[i64], layout: &str) -> Result<(), String> {
        self.require_writable()?;
        let tx = sql(self.conn.unchecked_transaction())?;
        let sessions = self.read_sessions()?;
        if session_ids(path, &sessions)? != expected {
            return Err(
                "Conversations changed after confirmation. Review them and try again.".into(),
            );
        }
        if let Ok(root) = std::fs::canonicalize(path) {
            let mut checked = HashSet::new();
            for session in &sessions {
                if expected.binary_search(&session.id).is_err()
                    && checked.insert(&session.cwd)
                    && std::fs::canonicalize(&session.cwd)
                        .is_ok_and(|candidate| candidate.starts_with(&root))
                {
                    return Err(
                        "A conversation uses an alias of this project. Remove it separately first."
                            .into(),
                    );
                }
            }
        }
        check_bots(&Roster::load(self)?, path, expected)?;
        self.save_ui_state(layout)?;
        self.delete_sessions(tx, expected)
    }
}
