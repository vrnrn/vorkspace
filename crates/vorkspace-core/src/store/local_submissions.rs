//! Durable local acceptance receipts. A reservation never authorizes replay:
//! provider I/O and SQLite cannot form an exactly-once transaction.
use std::time::{SystemTime, UNIX_EPOCH};
use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};

use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Store;

const MAX_PAYLOAD_BYTES: usize = 64 << 20;
const MAX_USER_TURN_BYTES: usize = 8 << 20;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionInput {
    pub attempt_id: String,
    pub user_turn_id: String,
    pub payload_json: String,
    pub user_turn: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionReceipt {
    pub attempt_id: String,
    pub user_turn_id: String,
    pub session_id: i64,
    pub signature: String,
    pub phase: String,
    pub outcome: Option<String>,
    pub error: Option<String>,
    pub user_turn: Option<serde_json::Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubmissionReservation {
    pub created: bool,
    pub receipt: SubmissionReceipt,
}

#[derive(Serialize)]
pub struct SubmissionClaim {
    pub claimed: bool,
    pub receipt: SubmissionReceipt,
}

fn instance() -> &'static str {
    static INSTANCE: OnceLock<String> = OnceLock::new();
    INSTANCE.get_or_init(|| {
        crate::process::identity(std::process::id())
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string())
    })
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn owner_alive(pid: u32, owner: &str) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    if owner.contains(':') {
        if let Some(current) = crate::process::identity(pid) {
            return current == owner;
        }
    }
    pid_alive(pid)
}

pub(super) fn pid_alive(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    unsafe {
        libc::kill(pid as i32, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

/// Attempts whose workers relinquished ownership before SQLite could settle them.
fn closed_attempts() -> &'static Mutex<HashSet<(String, String)>> {
    static CLOSED: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    CLOSED.get_or_init(Mutex::default)
}
fn connection_identity(conn: &Connection) -> String {
    conn.path()
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("memory:{conn:p}"))
}
/// A worker can relinquish acceptance ownership even while unwinding through
/// a poisoned UI store lock. It contains identity only, never a connection.
#[derive(Clone, Debug)]
pub struct SubmissionOwner(String);
impl SubmissionOwner {
    pub fn release(&self, attempt: &str) {
        closed_attempts()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((self.0.clone(), attempt.to_owned()));
    }

    fn has_released(&self, attempt: &str) -> bool {
        closed_attempts()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&(self.0.clone(), attempt.to_owned()))
    }
}
fn recover_unresolved(conn: &Connection, session: Option<i64>) -> rusqlite::Result<()> {
    let sql = if session.is_some() {
        "SELECT attempt_id,owner_pid,owner_instance FROM local_submissions
         WHERE phase IN ('reserved','dispatching','accepted') AND session_id=?1"
    } else {
        "SELECT attempt_id,owner_pid,owner_instance FROM local_submissions
         WHERE phase IN ('reserved','dispatching','accepted')"
    };
    let mut statement = conn.prepare(sql)?;
    let owners = statement
        .query_map(rusqlite::params_from_iter(session), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let identity = SubmissionOwner(connection_identity(conn));
    for (attempt, pid, owner) in owners {
        if !identity.has_released(&attempt) && (owner == instance() || owner_alive(pid, &owner)) {
            continue;
        }
        // A dead writer before dispatch leaves a retryable draft. After a
        // confirmed prompt, only the outcome of the turn is missing.
        let message =
            "The provider may have received this message. Check its history before trying again.";
        conn.execute(
            "UPDATE local_submissions SET
               phase=CASE phase WHEN 'dispatching' THEN 'uncertain' ELSE 'settled' END,
               outcome=CASE phase WHEN 'reserved' THEN 'failed' WHEN 'accepted' THEN 'interrupted' END,
               error=CASE phase WHEN 'reserved' THEN 'The request ended before dispatch.'
                      WHEN 'accepted' THEN 'The provider received the message. The runner stopped before recording a final result.'
                      ELSE ?1 END,
               updated_at=?2
             WHERE attempt_id=?3 AND owner_instance=?4 AND phase IN ('reserved','dispatching','accepted')",
            params![message, now(), attempt, owner],
        )?;
        closed_attempts()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(identity.0.clone(), attempt));
    }
    Ok(())
}

