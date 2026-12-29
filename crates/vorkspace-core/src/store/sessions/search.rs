use super::{sql, text_column, IndexedHistoryCursor, Store};
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(serde::Deserialize)]
struct Message<'a> {
    #[serde(borrow, default)]
    role: Cow<'a, str>,
    #[serde(borrow, default)]
    text: Cow<'a, str>,
    #[serde(default)]
    internal: bool,
}

impl Store {
    /// Stream the part of this conversation older than the loaded window. The
    /// caller searches the live window itself, which can be ahead of disk.
    pub fn find_before(
        &self,
        id: i64,
        cursor: &IndexedHistoryCursor,
        pattern: &regex::Regex,
        cancel: &AtomicBool,
    ) -> Result<Vec<usize>, String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        let end = cursor.position(&tx, id)?;
        let mut statement = sql(tx.prepare(
            "SELECT row_start,block_json FROM session_blocks
             WHERE session_id=?1 AND position<?2 AND row_count>0 ORDER BY position DESC",
        ))?;
        let mut records = sql(statement.query([id, end]))?;
        let mut rows = Vec::new();
        while !cancel.load(Ordering::Acquire) {
            let Some(row) = sql(records.next())? else {
                break;
            };
            let message: Message =
                serde_json::from_str(text_column(row, 1)?).map_err(|e| e.to_string())?;
            if !message.internal
                && crate::search::matches_message(&message.role, &message.text, pattern)
            {
                rows.push(sql(row.get(0))?);
            }
        }
        Ok(rows)
    }

    /// Stream saved message bodies without loading conversations into the UI.
    pub fn search_sessions(
        &self,
        query: &str,
        cancel: std::sync::Arc<AtomicBool>,
    ) -> Result<(Vec<crate::search::Hit>, bool), String> {
        if query.trim().is_empty() || cancel.load(Ordering::Acquire) {
            return Ok((Vec::new(), false));
        }
        let flag = cancel.clone();
        sql(self
            .conn
            .progress_handler(2000, Some(move || flag.load(Ordering::Acquire))))?;
        let result = (|| {
            // Session metadata, titles and message offsets must agree during live edits.
            let _snapshot = sql(self.conn.unchecked_transaction())?;
            let summaries = self.sessions()?;
            let mut hits = Vec::new();
            let mut truncated = false;
            // Saved blocks already contain a whole message and its global row.
            // Avoid building a Transcript or loading an unbounded history into memory.
            let mut statement = sql(self.conn.prepare(
                "SELECT row_start,block_json FROM session_blocks
                 WHERE session_id=?1 AND row_count>0 ORDER BY position",
            ))?;
            if let Some(pattern) = crate::search::message_pattern(query) {
                'sessions: for summary in summaries.iter().filter(|s| s.has_messages) {
                    let mut records = sql(statement.query([summary.id]))?;
                    while let Some(row) = sql(records.next())? {
                        if cancel.load(Ordering::Acquire) {
                            return Ok((Vec::new(), false));
                        }
                        let raw = text_column(row, 1)?;
                        let message: Message =
                            serde_json::from_str(raw).map_err(|e| e.to_string())?;
                        if message.internal {
                            continue;
                        }
                        let body = message.text.as_ref();
                        let end = body.floor_char_boundary(2 * 1024 * 1024);
                        truncated |= end < body.len();
                        if let Some(hit) = crate::search::message_hit(
                            summary,
                            sql(row.get(0))?,
                            &message.role,
                            &body[..end],
                            &pattern,
                            false,
                        ) {
                            hits.push(hit);
                            if hits.len() == 400 {
                                truncated = true;
                                break 'sessions;
                            }
                        }
                    }
                }
            }
            hits.extend(crate::search::titles(&summaries, query));
            Ok((hits, truncated))
        })();
        sql(self.conn.progress_handler(0, None::<fn() -> bool>))?;
        if cancel.load(Ordering::Acquire) {
            Ok((Vec::new(), false))
        } else {
            result
        }
    }
}
