//! Bots delegate work to ordinary sessions. The workspace runs each session;
//! the committed roster records who asked, and each result returns once.
use super::*;
use crate::conversation::{TurnState, turn_driver};
use crate::transcript::bot_cards::{TaskLook, TaskState};
use host_api::TaskRequest;
use serde_json::{Value, json};
use std::rc::Rc;
use vorkspace_core::{
    bot::{BotTask, TaskOutcome, TaskResult, api::text, bridge::Call, tasks},
    time::now_ms,
};
use vorkspace_runtime::runtime::TurnOutcome;

/// How long a result waits for others that are about to finish.
const RESULT_BATCH: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 200 } else { 4_000 });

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

/// The last message the task wrote, which is its report.
pub(super) fn last_message(rows: &[vorkspace_core::transcript::Row]) -> String {
    let start = rows
        .iter()
        .rposition(|row| row.first && row.role == "assistant" && !row.text.trim().is_empty())
        .unwrap_or(rows.len());
    vorkspace_core::response::prose(&rows[start..])
}

fn answer(store: &Database, session: i64) -> Result<String, String> {
    Ok(last_message(&locked(store)?.load(session)?.rows))
}

impl SharedRoster {
    fn task(&self, session: i64) -> Option<(&Bot, &BotTask)> {
        let bot = self.committed()?.of_task(session)?;
        Some((bot, bot.tasks.iter().find(|task| task.session == session)?))
    }

    pub(crate) fn task_owner(&self, session: i64) -> Option<&str> {
        self.task(session).map(|(bot, _)| bot.id.as_str())
    }

