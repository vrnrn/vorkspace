//! Deadline-driven Bot habits and periodic reconciliation of external edits.
use super::*;
use crate::conversation::TurnState;
use vorkspace_core::bot::habits::Run;
use vorkspace_core::schedule::{self, RETRY_PENDING_WRITE_MS};
use vorkspace_core::time::now_ms;

#[derive(Default)]
pub(super) struct Scheduler {
    clock: Option<(u64, vorkui::Task<()>)>,
    next_check: u64,
    retry_cards_at: Option<u64>,
    revision: u64,
    pub(super) busy: bool,
    pub(super) started_cards: HashMap<String, HashSet<String>>,
    pub(super) running: HashMap<i64, RunningHabit>,
}

impl Scheduler {
    fn recheck(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.next_check = 0;
    }

    pub(super) fn retry_cards(&mut self, cx: &mut Context<Bots>) {
        // A settle event can race the reply from the writer. One wakeup
        // covers all deferred chats, including turns owned by another app.
        self.retry_cards_at
            .get_or_insert_with(|| now_ms().saturating_add(RETRY_PENDING_WRITE_MS));
        self.arm(true, cx);
    }

    fn expired(&self, now: u64) -> Vec<i64> {
        self.running
            .iter()
            .filter_map(|(&id, run)| run.timeout_at().is_some_and(|at| now >= at).then_some(id))
            .collect()
    }

