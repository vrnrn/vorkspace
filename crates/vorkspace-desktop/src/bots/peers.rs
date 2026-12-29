use super::*;
use crate::conversation::{TurnState, turn_driver};
use serde_json::json;
use std::time::{Duration, Instant};
use vorkspace_core::bot::{AskState, bridge::Call, peers};
use vorkspace_runtime::runtime::TurnOutcome;

type ChatPreparation = Result<Entity<Conversation>, String>;
pub(super) type ChatReady = async_channel::Sender<ChatPreparation>;

const PREPARATION_TIMEOUT: Duration = Duration::from_secs(10);
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(35);

// Stop waiting at the same deadline for the chat, its history and any
// shared folder checks. A slow filesystem check can finish in the background,
// but it must never dispatch a message after the user sees a timeout.
async fn prepare_until<T>(
    executor: &vorkui::BackgroundExecutor,
    deadline: Instant,
    operation: impl std::future::Future<Output = T>,
) -> Option<T> {
    use futures::future::{Either, select};
    let timeout = executor.timer(deadline.saturating_duration_since(Instant::now()));
    match select(std::pin::pin!(operation), timeout).await {
        Either::Left((result, _)) => Some(result),
        Either::Right(_) => None,
    }
}

fn sibling_status(
    roster: &bot::Roster,
    asker: &str,
    request: &str,
    stage: AskState,
    origin: Option<&bot::RequestOrigin>,
) -> String {
    let Some(origin) = origin else {
        return "The original request identity is unavailable. Other named work is unknown; do not infer completion.".into();
    };
    let mut count = 0_usize;
    let mut pending = Vec::new();
    for worker in &roster.bots {
        for ask in &worker.asks {
            if ask.from != asker
                || ask.request_origin.as_ref() != Some(origin)
                || (ask.id == request && stage == AskState::Finished)
                || (ask.state == AskState::Finished && ask.pending_answer().is_none())
            {
                continue;
            }
            count += 1;
            if pending.len() < 50 {
                pending.push(json!({"bot": worker.label(), "request": ask.id,
                "status": match ask.state {
                    AskState::New => "awaiting report",
                    AskState::Delegated => "delegated work still outstanding",
                    AskState::Finished => "report ready, delivery pending",
                }}));
            }
        }
    }
    if let Some(bot) = roster.get(asker) {
        for task in &bot.tasks {
            if task.request_origin.as_ref() != Some(origin)
                || task.peer_request.is_some()
                || task.result.as_ref().is_some_and(|r| r.delivered)
            {
                continue;
            }
            count += 1;
            if pending.len() < 50 {
                pending.push(json!({"session":task.session,"ticket":task.ticket,"title":task.title,
                    "status":if task.result.is_some() {"report ready, delivery pending"} else if task.queued_prompt.is_some() {"queued"} else {"working"}}));
            }
        }
    }
    format!(
        "{}\nThis snapshot includes teammates and working sessions for the same human request. Verify their results. Continue checking the original request. Await outstanding reports without polling or acknowledging each one.",
        json!({"outstanding": count, "assignments": pending, "omitted": count.saturating_sub(pending.len())})
    )
}

fn prepared_reply(
    roster: &bot::Roster,
    asker: &str,
    sender: &str,
    request: &str,
    stage: AskState,
) -> Result<Option<(String, u8)>, String> {
    let Some(bot) = roster.get(sender) else {
        return Ok(None);
    };
    let Some(ask) = bot
        .asks
        .iter()
        .find(|ask| ask.id == request && ask.from == asker)
    else {
        return Ok(None);
    };
    let Some((next, text)) = ask.pending_answer().filter(|(next, _)| *next == stage) else {
        return Ok(None);
    };
    let status = sibling_status(roster, asker, request, next, ask.request_origin.as_ref());
    let (prompt, hop) = peers::reply_for_with_status(
        bot,
        text,
        ask.hop,
        Some(ask.id.clone()),
        ask.request_origin.clone(),
        &status,
    )?;
    Ok(Some((
        if ask.main_assignment {
            peers::mark_main_reply(prompt)
        } else {
            prompt
        },
        hop,
    )))
}

