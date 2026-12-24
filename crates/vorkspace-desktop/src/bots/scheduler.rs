//! Deadline-driven Bot habits and periodic reconciliation of external edits.
use super::*;
use crate::conversation::TurnState;
use std::cell::Cell;
use vorkspace_core::bot::habits::Run;
use vorkspace_core::time::now_ms;

const RECONCILE_MS: u64 = 5 * 60 * 1000;
const RETRY_PENDING_WRITE_MS: u64 = 1000;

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
                habits::report(&vorkspace_core::response::prose(&db.load(session)?.rows))
            } else {
                None
            };
            let outcome = if !ok {
                "failed"
            } else if report.is_some() {
                "posted"
            } else {
                "quiet"
            };
            Ok(Some(Run {
                at,
                duration_ms: ended.saturating_sub(at),
                outcome: outcome.into(),
                report,
                error: receipt.error,
            }))
        }
        _ => Ok(interrupted(receipt.error.unwrap_or_else(|| {
            "Provider completion was unconfirmed".into()
        }))),
    }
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
    let cards = db.habit_app_cards(session)?;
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

impl RunningHabit {
    fn timeout_at(&self) -> Option<u64> {
        if self.failure.is_some() || self.reattach.is_some() {
            return None;
        }
        Some(match self.waiting_since {
            Some(since) => since.saturating_add(habits::APPROVAL_WAIT_MS),
            None => self.started.saturating_add(habits::TIMEOUT_MS),
        })
    }
}

impl Bots {
    pub(crate) fn recheck_habits(&mut self, cx: &mut Context<Self>) {
        self.habit_schedule_revision = self.habit_schedule_revision.wrapping_add(1);
        self.next_habit_check = 0;
        self.sync_clock(cx);
    }