pub(crate) fn delete_session(conn: &Connection, session_id: i64) -> rusqlite::Result<()> {
    // Keep identity/signature tombstones; a delayed retry cannot reserve this
    // attempt again under a different session after transcript deletion.
    conn.execute("UPDATE local_submissions SET phase='settled',outcome='failed',error='This session was deleted; this attempt cannot be dispatched.',user_turn_json=NULL,updated_at=?1 WHERE session_id=?2", params![now(),session_id])?;
    Ok(())
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 512
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-:".contains(&c))
    {
        return Err("Invalid local submission identity".into());
    }
    Ok(())
}

fn get(conn: &Connection, attempt_id: &str) -> Result<Option<SubmissionReceipt>, String> {
    conn.query_row(
        "SELECT attempt_id,user_turn_id,session_id,signature,phase,outcome,error,user_turn_json
         FROM local_submissions WHERE attempt_id=?1",
        [attempt_id],
        receipt_row,
    )
    .optional()
    .map_err(|e| e.to_string())
}

fn receipt_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SubmissionReceipt> {
    Ok(SubmissionReceipt {
        attempt_id: row.get(0)?,
        user_turn_id: row.get(1)?,
        session_id: row.get(2)?,
        signature: row.get(3)?,
        phase: row.get(4)?,
        outcome: row.get(5)?,
        error: row.get(6)?,
        user_turn: row
            .get_ref(7)?
            .as_str_or_null()?
            .and_then(|raw| serde_json::from_str(raw).ok()),
    })
}

fn sanitize_user_turn(
    mut value: serde_json::Value,
    user_turn_id: &str,
) -> Result<serde_json::Value, String> {
    if value["id"].as_str() != Some(user_turn_id) || value["role"].as_str() != Some("user") {
        return Err("Local submission user turn does not match its identity".into());
    }
    let text = value["text"]
        .as_str()
        .ok_or("Local submission user turn needs text")?;
    if text.len() > MAX_USER_TURN_BYTES {
        return Err("Local submission recovery row is too large".into());
    }
    let mut clean = serde_json::json!({"id":user_turn_id,"role":"user"});
    clean["text"] = value["text"].take();
    for key in ["internal", "localSubmissionOwned"] {
        if value[key] == true {
            clean[key] = serde_json::Value::Bool(true);
        }
    }
    if value["intent"] == "plan" {
        clean["intent"] = value["intent"].clone();
    }
    if let Some(attachments) = value["attachments"].as_array() {
        if attachments.len() > 512 {
            return Err("Too many local submission attachment metadata rows".into());
        }
        let mut metadata = Vec::new();
        for attachment in attachments {
            let mut file = serde_json::Map::new();
            for key in ["id", "name", "mimeType", "kind"] {
                let field = attachment[key]
                    .as_str()
                    .filter(|text| text.len() <= 65536)
                    .ok_or("Invalid local submission attachment metadata")?;
                file.insert(key.into(), field.into());
            }
            if !matches!(
                attachment["kind"].as_str(),
                Some("image" | "audio" | "file")
            ) {
                return Err("Invalid local submission attachment kind".into());
            }
            let size = attachment["size"]
                .as_u64()
                .ok_or("Invalid local submission attachment size")?;
            file.insert("size".into(), size.into());
            if let Some(path) = attachment["path"].as_str().filter(|path| {
                path.len() <= 65536 && !path.starts_with("blob:") && !path.starts_with("data:")
            }) {
                file.insert("path".into(), path.into());
            }
            metadata.push(serde_json::Value::Object(file));
        }
        clean["attachments"] = metadata.into();
    }
    Ok(clean)
}

