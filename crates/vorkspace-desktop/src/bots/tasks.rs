//! Bots delegate work to ordinary sessions. The workspace runs each session;
//! the committed roster records who asked, and each result returns once.
use super::*;
use crate::conversation::{TurnState, turn_driver};
use crate::transcript::bot_cards::{TaskLook, TaskState};
use serde_json::{Value, json};
use std::rc::Rc;
use vorkspace_core::{
    bot::{BotTask, TaskOutcome, TaskResult, api::text, bridge::Call, tasks},
    response::last_message,
    time::now_ms,
};
use vorkspace_runtime::runtime::TurnOutcome;

/// How long a result waits for others that are about to finish.
const RESULT_BATCH: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 200 } else { 4_000 });

const SETTLE_RETRY: std::time::Duration = std::time::Duration::from_secs(5);
/// How long a running session may take to confirm a follow-up.
const STEER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(35);

/// A task's live state, published by the workspace that runs it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LiveTask {
    pub(crate) needs_you: bool,
    pub(crate) detail: String,
    pub(crate) steps: Option<(usize, usize)>,
}
pub(crate) struct TaskMoved(pub String);
impl EventEmitter<TaskMoved> for SharedRoster {}

fn state(outcome: TaskOutcome) -> TaskState {
    match outcome {
        TaskOutcome::Done => TaskState::Done,
        TaskOutcome::Failed => TaskState::Failed,
        TaskOutcome::Stopped => TaskState::Stopped,
    }
}

fn task_status<'a>(task: &'a BotTask, live: Option<&'a LiveTask>) -> (TaskState, &'a str) {
    if let Some(result) = &task.result {
        return (state(result.outcome), &result.summary);
    }
    if task.queued_prompt.is_some() {
        return (TaskState::Queued, "");
    }
    let state = if live.is_some_and(|live| live.needs_you) {
        TaskState::NeedsYou
    } else {
        TaskState::Working
    };
    let detail = live.map_or("", |live| live.detail.as_str());
    (state, detail)
}

fn answer(store: &Database, session: i64) -> Result<String, String> {
    Ok(last_message(
        &locked(store)?.indexed_history_page(session, None, 1)?.rows,
    ))
}

/// Coordinates can move after completion. Only a fingerprint or an unchanged
/// completion revision can prove the answer this task actually produced.
fn report_text(
    store: &vorkspace_core::store::Store,
    task: &BotTask,
) -> Result<(String, Option<i64>), String> {
    let result = task.result.as_ref().ok_or("Session is still running")?;
    if result.outcome != TaskOutcome::Done {
        return Ok((result.summary.clone(), None));
    }
    store
        .bot_task_report(task)?
        .map(|(text, revision)| (text, Some(revision)))
        .ok_or_else(|| {
            "The saved session answer is no longer verifiable. Open its chat to review it.".into()
        })
}

fn reports_unchanged(
    store: &vorkspace_core::store::Store,
    revisions: &[(i64, i64)],
) -> Result<bool, String> {
    for (session, revision) in revisions {
        if store.session_history_revision(*session)? != *revision {
            return Ok(false);
        }
    }
    Ok(true)
}

impl SharedRoster {
    // A clarification can come from a later user message. Keep the original
    // report route and check the two saved handoffs, never the prompt text.
    fn accepts_live_update(&self, task: &BotTask, call: &Call, main: Option<&str>) -> bool {
        if task.peer_request == call.peer_request && task.request_origin == call.request_origin {
            return true;
        }
        let Some(roster) = self.committed() else {
            return false;
        };
        let Some(owner) = roster.of_task(task.session) else {
            return false;
        };
        let (Some(previous), Some(next), Some(ticket)) =
            (&task.request_origin, &call.request_origin, &task.ticket)
        else {
            return false;
        };
        if !previous.valid()
            || !next.valid()
            || previous.session != next.session
            || owner.session_id != Some(call.session)
        {
            return false;
        }
        match (&task.peer_request, &call.peer_request) {
            (None, None) => next.session == call.session,
            (Some(before), Some(now)) => {
                let Some(chief) = main.and_then(|id| roster.get(id)) else {
                    return false;
                };
                if chief.session_id != Some(next.session) || chief.id == owner.id {
                    return false;
                }
                let matches = |id: &str, origin: &bot::RequestOrigin, state| {
                    owner.asks.iter().any(|ask| {
                        ask.id == id
                            && ask.from == chief.id
                            && ask.ticket.as_ref() == Some(ticket)
                            && ask.request_origin.as_ref() == Some(origin)
                            && ask.state == state
                    })
                };
                matches(before, previous, bot::AskState::Delegated)
                    && matches(now, next, bot::AskState::New)
            }
            _ => false,
        }
    }

    fn owned_task(&self, bot: &str, call: &Call) -> Result<&BotTask, String> {
        let session = vorkspace_core::session::id(&call.input["id"]).ok_or("Provide id")?;
        self.task(session)
            .filter(|(owner, _)| owner.id == bot)
            .map(|(_, task)| task)
            .ok_or_else(|| "This Bot has no such session. Use sessions.list".into())
    }

    fn task(&self, session: i64) -> Option<(&Bot, &BotTask)> {
        let bot = self.committed()?.of_task(session)?;
        Some((bot, bot.tasks.iter().find(|task| task.session == session)?))
    }

    pub(crate) fn task_owner(&self, session: i64) -> Option<&str> {
        self.committed()?
            .of_task(session)
            .map(|bot| bot.id.as_str())
    }

    pub(crate) fn task_look(&self, session: i64) -> Option<TaskLook> {
        let owner = self.committed()?.of_task(session)?;
        let Some(task) = owner.tasks.iter().find(|task| task.session == session) else {
            let past = owner.past_tasks.iter().find(|t| t.session == session)?;
            return Some(TaskLook {
                title: past.title.clone(),
                state: state(past.outcome),
                detail: String::new(),
                steps: None,
                took_ms: None,
            });
        };
        let live = self.live_tasks.get(&session);
        let (state, detail) = task_status(task, live);
        Some(TaskLook {
            title: task.title.clone(),
            state,
            detail: detail.to_owned(),
            steps: live
                .filter(|_| task.result.is_none())
                .and_then(|live| live.steps),
            took_ms: task
                .result
                .as_ref()
                .map(|r| r.finished_at.saturating_sub(task.started_at)),
        })
    }

    /// Both list and read already have the authorized task. Avoid scanning
    /// the team's history again for every entry on the page.
    fn task_summary(&self, task: &BotTask) -> Value {
        let (state, detail) = task_status(task, self.live_tasks.get(&task.session));
        json!({
            "id": task.session,
            "title": task.title,
            "ticket": task.ticket,
            "status": state.label(),
            "detail": detail
        })
    }

