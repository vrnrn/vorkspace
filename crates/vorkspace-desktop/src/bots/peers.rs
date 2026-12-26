use super::*;
use crate::conversation::TurnState;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use vorkspace_core::bot::{AskState, bridge::Call, peers};
use vorkspace_runtime::runtime::TurnOutcome;

type ChatPreparation = Result<Entity<Conversation>, String>;
pub(super) type ChatReady = async_channel::Sender<ChatPreparation>;

const PREPARATION_TIMEOUT: Duration = Duration::from_secs(10);
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(35);

/// A known failure before acceptance is retryable. Uncertain input must
/// neither be counted as received nor sent to the provider again.
pub(super) fn prior_delivery(
    store: &Database,
    session: i64,
    message: &str,
) -> Result<Option<bool>, String> {
    let Some((receipt, _)) = locked(store)?.local_submission_by_message(session, message)? else {
        return Ok(Some(false));
    };
    Ok(match receipt.outcome.as_deref() {
        Some("completed" | "interrupted") => Some(true),
        Some("failed") => Some(false),
        _ if receipt.phase == "accepted" => Some(true),
        _ => None,
    })
}

impl Bots {
    pub(crate) fn calling_view(&self, session: i64, cx: &App) -> Option<Entity<Conversation>> {
        self.notification_entity(session, cx)
    }