#[cfg(test)]
fn reserve(conn: &Connection, input: SubmissionInput) -> Result<SubmissionReservation, String> {
    reserve_checked(conn, None, 1, input, || Ok(()))
}

fn reserve_checked(
    conn: &Connection,
    opening: Option<&str>,
    session: i64,
    input: SubmissionInput,
    check: impl FnOnce() -> Result<(), String>,
) -> Result<SubmissionReservation, String> {
    for value in [&input.attempt_id, &input.user_turn_id] {
        validate_id(value)?;
    }
    if input.payload_json.len() > MAX_PAYLOAD_BYTES {
        return Err("Local submission payload exceeds the receipt limit".into());
    }
    if !serde_json::from_str::<serde_json::Value>(&input.payload_json)
        .map_err(|e| e.to_string())?
        .is_object()
    {
        return Err("Local submission payload must be an object".into());
    }
    let mut user_turn = input
        .user_turn
        .map(|turn| sanitize_user_turn(turn, &input.user_turn_id))
        .transpose()?;
    let signature = format!("{:x}", Sha256::digest(input.payload_json.as_bytes()));
    drop(input.payload_json);
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    check()?;
    // A live input settles when delivered. Its run can still be stopped
    // later, even within the same millisecond. Bind it to the exact opening
    // attempt here, after stripping fields supplied by the caller.
    let phase = if let Some(opening) = opening {
        let turn = user_turn.as_mut().ok_or("Invalid message receipt")?;
        let planning = tx
            .query_row(
                "SELECT json_extract(user_turn_json, '$.intent') IS 'plan'
             FROM local_submissions
             WHERE session_id=?1 AND attempt_id=?2 AND owner_instance=?3
               AND phase IN ('dispatching','accepted') AND user_turn_json IS NOT NULL
               AND json_type(user_turn_json, '$.openingAttempt') IS NULL",
                params![session, opening, instance()],
                |row| row.get::<_, bool>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("The turn for this follow-up is no longer active.")?;
        turn["openingAttempt"] = opening.into();
        if planning {
            turn["intent"] = "plan".into();
        }
        "dispatching"
    } else {
        "reserved"
    };
    // Compaction has no user turn and exclusively owns provider context.
    // A live input and its running prompt share that context.
    let competing_operation = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM local_submissions WHERE session_id=?1
          AND attempt_id<>?2 AND phase IN ('reserved','dispatching','accepted')
          AND (?3 OR user_turn_json IS NULL))",
            params![session, input.attempt_id, user_turn.is_none()],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|e| e.to_string())?;
    if competing_operation {
        return Err("A local provider operation is already active in this conversation.".into());
    }
    // Bound the exact bytes that will be written, including run metadata.
    let recovery = user_turn.as_ref().map(serde_json::Value::to_string);
    if recovery
        .as_ref()
        .is_some_and(|json| json.len() > MAX_USER_TURN_BYTES)
    {
        return Err("Local submission recovery row is too large".into());
    }
    let insert = "INSERT INTO local_submissions (
        attempt_id,user_turn_id,session_id,signature,phase,owner_pid,owner_instance,
        created_at,updated_at,user_turn_json
    )
    SELECT ?1,?2,?3,?4,?9,?5,?6,?7,?7,?8
    WHERE EXISTS(SELECT 1 FROM sessions WHERE id=?3)
      AND NOT EXISTS(
          SELECT 1 FROM local_submissions WHERE session_id=?3 AND user_turn_id=?2
          AND (phase IN ('reserved','dispatching','accepted','uncertain')
               OR outcome IN ('completed','interrupted'))
      )
    ON CONFLICT(attempt_id) DO NOTHING";
    let created = tx
        .execute(
            insert,
            params![
                input.attempt_id,
                input.user_turn_id,
                session,
                signature,
                std::process::id(),
                instance(),
                now(),
                recovery,
                phase
            ],
        )
        .map_err(|e| e.to_string())?
        == 1;
    // Read through the same path recovery uses. A failed or mismatched
    // read must roll back before this attempt can reach the provider.
    let receipt = get(&tx, &input.attempt_id)?.ok_or(
        "The local send session has not been saved, was deleted, or this message already has an accepted or unconfirmed attempt; it was not replayed",
    )?;
    if receipt.session_id != session
        || receipt.user_turn_id != input.user_turn_id
        || receipt.signature != signature
        || receipt.user_turn != user_turn
    {
        return Err("Local submission ID was already used with different scope or content".into());
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(SubmissionReservation { created, receipt })
}