fn recovered_peer_reply(
    store: &vorkspace_core::store::Store,
    session: i64,
    request: &str,
) -> Result<Option<(String, Option<usize>)>, String> {
    let receipt = store.bot_peer_request_submission(session, request)?;
    if receipt.as_ref().is_some_and(|receipt| {
        matches!(
            receipt.phase.as_str(),
            "reserved" | "dispatching" | "accepted"
        )
    }) {
        // A live runner can own this request without a window attached.
        return Ok(None);
    }
    if let Some(evidence) = store.bot_peer_request_result(session, request, 12_000)? {
        let mut text = evidence.text;
        if evidence.truncated {
            text.push_str("\n\n[Report truncated]");
        }
        if receipt
            .as_ref()
            .is_some_and(|receipt| receipt.outcome.as_deref() != Some("completed"))
        {
            text.insert_str(0, "(The worker ended without confirmed completion.)\n\n");
        }
        return Ok(Some((text, Some(evidence.end_row))));
    }
    Ok(Some((match receipt {
        None => "(A prepared Bot assignment has no confirmed delivery or saved report. It was not resent.)",
        Some(receipt) if receipt.outcome.as_deref() == Some("completed") =>
            "(The worker finished, but its exact saved report is unavailable. Do not infer a successful result.)",
        Some(_) => "(The Bot assignment ended without a confirmed report. Delivery may be uncertain; it was not resent.)",
    }.into(), None)))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Delivery {
    New,
    Accepted,
    Unconfirmed,
    Refused { attempt: String, reason: String },
}

impl Delivery {
    /// A new message is automatic. A failed one requires a click for the
    /// same attempt, even when an older button still shows the same batch.
    pub(super) fn authorized(self, retry: Option<&ReportRetry>) -> Self {
        match (self, retry) {
            (Self::Refused { attempt, .. }, Some(retry)) if retry.attempt == attempt => Self::New,
            (Self::New, Some(_)) => Self::Unconfirmed,
            (other, _) => other,
        }
    }
}

/// Only a definitive rejection of an internal send permits a retry. A
/// timeout, disconnected runner or missing acknowledgement never does.
pub(super) fn prior_delivery(
    store: &vorkspace_core::store::Store,
    session: i64,
    message: &str,
) -> Result<Delivery, String> {
    let Some((receipt, _)) = store.local_submission_by_message(session, message)? else {
        return Ok(Delivery::New);
    };
    Ok(match receipt.outcome.as_deref() {
        Some("completed" | "interrupted") => Delivery::Accepted,
        _ if receipt.phase == "accepted" => Delivery::Accepted,
        Some("failed")
            if receipt.phase == "settled"
                && receipt
                    .user_turn
                    .as_ref()
                    .is_some_and(|turn| turn["internal"] == true) =>
        {
            let reason = if receipt
                .error
                .as_deref()
                .is_some_and(|error| error.contains("already has an active writer"))
            {
                "Codex has this chat open elsewhere. Close it there and retry."
            } else {
                "The provider didn’t accept this report. You can retry without rerunning the work."
            };
            Delivery::Refused {
                attempt: receipt.attempt_id,
                reason: reason.into(),
            }
        }
        _ => Delivery::Unconfirmed,
    })
}

pub(super) fn prior_report_delivery(
    store: &Database,
    session: i64,
    previous: Option<i64>,
    message: &str,
) -> Result<Delivery, String> {
    let db = locked(store)?;
    let current = prior_delivery(&db, session, message)?;
    if current == Delivery::Accepted {
        return Ok(current);
    }
    if let Some(previous) = previous.filter(|previous| *previous != session) {
        match prior_delivery(&db, previous, message)? {
            Delivery::New => {}
            Delivery::Accepted => return Ok(Delivery::Accepted),
            // A reset is never authorization to repeat an earlier attempt.
            _ => return Ok(Delivery::Unconfirmed),
        }
    }
    Ok(current)
}

impl Bots {
    /// Marking a report received settles it like any accepted delivery.
    /// Sending again turns this attempt into a refused one and retries it.
    pub(super) fn resolve_report(
        &mut self,
        retry: &ReportRetry,
        received: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.shared_roster.read(cx).report_retries().contains(retry) {
            return;
        }
        let retry = retry.clone();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.resolve_report(retry.clone(), received, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("Your choice was not saved.".into()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.error = Some(error);
                    cx.notify();
                    return;
                }
                this.unconfirmed_deliveries.remove(&retry.id);
                if received {
                    this.deliver_task_results(&retry.bot, cx);
                    this.deliver_peer_answers(&retry.bot, cx);
                    return;
                }
                let refused = this
                    .shared_roster
                    .read(cx)
                    .report_retries()
                    .iter()
                    .find(|r| r.attempt == retry.attempt && !r.unconfirmed)
                    .cloned();
                if let Some(refused) = refused {
                    this.retry_report(&refused, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn retry_report(&mut self, retry: &ReportRetry, cx: &mut Context<Self>) {
        if retry.unconfirmed
            || self.delivering_results.contains(&retry.bot)
            || !self.shared_roster.read(cx).report_retries().contains(retry)
            || self
                .chats
                .get(&retry.bot)
                .map(|chat| chat.read(cx).summary.id)
                != Some(retry.session)
        {
            return;
        }
        if !self.can_take_results(&retry.bot, cx) {
            self.error = Some(
                "Finish the current conversation or answer its question before retrying.".into(),
            );
            cx.notify();
            return;
        }
        if retry.id.starts_with("peer-") {
            self.deliver_peer_answers_for(&retry.bot, Some(retry.clone()), cx);
        } else {
            self.deliver_task_results_for(&retry.bot, Some(retry.clone()), cx);
        }
    }

    /// A closed channel alone cannot tell rejection from acceptance. Wait
    /// for the durable receipt before exposing an action or draining the queue.
    pub(super) fn check_failed_report(
        &mut self,
        bot: String,
        message: String,
        cx: &mut Context<Self>,
    ) {
        let refreshed = self.shared_roster.update(cx, |shared, cx| {
            shared.refresh_report_retries(bot.clone(), message, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = refreshed
                .recv()
                .await
                .unwrap_or_else(|_| Err("Could not check report delivery.".into()));
            let _ = this.update(cx, |this, cx| {
                this.delivering_results.remove(&bot);
                match result {
                    Ok(true) => {
                        this.deliver_task_results(&bot, cx);
                        this.deliver_peer_answers(&bot, cx);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(crate) fn calling_view(&self, session: i64, cx: &App) -> Option<Entity<Conversation>> {
        self.notification_entity(session, cx)
    }

    /// A user starting a ticket and a teammate sending a message both need
    /// the actual owner chat, including when it has never been opened.
    fn prepare_recipient(
        &mut self,
        id: &str,
        label: String,
        followup: Option<u64>,
        deadline: Instant,
        cx: &mut Context<Self>,
    ) -> Result<vorkui::Task<ChatPreparation>, String> {
        let (opened, waiting) = if let Some(view) = self.chats.get(id) {
            (Some(view.clone()), None)
        } else {
            if self.loading_chats.contains(id) || self.awaiting_creation.contains(id) {
                return Err(format!("{label} is still opening its conversation"));
            }
            let (ready, waiting) = async_channel::bounded(1);
            self.load_bot_chat(id, Some(ready), cx);
            (None, Some(waiting))
        };
        Ok(cx.spawn(async move |this, cx| {
            let view = match (opened, waiting) {
                (Some(view), _) => view,
                (_, Some(waiting)) => {
                    prepare_until(cx.background_executor(), deadline, waiting.recv())
                        .await
                        .and_then(Result::ok)
                        .ok_or_else(|| format!("{label} could not open its conversation"))??
                }
                _ => return Err("Recipient conversation is unavailable".into()),
            };

            let waiting = this
                .update(cx, |_, cx| {
                    if let Some(status) = view.read(cx).peer_delivery_status(followup) {
                        return status.map(|_| None);
                    }
                    let (ready, loaded) = async_channel::bounded(1);
                    let watch = cx.observe(&view, move |_, view, cx| {
                        if let Some(result) = view.read(cx).peer_delivery_status(followup) {
                            let _ = ready.try_send(result);
                        }
                    });
                    Ok(Some((loaded, watch)))
                })
                .map_err(|error| error.to_string())??;
            if let Some((loaded, _watch)) = waiting {
                prepare_until(cx.background_executor(), deadline, loaded.recv())
                    .await
                    .and_then(Result::ok)
                    .ok_or_else(|| format!("{label} could not load its conversation"))??;
            }

            Ok(view)
        }))
    }

    /// The selected item is a normal human request. Prepare the recipient
    /// just as for a ticket, without changing the user's checklist or draft.
    pub(crate) fn send_home_item(
        &mut self,
        owner: String,
        item: vorkspace_core::store::ActionItem,
        cx: &mut Context<Self>,
    ) -> Result<vorkui::Task<Result<i64, String>>, String> {
        let bot = self
            .roster
            .get(&owner)
            .ok_or("This Bot is no longer available.")?;
        let label = bot.label();
        let deadline = Instant::now() + PREPARATION_TIMEOUT;
        let ready = self.prepare_recipient(&owner, label.clone(), None, deadline, cx)?;
        let db = self.store.clone();
        Ok(cx.spawn(async move |this, cx| {
            let view = ready.await?;
            let (session, generation) = cx.update(|cx| {
                let chat = view.read(cx);
                (chat.summary.id, chat.submission_generation)
            });
            let check_owner = owner.clone();
            let check = cx.background_executor().spawn(async move {
                let db = locked(&db)?;
                if !db.action_items()?.contains(&item)
                    || bot::Roster::load(&db)?
                        .get(&check_owner)
                        .and_then(|b| b.session_id)
                        != Some(session)
                {
                    return Err(
                        "The item or conversation changed. Check it before sending.".to_owned()
                    );
                }
                Ok(match item.due {
                    Some(due) => format!("{}\n\nDue {due}", item.title),
                    None => item.title,
                })
            });
            let prompt = prepare_until(cx.background_executor(), deadline, check)
                .await
                .ok_or("Couldn’t open this item in time. Please try again.")??;
            this.update(cx, |this, cx| {
                if cx.has_global::<crate::Exit>()
                    || Instant::now() >= deadline
                    || this.chats.get(&owner) != Some(&view)
                    || this.roster.get(&owner).and_then(|b| b.session_id) != Some(session)
                    || view.read(cx).submission_generation != generation
                {
                    return Err(format!("{label}’s chat changed. Check it before sending."));
                }
                if this.waiting_for_user(&owner, cx) {
                    return Err(format!(
                        "Answer {label}’s question before sending another request."
                    ));
                }
                view.update(cx, |chat, cx| chat.send_home_item(prompt, &label, cx))?;
                Ok(session)
            })
            .map_err(|e| e.to_string())?
        }))
    }

    /// Start is a direct request from the person. It follows the same
    /// ownership, reporting and execution limits as a request typed in chat.
    pub(crate) fn start_board_task(
        &mut self,
        id: String,
        revision: u64,
        owner: String,
        cx: &mut Context<Self>,
    ) -> Result<vorkui::Task<Result<i64, String>>, String> {
        let bot = self
            .roster
            .get(&owner)
            .ok_or("Choose a current Bot to own this task.")?;
        let label = bot.label();
        let deadline = Instant::now() + PREPARATION_TIMEOUT;
        let ready = self.prepare_recipient(&owner, label.clone(), None, deadline, cx)?;
        let db = self.store.clone();
        Ok(cx.spawn(async move |this, cx| {
            let view = ready.await?;
            let (session, generation) = cx.update(|cx| {
                let chat = view.read(cx);
                (chat.summary.id, chat.submission_generation)
            });
            let task = id.clone();
            let bot = owner.clone();
            let check = cx.background_executor().spawn(async move {
                let folders = locked(&db)?.shared_folders()?;
                folders.first_available()?;
                locked(&db)?.check_task_start(&task, revision, &bot, session)
            });
            prepare_until(cx.background_executor(), deadline, check)
                .await
                .ok_or("Couldn’t check the task and shared folders in time. Please try again.")??;
            this.update(cx, |this, cx| {
                if cx.has_global::<crate::Exit>()
                    || Instant::now() >= deadline
                    || this.chats.get(&owner) != Some(&view)
                    || this.roster.get(&owner).and_then(|b| b.session_id) != Some(session)
                    || view.read(cx).submission_generation != generation
                {
                    return Err(format!(
                        "{label}’s chat changed. Check the task before starting it."
                    ));
                }
                if this.waiting_for_user(&owner, cx) {
                    return Err(format!(
                        "Answer {label}’s open question before starting another task."
                    ));
                }
                view.update(cx, |chat, cx| chat.start_board_task(&id, &label, cx))?;
                Ok(session)
            })
            .map_err(|e| e.to_string())?
        }))
    }

    pub(super) fn send_peer(&mut self, call: Call, sender: &Bot, cx: &mut Context<Self>) {
        let prepared = (|| {
            let source = self.operator_view(&call, cx)?;
            let owner = source.entity_id();
            let source = source.read(cx);
            let target = peers::resolve(
                &self.roster,
                sender,
                call.input["to"].as_str().ok_or("Provide to")?,
            )?;
            peers::prompt(
                sender,
                call.input["message"].as_str().ok_or("Provide message")?,
                call.peer_hop,
            )?;
            let main = self.main_assignment(sender, &target, &call, cx)?;
            if !main && (call.input.get("details").is_some() || call.input.get("ticket").is_some())
            {
                return Err(
                    "Only the main Bot can hand off a ticket or send a separate technical brief"
                        .into(),
                );
            }
            Ok::<_, String>((target, owner, source.submission_generation, main))
        })();
        let (target, owner, generation, main) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let label = target.label();
        let followup = self.chats.get(&target.id).and_then(|view| {
            let chat = view.read(cx);
            (main && chat.turn_in_flight()).then_some(chat.submission_generation)
        });
        let deadline = Instant::now() + PREPARATION_TIMEOUT;
        let ready = match self.prepare_recipient(&target.id, label.clone(), followup, deadline, cx)
        {
            Ok(ready) => ready,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = async {
                let view = ready.await?;

                // Publish the obligation before the provider can see the request.
                // A fast completion and recovery both use this same saved ask.
                let (request, prompt, hop, recipient_generation, was_running, saved) = this
                    .update(cx, |this, cx| {
                        if cx.has_global::<crate::Exit>() || Instant::now() >= deadline {
                            return Err("Recipient preparation ended before sending".into());
                        }
                        let source = this.operator_view(&call, cx)?;
                        if source.entity_id() != owner
                            || source.read(cx).submission_generation != generation
                        {
                            return Err("The sending Bot's turn is no longer authorized".into());
                        }
                        let sender = this
                            .operator_bot(call.session, cx)
                            .ok_or("Sender Bot is unavailable")?;
                        let current_target = this
                            .roster
                            .get(&target.id)
                            .ok_or("Recipient Bot is unavailable")?;
                        if this.main_assignment(sender, current_target, &call, cx)? != main {
                            return Err("The main Bot assignment changed before sending".into());
                        }
                        if this.chats.get(&target.id) != Some(&view)
                            || this.shared_roster.read(cx).removed.contains_key(&target.id)
                        {
                            return Err("Recipient conversation changed before sending".into());
                        }
                        let recipient = view.read(cx);
                        if let Some(generation) = followup
                            && (recipient.submission_generation != generation
                                || !recipient.turn_in_flight())
                        {
                            return Err(
                                "The assignment changed before the follow-up could be sent".into(),
                            );
                        }
                        let request =
                            recipient.peer_request_id(&sender.id, call.request_origin.as_ref())?;
                        let message = call.input["message"].as_str().ok_or("Provide message")?;
                        let ticket=call.input["ticket"].as_str().map(str::to_owned);
                        let (prompt, hop) = if main {
                            let details=call.input["details"].as_str();
                            let brief=ticket.as_ref().map(|id|format!("Your ticket is {id}. Use tasks_read for the requirements and log progress on this ticket.\n{}",details.unwrap_or_default()));
                            peers::request_for_main(
                                sender,
                                message,
                                brief.as_deref().or(details),
                                call.peer_hop,
                                request.clone(),
                                call.request_origin.clone(),
                            )
                        } else {
                            peers::request_for(
                                sender,
                                message,
                                call.peer_hop,
                                request.clone(),
                                call.request_origin.clone(),
                            )
                        }?;
                        let recipient_generation = recipient.submission_generation;
                        let was_running = recipient.turn_in_flight();
                        let session = recipient.summary.id;
                        let from = sender.id.clone();
                        let target_id = target.id.clone();
                        let prepared_request = request.clone();
                        let origin = call.request_origin.clone();
                        let saved = this.shared_roster.update(cx, |shared, cx| {
                            shared.update_roster_for_request(
                                if main { origin.clone() } else { None },
                                move |roster| {
                                    if let Some(bot) = roster.get_mut(&target_id)
                                        && bot.session_id == Some(session)
                                    {
                                        bot.owe_answer_for(
                                            prepared_request.clone(),
                                            &from,
                                            hop,
                                            origin,
                                        );
                                        if let Some(ask) = bot
                                            .asks
                                            .iter_mut()
                                            .find(|ask| ask.id == prepared_request)
                                        {
                                            ask.main_assignment |= main;
                                            if ticket.is_some() {ask.ticket=ticket;}
                                        }
                                    }
                                },
                                cx,
                            )
                        });
                        Ok::<_, String>((
                            request,
                            prompt,
                            hop,
                            recipient_generation,
                            was_running,
                            saved,
                        ))
                    })
                    .map_err(|error| error.to_string())??;
                saved
                    .recv()
                    .await
                    .map_err(|_| "The Bot request was not recorded".to_owned())??;

                let (send_result, receive_result) = async_channel::bounded(1);
                let sent = this
                    .update(cx, |this, cx| {
                        if cx.has_global::<crate::Exit>() || Instant::now() >= deadline {
                            return Err("Recipient preparation ended before sending".into());
                        }
                        let source = this.operator_view(&call, cx)?;
                        if source.entity_id() != owner
                            || source.read(cx).submission_generation != generation
                        {
                            return Err("The sending Bot's turn is no longer authorized".into());
                        }
                        let sender = this
                            .operator_bot(call.session, cx)
                            .ok_or("Sender Bot is unavailable")?;
                        let current_target = this
                            .roster
                            .get(&target.id)
                            .ok_or("Recipient Bot is unavailable")?;
                        if this.main_assignment(sender, current_target, &call, cx)? != main {
                            return Err("The main Bot assignment changed before sending".into());
                        }
                        let shared = this.shared_roster.read(cx);
                        let recorded = shared
                            .committed()
                            .and_then(|roster| roster.get(&target.id))
                            .is_some_and(|bot| {
                                bot.session_id == Some(view.read(cx).summary.id)
                                    && bot.asks.iter().any(|ask| {
                                        ask.id == request
                                            && ask.from == sender.id
                                            && ask.request_origin == call.request_origin
                                    })
                            });
                        if !recorded
                            || this.chats.get(&target.id) != Some(&view)
                            || shared.removed.contains_key(&target.id)
                            || view.read(cx).submission_generation != recipient_generation
                            || view.read(cx).turn_in_flight() != was_running
                        {
                            return Err("Recipient conversation changed before sending".into());
                        }
                        let access = source.read(cx).settings.access;
                        view.update(cx, |view, cx| {
                            view.send_peer_prompt(prompt, hop, access, send_result, cx)
                        })
                    })
                    .map_err(|error| error.to_string())
                    .and_then(|result| result);
                if let Err(error) = sent {
                    // An existing live request may still have earlier work. Only
                    // a newly prepared obligation can be ended by this refusal.
                    if !was_running {
                        let report = format!("(The assignment was not sent: {error})");
                        let _ = this.update(cx, |this, cx| {
                            this.record_peer_reply(&target.id, request.clone(), None, report, cx);
                        });
                    }
                    return Err(error);
                }
                let timer = cx.background_executor().timer(DELIVERY_TIMEOUT);
                let close = receive_result.clone();
                let _timeout = cx.background_executor().spawn(async move {
                    timer.await;
                    close.close();
                });
                let delivered = receive_result.recv().await.unwrap_or_else(|_| {
                    Err(format!(
                        "{label} did not confirm delivery. The message was not resent."
                    ))
                });
                if let Err(error) = delivered {
                    if !was_running {
                        let _ = this.update(cx, |this, cx| {
                            this.close_failed_asks(&target.id, Some(request), cx);
                        });
                    }
                    return Err(error);
                }
                // Settlement may already have happened before its receipt was
                // observed. The saved obligation makes this check idempotent.
                this.update(cx, |this, cx| this.answer_peers(&target.id, cx))
                    .map_err(|error| error.to_string())?;
                Ok(json!({"to":{"id":target.id,"name":label},"accepted":true,"request":request}))
            }
            .await;
            let _ = this.update(cx, |this, cx| this.finish_call(call, result, cx));
        })
        .detach();
    }

    /// Requests change only here, against the latest saved roster.
    fn edit_peer(
        &mut self,
        bot: &str,
        edit: impl FnOnce(&mut Bot) + Send + 'static,
        then: impl FnOnce(&mut Self, &str, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let bot = bot.to_owned();
        let id = bot.clone();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.update_roster(
                move |roster| {
                    if let Some(bot) = roster.get_mut(&id) {
                        edit(bot);
                    }
                },
                cx,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The Bot message was not recorded".into()));
            let _ = this.update(cx, |this, cx| {
                let saved = result.is_ok();
                if let Err(error) = result {
                    this.error = Some(format!("Bot message · {error}"));
                    cx.notify();
                }
                then(this, &bot, saved, cx);
            });
        })
        .detach();
    }

    /// A provider that refuses an assignment leaves no prompt in the chat to
    /// answer from. Its receipt is the only evidence, so close the request
    /// from that. `sent` names a request whose send just failed. Without it,
    /// a missing receipt can still mean the send is being prepared.
    pub(super) fn close_failed_asks(
        &mut self,
        id: &str,
        sent: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .chats
            .get(id)
            .is_none_or(|chat| chat.read(cx).turn_in_flight())
        {
            return;
        }
        let shared = self.shared_roster.read(cx);
        let Some(bot) = shared.committed().and_then(|roster| roster.get(id)) else {
            return;
        };
        let Some(session) = bot.session_id else {
            return;
        };
        let waiting: Vec<_> = bot
            .asks
            .iter()
            .filter(|ask| ask.state == AskState::New)
            .map(|ask| ask.id.clone())
            .collect();
        if waiting.is_empty() {
            return;
        }
        let store = self.store.clone();
        let id = id.to_owned();
        let read = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            let mut failed = Vec::new();
            for request in waiting {
                let reason = match db.bot_peer_request_submission(session, &request)? {
                    Some(receipt) if receipt.outcome.as_deref() == Some("failed") => {
                        receipt.error.unwrap_or_default()
                    }
                    None if sent.as_ref() == Some(&request) => String::new(),
                    _ => continue,
                };
                failed.push((request, reason));
            }
            Ok::<_, String>(failed)
        });
        cx.spawn(async move |this, cx| {
            let failed = read.await;
            let _ = this.update(cx, |this, cx| match failed {
                Ok(failed) => {
                    for (request, reason) in failed {
                        let text = format!("(The assignment was not delivered. {reason})");
                        this.record_peer_reply(&id, request, None, text, cx);
                    }
                }
                Err(error) => {
                    this.error = Some(format!("Bot message · {error}"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Only the app-authored request or its task report can supply a reply.
    pub(super) fn answer_peers(&mut self, id: &str, cx: &mut Context<Self>) {
        let shared = self.shared_roster.read(cx);
        let Some(bot) = shared.committed().and_then(|roster| roster.get(id)) else {
            return;
        };
        if bot.asks.iter().all(|ask| ask.state == AskState::Finished) {
            return;
        }
        let Some(chat) = self.chats.get(id).map(|chat| chat.read(cx)) else {
            return;
        };
        if !chat.can_receive_cards(cx) {
            return;
        }
        let rows = chat.bot_rows(cx);
        let Some(turn) = rows.iter().rposition(|row| row.first && row.is_prompt()) else {
            return;
        };
        let interrupted = rows[turn].role != "bot-system";
        let prompt = if interrupted && chat.answering_peer() {
            // A live message from the user owns the rest of the turn.
            let Some(previous) = rows[..turn]
                .iter()
                .rfind(|row| row.first && row.role == "bot-system")
            else {
                return;
            };
            previous
        } else if interrupted {
            return;
        } else {
            &rows[turn]
        };
        let (request, report) =
            if let Some(origin) = peers::origin(&prompt.text) {
                let Some(request) = origin.request else {
                    return;
                };
                if !bot.asks.iter().any(|ask| {
                    ask.id == request && ask.from == origin.id && ask.state == AskState::New
                }) {
                    return;
                }
                (request, None)
            } else if let Some((request, report)) = bot::tasks::report(&prompt.text) {
                // A fast turn may settle before the accepted batch is saved.
                // The write completion calls us again with the committed results.
                if self.delivering_results.contains(id)
                    || !bot
                        .asks
                        .iter()
                        .any(|ask| ask.id == request && ask.state == AskState::Delegated)
                {
                    return;
                }
                (request.to_owned(), Some(report.to_owned()))
            } else {
                return;
            };
        if interrupted {
            return self.record_peer_reply(
                id,
                request,
                report,
                "(The user continued this turn directly. Their conversation stays here.)".into(),
                cx,
            );
        }
        let said = vorkspace_core::response::last_message(&rows[turn..]);
        let outcome = chat.external_outcome(cx).1;
        let status = outcome.lines().next().unwrap_or_default();
        let completed = matches!(
            chat.turn_state(),
            TurnState::Settled(TurnOutcome::Completed)
        ) && !said.trim().is_empty();
        let text = match chat.turn_state() {
            TurnState::Settled(TurnOutcome::Cancelled) => {
                format!("(The user stopped this turn before it finished.)\n\n{said}")
            }
            TurnState::Settled(TurnOutcome::Completed) | TurnState::Idle
                if !said.trim().is_empty() =>
            {
                said
            }
            _ => format!("(The turn ended without a complete answer. {status})\n\n{said}"),
        };
        let end_row = Some(chat.bot_row_count(cx));
        let revision = chat.loaded_bot_history().map(|(_, revision)| revision);
        self.record_peer_reply_at(
            id,
            request,
            report,
            text,
            vorkspace_core::work::ReplySource {
                end_row,
                revision,
                completed,
            },
            cx,
        );
    }

    pub(super) fn record_peer_reply(
        &mut self,
        id: &str,
        request: String,
        report: Option<String>,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.record_peer_reply_at(id, request, report, text, Default::default(), cx);
    }

    fn record_peer_reply_at(
        &mut self,
        id: &str,
        request: String,
        report: Option<String>,
        text: String,
        source: vorkspace_core::work::ReplySource,
        cx: &mut Context<Self>,
    ) {
        let id = id.to_owned();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.record_reply(id.clone(), request, report, text, source, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("The Bot reply was not saved.".into()));
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.error = Some(format!("Bot message · {error}"));
                    cx.notify();
                    return;
                }
                for asker in this.owed_answers(Some(&id), cx) {
                    this.deliver_peer_answers(&asker, cx);
                }
            });
        })
        .detach();
    }

    /// Who is waiting for an answer that is already written, by any Bot or one.
    fn owed_answers(&self, by: Option<&str>, cx: &App) -> HashSet<String> {
        let shared = self.shared_roster.read(cx);
        shared
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter(|bot| by.is_none_or(|id| bot.id == id))
            .flat_map(|bot| &bot.asks)
            .filter(|ask| ask.pending_answer().is_some())
            .map(|ask| ask.from.clone())
            .collect()
    }

    /// Give an idle Bot the next answer it is owed. A busy or loading chat
    /// calls again when it settles, and so does the turn each answer starts.
    pub(super) fn deliver_peer_answers(&mut self, asker: &str, cx: &mut Context<Self>) {
        self.deliver_peer_answers_for(asker, None, cx);
    }

    fn deliver_peer_answers_for(
        &mut self,
        asker: &str,
        retry: Option<ReportRetry>,
        cx: &mut Context<Self>,
    ) {
        if self.delivering_results.contains(asker) || cx.has_global::<crate::Exit>() {
            return;
        }
        let shared = self.shared_roster.read(cx);
        let Some((sender, request, stage, origin, message)) =
            shared.committed().and_then(|roster| {
                roster.bots.iter().find_map(|bot| {
                    bot.asks
                        .iter()
                        .filter(|ask| ask.from == asker)
                        .find_map(|ask| {
                            let (stage, _) = ask.pending_answer()?;
                            let message = ReportRetry::peer_id(&ask.id, stage);
                            let eligible = match &retry {
                                Some(r) => r.id == message,
                                None => {
                                    !self.unconfirmed_deliveries.contains(&message)
                                        && !shared
                                            .report_retries()
                                            .iter()
                                            .any(|r| r.bot == asker && r.id == message)
                                }
                            };
                            eligible.then(|| {
                                (
                                    bot.id.clone(),
                                    ask.id.clone(),
                                    stage,
                                    ask.request_origin.clone(),
                                    message,
                                )
                            })
                        })
                })
            })
        else {
            return;
        };
        self.ensure_chat(asker, cx);
        if !self.can_take_results(asker, cx) {
            return;
        }
        let Some(chat) = self.chats.get(asker).cloned() else {
            return;
        };
        // Reuse the normal local submission ID across a crash between
        // provider acceptance and saving the updated Bot roster.
        let store = self.store.clone();
        let session = chat.read(cx).summary.id;
        let lookup = message.clone();
        let lookup_request = request.clone();
        let lookup_sender = sender.clone();
        let lookup_asker = asker.to_owned();
        let received = cx
            .background_executor()
            .spawn(async move {
                let previous = if let Some(origin) = origin {
                    locked(&store)?
                        .bot_work_record(&origin, &format!("peer-{lookup_request}"))?
                        .filter(|record| {
                            record.bot_id == lookup_sender
                                && matches!(&record.kind, vorkspace_core::store::BotWorkKind::Peer { request_id, from, .. }
                                    if request_id == &lookup_request && from == &lookup_asker)
                        })
                        .and_then(|record| record.delivery_session)
                } else {
                    None
                };
                prior_report_delivery(&store, session, previous, &lookup)
            });
        self.delivering_results.insert(asker.to_owned());
        let asker = asker.to_owned();
        cx.spawn(async move |this, cx| {
            let accepted = match received.await.map(|delivery| delivery.authorized(retry.as_ref())) {
                Ok(Delivery::Accepted) => true,
                Ok(Delivery::Unconfirmed) if retry.is_none() => {
                    let _ = this.update(cx, |this, cx| {
                        this.delivering_results.remove(&asker);
                        this.unconfirmed_deliveries.insert(message);
                        this.error = Some("Delivery of a previous Bot reply is unclear. Check the chat before sending again.".into());
                        this.deliver_task_results(&asker, cx);
                        this.deliver_peer_answers(&asker, cx);
                        cx.notify();
                    });
                    return;
                }
                Ok(Delivery::Unconfirmed | Delivery::Refused { .. }) => {
                    // A stale click may see a newer receipt from another window.
                    let _ = this.update(cx, |this, cx| this.check_failed_report(asker, message, cx));
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.delivering_results.remove(&asker);
                        this.error = Some(error);
                        cx.notify();
                    });
                    return;
                }
                Ok(Delivery::New) => {
                    let (receipt, accepted) = async_channel::bounded(1);
                    let sent = this.update(cx, |this, cx| {
                        let shared = this.shared_roster.read(cx);
                        let prepared = shared.committed()
                            .filter(|roster| roster.get(&asker).and_then(|b| b.session_id) == Some(session))
                            .map(|roster| prepared_reply(roster, &asker, &sender, &request, stage));
                        let (prompt, hop) = match prepared {
                            Some(Ok(Some(prepared))) => prepared,
                            Some(Err(error)) => {
                                this.error = Some(format!("Bot reply · {error}"));
                                cx.notify();
                                return false;
                            }
                            _ => return false,
                        };
                        retry.as_ref().is_none_or(|r| shared.report_retries().contains(r))
                            && this.chats.get(&asker) == Some(&chat)
                            && !cx.has_global::<crate::Exit>()
                            && this.can_take_results(&asker, cx)
                            && chat.update(cx, |chat, cx| {
                                chat.launch_report(prompt, hop, message.clone(), receipt, cx)
                            })
                    });
                    if matches!(sent, Ok(true)) {
                        if !matches!(accepted.recv().await, Ok(Ok(()))) {
                            let _ = this.update(cx, |this, cx| this.check_failed_report(asker, message, cx));
                            return;
                        }
                        true
                    } else {
                        false
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                if !accepted {
                    this.delivering_results.remove(&asker);
                    return;
                }
                this.edit_peer(
                    &sender,
                    move |bot| bot.answer_received(&request, stage),
                    move |this, _, saved, cx| {
                        this.delivering_results.remove(&asker);
                        if saved {
                            this.deliver_task_results(&asker, cx);
                            this.deliver_peer_answers(&asker, cx);
                        }
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    /// Turns can end while the app is closed. Opening the chat answers for them.
    pub(super) fn recover_peer_answers(&mut self, cx: &mut Context<Self>) {
        if turn_driver::startup_error(cx).is_some() {
            return;
        }
        let shared = self.shared_roster.read(cx);
        let active: HashSet<_> = turn_driver::active(cx)
            .into_iter()
            .map(|run| run.session)
            .collect();
        let prepared: Vec<_> = shared
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter_map(|bot| bot.session_id.map(|session| (bot, session)))
            .filter(|(_, session)| !active.contains(session))
            .flat_map(|(bot, session)| {
                bot.asks
                    .iter()
                    .filter(|ask| ask.state == AskState::New)
                    .map(move |ask| (bot.id.clone(), session, ask.id.clone()))
            })
            .collect();
        let owing: Vec<_> = shared
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter(|bot| bot.asks.iter().any(|ask| ask.state != AskState::Finished))
            .map(|bot| bot.id.clone())
            .collect();
        if !prepared.is_empty() {
            let store = self.store.clone();
            let read = cx.background_executor().spawn(async move {
                prepared
                    .into_iter()
                    .map(|(bot, session, request)| {
                        let result = locked(&store)
                            .and_then(|store| recovered_peer_reply(&store, session, &request));
                        (bot, session, request, result)
                    })
                    .collect::<Vec<_>>()
            });
            cx.spawn(async move |this, cx| {
                let recovered = read.await;
                let _ = this.update(cx, |this, cx| {
                    let active: HashSet<_> = turn_driver::active(cx)
                        .into_iter()
                        .map(|run| run.session)
                        .collect();
                    for (bot, session, request, result) in recovered {
                        if active.contains(&session) {
                            continue;
                        }
                        let current =
                            this.shared_roster
                                .read(cx)
                                .committed()
                                .and_then(|roster| roster.get(&bot))
                                .is_some_and(|bot| {
                                    bot.session_id == Some(session)
                                        && bot.asks.iter().any(|ask| {
                                            ask.id == request && ask.state == AskState::New
                                        })
                                });
                        if !current {
                            continue;
                        }
                        match result {
                            Ok(Some((text, end))) => this.record_peer_reply_at(
                                &bot,
                                request,
                                None,
                                text,
                                vorkspace_core::work::ReplySource {
                                    end_row: end,
                                    ..Default::default()
                                },
                                cx,
                            ),
                            Ok(None) => {}
                            Err(error) => {
                                this.error = Some(format!("Bot reply recovery · {error}"));
                                cx.notify();
                            }
                        }
                    }
                });
            })
            .detach();
        }
        for bot in owing {
            self.ensure_chat(&bot, cx);
        }
        for asker in self.owed_answers(None, cx) {
            self.deliver_peer_answers(&asker, cx);
        }
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;
    use std::{
        path::Path,
        sync::{Arc, Mutex},
    };
    use vorkspace_core::store::{Store, SubmissionInput};

    #[test]
    fn a_stalled_folder_check_cannot_send_after_the_preparation_deadline() {
        let mut cx = vorkui::TestAppContext::new();
        let executor = cx.background_executor();
        let (finish, waiting) = async_channel::bounded::<()>(1);
        let (result, received) = async_channel::bounded(1);
        let deadline = Instant::now() + PREPARATION_TIMEOUT;
        executor
            .clone()
            .spawn(async move {
                let checked = prepare_until(&executor, deadline, waiting.recv()).await;
                result.try_send(checked).unwrap();
            })
            .detach();
        cx.run_until_parked();
        assert!(received.is_empty());
        cx.advance_clock(PREPARATION_TIMEOUT);
        cx.run_until_parked();
        assert!(received.try_recv().unwrap().is_none());
        assert!(finish.try_send(()).is_err());
    }

    fn fixture() -> (Database, i64, i64) {
        let store = Store::test(Path::new(":memory:")).unwrap();
        let previous = store.create("codex", "/project").unwrap().id;
        let current = store.create("codex", "/project").unwrap().id;
        (Arc::new(Mutex::new(store)), previous, current)
    }

    fn origin(message: &str) -> bot::RequestOrigin {
        bot::RequestOrigin {
            session: 7,
            message_id: message.into(),
        }
    }

    #[test]
    fn reply_status_includes_only_outstanding_named_work_for_the_same_human_request() {
        let mut first = Bot {
            id: bot::new_id(),
            name: "First".into(),
            ..Bot::default()
        };
        let mut second = Bot {
            id: bot::new_id(),
            name: "Second".into(),
            ..Bot::default()
        };
        first.owe_answer_for("done".into(), "chief", 1, Some(origin("one")));
        first.answer_ask("done", None, "Verified report");
        first.asks[0].main_assignment = true;
        second.owe_answer_for("pending".into(), "chief", 1, Some(origin("one")));
        second.owe_answer_for("private".into(), "chief", 1, Some(origin("two")));
        second.owe_answer_for("other-caller".into(), "another", 1, Some(origin("one")));
        let first_id = first.id.clone();
        let mut roster = bot::Roster::default();
        roster.bots = vec![first, second];
        let (prompt, _) = prepared_reply(&roster, "chief", &first_id, "done", AskState::Finished)
            .unwrap()
            .unwrap();
        assert!(peers::for_main(&prompt));
        assert_eq!(peers::presentation(&prompt).unwrap().1, "Verified report");
        assert!(prompt.contains("Second") && prompt.contains("awaiting report"));
        assert!(!prompt.contains("private") && !prompt.contains("other-caller"));
        assert!(prompt.contains("\"outstanding\":1"));
        roster.bots[1].asks.clear();
        let (updated, _) = prepared_reply(&roster, "chief", &first_id, "done", AskState::Finished)
            .unwrap()
            .unwrap();
        assert!(updated.contains("\"outstanding\":0"));
        assert!(
            !sibling_status(&roster, "chief", "done", AskState::Finished, None)
                .contains("\"outstanding\":0")
        );
    }

    fn complete_peer_report(store: &Store, session: i64, request: &str, message: &str) {
        use vorkspace_core::{
            agent::{Settings, TurnInfo},
            transcript::Row,
        };
        let prompt = peers::request_for(
            &Bot::default(),
            "Assigned work",
            0,
            request.into(),
            Some(origin("one")),
        )
        .unwrap()
        .0;
        let attempt = format!("attempt-{message}");
        store
            .reserve_local_submission(
                session,
                SubmissionInput {
                    attempt_id: attempt.clone(),
                    user_turn_id: message.into(),
                    payload_json: "{}".into(),
                    user_turn: Some(
                        json!({"id":message,"role":"user","text":prompt,"internal":true}),
                    ),
                },
            )
            .unwrap();
        let source = store.test_source(session).unwrap();
        store.dispatch_submission(&source, &attempt).unwrap();
        let mut writer = store.start_turn_history(session).unwrap();
        let settings = Settings {
            internal_message: true,
            ..Default::default()
        };
        store
            .write_turn_rows(
                session,
                0,
                &[
                    Row {
                        role: "bot-system".into(),
                        text: prompt,
                        first: true,
                        sent_at: None,
                    },
                    Row {
                        role: "assistant".into(),
                        text: "Exact peer report".into(),
                        first: true,
                        sent_at: None,
                    },
                ],
                Some(vorkspace_core::store::Prompt::Initial {
                    source: &source,
                    attempt: &attempt,
                    title: None,
                    settings: &settings,
                    receipt: &TurnInfo::default(),
                }),
                &mut writer,
            )
            .unwrap();
        store
            .settle_local_submission(&attempt, "completed", None)
            .unwrap();
    }

    #[test]
    fn recovery_uses_the_indexed_live_input_and_pinned_report_after_a_later_turn() {
        let (store, session, _) = fixture();
        let db = locked(&store).unwrap();
        complete_peer_report(&db, session, "peer-request", "different-live-input-id");
        let receipt = db
            .bot_peer_request_submission(session, "peer-request")
            .unwrap()
            .unwrap();
        assert_eq!(receipt.user_turn_id, "different-live-input-id");
        assert_eq!(
            recovered_peer_reply(&db, session, "peer-request")
                .unwrap()
                .unwrap()
                .0,
            "Exact peer report"
        );
        db.deliver_test_prompt(session, 2, "later", "Private unrelated conversation")
            .unwrap();
        let recovered = recovered_peer_reply(&db, session, "peer-request")
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(recovered, "Exact peer report");
        assert!(!recovered.contains("Private"));
    }

    #[test]
    fn indexed_recovery_does_not_finish_an_enclosing_turn_from_a_live_input_receipt() {
        let (store, session, _) = fixture();
        let db = locked(&store).unwrap();
        complete_peer_report(&db, session, "peer-request", "live-input-id");
        db.reserve_local_submission(
            session,
            SubmissionInput {
                attempt_id: "active-turn".into(),
                user_turn_id: "enclosing-turn".into(),
                payload_json: "{}".into(),
                user_turn: Some(
                    json!({"id":"enclosing-turn","role":"user","text":"Still running"}),
                ),
            },
        )
        .unwrap();
        assert!(
            recovered_peer_reply(&db, session, "peer-request")
                .unwrap()
                .is_none()
        );
        db.settle_local_submission("active-turn", "failed", Some("Before sending".into()))
            .unwrap();
        assert_eq!(
            recovered_peer_reply(&db, session, "peer-request")
                .unwrap()
                .unwrap()
                .0,
            "Exact peer report"
        );
    }

    #[test]
    fn a_persisted_prepared_ask_survives_reopen_and_reports_missing_delivery_without_replay() {
        let (store, session, _) = fixture();
        let db = locked(&store).unwrap();
        let sender_session = db.create("codex", "/project").unwrap().id;
        let sender = Bot {
            id: bot::new_id(),
            session_id: Some(sender_session),
            ..Bot::default()
        };
        let mut worker = Bot {
            id: bot::new_id(),
            session_id: Some(session),
            ..Bot::default()
        };
        worker.owe_answer_for(
            "prepared".into(),
            &sender.id,
            1,
            Some(bot::RequestOrigin {
                session: sender_session,
                message_id: "human".into(),
            }),
        );
        let worker_id = worker.id.clone();
        let mut roster = bot::Roster::default();
        roster.bots = vec![sender, worker];
        roster.save(&db).unwrap();
        let reopened = Store::test(db.database_path()).unwrap();
        let saved = bot::Roster::load(&reopened).unwrap();
        assert_eq!(saved.get(&worker_id).unwrap().asks[0].state, AskState::New);
        let (report, end) = recovered_peer_reply(&reopened, session, "prepared")
            .unwrap()
            .unwrap();
        assert!(report.contains("no confirmed delivery") && report.contains("not resent"));
        assert!(end.is_none());
        assert!(reopened.local_submissions(session).unwrap().is_empty());
    }

    #[test]
    fn recipient_reset_does_not_repeat_an_accepted_peer_reply_or_acknowledgement() {
        for message in ["peer-request-answer", "peer-request-started"] {
            let (store, previous, current) = fixture();
            locked(&store)
                .unwrap()
                .deliver_test_prompt(previous, 0, message, "Reply")
                .unwrap();
            assert_eq!(
                prior_report_delivery(&store, current, Some(previous), message).unwrap(),
                Delivery::Accepted
            );
            assert!(
                locked(&store)
                    .unwrap()
                    .local_submission_by_message(current, message)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn recipient_reset_does_not_retry_an_uncertain_peer_effect() {
        let (store, previous, current) = fixture();
        let db = locked(&store).unwrap();
        db.reserve_local_submission(
            previous,
            SubmissionInput {
                attempt_id: "uncertain-peer-attempt".into(),
                user_turn_id: "peer-request-answer".into(),
                payload_json: "{}".into(),
                user_turn: Some(json!({"id":"peer-request-answer","role":"user","text":"Reply"})),
            },
        )
        .unwrap();
        db.dispatch_local_submission("uncertain-peer-attempt")
            .unwrap();
        drop(db);
        assert_eq!(
            prior_report_delivery(&store, current, Some(previous), "peer-request-answer").unwrap(),
            Delivery::Unconfirmed
        );
        assert!(
            locked(&store)
                .unwrap()
                .local_submission_by_message(current, "peer-request-answer")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_failed_peer_send_cannot_move_to_a_replacement_chat_or_override_its_receipt() {
        let (store, previous, current) = fixture();
        let db = locked(&store).unwrap();
        db.reserve_local_submission(
            previous,
            SubmissionInput {
                attempt_id: "failed-peer-attempt".into(),
                user_turn_id: "peer-request-answer".into(),
                payload_json: "{}".into(),
                user_turn: Some(json!({"id":"peer-request-answer","role":"user","text":"Reply","internal":true})),
            },
        )
        .unwrap();
        db.settle_local_submission(
            "failed-peer-attempt",
            "failed",
            Some("Before sending".into()),
        )
        .unwrap();
        drop(db);
        assert_eq!(
            prior_report_delivery(&store, current, Some(previous), "peer-request-answer").unwrap(),
            Delivery::Unconfirmed
        );
        let db = locked(&store).unwrap();
        db.deliver_test_prompt(current, 0, "peer-request-answer", "Reply")
            .unwrap();
        drop(db);
        assert_eq!(
            prior_report_delivery(&store, current, Some(previous), "peer-request-answer").unwrap(),
            Delivery::Accepted
        );
    }
}
