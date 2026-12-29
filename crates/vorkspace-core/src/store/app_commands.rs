//! Durable admission for authenticated app commands. SQLite and provider/UI
//! effects cannot form one transaction: an admitted command with no saved result
//! is unconfirmed and is never dispatched again.
use super::Store;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq)]
pub enum AppCommandAdmission {
    Admitted,
    Completed(Result<Value, String>),
}
fn fingerprint(action: &str, input: &Value) -> String {
    fn hash(value: &Value, state: &mut Sha256) {
        match value {
            Value::Object(object) => {
                state.update(b"{");
                let mut entries = object.iter().collect::<Vec<_>>();
                entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
                for (key, value) in entries {
                    state.update(serde_json::to_string(key).unwrap().as_bytes());
                    state.update(b":");
                    hash(value, state);
                    state.update(b",");
                }
                state.update(b"}");
            }
            Value::Array(array) => {
                state.update(b"[");
                for value in array {
                    hash(value, state);
                    state.update(b",");
                }
                state.update(b"]");
            }
            _ => state.update(value.to_string().as_bytes()),
        }
    }
    let mut state = Sha256::new();
    state.update(action.as_bytes());
    state.update(b"\0");
    hash(input, &mut state);
    format!("{:x}", state.finalize())
}
fn validate(request: &str, action: &str, input: &Value) -> Result<(), String> {
    if request.is_empty()
        || request.len() > 128
        || request.contains('\0')
        || action.is_empty()
        || action.len() > 128
        || action.contains('\0')
        || !input.is_object()
        || input.to_string().len() > 1024 * 1024
    {
        return Err("Invalid app command identity or input".into());
    }
    Ok(())
}
impl Store {
    /// Check both ends of a folder move against the saved roster in the same
    /// transaction. A caller can lose its chat while the command is queued.
    pub(super) fn check_app_target(
        &self,
        owner: &str,
        caller: i64,
        target: i64,
        project: &str,
    ) -> Result<(), String> {
        if target == caller {
            return Err("App commands cannot target the calling session".into());
        }
        let folder: String = self
            .conn
            .query_row(
                "SELECT target.cwd FROM sessions AS target
             JOIN sessions AS caller ON caller.id=?1 WHERE target.id=?2",
                params![caller, target],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("Session is unavailable")?;
        if crate::files::path_key(&folder) != crate::files::path_key(project) {
            return Err("Session is outside the selected folder".into());
        }
        let roster = crate::bot::Roster::load(self)?;
        if roster.internal_session_ids().any(|id| id == target) {
            return Err("Bot, habit and hidden sessions are protected from app commands".into());
        }
        let bot = roster
            .get(owner)
            .filter(|bot| bot.owns_internal_session(caller))
            .ok_or("This session no longer belongs to the Bot")?;
        if !bot.works_on(project) {
            return Err(
                "This folder is outside the shared folders in Settings → Filesystem".into(),
            );
        }
        Ok(())
    }

    pub fn app_command_known(&self, caller: i64, request: &str) -> Result<bool, String> {
        self.conn.query_row("SELECT EXISTS(SELECT 1 FROM app_command_receipts WHERE caller_session_id=?1 AND request_id=?2)",params![caller,request],|row|row.get(0)).map_err(|e|e.to_string())
    }
    pub fn admit_app_command(
        &self,
        caller: i64,
        request: &str,
        action: &str,
        input: &Value,
    ) -> Result<AppCommandAdmission, String> {
        validate(request, action, input)?;
        self.require_writable()?;
        let signature = fingerprint(action, input);
        let tx = self.write_transaction()?;
        let created=tx.execute("INSERT INTO app_command_receipts(caller_session_id,request_id,fingerprint,phase,created_at,updated_at)
            SELECT ?1,?2,?3,'admitted',?4,?4 WHERE EXISTS(SELECT 1 FROM sessions WHERE id=?1)
            ON CONFLICT(caller_session_id,request_id) DO NOTHING",params![caller,request,signature,crate::time::now_ms().min(i64::MAX as u64) as i64]).map_err(|e|e.to_string())? ==1;
        let saved:Option<(String,String,Option<String>)>=tx.query_row("SELECT fingerprint,phase,result_json FROM app_command_receipts WHERE caller_session_id=?1 AND request_id=?2",params![caller,request],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional().map_err(|e|e.to_string())?;
        let (previous, phase, result) =
            saved.ok_or("The app command caller no longer exists; no action was admitted")?;
        if previous != signature {
            return Err("Request ID was already used with a different action or input".into());
        }
        let result = if created {
            AppCommandAdmission::Admitted
        } else if phase == "settled" {
            AppCommandAdmission::Completed(
                serde_json::from_str(
                    &result.ok_or("App command result is unavailable; it was not replayed")?,
                )
                .map_err(|e| {
                    format!("Cannot read the saved app result; it was not replayed: {e}")
                })?,
            )
        } else {
            return Err("This request was already admitted and its result is unconfirmed. It may have executed; it was not replayed.".into());
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub fn finish_app_command(
        &self,
        caller: i64,
        request: &str,
        action: &str,
        input: &Value,
        result: &Result<Value, String>,
    ) -> Result<(), String> {
        self.finish_app_command_with_card(caller, request, action, input, result, None)
    }

    /// Settle the command and its optional presentation in the same row.
    /// Repeating an exact command returns only its original tool result.
    pub fn finish_app_command_with_card(
        &self,
        caller: i64,
        request: &str,
        action: &str,
        input: &Value,
        result: &Result<Value, String>,
        card: Option<&Value>,
    ) -> Result<(), String> {
        validate(request, action, input)?;
        let raw = serde_json::to_string(result).map_err(|e| e.to_string())?;
        let card = card
            .filter(|_| result.is_ok())
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        if raw.len() + card.as_ref().map_or(0, String::len) > 4 * 1024 * 1024 {
            return Err("App command result exceeds its receipt limit; its effect is unconfirmed and must not be replayed".into());
        }
        let changed = self.conn.execute(
            "UPDATE app_command_receipts SET phase='settled',result_json=?4,card_json=?5,updated_at=?6
             WHERE caller_session_id=?1 AND request_id=?2 AND fingerprint=?3 AND phase='admitted'",
            params![caller, request, fingerprint(action, input), raw, card, crate::time::now_ms().min(i64::MAX as u64) as i64],
        ).map_err(|e| format!("Could not save the app command result; it may have executed and must not be replayed: {e}"))?;
        if changed != 1 {
            return Err(
                "App command result no longer belongs to this admission; it was not replayed"
                    .into(),
            );
        }
        Ok(())
    }

    /// A primary chat can use this before loading the card batch.
    pub fn has_pending_cards(&self, session: i64) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM app_command_receipts
                 WHERE caller_session_id=?1 AND phase='settled' AND card_json IS NOT NULL)",
                [session],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// Direct cards are consumed when posted. A Habit caller retains its
    /// cards until its report can be recovered as a whole.
    pub(crate) fn app_cards(&self, session: i64) -> Result<Vec<Value>, String> {
        let mut query = self
            .conn
            .prepare(
                "SELECT card_json FROM app_command_receipts
             WHERE caller_session_id=?1 AND phase='settled' AND card_json IS NOT NULL
             ORDER BY created_at,rowid",
            )
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([session], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.map(|card| {
            serde_json::from_str(&card.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
        })
        .collect()
    }
}

#[cfg(test)]
mod tests;
