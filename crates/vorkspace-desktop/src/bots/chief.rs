//! The main Bot is a role of one normal chat, selected by workspace ID.
use super::*;
use serde_json::{Value, json};
use vorkspace_core::bot::{bridge::Call, peers};

pub(super) fn delegate_access(settings: &Settings) -> Option<AccessMode> {
    settings.usage_limit.is_none().then_some(if settings.plan {
        AccessMode::ReadOnly
    } else {
        settings.access
    })
}

impl Bots {
    pub(crate) fn set_main_bot(&mut self, main: Option<String>, cx: &mut Context<Self>) {
        if self.main_bot == main {
            return;
        }
        let previous = std::mem::replace(&mut self.main_bot, main);
        for id in previous.iter().chain(self.main_bot.iter()) {
            if let Some(view) = self.chats.get(id) {
                let leads = self.leads(id);
                view.update(cx, |chat, _| chat.set_main_bot(leads));
            }
        }
        cx.notify();
    }

    /// Whether this Bot speaks for its own team.
    pub(super) fn leads(&self, id: &str) -> bool {
        self.roster.leads(id, self.main_bot.as_deref())
    }

    fn direct_main_request(&self, bot: &Bot, call: &Call) -> bool {
        self.leads(&bot.id)
            && bot.session_id == Some(call.session)
            && call.peer_request.is_none()
            && call
                .request_origin
                .as_ref()
                .is_some_and(|origin| origin.valid() && origin.session == call.session)
    }

    pub(super) fn main_action(&mut self, call: Call, bot_id: String, cx: &mut Context<Self>) {
        if !self
            .roster
            .get(&bot_id)
            .is_some_and(|bot| self.direct_main_request(bot, &call))
        {
            return self.finish_call(
                call,
                Err("Only your main Bot can do that in response to your own request".into()),
                cx,
            );
        }
        let home = (call.action == "home.add_item").then(|| self.shared_roster.clone());
        let reply = call.reply.clone();
        let saved = self.shared_roster.update(cx, |shared, cx| {
            shared.publish_main_action(bot_id, call, cx)
        });
        cx.spawn(async move |this, cx| {
            let result = saved.recv().await.unwrap_or_else(|_| {
                Err(
                    "The app could not confirm the change. Check its status before continuing."
                        .into(),
                )
            });
            if result.is_ok() {
                if let Some(shared) = home {
                    cx.update(|cx| shared.update(cx, |_, cx| cx.emit(DashboardChanged::Home)));
                } else {
                    let _ = this.update(cx, |this, cx| {
                        this.sync_shared_roster(cx);
                        this.changed(cx);
                    });
                }
            }
            let _ = reply.send(result);
        })
        .detach();
    }

    pub(super) fn list_peers(
        &self,
        caller: &str,
        sender_access: AccessMode,
        saved: &HashMap<i64, Option<AccessMode>>,
        cx: &App,
    ) -> Value {
        let Some(roster) = self.shared_roster.read(cx).committed() else {
            return json!({"bots":[]});
        };
        let team = self.shared_roster.read(cx).team();
        let main = self.main_bot.as_deref();
        let size = team.size(roster, roster.lead_of(caller, main));
        let describe = |bot: &Bot| {
            let status = self.activity(&bot.id, cx);
            let access = if let Some(view) = self.chats.get(&bot.id) {
                let chat = view.read(cx);
                (chat.summary.id == bot.session_id.unwrap_or_default()
                    && chat.settings.usage_limit.is_none())
                .then(|| chat.bot_effective_access())
            } else if let Some(id) = bot.session_id {
                saved.get(&id).copied().flatten()
            } else if let Some(initial) = &bot.initial_configuration {
                delegate_access(&initial.settings)
            } else {
                let provider = self
                    .prefs
                    .default_provider
                    .as_deref()
                    .and_then(Kind::parse)
                    .unwrap_or(Kind::Codex);
                Some(super::roster::initial_access(&self.prefs, provider))
            };
            let eligible = status == "idle"
                && sender_access != AccessMode::ReadOnly
                && access.is_some_and(|mode| sender_access.permits(mode));
            json!({
                "id":bot.id, "name":bot.label(), "status":status,
                "specialty":bot.specialty,
                "canDelegate":eligible,
            })
        };
        let others: Vec<_> = roster
            .members(roster.team_id(caller))
            .filter(|bot| bot.id != caller)
            .map(describe)
            .collect();
        let mut result = json!({"bots":others});
        if roster.leads(caller, main) {
            let leads: Vec<_> = roster
                .bots
                .iter()
                .filter(|bot| !roster.same_team(caller, &bot.id) && roster.leads(&bot.id, main))
                .map(|bot| {
                    let mut lead = describe(bot);
                    lead["team"] = roster.team_label(roster.team_id(&bot.id)).into();
                    lead
                })
                .collect();
            if !leads.is_empty() {
                result["otherTeams"] = leads.into();
            }
            let pending: Vec<_> = team
                .proposals
                .iter()
                .filter(|p| p.candidate.created_by.as_deref() == Some(caller))
                .map(|p| p.candidate.label())
                .collect();
            result["team"] = json!({"headcount":size.headcount,"budget":size.budget,
                "pending":pending,"recentDecisions":team.history});
        }
        result
    }

