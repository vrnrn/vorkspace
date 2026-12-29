//! Read schedules and reconcile completed provider work before claiming another occurrence.
//! This runs off the UI thread. Only the open application's timer can initiate a scan.
use crate::agent::Settings;
use crate::bot::{
    habits::{self, Habit, Run},
    Bot,
};
use crate::store::{locked, Database, Session};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

const RECONCILE_MS: u64 = 5 * 60 * 1000;
pub const RETRY_PENDING_WRITE_MS: u64 = 1000;

fn recover_habit(
    store: &Database,
    habit: &Habit,
    at: u64,
    now: u64,
) -> Result<Option<Run>, String> {
    let interrupted = |error: String| {
        Some(Run {
            at,
            duration_ms: now.saturating_sub(at),
            outcome: "interrupted".into(),
            report: None,
            error: Some(error),
        })
    };
    let Some(session) = habit.running_session else {
        return Ok(interrupted(
            "The app closed before the habit started".into(),
        ));
    };
    let db = locked(store)?;
    let Some((receipt, ended)) =
        db.local_submission_by_message(session, &habit.submission_id(session, at))?
    else {
        return Ok(interrupted(
            "No provider dispatch was recorded for this occurrence".into(),
        ));
    };
    match receipt.phase.as_str() {
        "reserved" | "dispatching" | "accepted" => Ok(None),
        "settled" => {
            let ok = receipt.outcome.as_deref() == Some("completed");
            let report = if ok {
                habits::run_report(&db.load(session)?.rows)
            } else {
                None
            };
            Ok(Some(Run::settled(at, ended, ok, report, receipt.error)))
        }
        _ => Ok(interrupted(receipt.error.unwrap_or_else(|| {
            "Provider completion was unconfirmed".into()
        }))),
    }
}

fn habit_output(
    store: &Database,
    habit: &Habit,
    run: &Run,
) -> Result<Option<crate::files::FileSnapshot>, String> {
    let Some(session) = habit.running_session else {
        return Ok(None);
    };
    if matches!(run.outcome.as_str(), "posted" | "quiet")
        && habit
            .only_when_changed
            .as_ref()
            .is_some_and(|c| c.in_flight.is_some())
    {
        return locked(store)?.habit_output(session, habit.submission_id(session, run.at));
    }
    Ok(None)
}

fn publish_habit_report(
    store: &Database,
    bot: &str,
    habit: &Habit,
    run: &Run,
) -> Result<bool, String> {
    let Some(report) = &run.report else {
        return Ok(true);
    };
    let session = habit
        .running_session
        .ok_or("The habit report has no recorded occurrence.")?;
    let occurrence = habit.submission_id(session, run.at);
    let db = locked(store)?;
    let cards = db.app_cards(session)?;
    Ok(db
        .append_habit_report(
            bot,
            &occurrence,
            run.at.saturating_add(run.duration_ms),
            report,
            &cards,
        )?
        .is_some())
}

impl Run {
    pub fn settled(
        at: u64,
        ended: u64,
        ok: bool,
        report: Option<String>,
        error: Option<String>,
    ) -> Self {
        let outcome = if !ok {
            "failed"
        } else if report.is_some() {
            "posted"
        } else {
            "quiet"
        };
        Self {
            at,
            duration_ms: ended.saturating_sub(at),
            outcome: outcome.into(),
            report,
            error,
        }
    }
}

pub struct Scan {
    pub started_cards: HashMap<String, HashSet<String>>,
    pub claim: Option<(String, Habit)>,
    pub deadline: u64,
    pub recovered: Vec<(String, Option<Session>, Run)>,
    pub open_chats: Vec<String>,
    pub error: Option<(String, String)>,
}

