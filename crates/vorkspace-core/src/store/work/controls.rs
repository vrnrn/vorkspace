//! A stop or a queued continuation must settle its own command receipt and
//! the same working run together. Provider steering has its own live receipt.
use super::*;
use crate::bot::{AskState, BotTask, TaskOutcome, TaskResult};

impl Roster {
    /// A correction may come from a later human message. Match the same
    /// owner's chat or both saved handoffs, never the text of the prompt.
    pub fn accepts_live_update(&self, task: &BotTask, call: &Call, main: Option<&str>) -> bool {
        let Some(owner) = self.of_task(task.session) else {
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
            (Some(before), Some(now)) if before == now => {
                previous == next
                    && owner.asks.iter().any(|ask| {
                        ask.id == *before
                            && ask.request_origin.as_ref() == Some(previous)
                            && ask.ticket.as_ref().is_none_or(|id| id == ticket)
                            && ask.state != AskState::Finished
                    })
            }
            (Some(before), Some(now)) => {
                let Some(chief) = main.and_then(|id| self.get(id)) else {
                    return false;
                };
                if chief.session_id != Some(next.session) || chief.id == owner.id {
                    return false;
                }
                let matches = |id: &str, origin: &RequestOrigin, state| {
                    owner.asks.iter().any(|ask| {
                        ask.id == id
                            && ask.from == chief.id
                            && ask.ticket.as_ref() == Some(ticket)
                            && ask.request_origin.as_ref() == Some(origin)
                            && ask.state == state
                    })
                };
                matches(before, previous, AskState::Delegated) && matches(now, next, AskState::New)
            }
            _ => false,
        }
    }
}

impl Store {
    /// Validate the message that is steering the worker under the same write
    /// lock as the message change. The original request still owns its report.
    pub fn prepare_work_steer(
        &self,
        expected: &BotTask,
        call: &Call,
        message_id: &str,
    ) -> Result<(Roster, String), String> {
        if call.action != "sessions.send"
            || crate::session::id(&call.input["id"]) != Some(expected.session)
        {
            return Err("Choose the running session to update.".into());
        }
        let brief = crate::bot::api::text(&call.input, "message", 64 * 1024)?;
        let tx = self.write_transaction()?;
        let before = Roster::load(self)?;
        let owner = before
            .of_session(call.session)
            .ok_or("The Bot no longer owns this chat.")?;
        let index = owner
            .tasks
            .iter()
            .position(|task| {
                task == expected && task.result.is_none() && task.queued_prompt.is_none()
            })
            .ok_or("The working session changed. Review its latest state.")?;
        let lead = if expected.peer_request != call.peer_request {
            self.team_lead()?
        } else {
            None
        };
        let lead = before.lead_of(&owner.id, lead.as_deref());
        if !before.accepts_live_update(expected, call, lead) {
            return Err("A correction must come through the same Bot and ticket.".into());
        }
        if call.peer_request.is_none() {
            self.check_work_request(owner, call.request_origin.as_ref(), None)?;
        }
        // A second writer can see a prepared update before the provider has
        // acknowledged it. Never use that update as a rollback destination.
        let previous = expected
            .message_id
            .as_deref()
            .ok_or("The session has no message to update.")?;
        if !self.accepted_in_running_turn(expected.session, previous)? {
            return Err("Wait for the worker to confirm its previous message.".into());
        }
        let prompt = self.checked_work_prompt(owner, expected, &brief)?;
        let mut next = before.clone();
        let current = &mut next.get_mut(&owner.id).expect("cloned owner").tasks[index];
        current.message_id = Some(message_id.into());
        current.peer_hop = current.peer_hop.max(call.peer_hop);
        let saved = self.index_and_save_roster(&before, next)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((saved, prompt))
    }