    pub(crate) fn task_look(&self, session: i64) -> Option<TaskLook> {
        let (_, task) = self.task(session)?;
        let live = self.live_tasks.get(&session);
        Some(match &task.result {
            Some(result) => TaskLook {
                title: task.title.clone(),
                state: state(result.outcome),
                detail: result.summary.clone(),
                steps: None,
                took_ms: Some(result.finished_at.saturating_sub(task.started_at)),
            },
            None => TaskLook {
                title: task.title.clone(),
                state: if live.is_some_and(|live| live.needs_you) {
                    TaskState::NeedsYou
                } else {
                    TaskState::Working
                },
                detail: live.map(|live| live.detail.clone()).unwrap_or_default(),
                steps: live.and_then(|live| live.steps),
                took_ms: None,
            },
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
        self.error = Some(format!("Bot task · {error}"));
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
                .unwrap_or_else(|_| Err("The task record was not saved".into()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.task_error(error, cx);
                }
                this.notify_task_cards(&bot, cx);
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

    fn owned_task(&self, bot: &str, call: &Call, cx: &App) -> Result<BotTask, String> {
        let session = vorkspace_core::session::id(&call.input["id"]).ok_or("Provide id")?;
        self.shared_roster
            .read(cx)
            .task(session)
            .filter(|(owner, _)| owner.id == bot)
            .map(|(_, task)| task.clone())
            .ok_or_else(|| "This Bot has no such task. Use tasks.list".into())
    }

    pub(super) fn task_action(&mut self, call: Call, bot: Bot, cx: &mut Context<Self>) {
        let result = match call.action.as_str() {
            "tasks.start" => return self.start_task(call, bot, cx),
            "tasks.send" => return self.continue_task(call, bot, cx),
            "tasks.read" => return self.read_task(call, bot, cx),
            "tasks.list" => {
                let shared = self.shared_roster.read(cx);
                let tasks: Vec<_> = shared
                    .committed()
                    .and_then(|roster| roster.get(&bot.id))
                    .map(|bot| bot.tasks.iter().rev().take(50).collect())
                    .unwrap_or_default();
                Ok(json!({"tasks": tasks.into_iter().map(|task| {
                    let look = shared.task_look(task.session);
                    json!({"id":task.session,"title":task.title,
                        "status":look.as_ref().map(|look| look.state.label()),
                        "detail":look.map(|look| look.detail)})
                }).collect::<Vec<_>>()}))
            }
            "tasks.stop" => self.owned_task(&bot.id, &call, cx).and_then(|task| {
                if task.result.is_some() {
                    return Err("This task is not running".into());
                }
                // The Bot chose this ending, so it needs no result message.
                let session = task.session;
                self.edit_tasks(
                    &bot.id,
                    move |tasks| {
                        settle(
                            tasks,
                            session,
                            TaskOutcome::Stopped,
                            "Stopped by the Bot",
                            true,
                        )
                    },
                    |_, _, _| {},
                    cx,
                );
                if let Some(view) = self.owner.task_view(session, cx) {
                    view.update(cx, |view, cx| view.stop_if_busy(cx));
                }
                Ok(json!({"id":session,"stopped":true}))
            }),
            _ => Err("Unknown task action".into()),
        };
        self.finish_call(call, result, cx);
    }

    fn read_task(&mut self, call: Call, bot: Bot, cx: &mut Context<Self>) {
        let task = match self.owned_task(&bot.id, &call, cx) {
            Ok(task) => task,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let look = self.shared_roster.read(cx).task_look(task.session);
        let store = self.store.clone();
        let read = cx
            .background_executor()
            .spawn(async move { answer(&store, task.session) });
        cx.spawn(async move |this, cx| {
            let result = read.await.map(|answer| {
                json!({"id":task.session,"title":task.title,
                    "status":look.as_ref().map(|look| look.state.label()),
                    "detail":look.map(|look| look.detail),"answer":answer})
            });
            let _ = this.update(cx, |this, cx| this.finish_call(call, result, cx));
        })
        .detach();
    }

    fn task_request(
        &self,
        call: &Call,
        bot: &Bot,
        cx: &App,
    ) -> Result<(TaskRequest, String), String> {
        if self.scheduler.running.contains_key(&call.session) {
            return Err("A habit run cannot start tasks. Do the work here.".into());
        }
        let running = self
            .shared_roster
            .read(cx)
            .committed()
            .and_then(|roster| roster.get(&bot.id))
            .map_or(0, |bot| {
                bot.tasks
                    .iter()
                    .filter(|task| task.result.is_none())
                    .count()
            });
        if running >= tasks::MAX_RUNNING {
            return Err(format!(
                "{running} tasks are already running. Wait for a result before starting another."
            ));
        }
        let title = text(&call.input, "title", 200)?;
        let instructions = text(&call.input, "instructions", 64 * 1024)?;
        let project = bot.project(call.input["project"].as_str())?;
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
            return Err("That harness would give the task more access than you have".into());
        }
        Ok((
            TaskRequest {
                project,
                provider,
                settings,
                title,
            },
            instructions,
        ))
    }

    fn start_task(&mut self, call: Call, bot: Bot, cx: &mut Context<Self>) {
        let (request, instructions) = match self.task_request(&call, &bot, cx) {
            Ok(request) => request,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let owner = self.owner.clone();
        let title = request.title.clone();
        cx.spawn(async move |this, cx| {
            let created = cx.update(|cx| owner.create_task(request, cx));
            let session = match created
                .recv()
                .await
                .unwrap_or_else(|_| Err("The task could not be created".into()))
            {
                Ok(session) => session,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| this.finish_call(call, Err(error), cx));
                    return;
                }
            };
            let task = BotTask {
                session,
                title,
                started_at: now_ms(),
                result: None,
            };
            let call = Rc::new(call);
            let Ok(saved) = this.update(cx, |this, cx| {
                this.shared_roster.update(cx, |shared, cx| {
                    shared.record_task(bot.id.clone(), task, call.clone(), cx)
                })
            }) else {
                return;
            };
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The task was not recorded".into()));
            let recorded = result.is_ok();
            let _ = call.reply.send(result);
            if recorded {
                Self::prompt_task(&this, owner, bot.id, session, instructions, cx).await;
            }
        })
        .detach();
    }

    /// Dispatch once the conversation is ready. A task that cannot start
    /// reports that as its result, so the Bot is never left waiting.
    async fn prompt_task(
        this: &WeakEntity<Self>,
        owner: Rc<dyn host_api::BotsHost>,
        bot: String,
        session: i64,
        prompt: String,
        cx: &mut vorkui::AsyncApp,
    ) {
        let mut sent = Err("The task could not be opened".to_owned());
        for _ in 0..100 {
            sent = cx.update(|cx| {
                let view = owner
                    .task_view(session, cx)
                    .ok_or("The task is not available")?;
                view.update(cx, |view, cx| view.send_task_prompt(prompt.clone(), cx))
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
            Ok(false) => "The task's conversation did not open".to_owned(),
            Err(error) => error,
        };
        let _ = this.update(cx, |this, cx| {
            this.finish_task(&bot, session, TaskOutcome::Failed, error, cx);
        });
    }

    fn continue_task(&mut self, call: Call, bot: Bot, cx: &mut Context<Self>) {
        let prepared = self
            .owned_task(&bot.id, &call, cx)
            .and_then(|task| Ok((task, text(&call.input, "message", 64 * 1024)?)))
            .and_then(|prepared| {
                if self.scheduler.running.contains_key(&call.session) {
                    return Err("A habit run cannot continue tasks".into());
                }
                Ok(prepared)
            });
        let (task, message) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let session = task.session;
        let owner = self.owner.clone();
        // Expect a result before sending, so even an instant answer counts.
        self.edit_tasks(
            &bot.id,
            move |tasks| {
                if let Some(task) = tasks.iter_mut().find(|task| task.session == session)
                    && task.result.take().is_some()
                {
                    task.started_at = now_ms();
                }
            },
            move |this, bot, cx| {
                this.finish_call(
                    call,
                    Ok(json!({"id":session,"status":"working",
                        "note":"Its result arrives as a new message. Do not wait or poll for it."})),
                    cx,
                );
                let bot = bot.to_owned();
                cx.spawn(async move |this, cx| {
                    Self::prompt_task(&this, owner, bot, session, message, cx).await;
                })
                .detach();
            },
            cx,
        );
    }

    fn finish_task(
        &mut self,
        bot: &str,
        session: i64,
        outcome: TaskOutcome,
        summary: String,
        cx: &mut Context<Self>,
    ) {
        self.shared_roster.update(cx, |shared, _| {
            shared.live_tasks.remove(&session);
        });
        self.edit_tasks(
            bot,
            move |tasks| settle(tasks, session, outcome, &summary, false),
            |this, bot, cx| this.deliver_task_results(bot, cx),
            cx,
        );
    }

    /// The workspace calls this when any session's turn ends.
    pub(crate) fn task_settled(&mut self, view: &Entity<Conversation>, cx: &mut Context<Self>) {
        let session = view.read(cx).summary.id;
        let shared = self.shared_roster.read(cx);
        let Some(bot) = shared
            .task(session)
            .filter(|(_, task)| task.result.is_none())
            .map(|(bot, _)| bot.id.clone())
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
        self.finish_task(&bot, session, outcome, summary, cx);
    }

    fn undelivered(&self, bot: &str, cx: &App) -> (Vec<BotTask>, Vec<String>) {
        let mut finished = Vec::new();
        let mut running = Vec::new();
        let shared = self.shared_roster.read(cx);
        let owner = shared.committed().and_then(|roster| roster.get(bot));
        for task in owner.into_iter().flat_map(|bot| &bot.tasks) {
            match &task.result {
                None => running.push(task.title.clone()),
                Some(result) if !result.delivered => finished.push(task.clone()),
                Some(_) => {}
            }
        }
        (finished, running)
    }

    /// Hand every undelivered result to the Bot in one message. A busy or
    /// loading chat calls again when it settles.
    pub(super) fn deliver_task_results(&mut self, bot: &str, cx: &mut Context<Self>) {
        if self.delivering_results.contains(bot) || cx.has_global::<crate::Exit>() {
            return;
        }
        let (finished, running) = self.undelivered(bot, cx);
        if finished.is_empty() {
            return;
        }
        self.ensure_chat(bot, cx);
        if !self.can_take_results(bot, cx) {
            return;
        }
        self.delivering_results.insert(bot.to_owned());
        let bot = bot.to_owned();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            // Tasks started together often finish together. One turn can
            // answer them all.
            if !running.is_empty() {
                cx.background_executor().timer(RESULT_BATCH).await;
            }
            let Ok((finished, running)) = this.update(cx, |this, cx| this.undelivered(&bot, cx))
            else {
                return;
            };
            let read = cx.background_executor().spawn(async move {
                let results: Vec<_> = finished
                    .iter()
                    .map(|task| {
                        let failed = task
                            .result
                            .as_ref()
                            .filter(|result| result.outcome != TaskOutcome::Done)
                            .map(|result| format!("{}\n\n", result.summary))
                            .unwrap_or_default();
                        let answer = answer(&store, task.session).unwrap_or_else(|error| {
                            format!("Its answer could not be read: {error}")
                        });
                        (task, format!("{failed}{answer}"))
                    })
                    .collect();
                let prompt = tasks::prompt(&results, &running);
                let sessions: Vec<_> = finished.iter().map(|task| task.session).collect();
                (prompt, sessions)
            });
            let (prompt, sessions) = read.await;
            let (receipt, accepted) = async_channel::bounded(1);
            let sent = this.update(cx, |this, cx| {
                if this.can_take_results(&bot, cx) && !sessions.is_empty() {
                    this.chats.get(&bot).cloned().is_some_and(|chat| {
                        chat.update(cx, |chat, cx| chat.launch_report(prompt, 0, receipt, cx))
                    })
                } else {
                    false
                }
            });
            // A turn that fails before the provider takes the message leaves
            // these results owed. The Bot's next finished turn offers them again.
            let accepted = matches!(sent, Ok(true)) && matches!(accepted.recv().await, Ok(Ok(())));
            let _ = this.update(cx, |this, cx| {
                if !accepted {
                    this.delivering_results.remove(&bot);
                    return;
                }
                this.edit_tasks(
                    &bot,
                    move |tasks| {
                        for task in tasks {
                            if sessions.contains(&task.session)
                                && let Some(result) = &mut task.result
                            {
                                result.delivered = true;
                            }
                        }
                    },
                    |this, bot, cx| {
                        this.delivering_results.remove(bot);
                        // The turn may have ended, or another task finished,
                        // while this was being saved.
                        this.answer_peers(bot, cx);
                        this.deliver_task_results(bot, cx);
                        this.deliver_peer_answers(bot, cx);
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Stop means stop: results wait for the Bot's next finished turn.
    pub(super) fn can_take_results(&self, bot: &str, cx: &App) -> bool {
        self.chats.get(bot).is_some_and(|chat| {
            let chat = chat.read(cx);
            !chat.notification_was_cancelled() && chat.can_receive_cards(cx)
        })
    }

    /// Tasks can finish while the app is closed. Their saved submissions say how.
    pub(super) fn recover_tasks(&mut self, cx: &mut Context<Self>) {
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
                    None if !running.contains(&task.session) => {
                        unfinished.push((bot.id.clone(), task.session));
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
                .map(|(bot, session)| {
                    let last = locked(&store)
                        .and_then(|db| db.local_submissions(session))
                        .ok()
                        .and_then(|mut all| all.pop());
                    let (outcome, summary) = match last.as_ref().and_then(|s| s.outcome.as_deref())
                    {
                        Some("completed") => (
                            TaskOutcome::Done,
                            tasks::summary(&answer(&store, session).unwrap_or_default()),
                        ),
                        Some("cancelled") => (TaskOutcome::Stopped, "Stopped".into()),
                        _ => (
                            TaskOutcome::Failed,
                            last.and_then(|s| s.error)
                                .unwrap_or_else(|| "The app closed before it finished".into()),
                        ),
                    };
                    (bot, session, outcome, summary)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let recovered = read.await;
            let _ = this.update(cx, |this, cx| {
                for (bot, session, outcome, summary) in recovered {
                    this.finish_task(&bot, session, outcome, summary, cx);
                }
            });
        })
        .detach();
    }

    /// Deleting a session also drops the Bot's claim on it.
    pub(crate) fn forget_tasks(&mut self, sessions: &[i64], cx: &mut Context<Self>) {
        let mut owners: Vec<_> = sessions
            .iter()
            .filter_map(|id| self.shared_roster.read(cx).task_owner(*id))
            .map(str::to_owned)
            .collect();
        owners.dedup();
        for bot in owners {
            let sessions = sessions.to_vec();
            self.edit_tasks(
                &bot,
                move |tasks| tasks.retain(|task| !sessions.contains(&task.session)),
                |_, _, _| {},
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

fn settle(
    tasks: &mut [BotTask],
    session: i64,
    outcome: TaskOutcome,
    summary: &str,
    delivered: bool,
) {
    if let Some(task) = tasks
        .iter_mut()
        .find(|task| task.session == session && task.result.is_none())
    {
        task.result = Some(TaskResult {
            outcome,
            finished_at: now_ms(),
            summary: summary.to_owned(),
            delivered,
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
        self.finish_task(bot, session, outcome, summary.into(), cx);
    }
}