fn dispatch(conn: &Connection, attempt_id: &str) -> Result<SubmissionClaim, String> {
    let claimed = conn
        .execute(
            "UPDATE local_submissions SET phase='dispatching',updated_at=?1
         WHERE attempt_id=?2 AND phase='reserved' AND owner_instance=?3",
            params![now(), attempt_id, instance()],
        )
        .map_err(|e| e.to_string())?
        == 1;
    let receipt = get(conn, attempt_id)?.ok_or("Local submission does not exist")?;
    Ok(SubmissionClaim { claimed, receipt })
}

fn settle(
    conn: &Connection,
    attempt_id: &str,
    outcome: &str,
    error: Option<String>,
) -> Result<SubmissionReceipt, String> {
    if !["completed", "interrupted", "failed", "uncertain"].contains(&outcome) {
        return Err("Invalid local submission outcome".into());
    }
    let (phase, outcome) = if outcome == "uncertain" {
        ("uncertain", None)
    } else {
        ("settled", Some(outcome))
    };
    conn.execute(
        "UPDATE local_submissions SET phase=?1,outcome=?2,error=?3,updated_at=?4
         WHERE attempt_id=?5 AND phase IN ('reserved','dispatching','accepted') AND owner_instance=?6",
        params![phase, outcome, error, now(), attempt_id, instance()],
    ).map_err(|e| e.to_string())?;
    let receipt = get(conn, attempt_id)?.ok_or("Local submission does not exist")?;
    if receipt.phase != phase || receipt.outcome.as_deref() != outcome {
        return Err("Local submission can no longer be settled by this owner".into());
    }
    Ok(receipt)
}

impl Store {
    /// No provider setup remains. Reserve and claim in one write.
    pub fn begin_live_input(
        &self,
        source: &super::ProviderSource,
        opening: &str,
        input: SubmissionInput,
    ) -> Result<SubmissionReceipt, String> {
        self.require_writable()?;
        let reservation =
            reserve_checked(&self.conn, Some(opening), source.session, input, || {
                self.check_provider_source(source)
            })?;
        if !reservation.created {
            return Err("This message was already offered to the provider.".into());
        }
        Ok(reservation.receipt)
    }

    pub(super) fn settle_live_input(
        &self,
        tx: &Transaction<'_>,
        input: &SubmissionReceipt,
        outcome: &str,
        error: Option<String>,
    ) -> Result<(), String> {
        let receipt = settle(tx, &input.attempt_id, outcome, error)?;
        if input.session_id != receipt.session_id || input.user_turn_id != receipt.user_turn_id {
            return Err("This receipt does not belong to the message.".into());
        }
        if outcome == "completed" {
            self.clear_answered_question(input.session_id, &input.attempt_id)?;
        }
        Ok(())
    }