pub fn scan(store: &Database, root: &Path, ids: Vec<String>, now: u64) -> Scan {
    let mut deadline = now.saturating_add(RECONCILE_MS);
    let mut error = None;
    let mut due = Vec::new();
    let mut recovered = Vec::new();
    let mut open_chats = Vec::new();
    let mut started_cards = HashMap::new();
    for id in ids {
        let mut needs_chat = false;
        match habits::check_schedule(root, &id, now, |habit, at| {
            let Some(run) = recover_habit(store, habit, at, now)? else {
                return Ok(None);
            };
            if publish_habit_report(store, &id, habit, &run)? {
                let output = habit_output(store, habit, &run)?;
                Ok(Some((run, output)))
            } else {
                needs_chat = true;
                Ok(None)
            }
        }) {
            Ok(check) => {
                started_cards.insert(id.clone(), check.started_cards);
                // One run at a time per Bot. A Bot waiting for approval must
                // not hold up anyone else, and its own next occurrence is
                // looked at again when this run ends.
                if let Some(at) = check.next_at.filter(|_| !check.running) {
                    deadline = deadline.min(at);
                }
                recovered.extend(check.recovered.into_iter().map(|(session, run)| {
                    let summary = locked(store)
                        .and_then(|db| db.session(session))
                        .ok()
                        .flatten();
                    (id.clone(), summary, run)
                }));
                if check.due && !check.running {
                    due.push(id.clone());
                }
            }
            Err(message) => {
                error.get_or_insert((id.clone(), message));
            }
        }
        if needs_chat {
            open_chats.push(id);
        }
    }
    let mut claim = None;
    let mut waiting = due.into_iter();
    for id in waiting.by_ref() {
        match habits::claim_due(root, &id, now, || {
            let db = locked(store)?;
            let roster = crate::bot::Roster::load(&db)?;
            Ok(roster
                .get(&id)
                .ok_or("Bot is no longer available")?
                .projects
                .clone())
        }) {
            Ok(Some(habit)) => {
                claim = Some((id, habit));
                break;
            }
            Ok(None) => {}
            Err(message) => {
                error.get_or_insert((id, message));
            }
        }
    }
    if waiting.next().is_some() {
        // Another Bot is due too. Look again as soon as this run has started.
        deadline = now;
    } else if deadline <= now {
        // A refused or concurrently superseded occurrence cannot keep
        // the idle scheduler busy-looping at an old wall-clock time.
        deadline = now.saturating_add(RETRY_PENDING_WRITE_MS);
    }

    Scan {
        started_cards,
        claim,
        deadline,
        recovered,
        open_chats,
        error,
    }
}

/// Start a separate conversation with the lead's current model and permissions.
/// Mark the new row private before any other reader can see an ordinary session.
pub fn create_session(
    store: &Database,
    root: &Path,
    bot: &Bot,
    title: &str,
    live: Option<(String, Settings)>,
    mark_private: impl FnOnce(i64),
) -> Result<(Session, Settings), String> {
    let db;
    let (cwd, (provider, mut settings)) = if let Some(session) = bot.session_id {
        db = locked(store)?;
        let lead = db
            .session(session)?
            .ok_or("Bot conversation is unavailable")?;
        let config = match live {
            Some(config) => config,
            None => (
                lead.provider,
                db.agent_preferences(session)?.unwrap_or_default(),
            ),
        };
        (lead.cwd, config)
    } else {
        let config = live
            .or_else(|| {
                bot.initial_configuration
                    .as_ref()
                    .map(|c| (c.provider.clone(), c.settings.clone()))
            })
            .unwrap_or_else(|| ("codex".into(), Settings::default()));
        let home = crate::bot::home::ensure(root, bot)?
            .to_string_lossy()
            .into_owned();
        db = locked(store)?;
        (home, config)
    };
    settings.pending_provider_switch = None;
    settings.handoff = None;
    settings.revision = 0;
    settings.bot = None;
    settings.environment.clear();
    settings.internal_message = true;
    let summary = db.create_configured(&provider, &cwd, Some(title), &settings)?;
    mark_private(summary.id);
    Ok((summary, settings))
}

pub fn bind_session(
    root: &Path,
    bot: &str,
    habit: &str,
    at: u64,
    session: i64,
) -> Result<(), String> {
    habits::update(root, bot, |all| {
        let run = all
            .iter_mut()
            .find(|run| run.id == habit && run.running_since == Some(at))
            .ok_or("The habit changed before its run started")?;
        if run
            .running_session
            .is_some_and(|current| current != session)
        {
            return Err("This Habit is already running in another session".into());
        }
        run.running_session = Some(session);
        Ok(())
    })
}