    pub(super) fn list_peers(&self, caller: &str, cx: &App) -> Value {
        json!({"bots": self.roster.bots.iter().filter(|bot| bot.id != caller).map(|bot| {
            let status = self.activity(&bot.id, cx);
            json!({"id":bot.id,"name":bot.label(),"status":status})
        }).collect::<Vec<_>>()})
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
            Ok::<_, String>((target, owner, source.submission_generation))
        })();
        let (target, owner, generation) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return self.finish_call(call, Err(error), cx),
        };
        let label = target.label();
        let (opened, waiting) = if let Some(view) = self.chats.get(&target.id) {
            (Some(view.clone()), None)
        } else {
            if self.loading_chats.contains(&target.id)
                || self.awaiting_creation.contains(&target.id)
            {
                return self.finish_call(
                    call,
                    Err(format!("{label} is still opening its conversation")),
                    cx,
                );
            }
            let (ready, waiting) = async_channel::bounded(1);
            self.load_bot_chat(&target.id, Some(ready), cx);
            (None, Some(waiting))
        };
        let deadline = Instant::now() + PREPARATION_TIMEOUT;
        cx.spawn(async move |this, cx| {
            let result = async {
                let (view, opening) = match (opened, waiting) {
                    (Some(view), _) => (view, false),
                    (_, Some(waiting)) => {
                        let timer = cx
                            .background_executor()
                            .timer(deadline.saturating_duration_since(Instant::now()));
                        let close = waiting.clone();
                        let _timeout = cx.background_executor().spawn(async move {
                            timer.await;
                            close.close();
                        });
                        let view = waiting
                            .recv()
                            .await
                            .map_err(|_| format!("{label} could not open its conversation"))??;
                        (view, true)
                    }
                    _ => return Err("Recipient conversation is unavailable".into()),
                };

                let (loaded, watch) = this
                    .update(cx, |_, cx| {
                        let status = view.read(cx).peer_configuration_status();
                        let watch = (status.is_none() && opening).then(|| {
                            let (ready, loaded) = async_channel::bounded(1);
                            let watch = cx.observe(&view, move |_, view, cx| {
                                if let Some(result) = view.read(cx).peer_configuration_status() {
                                    let _ = ready.try_send(result);
                                }
                            });
                            (loaded, watch)
                        });
                        (status, watch)
                    })
                    .map_err(|error| error.to_string())?;
                if let Some(loaded) = loaded {
                    loaded?;
                } else if let Some((loaded, _watch)) = watch {
                    let timer = cx
                        .background_executor()
                        .timer(deadline.saturating_duration_since(Instant::now()));
                    let close = loaded.clone();
                    let _timeout = cx.background_executor().spawn(async move {
                        timer.await;
                        close.close();
                    });
                    loaded
                        .recv()
                        .await
                        .map_err(|_| format!("{label} could not load its conversation"))??;
                } else {
                    return Err(format!("{label} is still opening its conversation"));
                }

                let from = this
                    .read_with(cx, |this, cx| {
                        this.operator_bot(call.session, cx)
                            .map(|bot| bot.id.clone())
                    })
                    .map_err(|error| error.to_string())?
                    .ok_or("Sender Bot is unavailable")?;
                let (send_result, receive_result) = async_channel::bounded(1);
                let request = this
                    .update(cx, |this, cx| {
                        if cx.has_global::<crate::Exit>() {
                            return Err("The app is quitting before delivery".into());
                        }
                        if Instant::now() >= deadline {
                            return Err("Recipient preparation timed out before sending".into());
                        }
                        let source = this.operator_view(&call, cx)?;
                        if source.entity_id() != owner
                            || source.read(cx).submission_generation != generation
                        {
                            return Err("The sending Bot's turn is no longer authorized".into());
                        }
                        let source = source.read(cx);
                        let sender = this
                            .operator_bot(call.session, cx)
                            .ok_or("Sender Bot is unavailable")?;
                        let request = view.read(cx).peer_request_id(&sender.id)?;
                        let (prompt, hop) = peers::request(
                            sender,
                            call.input["message"].as_str().ok_or("Provide message")?,
                            call.peer_hop,
                            request.clone(),
                        )?;
                        let access = source.settings.access;
                        if this.chats.get(&target.id) != Some(&view)
                            || this.roster.get(&target.id).is_none()
                            || this.shared_roster.read(cx).removed.contains_key(&target.id)
                        {
                            return Err("Recipient conversation changed before sending".into());
                        }
                        view.update(cx, |view, cx| {
                            view.send_peer_prompt(prompt, hop, access, send_result, cx)
                        })?;
                        Ok::<_, String>(request)
                    })
                    .map_err(|error| error.to_string())??;

                let timer = cx.background_executor().timer(DELIVERY_TIMEOUT);
                let close = receive_result.clone();
                let _timeout = cx.background_executor().spawn(async move {
                    timer.await;
                    close.close();
                });
                receive_result.recv().await.map_err(|_| {
                    format!("{label} did not confirm delivery. The message was not resent.")
                })??;
                this.update(cx, |this, cx| {
                    let hop = call.peer_hop + 1;
                    let request = request.clone();
                    this.edit_peer(
                        &target.id,
                        move |bot| bot.owe_answer(request, &from, hop),
                        // A short turn can end before this is saved.
                        |this, bot, saved, cx| {
                            if saved {
                                this.answer_peers(bot, cx)
                            }
                        },
                        cx,
                    );
                })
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
        let said = tasks::last_message(&rows[turn..]);
        let outcome = chat.external_outcome(cx).1;
        let status = outcome.lines().next().unwrap_or_default();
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
        self.record_peer_reply(id, request, report, text, cx);
    }

    pub(super) fn record_peer_reply(
        &mut self,
        id: &str,
        request: String,
        report: Option<String>,
        text: String,
        cx: &mut Context<Self>,
    ) {
        self.edit_peer(
            id,
            move |bot| bot.answer_ask(&request, report.as_deref(), text.trim()),
            |this, bot, saved, cx| {
                if !saved {
                    return;
                }
                for asker in this.owed_answers(Some(bot), cx) {
                    this.deliver_peer_answers(&asker, cx);
                }
            },
            cx,
        );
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
        if self.delivering_results.contains(asker) || cx.has_global::<crate::Exit>() {
            return;
        }
        let shared = self.shared_roster.read(cx);
        let Some((sender, request, stage, prepared)) = shared.committed().and_then(|roster| {
            roster.bots.iter().find_map(|bot| {
                let ask = bot.asks.iter().find(|ask| {
                    ask.from == asker
                        && ask.pending_answer().is_some()
                        && !self.unconfirmed_deliveries.contains(&ask.id)
                })?;
                let (stage, text) = ask.pending_answer()?;
                Some((
                    bot.id.clone(),
                    ask.id.clone(),
                    stage,
                    peers::reply(bot, text, ask.hop, Some(ask.id.clone())),
                ))
            })
        }) else {
            return;
        };
        self.ensure_chat(asker, cx);
        if !self.can_take_results(asker, cx) {
            return;
        }
        let Some(chat) = self.chats.get(asker).cloned() else {
            return;
        };
        let (prompt, hop) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.error = Some(format!("Bot message · {error}"));
                return cx.notify();
            }
        };
        // Reuse the normal local submission ID across a crash between
        // provider acceptance and saving the updated Bot roster.
        let phase = if stage == AskState::Delegated {
            "started"
        } else {
            "answer"
        };
        let message = format!("peer-{request}-{phase}");
        let store = self.store.clone();
        let session = chat.read(cx).summary.id;
        let lookup = message.clone();
        let received = cx
            .background_executor()
            .spawn(async move { prior_delivery(&store, session, &lookup) });
        self.delivering_results.insert(asker.to_owned());
        let asker = asker.to_owned();
        cx.spawn(async move |this, cx| {
            let accepted = match received.await {
                Ok(Some(true)) => true,
                Ok(None) => {
                    let _ = this.update(cx, |this, cx| {
                        this.delivering_results.remove(&asker);
                        this.unconfirmed_deliveries.insert(request.clone());
                        this.error = Some("Delivery of a previous Bot reply is unclear. Check the chat before sending again.".into());
                        this.deliver_peer_answers(&asker, cx);
                        cx.notify();
                    });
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
                Ok(Some(false)) => {
                    let (receipt, accepted) = async_channel::bounded(1);
                    let sent = this.update(cx, |this, cx| {
                        let current = this
                            .shared_roster
                            .read(cx)
                            .committed()
                            .and_then(|roster| roster.get(&sender));
                        let owed = current.is_some_and(|bot| {
                            bot.asks.iter().any(|ask| {
                                ask.id == request
                                    && ask.from == asker
                                    && ask.pending_answer().is_some_and(|(next, _)| next == stage)
                            })
                        });
                        owed && this.chats.get(&asker) == Some(&chat)
                            && !cx.has_global::<crate::Exit>()
                            && this.can_take_results(&asker, cx)
                            && chat.update(cx, |chat, cx| {
                                chat.launch_report(prompt, hop, message, receipt, cx)
                            })
                    });
                    matches!(sent, Ok(true)) && matches!(accepted.recv().await, Ok(Ok(())))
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
        let shared = self.shared_roster.read(cx);
        let owing: Vec<_> = shared
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter(|bot| bot.asks.iter().any(|ask| ask.state != AskState::Finished))
            .map(|bot| {
                (
                    bot.id.clone(),
                    bot.asks
                        .iter()
                        .any(|ask| ask.asked_at.is_some() && ask.state != AskState::Finished),
                )
            })
            .collect();
        for (bot, legacy) in owing {
            if legacy {
                self.edit_peer(
                    &bot,
                    |owner| {
                        for ask in &mut owner.asks {
                            ask.close_unlinked();
                        }
                    },
                    |this, bot, saved, cx| {
                        if saved {
                            for asker in this.owed_answers(Some(bot), cx) {
                                this.deliver_peer_answers(&asker, cx);
                            }
                        }
                    },
                    cx,
                );
            }
            self.ensure_chat(&bot, cx);
        }
        for asker in self.owed_answers(None, cx) {
            self.deliver_peer_answers(&asker, cx);
        }
    }
}
