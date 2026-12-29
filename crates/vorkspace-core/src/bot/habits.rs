//! Bot habit schedules, run claiming and run-history policy.
use super::files;
use crate::files::FileSnapshot;
use chrono::{DateTime, Datelike, Duration, Local, Timelike};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::Path};
pub mod change;
pub use change::FileChange;
pub(crate) const MAX: usize = 20;
const MAX_NAME_CHARS: usize = 120;
const MAX_INSTRUCTIONS_BYTES: usize = 32000;
const GRACE_MS: u64 = 2 * 60 * 60 * 1000;
pub const TIMEOUT_MS: u64 = 60 * 60 * 1000;
pub const APPROVAL_WAIT_MS: u64 = 12 * 60 * 60 * 1000;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    #[serde(rename = "kind")]
    pub schedule_kind: String,
    #[serde(default)]
    pub minute: u32,
    #[serde(default = "nine")]
    pub time: String,
    #[serde(default = "monday")]
    pub day_of_week: u32,
}
fn nine() -> String {
    "09:00".into()
}
fn monday() -> u32 {
    1
}
impl Default for Schedule {
    fn default() -> Self {
        Self {
            schedule_kind: "daily".into(),
            minute: 0,
            time: nine(),
            day_of_week: 1,
        }
    }
}
impl Schedule {
    pub fn validate(&self) -> Result<(), String> {
        let (h, m) = self.time.split_once(':').ok_or("Time must be HH:MM")?;
        if !["hourly", "daily", "weekdays", "weekly"].contains(&self.schedule_kind.as_str())
            || h.len() != 2
            || m.len() != 2
            || h.parse::<u32>().ok().is_none_or(|h| h > 23)
            || m.parse::<u32>().ok().is_none_or(|m| m > 59)
            || self.minute > 59
            || self.day_of_week > 6
        {
            return Err("Choose hourly, daily, weekdays or weekly, a valid 24-hour time, minute 0–59 and weekday 0–6".into());
        }
        Ok(())
    }
    pub fn label(&self) -> String {
        match self.schedule_kind.as_str() {
            "hourly" => format!("Hourly at :{:02}", self.minute),
            "weekdays" => format!("Weekdays at {}", self.time),
            "weekly" => format!(
                "{} at {}",
                [
                    "Sunday",
                    "Monday",
                    "Tuesday",
                    "Wednesday",
                    "Thursday",
                    "Friday",
                    "Saturday"
                ][self.day_of_week.min(6) as usize],
                self.time
            ),
            _ => format!("Daily at {}", self.time),
        }
    }
    pub fn next(&self, after: u64) -> Result<u64, String> {
        self.validate()?;
        let first = after
            .checked_add(60_000 - after % 60_000)
            .and_then(|at| i64::try_from(at).ok())
            .ok_or("Invalid schedule date")?;
        let mut at = DateTime::from_timestamp_millis(first).ok_or("Invalid schedule date")?;
        let hour = self.time[..2].parse::<u32>().unwrap();
        let minute = self.time[3..].parse::<u32>().unwrap();
        // Round and advance real minutes in UTC. Mutating Local wall time can
        // return None during a repeated hour. Keep the existing predicate
        // policy: both repeated instants qualify; nonexistent times are skipped.
        for _ in 0..8 * 24 * 60 {
            let local = at.with_timezone(&Local);
            let day = local.weekday().num_days_from_sunday();
            let matches = if self.schedule_kind == "hourly" {
                local.minute() == self.minute
            } else {
                local.hour() == hour
                    && local.minute() == minute
                    && match self.schedule_kind.as_str() {
                        "weekdays" => (1..=5).contains(&day),
                        "weekly" => day == self.day_of_week,
                        _ => true,
                    }
            };
            if matches {
                return Ok(at.timestamp_millis().max(0) as u64);
            }
            at = at
                .checked_add_signed(Duration::minutes(1))
                .ok_or("Invalid schedule date")?;
        }
        Err("No next habit run found".into())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Habit {
    pub id: String,
    pub name: String,
    pub instructions: String,
    pub schedule: Schedule,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub next_run_at: u64,
    pub last_run_at: Option<u64>,
    pub last_outcome: Option<String>,
    pub last_error: Option<String>,
    #[serde(default, deserialize_with = "read_history")]
    pub runs: Vec<Run>,
    #[serde(default)]
    pub run_requested: bool,
    #[serde(default)]
    pub running_since: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_session: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_card: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only_when_changed: Option<FileChange>,
}
fn yes() -> bool {
    true
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub at: u64,
    #[serde(default)]
    pub duration_ms: u64,
    pub outcome: String,
    pub report: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Edit<'a> {
    pub name: Option<&'a str>,
    pub instructions: Option<&'a str>,
    pub schedule: Option<&'a Schedule>,
    pub enabled: Option<bool>,
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "Provide a habit name of up to {MAX_NAME_CHARS} characters"
        ));
    }
    Ok(())
}

fn validate_instructions(instructions: &str) -> Result<(), String> {
    if instructions.trim().is_empty() || instructions.len() > MAX_INSTRUCTIONS_BYTES {
        return Err(format!(
            "Provide habit instructions of up to {MAX_INSTRUCTIONS_BYTES} bytes"
        ));
    }
    Ok(())
}