    pub(super) fn sync_clock(&mut self, cx: &mut Context<Self>) {
        let schedule =
            (!self.roster.bots.is_empty() && self.running.is_empty() && !self.scheduling)
                .then_some(self.next_habit_check);
        let deadline = if cx.has_global::<crate::Exit>()
            || crate::conversation::turn_driver::startup_error(cx).is_some()
        {
            None
        } else {
            schedule
                .into_iter()
                .chain(self.running.values().filter_map(RunningHabit::timeout_at))
                .min()
        };
        if self.clock.as_ref().map(|(at, _)| *at) == deadline {
            return;
        }
        self.clock = deadline.map(|at| {
            let task = cx.spawn(async move |this, cx| {
                if at > now_ms() {
                    #[cfg(not(test))]
                    vorkspace_macos::events::wait_until(at).await;
                    #[cfg(test)]
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(
                            at.saturating_sub(now_ms()),
                        ))
                        .await;
                }
                let _ = this.update(cx, |this, cx| {
                    this.clock = None;
                    this.check_habits(now_ms(), cx);
                });
            });
            (at, task)
        });
    }

    fn check_habits(&mut self, now: u64, cx: &mut Context<Self>) {
        if cx.has_global::<crate::Exit>()
            || crate::conversation::turn_driver::startup_error(cx).is_some()
        {
            return;
        }
        if !self.running.is_empty() {
            let expired = self
                .running
                .iter()
                .filter_map(|(&id, run)| run.timeout_at().is_some_and(|at| now >= at).then_some(id))
                .collect::<Vec<_>>();
            for id in expired {
                if let Some(run) = self.running.get_mut(&id) {
                    run.failure =
                        Some("Habit timed out while waiting for work or an answer".into());
                    run.view.update(cx, |view, cx| view.bot_stop(cx));
                    self.habit_changed(id, cx);
                }
            }
            self.sync_clock(cx);
            return;
        }
        if self.scheduling || self.roster.bots.is_empty() {
            return;
        }
        // Never interpret a claim as interrupted while its result is being saved.
        if self.shared_roster.read(cx).has_pending_writes() {
            self.next_habit_check = now.saturating_add(RETRY_PENDING_WRITE_MS);
            self.sync_clock(cx);
            return;
        }
        let ids = self
            .roster
            .bots
            .iter()
            .map(|bot| bot.id.clone())
            .collect::<Vec<_>>();
        self.scheduling = true;
        let revision = self.habit_schedule_revision;
        let root = self.root.clone();
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let mut deadline = now.saturating_add(RECONCILE_MS);
            let mut error = None;
            let mut running = false;
            let mut due = Vec::new();
            let mut recovered = Vec::new();
            let mut open_chats = Vec::new();
            for id in ids {
                let needs_chat = Cell::new(false);
                match habits::check_schedule(&root, &id, now, |habit, at| {
                    let run = recover_habit(&store, habit, at, now)?;
                    if let Some(run) = &run
                        && !publish_habit_report(&store, &id, habit, run)?
                    {
                        needs_chat.set(true);
                        return Ok(None);
                    }
                    Ok(run)
                }) {
                    Ok(check) => {
                        running |= check.running;
                        if let Some(at) = check.next_at {
                            deadline = deadline.min(at);
                        }
                        recovered.extend(
                            check
                                .recovered
                                .into_iter()
                                .map(|(session, run)| (id.clone(), session, run)),
                        );
                        if check.due {
                            due.push(id.clone());
                        }
                    }
                    Err(message) => {
                        error.get_or_insert((id.clone(), message));
                    }
                }
                if needs_chat.get() {
                    open_chats.push(id);
                }
            }
            let mut claim = None;
            if running {
                deadline = now.saturating_add(RECONCILE_MS);
            } else {
                for id in due {
                    match habits::claim_due(&root, &id, now) {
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
                // A refused or concurrently superseded occurrence cannot keep
                // the idle scheduler busy-looping at an old wall-clock time.
                if deadline <= now {
                    deadline = now.saturating_add(RETRY_PENDING_WRITE_MS);
                }
            }
            (claim, deadline, recovered, open_chats, error)
        });
        cx.spawn(async move |this, cx| {
            let (claim, deadline, recovered, open_chats, error) = work.await;
            let _ = this.update(cx, |this, cx| {
                this.scheduling = false;
                if revision == this.habit_schedule_revision {
                    this.next_habit_check = deadline;
                }
                for (bot, session, run) in recovered {
                    this.recovered_habit(&bot, session, run, cx);
                }
                for id in open_chats {
                    this.ensure_chat(&id, cx);
                }
                if let Some((id, message)) = error
                    && let Some(bot) = this.roster.get(&id)
                {
                    let error = format!("{} · Habits · {message}", bot.label());
                    if this.error.as_ref() != Some(&error) {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
                if this.settings == Some(SettingsSection::Habits) {
                    this.habit_panel.update(cx, |_, cx| cx.notify());
                }
                if let Some((id, habit)) = claim
                    && !cx.has_global::<crate::Exit>()
                {
                    this.start_habit(&id, habit, cx);
                }
                this.sync_clock(cx);
            });
        })
        .detach();
    }

    pub(crate) fn recovered_habit_settled(&mut self, session: i64, cx: &mut Context<Self>) {
        if !self.running.contains_key(&session)
            && self
                .roster
                .bots
                .iter()
                .any(|bot| bot.habit_sessions.contains(&session))
        {
            self.recheck_habits(cx);
        }
    }

    fn recovered_habit(&mut self, id: &str, session: i64, run: Run, cx: &mut Context<Self>) {
        self.reload_files(id, cx);
        let body = run
            .report
            .clone()
            .unwrap_or_else(|| run.error.unwrap_or_default());
        if let Ok(Some(summary)) = locked(&self.store).and_then(|db| db.session(session)) {
            cx.emit(NotificationFinished {
                summary,
                body,
                habit: true,
                was_cancelled: run.outcome == "interrupted",
            });
        }
        if run.report.is_some() {
            self.refresh_habit_chat(id, cx);
        }
    }

    pub(super) fn restore_unread_habit_chats(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.bots {
            return;
        }
        let chats: Vec<_> = self
            .roster
            .bots
            .iter()
            .filter_map(|bot| Some((bot.id.clone(), bot.session_id?, bot.seen_rows)))
            .collect();
        if chats.is_empty() {
            return;
        }
        let store = self.store.clone();
        let read = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let mut unread = Vec::new();
            for (bot, session, seen) in chats {
                if db.has_unread_habit_report(session, seen)? {
                    unread.push((bot, session));
                }
            }
            Ok::<_, String>(unread)
        });
        cx.spawn(async move |this, cx| {
            if let Ok(unread) = read.await {
                let _ = this.update(cx, |this, cx| {
                    for (bot, session) in unread {
                        if this
                            .roster
                            .get(&bot)
                            .is_some_and(|bot| bot.session_id == Some(session))
                        {
                            this.ensure_chat(&bot, cx);
                        }
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn refresh_habit_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        self.ensure_chat(id, cx);
        let Some(view) = self.chats.get(id) else {
            return;
        };
        if !view.read(cx).bot_settled() {
            self.habit_report_reloads.insert(id.into());
            return;
        }
        view.update(cx, |view, cx| {
            if view.needs_history_restore() {
                view.load_complete(cx);
            } else {
                view.refresh_if_stale(cx);
            }
        });
    }

    pub(super) fn habit_bot(&self, id: &str, cx: &App) -> Option<Bot> {
        self.roster.get(id)?;
        self.shared_roster.read(cx).committed()?.get(id).cloned()
    }

    fn start_habit(&mut self, id: &str, habit: Habit, cx: &mut Context<Self>) {
        let Some(bot) = self.habit_bot(id, cx) else {
            return;
        };
        let Some(mut install) = self.owner.begin_session_install(cx) else {
            return;
        };
        self.scheduling = true;
        self.ensure_chat(id, cx);
        let live = self.chats.get(id);
        let inherited = live.map(|view| {
            let view = view.read(cx);
            (view.summary.provider.clone(), view.bot_execution_settings())
        });
        let store = self.store.clone();
        let cleanup = store.clone();
        let target = id.to_string();
        let title = format!("{} · {}", bot.label(), habit.name);
        let root = self.root.clone();
        let bot_id = id.to_owned();
        let habit_id = habit.id.clone();
        let at = habit.running_since;
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let (provider, mut inherited) = match (inherited, bot.session_id) {
                (Some(live), _) => live,
                (None, Some(session)) => (
                    db.session(session)?
                        .ok_or("Bot conversation is unavailable")?
                        .provider,
                    db.agent_preferences(session)?.unwrap_or_default(),
                ),
                (None, None) => bot
                    .initial_configuration
                    .as_ref()
                    .map(|config| (config.provider.clone(), config.settings.clone()))
                    .unwrap_or_else(|| ("codex".into(), Settings::default())),
            };
            let cwd = match bot.session_id {
                Some(session) => {
                    db.session(session)?
                        .ok_or("Bot conversation is unavailable")?
                        .cwd
                }
                None => bot::home::ensure(&root, &bot)?
                    .to_string_lossy()
                    .into_owned(),
            };
            // A habit gets its own thread. Never hand off or resume the lead's conversation.
            inherited.pending_provider_switch = None;
            inherited.handoff = None;
            inherited.revision = 0;
            inherited.bot = None;
            inherited.environment.clear();
            inherited.internal_message = true;
            let summary = db.create_configured(&provider, &cwd, Some(&title), &inherited)?;
            install.track(summary.id);
            drop(db);
            let bind = habits::update(&root, &bot_id, |all| {
                let run = all
                    .iter_mut()
                    .find(|run| run.id == habit_id && run.running_since == at)
                    .ok_or("The habit changed before its run started")?;
                run.running_session = Some(summary.id);
                Ok(())
            });
            if let Err(error) = bind {
                install.discard(&mut *locked(&store)?, summary.id)?;
                return Err(error);
            }
            Ok((summary, inherited, install))
        });
        cx.spawn(async move |this, cx| {
            let (summary, settings, mut install) = match work.await {
                Ok(prepared) => prepared,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.habit_start_failed(target, habit, error, cx);
                    });
                    return;
                }
            };
            let session = summary.id;
            let saved = this
                .update(cx, |this, cx| {
                    if cx.has_global::<crate::Exit>()
                        || crate::conversation::turn_driver::startup_error(cx).is_some()
                    {
                        return None;
                    }
                    this.habit_bot(&target, cx)?;
                    this.roster.hidden_sessions.push(session);
                    this.roster
                        .get_mut(&target)
                        .expect("validated Bot")
                        .habit_sessions
                        .push(session);
                    Some(this.persist_roster(cx))
                })
                .ok()
                .flatten();
            let mut committed = false;
            if let Some(saved) = saved {
                let result = saved
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("Habit admission was interrupted".into()));
                committed = result.is_ok();
                let _ = this.update(cx, |this, cx| {
                    if let Err(error) = result {
                        this.roster.hidden_sessions.retain(|id| *id != session);
                        if let Some(bot) = this.roster.get_mut(&target) {
                            bot.habit_sessions.retain(|id| *id != session);
                        }
                        this.roster_write_finished(cx);
                        this.habit_start_failed(target, habit, error, cx);
                        return;
                    }
                    this.roster_write_finished(cx);
                    if cx.has_global::<crate::Exit>()
                        || crate::conversation::turn_driver::startup_error(cx).is_some()
                    {
                        this.scheduling = false;
                        return;
                    }
                    let Some(bot) = this.habit_bot(&target, cx) else {
                        this.scheduling = false;
                        this.changed(cx);
                        return;
                    };
                    this.launch_habit_view(summary, settings, habit, bot, cx);
                });
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.scheduling = false;
                    this.changed(cx);
                });
            }
            // After association this is retained Bot history. Only an
            // uncommitted allocation should be physically removed.
            if !committed {
                let result = cx
                    .background_executor()
                    .spawn(async move { install.discard(&mut *locked(&cleanup)?, session) })
                    .await;
                if let Err(error) = result {
                    eprintln!("Could not discard unstarted Habit session {session}: {error}");
                }
            }
        })
        .detach();
    }

    fn habit_start_failed(
        &mut self,
        bot: String,
        habit: Habit,
        error: String,
        cx: &mut Context<Self>,
    ) {
        self.scheduling = false;
        self.error = Some(format!("Could not start {}: {error}", habit.name));
        let at = habit.running_since.unwrap_or_else(now_ms);
        self.save_habit_result(
            bot,
            habit.id,
            Run {
                at,
                duration_ms: now_ms().saturating_sub(at),
                outcome: "failed".into(),
                report: None,
                error: Some(error),
            },
            cx,
        );
        self.changed(cx);
    }

    fn save_habit_result(
        &mut self,
        bot: String,
        habit: String,
        result: Run,
        cx: &mut Context<Self>,
    ) {
        let root = self.root.clone();
        let store = self.store.clone();
        let report = result.report.is_some();
        if report {
            self.ensure_chat(&bot, cx);
        }
        self.file_work_after(
            bot.clone(),
            move || {
                habits::update(&root, &bot, |all| {
                    if let Some(h) = all
                        .iter_mut()
                        .find(|h| h.id == habit && h.running_since == Some(result.at))
                        && publish_habit_report(&store, &bot, h, &result)?
                    {
                        h.finish(result.clone());
                    }
                    Ok(())
                })
            },
            move |this, id, cx| {
                if report {
                    this.refresh_habit_chat(id, cx);
                }
            },
            cx,
        );
    }

    fn launch_habit_view(
        &mut self,
        summary: vorkspace_core::store::Session,
        settings: Settings,
        habit: Habit,
        bot: Bot,
        cx: &mut Context<Self>,
    ) {
        let session = summary.id;
        let target = bot.id.clone();
        let view = cx.new_entity(|cx| Conversation::new(summary, self.store.clone(), cx));
        let root = self.root.clone();
        view.update(cx, |view, cx| {
            view.install_transfer(settings, cx);
            view.configure_bot(&bot, root, cx);
        });
        let launched = habit.running_since.unwrap_or_else(now_ms);
        self.attach_habit(&view, target, habit.id.clone(), launched, cx);
        self.scheduling = false;
        let prompt = format!(
            "[Scheduled habit: {}]\n{}\n\nDo this scheduled work independently. Return a concise report. If nothing requires attention, reply exactly NOTHING_TO_REPORT. Change the habit only when asked.",
            habit.name, habit.instructions
        );
        let run_id = habit.submission_id(session, launched);
        if !view.update(cx, |view, cx| view.launch_habit_prompt(prompt, run_id, cx)) {
            if let Some(run) = self.running.get_mut(&session) {
                run.failure = Some("The Habit could not start its provider turn".into());
            }
            self.habit_changed(session, cx);
            return;
        }
        self.changed(cx);
    }

    pub(super) fn attach_habit(
        &mut self,
        view: &Entity<Conversation>,
        bot: String,
        habit: String,
        launched: u64,
        cx: &mut Context<Self>,
    ) {
        let session = view.read(cx).summary.id;
        let changed = cx.subscribe(view, move |this, _, event: &SessionChanged, cx| {
            if matches!(
                event,
                SessionChanged::Catalog
                    | SessionChanged::History
                    | SessionChanged::Turn
                    | SessionChanged::Settled
                    | SessionChanged::Loaded
            ) {
                cx.emit(Changed::Conversation(session));
            }
            this.habit_changed(session, cx);
        });
        self.conversation_views
            .borrow_mut()
            .insert(session, view.downgrade());
        self.running.insert(
            session,
            RunningHabit {
                _changed: changed,
                reattach: None,
                bot,
                habit,
                view: view.clone(),
                started: now_ms(),
                launched,
                failure: None,
                waiting_since: None,
            },
        );
    }

    pub(super) fn habit_changed(&mut self, session: i64, cx: &mut Context<Self>) {
        cx.emit(NotificationChanged(session));
        let Some(run) = self.running.get_mut(&session) else {
            return;
        };
        if run.reattach.is_some() {
            return;
        }
        if !run.view.read(cx).bot_settled() {
            let now = now_ms();
            if run.view.read(cx).needs_approval() {
                run.waiting_since.get_or_insert(now);
            } else if let Some(since) = run.waiting_since.take() {
                run.started = run.started.saturating_add(now.saturating_sub(since));
            }
            self.changed(cx);
            return;
        }
        let run = self.running.remove(&session).unwrap();
        if run.view.read(cx).turn_state() == TurnState::Unconfirmed {
            // The detached runner can still own the receipt or already have
            // a final result. Reconcile by receipt before ending the habit.
            self.recheck_habits(cx);
            self.changed(cx);
            return;
        }
        let completion = {
            let view = run.view.read(cx);
            NotificationFinished {
                summary: view.summary.clone(),
                body: view.notification_reply_body(cx),
                habit: true,
                was_cancelled: view.notification_was_cancelled(),
            }
        };
        cx.emit(completion);
        let (mut ok, mut text) = run.view.read(cx).external_outcome(cx);
        if let Some(error) = run.failure {
            ok = false;
            text = error;
        }
        let report = ok
            .then(|| {
                habits::report(&vorkspace_core::response::prose(
                    run.view.read(cx).bot_rows(cx),
                ))
            })
            .flatten();
        let at = run.launched;
        let duration = now_ms().saturating_sub(at);
        let error = (!ok).then_some(text);
        let result = Run {
            at,
            duration_ms: duration,
            outcome: if ok {
                if report.is_some() { "posted" } else { "quiet" }
            } else {
                "failed"
            }
            .into(),
            report,
            error,
        };
        self.save_habit_result(run.bot, run.habit, result, cx);
        self.recheck_habits(cx);
        self.changed(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use vorkspace_core::store::{Store, SubmissionInput};

    fn dispatched_habit(path: &std::path::Path) -> (Database, Habit, u64, i64, String) {
        let store = Arc::new(Mutex::new(Store::test(path).unwrap()));
        let now = 1_792_411_200_000;
        let session = locked(&store).unwrap().create("codex", "/test").unwrap().id;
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
        assert!(
            recover_habit(&store, &habit, now, now + 1000)
                .unwrap()
                .is_none()
        );
        {
            let mut db = locked(&store).unwrap();
            db.write_rows(
                session,
                0,
                &[vorkspace_core::transcript::Row {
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
    fn a_report_recovers_acknowledged_cards_once_after_reopening() {
        use serde_json::json;
        use vorkspace_core::store::AppCommandAdmission;
        use vorkspace_core::transcript::{Row, Transcript};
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

        let recovered = habits::check_schedule(root.path(), bot, end, |habit, at| {
            let run = recover_habit(&reopened, habit, at, end)?.unwrap();
            assert!(publish_habit_report(&reopened, bot, habit, &run)?);
            Ok(Some(run))
        })
        .unwrap();
        assert!(!recovered.running);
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
        assert!(
            !path
                .parent()
                .unwrap()
                .join("diagnostics/history-refusals.jsonl")
                .exists()
        );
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
                recover_habit(&store, habit, at, now + 1000)
            })
            .unwrap()
        };

        let recovered = check();
        assert!(!recovered.running && !recovered.due);
        assert_eq!(recovered.recovered[0].1.outcome, "interrupted");
        assert!(check().recovered.is_empty());
        assert!(
            habits::claim_due(root.path(), id, now + 1000)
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
