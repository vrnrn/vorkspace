//! A compact, derived index of explicit Bot request links. Existing submissions
//! remain the only delivery authority. No provider bodies or archive-wide value
//! are loaded or rewritten when a roster changes.
use super::Store;
use crate::bot::{AskState, BotTask, RequestOrigin, Roster};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

const ROOT: &str = "bot-request/";
const ORDER: &str = "bot-request-order/";
const WORK: &str = "bot-work/";
const TASK_LINK: &str = "bot-task-result/";
const TASK_SOURCE: &str = "bot-task-source/";
const MAX_RECORD_BYTES: usize = 16 * 1024;
const HISTORY_QUERY: &str = "SELECT o.key,CASE WHEN octet_length(h.value)<=?4 THEN h.value END
    FROM settings o JOIN settings h ON h.key=o.value
    WHERE o.key>=?1 AND o.key<?2 AND o.key<?3
    AND EXISTS(SELECT 1 FROM sessions WHERE id=json_extract(h.value,'$.origin.session'))
    ORDER BY o.key DESC LIMIT ?5";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotRequestCursor {
    pub updated_at: u64,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotRequestSummary {
    pub origin: RequestOrigin,
    pub bot_id: String,
    pub title: String,
    pub updated_at: u64,
    /// Large requests report a lower bound rather than partial progress.
    pub progress: Option<BotRequestProgress>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BotRequestProgress {
    /// Distinct working conversations used by this request. A continuation
    /// can produce another run and report in the same session.
    pub session_count: usize,
    /// Runs, excluding instructions replaced before the run settled.
    pub task_count: usize,
    /// Includes failed and stopped attempts. Their reports can still be received.
    pub finished_tasks: usize,
    pub failed_tasks: usize,
    pub stopped_tasks: usize,
    pub delivered_tasks: usize,
    pub peer_count: usize,
    pub answered_peers: usize,
    pub delivered_peers: usize,
    /// Final task and peer reports only. Work still in flight has nothing to deliver.
    pub no_report_needed: usize,
    pub unconfirmed_deliveries: usize,
    pub failed_deliveries: usize,
}

impl BotRequestProgress {
    pub const LIMIT: usize = 50;

    fn summarize(records: &[BotWorkRecord]) -> Self {
        let mut totals = Self::default();
        let mut sessions = std::collections::HashSet::new();
        for record in records {
            let delivered = record.delivery == BotWorkDelivery::Accepted;
            match &record.kind {
                BotWorkKind::Task { .. } if record.superseded => continue,
                BotWorkKind::Task { task } => {
                    sessions.insert(record.session);
                    totals.task_count += 1;
                    let Some(result) = &task.result else { continue };
                    totals.finished_tasks += 1;
                    totals.failed_tasks +=
                        usize::from(result.outcome == crate::bot::TaskOutcome::Failed);
                    totals.stopped_tasks +=
                        usize::from(result.outcome == crate::bot::TaskOutcome::Stopped);
                    totals.delivered_tasks += usize::from(delivered);
                }
                BotWorkKind::Peer { state, .. } => {
                    totals.peer_count += 1;
                    if *state != AskState::Finished {
                        continue;
                    }
                    totals.answered_peers += 1;
                    totals.delivered_peers += usize::from(delivered);
                }
            }
            match record.delivery {
                BotWorkDelivery::Unconfirmed => totals.unconfirmed_deliveries += 1,
                BotWorkDelivery::Failed => totals.failed_deliveries += 1,
                BotWorkDelivery::NotNeeded => totals.no_report_needed += 1,
                BotWorkDelivery::Pending | BotWorkDelivery::Accepted => {}
            }
        }
        totals.session_count = sessions.len();
        totals
    }
}

#[derive(Clone, Debug)]
pub struct BotRequestPage {
    pub requests: Vec<BotRequestSummary>,
    pub before: Option<BotRequestCursor>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BotWorkKind {
    Task {
        task: BotTask,
    },
    Peer {
        request_id: String,
        from: String,
        state: AskState,
        answer_end_row: Option<usize>,
        #[serde(default)]
        summary: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BotWorkDelivery {
    /// The requesting Bot stopped the task itself. No result message is sent.
    NotNeeded,
    #[default]
    Pending,
    Accepted,
    Unconfirmed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotWorkRecord {
    pub id: String,
    pub bot_id: String,
    pub origin: RequestOrigin,
    pub session: i64,
    pub title: String,
    pub updated_at: u64,
    pub kind: BotWorkKind,
    /// A running task received replacement instructions before settling.
    pub superseded: bool,
    /// Recomputed from the existing owner on read, never an independent receipt.
    #[serde(skip)]
    pub delivery: BotWorkDelivery,
    /// Session and message of the existing result submission, if one exists.
    pub delivery_session: Option<i64>,
    pub delivery_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<super::BotEvidenceSource>,
}

#[derive(Clone, Debug)]
pub struct BotWorkPage {
    pub work: Vec<BotWorkRecord>,
    pub after: Option<String>,
    pub has_more: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    origin: RequestOrigin,
    bot_id: String,
    updated_at: u64,
}

fn suffix(origin: &RequestOrigin) -> String {
    format!("{}/{}/", origin.session, origin.message_id)
}

fn work_key(origin: &RequestOrigin, id: &str) -> String {
    format!("{WORK}{}{id}", suffix(origin))
}

fn root_key(origin: &RequestOrigin) -> String {
    format!("{ROOT}{}", suffix(origin))
}

fn order_key(origin: &RequestOrigin, updated_at: u64) -> String {
    format!("{ORDER}{updated_at:020}/{}", suffix(origin))
}

fn task_link_key(session: i64, message: &str) -> String {
    format!("{TASK_LINK}{session}/{message}")
}

fn encoded(value: &impl Serialize) -> Result<String, String> {
    let raw = serde_json::to_string(value).map_err(|e| e.to_string())?;
    if raw.len() > MAX_RECORD_BYTES {
        return Err("Bot work metadata exceeds its bounded index record".into());
    }
    Ok(raw)
}

impl Store {
    /// Every session run and assignment passes through here in the same
    /// transaction that would start it.
    fn check_run_budget(&self, record: &BotWorkRecord) -> Result<(), String> {
        let starting = match &record.kind {
            BotWorkKind::Task { task } => task.result.is_none(),
            BotWorkKind::Peer { state, .. } => *state == AskState::New,
        };
        if !starting {
            return Ok(());
        }
        let prefix = format!("{WORK}{}", suffix(&record.origin));
        let used: Option<i64> = self
            .conn
            .query_row(
                "SELECT CASE WHEN EXISTS(SELECT 1 FROM settings WHERE key=?3) THEN NULL
                        ELSE (SELECT COUNT(*) FROM settings WHERE key>?1 AND key<?2) END",
                params![
                    prefix,
                    format!("{prefix}\u{10ffff}"),
                    work_key(&record.origin, &record.id)
                ],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if used.is_some_and(|used| used >= crate::work::RUNS_PER_REQUEST) {
            return Err(format!(
                "This request has already started {} sessions and assignments. Report progress and ask the user whether to continue.",
                crate::work::RUNS_PER_REQUEST
            ));
        }
        Ok(())
    }

    fn save_bot_work(&self, roster: &Roster, mut record: BotWorkRecord) -> Result<(), String> {
        let source_exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                [record.origin.session],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !record.origin.valid() || !source_exists {
            return Ok(());
        }
        let owner = roster
            .bots
            .iter()
            .find(|bot| bot.owns_internal_session(record.origin.session));
        let owner_id = if let Some(raw) = self.setting(&root_key(&record.origin))? {
            let saved: Header = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            // Resetting a Bot replaces its main chat, not the origin of work
            // it already delegated. Keep the committed owner while it exists;
            // a different Bot claiming the old session cannot inherit it.
            if owner.is_some_and(|owner| owner.id != saved.bot_id)
                || roster.get(&saved.bot_id).is_none()
            {
                return Ok(());
            }
            let previous = order_key(&record.origin, saved.updated_at);
            if previous != order_key(&record.origin, record.updated_at) {
                self.conn
                    .execute("DELETE FROM settings WHERE key=?1", [previous])
                    .map_err(|e| e.to_string())?;
            }
            saved.bot_id
        } else {
            let Some(owner) = owner else { return Ok(()) };
            owner.id.clone()
        };
        record.title = crate::response::limit(&record.title, 160);
        self.check_run_budget(&record)?;
        let previous =
            if record.evidence.is_none() || matches!(record.kind, BotWorkKind::Peer { .. }) {
                self.setting(&work_key(&record.origin, &record.id))?
            } else {
                None
            };
        if let Some(raw) = previous {
            let mut previous: BotWorkRecord =
                serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            if record.evidence.is_none() {
                record.evidence = previous.evidence.clone();
            }
            if let BotWorkKind::Peer { request_id, .. } = &record.kind {
                if previous.delivery_session != record.delivery_session {
                    // A reset can move a never-attempted reply to the new chat.
                    // An existing attempt belongs to its original recipient,
                    // including a refusal awaiting an explicit retry there.
                    let mut delivery = self.work_delivery(&previous)?;
                    let pending_ack = roster.get(&record.bot_id).is_some_and(|bot| {
                        bot.asks.iter().any(|ask| {
                            ask.id == *request_id
                                && ask
                                    .pending_answer()
                                    .is_some_and(|(stage, _)| stage == AskState::Delegated)
                        })
                    });
                    if !matches!(
                        delivery,
                        BotWorkDelivery::Accepted
                            | BotWorkDelivery::Unconfirmed
                            | BotWorkDelivery::Failed
                    ) && pending_ack
                    {
                        previous.delivery_message = Some(format!("peer-{request_id}-started"));
                        delivery = self.work_delivery(&previous)?;
                    }
                    if matches!(
                        delivery,
                        BotWorkDelivery::Accepted
                            | BotWorkDelivery::Unconfirmed
                            | BotWorkDelivery::Failed
                    ) {
                        record.delivery_session = previous.delivery_session;
                    }
                }
            }
        }
        if let BotWorkKind::Task { task } = &mut record.kind {
            task.title = crate::response::limit(&task.title, 160);
            if let Some(result) = &mut task.result {
                result.summary = crate::response::limit(&result.summary, 480);
            }
            if let Some(message) = &task.message_id {
                self.save_setting(
                    &task_link_key(task.session, message),
                    &work_key(&record.origin, &record.id),
                )?;
            }
        }
        self.save_setting(&work_key(&record.origin, &record.id), &encoded(&record)?)?;
        let header = Header {
            origin: record.origin.clone(),
            bot_id: owner_id,
            updated_at: record.updated_at,
        };
        self.save_setting(&root_key(&record.origin), &encoded(&header)?)?;
        self.save_setting(
            &order_key(&record.origin, record.updated_at),
            &root_key(&record.origin),
        )
    }

    /// Called within the roster's write transaction. Only changed, explicitly
    /// linked records are projected; legacy work stays unassociated.
    pub(super) fn index_bot_work(&self, previous: &Roster, next: &Roster) -> Result<(), String> {
        let now = crate::time::now_ms();
        for bot in &next.bots {
            let old = previous.get(&bot.id);
            for task in &bot.tasks {
                let prior =
                    old.and_then(|bot| bot.tasks.iter().find(|old| old.session == task.session));
                if prior == Some(task) {
                    continue;
                }
                if let Some(prior) = prior.filter(|prior| {
                    prior.message_id != task.message_id
                        && (prior.result.is_none()
                            || (task.result.is_some() && prior.started_at == task.started_at))
                }) {
                    if let (Some(origin), Some(message)) =
                        (&prior.request_origin, &prior.message_id)
                    {
                        let key = work_key(origin, &format!("task-{}-{message}", prior.session));
                        if let Some(raw) = self.setting(&key)? {
                            let mut record: BotWorkRecord =
                                serde_json::from_str(&raw).map_err(|e| e.to_string())?;
                            record.superseded = true;
                            self.save_setting(&key, &encoded(&record)?)?;
                        }
                    }
                }
                let (Some(origin), Some(message)) = (&task.request_origin, &task.message_id) else {
                    continue;
                };
                self.save_bot_work(
                    next,
                    BotWorkRecord {
                        id: format!("task-{}-{message}", task.session),
                        bot_id: bot.id.clone(),
                        origin: origin.clone(),
                        session: task.session,
                        title: task.title.clone(),
                        updated_at: now,
                        kind: BotWorkKind::Task {
                            task: BotTask {
                                queued_prompt: None,
                                ..task.clone()
                            },
                        },
                        superseded: false,
                        delivery: BotWorkDelivery::Pending,
                        delivery_session: bot.session_id,
                        delivery_message: task
                            .result
                            .as_ref()
                            .and_then(|result| result.batch.clone()),
                        evidence: match &task.result {
                            Some(result) if result.outcome == crate::bot::TaskOutcome::Done => self
                                .capture_bot_result(
                                    task.session,
                                    task.message_id.as_deref(),
                                    result.end_row,
                                    result.history_revision,
                                )?,
                            _ => None,
                        },
                    },
                )?;
            }
            for ask in &bot.asks {
                let recipient_changed = previous.get(&ask.from).and_then(|bot| bot.session_id)
                    != next.get(&ask.from).and_then(|bot| bot.session_id);
                if old.is_some_and(|bot| bot.asks.contains(ask)) && !recipient_changed {
                    continue;
                }
                let (Some(origin), Some(session)) = (&ask.request_origin, bot.session_id) else {
                    continue;
                };
                self.save_bot_work(
                    next,
                    BotWorkRecord {
                        id: format!("peer-{}", ask.id),
                        bot_id: bot.id.clone(),
                        origin: origin.clone(),
                        session,
                        title: format!(
                            "{} → {}",
                            next.get(&ask.from)
                                .map(|bot| bot.label())
                                .unwrap_or_default(),
                            bot.label()
                        ),
                        updated_at: now,
                        kind: BotWorkKind::Peer {
                            request_id: ask.id.clone(),
                            from: ask.from.clone(),
                            state: ask.state,
                            answer_end_row: ask.answer_end_row,
                            summary: crate::response::limit(
                                ask.answer
                                    .as_deref()
                                    .or(ask.acknowledgement.as_deref())
                                    .unwrap_or_default(),
                                480,
                            ),
                        },
                        superseded: false,
                        delivery: BotWorkDelivery::Pending,
                        delivery_session: next.get(&ask.from).and_then(|bot| bot.session_id),
                        delivery_message: Some(format!("peer-{}-answer", ask.id)),
                        evidence: if ask.state == AskState::Finished && ask.answer_end_row.is_some()
                        {
                            match self.bot_peer_result_source(
                                session,
                                &ask.id,
                                ask.last_report.as_deref(),
                            )? {
                                Some(source) => Some(source),
                                None => self.capture_bot_result(
                                    session,
                                    None,
                                    ask.answer_end_row,
                                    ask.answer_history_revision,
                                )?,
                            }
                        } else {
                            None
                        },
                    },
                )?;
            }
        }
        for removed in previous
            .bots
            .iter()
            .filter(|bot| next.get(&bot.id).is_none())
        {
            self.conn
                .execute(
                    "DELETE FROM settings WHERE key>=?1 AND key<?2
                   AND (json_extract(value,'$.botId')=?3 OR json_extract(value,'$.kind.from')=?3)",
                    params![WORK, "bot-work0", removed.id],
                )
                .map_err(|e| e.to_string())?;
            self.conn.execute(
                "DELETE FROM settings WHERE key>=?1 AND key<?2 AND json_extract(value,'$.botId')=?3",
                params![ROOT, "bot-request0", removed.id],
            ).map_err(|e| e.to_string())?;
        }
        if previous.bots.iter().any(|bot| next.get(&bot.id).is_none()) {
            self.prune_empty_bot_requests()?;
        }
        Ok(())
    }

    /// Returns whether anything was linked. The caller prunes once afterwards,
    /// because that looks at the whole index.
    pub(super) fn delete_bot_work_session(&self, session: i64) -> Result<bool, String> {
        self.conn
            .execute(
                "DELETE FROM settings WHERE key=?1",
                [format!("{TASK_SOURCE}{session}")],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "DELETE FROM settings WHERE ((key>=?1 AND key<?2) OR (key>=?3 AND key<?4))
               AND (json_extract(value,'$.origin.session')=?5 OR json_extract(value,'$.session')=?5
                    OR json_extract(value,'$.deliverySession')=?5)",
                params![ROOT, "bot-request0", WORK, "bot-work0", session],
            )
            .map(|removed| removed > 0)
            .map_err(|e| e.to_string())
    }

    pub(super) fn prune_empty_bot_requests(&self) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM settings AS w WHERE w.key>=?1 AND w.key<?2 AND NOT EXISTS(
                SELECT 1 FROM settings r
                WHERE r.key=?3||json_extract(w.value,'$.origin.session')||'/'
                             ||json_extract(w.value,'$.origin.messageId')||'/'
            )",
                params![WORK, "bot-work0", ROOT],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "DELETE FROM settings AS r WHERE r.key>=?1 AND r.key<?2 AND NOT EXISTS(
                SELECT 1 FROM settings w
                WHERE w.key>=?3||substr(r.key,length(?1)+1)
                  AND w.key<?3||substr(r.key,length(?1)+1)||?4
            )",
                params![ROOT, "bot-request0", WORK, "\u{10ffff}"],
            )
            .map_err(|e| e.to_string())?;
        for (start, end) in [
            (ORDER, "bot-request-order0"),
            (TASK_LINK, "bot-task-result0"),
        ] {
            self.conn
                .execute(
                    "DELETE FROM settings AS p WHERE p.key>=?1 AND p.key<?2
                   AND NOT EXISTS(SELECT 1 FROM settings s WHERE s.key=p.value)",
                    params![start, end],
                )
                .map_err(|e| e.to_string())?;
        }
        self.conn
            .execute(
                "DELETE FROM settings AS p WHERE p.key>=?1 AND p.key<?2 AND NOT EXISTS(
                SELECT 1 FROM settings s WHERE s.key=?3||substr(p.key,length(?1)+1)||'/'||p.value
            )",
                params![TASK_SOURCE, "bot-task-source0", TASK_LINK],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn work_delivery(&self, record: &BotWorkRecord) -> Result<BotWorkDelivery, String> {
        // A Bot stopping its own task settles it locally without a batch.
        // For a normal report, a submission takes precedence over roster state.
        let fallback = match &record.kind {
            BotWorkKind::Task { task } => match &task.result {
                Some(result)
                    if result.delivered
                        && result.batch.is_none()
                        && result.outcome == crate::bot::TaskOutcome::Stopped =>
                {
                    BotWorkDelivery::NotNeeded
                }
                Some(result) if result.delivered => BotWorkDelivery::Accepted,
                _ => BotWorkDelivery::Pending,
            },
            BotWorkKind::Peer { .. } => BotWorkDelivery::Pending,
        };
        let (Some(session), Some(message)) =
            (record.delivery_session, record.delivery_message.as_deref())
        else {
            return Ok(fallback);
        };
        let state: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT phase,outcome FROM local_submissions
             WHERE session_id=?1 AND user_turn_id=?2
             ORDER BY rowid DESC LIMIT 1",
                params![session, message],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(match state {
            Some((_, Some(outcome))) if outcome == "completed" || outcome == "interrupted" => {
                BotWorkDelivery::Accepted
            }
            Some((phase, _)) if phase == "accepted" => BotWorkDelivery::Accepted,
            Some((_, Some(outcome))) if outcome == "failed" => BotWorkDelivery::Failed,
            Some(_) => BotWorkDelivery::Unconfirmed,
            None => fallback,
        })
    }

    pub(super) fn has_bot_task_result_link(
        &self,
        session: i64,
        message: &str,
    ) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",
                [task_link_key(session, message)],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    pub(super) fn index_bot_task_prompt(&self, session: i64, message: &str) -> Result<(), String> {
        let key = format!("{TASK_SOURCE}{session}");
        if self.has_bot_task_result_link(session, message)? {
            self.save_setting(&key, message)
        } else {
            self.conn
                .execute("DELETE FROM settings WHERE key=?1", [key])
                .map_err(|e| e.to_string())?;
            Ok(())
        }
    }

    pub(super) fn index_bot_task_settlement(
        &self,
        receipt: &super::SubmissionReceipt,
    ) -> Result<(), String> {
        let Some(message) = self.setting(&format!("{TASK_SOURCE}{}", receipt.session_id))? else {
            return Ok(());
        };
        let Some(key) = self.setting(&task_link_key(receipt.session_id, &message))? else {
            return Ok(());
        };
        let Some(raw) = self.setting(&key)? else {
            return Ok(());
        };
        if raw.len() > MAX_RECORD_BYTES {
            return Err("Bot work metadata exceeds its bounded read limit".into());
        }
        let mut record: BotWorkRecord = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if record.evidence.is_some() {
            return Ok(());
        };
        let (_, end) = self.history_end(receipt.session_id)?;
        record.evidence = self.capture_bot_result(
            receipt.session_id,
            Some(&message),
            Some(end),
            Some(self.session_history_revision(receipt.session_id)?),
        )?;
        self.save_setting(&key, &encoded(&record)?)
    }

    /// Read only the successful answer proved for this task attempt. A saved
    /// fingerprint survives later appends. Pre-index results need the exact
    /// history revision captured at completion; coordinates alone prove nothing.
    /// The returned revision must still match immediately before dispatch.
    pub fn bot_task_report(&self, task: &BotTask) -> Result<Option<(String, i64)>, String> {
        let Some(result) = task
            .result
            .as_ref()
            .filter(|result| result.outcome == crate::bot::TaskOutcome::Done)
        else {
            return Ok(None);
        };
        let tx = self
            .conn
            .is_autocommit()
            .then(|| self.conn.unchecked_transaction())
            .transpose()
            .map_err(|e| e.to_string())?;
        let revision = self.session_history_revision(task.session)?;
        let mut source = None;
        if let (Some(origin), Some(message)) = (&task.request_origin, &task.message_id) {
            if let Some(record) =
                self.bot_work_record(origin, &format!("task-{}-{message}", task.session))?
            {
                let BotWorkKind::Task { task: saved } = &record.kind else {
                    return Ok(None);
                };
                if record.superseded
                    || saved.session != task.session
                    || saved.message_id != task.message_id
                    || saved.started_at != task.started_at
                    || saved.request_origin != task.request_origin
                    || saved.peer_request != task.peer_request
                    || saved.peer_hop != task.peer_hop
                {
                    return Ok(None);
                }
                source = record.evidence;
            }
        }
        let source = match source {
            Some(source) => Some(source),
            None => self.capture_bot_result(
                task.session,
                task.message_id.as_deref(),
                result.end_row,
                result.history_revision,
            )?,
        };
        let report = match source {
            Some(source) => self
                .read_bot_result_source(task.session, &source, 12_001)?
                .map(|evidence| {
                    (
                        evidence
                            .text
                            .trim()
                            .replace("\r\n", "\n")
                            .replace('\r', "\n"),
                        revision,
                    )
                }),
            None => None,
        };
        if let Some(tx) = tx {
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(report)
    }

    /// Revalidate one exact archived record without paging unrelated work.
    pub fn bot_work_record(
        &self,
        origin: &RequestOrigin,
        id: &str,
    ) -> Result<Option<BotWorkRecord>, String> {
        if !origin.valid() || id.is_empty() || id.len() > 1024 || id.contains('/') {
            return Err("Invalid Bot work identity".into());
        }
        if self.setting(&root_key(origin))?.is_none() {
            return Ok(None);
        }
        let raw: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT CASE WHEN octet_length(value)<=?2 THEN value END FROM settings
             WHERE key=?1
               AND EXISTS(SELECT 1 FROM sessions WHERE id=json_extract(value,'$.origin.session'))
               AND EXISTS(SELECT 1 FROM sessions WHERE id=json_extract(value,'$.session'))",
                params![work_key(origin, id), MAX_RECORD_BYTES as i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(raw) = raw else { return Ok(None) };
        let mut record: BotWorkRecord =
            serde_json::from_str(&raw.ok_or("Bot work metadata exceeds its bounded read limit")?)
                .map_err(|e| e.to_string())?;
        record.delivery = self.work_delivery(&record)?;
        Ok(Some(record))
    }

    /// Read off the UI thread. Both record count and each stored payload are
    /// bounded before they cross SQLite; no transcript is read.
    pub fn bot_request_work(
        &self,
        origin: &RequestOrigin,
        after: Option<&str>,
        limit: usize,
    ) -> Result<BotWorkPage, String> {
        if !origin.valid() {
            return Err("Invalid Bot request origin".into());
        }
        if self.setting(&root_key(origin))?.is_none() {
            return Ok(BotWorkPage {
                work: Vec::new(),
                after: None,
                has_more: false,
            });
        }
        let prefix = format!("{WORK}{}", suffix(origin));
        let end = format!("{prefix}\u{10ffff}");
        let after = after
            .filter(|key| key.starts_with(&prefix))
            .unwrap_or(&prefix);
        let limit = limit.clamp(1, 50);
        let mut query = self
            .conn
            .prepare(
                "SELECT key,CASE WHEN octet_length(value)<=?4 THEN value END FROM settings
             WHERE key>?1 AND key<?2
               AND EXISTS(SELECT 1 FROM sessions WHERE id=json_extract(value,'$.origin.session'))
               AND EXISTS(SELECT 1 FROM sessions WHERE id=json_extract(value,'$.session'))
             ORDER BY key LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map(
                params![after, end, limit as i64 + 1, MAX_RECORD_BYTES as i64],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for row in rows {
            let (key, raw) = row.map_err(|e| e.to_string())?;
            let mut record: BotWorkRecord = serde_json::from_str(
                &raw.ok_or("Bot work metadata exceeds its bounded read limit")?,
            )
            .map_err(|e| e.to_string())?;
            record.delivery = self.work_delivery(&record)?;
            entries.push((key, record));
        }
        let has_more = entries.len() > limit;
        entries.truncate(limit);
        let after = has_more.then(|| entries.last().expect("nonempty page").0.clone());
        Ok(BotWorkPage {
            work: entries.into_iter().map(|(_, record)| record).collect(),
            after,
            has_more,
        })
    }

    /// Probe keys first. Execution should not decode a long request's entire
    /// archive or look up the receipt for every historical attempt.
    fn request_preview(
        &self,
        origin: &RequestOrigin,
    ) -> Result<Option<Vec<BotWorkRecord>>, String> {
        let prefix = format!("{WORK}{}", suffix(origin));
        let end = format!("{prefix}\u{10ffff}");
        let more: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM settings WHERE key>?1 AND key<?2 LIMIT 1 OFFSET ?3
                )",
                params![prefix, end, BotRequestProgress::LIMIT as i64],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if more {
            return Ok(None);
        }
        // Use the detail view's receipt rules, including superseded attempts.
        let page = self.bot_request_work(origin, None, BotRequestProgress::LIMIT)?;
        Ok((!page.has_more).then_some(page.work))
    }

    // Replace only Vorkspace’s exact Start instruction on a linked ticket.
    // Never infer a link from an ID mentioned in someone’s message.
    fn request_title(&self, prompt: String, records: &[BotWorkRecord]) -> String {
        let id = records
            .iter()
            .filter_map(|record| match &record.kind {
                BotWorkKind::Task { task } => task.ticket.as_deref(),
                BotWorkKind::Peer { .. } => None,
            })
            .find(|id| prompt == crate::work::start_request(id));
        id.and_then(|id| self.ticket_header(id).ok())
            .map(|ticket| format!("{} · {}", ticket.id, ticket.title))
            .unwrap_or(prompt)
    }

    pub fn bot_request_history(
        &self,
        before: Option<&BotRequestCursor>,
        limit: usize,
    ) -> Result<BotRequestPage, String> {
        let limit = limit.clamp(1, 50);
        let key = before.map_or("\u{10ffff}", |cursor| cursor.key.as_str());
        let mut query = self
            .conn
            .prepare(HISTORY_QUERY)
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map(
                params![
                    ORDER,
                    "bot-request-order0",
                    key,
                    MAX_RECORD_BYTES as i64,
                    limit as i64 + 1
                ],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let mut headers = Vec::new();
        for row in rows {
            let (key, raw) = row.map_err(|e| e.to_string())?;
            let header: Header = serde_json::from_str(
                &raw.ok_or("Bot request metadata exceeds its bounded read limit")?,
            )
            .map_err(|e| e.to_string())?;
            headers.push((key, header));
        }
        let has_more = headers.len() > limit;
        headers.truncate(limit);
        let before = has_more.then(|| {
            let (key, header) = headers.last().expect("nonempty page");
            BotRequestCursor {
                updated_at: header.updated_at,
                key: key.clone(),
            }
        });
        let mut requests = Vec::new();
        for (_, header) in headers {
            // The original submission alone is insufficient after an edit.
            let title = self
                .bot_request_prompt(&header.origin, 160)?
                .map(|source| source.text)
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_default();
            let records = self.request_preview(&header.origin)?;
            requests.push(BotRequestSummary {
                progress: records.as_deref().map(BotRequestProgress::summarize),
                origin: header.origin,
                bot_id: header.bot_id,
                title: self.request_title(title, records.as_deref().unwrap_or_default()),
                updated_at: header.updated_at,
            });
        }
        Ok(BotRequestPage {
            requests,
            before,
            has_more,
        })
    }
}

#[cfg(test)]
mod tests;