impl Habit {
    pub fn new(
        name: String,
        instructions: String,
        schedule: Schedule,
        now: u64,
    ) -> Result<Self, String> {
        validate_name(&name)?;
        validate_instructions(&instructions)?;
        let next_run_at = schedule.next(now)?;
        Ok(Self {
            id: super::new_id(),
            name: name.trim().into(),
            instructions: instructions.trim().into(),
            schedule,
            enabled: true,
            created_at: now,
            next_run_at,
            last_run_at: None,
            last_outcome: None,
            last_error: None,
            runs: Vec::new(),
            run_requested: false,
            running_since: None,
            running_session: None,
            from_card: None,
            only_when_changed: None,
        })
    }

    fn apply_edit(&mut self, edit: &Edit<'_>, now: u64) -> Result<(), String> {
        if let Some(name) = edit.name {
            validate_name(name)?;
            self.name = name.trim().into();
        }
        if let Some(instructions) = edit.instructions {
            validate_instructions(instructions)?;
            self.instructions = instructions.into();
        }
        if edit.schedule.is_some() || edit.enabled == Some(true) {
            self.next_run_at = edit.schedule.unwrap_or(&self.schedule).next(now)?;
        }
        if let Some(schedule) = edit.schedule {
            self.schedule = schedule.clone();
        }
        if let Some(enabled) = edit.enabled {
            self.enabled = enabled;
        }
        Ok(())
    }
    pub fn due(&self, now: u64) -> bool {
        self.running_since.is_none()
            && (self.run_requested
                || self.enabled
                    && self
                        .only_when_changed
                        .as_ref()
                        .is_none_or(|change| change.blocked.is_none())
                    && self.next_run_at <= now
                    && now - self.next_run_at <= GRACE_MS)
    }
    pub fn submission_id(&self, session: i64, at: u64) -> String {
        format!("habit:{session}:{at}:{}", self.id)
    }

    /// Say so when an occurrence passed without running. One entry covers the
    /// whole gap, however many times it repeats.
    fn record_missed(&mut self, now: u64) {
        let blocked = self
            .only_when_changed
            .as_ref()
            .is_some_and(|change| change.blocked.is_some());
        if blocked || self.next_run_at == 0 {
            return;
        }
        let error = if self.running_since.is_some() {
            "The previous run was still going."
        } else {
            "Vorkspace was closed, asleep or busy at the scheduled time."
        };
        self.last_run_at = Some(self.next_run_at);
        self.last_outcome = Some("missed".into());
        self.last_error = Some(error.into());
        self.runs.insert(
            0,
            Run {
                at: self.next_run_at.min(now),
                duration_ms: 0,
                outcome: "missed".into(),
                report: None,
                error: Some(error.into()),
            },
        );
        self.runs.truncate(20);
    }

    pub fn finish(&mut self, run: Run, output: Option<FileSnapshot>) {
        if let Some(change) = &mut self.only_when_changed {
            change.finish(
                matches!(run.outcome.as_str(), "posted" | "quiet"),
                run.at.saturating_add(run.duration_ms),
                run.error.as_deref(),
                output,
            );
        }
        self.last_run_at = Some(run.at);
        self.last_outcome = Some(run.outcome.clone());
        self.last_error = run.error.clone();
        self.running_since = None;
        self.running_session = None;
        self.runs.insert(0, run);
        self.runs.truncate(20);
    }
}
pub fn load(root: &Path, id: &str) -> Result<Vec<Habit>, String> {
    let file = files::read(root, id, "habits.json")?;
    parse(file.text.as_deref())
}

pub fn add(root: &Path, bot: &str, habit: Habit) -> Result<Habit, String> {
    update(root, bot, |all| {
        all.push(habit.clone());
        Ok(())
    })?;
    Ok(habit)
}

pub fn edit(root: &Path, bot: &str, id: &str, edit: Edit<'_>, now: u64) -> Result<Habit, String> {
    change_habit(root, bot, id, |habit| {
        habit.apply_edit(&edit, now)?;
        Ok(habit.clone())
    })
}

pub fn toggle(root: &Path, bot: &str, id: &str, now: u64) -> Result<(), String> {
    change_habit(root, bot, id, |habit| {
        habit.apply_edit(
            &Edit {
                enabled: Some(!habit.enabled),
                ..Edit::default()
            },
            now,
        )
    })
}

pub fn request_run(root: &Path, bot: &str, id: &str) -> Result<Habit, String> {
    change_habit(root, bot, id, |habit| {
        habit.run_requested = true;
        Ok(habit.clone())
    })
}