    pub(super) fn main_assignment(
        &self,
        sender: &Bot,
        target: &Bot,
        call: &Call,
        cx: &App,
    ) -> Result<bool, String> {
        if self.waiting_for_user(&target.id, cx) {
            return Err("That Bot is waiting for the user's reply".into());
        }
        if !self.roster.same_team(&sender.id, &target.id) {
            // Leads can pass word between teams. Nobody is assigned work there.
            return if !self.leads(&target.id) {
                Err("That Bot is on another team".into())
            } else if !self.direct_main_request(sender, call) {
                Err("Only message another team when the user asks for it in your own chat".into())
            } else {
                Ok(false)
            };
        }
        if !self.leads(&sender.id) {
            return Ok(false);
        }
        if !self.direct_main_request(sender, call) || self.waiting_for_user(&sender.id, cx) {
            return Err("Delegate work from a confirmed request in your own chat".into());
        }
        let roster = self
            .shared_roster
            .read(cx)
            .committed()
            .ok_or("Bot list unavailable")?;
        let current = roster
            .get(&target.id)
            .ok_or("That Bot is no longer available")?;
        roster
            .get(&sender.id)
            .ok_or("Your Bot is no longer available")?;
        if self.activity(&target.id, cx) != "idle" {
            let followup = self.chats.get(&target.id).is_some_and(|view| {
                view.read(cx)
                    .main_peer_followup_request(&sender.id, call.request_origin.as_ref(), cx)
                    .is_some_and(|request| {
                        current.asks.iter().any(|ask| {
                            ask.id == request
                                && ask.from == sender.id
                                && ask.main_assignment
                                && ask.state == vorkspace_core::bot::AskState::New
                                && ask.request_origin == call.request_origin
                        })
                    })
            });
            if !followup {
                return Err("This Bot is busy. Leave its current conversation alone.".into());
            }
        }
        Ok(true)
    }

    /// Any open decision in this Bot's chat, not only a question.
    pub(super) fn needs_decision(&self, id: &str, cx: &App) -> bool {
        let shared = self.shared_roster.read(cx);
        shared
            .committed()
            .and_then(|roster| roster.get(id))
            .and_then(|bot| bot.session_id)
            .is_some_and(|session| shared.decisions().any(|d| d.session == session))
    }

    pub(super) fn waiting_for_user(&self, id: &str, cx: &App) -> bool {
        let shared = self.shared_roster.read(cx);
        shared
            .committed()
            .and_then(|roster| roster.get(id))
            .and_then(|bot| bot.session_id)
            .is_some_and(|session| shared.questions().contains_key(&session))
    }