pub fn finish(
    store: &Database,
    root: &Path,
    bot: &str,
    habit: &str,
    result: Run,
) -> Result<(), String> {
    habits::update(root, bot, |all| {
        let Some(h) = all
            .iter_mut()
            .find(|h| h.id == habit && h.running_since == Some(result.at))
        else {
            return Ok(());
        };
        if publish_habit_report(store, bot, h, &result)? {
            h.finish(result.clone(), habit_output(store, h, &result)?);
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::Roster;
    use crate::store::{Store, SubmissionInput};
    use std::sync::{Arc, Mutex};

    #[test]
    fn file_checks_use_current_folder_access_and_do_not_block_other_due_work() {
        let root = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let project_path = project
            .path()
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let store = Arc::new(Mutex::new(Store::test(Path::new(":memory:")).unwrap()));
        let bot = Bot::default();
        let mut roster = Roster {
            filesystem: vec![project_path.clone()],
            ..Default::default()
        };
        roster.bots.push(bot.clone());
        roster.save(&locked(&store).unwrap()).unwrap();
        let now = 1_792_411_200_000;
        std::fs::write(project.path().join("status.txt"), "A").unwrap();
        let mut conditional = Habit::new(
            "Build".into(),
            "Review".into(),
            habits::Schedule::default(),
            now,
        )
        .unwrap();
        conditional.only_when_changed =
            Some(habits::FileChange::new(project_path, "status.txt".into()).unwrap());
        conditional.next_run_at = now;
        habits::add(root.path(), &bot.id, conditional.clone()).unwrap();
        let mut ordinary = Habit::new(
            "Digest".into(),
            "Read".into(),
            habits::Schedule::default(),
            now,
        )
        .unwrap();
        ordinary.next_run_at = now;
        habits::add(root.path(), &bot.id, ordinary.clone()).unwrap();
        let first = scan(&store, root.path(), vec![bot.id.clone()], now);
        assert_eq!(
            first.claim.unwrap().1.id,
            ordinary.id,
            "baseline-only checks do not delay another due Habit"
        );
        habits::update(root.path(), &bot.id, |all| {
            all.iter_mut()
                .find(|habit| habit.id == ordinary.id)
                .unwrap()
                .finish(Run::settled(now, now + 10, true, None, None), None);
            all.iter_mut()
                .find(|habit| habit.id == conditional.id)
                .unwrap()
                .next_run_at = now + 1000;
            Ok(())
        })
        .unwrap();
        roster.filesystem.clear();
        roster.save(&locked(&store).unwrap()).unwrap();
        std::fs::write(project.path().join("status.txt"), "B").unwrap();
        assert!(scan(&store, root.path(), vec![bot.id.clone()], now + 1000)
            .claim
            .is_none());
        let saved = habits::load(root.path(), &bot.id).unwrap();
        let condition = saved
            .iter()
            .find(|habit| habit.id == conditional.id)
            .unwrap()
            .only_when_changed
            .as_ref()
            .unwrap();
        assert!(condition
            .last_error
            .as_ref()
            .unwrap()
            .contains("no longer shared"));
        assert_eq!(condition.attempts, 0);
        assert!(condition.baseline.is_some() && condition.pending.is_none());
    }

    #[test]
    fn a_waiting_habit_only_holds_up_its_own_bot_and_missed_runs_are_recorded() {
        let root = tempfile::tempdir().unwrap();
        let store = Arc::new(Mutex::new(Store::test(Path::new(":memory:")).unwrap()));
        let mut roster = Roster::default();
        let now = 1_792_411_200_000;
        for id in ["waiting", "ready", "later"] {
            roster.bots.push(Bot {
                id: id.into(),
                ..Default::default()
            });
            for name in ["First", "Second"] {
                let schedule = habits::Schedule::default();
                let mut habit = Habit::new(name.into(), "Read".into(), schedule, now).unwrap();
                habit.next_run_at = now;
                habits::add(root.path(), id, habit).unwrap();
            }
        }
        roster.save(&locked(&store).unwrap()).unwrap();
        let ids = || ["waiting", "ready", "later"].map(String::from).to_vec();
        // A run in progress, for example one waiting for approval overnight.
        let (bot, habit) = scan(&store, root.path(), ids(), now).claim.unwrap();
        assert_eq!(bot, "waiting");
        let session = locked(&store).unwrap().create("codex", "/p").unwrap().id;
        bind_session(root.path(), &bot, &habit.id, now, session).unwrap();
        locked(&store)
            .unwrap()
            .accept_test_request(session, &habit.submission_id(session, now))
            .unwrap();
        let next = scan(&store, root.path(), ids(), now + 1);
        assert_eq!(next.claim.unwrap().0, "ready");
        assert_eq!(next.deadline, now + 1, "the third Bot is due as well");

        // Nothing ran the third Bot's habits for the rest of the night.
        let morning = now + 9 * 60 * 60 * 1000;
        scan(&store, root.path(), vec!["later".into()], morning);
        for habit in habits::load(root.path(), "later").unwrap() {
            assert!(habit.next_run_at > morning);
            assert_eq!(habit.runs.len(), 1);
            assert_eq!(habit.runs[0].outcome, "missed");
            assert_eq!(habit.runs[0].at, now);
        }
        scan(&store, root.path(), vec!["later".into()], morning + 1);
        let saved = habits::load(root.path(), "later").unwrap();
        assert!(saved.iter().all(|habit| habit.runs.len() == 1));
    }

    fn dispatched_habit(path: &std::path::Path) -> (Database, Habit, u64, i64, String) {
        let store = Arc::new(Mutex::new(Store::test(path).unwrap()));
        let now = 1_792_411_200_000;
        let lead = locked(&store).unwrap().create("codex", "/test").unwrap().id;
        let bot = Bot {
            session_id: Some(lead),
            ..Default::default()
        };
        let mut tracked = None;
        let (summary, config) =
            create_session(&store, path, &bot, "Digest", None, |id| tracked = Some(id)).unwrap();
        let session = summary.id;
        assert_eq!(tracked, Some(session));
        assert_ne!(lead, session);
        assert!(config.internal_message && summary.provider_id.is_none());
        let mut habit = Habit::new(
            "Digest".into(),
            "Review".into(),
            habits::Schedule::default(),
            now,
        )
        .unwrap();
        habit.running_since = Some(now);
        habit.running_session = Some(session);
        let attempt = habit.submission_id(session, now);
        {
            let db = locked(&store).unwrap();
            let accepted = db.reserve_local_submission(session, SubmissionInput {
                attempt_id: attempt.clone(),
                user_turn_id: attempt.clone(),
                payload_json: r#"{"text":"Review"}"#.into(),
                user_turn: Some(serde_json::json!({"id":attempt,"role":"user","text":"Review","internal":true})),
            }).unwrap();
            assert!(accepted.created);
            assert!(db.dispatch_local_submission(&attempt).unwrap().claimed);
        }
        (store, habit, now, session, attempt)
    }

    #[test]
    fn an_accepted_habit_is_reconciled_through_its_provider_receipt() {
        let (store, habit, now, session, attempt) =
            dispatched_habit(std::path::Path::new(":memory:"));
        assert!(recover_habit(&store, &habit, now, now + 1000)
            .unwrap()
            .is_none());
        {
            let mut db = locked(&store).unwrap();
            db.write_rows(
                session,
                0,
                &[crate::transcript::Row {
                    role: "assistant".into(),
                    text: "The report is ready".into(),
                    first: true,
                    sent_at: Some(now + 1000),
                }],
            )
            .unwrap();
            db.settle_local_submission(&attempt, "completed", None)
                .unwrap();
        }
        let finished = recover_habit(&store, &habit, now, now + 3000)
            .unwrap()
            .unwrap();
        assert_eq!(finished.outcome, "posted");
        assert_eq!(finished.report.as_deref(), Some("The report is ready"));
        assert_eq!(finished.at, now);
    }

    #[test]
    fn a_habit_only_reports_the_final_reply_after_progress_messages() {
        for (reply, expected) in [
            ("NOTHING_TO_REPORT", None),
            ("The index failed.", Some("The index failed.")),
        ] {
            let (store, habit, now, session, attempt) =
                dispatched_habit(std::path::Path::new(":memory:"));
            let mut history = crate::transcript::Transcript::default();
            history.begin("assistant");
            history.append("I’ll run the index check.");
            history.begin("tool");
            history.append(r#"{"id":"check","name":"shell","input":"{}","state":"completed"}"#);
            history.begin("assistant");
            history.append(reply);
            {
                let mut db = locked(&store).unwrap();
                db.write_rows(session, 0, &history.rows).unwrap();
                db.settle_local_submission(&attempt, "completed", None)
                    .unwrap();
            }
            let result = recover_habit(&store, &habit, now, now + 3000)
                .unwrap()
                .unwrap();
            assert_eq!(result.report.as_deref(), expected);
            assert_eq!(
                result.outcome,
                if expected.is_some() {
                    "posted"
                } else {
                    "quiet"
                }
            );
        }
    }

    #[test]
    fn a_report_recovers_acknowledged_cards_once_after_reopening() {
        use crate::store::AppCommandAdmission;
        use crate::transcript::{Row, Transcript};
        use serde_json::json;
        let root = tempfile::tempdir().unwrap();
        let (store, habit, now, session, attempt) =
            dispatched_habit(&root.path().join("vorkspace.db"));
        let bot = "saved-report-bot";
        let input = json!({"title":"Habit artifact"});
        let reply = Ok(json!({"id":"artifact-1","title":"Habit artifact"}));
        let card = json!({"id":"habit-card-1","type":"document","documentId":"artifact-1","title":"Habit artifact"});
        let (path, chat, mut writer, mut active) = {
            let mut db = locked(&store).unwrap();
            let chat = db.create("codex", "/test").unwrap().id;
            let mut roster = Roster::default();
            roster.bots.push(Bot {
                id: bot.into(),
                session_id: Some(chat),
                habit_sessions: vec![session],
                ..Default::default()
            });
            roster.save(&db).unwrap();
            assert_eq!(
                db.admit_app_command(session, "artifact-request", "artifacts.write", &input)
                    .unwrap(),
                AppCommandAdmission::Admitted
            );
            db.finish_app_command_with_card(
                session,
                "artifact-request",
                "artifacts.write",
                &input,
                &reply,
                Some(&card),
            )
            .unwrap();
            db.write_rows(
                session,
                0,
                &[Row {
                    role: "assistant".into(),
                    text: "The digest is ready".into(),
                    first: true,
                    sent_at: Some(now + 1000),
                }],
            )
            .unwrap();
            db.settle_local_submission(&attempt, "completed", None)
                .unwrap();
            let mut writer = db.start_turn_history(chat).unwrap();
            let mut active = Transcript::default();
            active.begin("user");
            active.append("A separate question");
            active.begin("assistant");
            active.append("Another turn");
            db.write_turn_rows(chat, 0, &active.rows, None, &mut writer)
                .unwrap();
            (db.database_path().to_owned(), chat, writer, active)
        };
        habits::update(root.path(), bot, |all| {
            all.push(habit.clone());
            Ok(())
        })
        .unwrap();
        let end = now + 2000;
        drop(store);
        let reopened = Arc::new(Mutex::new(Store::test(&path).unwrap()));
        assert_eq!(
            locked(&reopened)
                .unwrap()
                .admit_app_command(session, "artifact-request", "artifacts.write", &input)
                .unwrap(),
            AppCommandAdmission::Completed(reply)
        );
        let run = recover_habit(&reopened, &habit, now, end).unwrap().unwrap();
        assert!(publish_habit_report(&reopened, bot, &habit, &run).unwrap());
        assert_eq!(
            habits::load(root.path(), bot).unwrap()[0].running_since,
            Some(now)
        );

        let recovered = scan(&reopened, root.path(), vec![bot.into()], end);
        assert!(recovered.error.is_none() && recovered.claim.is_none());
        assert_eq!(recovered.recovered.len(), 1);
        assert_eq!(recovered.recovered[0].1.as_ref().unwrap().id, session);
        assert!(habits::load(root.path(), bot).unwrap()[0]
            .running_since
            .is_none());
        let db = locked(&reopened).unwrap();
        let at = active.append(" finished");
        db.write_turn_rows(chat, at, &active.rows, None, &mut writer)
            .unwrap();
        assert!(writer.refresh);
        let rows = db.load(chat).unwrap().rows;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[1].text, "Another turn finished");
        assert_eq!(rows[2].text, "**Habit report**\n\nThe digest is ready");
        assert_eq!(rows[3].role, "bot-card");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&rows[3].text).unwrap(),
            card
        );
        assert_eq!(db.load(session).unwrap().rows.len(), 1);
        assert!(db.has_unread_habit_report(chat, 2).unwrap());
        assert!(!db.has_unread_habit_report(chat, rows.len()).unwrap());
        assert!(!path
            .parent()
            .unwrap()
            .join("diagnostics/history-refusals.jsonl")
            .exists());
        assert_eq!(habits::load(root.path(), bot).unwrap()[0].runs.len(), 1);
    }

    #[test]
    fn an_unconfirmed_habit_records_the_interruption_without_replaying_the_occurrence() {
        let (store, habit, now, session, attempt) =
            dispatched_habit(std::path::Path::new(":memory:"));
        let root = tempfile::tempdir().unwrap();
        let id = "digest-bot";
        habits::update(root.path(), id, |all| {
            all.push(habit.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            habits::submission_occurrence(session, &attempt),
            Some((habit.id.as_str(), now))
        );
        assert!(habits::submission_occurrence(session + 1, &attempt).is_none());
        locked(&store)
            .unwrap()
            .local_submission_owner()
            .release(&attempt);
        let check = || {
            habits::check_schedule(root.path(), id, now + 1000, |habit, at| {
                Ok(recover_habit(&store, habit, at, now + 1000)?.map(|run| (run, None)))
            })
            .unwrap()
        };

        let recovered = check();
        assert!(!recovered.running && !recovered.due);
        assert_eq!(recovered.recovered[0].1.outcome, "interrupted");
        assert!(check().recovered.is_empty());
        assert!(
            habits::claim_due(root.path(), id, now + 1000, || Ok(Vec::new()))
                .unwrap()
                .is_none()
        );
        let (receipt, _) = locked(&store)
            .unwrap()
            .local_submission_by_message(session, &attempt)
            .unwrap()
            .unwrap();
        assert_eq!(receipt.phase, "uncertain");
    }
}