/// Changing the source starts a fresh baseline; active work keeps ownership
/// of its captured snapshot until it settles.
pub fn configure_change(
    root: &Path,
    bot: &str,
    id: &str,
    condition: Option<FileChange>,
    projects: &[String],
) -> Result<(), String> {
    let condition = condition
        .map(|condition| FileChange::new(condition.project, condition.path))
        .transpose()?;
    if let Some(condition) = &condition {
        condition.validate()?;
        condition.assigned_project(projects)?;
    }
    change_habit(root, bot, id, |habit| {
        if habit.running_since.is_some() || habit.run_requested {
            return Err("Wait for this Habit to finish before changing its condition".into());
        }
        let same_source = match (&habit.only_when_changed, &condition) {
            (Some(current), Some(next)) => {
                crate::files::path_key(&current.project) == crate::files::path_key(&next.project)
                    && current.path == next.path
            }
            (None, None) => true,
            _ => false,
        };
        if same_source {
            return Ok(());
        }
        habit.only_when_changed = condition.clone();
        Ok(())
    })
}

/// Deliberate recovery after the person has reviewed a failed or uncertain
/// occurrence. The next check samples the current file before any new turn.
pub fn retry_change(root: &Path, bot: &str, id: &str, now: u64) -> Result<(), String> {
    change_habit(root, bot, id, |habit| {
        if habit.running_since.is_some() || habit.run_requested || !habit.enabled {
            return Err(
                "Resume the Habit and wait for active work before retrying the change".into(),
            );
        }
        let condition = habit
            .only_when_changed
            .as_mut()
            .ok_or("This Habit has no file condition")?;
        if condition.blocked.take().is_some() {
            condition.changed_during_run = false;
            habit.next_run_at = now;
        }
        Ok(())
    })
}

pub fn remove(root: &Path, bot: &str, id: &str) -> Result<bool, String> {
    update(root, bot, |all| {
        let before = all.len();
        all.retain(|habit| habit.id != id);
        Ok(all.len() != before)
    })
}

fn change_habit<T>(
    root: &Path,
    bot: &str,
    id: &str,
    mut change: impl FnMut(&mut Habit) -> Result<T, String>,
) -> Result<T, String> {
    update(root, bot, |all| {
        let habit = all
            .iter_mut()
            .find(|habit| habit.id == id)
            .ok_or("Habit not found")?;
        change(habit)
    })
}

fn parse(text: Option<&str>) -> Result<Vec<Habit>, String> {
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
        return Ok(Vec::new());
    };
    // A malformed definition must not silently vanish on the next edit.
    let habits: Vec<Habit> =
        serde_json::from_str(text).map_err(|e| format!("Cannot read habits: {e}"))?;
    if habits.len() > MAX {
        return Err(format!("At most {MAX} habits per Bot"));
    }
    let mut ids = std::collections::HashSet::new();
    for h in &habits {
        if !files::valid_id(&h.id) || h.id.len() > 128 || !ids.insert(&h.id) {
            return Err("Each habit needs a unique ID".into());
        }
        if h.name.trim().is_empty() || h.instructions.trim().is_empty() {
            return Err("A habit needs a name and instructions".into());
        }
        h.schedule.validate()?;
        if let Some(condition) = &h.only_when_changed {
            condition.validate()?;
        }
    }
    Ok(habits)
}

// Damage to one old report must not disable its schedule or controls.
fn read_history<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<Vec<Run>, D::Error> {
    let serde_json::Value::Array(items) = serde_json::Value::deserialize(reader)? else {
        return Ok(Vec::new());
    };
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value::<Run>(item).ok())
        .filter(|run| {
            matches!(
                run.outcome.as_str(),
                "posted" | "quiet" | "failed" | "interrupted" | "missed"
            )
        })
        .take(20)
        .collect())
}
pub fn started_cards(habits: &[Habit]) -> HashSet<String> {
    habits
        .iter()
        .filter_map(|h| h.id.strip_prefix("card-").map(str::to_owned))
        .collect()
}

pub struct ScheduleCheck {
    pub started_cards: HashSet<String>,
    pub due: bool,
    pub running: bool,
    pub next_at: Option<u64>,
    pub recovered: Vec<(i64, Run)>,
}

pub fn submission_occurrence(session: i64, key: &str) -> Option<(&str, u64)> {
    let (owner, tail) = key.strip_prefix("habit:")?.split_once(':')?;
    let (claimed, habit) = tail.split_once(':')?;
    let claimed = claimed.parse().ok()?;
    (owner.parse::<i64>().ok()? == session && habit.len() <= 128 && files::valid_id(habit))
        .then_some((habit, claimed))
}

impl ScheduleCheck {
    fn from(habits: &[Habit], now: u64, recovered: Vec<(i64, Run)>) -> Self {
        Self {
            started_cards: started_cards(habits),
            due: habits.iter().any(|habit| habit.due(now)),
            running: habits.iter().any(|habit| habit.running_since.is_some()),
            next_at: habits
                .iter()
                .filter(|habit| habit.enabled)
                .filter(|habit| {
                    habit
                        .only_when_changed
                        .as_ref()
                        .is_none_or(|change| change.blocked.is_none())
                })
                .map(|habit| habit.next_run_at)
                .min(),
            recovered,
        }
    }
}