    pub(super) fn refresh_main_question(&mut self, id: &str, session: i64, cx: &mut Context<Self>) {
        if !self.waiting_for_user(id, cx) {
            return;
        }
        let id = id.to_owned();
        let refreshed = self
            .shared_roster
            .update(cx, |shared, cx| shared.refresh_question(session, cx));
        cx.spawn(async move |this, cx| {
            let result = refreshed.recv().await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(true))
                    if this
                        .roster
                        .get(&id)
                        .is_some_and(|b| b.session_id == Some(session)) =>
                {
                    this.deliver_task_results(&id, cx);
                    this.deliver_peer_answers(&id, cx);
                    this.changed(cx);
                }
                Ok(Err(error)) => {
                    this.error = Some(error);
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    /// Failures stay visible while related work is running. A decision has
    /// already raised its own notice, which says what is needed.
    pub(super) fn quiet_completion(&self, id: &str, chat: &Conversation, cx: &App) -> bool {
        if chat.turn_state()
            != crate::conversation::TurnState::Settled(
                vorkspace_runtime::runtime::TurnOutcome::Completed,
            )
        {
            return false;
        }
        if self.needs_decision(id, cx) {
            return true;
        }
        let Some(row) = chat
            .bot_rows(cx)
            .iter()
            .rev()
            .find(|r| r.first && r.is_prompt())
        else {
            return false;
        };
        let Some(roster) = self.shared_roster.read(cx).committed() else {
            return false;
        };
        quiet_progress(roster, id, self.leads(id), row, chat.accepted_bot_message())
    }
}

fn quiet_progress(
    roster: &Roster,
    id: &str,
    main: bool,
    prompt: &vorkspace_core::transcript::Row,
    accepted: Option<&str>,
) -> bool {
    let Some(owner) = roster.get(id) else {
        return false;
    };
    let internal = prompt.role == "bot-system";
    if internal && (peers::from_main(&prompt.text) || bot::tasks::for_main(&prompt.text)) {
        return true;
    }
    // A teammate's session report goes back to Chief. Suppress the intermediate
    // completion in that Bot's chat even when its original request has settled.
    if internal && let Some((request, _)) = bot::tasks::report(&prompt.text) {
        return owner
            .asks
            .iter()
            .any(|ask| ask.main_assignment && ask.id == request);
    }
    if !main {
        return false;
    }
    let peer = internal.then(|| peers::origin(&prompt.text)).flatten();
    let origin = if internal {
        peer.as_ref()
            .and_then(|p| p.request_origin.clone())
            .or_else(|| bot::tasks::request_origin(&prompt.text))
    } else {
        owner
            .session_id
            .zip(accepted)
            .map(|(session, message)| bot::RequestOrigin {
                session,
                message_id: message.to_owned(),
            })
    };
    let Some(origin) = origin.filter(bot::RequestOrigin::valid) else {
        return false;
    };
    let reply = peer.as_ref().and_then(|p| p.reply_to.as_deref());
    let acknowledgement = accepted
        .and_then(|m| m.strip_prefix("peer-"))
        .and_then(|m| m.strip_suffix("-started"));
    let own_batch = accepted.filter(|_| internal && bot::tasks::is_result(&prompt.text));
    // The final answer can settle before its delivery receipt reaches the roster.
    // An acknowledgement still has a separate final answer to come.
    let pending_peer = roster.bots.iter().flat_map(|b| &b.asks).any(|ask| {
        ask.main_assignment
            && ask.from == id
            && ask.request_origin.as_ref() == Some(&origin)
            && (Some(ask.id.as_str()) != reply
                || ask.state != bot::AskState::Finished
                || ask.acknowledgement.is_some()
                || acknowledgement == Some(ask.id.as_str()))
    });
    pending_peer
        || owner.tasks.iter().any(|task| {
            task.peer_request.is_none()
                && task.request_origin.as_ref() == Some(&origin)
                && task.result.as_ref().is_none_or(|result| {
                    !result.delivered
                        && (own_batch.is_none() || result.batch.as_deref() != own_batch)
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkspace_core::{
        bot::{AskState, BotTask, RequestOrigin, TaskOutcome, TaskResult},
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

    fn team() -> (Roster, RequestOrigin) {
        let mut roster = Roster::default();
        let origin = RequestOrigin {
            session: 1,
            message_id: "build".into(),
        };
        let mut chief = Bot {
            id: "chief".into(),
            session_id: Some(1),
            ..Default::default()
        };
        chief.tasks.push(BotTask {
            ticket: Some("T-2".into()),
            session: 3,
            title: "verify".into(),
            started_at: 1,
            request_origin: Some(origin.clone()),
            peer_request: None,
            peer_hop: 2,
            queued_prompt: Some("Verify the migration".into()),
            message_id: Some("session".into()),
            result: None,
        });
        let mut worker = Bot {
            id: "worker".into(),
            session_id: Some(2),
            ..Default::default()
        };
        worker.owe_answer_for("a".into(), "chief", 1, Some(origin.clone()));
        worker.asks[0].main_assignment = true;
        roster.bots = vec![chief, worker];
        (roster, origin)
    }

    #[test]
    fn only_work_on_the_same_human_request_quiets_the_notification() {
        let (mut roster, origin) = team();
        let prompt = row("user", "Build it");
        let quiet =
            |roster: &Roster, message| quiet_progress(roster, "chief", true, &prompt, message);
        assert!(quiet(&roster, Some("build")));
        assert!(!quiet(&roster, Some("unrelated")));
        assert!(!quiet(&roster, None));
        roster.bots[1].asks[0]
            .request_origin
            .as_mut()
            .unwrap()
            .message_id = "unrelated".into();
        assert!(
            quiet(&roster, Some("build")),
            "queued session counts even without a peer"
        );
        roster.bots[0].tasks[0].queued_prompt = None;
        assert!(quiet(&roster, Some("build")), "running session counts");
        roster.bots[0].tasks.clear();
        assert!(
            !quiet(&roster, Some("build")),
            "an unrelated ask cannot suppress this answer"
        );
        let assignment = peers::request_for_main(
            &roster.bots[0],
            "Please help",
            None,
            0,
            "a".into(),
            Some(origin),
        )
        .unwrap()
        .0;
        assert!(quiet_progress(
            &roster,
            "worker",
            false,
            &row("bot-system", &assignment),
            Some("a")
        ));
        assert!(!quiet_progress(
            &roster,
            "worker",
            false,
            &row("user", &assignment),
            Some("a")
        ));
    }

    #[test]
    fn chief_session_reports_stay_quiet_after_delivery_without_hiding_human_replies() {
        let (mut roster, _) = team();
        let mut task = roster.bots[0].tasks.pop().unwrap();
        task.peer_request = Some("a".into());
        task.queued_prompt = None;
        task.result = Some(TaskResult {
            outcome: TaskOutcome::Done,
            finished_at: 2,
            summary: "Done".into(),
            batch: Some("batch".into()),
            delivered: true,
            end_row: None,
            history_revision: None,
        });
        let report = |main| bot::tasks::prompt_for(&[(&task, "Done".into())], &[], main);
        roster.bots[1].asks.clear();
        let assigned = report(true);
        let rows = [
            row("bot-system", &assigned),
            row("assistant", "A session finished"),
            row("assistant", "**Habit report**\n\nNew data"),
            row("bot-system", &report(false)),
            row("assistant", "A regular peer reply"),
            row("user", &assigned),
            row("assistant", "An answer for you"),
        ];
        assert!(quiet_progress(
            &roster,
            "worker",
            false,
            &rows[0],
            Some("batch")
        ));
        assert!(!quiet_progress(
            &roster,
            "worker",
            false,
            &rows[5],
            Some("batch")
        ));
        assert_eq!(rail::unread_replies(&rows[..2], 0), 0);
        assert_eq!(rail::unread_replies(&rows[..2], 1), 0);
        assert_eq!(rail::unread_replies(&rows, 0), 3);
        assert_eq!(rail::unread_replies(&rows, 1), 3);
        assert_eq!(rail::unread_replies(&rows, 5), 1);
    }

    #[test]
    fn mixed_reports_wait_for_the_other_source_but_never_their_own_receipt() {
        let (mut roster, origin) = team();
        let reply = peers::reply_for(
            &roster.bots[1],
            "Verified",
            1,
            Some("a".into()),
            Some(origin),
        )
        .unwrap()
        .0;
        let peer = row("bot-system", &reply);
        let quiet = |roster: &Roster, msg| quiet_progress(roster, "chief", true, &peer, Some(msg));
        roster.bots[1].answer_ask("a", None, "Verified");
        assert!(quiet(&roster, "peer-a-answer"), "the session is queued");
        let session = &mut roster.bots[0].tasks[0];
        session.queued_prompt = None;
        session.result = Some(TaskResult {
            outcome: TaskOutcome::Done,
            finished_at: 2,
            summary: "Done".into(),
            batch: Some("batch".into()),
            delivered: false,
            end_row: None,
            history_revision: None,
        });
        assert!(
            quiet(&roster, "peer-a-answer"),
            "the session report is still pending"
        );
        let report = row(
            "bot-system",
            &bot::tasks::prompt(&[(&roster.bots[0].tasks[0], "Done".into())], &[]),
        );
        let session_quiet =
            |roster: &Roster, msg| quiet_progress(roster, "chief", true, &report, Some(msg));
        assert!(
            session_quiet(&roster, "batch"),
            "the named reply is still pending"
        );
        roster.bots[0].tasks[0].result.as_mut().unwrap().delivered = true;
        assert!(
            quiet(&roster, "peer-a-started"),
            "the acknowledgement has a separate answer to come"
        );
        assert!(
            !quiet(&roster, "peer-a-answer"),
            "the final peer delivery can settle before its receipt"
        );
        roster.bots[1].answer_received("a", AskState::Finished);
        roster.bots[0].tasks[0].result.as_mut().unwrap().delivered = false;
        assert!(session_quiet(&roster, "other-batch"));
        assert!(
            !session_quiet(&roster, "batch"),
            "the final session delivery can settle before its receipt"
        );
    }
}
