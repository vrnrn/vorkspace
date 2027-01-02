//! Session ownership changes are published in the same transaction as the
//! corresponding ticket activity. A provider result never completes a ticket.
use super::*;
use crate::agent::{AccessMode, Settings};
use crate::bot::{Bot, BotTask, TaskOutcome};
use crate::store::Session;
use crate::work::WorkSession;
use std::collections::HashMap;

impl Store {
    pub(super) fn write_session_roster(
        &self,
        before: &Roster,
        next: Roster,
    ) -> Result<Roster, String> {
        self.sync_work_sessions(before, &next)?;
        self.index_and_save_roster(before, next)
    }

    /// State transitions go through write_session_roster first. A live
    /// correction changes only the message being answered and the hop count.
    pub(super) fn index_and_save_roster(
        &self,
        before: &Roster,
        mut next: Roster,
    ) -> Result<Roster, String> {
        self.index_bot_work(before, &next)?;
        next.retire_finished();
        self.save_setting("bot-roster", &encode(&next)?)?;
        Roster::load(self)
    }

    /// A successful dispatch already appears on the ticket and in the
    /// session list. Keep the short progress note on the ticket too, without
    /// running a new provider turn just to acknowledge that work started.
    /// Escalations, failed starts and final reports still go to the requester.
    pub fn record_teammate_reply(
        &self,
        owner: &str,
        request: &str,
        batch: Option<&str>,
        text: &str,
        source: crate::work::ReplySource,
    ) -> Result<Roster, String> {
        use crate::bot::AskState;
        let tx = self.write_transaction()?;
        let before = Roster::load(self)?;
        let mut next = before.clone();
        let worker = next.get_mut(owner).ok_or("The teammate was removed.")?;
        let pending = worker
            .asks
            .iter()
            .any(|a| a.id == request && a.state == AskState::New);
        worker.answer_ask(request, batch, text.trim());
        if let Some(ask) = worker.asks.iter_mut().find(|a| a.id == request) {
            if ask.state == AskState::Finished && ask.answer_end_row.is_none() {
                ask.answer_end_row = source.end_row;
                ask.answer_history_revision = source.revision;
            } else if pending
                && source.completed
                && batch.is_none()
                && ask.main_assignment
                && ask.state == AskState::Delegated
            {
                if let Some(id) = &ask.ticket {
                    let mut ticket = self.ticket_header(id)?;
                    if matches!(ticket.status, Status::InProgress | Status::Todo)
                        && ticket.owner == owner
                        && worker.tasks.iter().any(|s| {
                            s.ticket.as_ref() == Some(id)
                                && s.peer_request.as_deref() == Some(request)
                                && s.result.is_none()
                        })
                    {
                        if let Some(note) = ask.acknowledgement.take() {
                            ticket.append_report(owner, note, worker.session_id);
                            self.put_ticket(&ticket)?;
                        }
                    }
                }
            }
        }
        let roster = self.write_session_roster(&before, next)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(roster)
    }

    pub(super) fn check_work_request(
        &self,
        bot: &Bot,
        origin: Option<&RequestOrigin>,
        peer: Option<&str>,
    ) -> Result<(), String> {
        let origin = origin
            .filter(|o| o.valid())
            .ok_or("The original request is unavailable.")?;
        if let Some(peer) = peer {
            let ask = bot
                .asks
                .iter()
                .find(|ask| ask.id == peer && ask.request_origin.as_ref() == Some(origin));
            if ask.is_none() {
                return Err(
                    "The original assignment has changed. Wait for the next message.".into(),
                );
            }
        } else if bot.session_id == Some(origin.session) {
            self.check_main_request(origin)?;
        } else {
            return Err("This request belongs to another conversation.".into());
        }
        Ok(())
    }

