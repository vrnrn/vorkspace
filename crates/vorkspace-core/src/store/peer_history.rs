//! Read-only peer excerpts, bounded before payloads cross the SQLite boundary.
use super::Store;
use rusqlite::params;
use serde_json::{json, Value};

const BLOCK_BYTES: i64 = 1 << 20;

impl Store {
    /// `before` is an opaque source-position cursor. A page projects at most
    /// 100 records, including nonpublic rows. Call off the UI thread.
    pub fn peer_history(
        &self,
        session: i64,
        before: Option<u64>,
        limit: usize,
        max_chars: usize,
    ) -> Result<Value, String> {
        let limit = limit.clamp(1, 100);
        let per_message = max_chars.clamp(100, 100_000) / limit;
        let before = before.unwrap_or(i64::MAX as u64).min(i64::MAX as u64) as i64;
        let query =
            "SELECT position,
                CASE WHEN octet_length(block_json)<=?5 THEN json_extract(block_json,'$.role') END,
                CASE WHEN octet_length(block_json)<=?5
                    AND json_extract(block_json,'$.role') IN ('user','assistant')
                    AND coalesce(json_extract(block_json,'$.internal'),0)=0
                    AND (json_extract(block_json,'$.botCard') IS NULL OR length(json_extract(block_json,'$.text'))>0)
                THEN substr(json_extract(block_json,'$.text'),1,?4) END, octet_length(block_json)
             FROM session_blocks WHERE session_id=?1 AND position<?2 ORDER BY position DESC LIMIT ?3";
        let mut statement = self.conn.prepare(query).map_err(|e| e.to_string())?;
        let mut records = {
            statement.query(params![
                session,
                before,
                limit as i64,
                (per_message + 1) as i64,
                BLOCK_BYTES
            ])
        }
        .map_err(|e| e.to_string())?;
        let mut messages = Vec::new();
        let mut cursor = 0_i64;
        while let Some(record) = records.next().map_err(|e| e.to_string())? {
            cursor = record.get(0).map_err(|e| e.to_string())?;
            let bytes: i64 = record.get(3).map_err(|e| e.to_string())?;
            if bytes > BLOCK_BYTES {
                return Err("A source block exceeds the bounded peer-history read limit".into());
            }
            let role: Option<String> = record.get(1).map_err(|e| e.to_string())?;
            let text: Option<String> = record.get(2).map_err(|e| e.to_string())?;
            if let (Some(role), Some(text)) = (role, text) {
                let truncated = text.chars().count() > per_message;
                let text: String = text.chars().take(per_message).collect();
                messages.push(json!({"role":role,"text":text,"truncated":truncated}));
            }
        }
        messages.reverse();
        Ok(json!({"messages":messages,"before":cursor,"hasMore":cursor>0}))
    }
}

#[cfg(test)]
mod tests;