/// A live receipt keeps its claim. Only an expired schedule or terminal
/// receipt needs a write. The recovery callback returns None for live work.
pub fn check_schedule(
    root: &Path,
    id: &str,
    now: u64,
    mut recover: impl FnMut(&Habit, u64) -> Result<Option<(Run, Option<FileSnapshot>)>, String>,
) -> Result<ScheduleCheck, String> {
    let snapshot = load(root, id)?;
    let expired = |habit: &Habit| habit.enabled && now.saturating_sub(habit.next_run_at) > GRACE_MS;
    if !snapshot
        .iter()
        .any(|habit| habit.running_since.is_some() || expired(habit))
    {
        return Ok(ScheduleCheck::from(&snapshot, now, Vec::new()));
    }
    update(root, id, |all| {
        let mut recovered = Vec::new();
        for habit in all.iter_mut() {
            let run = habit
                .running_since
                .map(|at| recover(habit, at))
                .transpose()?
                .flatten();
            if let Some((run, output)) = run {
                if let Some(session) = habit.running_session {
                    recovered.push((session, run.clone()));
                }
                habit.finish(run, output);
            }
            if expired(habit) {
                habit.record_missed(now);
                habit.next_run_at = habit.schedule.next(now)?;
            }
        }
        Ok(ScheduleCheck::from(all, now, recovered))
    })
}

pub fn claim_due(root: &Path, id: &str, now: u64) -> Result<Option<Habit>, String> {
    claim_due_with_projects(root, id, now, || Ok(Vec::new()))
}

pub fn claim_due_with_projects(
    root: &Path,
    id: &str,
    now: u64,
    mut projects: impl FnMut() -> Result<Vec<String>, String>,
) -> Result<Option<Habit>, String> {
    update(root, id, |all| {
        if all.iter().any(|habit| habit.running_since.is_some()) {
            return Ok(None);
        }
        for habit in all.iter_mut().filter(|habit| habit.due(now)) {
            let manual = habit.run_requested;
            if let Some(condition) = habit.only_when_changed.as_mut().filter(|_| !manual) {
                let run = match projects() {
                    Ok(projects) => condition.observe(&projects, now),
                    Err(error) => {
                        condition.checks = condition.checks.saturating_add(1);
                        condition.last_check_at = Some(now);
                        condition.last_error = Some(error.chars().take(500).collect());
                        false
                    }
                };
                if !run {
                    habit.next_run_at = habit.schedule.next(now)?;
                    continue;
                }
            }
            habit.running_since = Some(now);
            habit.run_requested = false;
            if let Some(condition) = &mut habit.only_when_changed {
                condition.attempts = condition.attempts.saturating_add(1);
            }
            if !manual || habit.next_run_at <= now {
                habit.next_run_at = habit.schedule.next(now)?;
            }
            return Ok(Some(habit.clone()));
        }
        Ok(None)
    })
}

pub fn update<T>(
    root: &Path,
    id: &str,
    mut change: impl FnMut(&mut Vec<Habit>) -> Result<T, String>,
) -> Result<T, String> {
    for _ in 0..5 {
        let file = files::read(root, id, "habits.json")?;
        let mut habits = parse(file.text.as_deref())?;
        let result = change(&mut habits)?;
        if habits.len() > MAX {
            return Err(format!("At most {MAX} habits per Bot"));
        }
        if file.text.is_none() && habits.is_empty() {
            return Ok(result);
        }
        let text = serde_json::to_string_pretty(&habits).map_err(|e| e.to_string())? + "\n";
        if file.text.as_ref() == Some(&text) {
            return Ok(result);
        }
        match files::save(root, id, "habits.json", &text, Some(&file.hash)) {
            Ok(_) => return Ok(result),
            Err(e) if e == files::CONFLICT => continue,
            Err(e) => return Err(e),
        }
    }
    Err("Habits kept changing; try again".into())
}
/// A quiet final reply must suppress earlier progress messages too.
pub fn run_report(rows: &[crate::transcript::Row]) -> Option<String> {
    report(&crate::response::last_message(rows))
}