    pub(super) fn arm(&mut self, has_bots: bool, cx: &mut Context<Bots>) {
        let schedule = (has_bots && !self.busy).then_some(self.next_check);
        let deadline = if cx.has_global::<crate::Exit>()
            || crate::conversation::turn_driver::startup_error(cx).is_some()
        {
            None
        } else {
            schedule
                .into_iter()
                .chain(self.running.values().filter_map(RunningHabit::timeout_at))
                .chain(self.retry_cards_at)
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
                    this.scheduler.clock = None;
                    let now = now_ms();
                    if this.scheduler.retry_cards_at.is_some_and(|at| at <= now) {
                        this.scheduler.retry_cards_at = None;
                        this.open_report_chats(cx);
                        this.scheduler.arm(!this.roster.bots.is_empty(), cx);
                    } else {
                        this.check_habits(now, cx);
                    }
                });
            });
            (at, task)
        });
    }
}
pub(super) struct RunningHabit {
    _changed: Subscription,
    pub(super) reattach: Option<Subscription>,
    pub(super) bot: String,
    pub(super) habit: String,
    pub(super) view: Entity<Conversation>,
    pub(super) started: u64,
    pub(super) launched: u64,
    pub(super) failure: Option<String>,
    waiting_since: Option<u64>,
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
        self.scheduler.recheck();
        self.scheduler.arm(!self.roster.bots.is_empty(), cx);
    }

    fn check_habits(&mut self, now: u64, cx: &mut Context<Self>) {
        if cx.has_global::<crate::Exit>()
            || crate::conversation::turn_driver::startup_error(cx).is_some()
        {
            return;
        }
        for id in self.scheduler.expired(now) {
            if let Some(run) = self.scheduler.running.get_mut(&id) {
                run.failure = Some("Habit timed out while waiting for work or an answer".into());
                run.view.update(cx, |view, cx| view.bot_stop(cx));
                self.habit_changed(id, cx);
            }
        }
        if self.scheduler.busy || self.roster.bots.is_empty() {
            return;
        }
        if now < self.scheduler.next_check {
            self.scheduler.arm(true, cx);
            return;
        }
        // Never interpret a claim as interrupted while its result is being saved.
        if self.shared_roster.read(cx).has_pending_writes() {
            self.scheduler.next_check = now.saturating_add(RETRY_PENDING_WRITE_MS);
            self.scheduler.arm(!self.roster.bots.is_empty(), cx);
            return;
        }
        // This app owns the runs it is showing. Reading their receipts here
        // could settle one that is only just starting or being saved.
        let ids = self
            .roster
            .bots
            .iter()
            .filter(|bot| !self.scheduler.running.values().any(|run| run.bot == bot.id))
            .map(|bot| bot.id.clone())
            .collect::<Vec<_>>();
        self.scheduler.busy = true;
        let revision = self.scheduler.revision;
        let root = self.root.clone();
        let store = self.store.clone();
        let work = cx
            .background_executor()
            .spawn(async move { schedule::scan(&store, &root, ids, now) });
        cx.spawn(async move |this, cx| {
            let schedule::Scan {
                started_cards,
                claim,
                deadline,
                recovered,
                open_chats,
                error,
            } = work.await;
            let _ = this.update(cx, |this, cx| {
                this.scheduler.busy = false;
                if revision == this.scheduler.revision {
                    this.scheduler.next_check = deadline;
                    // The schedule already reads every Bot’s Habits. Reuse that
                    // read for cards shown in unfocused splits.
                    for (id, ids) in started_cards {
                        let condition_visible = this.settings == Some(SettingsSection::Habits)
                            && this.active.as_deref() == Some(&id)
                            && this
                                .habits
                                .iter()
                                .any(|habit| habit.only_when_changed.is_some());
                        if (this.sync_habit_labels(&id, ids, cx) || condition_visible)
                            && this.files.is_some()
                        {
                            // The open Bot's detail view must agree with its cards.
                            this.reload_files(&id, cx);
                        }
                    }
                }
                for (bot, summary, run) in recovered {
                    this.recovered_habit(&bot, summary, run, cx);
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
                this.scheduler.arm(!this.roster.bots.is_empty(), cx);
            });
        })
        .detach();
    }

    pub(crate) fn recovered_habit_settled(&mut self, session: i64, cx: &mut Context<Self>) {
        if !self.scheduler.running.contains_key(&session)
            && self
                .roster
                .bots
                .iter()
                .any(|bot| bot.habit_sessions.contains(&session))
        {
            self.recheck_habits(cx);
        }
    }

    fn recovered_habit(
        &mut self,
        id: &str,
        summary: Option<Session>,
        run: Run,
        cx: &mut Context<Self>,
    ) {
        self.reload_files(id, cx);
        if run.report.is_some() {
            self.refresh_report_chat(id, cx);
        }
        if let Some(summary) = summary {
            cx.emit(NotificationFinished {
                summary,
                body: run.report.or(run.error).unwrap_or_default(),
                habit: true,
                was_cancelled: run.outcome == "interrupted",
            });
        }
    }

    pub(super) fn restore_unread_habit_chats(&mut self, cx: &mut Context<Self>) {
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
        self.scheduler.busy = true;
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
        let habit_id = habit.id.clone();
        let at = habit.running_since;
        let work = cx.background_executor().spawn(async move {
            let at = at.ok_or("Cannot launch an unclaimed Habit")?;
            let (summary, inherited) =
                schedule::create_session(&store, &root, &bot, &title, inherited, |id| {
                    install.track(id)
                })?;
            let bind = schedule::bind_session(&root, &bot.id, &habit_id, at, summary.id);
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
                        this.scheduler.busy = false;
                        return;
                    }
                    let Some(bot) = this.habit_bot(&target, cx) else {
                        this.scheduler.busy = false;
                        this.changed(cx);
                        return;
                    };
                    this.launch_habit_view(summary, settings, habit, bot, cx);
                });
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.scheduler.busy = false;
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
        self.scheduler.busy = false;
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
            move || schedule::finish(&store, &root, &bot, &habit, result),
            move |this, id, cx| {
                if report {
                    this.refresh_report_chat(id, cx);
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
        if let Some(condition) = habit
            .only_when_changed
            .as_ref()
            .filter(|condition| condition.in_flight.is_some())
            && let Err(error) = condition.assigned_project(&bot.projects)
        {
            self.habit_start_failed(bot.id, habit, error, cx);
            return;
        }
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
        self.scheduler.busy = false;
        let prompt = format!(
            "[Scheduled habit: {}]\n{}\n\nDo this scheduled work independently. Return a concise report. If nothing requires attention, reply exactly NOTHING_TO_REPORT. Change the habit only when asked.",
            habit.name, habit.instructions
        );
        let prompt = if let Some(condition) = &habit.only_when_changed {
            format!(
                "{prompt}\n\nFile condition: {} in folder {}. {}",
                condition.path,
                condition.project,
                if condition.in_flight.is_some() {
                    "Its contents changed since the last successfully handled snapshot. The file may have changed again since this run was admitted; read its current contents as needed."
                } else {
                    "This was an explicit manual run; the file condition was bypassed and its baseline will be left unchanged."
                }
            )
        } else {
            prompt
        };
        let run_id = habit.submission_id(session, launched);
        if !view.update(cx, |view, cx| view.launch_habit_prompt(prompt, run_id, cx)) {
            if let Some(run) = self.scheduler.running.get_mut(&session) {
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
        self.scheduler.running.insert(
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
        let Some(run) = self.scheduler.running.get_mut(&session) else {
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
        let run = self.scheduler.running.remove(&session).unwrap();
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
        let result = Run::settled(run.launched, now_ms(), ok, report, (!ok).then_some(text));
        self.save_habit_result(run.bot, run.habit, result, cx);
        self.recheck_habits(cx);
        self.changed(cx);
    }
}
