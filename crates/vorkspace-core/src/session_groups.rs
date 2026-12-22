//! Session folders and sidebar reminders, independent of storage.
use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

/// A session folder in a project's groups.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub session_ids: Vec<i64>,
    #[serde(default)]
    pub collapsed: bool,
    /// Index into the tab group palette; missing or 0 is the default wash.
    #[serde(default)]
    pub color_index: Option<usize>,
    /// Folder pickers allow a custom hex color in addition to a palette.
    #[serde(default)]
    pub custom_color: Option<String>,
}

/// A project's folders, and whether its Pinned and Reminders groups are folded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Groups {
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub pinned_collapsed: bool,
    #[serde(default)]
    pub reminders_collapsed: bool,
}

pub enum FolderDestination {
    Existing(String),
    New(String),
    Unfiled,
}

impl FolderDestination {
    pub fn from_parts(folder: Option<&str>, name: Option<&str>) -> Self {
        match (folder, name) {
            (_, Some(name)) => Self::New(name.to_owned()),
            (Some(folder), None) => Self::Existing(folder.to_owned()),
            (None, None) => Self::Unfiled,
        }
    }
}

impl Groups {
    pub(crate) fn move_sessions(
        &mut self,
        ids: &[i64],
        destination: FolderDestination,
    ) -> Result<(), String> {
        match destination {
            FolderDestination::New(name) => {
                if let Some(folder) =
                    self.create_folder(ids, uuid::Uuid::new_v4().simple().to_string())
                {
                    self.rename_folder(&folder, &name);
                }
            }
            FolderDestination::Existing(folder) => {
                if self.folder(&folder).is_none() {
                    return Err("Folder not found.".into());
                }
                for &id in ids {
                    self.add_to_folder(&folder, id);
                }
            }
            FolderDestination::Unfiled => self.remove_sessions(ids),
        }
        Ok(())
    }
    pub fn folder_of(&self, session: i64) -> Option<&Folder> {
        self.folders
            .iter()
            .find(|f| f.session_ids.contains(&session))
    }
    pub(crate) fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }
    fn folder_mut(&mut self, id: &str) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|f| f.id == id)
    }
    fn unique_name(&self, base: &str) -> String {
        let taken = |name: &str| self.folders.iter().any(|f| f.name == name);
        if !taken(base) {
            return base.into();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|name| !taken(name))
            .unwrap()
    }
    fn remove_empty(&mut self) {
        self.folders.retain(|f| !f.session_ids.is_empty());
    }
    /// A new folder, first in the list, takes the sessions from their old ones.
    pub fn create_folder(&mut self, sessions: &[i64], id: String) -> Option<String> {
        let mut ids = Vec::new();
        for &session in sessions {
            if !ids.contains(&session) {
                ids.push(session);
            }
        }
        if ids.is_empty() {
            return None;
        }
        self.remove_sessions(&ids);
        let name = self.unique_name("New folder");
        self.folders.insert(
            0,
            Folder {
                id: id.clone(),
                name,
                session_ids: ids,
                collapsed: false,
                color_index: None,
                custom_color: None,
            },
        );
        Some(id)
    }
    /// Moves the session into the folder and opens it.
    pub fn add_to_folder(&mut self, folder: &str, session: i64) {
        if self.folder(folder).is_none() {
            return;
        }
        if self.folder_of(session).is_none_or(|f| f.id != folder) {
            for f in &mut self.folders {
                f.session_ids.retain(|&id| id != session);
            }
            if let Some(f) = self.folder_mut(folder) {
                f.session_ids.push(session);
            }
            self.remove_empty();
        }
        if let Some(f) = self.folder_mut(folder) {
            f.collapsed = false;
        }
    }
    /// Takes the sessions out of their folders; emptied folders go too.
    pub(crate) fn remove_sessions(&mut self, sessions: &[i64]) {
        for f in &mut self.folders {
            f.session_ids.retain(|id| !sessions.contains(id));
        }
        self.remove_empty();
    }
    pub fn rename_folder(&mut self, folder: &str, name: &str) {
        let name = name.trim();
        if !name.is_empty() {
            if let Some(f) = self.folder_mut(folder) {
                f.name = name.into();
            }
        }
    }
    pub fn set_color(&mut self, folder: &str, color_index: Option<usize>) {
        if let Some(f) = self.folder_mut(folder) {
            f.color_index = color_index.filter(|&ix| ix > 0);
            f.custom_color = None;
        }
    }
}

pub(crate) const REMINDER_PRESETS: [&str; 5] = [
    "reminder:1h",
    "reminder:3h",
    "reminder:evening",
    "reminder:tomorrow",
    "reminder:next-week",
];

