//! A stop or a queued continuation must settle its own command receipt and
//! the same working run together. Provider steering has its own live receipt.
use super::*;
use crate::bot::{BotTask, TaskOutcome, TaskResult};

impl Store {
    pub fn revise_work_session(
        &self,
        owner: &str,
        expected: &BotTask,
        call: &Call,
    ) -> Result<(Roster, Value), String> {
        crate::bot::api::validate(&call.action, &call.input)?;
        let stop = match call.action.as_str() {
            "sessions.stop" | "tasks.stop" => true,
            "sessions.send" | "tasks.send" => false,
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
        if call.action.starts_with("sessions.")
            || before.has_filesystem_settings()
            || call.request_origin.is_some()
        {
            self.check_work_request(
                bot,
                call.request_origin.as_ref(),
                call.peer_request.as_deref(),
            )?;
        }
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
            if before.has_filesystem_settings() {
                let binding = self.session(session)?.ok_or("This session was removed.")?;
                self.working_directory(Some(&binding.cwd))?;
            }
            current.queued_prompt = Some(crate::bot::api::text(&call.input, "message", 64 * 1024)?);
            current.message_id = Some(crate::bot::new_id());
            current.started_at = now_ms().max(current.started_at.saturating_add(1));
            current.peer_request = call.peer_request.clone();
            current.request_origin = call.request_origin.clone();
            current.peer_hop = call.peer_hop;
            current.result = None;
            json!({"id":session,"status":"queued","note":"Its result arrives automatically. End your turn without polling."})
        };
        let saved = self.write_session_roster(&before, &next)?;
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