    pub fn fail_live_input(
        &self,
        input: &SubmissionReceipt,
        error: &str,
        uncertain: bool,
    ) -> Result<(), String> {
        let tx = self.write_transaction()?;
        let (outcome, detail) = if uncertain {
            (
                "uncertain",
                format!(
                    "{error} The provider may have received this message. It was never retried."
                ),
            )
        } else {
            ("failed", error.to_owned())
        };
        self.settle_live_input(&tx, input, outcome, Some(detail))?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn local_submission_owner(&self) -> SubmissionOwner {
        SubmissionOwner(connection_identity(&self.conn))
    }
    /// Recover the workspace when opening it for normal desktop use.
    /// A validation-only open does not call this.
    pub fn recover_local_submissions(&self) -> Result<(), String> {
        self.require_writable()?;
        recover_unresolved(&self.conn, None).map_err(|error| error.to_string())
    }

    /// Refresh just this conversation after loading its history or closing a worker.
    pub fn session_submission_recovery(
        &self,
        session: i64,
    ) -> Result<Option<SubmissionReceipt>, String> {
        recover_unresolved(&self.conn, Some(session)).map_err(|error| error.to_string())?;
        self.latest_unconfirmed_submission(session)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn reserve_local_submission(
        &self,
        session: i64,
        input: SubmissionInput,
    ) -> Result<SubmissionReservation, String> {
        self.reserve_submission(&self.test_source(session)?, input)
    }

    pub fn reserve_submission(
        &self,
        source: &super::ProviderSource,
        input: SubmissionInput,
    ) -> Result<SubmissionReservation, String> {
        self.reserve_submission_checked(source.session, input, || {
            self.check_provider_source(source)
        })
    }

    fn reserve_submission_checked(
        &self,
        session: i64,
        input: SubmissionInput,
        check: impl FnOnce() -> Result<(), String>,
    ) -> Result<SubmissionReservation, String> {
        self.require_writable()?;
        reserve_checked(&self.conn, None, session, input, check)
    }
    /// A local turn or compaction owns this conversation's history from its
    /// reservation until it settles. Other history writers wait for it.
    pub(super) fn local_turn_active(&self, session: i64) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM local_submissions WHERE session_id=?1 AND phase IN ('reserved','dispatching','accepted'))",
                [session],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }

    /// A working session can replace only a message the provider accepted
    /// in its current turn. Live inputs finish their own receipt immediately.
    pub(super) fn accepted_in_running_turn(
        &self,
        session: i64,
        message: &str,
    ) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(
                SELECT 1 FROM local_submissions m
                WHERE m.session_id=?1 AND m.user_turn_id=?2 AND (
                    m.phase='accepted' OR (m.outcome='completed' AND EXISTS(
                        SELECT 1 FROM local_submissions opener
                        WHERE opener.session_id=m.session_id AND opener.phase='accepted'
                          AND opener.attempt_id=json_extract(m.user_turn_json,'$.openingAttempt')
                    ))
                )
            )",
                params![session, message],
                |row| row.get(0),
            )
            .map_err(|error| error.to_string())
    }

    pub fn dispatch_submission(
        &self,
        source: &super::ProviderSource,
        attempt: &str,
    ) -> Result<SubmissionClaim, String> {
        let tx = self.write_transaction()?;
        self.check_provider_source(source)?;
        let claim = dispatch(&tx, attempt)?;
        if claim.receipt.session_id != source.session {
            return Err("Local receipt belongs to another conversation".into());
        }
        tx.commit().map_err(|error| error.to_string())?;
        Ok(claim)
    }

    /// Record delivery in the same transaction as the first confirmed prompt.
    /// The provider pipe is never touched with a database transaction open.
    pub(super) fn accept_dispatch(
        &self,
        tx: &Transaction<'_>,
        id: i64,
        attempt: &str,
    ) -> Result<(), String> {
        let changed = tx
            .execute(
                "UPDATE local_submissions SET phase='accepted',updated_at=?4
             WHERE session_id=?1 AND attempt_id=?2 AND phase='dispatching' AND owner_instance=?3",
                params![id, attempt, instance(), now()],
            )
            .map_err(|error| error.to_string())?;
        if changed != 1 {
            return Err("This session no longer owns the message being sent.".into());
        }
        self.clear_answered_question(id, attempt)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_source(&self, session: i64) -> Result<super::ProviderSource, String> {
        let summary = self.session(session)?.ok_or("Missing session")?;
        let settings = self
            .agent_preferences(session)?
            .ok_or("Missing preferences")?;
        Ok(super::ProviderSource::new(&summary, &settings))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn dispatch_local_submission(&self, attempt: &str) -> Result<SubmissionClaim, String> {
        dispatch(&self.conn, attempt)
    }

    pub fn settle_local_submission(
        &self,
        attempt: &str,
        outcome: &str,
        error: Option<String>,
    ) -> Result<SubmissionReceipt, String> {
        if outcome != "completed" {
            return settle(&self.conn, attempt, outcome, error);
        }
        let candidate: Option<(String, i64, String)> = self
            .conn
            .query_row(
                "SELECT phase,session_id,user_turn_id FROM local_submissions WHERE attempt_id=?1",
                [attempt],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let tracked = match &candidate {
            Some((phase, session, message)) if phase == "accepted" => {
                self.has_bot_task_result_link(*session, message)?
                    || self.has_bot_peer_source(*session)?
            }
            _ => false,
        };
        if !tracked {
            return settle(&self.conn, attempt, outcome, error);
        }
        let tx = self.write_transaction()?;
        let was_accepted: bool = tx
            .query_row(
                "SELECT phase='accepted' FROM local_submissions WHERE attempt_id=?1",
                [attempt],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        let receipt = settle(&tx, attempt, outcome, error)?;
        // A live-input acceptance is not the completion of its provider turn.
        // Only an already accepted initial turn can publish a result.
        if was_accepted && outcome == "completed" {
            // Optional provenance must not make a confirmed provider turn
            // appear unconfirmed or authorize a second send.
            if let Err(error) = self.index_bot_task_settlement(&receipt) {
                eprintln!("Could not index task result: {error}");
            }
            if let Err(error) = self.index_bot_peer_settlement(&receipt) {
                eprintln!("Could not index peer result: {error}");
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(receipt)
    }
    /// The receipt that decides how the run containing `message` ended. An
    /// accepted steer completes its own receipt at once, while the turn it
    /// joined can still fail. That turn's opening message has the outcome.
    pub fn run_receipt(
        &self,
        session: i64,
        message: &str,
    ) -> Result<Option<SubmissionReceipt>, String> {
        Ok(self
            .submission_for_message(session, message, true)?
            .map(|(receipt, _)| receipt))
    }

    /// Only the person can say whether a message with no acknowledgement
    /// arrived. Bound to the attempt they were looking at.
    pub fn resolve_unconfirmed(
        &self,
        session: i64,
        attempt: &str,
        received: bool,
    ) -> Result<bool, String> {
        self.require_writable()?;
        let (outcome, note) = if received {
            ("completed", None)
        } else {
            ("failed", Some("The user chose to send this again."))
        };
        self.conn
            .execute(
                "UPDATE local_submissions SET phase='settled',outcome=?1,error=?2,updated_at=?3
                 WHERE session_id=?4 AND attempt_id=?5 AND phase='uncertain'",
                params![outcome, note, now(), session, attempt],
            )
            .map(|changed| changed == 1)
            .map_err(|e| e.to_string())
    }

    /// Recover a scheduled occurrence through the same receipt that admits its CLI input.
    pub fn local_submission_by_message(
        &self,
        session: i64,
        message: &str,
    ) -> Result<Option<(SubmissionReceipt, u64)>, String> {
        self.submission_for_message(session, message, false)
    }

    /// A retry is ordered by reservation, even if the wall clock has moved.
    /// Delivery follows the message itself. Completion follows its opening.
    fn submission_for_message(
        &self,
        session: i64,
        message: &str,
        enclosing_run: bool,
    ) -> Result<Option<(SubmissionReceipt, u64)>, String> {
        let lookup = || {
            self.conn.query_row(
                "SELECT attempt_id,user_turn_id,session_id,signature,phase,outcome,error,user_turn_json,updated_at
                 FROM local_submissions
                 WHERE session_id=?1 AND attempt_id=(
                    SELECT CASE WHEN ?3 THEN COALESCE(json_extract(user_turn_json,'$.openingAttempt'),attempt_id)
                                ELSE attempt_id END
                    FROM local_submissions
                    WHERE session_id=?1 AND user_turn_id=?2 ORDER BY rowid DESC LIMIT 1
                 )",
                params![session, message, enclosing_run],
                |row| Ok((receipt_row(row)?, row.get::<_, i64>(8)?.max(0) as u64)),
            ).optional().map_err(|error| error.to_string())
        };
        let receipt = lookup()?;
        if !self.read_only
            && receipt.as_ref().is_some_and(|(receipt, _)| {
                matches!(
                    receipt.phase.as_str(),
                    "reserved" | "dispatching" | "accepted"
                )
            })
        {
            recover_unresolved(&self.conn, Some(session)).map_err(|error| error.to_string())?;
            lookup()
        } else {
            Ok(receipt)
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn local_submissions(&self, session: i64) -> Result<Vec<SubmissionReceipt>, String> {
        let mut query = self.conn.prepare("SELECT attempt_id,user_turn_id,session_id,signature,phase,outcome,error,user_turn_json FROM local_submissions WHERE session_id=?1 ORDER BY rowid").map_err(|e|e.to_string())?;
        let rows = query
            .query_map([session], receipt_row)
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string());
        rows
    }
    /// A newer refused or unconfirmed send leaves no transcript row. Check
    /// the latest attempt before offering recovery for an old interruption.
    pub fn last_send_interrupted(&self, session: i64) -> Result<bool, String> {
        // Filter *after* choosing the last reservation. Its delivery must be
        // certain before looking at the outcome of the turn it joined.
        let message: Option<String> = self
            .conn
            .query_row(
                "SELECT user_turn_id FROM local_submissions
             WHERE rowid=(SELECT MAX(rowid) FROM local_submissions WHERE session_id=?1)
               AND phase='settled' AND outcome IN ('completed','interrupted')",
                [session],
                |row| row.get(0),
            )
            .optional()
            .map_err(|error| error.to_string())?;
        let Some(message) = message else {
            return Ok(false);
        };
        Ok(self.run_receipt(session, &message)?.is_some_and(|run| {
            run.outcome.as_deref() == Some("interrupted") && run.error.as_deref() != Some("Stopped")
        }))
    }

    /// Only human sends and compactions belong to composer recovery.
    pub fn latest_unconfirmed_submission(
        &self,
        session: i64,
    ) -> Result<Option<SubmissionReceipt>, String> {
        self.conn
            .query_row(
                "SELECT attempt_id,user_turn_id,session_id,signature,phase,outcome,error,user_turn_json
                 FROM local_submissions WHERE session_id=?1 AND phase='uncertain'
                 AND COALESCE(outcome,'') != 'reviewed'
                 AND COALESCE(json_extract(user_turn_json, '$.internal'), 0) = 0
                 ORDER BY updated_at DESC,attempt_id LIMIT 1",
                [session],
                receipt_row,
            )
            .optional()
            .map_err(|error| error.to_string())
    }
    /// Dismissing a notice records review, never proof of external completion.
    /// Its uncertainty and stable-message tombstone continue to forbid replay.
    pub fn acknowledge_local_submission(&self, session: i64, attempt: &str) -> Result<(), String> {
        self.require_writable()?;
        self.conn.execute("UPDATE local_submissions SET outcome='reviewed',updated_at=?1 WHERE session_id=?2 AND attempt_id=?3 AND phase='uncertain'",params![now(),session,attempt]).map_err(|e|e.to_string())?;
        Ok(())
    }
    pub(super) fn delete_local_submissions(&self, session: i64) -> Result<(), String> {
        delete_session(&self.conn, session).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests;