/// reminderTime in local wall-clock time; None for a time already past.
pub fn reminder_at(preset: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let nine = NaiveTime::from_hms_opt(9, 0, 0)?;
    let at = match preset {
        "reminder:1h" => return Some(now + Duration::hours(1)),
        "reminder:3h" => return Some(now + Duration::hours(3)),
        "reminder:evening" => now.date().and_time(NaiveTime::from_hms_opt(18, 0, 0)?),
        "reminder:tomorrow" => (now.date() + Duration::days(1)).and_time(nine),
        "reminder:next-week" => {
            // The next Monday, a week out when today is Monday.
            let weekday = now.weekday().num_days_from_sunday() as i64;
            let ahead = match (8 - weekday) % 7 {
                0 => 7,
                days => days,
            };
            (now.date() + Duration::days(ahead)).and_time(nine)
        }
        _ => return None,
    };
    (at > now).then_some(at)
}

/// sessionReminderPresets: id, label and whether it can still be chosen.
pub fn reminder_presets(now: NaiveDateTime) -> Vec<(&'static str, String, bool)> {
    let clock = |hours| {
        reminder_at(hours, now)
            .map(|at| at.format("%-H:%M").to_string())
            .unwrap_or_default()
    };
    vec![
        (
            REMINDER_PRESETS[0],
            format!("In 1 hour ({})", clock(REMINDER_PRESETS[0])),
            true,
        ),
        (
            REMINDER_PRESETS[1],
            format!("In 3 hours ({})", clock(REMINDER_PRESETS[1])),
            true,
        ),
        (
            REMINDER_PRESETS[2],
            "This evening (18:00)".into(),
            reminder_at(REMINDER_PRESETS[2], now).is_some(),
        ),
        (REMINDER_PRESETS[3], "Tomorrow (9:00)".into(), true),
        (REMINDER_PRESETS[4], "Next week (Mon 9:00)".into(), true),
    ]
}

/// formatReminderTime: "Mon, Oct 19, 15:00".
pub fn format_reminder(at: NaiveDateTime) -> String {
    at.format("%a, %b %-d, %-H:%M").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
    }

    #[test]
    fn folders_move_sessions_and_drop_when_emptied() {
        let mut groups = Groups::default();
        let a = groups.create_folder(&[1, 2, 2], "a".into()).unwrap();
        assert_eq!(groups.folders[0].name, "New folder");
        assert_eq!(groups.folders[0].session_ids, vec![1, 2]);
        let b = groups.create_folder(&[2], "b".into()).unwrap();
        assert_eq!(groups.folders[0].name, "New folder 2");
        assert_eq!(groups.folder(&a).unwrap().session_ids, vec![1]);
        groups.folders[0].collapsed = true;
        groups.add_to_folder(&a, 2);
        assert!(groups.folder(&b).is_none(), "its last session left");
        let folder = groups.folder(&a).unwrap();
        assert_eq!(folder.session_ids, vec![1, 2]);
        assert!(!folder.collapsed, "adding opens the folder");
        groups.rename_folder(&a, "  ");
        groups.rename_folder(&a, " Work ");
        assert_eq!(groups.folder(&a).unwrap().name, "Work");
        groups.remove_sessions(&[1, 2]);
        assert!(groups.folders.is_empty());
    }

    #[test]
    fn reminder_presets_follow_the_local_clock() {
        let monday_noon = at(2026, 10, 19, 12, 5);
        assert_eq!(
            reminder_at("reminder:1h", monday_noon),
            Some(at(2026, 10, 19, 13, 5))
        );
        assert_eq!(
            reminder_at("reminder:evening", monday_noon),
            Some(at(2026, 10, 19, 18, 0))
        );
        assert_eq!(
            reminder_at("reminder:evening", at(2026, 10, 19, 18, 0)),
            None
        );
        assert_eq!(
            reminder_at("reminder:tomorrow", monday_noon),
            Some(at(2026, 10, 20, 9, 0))
        );
        assert_eq!(
            reminder_at("reminder:next-week", monday_noon),
            Some(at(2026, 10, 26, 9, 0))
        );
        assert_eq!(
            reminder_at("reminder:next-week", at(2026, 10, 25, 22, 0)),
            Some(at(2026, 10, 26, 9, 0))
        );
        let presets = reminder_presets(at(2026, 10, 19, 19, 0));
        assert_eq!(presets[0].1, "In 1 hour (20:00)");
        assert!(!presets[2].2, "this evening has passed");
        assert_eq!(format_reminder(monday_noon), "Mon, Oct 19, 12:05");
    }
}
