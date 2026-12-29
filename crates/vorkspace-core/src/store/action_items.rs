//! Personal action items. Only the user can change existing items.
use super::Store;
use crate::session::new_id;
use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

const ITEMS: &str = "home/action-items";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: String,
    pub title: String,
    /// Local calendar date, optionally followed by a 24-hour time.
    pub due: Option<String>,
    pub done: bool,
}

impl ActionItem {
    /// Keep local calendar times local, just like dates. Time on its own means today.
    pub fn deadline(date: &str, time: &str, today: NaiveDate) -> Result<Option<String>, String> {
        let date = date.trim();
        let time = time.trim();
        if date.is_empty() && time.is_empty() {
            return Ok(None);
        }
        let date = match date.to_ascii_lowercase().as_str() {
            "" | "today" => today,
            "tomorrow" => today.succ_opt().ok_or("Date out of range.")?,
            _ => parse_date(date)?,
        };
        if time.is_empty() {
            return Ok(Some(date.to_string()));
        }
        let mut time = time.to_ascii_lowercase().replace(' ', "");
        if !time.contains(':') && (time.ends_with("am") || time.ends_with("pm")) {
            time.insert_str(time.len() - 2, ":00");
        }
        let time = ["%H:%M", "%I:%M%p"]
            .iter()
            .find_map(|format| NaiveTime::parse_from_str(&time, format).ok())
            .ok_or("Enter a time like 14:30 or 2:30 pm.")?;
        Ok(Some(format!("{date} {}", time.format("%H:%M"))))
    }

    fn checked(mut self) -> Result<Self, String> {
        let title = self.title.trim();
        if title.is_empty() || title.chars().count() > 240 || title.chars().any(char::is_control) {
            return Err("Enter an item of up to 240 characters on one line.".into());
        }
        if let Some(value) = &self.due {
            let (date, time) = value
                .split_once(' ')
                .map_or((value.as_str(), None), |(d, t)| (d, Some(t)));
            parse_date(date)?;
            if time.is_some_and(|time| {
                !NaiveTime::parse_from_str(time, "%H:%M")
                    .is_ok_and(|v| v.format("%H:%M").to_string() == time)
            }) {
                return Err("Enter a time like 14:30 or leave it empty.".into());
            }
        }
        if title.len() != self.title.len() {
            self.title = title.to_owned();
        }
        Ok(self)
    }
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .ok()
        .filter(|date| value.len() == 10 && date.to_string() == value)
        .ok_or_else(|| "Use YYYY-MM-DD or leave the due date empty.".into())
}

pub enum ActionEdit {
    Add {
        title: String,
        due: Option<String>,
    },
    Update {
        before: ActionItem,
        title: String,
        due: Option<String>,
    },
    Toggle(ActionItem),
    Delete(ActionItem),
}

impl Store {
    pub fn action_items(&self) -> Result<Vec<ActionItem>, String> {
        self.setting(ITEMS)?
            .map(|raw| {
                serde_json::from_str(&raw)
                    .map_err(|_| "Could not read saved action items.".to_string())
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    /// Validate the item and its recipient together after the chat has loaded.
    /// A question can be saved before another window has seen its prompt.
    pub fn check_action_send(
        &self,
        item: &ActionItem,
        owner: &str,
        session: i64,
    ) -> Result<(), String> {
        let tx = super::sql(self.conn.unchecked_transaction())?;
        let roster = crate::bot::Roster::load(self)?;
        if roster.get(owner).and_then(|bot| bot.session_id) != Some(session)
            || !self.action_items()?.contains(item)
        {
            return Err("The item or conversation changed. Check it before sending.".into());
        }
        if self.bot_question(session)?.is_some() {
            return Err("Answer the Bot’s open question before sending another request.".into());
        }
        super::sql(tx.commit())
    }

    /// Re-read under SQLite's writer lock. Different rows merge naturally
    /// and a stale click cannot overwrite another window's edit.
    pub fn edit_action_item(&self, edit: ActionEdit) -> Result<(), String> {
        let tx = self.write_transaction()?;
        self.apply_action_edit(edit)?;
        tx.commit().map_err(|e| e.to_string())
    }

    /// The caller holds the writer lock. For a Chief addition, commit the
    /// new item and the command receipt in the same transaction.
    pub(super) fn apply_action_edit(&self, edit: ActionEdit) -> Result<(), String> {
        let stale = "This item changed in another window. Check it again.";
        let mut items = self.action_items()?;
        let index = |before: &ActionItem| items.iter().position(|i| i == before).ok_or(stale);
        match edit {
            ActionEdit::Add { title, due } => {
                let item = ActionItem {
                    id: new_id(),
                    title,
                    due,
                    done: false,
                };
                items.insert(0, item.checked()?);
            }
            ActionEdit::Update { before, title, due } => {
                let n = index(&before)?;
                items[n] = ActionItem {
                    title,
                    due,
                    ..before
                }
                .checked()?;
            }
            ActionEdit::Toggle(before) => {
                let n = index(&before)?;
                items[n].done = !before.done;
            }
            ActionEdit::Delete(before) => {
                let n = index(&before)?;
                items.remove(n);
            }
        }
        self.save_setting(
            ITEMS,
            &serde_json::to_string(&items).map_err(|e| e.to_string())?,
        )
    }
}

#[test]
fn deadlines_use_local_calendar_days_and_an_optional_wall_clock_time() {
    let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
    let deadline = |date, time| ActionItem::deadline(date, time, today);
    assert_eq!(deadline("", "").unwrap(), None);
    for (day, time, expected) in [
        ("today", "", "2026-12-31"),
        ("", "12 am", "2026-12-31 00:00"),
        ("Tomorrow", "2:30 pm", "2027-01-01 14:30"),
        ("2028-02-29", "12 pm", "2028-02-29 12:00"),
        ("2027-03-01", "23:59", "2027-03-01 23:59"),
    ] {
        assert_eq!(deadline(day, time).unwrap().as_deref(), Some(expected));
    }
    for (day, time) in [("2027-02-29", ""), ("", "24:00"), ("", "13 pm")] {
        assert!(deadline(day, time).is_err());
    }
}

#[test]
fn personal_items_survive_reopen_and_concurrent_edits_cannot_restore_removed_items() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("home.db");
    let db = Store::open_vorkspace(&path).unwrap();
    let add = |text: &str, due: Option<&str>| ActionEdit::Add {
        title: text.into(),
        due: due.map(str::to_owned),
    };
    assert!(db.edit_action_item(add("", None)).is_err());
    assert!(db.edit_action_item(add("a", Some("2027-02-29"))).is_err());
    db.edit_action_item(add("Alpha", Some("2028-02-29")))
        .unwrap();
    let other = Store::open_existing(&path).unwrap();
    let a = other.action_items().unwrap().remove(0);
    db.edit_action_item(add("Beta", None)).unwrap();
    other
        .edit_action_item(ActionEdit::Toggle(a.clone()))
        .unwrap();
    assert!(db.edit_action_item(ActionEdit::Delete(a)).is_err());
    let both = db.action_items().unwrap();
    assert_eq!(both.len(), 2);
    assert!(both[1].done);
    let b = both[0].clone();
    other
        .edit_action_item(ActionEdit::Delete(b.clone()))
        .unwrap();
    assert!(db.edit_action_item(ActionEdit::Toggle(b)).is_err());
    let saved = Store::read_vorkspace(&path)
        .unwrap()
        .action_items()
        .unwrap();
    assert_eq!(saved, both[1..]);
}