pub(super) fn report(text: &str) -> Option<String> {
    let t = text.trim();
    let simple = t
        .chars()
        .filter(|c| !c.is_whitespace() && !"`*.".contains(*c))
        .collect::<String>();
    if simple == "NOTHING_TO_REPORT" {
        return None;
    }
    let text = t.trim_end_matches("NOTHING_TO_REPORT").trim();
    (!text.is_empty()).then(|| text.chars().take(4000).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedules_advance_real_minutes_through_dst_folds_and_gaps() {
        const CHILD: &str = "VORKSPACE_HABIT_DST_TEST";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "bot::habits::tests::schedules_advance_real_minutes_through_dst_folds_and_gaps",
                    "--exact",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("TZ", "America/Los_Angeles")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        use chrono::TimeZone;
        let utc = |month, day, hour, minute| {
            chrono::Utc
                .with_ymd_and_hms(2026, month, day, hour, minute, 0)
                .single()
                .unwrap()
                .timestamp_millis() as u64
        };
        let first_fold = utc(11, 1, 8, 30);
        let second_fold = utc(11, 1, 9, 30);
        assert_eq!(
            DateTime::from_timestamp_millis(first_fold as i64)
                .unwrap()
                .with_timezone(&Local)
                .hour(),
            1
        );
        let daily = Schedule {
            time: "01:30".into(),
            ..Schedule::default()
        };
        assert_eq!(
            daily.next(first_fold).unwrap(),
            second_fold,
            "both repeated instants retain the existing matching policy"
        );
        assert_eq!(daily.next(second_fold).unwrap(), utc(11, 2, 9, 30));
        assert_eq!(
            Schedule::default().next(first_fold).unwrap(),
            utc(11, 1, 17, 0)
        );
        assert_eq!(
            Schedule::default().next(second_fold).unwrap(),
            utc(11, 1, 17, 0)
        );
        let hourly = Schedule {
            schedule_kind: "hourly".into(),
            minute: 30,
            ..Schedule::default()
        };
        assert_eq!(hourly.next(first_fold).unwrap(), second_fold);
        assert_eq!(hourly.next(utc(3, 8, 9, 59)).unwrap(), utc(3, 8, 10, 30));
        let skipped = Schedule {
            time: "02:30".into(),
            ..Schedule::default()
        };
        assert_eq!(
            skipped.next(utc(3, 8, 9, 0)).unwrap(),
            utc(3, 9, 9, 30),
            "the missing local time skips to the next valid day"
        );
        assert!(Schedule::default().next(u64::MAX).is_err());
    }

    #[test]
    fn saving_an_unchanged_condition_preserves_newer_pending_work_and_baseline() {
        let root = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let now = 1_792_411_200_000;
        std::fs::write(project.path().join("status.txt"), "A").unwrap();
        let (habit, projects) = conditional(root.path(), project.path(), now);
        let claim =
            |at| claim_due_with_projects(root.path(), "bot", at, || Ok(projects.clone())).unwrap();
        assert!(claim(now).is_none());
        let stale_form = load(root.path(), "bot").unwrap()[0]
            .only_when_changed
            .clone();
        std::fs::write(project.path().join("status.txt"), "B").unwrap();
        force_due(root.path(), now + 1000);
        assert!(claim(now + 1000).is_some());
        finish_change(root.path(), now + 1000, "interrupted");
        let current = load(root.path(), "bot").unwrap()[0]
            .only_when_changed
            .clone();
        configure_change(root.path(), "bot", &habit.id, stale_form, &projects).unwrap();
        let saved = load(root.path(), "bot").unwrap()[0]
            .only_when_changed
            .clone();
        assert_eq!(
            serde_json::to_value(saved).unwrap(),
            serde_json::to_value(current).unwrap()
        );
        assert!(
            claim(now + 2000).is_none(),
            "a stale no-op save cannot clear the recovery block"
        );
        configure_change(
            root.path(),
            "bot",
            &habit.id,
            Some(FileChange::new(projects[0].clone(), "another-status.txt".into()).unwrap()),
            &projects,
        )
        .unwrap();
        let changed = load(root.path(), "bot").unwrap()[0]
            .only_when_changed
            .clone()
            .unwrap();
        assert!(
            changed.baseline.is_none() && changed.pending.is_none() && changed.blocked.is_none()
        );
        assert_eq!(
            changed.checks, 0,
            "a different source still starts a new baseline"
        );
    }

    fn conditional(root: &Path, project: &Path, now: u64) -> (Habit, Vec<String>) {
        let projects = vec![project
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned()];
        let mut habit = Habit::new(
            "Build status".into(),
            "Review status".into(),
            Schedule::default(),
            now,
        )
        .unwrap();
        habit.only_when_changed =
            Some(FileChange::new(projects[0].clone(), "status.txt".into()).unwrap());
        habit.next_run_at = now;
        (add(root, "bot", habit).unwrap(), projects)
    }

    fn force_due(root: &Path, now: u64) {
        update(root, "bot", |all| {
            all[0].next_run_at = now;
            Ok(())
        })
        .unwrap();
    }

    fn finish_change(root: &Path, now: u64, outcome: &str) {
        update(root, "bot", |all| {
            all[0].finish(
                Run {
                    at: now,
                    duration_ms: 100,
                    outcome: outcome.into(),
                    report: None,
                    error: (outcome == "failed" || outcome == "interrupted")
                        .then(|| "Review this attempt".into()),
                },
                None,
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn conditional_habits_baseline_skip_and_advance_only_the_handled_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let now = 1_792_411_200_000;
        std::fs::write(project.path().join("status.txt"), "A").unwrap();
        let (_, projects) = conditional(root.path(), project.path(), now);
        let claim = |now| {
            claim_due_with_projects(root.path(), "bot", now, || Ok(projects.clone())).unwrap()
        };
        assert!(
            claim(now).is_none(),
            "first read is a baseline, not a provider turn"
        );
        let baseline = load(root.path(), "bot").unwrap()[0]
            .only_when_changed
            .as_ref()
            .unwrap()
            .baseline
            .clone();
        force_due(root.path(), now + 1000);
        assert!(claim(now + 1000).is_none());
        std::fs::write(project.path().join("status.txt"), "B").unwrap();
        force_due(root.path(), now + 2000);
        let b = claim(now + 2000).unwrap();
        let condition = b.only_when_changed.unwrap();
        assert_eq!(condition.baseline, baseline);
        let handled_b = condition.in_flight.clone();
        assert_eq!(condition.pending, handled_b);
        assert!(
            claim(now + 2001).is_none(),
            "only one occurrence can own the Bot"
        );
        std::fs::write(project.path().join("status.txt"), "C").unwrap();
        finish_change(root.path(), now + 2000, "quiet");
        let saved = load(root.path(), "bot")
            .unwrap()
            .remove(0)
            .only_when_changed
            .unwrap();
        assert_eq!(saved.baseline, handled_b);
        assert_eq!(saved.handled, 1);
        force_due(root.path(), now + 3000);
        let c = claim(now + 3000).unwrap().only_when_changed.unwrap();
        assert_ne!(
            c.in_flight.as_ref().unwrap().digest,
            c.baseline.as_ref().unwrap().digest
        );
        assert_eq!(c.checks, 4);
        assert_eq!(c.skipped, 2);
        assert_eq!(c.attempts, 2);
    }

    #[test]
    fn unexplained_edits_during_consecutive_runs_pause_without_consuming_the_change() {
        use std::time::{Duration, UNIX_EPOCH};
        for edit_between_checks in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let project = tempfile::tempdir().unwrap();
            let now = 1_792_411_200_000;
            let path = project.path().join("status.txt");
            let write = |text: &str, time| {
                std::fs::write(&path, text).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(UNIX_EPOCH + Duration::from_millis(time))
                    .unwrap();
            };
            let (habit, projects) = conditional(root.path(), project.path(), now);
            let claim = |time| {
                claim_due_with_projects(root.path(), "bot", time, || Ok(projects.clone())).unwrap()
            };
            write("A", now - 100);
            assert!(claim(now).is_none());
            write("B", now + 500);
            force_due(root.path(), now + 1000);
            assert!(claim(now + 1000).is_some());
            write("C", now + 1050);
            finish_change(root.path(), now + 1000, "quiet");

            // A single overlapping edit still gets processed on the next check.
            force_due(root.path(), now + 2000);
            let second = claim(now + 2000).unwrap().only_when_changed.unwrap();
            let handled = second.in_flight;
            write("D", now + 2050);
            finish_change(root.path(), now + 2000, "posted");
            force_due(root.path(), now + 3000);
            if edit_between_checks {
                write("E", now + 2101);
                assert!(
                    claim(now + 3000).is_some(),
                    "a later change breaks the cycle"
                );
                continue;
            }
            assert!(claim(now + 3000).is_none());
            let paused = load(root.path(), "bot")
                .unwrap()
                .remove(0)
                .only_when_changed
                .unwrap();
            assert!(paused.blocked.unwrap().contains("triggering itself"));
            assert_eq!(paused.attempts, 2);
            assert_eq!(paused.baseline, handled);
            assert!(paused.pending.is_some());
            assert!(paused.in_flight.is_none());
            force_due(root.path(), now + 4000);
            assert!(claim(now + 4000).is_none());
            retry_change(root.path(), "bot", &habit.id, now + 5000).unwrap();
            let retry = claim(now + 5000).unwrap().only_when_changed.unwrap();
            assert_eq!(
                retry.in_flight.unwrap().digest,
                paused.pending.unwrap().digest
            );
        }
    }

    #[test]
    fn failed_and_interrupted_changes_survive_reopen_and_require_explicit_retry() {
        for outcome in ["failed", "interrupted"] {
            let root = tempfile::tempdir().unwrap();
            let project = tempfile::tempdir().unwrap();
            let now = 1_792_411_200_000;
            std::fs::write(project.path().join("status.txt"), "A").unwrap();
            let (habit, projects) = conditional(root.path(), project.path(), now);
            let claim = |now| {
                claim_due_with_projects(root.path(), "bot", now, || Ok(projects.clone())).unwrap()
            };
            assert!(claim(now).is_none());
            std::fs::write(project.path().join("status.txt"), "B").unwrap();
            force_due(root.path(), now + 1000);
            let running = claim(now + 1000).unwrap();
            let snapshot = running.only_when_changed.unwrap();
            assert!(configure_change(root.path(), "bot", &habit.id, None, &projects).is_err());
            // The same recovery path is used after reopening an interrupted run.
            check_schedule(root.path(), "bot", now + 2000, |_, at| {
                Ok(Some((
                    Run {
                        at,
                        duration_ms: 1000,
                        outcome: outcome.into(),
                        report: None,
                        error: Some("Review this attempt".into()),
                    },
                    None,
                )))
            })
            .unwrap();
            let reopened = load(root.path(), "bot").unwrap().remove(0);
            let change = reopened.only_when_changed.unwrap();
            assert_eq!(change.baseline, snapshot.baseline);
            assert_eq!(change.pending, snapshot.pending);
            assert!(change.in_flight.is_none());
            assert!(change.blocked.is_some());
            force_due(root.path(), now + 3000);
            assert!(
                claim(now + 3000).is_none(),
                "never replay a failed/uncertain provider action automatically"
            );
            request_run(root.path(), "bot", &habit.id).unwrap();
            let manual = claim(now + 3000).unwrap();
            assert!(manual.only_when_changed.unwrap().in_flight.is_none());
            finish_change(root.path(), now + 3000, "posted");
            let change = load(root.path(), "bot")
                .unwrap()
                .remove(0)
                .only_when_changed
                .unwrap();
            assert_eq!(
                change.baseline, snapshot.baseline,
                "manual runs do not move the cursor"
            );
            assert!(change.blocked.is_some());
            retry_change(root.path(), "bot", &habit.id, now + 4000).unwrap();
            assert!(claim(now + 4000).is_some());
            finish_change(root.path(), now + 4000, "posted");
            let change = load(root.path(), "bot")
                .unwrap()
                .remove(0)
                .only_when_changed
                .unwrap();
            assert_eq!(
                change.baseline.as_ref().unwrap().digest,
                snapshot.pending.unwrap().digest
            );
            assert!(change.pending.is_none() && change.blocked.is_none());
        }
    }

    #[test]
    fn failed_reads_keep_the_baseline_and_wait_for_the_next_scheduled_check() {
        let root = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let now = 1_792_411_200_000;
        std::fs::write(project.path().join("status.txt"), "A").unwrap();
        let (_, projects) = conditional(root.path(), project.path(), now);
        let claim = |now| {
            claim_due_with_projects(root.path(), "bot", now, || Ok(projects.clone())).unwrap()
        };
        assert!(claim(now).is_none());
        let baseline = load(root.path(), "bot").unwrap()[0]
            .only_when_changed
            .as_ref()
            .unwrap()
            .baseline
            .clone();
        std::fs::remove_file(project.path().join("status.txt")).unwrap();
        force_due(root.path(), now + 1000);
        assert!(claim(now + 1000).is_none());
        let saved = load(root.path(), "bot").unwrap().remove(0);
        assert!(saved.next_run_at > now + 1000);
        let change = saved.only_when_changed.unwrap();
        assert_eq!(change.baseline, baseline);
        assert!(change.last_error.is_some());
        assert_eq!(change.attempts, 0);
        assert!(claim(now + 1001).is_none());
        std::fs::write(project.path().join("status.txt"), "B").unwrap();
        force_due(root.path(), now + 2000);
        assert!(claim(now + 2000).is_some());
    }

    #[test]
    fn legacy_habits_keep_their_schedule_and_do_not_read_project_permissions() {
        let root = tempfile::tempdir().unwrap();
        let now = 1_792_411_200_000;
        let mut habit =
            Habit::new("Digest".into(), "Read".into(), Schedule::default(), now).unwrap();
        habit.next_run_at = now;
        add(root.path(), "bot", habit).unwrap();
        let text = files::read(root.path(), "bot", "habits.json")
            .unwrap()
            .text
            .unwrap();
        assert!(!text.contains("onlyWhenChanged"));
        let legacy = parse(Some(&text)).unwrap();
        assert!(legacy[0].only_when_changed.is_none());
        assert!(claim_due_with_projects(root.path(), "bot", now, || panic!(
            "ordinary schedules do not need a file permission read"
        ))
        .unwrap()
        .is_some());
    }

    #[test]
    fn creating_and_editing_habits_share_limits_without_clipping() {
        let root = tempfile::tempdir().unwrap();
        let now = 1_792_411_200_000;
        let name = "🧪".repeat(MAX_NAME_CHARS);
        let instructions = "é".repeat(MAX_INSTRUCTIONS_BYTES / 2);
        let overlong_name = format!("{name}!");
        let overlong_instructions = format!("{instructions}!");
        for (name, instructions) in [
            (overlong_name.clone(), instructions.clone()),
            (name.clone(), overlong_instructions.clone()),
        ] {
            assert!(Habit::new(name, instructions, Schedule::default(), now).is_err());
        }
        let initial = Habit::new("Digest".into(), "Read".into(), Schedule::default(), now).unwrap();
        let initial = add(root.path(), "bot", initial).unwrap();
        let edited = edit(
            root.path(),
            "bot",
            &initial.id,
            Edit {
                name: Some(&name),
                instructions: Some(&instructions),
                ..Edit::default()
            },
            now,
        )
        .unwrap();
        assert_eq!(edited.name, name);
        assert_eq!(edited.instructions, instructions);
        assert_eq!(edited.next_run_at, initial.next_run_at);
        for (name, instructions) in [
            (overlong_name.as_str(), instructions.as_str()),
            ("Would otherwise change", overlong_instructions.as_str()),
        ] {
            assert!(edit(
                root.path(),
                "bot",
                &initial.id,
                Edit {
                    name: Some(name),
                    instructions: Some(instructions),
                    ..Edit::default()
                },
                now,
            )
            .is_err());
        }
        let saved = load(root.path(), "bot").unwrap().remove(0);
        assert_eq!(saved.name, edited.name);
        assert_eq!(saved.instructions, edited.instructions);
        let created = Habit::new(name, instructions, Schedule::default(), now).unwrap();
        assert_eq!(created.name, saved.name);
        assert_eq!(created.instructions, saved.instructions);
    }

    #[test]
    fn editing_schedule_and_enabled_state_preserves_run_state() {
        let root = tempfile::tempdir().unwrap();
        let now = 1_792_411_200_000;
        let mut habit =
            Habit::new("Digest".into(), "Read".into(), Schedule::default(), now).unwrap();
        habit.finish(
            Run {
                at: now - 1000,
                duration_ms: 100,
                outcome: "posted".into(),
                report: Some("Saved report".into()),
                error: None,
            },
            None,
        );
        habit.running_since = Some(now);
        habit.running_session = Some(7);
        let habit = add(root.path(), "bot", habit).unwrap();
        assert!(
            request_run(root.path(), "bot", &habit.id)
                .unwrap()
                .run_requested
        );
        toggle(root.path(), "bot", &habit.id, now).unwrap();
        let paused = load(root.path(), "bot").unwrap().remove(0);
        assert!(!paused.enabled);
        assert_eq!(paused.next_run_at, habit.next_run_at);

        let schedule = Schedule {
            schedule_kind: "hourly".into(),
            minute: 15,
            ..Schedule::default()
        };
        let edited = edit(
            root.path(),
            "bot",
            &habit.id,
            Edit {
                schedule: Some(&schedule),
                ..Edit::default()
            },
            now,
        )
        .unwrap();
        assert!(!edited.enabled);
        assert_eq!(edited.next_run_at, schedule.next(now).unwrap());
        let later = now + 60 * 60 * 1000;
        toggle(root.path(), "bot", &habit.id, later).unwrap();
        let resumed = load(root.path(), "bot").unwrap().remove(0);
        assert!(resumed.enabled);
        assert_eq!(resumed.next_run_at, schedule.next(later).unwrap());
        assert_eq!(resumed.id, habit.id);
        assert_eq!(resumed.created_at, habit.created_at);
        assert_eq!(resumed.running_since, Some(now));
        assert_eq!(resumed.running_session, Some(7));
        assert!(resumed.run_requested);
        assert_eq!(resumed.last_run_at, habit.last_run_at);
        assert_eq!(resumed.runs[0].report.as_deref(), Some("Saved report"));
    }

    #[test]
    fn idle_habit_checks_do_not_create_or_replace_files() {
        use std::os::unix::fs::MetadataExt;
        let root = tempfile::tempdir().unwrap();
        let id = "idle";
        let folder = root.path().join(id);
        let recover = |_: &Habit, _| unreachable!("there is no claimed habit");
        let check = check_schedule(root.path(), id, 1_792_411_200_000, recover).unwrap();
        assert!(!check.due);
        assert!(check.next_at.is_none());
        assert!(
            !folder.exists(),
            "reading an empty schedule must not create Bot data"
        );

        let habit = Habit::new(
            "Digest".into(),
            "Read".into(),
            Schedule::default(),
            1_792_411_200_000,
        )
        .unwrap();
        update(root.path(), id, |all| {
            all.push(habit.clone());
            Ok(())
        })
        .unwrap();
        let saved = folder.join("habits.json");
        let before = std::fs::File::open(&saved).unwrap();
        let check = check_schedule(root.path(), id, 1_792_411_200_000, recover).unwrap();
        assert!(!check.due);
        assert_eq!(check.next_at, Some(habit.next_run_at));
        assert_eq!(
            saved.metadata().unwrap().ino(),
            before.metadata().unwrap().ino()
        );
        let claimed = claim_due(root.path(), id, habit.next_run_at)
            .unwrap()
            .unwrap();
        assert_eq!(claimed.id, habit.id);
        assert_eq!(
            load(root.path(), id).unwrap()[0].running_since,
            Some(habit.next_run_at)
        );
    }

    #[test]
    fn saved_habit_optional_timestamps_and_partial_history_remain_editable() {
        let text = r#"[{"id":"desktop","name":"Digest","instructions":"Check the news",
            "schedule":{"kind":"daily"},"fromCard":"suggestion-1",
            "runs":[{"at":100,"outcome":"posted","report":"**News**"},
                    {"at":"bad","outcome":"failed"},
                    {"at":80,"outcome":"quiet"}]}]"#;
        let habits = parse(Some(text)).unwrap();
        assert_eq!(habits.len(), 1);
        let h = &habits[0];
        assert_eq!(h.created_at, 0);
        assert_eq!(h.next_run_at, 0);
        assert_eq!(h.runs.len(), 2);
        assert_eq!(h.runs[0].duration_ms, 0);
        assert_eq!(h.runs[0].report.as_deref(), Some("**News**"));
        assert_eq!(h.from_card.as_deref(), Some("suggestion-1"));
        let serialized = serde_json::to_string(&habits).unwrap();
        assert_eq!(parse(Some(&serialized)).unwrap()[0].from_card, h.from_card);
    }

    #[test]
    fn malformed_history_does_not_hide_an_otherwise_valid_habit() {
        let text = r#"[{"id":"desktop","name":"Digest","instructions":"Check updates",
            "schedule":{"kind":"hourly","minute":15},"runs":null}]"#;
        let habits = parse(Some(text)).unwrap();
        assert_eq!(habits.len(), 1);
        assert!(habits[0].runs.is_empty());
    }
}