    /// A refused update never reached the worker. Restore the last accepted
    /// message even if the user has moved on or the worker just finished.
    pub fn restore_work_message(
        &self,
        previous: &BotTask,
        refused: &str,
    ) -> Result<Option<Roster>, String> {
        let tx = self.write_transaction()?;
        let before = Roster::load(self)?;
        let mut next = before.clone();
        let Some(task) = next
            .bots
            .iter_mut()
            .flat_map(|bot| &mut bot.tasks)
            .find(|task| {
                task.session == previous.session
                    && task.started_at == previous.started_at
                    && task.message_id.as_deref() == Some(refused)
                    && task.request_origin == previous.request_origin
                    && task.peer_request == previous.peer_request
            })
        else {
            return Ok(None);
        };
        task.message_id = previous.message_id.clone();
        task.peer_hop = previous.peer_hop;
        let saved = self.index_and_save_roster(&before, next)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Some(saved))
    }

    pub fn revise_work_session(
        &self,
        owner: &str,
        expected: &BotTask,
        call: &Call,
    ) -> Result<(Roster, Value), String> {
        crate::bot::api::validate(&call.action, &call.input)?;
        let stop = match call.action.as_str() {
            "sessions.stop" => true,
            "sessions.send" => false,
            _ => return Err("Unknown session change.".into()),
        };
        let session = crate::session::id(&call.input["id"]).ok_or("Provide a session ID")?;
        let tx = self.write_transaction()?;
        let before = Roster::load(self)?;
        let bot = before
            .of_session(call.session)
            .filter(|b| b.id == owner)
            .ok_or("Only the owner can change its working session.")?;
        let prefs = self
            .agent_preferences(call.session)?
            .ok_or("The Bot's chat was removed.")?;
        if prefs.plan || prefs.access == crate::agent::AccessMode::ReadOnly {
            return Err("A read-only conversation cannot change a session.".into());
        }
        self.check_work_request(
            bot,
            call.request_origin.as_ref(),
            call.peer_request.as_deref(),
        )?;
        let mut next = before.clone();
        let current = next
            .get_mut(owner)
            .and_then(|b| b.tasks.iter_mut().find(|s| s.session == session))
            .ok_or("This Bot has no such working session.")?;
        // Delivery acknowledgements can arrive while the owner is already
        // continuing the same result. They don't identify a different run.
        if expected.session != session
            || current.ticket != expected.ticket
            || current.message_id != expected.message_id
            || current.started_at != expected.started_at
            || current.peer_request != expected.peer_request
            || current.request_origin != expected.request_origin
            || current.result.as_ref().map(|r| r.finished_at)
                != expected.result.as_ref().map(|r| r.finished_at)
        {
            return Err("The working session changed. Review its latest state.".into());
        }
        let same_request = current.peer_request == call.peer_request
            && current.request_origin == call.request_origin;
        let result = if stop {
            if current.result.is_some() {
                return Err("This session is not running.".into());
            }
            if call.peer_request.is_some() && !same_request {
                return Err("This session is working on another request.".into());
            }
            current.queued_prompt = None;
            current.result = Some(TaskResult {
                outcome: TaskOutcome::Stopped,
                finished_at: now_ms(),
                summary: "Stopped by the Bot".into(),
                end_row: None,
                history_revision: None,
                batch: None,
                delivered: true,
            });
            json!({"id":session,"stopped":true})
        } else {
            let previous = current
                .result
                .as_ref()
                .ok_or("The working session has not finished.")?;
            if !same_request && !previous.delivered {
                return Err("This session is still reporting to another request. Start a new session on the current ticket.".into());
            }
            if self.local_turn_active(session)? {
                return Err(
                    "Wait for the current conversation to finish before resuming it.".into(),
                );
            }
            let binding = self.session(session)?.ok_or("This session was removed.")?;
            let bot = before.get(owner).ok_or("This Bot was removed.")?;
            self.bot_directory(bot, Some(&binding.cwd))?;
            current.queued_prompt = Some(crate::bot::api::text(&call.input, "message", 64 * 1024)?);
            current.message_id = Some(crate::bot::new_id());
            current.started_at = now_ms().max(current.started_at.saturating_add(1));
            current.peer_request = call.peer_request.clone();
            current.request_origin = call.request_origin.clone();
            current.peer_hop = call.peer_hop;
            current.result = None;
            json!({"id":session,"status":"queued","note":self.work_queue_note()?})
        };
        let saved = self.write_session_roster(&before, next)?;
        self.finish_app_command(
            call.session,
            &call.request_id,
            &call.action,
            &call.input,
            &Ok(result.clone()),
        )?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((saved, result))
    }
}
