//! Atomic effects of commands reserved for the main Bot. The app admits
//! each command through the ordinary Bot bridge and its existing receipts.
use super::Store;
use crate::bot::{api::text, bridge::Call, Roster};
use rusqlite::params;
use serde_json::{json, Value};

pub(super) mod team;
pub(super) mod teams;
#[cfg(test)]
mod tests;

fn question_key(session: i64) -> String {
    format!("bot-question:{session}")
}

fn question_boundary(session: i64) -> String {
    format!("bot-question-after:{session}")
}

impl Store {
    pub fn bot_question(&self, session: i64) -> Result<Option<String>, String> {
        self.setting(&question_key(session))
    }

    pub(super) fn has_open_ticket_question(&self, ticket: &str) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings
                 WHERE key GLOB 'ticket-question/*' AND value=?1)",
                [ticket],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    fn finish_ticket_question(&self, session: i64, answered: bool) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM settings WHERE key=?1",
                [question_boundary(session)],
            )
            .map_err(|e| e.to_string())?;
        let key = format!("ticket-question/{session}");
        let Some(id) = self.setting(&key)? else {
            return Ok(());
        };
        let mut t = self.ticket_header(&id)?;
        // A concurrent manual status edit is authoritative. Never copy the
        // user's potentially sensitive answer out of the original chat.
        if t.status == crate::work::Status::NeedsInput {
            let before = t.asked_from.take();
            t.status = if answered && self.dependencies_ready(&t).is_ok() {
                before.unwrap_or(crate::work::Status::InProgress)
            } else {
                crate::work::Status::Blocked
            };
            t.revision += 1;
        }
        if answered {
            t.append("user", "Replied in chat".into(), Some(session));
        } else {
            t.append(
                "system",
                "The original question was closed without a reply.".into(),
                None,
            );
        }
        self.put_ticket(&t)?;
        self.conn
            .execute("DELETE FROM settings WHERE key=?1", [key])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// A chat reset and a direct session deletion must retire the same
    /// decisions, even if the roster still holds the old session ID.
    pub(super) fn retire_chat_decisions(&self, session: i64) -> Result<(), String> {
        self.expire_hires(Some(session))?;
        self.finish_ticket_question(session, false)?;
        self.conn
            .execute("DELETE FROM settings WHERE key=?1", [question_key(session)])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Only an accepted human message in the same chat can answer. This runs
    /// inside the transaction which accepts the provider's input. A preview,
    /// failed send, automatic report or compaction leaves the question intact.
    pub(super) fn clear_answered_question(
        &self,
        session: i64,
        attempt: &str,
    ) -> Result<(), String> {
        // A delayed confirmation can belong to a steer sent before this
        // question, or even the answer to a previous question. Compare the
        // reservation order against the saved boundary in this chat.
        let answered = self
            .conn
            .execute(
                "DELETE FROM settings WHERE key=?1 AND EXISTS (
                SELECT 1 FROM local_submissions reply
                JOIN settings boundary ON boundary.key=?4
                JOIN local_submissions prior ON prior.attempt_id=boundary.value
                WHERE reply.attempt_id=?2 AND reply.session_id=?3
                  AND prior.session_id=reply.session_id AND reply.rowid>prior.rowid
                  AND reply.user_turn_json IS NOT NULL
                  AND COALESCE(json_extract(reply.user_turn_json, '$.internal'),0)=0
            )",
                params![
                    question_key(session),
                    attempt,
                    session,
                    question_boundary(session)
                ],
            )
            .map_err(|e| e.to_string())?;
        if answered == 1 {
            self.finish_ticket_question(session, true)?;
        }
        Ok(())
    }

    /// Check the exact attributable human message again at the effect. A
    /// confirmed steer supersedes older calls within its enclosing turn.
    /// Replies that arrive on a later, internal turn retain their own root.
    pub fn check_main_request(&self, origin: &crate::bot::RequestOrigin) -> Result<(), String> {
        self.verify_main_request(origin, false)
    }

    // A personal checklist addition needs the current human turn or a
    // confirmed steer. An automatic report can retain an earlier root only
    // for ordinary team coordination.
    fn verify_main_request(
        &self,
        origin: &crate::bot::RequestOrigin,
        direct: bool,
    ) -> Result<(), String> {
        // Match the unfinished index before selecting the accepted opener.
        // For newer messages, seek directly to its rowid. The session indexes
        // order by clock or message ID and would scan the entire chat.
        let valid: bool = self
            .conn
            .query_row(
                "WITH active AS (
                SELECT rowid AS first_row,attempt_id FROM local_submissions
                WHERE session_id=?1 AND phase IN ('reserved','dispatching','accepted')
                  AND phase='accepted'
                ORDER BY rowid DESC LIMIT 1
            )
            SELECT EXISTS(
                SELECT 1 FROM local_submissions root, active
                WHERE root.session_id=?1 AND root.user_turn_id=?2
                  AND (NOT ?3 OR root.rowid=active.first_row
                       OR json_extract(root.user_turn_json,'$.openingAttempt')=active.attempt_id)
                  AND (root.phase='accepted' OR root.outcome='completed')
                  AND root.user_turn_json IS NOT NULL
                  AND COALESCE(json_extract(root.user_turn_json,'$.internal'),0)=0
                  AND COALESCE(json_extract(root.user_turn_json,'$.intent'),'')!='plan'
                  AND NOT EXISTS(
                    SELECT 1 FROM local_submissions later NOT INDEXED
                    WHERE later.session_id=?1 AND later.rowid>=active.first_row
                      AND later.rowid>root.rowid
                      AND (later.phase='accepted' OR later.outcome='completed')
                      AND later.user_turn_json IS NOT NULL
                      AND COALESCE(json_extract(later.user_turn_json,'$.internal'),0)=0
                  )
            )",
                params![origin.session, origin.message_id, direct],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !valid {
            return Err("The main Bot needs the current confirmed request in its own chat".into());
        }
        Ok(())
    }

    fn main_request<'a>(
        &self,
        owner: &str,
        roster: &'a Roster,
        call: &'a Call,
    ) -> Result<(&'a crate::bot::Bot, &'a crate::bot::RequestOrigin), String> {
        let main = roster
            .get(owner)
            .filter(|bot| bot.session_id == Some(call.session))
            .ok_or("This chat no longer belongs to the main Bot")?;
        let selected = self.team_lead()?;
        if !roster.leads(owner, selected.as_deref()) || call.peer_request.is_some() {
            return Err("Only the current main Bot can do that for you".into());
        }
        let origin = call
            .request_origin
            .as_ref()
            .filter(|origin| origin.valid() && origin.session == call.session)
            .ok_or("The original request is unavailable")?;
        self.verify_main_request(origin, call.action == "home.add_item")?;
        Ok((main, origin))
    }

    pub fn publish_main_action(&self, owner: &str, call: &Call) -> Result<(Roster, Value), String> {
        let tx = self.write_transaction()?;
        let roster = Roster::load(self)?;
        let (main, origin) = self.main_request(owner, &roster, call)?;
        let (binding, settings) = self
            .agent_configuration(call.session)?
            .ok_or("The main Bot is no longer available")?;
        if settings.plan || settings.access == crate::agent::AccessMode::ReadOnly {
            return Err("This Bot is currently limited to reading".into());
        }
        if self.bot_question(call.session)?.is_some() {
            return Err("A question is already waiting in this chat. Finish the turn and wait for the reply.".into());
        }
        let result = match call.action.as_str() {
            "bots.create" => {
                self.propose_hire(&roster, main, call, origin, &binding.provider, &settings)?
            }
            "home.add_item" => {
                let input = &call.input;
                crate::bot::api::validate(&call.action, input)?;
                let due = super::ActionItem::deadline(
                    input["date"].as_str().unwrap_or_default(),
                    input["time"].as_str().unwrap_or_default(),
                    chrono::Local::now().date_naive(),
                )?;
                self.apply_action_edit(super::ActionEdit::Add {
                    title: text(input, "title", 240 * 4)?,
                    due,
                })?;
                json!({"added":true})
            }
            "user.ask" => {
                let question = text(&call.input, "question", 2048)?;
                if question.contains('\0') {
                    return Err("Use a plain text question".into());
                }
                let shown = if let Some(id) = call.input["ticket"].as_str() {
                    let mut t = self.ticket_header(id)?;
                    if t.status.closed() {
                        return Err("Reopen the task before asking for input.".into());
                    }
                    if self.has_open_ticket_question(id)? {
                        return Err("A question is already waiting on this task.".into());
                    }
                    // The answer gets waiting work going. Work that was
                    // already further along goes back to where it was.
                    t.asked_from = Some(match t.status {
                        crate::work::Status::InReview => t.status,
                        _ => crate::work::Status::InProgress,
                    });
                    t.status = crate::work::Status::NeedsInput;
                    t.revision += 1;
                    t.append(
                        owner,
                        format!("Needs input · {}", question.trim()),
                        Some(call.session),
                    );
                    self.put_ticket(&t)?;
                    self.save_setting(&format!("ticket-question/{}", call.session), id)?;
                    format!("{id} · {}", question.trim())
                } else {
                    question.trim().to_string()
                };
                // Remember the last reservation, including live inputs still
                // in flight. Scan back from the newest row to the live chat,
                // ignoring timestamps. The attempt ID survives reopening.
                let boundary: String = self
                    .conn
                    .query_row(
                        "SELECT attempt_id FROM local_submissions NOT INDEXED
                         WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1",
                        [call.session],
                        |row| row.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                self.save_setting(&question_boundary(call.session), &boundary)?;
                self.save_setting(&question_key(call.session), &shown)?;
                json!({"waiting":true})
            }
            _ => return Err("Unknown main Bot command".into()),
        };
        self.finish_app_command(
            call.session,
            &call.request_id,
            &call.action,
            &call.input,
            &Ok(result.clone()),
        )?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((roster, result))
    }
}
