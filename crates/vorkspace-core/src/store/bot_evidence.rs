//! Exact source locators written with accepted prompts and settled results.
use super::{BotWorkRecord, Store};
use crate::bot::RequestOrigin;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const PROMPT: &str = "accepted-prompt/";
const BLOCK_BYTES: i64 = 1 << 20;
const PEER_SOURCE: &str = "bot-peer-source/";
const PEER_RESULT: &str = "bot-peer-evidence/";

#[derive(Serialize, Deserialize)]
struct PeerSource {
    message: String,
    request: String,
    report: Option<String>,
}

fn peer_result_key(session: i64, request: &str, report: Option<&str>) -> String {
    format!(
        "{PEER_RESULT}{session}/{request}/{}",
        report.unwrap_or("initial")
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotEvidenceSource {
    pub block_id: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BotWorkEvidence {
    pub session: i64,
    /// Zero-based indices in the source's projected storage rows.
    pub start_row: usize,
    pub end_row: usize,
    pub text: String,
    pub truncated: bool,
}

pub(super) fn key(origin: &RequestOrigin) -> String {
    format!("{PROMPT}{}/{}", origin.session, origin.message_id)
}

fn fingerprint(raw: &str) -> String {
    format!("{:x}", Sha256::digest(raw.as_bytes()))
}

impl Store {
    /// The caller holds the transaction that accepts this exact message and
    /// publishes the source block. The locator carries no prompt body.
    pub(super) fn index_accepted_prompt(
        &self,
        session: i64,
        message: &str,
        block: &serde_json::Value,
    ) -> Result<(), String> {
        let origin = RequestOrigin {
            session,
            message_id: message.into(),
        };
        if !origin.valid() {
            return Err("Invalid accepted prompt identity".into());
        }
        let block_id = block["id"]
            .as_str()
            .ok_or("Accepted prompt has no source block")?;
        if block_id.len() > 512 {
            return Err("Accepted prompt source identity is too large".into());
        }
        self.save_setting(&key(&origin), block_id)?;
        self.index_bot_task_prompt(session, message)?;
        let peer = if block["internal"] == true {
            block["text"].as_str().and_then(|text| {
                if let Some(peer) = crate::bot::peers::origin(text) {
                    peer.request.map(|request| PeerSource {
                        message: message.into(),
                        request,
                        report: None,
                    })
                } else {
                    crate::bot::tasks::report(text).map(|(request, report)| PeerSource {
                        message: message.into(),
                        request: request.into(),
                        report: Some(report.into()),
                    })
                }
            })
        } else {
            None
        };
        let marker = format!("{PEER_SOURCE}{session}");
        if let Some(peer) = peer {
            let raw = serde_json::to_string(&peer).map_err(|e| e.to_string())?;
            if raw.len() <= 2048 {
                self.save_setting(&marker, &raw)?;
            } else {
                self.conn
                    .execute("DELETE FROM settings WHERE key=?1", [marker])
                    .map_err(|e| e.to_string())?;
            }
        } else {
            self.conn
                .execute("DELETE FROM settings WHERE key=?1", [marker])
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(super) fn delete_accepted_prompt_locators(&self, session: i64) -> Result<(), String> {
        let prefix = format!("{PROMPT}{session}/");
        self.conn
            .execute(
                "DELETE FROM settings WHERE key>=?1 AND key<?2",
                params![prefix, format!("{prefix}\u{10ffff}")],
            )
            .map_err(|e| e.to_string())?;
        self.delete_bot_peer_evidence_session(session)?;
        Ok(())
    }

    pub(super) fn delete_bot_peer_evidence_session(&self, session: i64) -> Result<(), String> {
        let prefix = format!("{PEER_RESULT}{session}/");
        self.conn
            .execute(
                "DELETE FROM settings WHERE key=?1 OR (key>=?2 AND key<?3)",
                params![
                    format!("{PEER_SOURCE}{session}"),
                    prefix,
                    format!("{prefix}\u{10ffff}")
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(super) fn has_bot_peer_source(&self, session: i64) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1)",
                [format!("{PEER_SOURCE}{session}")],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    pub(super) fn index_bot_peer_settlement(
        &self,
        receipt: &super::SubmissionReceipt,
    ) -> Result<(), String> {
        let Some(raw) = self.setting(&format!("{PEER_SOURCE}{}", receipt.session_id))? else {
            return Ok(());
        };
        if raw.len() > 2048 {
            return Err("Peer source metadata exceeds its bounded read limit".into());
        }
        let source: PeerSource = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let (_, end) = self.history_end(receipt.session_id)?;
        if let Some(evidence) = self.capture_bot_result(
            receipt.session_id,
            Some(&source.message),
            Some(end),
            Some(self.session_history_revision(receipt.session_id)?),
        )? {
            self.save_setting(
                &peer_result_key(
                    receipt.session_id,
                    &source.request,
                    source.report.as_deref(),
                ),
                &serde_json::to_string(&evidence).map_err(|e| e.to_string())?,
            )?;
        }
        Ok(())
    }

    pub(super) fn bot_peer_result_source(
        &self,
        session: i64,
        request: &str,
        report: Option<&str>,
    ) -> Result<Option<BotEvidenceSource>, String> {
        self.setting(&peer_result_key(session, request, report))?
            .map(|raw| serde_json::from_str(&raw).map_err(|e| e.to_string()))
            .transpose()
    }

    /// Recover a peer's input through its accepted-message index. Initial
    /// requests use their request ID as the normal submission message ID;
    /// live inputs have a different message ID recorded by the same index.
    pub fn bot_peer_request_submission(
        &self,
        session: i64,
        request: &str,
    ) -> Result<Option<super::SubmissionReceipt>, String> {
        let indexed = self
            .setting(&format!("{PEER_SOURCE}{session}"))?
            .filter(|raw| raw.len() <= 2048)
            .map(|raw| serde_json::from_str::<PeerSource>(&raw).map_err(|error| error.to_string()))
            .transpose()?
            .filter(|source| source.request == request && source.report.is_none());
        if indexed.is_some() {
            // Accepting a live input settles that input receipt immediately,
            // while its enclosing provider turn can still be running. Its
            // single active submission remains the lifecycle authority.
            let active: Option<String> = self
                .conn
                .query_row(
                    "SELECT user_turn_id FROM local_submissions WHERE session_id=?1
                 AND phase IN ('reserved','dispatching','accepted')
                 ORDER BY created_at DESC,rowid DESC LIMIT 1",
                    [session],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|error| error.to_string())?;
            if let Some(active) = active {
                if let Some((receipt, _)) = self.local_submission_by_message(session, &active)? {
                    if matches!(
                        receipt.phase.as_str(),
                        "reserved" | "dispatching" | "accepted"
                    ) {
                        return Ok(Some(receipt));
                    }
                }
            }
        }
        let message = indexed
            .as_ref()
            .map_or(request, |source| source.message.as_str());
        Ok(self
            .local_submission_by_message(session, message)?
            .map(|(receipt, _)| receipt))
    }

    /// A completed peer report remains pinned even after another turn starts.
    /// Missing or edited evidence is never replaced by the latest chat text.
    pub fn bot_peer_request_result(
        &self,
        session: i64,
        request: &str,
        max_chars: usize,
    ) -> Result<Option<BotWorkEvidence>, String> {
        let Some(source) = self.bot_peer_result_source(session, request, None)? else {
            return Ok(None);
        };
        self.read_bot_result_source(session, &source, max_chars)
    }

    /// Only the accepted prompt for this occurrence can identify its output.
    /// Reading the file here would consume edits made while the app was closed.
    pub(crate) fn habit_output(
        &self,
        session: i64,
        occurrence: String,
    ) -> Result<Option<crate::files::FileSnapshot>, String> {
        let origin = RequestOrigin {
            session,
            message_id: occurrence,
        };
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT json_extract(b.block_json,'$.turn.habit_output')
             FROM settings p JOIN session_blocks b ON b.session_id=?1 AND b.block_id=p.value
             WHERE p.key=?2 AND octet_length(b.block_json)<=?3 AND b.turn_key IS NOT NULL
             AND json_extract(b.block_json,'$.internal')=1",
                params![session, key(&origin), BLOCK_BYTES],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        raw.map(|data| serde_json::from_str(&data).map_err(|e| e.to_string()))
            .transpose()
    }

    /// Direct, accepted user text only. Edited, internal, deleted and legacy
    /// sources return None. The source block is found by its exact saved ID.
    pub fn bot_request_prompt(
        &self,
        origin: &RequestOrigin,
        max_chars: usize,
    ) -> Result<Option<BotWorkEvidence>, String> {
        if !origin.valid() {
            return Err("Invalid Bot request origin".into());
        }
        let limit = max_chars.clamp(1, 4000);
        let query = "SELECT b.row_start, b.row_count,
                     substr(json_extract(b.block_json,'$.text'),1,?4)
            FROM settings p
            JOIN session_blocks b ON b.session_id=?1 AND b.block_id=p.value
            JOIN local_submissions s ON s.session_id=?1 AND s.user_turn_id=?2
            WHERE p.key=?3 AND octet_length(b.block_json)<=?5 AND octet_length(s.user_turn_json)<=?5
              AND s.phase IN ('accepted','settled')
              AND (s.phase='accepted' OR s.outcome IN ('completed','interrupted'))
              AND json_extract(b.block_json,'$.role')='user'
              AND coalesce(json_extract(b.block_json,'$.internal'),0)=0
              AND coalesce(json_extract(s.user_turn_json,'$.internal'),0)=0
              AND json_extract(b.block_json,'$.text')=json_extract(s.user_turn_json,'$.text')
            ORDER BY s.created_at DESC,s.rowid DESC LIMIT 1";
        let found: Option<(usize, usize, String)> = self
            .conn
            .query_row(
                query,
                params![
                    origin.session,
                    origin.message_id,
                    key(origin),
                    limit as i64 + 1,
                    BLOCK_BYTES
                ],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(found.map(|(start, count, text)| evidence(origin.session, start, count, text, limit)))
    }

    /// Capture a single result from the exact source revision observed at
    /// settlement. A changed source before this write leaves no evidence link.
    pub(super) fn capture_bot_result(
        &self,
        session: i64,
        message: Option<&str>,
        end: Option<usize>,
        revision: Option<i64>,
    ) -> Result<Option<BotEvidenceSource>, String> {
        let (Some(end), Some(revision)) = (end, revision) else {
            return Ok(None);
        };
        if self.session_history_revision(session)? != revision {
            return Ok(None);
        }
        let prompt: Option<(i64, String)> = self
            .conn
            .query_row(
                "SELECT position,block_id FROM session_blocks
             WHERE session_id=?1 AND turn_key IS NOT NULL AND row_start<?2
             ORDER BY position DESC LIMIT 1",
                params![session, end],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some((position, block)) = prompt else {
            return Ok(None);
        };
        if let Some(message) = message {
            let expected = self.setting(&key(&RequestOrigin {
                session,
                message_id: message.into(),
            }))?;
            if expected.as_deref() != Some(&block) {
                return Ok(None);
            }
        }
        let found: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT block_id,CASE WHEN octet_length(block_json)<=?4 THEN block_json END
             FROM session_blocks
             WHERE session_id=?1 AND position>?2 AND row_start+row_count<=?3
               AND json_extract(block_json,'$.role')='assistant'
               AND length(json_extract(block_json,'$.text'))>0
             ORDER BY position DESC LIMIT 1",
                params![session, position, end, BLOCK_BYTES],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(found.and_then(|(block_id, raw)| {
            raw.map(|raw| BotEvidenceSource {
                block_id,
                fingerprint: fingerprint(&raw),
            })
        }))
    }

    /// Follow the saved block ID through later continuations. An edit to that
    /// block invalidates the preview instead of replacing historical evidence.
    pub fn bot_work_result(
        &self,
        record: &BotWorkRecord,
        max_chars: usize,
    ) -> Result<Option<BotWorkEvidence>, String> {
        let Some(current) = self.bot_work_record(&record.origin, &record.id)? else {
            return Ok(None);
        };
        if current.session != record.session
            || current.bot_id != record.bot_id
            || current.evidence != record.evidence
        {
            return Ok(None);
        };
        let Some(source) = &record.evidence else {
            return Ok(None);
        };
        self.bot_result_source(record.session, source, max_chars)
    }

    pub(super) fn bot_result_source(
        &self,
        session: i64,
        source: &BotEvidenceSource,
        max_chars: usize,
    ) -> Result<Option<BotWorkEvidence>, String> {
        self.read_bot_result_source(session, source, max_chars.clamp(1, 4000))
    }

    pub(super) fn read_bot_result_source(
        &self,
        session: i64,
        source: &BotEvidenceSource,
        max_chars: usize,
    ) -> Result<Option<BotWorkEvidence>, String> {
        let limit = max_chars.clamp(1, 12_001);
        let found: Option<(usize, usize, Option<String>)> = self.conn.query_row(
            "SELECT row_start,row_count,CASE WHEN octet_length(block_json)<=?3 THEN block_json END
             FROM session_blocks WHERE session_id=?1 AND block_id=?2",
            params![session, source.block_id, BLOCK_BYTES],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional().map_err(|e| e.to_string())?;
        let Some((start, count, Some(raw))) = found else {
            return Ok(None);
        };
        if fingerprint(&raw) != source.fingerprint {
            return Ok(None);
        };
        let block: serde_json::Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if block["role"] != "assistant" || block["internal"] == true {
            return Ok(None);
        };
        Ok(block["text"]
            .as_str()
            .map(|text| evidence(session, start, count, text.into(), limit)))
    }
}

fn evidence(
    session: i64,
    start_row: usize,
    count: usize,
    text: String,
    limit: usize,
) -> BotWorkEvidence {
    let truncated = text.chars().count() > limit;
    BotWorkEvidence {
        session,
        start_row,
        end_row: start_row.saturating_add(count),
        text: text.chars().take(limit).collect(),
        truncated,
    }
}