    fn check_worker_access(&self, bot: &Bot, settings: &Settings) -> Result<(), String> {
        let caller = bot.session_id.ok_or("The Bot no longer owns this chat.")?;
        let source = self
            .agent_preferences(caller)?
            .ok_or("The Bot's chat was removed.")?;
        if source.plan
            || source.access == AccessMode::ReadOnly
            || !source.access.permits(settings.access)
        {
            return Err("The session needs more access than its owner currently has.".into());
        }
        Ok(())
    }

    pub(super) fn work_queue_note(&self) -> Result<&'static str, String> {
        Ok(if self.work_queue_paused()? {
            "The user paused the queue. Vorkspace will start this session automatically after they resume. Leave the pause out of the brief. End your turn without polling."
        } else {
            "The session will start when a slot is available. Its report returns automatically. End your turn without polling."
        })
    }

    /// Create the session itself, the queue entry, work log, card and command
    /// receipt together. A stale request cannot leave an empty conversation.
    pub fn start_work_session(
        &self,
        owner: &str,
        call: &Call,
        provider: &str,
        settings: &Settings,
    ) -> Result<(Roster, Session, Value), String> {
        let action = call.action.as_str();
        let input = &call.input;
        if action != "sessions.start" {
            return Err("Unknown working session action.".into());
        }
        crate::bot::api::validate(action, input)?;
        let title = field(input, "title", 200, false)?;
        let instructions = crate::bot::api::text(input, "instructions", 64 * 1024)?;
        let tx = self.write_transaction()?;
        let before = Roster::load(self)?;
        let bot = before
            .of_session(call.session)
            .filter(|bot| bot.id == owner)
            .ok_or("The Bot no longer owns this chat.")?;
        self.check_worker_access(bot, settings)?;
        self.check_work_request(
            bot,
            call.request_origin.as_ref(),
            call.peer_request.as_deref(),
        )?;
        let requested = input["cwd"].as_str().or_else(|| input["project"].as_str());
        let cwd = self.bot_directory(bot, requested)?;
        let id = input["ticket"]
            .as_str()
            .map(str::to_owned)
            .ok_or("Select a task for this session.")?;
        let ticket = self.ticket_header(&id)?;
        self.validate_session_owner(&ticket, owner)?;
        let session = self.create_configured(provider, &cwd, Some(&title), settings)?;
        let result = json!({"id":session.id,"ticket":id,"title":title,
            "status":"queued","note":self.work_queue_note()?});
        let card = json!({"id":crate::bot::new_id(),"type":"task","session":session.id,"ticket":id,"title":title});
        let mut next = before.clone();
        next.get_mut(owner)
            .ok_or("The Bot was removed.")?
            .tasks
            .push(BotTask {
                ticket: Some(id),
                queued_prompt: Some(instructions),
                request_origin: call.request_origin.clone(),
                session: session.id,
                message_id: Some(crate::bot::new_id()),
                title,
                started_at: now_ms(),
                peer_request: call.peer_request.clone(),
                peer_hop: call.peer_hop,
                result: None,
            });
        let saved = self.write_session_roster(&before, next)?;
        self.finish_app_command_with_card(
            call.session,
            &call.request_id,
            action,
            input,
            &Ok(result.clone()),
            Some(&card),
        )?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((saved, session, result))
    }

    /// Recheck the exact queued work after the wait. Access may have been
    /// reduced, the session replaced, or a working folder withdrawn.
    pub fn working_session_prompt(
        &self,
        owner: &str,
        session: i64,
        message: &str,
        brief: &str,
    ) -> Result<String, String> {
        let roster = Roster::load(self)?;
        let bot = roster.get(owner).ok_or("The Bot was removed.")?;
        let task = bot
            .tasks
            .iter()
            .find(|s| {
                s.session == session
                    && s.result.is_none()
                    && s.queued_prompt.is_none()
                    && s.message_id.as_deref() == Some(message)
            })
            .ok_or("The working session changed before launch.")?;
        self.checked_work_prompt(bot, task, brief)
    }

    pub(super) fn checked_work_prompt(
        &self,
        bot: &Bot,
        task: &BotTask,
        brief: &str,
    ) -> Result<String, String> {
        let (binding, settings) = self
            .agent_configuration(task.session)?
            .ok_or("The working session was removed.")?;
        self.check_worker_access(bot, &settings)?;
        self.bot_directory(bot, Some(&binding.project))?;
        let ticket = task
            .ticket
            .as_ref()
            .map(|id| self.ticket_header(id))
            .transpose()?;
        if let Some(t) = &ticket {
            self.validate_session_owner(t, &bot.id)?;
        }
        Ok(crate::bot::tasks::working_instructions(
            ticket.as_ref(),
            brief,
        ))
    }

    fn validate_session_owner(&self, ticket: &Ticket, owner: &str) -> Result<(), String> {
        if ticket.owner != owner {
            return Err(format!(
                "Only the current owner can start sessions on {}.",
                ticket.id
            ));
        }
        if ticket.status.closed() {
            return Err("Reopen this task before starting a session.".into());
        }
        if matches!(ticket.status, Status::Blocked | Status::NeedsInput) {
            return Err(
                "Resolve this task's blocker and update its status before starting work.".into(),
            );
        }
        self.dependencies_ready(ticket)
    }

    /// One serialized writer across all windows. Running sessions occupy a
    /// slot through settlement. Idle history and primary chats never do.
    pub fn take_waiting_sessions(
        &self,
    ) -> Result<(Roster, Vec<crate::work::ReadySession>), String> {
        let tx = self.write_transaction()?;
        let before = Roster::load(self)?;
        // Recheck under the writer even if a window scheduled this drain
        // before the pause. Already claimed prompts still belong to the runner.
        if self.work_queue_paused()? {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok((before, Vec::new()));
        }
        let limits = self.execution_limits()?;
        let mut slots = limits.global;
        let mut available = Vec::with_capacity(before.bots.len());
        // Each team's own share of the overall limit, where it has one.
        let mut shares: HashMap<Option<&str>, usize> = HashMap::new();
        for bot in &before.bots {
            let running = bot
                .tasks
                .iter()
                .filter(|s| s.result.is_none() && s.queued_prompt.is_none())
                .count();
            slots = slots.saturating_sub(running);
            if slots == 0 {
                tx.commit().map_err(|e| e.to_string())?;
                return Ok((before, Vec::new()));
            }
            available.push(limits.per_bot.saturating_sub(running));
            let team = before.team_id(&bot.id);
            if let Some(limit) = before.defaults(team).session_limit {
                let share = shares.entry(team).or_insert(limit);
                *share = share.saturating_sub(running);
            }
        }

        // One ticket can have many sessions in the queue. Inspect it only
        // once for scheduling, and only if this Bot has room to start work.
        let mut priorities = HashMap::new();
        let mut pending = Vec::new();
        for (i, bot) in before.bots.iter().enumerate() {
            if available[i] == 0 {
                continue;
            }
            for (j, session) in bot
                .tasks
                .iter()
                .enumerate()
                .filter(|(_, s)| s.result.is_none() && s.queued_prompt.is_some())
            {
                let priority = match session.ticket.as_deref() {
                    Some(id) => {
                        let eligible = match priorities.entry(id) {
                            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                let t = self.ticket_header(id)?;
                                let ready =
                                    !matches!(t.status, Status::Blocked | Status::NeedsInput)
                                        && self.dependencies_ready(&t).is_ok();
                                *entry.insert(ready.then_some(t.priority))
                            }
                        };
                        let Some(priority) = eligible else {
                            continue;
                        };
                        priority
                    }
                    None => Priority::Normal,
                };
                pending.push((
                    std::cmp::Reverse(priority),
                    session.started_at,
                    session.session,
                    i,
                    j,
                ));
            }
        }
        if pending.is_empty() {
            tx.commit().map_err(|e| e.to_string())?;
            return Ok((before, Vec::new()));
        }
        pending.sort_unstable();
        let mut next = before.clone();
        let mut launched = Vec::new();
        for (_, _, _, i, j) in pending {
            if slots == 0 {
                break;
            }
            let mut share = shares.get_mut(&before.team_id(&before.bots[i].id));
            if available[i] == 0 || share.as_deref() == Some(&0) {
                continue;
            }
            let bot = &mut next.bots[i];
            let s = &mut bot.tasks[j];
            let Some(prompt) = s.queued_prompt.take() else {
                continue;
            };
            launched.push((bot.id.clone(), s.clone(), prompt));
            slots -= 1;
            available[i] -= 1;
            if let Some(share) = share.as_mut() {
                **share -= 1;
            }
        }
        let saved = self.write_session_roster(&before, next)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((saved, launched))
    }

    fn sync_session(&self, owner: &str, task: &BotTask, removed: bool) -> Result<(), String> {
        let Some(id) = task.ticket.as_deref() else {
            return Ok(());
        };
        let mut ticket = self.ticket_header(id)?;
        let state = if removed {
            "Removed"
        } else if let Some(result) = &task.result {
            match result.outcome {
                TaskOutcome::Done => "Completed",
                TaskOutcome::Failed => "Failed",
                TaskOutcome::Stopped => "Stopped",
            }
        } else if task.queued_prompt.is_some() {
            "Queued"
        } else {
            "Running"
        };
        let idx = ticket.sessions.iter().position(|s| s.id == task.session);
        if let Some(idx) = idx {
            let saved = &ticket.sessions[idx];
            if saved.bot != owner {
                return Err("Working session ownership changed.".into());
            }
            if saved.state == state {
                return Ok(());
            }
        }
        // A Bot's own stop is born delivered. A stop reported to the Bot
        // must survive delivery, roster trimming and a replacement session.
        // Check only new queue entries so work already accepted can drain.
        if let Some(origin) = task.request_origin.as_ref().filter(|o| o.valid()) {
            let stop = || format!("work-stop/{}/{}/{id}", origin.session, origin.message_id);
            if state == "Stopped" && task.result.as_ref().is_some_and(|r| !r.delivered) {
                self.save_setting(&stop(), "1")?;
            } else if state == "Queued" && self.setting(&stop())?.is_some() {
                return Err(format!(
                    "Work on {id} was stopped. Wait for a new request from the user before resuming it."
                ));
            }
        }
        if matches!(state, "Queued" | "Running") {
            self.validate_session_owner(&ticket, owner)?;
            if state == "Running" && matches!(ticket.status, Status::Todo | Status::InReview) {
                ticket.status = Status::InProgress;
                ticket.revision += 1;
            }
        }
        if let Some(idx) = idx {
            ticket.sessions[idx].state = state.into();
        } else {
            let session = self
                .session(task.session)?
                .ok_or("Working session is unavailable.")?;
            ticket.sessions.push(WorkSession {
                id: task.session,
                bot: owner.to_string(),
                title: task.title.clone(),
                provider: session.provider,
                state: state.into(),
            });
        }
        let mut line = format!("{state} · {}", task.title);
        if !removed {
            if let Some(result) = &task.result {
                if !result.summary.trim().is_empty() {
                    line.push('\n');
                    line.push_str(&crate::response::limit(&result.summary, 2048));
                }
            }
        }
        ticket.append(owner, line, Some(task.session));
        self.put_ticket(&ticket)
    }

    pub(in crate::store) fn sync_work_sessions(
        &self,
        before: &Roster,
        next: &Roster,
    ) -> Result<(), String> {
        for bot in &next.bots {
            let old = before.get(&bot.id);
            if old.is_some_and(|b| b.tasks == bot.tasks && b.asks == bot.asks) {
                continue;
            }
            let mut known: HashMap<_, _> = old
                .into_iter()
                .flat_map(|b| &b.tasks)
                .filter(|task| task.ticket.is_some())
                .map(|task| (task.session, task))
                .collect();
            for task in bot.tasks.iter().filter(|task| task.ticket.is_some()) {
                let previous = known.remove(&task.session);
                if previous == Some(task) {
                    continue;
                }
                if previous.is_some_and(|old| old.ticket != task.ticket) {
                    return Err("Start a new session for a different ticket.".into());
                }
                if task.result.is_none()
                    && previous.is_none_or(|old| old.message_id != task.message_id)
                {
                    if let Some(peer) = &task.peer_request {
                        let ask = bot
                            .asks
                            .iter()
                            .find(|a| a.id == *peer && a.request_origin == task.request_origin)
                            .ok_or("This assignment has changed.")?;
                        if ask.ticket.is_some() && ask.ticket != task.ticket {
                            return Err("Use the assigned ticket for this request.".into());
                        }
                    }
                    if previous.is_some() {
                        self.check_work_request(
                            bot,
                            task.request_origin.as_ref(),
                            task.peer_request.as_deref(),
                        )?;
                        let settings = self
                            .agent_preferences(task.session)?
                            .ok_or("This session was removed.")?;
                        self.check_worker_access(bot, &settings)?;
                        self.validate_session_owner(
                            &self.ticket_header(task.ticket.as_deref().unwrap())?,
                            &bot.id,
                        )?;
                    }
                }
                self.sync_session(&bot.id, task, false)?;
            }
            for task in known.values().filter(|task| {
                !bot.past_tasks
                    .iter()
                    .any(|past| past.session == task.session)
            }) {
                self.sync_session(&bot.id, task, true)?;
            }
            for ask in &bot.asks {
                let Some(id) = ask.ticket.as_deref() else {
                    continue;
                };
                let previous = old.and_then(|b| b.asks.iter().find(|a| a.id == ask.id));
                if previous.is_some_and(|a| a.ticket == ask.ticket && a.answer == ask.answer) {
                    continue;
                }
                let mut ticket = self.ticket_header(id)?;
                if previous.and_then(|a| a.ticket.as_ref()).is_none() {
                    if ticket.owner != bot.id || ticket.status.closed() {
                        return Err(
                            "Assign this open ticket to the recipient before sending.".into()
                        );
                    }
                    ticket.append(&ask.from, format!("Sent to {}", bot.label()), None);
                } else if previous.is_some_and(|a| a.ticket != ask.ticket) {
                    return Err(
                        "Finish the current assignment before handing off a different task.".into(),
                    );
                }
                if let Some(answer) = &ask.answer {
                    // answer_ask already bounds the whole handoff, including
                    // replies assembled from several sessions. Keep it intact.
                    ticket.append_report(&bot.id, answer.clone(), bot.session_id);
                }
                self.put_ticket(&ticket)?;
            }
        }
        for removed in before.bots.iter().filter(|b| next.get(&b.id).is_none()) {
            for task in &removed.tasks {
                if task.ticket.is_some() && task.result.is_none() {
                    self.sync_session(&removed.id, task, true)?;
                }
            }
            let main = self.team_lead()?;
            let chief = before.lead_of(&removed.id, main.as_deref());
            for mut t in self
                .work_board()?
                .tickets
                .into_iter()
                .filter(|t| t.owner == removed.id && !t.status.closed())
            {
                if self.has_open_ticket_question(&t.id)? {
                    return Err(format!(
                        "Reply to the open question on {} before archiving this teammate.",
                        t.id
                    ));
                }
                let successor = chief
                    .and_then(|id| next.get(id))
                    .ok_or("Choose a main Bot before removing the owner of open tasks.")?;
                t.owner = successor.id.clone();
                t.revision += 1;
                t.append(
                    "system",
                    format!(
                        "{} was archived. Reassigned to {}.",
                        removed.label(),
                        successor.label()
                    ),
                    None,
                );
                self.put_ticket(&t)?;
            }
        }
        Ok(())
    }
}