    pub(crate) fn publish_task(&mut self, session: i64, live: LiveTask, cx: &mut Context<Self>) {
        if self.live_tasks.get(&session) == Some(&live) {
            return;
        }
        let Some(owner) = self.task_owner(session).map(str::to_owned) else {
            return;
        };
        self.live_tasks.insert(session, live);
        cx.emit(TaskMoved(owner));
    }

    /// Task records change only here, against the latest saved roster.
    fn edit_tasks(
        &mut self,
        bot: String,
        edit: impl FnOnce(&mut Vec<BotTask>) + Send + 'static,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<Result<(), String>> {
        self.update_roster(
            move |roster| {
                if let Some(bot) = roster.get_mut(&bot) {
                    edit(&mut bot.tasks);
                }
            },
            cx,
        )
    }
}

impl Bots {
    fn task_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(format!("Bot session · {error}"));
        cx.notify();
    }

    fn edit_tasks(
        &mut self,
        bot: &str,
        edit: impl FnOnce(&mut Vec<BotTask>) + Send + 'static,
        then: impl FnOnce(&mut Self, &str, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let bot = bot.to_owned();
        let saved = self
            .shared_roster
            .update(cx, |shared, cx| shared.edit_tasks(bot.clone(), edit, cx));
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The session record was not saved".into()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.task_error(error, cx);
                }
                this.notify_task_cards(&bot, cx);
                this.drain_work_queue(cx);
                then(this, &bot, cx);
            });
        })
        .detach();
    }

    pub(super) fn notify_task_cards(&self, bot: &str, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.get(bot) {
            let transcript = chat.read(cx).transcript.entity_id();
            App::notify(cx, transcript);
        }
        cx.emit(Changed::Display);
    }

    pub(super) fn task_action(&mut self, call: Call, bot_id: String, cx: &mut Context<Self>) {
        let result = match call.action.as_str() {
            "sessions.start" => return self.start_task(call, bot_id, cx),
            "sessions.send" => return self.continue_task(call, bot_id, cx),
            "sessions.read" => return self.read_task(call, bot_id, cx),
            "sessions.list" => {
                let shared = self.shared_roster.read(cx);
                let tasks = shared
                    .committed()
                    .and_then(|roster| roster.get(&bot_id))
                    .into_iter()
                    .flat_map(|bot| bot.tasks.iter().rev().take(50));
                let mut result = json!({"queuePaused": shared.work_queue_paused()});
                result["sessions"] =
                    Value::Array(tasks.map(|task| shared.task_summary(task)).collect());
                Ok(result)
            }
            "sessions.stop" => {
                let expected = match self
                    .shared_roster
                    .read(cx)
                    .owned_task(&bot_id, &call)
                    .cloned()
                {
                    Ok(expected) => expected,
                    Err(error) => return self.finish_call(call, Err(error), cx),
                };
                return self.revise_task(call, bot_id, expected, cx);
            }
            _ => Err("Unknown session action".into()),
        };
        self.finish_call(call, result, cx);
    }

    fn read_task(&mut self, call: Call, bot_id: String, cx: &mut Context<Self>) {
        let shared = self.shared_roster.read(cx);
        let task = match shared.owned_task(&bot_id, &call) {
            Ok(task) => task,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let session = task.session;
        let mut summary = shared.task_summary(task);
        let store = self.store.clone();
        let read = cx
            .background_executor()
            .spawn(async move { answer(&store, session) });
        cx.spawn(async move |this, cx| {
            let result = read.await.map(|answer| {
                summary["answer"] = Value::String(answer);
                summary
            });
            let _ = this.update(cx, |this, cx| this.finish_call(call, result, cx));
        })
        .detach();
    }

    fn session_settings(&self, call: &Call, cx: &App) -> Result<(Kind, Settings), String> {
        if self.scheduler.running.contains_key(&call.session) {
            return Err("A habit run cannot start working sessions. Do the work here.".into());
        }
        let source = self.operator_view(call, cx)?;
        let source = source.read(cx);
        let own = source.bot_execution_settings();
        let provider = match call.input["harness"].as_str() {
            Some(harness) => Kind::parse(harness).ok_or("Unknown harness. Use models.list")?,
            None => Kind::require(&source.summary.provider)?,
        };
        let model = call.input["model"].as_str().map(str::to_owned);
        // Another harness knows neither this model nor its options.
        let mut settings = if provider.id() == source.summary.provider && model.is_none() {
            Settings {
                model: own.model,
                effort: own.effort,
                fast: own.fast,
                service_tier: own.service_tier,
                thinking: own.thinking,
                long_context: own.long_context,
                ..Settings::default()
            }
        } else {
            Settings {
                model,
                ..Settings::default()
            }
        };
        settings.access = own.access.for_provider(provider);
        if !own.access.permits(settings.access) {
            return Err("That provider would give the session more access than you have".into());
        }
        Ok((provider, settings))
    }

    fn start_task(&mut self, call: Call, bot_id: String, cx: &mut Context<Self>) {
        let (provider, settings) = match self.session_settings(&call, cx) {
            Ok(request) => request,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let Some(install) = self.owner.begin_session_install(cx) else {
            return self.finish_call(call, Err("The window was closed.".into()), cx);
        };
        let owner = self.owner.clone();
        let reply = call.reply.clone();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.record_task(bot_id, call, provider, settings, install, cx)
        });
        cx.spawn(async move |this, cx| {
            match saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The session could not be saved.".into()))
            {
                Ok((prepared, result)) => {
                    cx.update(|cx| owner.install_work_session(prepared, cx));
                    let _ = reply.send(Ok(result));
                    let _ = this.update(cx, |this, cx| this.drain_work_queue(cx));
                }
                Err(error) => {
                    let _ = reply.send(Err(error));
                }
            }
        })
        .detach();
    }

    /// Admission is event driven. Only the writer that took the prompt may
    /// launch it, and idle sessions never occupy the budget.
    pub(crate) fn drain_work_queue(&mut self, cx: &mut Context<Self>) {
        // Taking a prompt is durable. Never take one that cannot be sent.
        if cx.has_global::<crate::Exit>()
            || turn_driver::startup_error(cx).is_some()
            || self.shared_roster.read(cx).work_queue_paused()
            || !self.shared_roster.read(cx).committed().is_some_and(|r| {
                r.bots
                    .iter()
                    .flat_map(|b| &b.tasks)
                    .any(|s| s.result.is_none() && s.queued_prompt.is_some())
            })
        {
            return;
        }
        let work = self
            .shared_roster
            .update(cx, |shared, cx| shared.take_waiting_sessions(cx));
        cx.spawn(async move |this, cx| {
            let result = work
                .recv()
                .await
                .unwrap_or_else(|_| Err("The session queue is unavailable.".into()));
            let _ = this.update(cx, |this, cx| {
                let ready = match result {
                    Ok(ready) => ready,
                    Err(error) => return this.task_error(error, cx),
                };
                for (bot, task, instructions) in ready {
                    let owner = this.owner.clone();
                    let session = task.session;
                    let Some(message) = task.message_id else {
                        this.finish_task(
                            &bot,
                            (session, task.started_at),
                            TaskOutcome::Failed,
                            "Missing session instructions".into(),
                            (None, None),
                            cx,
                        );
                        continue;
                    };
                    cx.spawn(async move |this, cx| {
                        Self::prompt_task(
                            &this,
                            owner,
                            bot,
                            (session, task.started_at),
                            message,
                            instructions,
                            cx,
                        )
                        .await;
                    })
                    .detach();
                }
            });
        })
        .detach();
    }

    /// Dispatch once the conversation is ready. A task that cannot start
    /// reports that as its result, so the Bot is never left waiting.
    async fn prompt_task(
        this: &WeakEntity<Self>,
        owner: Rc<dyn host_api::BotsHost>,
        bot: String,
        (session, started_at): (i64, u64),
        message: String,
        prompt: String,
        cx: &mut vorkui::AsyncApp,
    ) {
        let Ok(store) = this.update(cx, |this, _| this.store.clone()) else {
            return;
        };
        let (worker, input) = (bot.clone(), message.clone());
        let checked = cx
            .background_executor()
            .spawn(async move {
                locked(&store)?.working_session_prompt(&worker, session, &input, &prompt)
            })
            .await;
        let prompt =
            match checked {
                Ok(prompt) => prompt,
                Err(error) => {
                    let _ =
                        this.update(cx, |this, cx| {
                            if this.shared_roster.read(cx).task(session).is_some_and(
                                |(owner, task)| {
                                    owner.id == bot
                                        && task.message_id.as_ref() == Some(&message)
                                        && task.result.is_none()
                                },
                            ) {
                                this.finish_task(
                                    &bot,
                                    (session, started_at),
                                    TaskOutcome::Failed,
                                    error,
                                    (None, None),
                                    cx,
                                );
                            }
                        });
                    return;
                }
            };
        let mut sent = Err("The session could not be opened".to_owned());
        for _ in 0..100 {
            let current = this.update(cx, |this, cx| {
                !cx.has_global::<crate::Exit>()
                    && this
                        .shared_roster
                        .read(cx)
                        .task(session)
                        .is_some_and(|(b, t)| {
                            b.id == bot
                                && t.result.is_none()
                                && t.queued_prompt.is_none()
                                && t.message_id.as_ref() == Some(&message)
                        })
            });
            if !matches!(current, Ok(true)) {
                return;
            }
            sent = cx.update(|cx| {
                let view = owner
                    .task_view(session, cx)
                    .ok_or("The session is not available")?;
                view.update(cx, |view, cx| {
                    view.send_task_prompt(&prompt, &message, None, cx)
                })
            });
            if sent != Ok(false) {
                break;
            }
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
        }
        let error = match sent {
            Ok(true) => return,
            Ok(false) => "The working session did not open".to_owned(),
            Err(error) => error,
        };
        let _ = this.update(cx, |this, cx| {
            this.finish_task(
                &bot,
                (session, started_at),
                TaskOutcome::Failed,
                error,
                (None, None),
                cx,
            );
        });
    }

    /// Only cancel a running provider once the matching stop, ticket entry
    /// and receipt have committed. Never act on the next run of that session.
    fn revise_task(&mut self, call: Call, bot: String, expected: BotTask, cx: &mut Context<Self>) {
        let session = expected.session;
        let stopping = call.action == "sessions.stop";
        let interrupted = expected
            .peer_request
            .clone()
            .filter(|id| Some(id) != call.peer_request.as_ref());
        let message = expected.message_id.clone();
        let started_at = expected.started_at;
        let turn = if stopping && expected.queued_prompt.is_none() {
            turn_driver::working_turn(&self.store, session, None, cx)
        } else {
            None
        };
        let reply = call.reply.clone();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.revise_task(bot.clone(), expected, call, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The session change could not be confirmed.".into()));
            if result.is_ok() {
                let _ = this.update(cx, |this, cx| {
                    let stopped =
                        stopping
                            && this.shared_roster.read(cx).task(session).is_some_and(
                                |(owner, t)| {
                                    owner.id == bot
                                        && t.started_at == started_at
                                        && t.message_id == message
                                        && t.result.as_ref().is_some_and(|r| {
                                            r.delivered && r.outcome == TaskOutcome::Stopped
                                        })
                                },
                            );
                    if stopped {
                        // Don't open a cold session to stop a queued prompt, or
                        // interrupt a replacement turn when the writer is slow.
                        if let Some(token) = turn.or_else(|| {
                            turn_driver::working_turn(
                                &this.store,
                                session,
                                Some(message.as_deref()?),
                                cx,
                            )
                        }) {
                            turn_driver::stop_running(&this.store, session, &token, cx);
                        }
                        if let Some(request) = interrupted {
                            this.record_peer_reply(
                                &bot,
                                request,
                                Some(bot::new_id()),
                                "(A delegated session was stopped.)".into(),
                                cx,
                            );
                        }
                    }
                    this.notify_task_cards(&bot, cx);
                    this.drain_work_queue(cx);
                });
            }
            let _ = reply.send(result);
        })
        .detach();
    }

    fn continue_task(&mut self, call: Call, bot_id: String, cx: &mut Context<Self>) {
        if self.scheduler.running.contains_key(&call.session) {
            return self.finish_call(
                call,
                Err("A habit run cannot continue working sessions".into()),
                cx,
            );
        }
        let task = match self
            .shared_roster
            .read(cx)
            .owned_task(&bot_id, &call)
            .cloned()
        {
            Ok(task) => task,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        if task.result.is_some() {
            return self.revise_task(call, bot_id, task, cx);
        }
        if task.queued_prompt.is_some() {
            return self.finish_call(
                call,
                Err("The session is still queued. Its report will arrive automatically.".into()),
                cx,
            );
        }
        if !self
            .shared_roster
            .read(cx)
            .accepts_live_update(&task, &call, self.main_bot.as_deref())
        {
            return self.finish_call(
                call,
                Err("This session belongs to a different request. A correction must come through the same Bot and ticket.".into()),
                cx,
            );
        }
        let clarification = task.peer_request != call.peer_request;
        let session = task.session;
        let Some(view) = self.owner.task_view(session, cx) else {
            return self.finish_call(call, Err("This session is unavailable.".into()), cx);
        };
        let token = match view.read(cx).work_steer_target(cx) {
            Ok(token) => token,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let brief = match text(&call.input, "message", 64 * 1024) {
            Ok(text) => text,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let prompt_id = bot::new_id();
        let current_id = prompt_id.clone();
        let started_at = task.started_at;
        let previous_id = task.message_id.clone();
        let hop = call.peer_hop;
        self.edit_tasks(
            &bot_id,
            move |tasks| {
                if let Some(current) = tasks.iter_mut().find(|current| **current == task) {
                    current.message_id = Some(current_id);
                    current.peer_hop = current.peer_hop.max(hop);
                }
            },
            move |this, bot, cx| {
                let current = move |shared: &SharedRoster, bot: &str, id: &str| {
                    shared.task(session).is_some_and(|(owner, task)| {
                        owner.id == bot && task.result.is_none() && task.queued_prompt.is_none()
                            && task.message_id.as_deref() == Some(id)
                    })
                };
                if !current(this.shared_roster.read(cx), bot, &prompt_id) {
                    return this.finish_call(
                        call,
                        Err("The session changed before the message could be sent.".into()),
                        cx,
                    );
                }
                let store = this.store.clone();
                let owner = bot.to_owned();
                let worker = owner.clone();
                let id = prompt_id.clone();
                let checked = cx.background_executor().spawn(async move {
                    locked(&store)?.working_session_prompt(&worker, session, &id, &brief)
                });
                cx.spawn(async move |this, cx| {
                    let prompt = checked.await;
                    let (receipt, confirmed) = async_channel::bounded(1);
                    let message = prompt_id.clone();
                    let bot = owner.clone();
                    let offered = this
                        .update(cx, |this, cx| {
                            let prompt = prompt?;
                            let shared = this.shared_roster.read(cx);
                            if !current(shared, &owner, &prompt_id)
                                || !shared.task(session).is_some_and(|(_, task)| shared.accepts_live_update(task, &call, this.main_bot.as_deref()))
                            {
                                return Err("The session changed before sending.".into());
                            }
                            view.update(cx, |view, cx| {
                                if !view.owns_running_turn(&token)
                                    || !view.send_task_prompt(
                                        &prompt,
                                        &prompt_id,
                                        Some(receipt),
                                        cx,
                                    )?
                                {
                                    return Err("The session ended before sending.".to_owned());
                                }
                                Ok(())
                            })
                        })
                        .map_err(|error| error.to_string())
                        .and_then(|result| result);
                    let result = match offered {
                        Err(error) => Err((error, true)),
                        Ok(()) => {
                            let close = confirmed.clone();
                            let timer = cx.background_executor().timer(STEER_TIMEOUT);
                            let _timeout = cx.background_executor().spawn(async move {
                                timer.await;
                                close.close();
                            });
                            match confirmed.recv().await {
                                Ok(Ok(())) => Ok(()),
                                // The run never saw this message.
                                Ok(Err(error)) => Err((error, true)),
                                Err(_) => Err((
                                    "The session did not confirm this message. It may still act on it. It was not repeated.".to_owned(),
                                    false,
                                )),
                            }
                        }
                    };
                    let _ = this.update(cx, |this, cx| {
                        let result = match result {
                            Ok(()) => {
                                let note = if clarification {
                                    "The running session accepted the correction. Acknowledge it now. Its final report will return on the original assignment."
                                } else {
                                    "Its result arrives automatically. End your turn without polling."
                                };
                                Ok(json!({"id":session, "status":"working", "note":note}))
                            }
                            Err((error, unseen)) => {
                                if unseen {
                                    this.restore_run_message(
                                        &bot,
                                        (session, started_at),
                                        message,
                                        previous_id,
                                        cx,
                                    );
                                }
                                Err(error)
                            }
                        };
                        this.finish_call(call, result, cx);
                    });
                })
                .detach();
            },
            cx,
        );
    }

    /// The answer belongs to the last message the provider accepted. Point the
    /// run back at it when a follow-up was refused, even if it just finished.
    fn restore_run_message(
        &mut self,
        bot: &str,
        (session, started_at): (i64, u64),
        refused: String,
        accepted: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.edit_tasks(
            bot,
            move |tasks| {
                if let Some(task) = tasks.iter_mut().find(|task| {
                    task.session == session
                        && task.started_at == started_at
                        && task.message_id.as_ref() == Some(&refused)
                }) {
                    task.message_id = accepted;
                }
            },
            |this, bot, cx| this.deliver_task_results(bot, cx),
            cx,
        );
    }

    fn finish_task(
        &mut self,
        bot: &str,
        (session, started_at): (i64, u64),
        outcome: TaskOutcome,
        summary: String,
        (end_row, history_revision): (Option<usize>, Option<i64>),
        cx: &mut Context<Self>,
    ) {
        // A late launch failure or a recovery read can return after the
        // same provider session has been queued for a later request.
        if !self
            .shared_roster
            .read(cx)
            .task(session)
            .is_some_and(|(owner, task)| owner.id == bot && current_run(task, session, started_at))
        {
            return;
        }
        self.shared_roster.update(cx, |shared, _| {
            shared.live_tasks.remove(&session);
        });
        let bot = bot.to_owned();
        let text = summary.clone();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.edit_tasks(
                bot.clone(),
                move |tasks| {
                    settle(
                        tasks,
                        (session, started_at),
                        outcome,
                        &text,
                        end_row,
                        history_revision,
                    )
                },
                cx,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The session record was not saved".into()));
            let failed = result.is_err();
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    return this.task_error(error, cx);
                }
                this.notify_task_cards(&bot, cx);
                this.drain_work_queue(cx);
                this.deliver_task_results(&bot, cx);
            });
            if failed {
                // An unsaved result would hold this session's slot and its
                // report until the next launch. Settling twice is harmless.
                cx.background_executor().timer(SETTLE_RETRY).await;
                let _ = this.update(cx, |this, cx| {
                    this.finish_task(
                        &bot,
                        (session, started_at),
                        outcome,
                        summary,
                        (end_row, history_revision),
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// The workspace calls this when any session's turn ends.
    pub(crate) fn task_settled(&mut self, view: &Entity<Conversation>, cx: &mut Context<Self>) {
        let session = view.read(cx).summary.id;
        let shared = self.shared_roster.read(cx);
        let Some((bot, started_at)) = shared
            .task(session)
            .filter(|(_, task)| task.result.is_none() && task.queued_prompt.is_none())
            .map(|(bot, task)| (bot.id.clone(), task.started_at))
        else {
            return;
        };
        let conversation = view.read(cx);
        let outcome = match conversation.turn_state() {
            TurnState::Settled(TurnOutcome::Completed) => TaskOutcome::Done,
            TurnState::Settled(TurnOutcome::Cancelled) => TaskOutcome::Stopped,
            TurnState::Settled(_) | TurnState::Unconfirmed => TaskOutcome::Failed,
            _ => return,
        };
        let (_, text) = conversation.external_outcome(cx);
        // The first line is the conversation's status, the rest its answer.
        let (status, answer) = text.split_once('\n').unwrap_or((&text, ""));
        let summary = match outcome {
            TaskOutcome::Done => tasks::summary(&last_message(conversation.bot_rows(cx))),
            _ if status.trim().is_empty() => tasks::summary(answer),
            _ => tasks::summary(status),
        };
        self.finish_task(
            &bot,
            (session, started_at),
            outcome,
            summary,
            (
                Some(conversation.bot_row_count(cx)),
                conversation
                    .loaded_bot_history()
                    .map(|(_, revision)| revision),
            ),
            cx,
        );
    }

    fn undelivered(
        &self,
        bot: &str,
        retry: Option<&ReportRetry>,
        cx: &App,
    ) -> (Vec<BotTask>, Vec<String>) {
        let mut finished = Vec::new();
        let mut running = Vec::new();
        let shared = self.shared_roster.read(cx);
        let Some(owner) = shared.committed().and_then(|roster| roster.get(bot)) else {
            return (finished, running);
        };
        if retry.is_some_and(|r| !shared.report_retries().contains(r)) {
            return (finished, running);
        }
        let Some(first) = owner
            .tasks
            .iter()
            .filter(|task| {
                task.result.as_ref().is_some_and(|r| {
                    !r.delivered
                        && match (&r.batch, retry) {
                            (Some(id), Some(retry)) => id == &retry.id,
                            (Some(id), None) => {
                                !self.unconfirmed_deliveries.contains(id)
                                    && !shared.report_retries().iter().any(|retry| &retry.id == id)
                            }
                            (None, _) => retry.is_none(),
                        }
                })
            })
            .min_by_key(|task| task.result.as_ref().is_none_or(|r| r.batch.is_none()))
        else {
            return (finished, running);
        };
        // Scope the model's input, including the list of unfinished work.
        // A direct user task never shares a summary with a peer's task.
        for task in &owner.tasks {
            if task.peer_request != first.peer_request
                || task.request_origin != first.request_origin
                || (task.request_origin.is_none()
                    && task.peer_request.is_none()
                    && task.peer_hop != first.peer_hop)
            {
                continue;
            }
            match &task.result {
                None => running.push(task.title.clone()),
                Some(result)
                    if !result.delivered
                        && (task.peer_request.is_some() || task.peer_hop == first.peer_hop)
                        && result.batch == first.result.as_ref().unwrap().batch =>
                {
                    finished.push(task.clone())
                }
                Some(result) if !result.delivered => {
                    running.push(format!("{} (report pending)", task.title))
                }
                Some(_) => {}
            }
        }
        if first.peer_request.is_none()
            && let Some(origin) = &first.request_origin
            && let Some(roster) = shared.committed()
        {
            for worker in &roster.bots {
                if worker.asks.iter().any(|ask| {
                    ask.from == bot
                        && ask.request_origin.as_ref() == Some(origin)
                        && (ask.state != bot::AskState::Finished || ask.pending_answer().is_some())
                }) {
                    running.push(format!("{}'s assignment", worker.label()));
                }
            }
        }
        (finished, running)
    }

    /// The person can cancel queued work from the board. No turn ends for it,
    /// so nothing else would tell the Bot that is waiting.
    pub(super) fn deliver_cancelled(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<_> = self
            .shared_roster
            .read(cx)
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter(|bot| {
                bot.tasks.iter().any(|task| {
                    task.result.as_ref().is_some_and(|result| {
                        !result.delivered
                            && result.batch.is_none()
                            && result.outcome == TaskOutcome::Stopped
                    })
                })
            })
            .map(|bot| bot.id.clone())
            .collect();
        for bot in waiting {
            self.deliver_task_results(&bot, cx);
        }
    }

    /// Hand one request's undelivered results to the Bot at a time. A busy
    /// or loading chat calls again when it settles.
    pub(super) fn deliver_task_results(&mut self, bot: &str, cx: &mut Context<Self>) {
        self.deliver_task_results_for(bot, None, cx);
    }

    pub(super) fn deliver_task_results_for(
        &mut self,
        bot: &str,
        retry: Option<ReportRetry>,
        cx: &mut Context<Self>,
    ) {
        use super::peers::Delivery;
        if self.delivering_results.contains(bot) || cx.has_global::<crate::Exit>() {
            return;
        }
        let (finished, running) = self.undelivered(bot, retry.as_ref(), cx);
        if finished.is_empty() {
            return;
        }
        self.ensure_chat(bot, cx);
        if !self.can_take_results(bot, cx) {
            return;
        }
        let Some(chat) = self.chats.get(bot).cloned() else {
            return;
        };
        let session = chat.read(cx).summary.id;
        self.delivering_results.insert(bot.to_owned());
        let bot = bot.to_owned();
        let store = self.store.clone();
        let batch = finished[0].result.as_ref().and_then(|r| r.batch.clone());
        cx.spawn(async move |this, cx| {
            if batch.is_none() && !running.is_empty() {
                cx.background_executor().timer(RESULT_BATCH).await;
            }
            let Ok((mut finished, running, main_assignment)) = this.update(cx, |this, cx| {
                let (finished, running) = this.undelivered(&bot, retry.as_ref(), cx);
                let main_assignment = finished.first().and_then(|task| task.peer_request.as_ref())
                    .is_some_and(|id| this.shared_roster.read(cx).committed()
                        .and_then(|roster| roster.get(&bot))
                        .is_some_and(|owner| owner.asks.iter().any(|ask| ask.main_assignment && &ask.id == id)));
                (finished, running, main_assignment)
            }) else { return; };
            let Some(first) = finished.first() else {
                let _ = this.update(cx, |this, cx| {
                    this.delivering_results.remove(&bot);
                    this.deliver_peer_answers(&bot, cx);
                });
                return;
            };
            let mut batch = first.result.as_ref().and_then(|r| r.batch.clone());
            let previously_frozen = batch.is_some();
            if batch.is_none() {
                // Freeze exactly this batch before any external effect. If the
                // GUI closes, its ordinary submission receipt resolves delivery.
                let id = bot::new_id();
                batch = Some(id.clone());
                let expected = finished.clone();
                for task in &mut finished {
                    if let Some(result) = &mut task.result {
                        result.batch = batch.clone();
                    }
                }
                let Ok(saved) = this.update(cx, |this, cx| {
                    this.shared_roster.update(cx, |shared, cx| {
                        shared.edit_tasks(bot.clone(), move |tasks| {
                            for task in tasks {
                                if expected.contains(task) && let Some(result) = &mut task.result {
                                    result.batch = Some(id.clone());
                                }
                            }
                        }, cx)
                    })
                }) else { return; };
                if let Err(error) = saved.recv().await.unwrap_or_else(|_| Err("Could not record the session report".into())) {
                    let _ = this.update(cx, |this, cx| {
                        this.delivering_results.remove(&bot);
                        this.task_error(error, cx);
                    });
                    return;
                }
            }
            let message = batch.expect("the session report has a saved message ID");
            let lookup = message.clone();
            let read = cx.background_executor().spawn(async move {
                let delivery = if previously_frozen {
                    prior_task_delivery(&store, session, &finished[0], &lookup)
                } else {
                    super::peers::prior_report_delivery(&store, session, None, &lookup)
                }.map(|delivery| delivery.authorized(retry.as_ref()));
                let mut revisions = Vec::new();
                let prompt = if matches!(delivery, Ok(Delivery::New)) {
                    let results: Vec<_> = finished.iter().map(|task| {
                        let answer = match locked(&store).and_then(|db| report_text(&db, task)) {
                            Ok((text, revision)) => {
                                if let Some(revision) = revision {
                                    revisions.push((task.session, revision));
                                }
                                text
                            }
                            Err(error) => format!("Its answer could not be read: {error}"),
                        };
                        (task, answer)
                    }).collect();
                    Some(tasks::prompt_for(&results, &running, main_assignment))
                } else { None };
                (delivery, prompt, finished, revisions, retry)
            });
            let (delivery, prompt, finished, revisions, retry) = read.await;
            if let Some(prompt) = prompt {
                // A deletion or edit after the first read must not dispatch
                // the prompt assembled from its earlier source.
                let Ok(store) = this.read_with(cx, |this, _| this.store.clone()) else { return };
                let unchanged = cx.background_executor().spawn(async move {
                    locked(&store).and_then(|db| reports_unchanged(&db, &revisions))
                }).await;
                let (receipt, accepted) = async_channel::bounded(1);
                let sent = this.update(cx, |this, cx| {
                    let shared = this.shared_roster.read(cx);
                    let current = shared.committed().and_then(|roster| roster.get(&bot));
                    let fresh = current.is_some_and(|owner| owner.session_id == Some(session)
                        && finished.iter().all(|task| owner.tasks.contains(task)))
                        && retry.as_ref().is_none_or(|r| shared.report_retries().contains(r));
                    if !fresh {
                        this.delivering_results.remove(&bot);
                        this.deliver_task_results(&bot, cx);
                        return false;
                    }
                    match unchanged {
                        Ok(true) => {}
                        Ok(false) => {
                            this.delivering_results.remove(&bot);
                            this.deliver_task_results(&bot, cx);
                            return false;
                        }
                        Err(error) => {
                            this.delivering_results.remove(&bot);
                            this.task_error(error, cx);
                            return false;
                        }
                    }
                    let hop = finished.iter().map(|task| task.peer_hop).max().unwrap_or_default();
                    let sent = this.chats.get(&bot) == Some(&chat)
                        && !cx.has_global::<crate::Exit>() && this.can_take_results(&bot, cx)
                        && chat.update(cx, |chat, cx| chat.launch_report(prompt, hop, message.clone(), receipt, cx));
                    if !sent { this.delivering_results.remove(&bot); }
                    sent
                });
                if !matches!(sent, Ok(true)) { return; }
                if !matches!(accepted.recv().await, Ok(Ok(()))) {
                    let _ = this.update(cx, |this, cx| this.check_failed_report(bot, message, cx));
                    return;
                }
            } else if matches!(delivery, Ok(Delivery::Refused { .. }))
                || (retry.is_some() && matches!(delivery, Ok(Delivery::Unconfirmed))) {
                let _ = this.update(cx, |this, cx| this.check_failed_report(bot, message, cx));
                return;
            } else if !matches!(delivery, Ok(Delivery::Accepted)) {
                let _ = this.update(cx, |this, cx| {
                    this.delivering_results.remove(&bot);
                    match delivery {
                        Err(error) => this.task_error(error, cx),
                        _ => {
                            this.unconfirmed_deliveries.insert(message);
                            this.task_error("Delivery of a session report is unclear. Check the chat before sending again.".into(), cx);
                            this.deliver_task_results(&bot, cx);
                            this.deliver_peer_answers(&bot, cx);
                        }
                    }
                });
                return;
            }
            let Ok(saved) = this.update(cx, |this, cx| {
                this.shared_roster.update(cx, |shared, cx| {
                    shared.edit_tasks(bot.clone(), move |tasks| {
                        for task in tasks {
                            if finished.contains(task) && let Some(result) = &mut task.result {
                                result.delivered = true;
                            }
                        }
                    }, cx)
                })
            }) else { return; };
            let result = saved.recv().await.unwrap_or_else(|_| Err("The session report was not recorded".into()));
            let _ = this.update(cx, |this, cx| {
                this.delivering_results.remove(&bot);
                if let Err(error) = result {
                    return this.task_error(error, cx);
                }
                this.notify_task_cards(&bot, cx);
                this.answer_peers(&bot, cx);
                this.deliver_task_results(&bot, cx);
                this.deliver_peer_answers(&bot, cx);
            });
        }).detach();
    }

    /// Stop means stop: results wait for the Bot's next finished turn.
    pub(super) fn can_take_results(&self, bot: &str, cx: &App) -> bool {
        !self.waiting_for_user(bot, cx)
            && self.chats.get(bot).is_some_and(|chat| {
                let chat = chat.read(cx);
                !chat.notification_was_cancelled() && chat.can_receive_cards(cx)
            })
    }

    /// Tasks can finish while the app is closed. Their saved submissions say how.
    pub(super) fn recover_tasks(&mut self, cx: &mut Context<Self>) {
        // Without the list of live turns, running work looks abandoned.
        if turn_driver::startup_error(cx).is_some() {
            return;
        }
        let running: HashSet<i64> = turn_driver::active(cx)
            .into_iter()
            .map(|run| run.session)
            .collect();
        let shared = self.shared_roster.read(cx);
        let Some(roster) = shared.committed() else {
            return;
        };
        let mut unfinished = Vec::new();
        let mut waiting = Vec::new();
        for bot in &roster.bots {
            for task in &bot.tasks {
                match &task.result {
                    None if task.queued_prompt.is_none() && !running.contains(&task.session) => {
                        unfinished.push((
                            bot.id.clone(),
                            (task.session, task.started_at),
                            task.message_id.clone(),
                        ));
                    }
                    Some(result) if !result.delivered => waiting.push(bot.id.clone()),
                    _ => {}
                }
            }
        }
        waiting.dedup();
        for bot in waiting {
            self.deliver_task_results(&bot, cx);
        }
        if unfinished.is_empty() {
            return;
        }
        let store = self.store.clone();
        let read = cx.background_executor().spawn(async move {
            unfinished
                .into_iter()
                .filter_map(|(bot, run, message)| {
                    let (session, _) = run;
                    let last = message.as_deref().map(|message| {
                        locked(&store).and_then(|db| db.run_receipt(session, message))
                    });
                    let last = match last.transpose() {
                        Ok(last) => last.flatten(),
                        Err(error) => {
                            eprintln!("Could not check session {session}: {error}");
                            return None;
                        }
                    };
                    let (outcome, summary, end_row, revision) = match last {
                        // Its runner still owns it. The result arrives normally.
                        Some(receipt)
                            if matches!(
                                receipt.phase.as_str(),
                                "reserved" | "dispatching" | "accepted"
                            ) =>
                        {
                            return None;
                        }
                        Some(receipt) if receipt.outcome.as_deref() == Some("completed") => {
                            match locked(&store)
                                .and_then(|db| db.indexed_history_page(session, None, 1))
                            {
                                Ok(page) => (
                                    TaskOutcome::Done,
                                    tasks::summary(&last_message(&page.rows)),
                                    Some(page.global_start + page.rows.len()),
                                    Some(page.revision),
                                ),
                                Err(_) => (
                                    TaskOutcome::Failed,
                                    "Open the session to check its reply.".into(),
                                    None,
                                    None,
                                ),
                            }
                        }
                        Some(receipt) if receipt.error.as_deref() == Some("Stopped") => {
                            (TaskOutcome::Stopped, "Stopped".into(), None, None)
                        }
                        Some(_) => (
                            TaskOutcome::Failed,
                            vorkspace_core::transcript::INTERRUPTED_REPLY.into(),
                            None,
                            None,
                        ),
                        None => (
                            TaskOutcome::Failed,
                            "The app closed before the session could report".into(),
                            None,
                            None,
                        ),
                    };
                    Some((bot, run, outcome, summary, end_row, revision))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let recovered = read.await;
            let _ = this.update(cx, |this, cx| {
                for (bot, run, outcome, summary, end_row, revision) in recovered {
                    this.finish_task(&bot, run, outcome, summary, (end_row, revision), cx);
                }
            });
        })
        .detach();
    }

    /// Deleting a session also drops the Bot's claim on it.
    pub(crate) fn forget_tasks(&mut self, sessions: &[i64], cx: &mut Context<Self>) {
        let shared = self.shared_roster.read(cx);
        let mut owners = std::collections::HashMap::<String, HashSet<String>>::new();
        for session in sessions {
            if let Some(bot) = shared.task_owner(*session) {
                owners.entry(bot.to_owned()).or_default();
            }
            if let Some((bot, task)) = shared.task(*session) {
                let pending = owners.entry(bot.id.clone()).or_default();
                if let Some(request) = &task.peer_request
                    && task.result.as_ref().is_none_or(|r| !r.delivered)
                {
                    pending.insert(request.clone());
                }
            }
        }
        for (bot, interrupted) in owners {
            let sessions = sessions.to_vec();
            let past = sessions.clone();
            let name = bot.clone();
            let retired = self
                .shared_roster
                .read(cx)
                .committed()
                .and_then(|roster| roster.get(&bot))
                .is_some_and(|b| b.past_tasks.iter().any(|t| past.contains(&t.session)));
            if retired {
                drop(self.shared_roster.update(cx, |shared, cx| {
                    shared.update_roster(
                        move |roster| {
                            if let Some(bot) = roster.get_mut(&name) {
                                bot.past_tasks.retain(|task| !past.contains(&task.session));
                            }
                        },
                        cx,
                    )
                }));
            }
            self.edit_tasks(
                &bot,
                move |tasks| tasks.retain(|task| !sessions.contains(&task.session)),
                move |this, owner, cx| {
                    for request in interrupted {
                        this.record_peer_reply(
                            owner,
                            request,
                            Some(bot::new_id()),
                            "(A delegated session was removed before it reported.)".into(),
                            cx,
                        );
                    }
                },
                cx,
            );
        }
    }

    pub(super) fn show_task(&mut self, value: &Value, cx: &mut Context<Self>) {
        let Some(session) = value["session"].as_i64() else {
            return;
        };
        let owner = self.owner.clone();
        let app: &mut App = cx;
        app.defer(move |cx| owner.show_task(session, cx));
    }
}

fn prior_task_delivery(
    store: &Database,
    recipient: i64,
    task: &BotTask,
    batch: &str,
) -> Result<super::peers::Delivery, String> {
    let previous = if let (Some(origin), Some(message)) = (&task.request_origin, &task.message_id) {
        locked(store)?
            .bot_work_record(origin, &format!("task-{}-{message}", task.session))?
            .filter(|record| record.delivery_message.as_deref() == Some(batch))
            .and_then(|record| record.delivery_session)
    } else {
        None
    };
    super::peers::prior_report_delivery(store, recipient, previous, batch)
}

/// A continuation advances started_at even when the clock hasn't ticked.
/// Live input changes the message ID within the same run.
fn current_run(task: &BotTask, session: i64, started_at: u64) -> bool {
    task.session == session
        && task.started_at == started_at
        && task.queued_prompt.is_none()
        && task.result.is_none()
}

fn settle(
    tasks: &mut [BotTask],
    (session, started_at): (i64, u64),
    outcome: TaskOutcome,
    summary: &str,
    end_row: Option<usize>,
    history_revision: Option<i64>,
) {
    if let Some(task) = tasks
        .iter_mut()
        .find(|task| current_run(task, session, started_at))
    {
        task.result = Some(TaskResult {
            outcome,
            finished_at: now_ms(),
            end_row,
            history_revision,
            batch: None,
            summary: summary.to_owned(),
            delivered: false,
        });
    }
}

#[cfg(test)]
impl Bots {
    pub(super) fn edit_tasks_for_test(
        &mut self,
        bot: &str,
        edit: impl FnOnce(&mut Vec<BotTask>) + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.edit_tasks(bot, edit, |_, _, _| {}, cx);
    }
    pub(super) fn finish_task_for_test(
        &mut self,
        bot: &str,
        session: i64,
        outcome: TaskOutcome,
        summary: &str,
        cx: &mut Context<Self>,
    ) {
        let Some((_, task)) = self.shared_roster.read(cx).task(session) else {
            return;
        };
        self.finish_task(
            bot,
            (session, task.started_at),
            outcome,
            summary.into(),
            (None, None),
            cx,
        );
    }
}

#[cfg(test)]
mod report_tests {
    use super::*;
    use std::path::Path;
    use vorkspace_core::{
        bot::{Bot, RequestOrigin, Roster},
        store::Store,
        transcript::Row,
    };

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn completed() -> (Store, BotTask) {
        let mut store = Store::test(Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/project").unwrap().id;
        store
            .deliver_test_prompt(session, 0, "task-attempt", "Check")
            .unwrap();
        store
            .write_rows(session, 1, &[row("assistant", "Original answer")])
            .unwrap();
        let task = BotTask {
            ticket: None,
            queued_prompt: None,
            session,
            request_origin: None,
            title: "Check".into(),
            started_at: 1,
            message_id: Some("task-attempt".into()),
            peer_request: None,
            peer_hop: 0,
            result: Some(TaskResult {
                outcome: TaskOutcome::Done,
                finished_at: 2,
                summary: "Saved summary".into(),
                end_row: Some(2),
                history_revision: Some(store.session_history_revision(session).unwrap()),
                batch: None,
                delivered: false,
            }),
        };
        (store, task)
    }

    #[test]
    fn only_the_current_dispatched_run_can_settle_a_working_session() {
        let (_, mut task) = completed();
        let session = task.session;
        let finish = |task: &mut BotTask, started_at| {
            settle(
                std::slice::from_mut(task),
                (session, started_at),
                TaskOutcome::Failed,
                "late result",
                None,
                None,
            );
        };
        let completed = task.result.clone();
        finish(&mut task, 1);
        assert_eq!(task.result, completed);
        task.result = None;
        task.started_at = 2;
        task.queued_prompt = Some("Run the checks again".into());
        finish(&mut task, 2);
        assert!(task.result.is_none());
        assert!(task.queued_prompt.is_some());
        task.queued_prompt = None;
        finish(&mut task, 1);
        assert!(task.result.is_none());
        task.message_id = Some("live-steer".into());
        finish(&mut task, 2);
        assert_eq!(task.result.unwrap().outcome, TaskOutcome::Failed);
    }

    #[test]
    fn report_dispatch_rejects_sources_changed_after_the_background_read() {
        let (mut store, task) = completed();
        let (text, revision) = report_text(&store, &task).unwrap();
        assert_eq!(text, "Original answer");
        let revisions = [(task.session, revision.unwrap())];
        assert!(reports_unchanged(&store, &revisions).unwrap());
        store
            .write_rows(task.session, 1, &[row("assistant", "Changed answer")])
            .unwrap();
        assert!(!reports_unchanged(&store, &revisions).unwrap());
        assert!(report_text(&store, &task).is_err());
    }

    #[test]
    fn reports_preserve_verified_earlier_answers_and_refuse_deleted_sources() {
        let (mut store, mut task) = completed();
        let source = store.create("codex", "/project").unwrap().id;
        task.request_origin = Some(RequestOrigin {
            session: source,
            message_id: "request".into(),
        });
        let mut roster = Roster::default();
        roster.bots.push(Bot {
            session_id: Some(source),
            tasks: vec![task.clone()],
            ..Bot::default()
        });
        roster.save(&store).unwrap();
        store
            .deliver_test_prompt(task.session, 2, "later-attempt", "Unrelated question")
            .unwrap();
        store
            .write_rows(task.session, 3, &[row("assistant", "Later answer")])
            .unwrap();
        assert_eq!(report_text(&store, &task).unwrap().0, "Original answer");
        store.delete(task.session).unwrap();
        assert!(report_text(&store, &task).is_err());
    }

    #[test]
    fn a_reset_never_auto_replays_a_previously_attempted_session_report() {
        use crate::bots::peers::Delivery;
        use std::sync::{Arc, Mutex};
        use vorkspace_core::store::SubmissionInput;

        for (outcome, expected) in [
            ("failed", Delivery::Unconfirmed),
            ("uncertain", Delivery::Unconfirmed),
            ("interrupted", Delivery::Accepted),
            ("completed", Delivery::Accepted),
        ] {
            let (store, mut task) = completed();
            let original = store.create("codex", "/project").unwrap().id;
            let replacement = store.create("codex", "/project").unwrap().id;
            task.request_origin = Some(RequestOrigin {
                session: original,
                message_id: "human".into(),
            });
            task.result.as_mut().unwrap().batch = Some("batch".into());
            let mut roster = Roster::default();
            roster.bots.push(Bot {
                session_id: Some(original),
                tasks: vec![task.clone()],
                ..Bot::default()
            });
            roster.save(&store).unwrap();
            store
                .reserve_local_submission(
                    original,
                    SubmissionInput {
                        attempt_id: "first-attempt".into(),
                        user_turn_id: "batch".into(),
                        payload_json: "{}".into(),
                        user_turn: Some(
                            json!({"id":"batch","role":"user","text":"Report","internal":true}),
                        ),
                    },
                )
                .unwrap();
            store.dispatch_local_submission("first-attempt").unwrap();
            store
                .settle_local_submission("first-attempt", outcome, None)
                .unwrap();
            roster.bots[0].session_id = None;
            roster.save(&store).unwrap();
            roster.bots[0].session_id = Some(replacement);
            roster.save(&store).unwrap();
            let db = Arc::new(Mutex::new(store));
            assert_eq!(
                prior_task_delivery(&db, replacement, &task, "batch").unwrap(),
                expected
            );
        }
    }

    #[test]
    fn unproved_legacy_success_never_uses_the_latest_turn_or_saved_summary() {
        let (store, mut task) = completed();
        task.message_id = None;
        task.result.as_mut().unwrap().end_row = None;
        task.result.as_mut().unwrap().history_revision = None;
        assert!(report_text(&store, &task).is_err());
        task.result.as_mut().unwrap().outcome = TaskOutcome::Failed;
        assert_eq!(
            report_text(&store, &task).unwrap(),
            ("Saved summary".into(), None)
        );
    }
}
