use super::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use vorkspace_core::bot::{bridge::Call, peers};

type ChatPreparation = Result<Entity<Conversation>, String>;
pub(super) type ChatReady = async_channel::Sender<ChatPreparation>;

const PREPARATION_TIMEOUT: Duration = Duration::from_secs(10);
const DELIVERY_TIMEOUT: Duration = Duration::from_secs(35);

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

                let (send_result, receive_result) = async_channel::bounded(1);
                this.update(cx, |this, cx| {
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
                    let (prompt, hop) = peers::prompt(
                        sender,
                        call.input["message"].as_str().ok_or("Provide message")?,
                        call.peer_hop,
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
                    })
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
                Ok(json!({"to":{"id":target.id,"name":label},"accepted":true}))
            }
            .await;
            let _ = this.update(cx, |this, cx| this.finish_call(call, result, cx));
        })
        .detach();
    }
}
