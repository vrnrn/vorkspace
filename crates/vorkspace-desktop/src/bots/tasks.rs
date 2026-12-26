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
    // A continuation that produced no answer must not reuse an older turn.
    let after = rows
        .iter()
        .rposition(|row| row.first && row.is_prompt())
        .map_or(0, |idx| idx + 1);
    let rows = &rows[after..];
    let start = rows
        .iter()
        .rposition(|row| row.first && row.role == "assistant" && !row.text.trim().is_empty())
        .unwrap_or(rows.len());
    vorkspace_core::response::prose(&rows[start..])
}

fn answer(store: &Database, session: i64) -> Result<String, String> {
    Ok(last_message(
        &locked(store)?.indexed_history_page(session, None, 1)?.rows,
    ))
}

/// Read the exact turn that settled. A user can continue the task directly
/// before the Bot is ready for this result.
fn report_text(store: &Database, task: &BotTask) -> Result<String, String> {
    let result = task.result.as_ref().ok_or("Task is still running")?;
    if result.outcome != TaskOutcome::Done {
        return Ok(result.summary.clone());
    }
    let Some(end) = result.end_row else {
        return answer(store, task.session);
    };
    let db = locked(store)?;
    let mut page = db.indexed_history_page(task.session, None, 1)?;
    while end <= page.global_start {
        let before = page.before.as_ref().ok_or("The task history changed")?;
        page = db.indexed_history_page(task.session, Some(before), 1)?;
    }
    let rows = page
        .rows
        .get(..end - page.global_start)
        .ok_or("The task history changed")?;
    Ok(last_message(rows))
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
        let result =
            match call.action.as_str() {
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
                    let interrupted = task
                        .peer_request
                        .filter(|id| Some(id) != call.peer_request.as_ref());
                    self.edit_tasks(
                        &bot.id,
                        move |tasks| {
                            settle(
                                tasks,
                                session,
                                TaskOutcome::Stopped,
                                "Stopped by the Bot",
                                None,
                                true,
                            )
                        },
                        move |this, owner, cx| {
                            if let Some(request) = interrupted
                                && this.shared_roster.read(cx).task(session).is_some_and(
                                    |(_, task)| {
                                        task.result.as_ref().is_some_and(|r| {
                                            r.delivered && r.outcome == TaskOutcome::Stopped
                                        })
                                    },
                                )
                            {
                                this.record_peer_reply(
                                    owner,
                                    request,
                                    Some(bot::new_id()),
                                    "(A delegated task was stopped.)".into(),
                                    cx,
                                );
                            }
                        },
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
            let message = bot::new_id();
            let task = BotTask {
                session,
                message_id: Some(message.clone()),
                title,
                started_at: now_ms(),
                peer_request: call.peer_request.clone(),
                peer_hop: call.peer_hop,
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
                Self::prompt_task(&this, owner, bot.id, session, message, instructions, cx).await;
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
        message: String,
        prompt: String,
        cx: &mut vorkui::AsyncApp,
    ) {
        let mut sent = Err("The task could not be opened".to_owned());
        for _ in 0..100 {
            sent = cx.update(|cx| {
                let view = owner
                    .task_view(session, cx)
                    .ok_or("The task is not available")?;
                view.update(cx, |view, cx| {
                    view.send_task_prompt(prompt.clone(), message.clone(), cx)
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
            Ok(false) => "The task's conversation did not open".to_owned(),
            Err(error) => error,
        };
        let _ = this.update(cx, |this, cx| {
            this.finish_task(&bot, session, TaskOutcome::Failed, error, None, cx);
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
        if task.peer_request != call.peer_request
            && task.result.as_ref().is_none_or(|r| !r.delivered)
        {
            return self.finish_call(
                call,
                Err(
                    "This task is still reporting to another request. Start a separate task."
                        .into(),
                ),
                cx,
            );
        }
        let request = call.peer_request.clone();
        let prompt_id = bot::new_id();
        let current_id = prompt_id.clone();
        let hop = call.peer_hop;
        // Expect a result before sending, so even an instant answer counts.
        self.edit_tasks(
            &bot.id,
            move |tasks| {
                // Receipt storage may flip delivered while the Bot is already
                // asking to continue this very result. It is the same work.
                if let Some(current) = tasks.iter_mut().find(|current| {
                    current.session == session && current.message_id == task.message_id
                        && current.peer_request == task.peer_request
                        && current.result.as_ref().map(|r| r.finished_at)
                            == task.result.as_ref().map(|r| r.finished_at)
                }) {
                    current.message_id = Some(current_id);
                    if current.result.take().is_some() {
                        current.started_at = now_ms().max(current.started_at.saturating_add(1));
                        current.peer_request = request;
                        current.peer_hop = hop;
                    } else {
                        current.peer_hop = current.peer_hop.max(hop);
                    }
                }
            },
            move |this, bot, cx| {
                let current = this.shared_roster.read(cx).task(session);
                if !current.is_some_and(|(owner, task)| {
                    owner.id == bot && task.result.is_none()
                        && task.message_id.as_deref() == Some(&prompt_id)
                }) {
                    return this.finish_call(call, Err("This task changed before the message could be sent.".into()), cx);
                }
                this.finish_call(
                    call,
                    Ok(json!({"id":session,"status":"working",
                        "note":"Its result arrives as a new message. Do not wait or poll for it."})),
                    cx,
                );
                let bot = bot.to_owned();
                cx.spawn(async move |this, cx| {
                    Self::prompt_task(&this, owner, bot, session, prompt_id, message, cx).await;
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
        end_row: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.shared_roster.update(cx, |shared, _| {
            shared.live_tasks.remove(&session);
        });
        self.edit_tasks(
            bot,
            move |tasks| settle(tasks, session, outcome, &summary, end_row, false),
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
        self.finish_task(
            &bot,
            session,
            outcome,
            summary,
            Some(conversation.bot_row_count(cx)),
            cx,
        );
    }

    fn undelivered(&self, bot: &str, cx: &App) -> (Vec<BotTask>, Vec<String>) {
        let mut finished = Vec::new();
        let mut running = Vec::new();
        let shared = self.shared_roster.read(cx);
        let Some(owner) = shared.committed().and_then(|roster| roster.get(bot)) else {
            return (finished, running);
        };
        let Some(first) = owner
            .tasks
            .iter()
            .filter(|task| {
                task.result.as_ref().is_some_and(|r| {
                    !r.delivered
                        && r.batch
                            .as_ref()
                            .is_none_or(|id| !self.unconfirmed_deliveries.contains(id))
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
                || (task.peer_request.is_none() && task.peer_hop != first.peer_hop)
            {
                continue;
            }
            match &task.result {
                None => running.push(task.title.clone()),
                Some(result)
                    if !result.delivered
                        && result.batch == first.result.as_ref().unwrap().batch =>
                {
                    finished.push(task.clone())
                }
                Some(_) => {}
            }
        }
        (finished, running)
    }

    /// Hand one request's undelivered results to the Bot at a time. A busy
    /// or loading chat calls again when it settles.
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
            let Ok((mut finished, running)) = this.update(cx, |this, cx| this.undelivered(&bot, cx))
            else { return; };
            let Some(first) = finished.first() else {
                let _ = this.update(cx, |this, cx| {
                    this.delivering_results.remove(&bot);
                    this.deliver_peer_answers(&bot, cx);
                });
                return;
            };
            let mut batch = first.result.as_ref().and_then(|r| r.batch.clone());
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
                if let Err(error) = saved.recv().await.unwrap_or_else(|_| Err("Could not record the task report".into())) {
                    let _ = this.update(cx, |this, cx| {
                        this.delivering_results.remove(&bot);
                        this.task_error(error, cx);
                    });
                    return;
                }
            }
            let message = batch.expect("the task report has a saved message ID");
            let lookup = message.clone();
            let read = cx.background_executor().spawn(async move {
                let delivery = super::peers::prior_delivery(&store, session, &lookup);
                let prompt = if matches!(delivery, Ok(Some(false))) {
                    let results: Vec<_> = finished.iter().map(|task| {
                        let answer = report_text(&store, task).unwrap_or_else(|error| {
                            format!("Its answer could not be read: {error}")
                        });
                        (task, answer)
                    }).collect();
                    Some(tasks::prompt(&results, &running))
                } else { None };
                (delivery, prompt, finished)
            });
            let (delivery, prompt, finished) = read.await;
            if let Some(prompt) = prompt {
                let (receipt, accepted) = async_channel::bounded(1);
                let sent = this.update(cx, |this, cx| {
                    let shared = this.shared_roster.read(cx);
                    let current = shared.committed().and_then(|roster| roster.get(&bot));
                    let fresh = current.is_some_and(|owner| finished.iter().all(|task| owner.tasks.contains(task)));
                    if !fresh {
                        this.delivering_results.remove(&bot);
                        this.deliver_task_results(&bot, cx);
                        return false;
                    }
                    let hop = finished.iter().map(|task| task.peer_hop).max().unwrap_or_default();
                    let sent = this.chats.get(&bot) == Some(&chat)
                        && !cx.has_global::<crate::Exit>() && this.can_take_results(&bot, cx)
                        && chat.update(cx, |chat, cx| chat.launch_report(prompt, hop, message, receipt, cx));
                    if !sent { this.delivering_results.remove(&bot); }
                    sent
                });
                if !matches!(sent, Ok(true)) { return; }
                if !matches!(accepted.recv().await, Ok(Ok(()))) {
                    let _ = this.update(cx, |this, _| this.delivering_results.remove(&bot));
                    return;
                }
            } else if !matches!(delivery, Ok(Some(true))) {
                let _ = this.update(cx, |this, cx| {
                    this.delivering_results.remove(&bot);
                    match delivery {
                        Err(error) => this.task_error(error, cx),
                        _ => {
                            this.unconfirmed_deliveries.insert(message);
                            this.task_error("Delivery of a task report is unclear. Check the chat before sending again.".into(), cx);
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
                                result.batch = None;
                                result.end_row = None;
                            }
                        }
                    }, cx)
                })
            }) else { return; };
            let result = saved.recv().await.unwrap_or_else(|_| Err("The task report was not recorded".into()));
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
                        unfinished.push((bot.id.clone(), task.session, task.message_id.clone()));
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
                .map(|(bot, session, message)| {
                    let last = locked(&store)
                        .and_then(|db| db.local_submissions(session))
                        .ok()
                        .and_then(|mut all| all.pop())
                        .filter(|s| message.as_ref().is_none_or(|id| id == &s.user_turn_id));
                    let (outcome, summary, end_row) = match last {
                        Some(receipt) if receipt.outcome.as_deref() == Some("completed") => {
                            match locked(&store)
                                .and_then(|db| db.indexed_history_page(session, None, 1))
                            {
                                Ok(page) => (
                                    TaskOutcome::Done,
                                    tasks::summary(&last_message(&page.rows)),
                                    Some(page.global_start + page.rows.len()),
                                ),
                                Err(error) => (TaskOutcome::Failed, error, None),
                            }
                        }
                        Some(receipt) if receipt.error.as_deref() == Some("Stopped") => {
                            (TaskOutcome::Stopped, "Stopped".into(), None)
                        }
                        other => (
                            TaskOutcome::Failed,
                            other.and_then(|s| s.error).unwrap_or_else(|| {
                                "The app closed before the task could report".into()
                            }),
                            None,
                        ),
                    };
                    (bot, session, outcome, summary, end_row)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let recovered = read.await;
            let _ = this.update(cx, |this, cx| {
                for (bot, session, outcome, summary, end_row) in recovered {
                    this.finish_task(&bot, session, outcome, summary, end_row, cx);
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
            self.edit_tasks(
                &bot,
                move |tasks| tasks.retain(|task| !sessions.contains(&task.session)),
                move |this, owner, cx| {
                    for request in interrupted {
                        this.record_peer_reply(
                            owner,
                            request,
                            Some(bot::new_id()),
                            "(A delegated task was removed before it reported.)".into(),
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

fn settle(
    tasks: &mut [BotTask],
    session: i64,
    outcome: TaskOutcome,
    summary: &str,
    end_row: Option<usize>,
    delivered: bool,
) {
    if let Some(task) = tasks
        .iter_mut()
        .find(|task| task.session == session && task.result.is_none())
    {
        task.result = Some(TaskResult {
            outcome,
            finished_at: now_ms(),
            end_row,
            batch: None,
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
        self.finish_task(bot, session, outcome, summary.into(), None, cx);
    }
}
