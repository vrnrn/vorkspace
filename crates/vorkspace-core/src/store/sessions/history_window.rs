//! A cursor names the block where the loaded window begins. Turns only write
//! after it, so a page stays valid while the conversation keeps growing. If that
//! block moved, the caller must reload. Only the requested range is decoded, even
//! when the earlier history contains large tools.
use super::*;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct IndexedHistoryCursor {
    session: i64,
    before: i64,
    block: String,
    row: usize,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct IndexedHistoryPage {
    pub rows: Vec<Row>,
    /// The scalar revision read with these exact rows and turn boundaries.
    pub revision: i64,
    /// Turn receipts keyed by global projected-row offset in this snapshot.
    pub turns: HashMap<usize, crate::agent::TurnInfo>,
    /// Position of the first row in the complete projected transcript.
    pub global_start: usize,
    pub before: Option<IndexedHistoryCursor>,
}

/// Where a transcript reads its pages from: this Mac's database, or a host on
/// another one. Reads block, so call them from a background thread.
pub trait HistorySource: Send + Sync {
    fn history_page(
        &self,
        session: i64,
        cursor: Option<&IndexedHistoryCursor>,
        turns: usize,
    ) -> Result<IndexedHistoryPage, String>;
}

impl HistorySource for std::sync::Mutex<Store> {
    fn history_page(
        &self,
        session: i64,
        cursor: Option<&IndexedHistoryCursor>,
        turns: usize,
    ) -> Result<IndexedHistoryPage, String> {
        self.lock()
            .map_err(|_| "Native session store unavailable")?
            .indexed_history_page(session, cursor, turns)
    }
}

impl IndexedHistoryCursor {
    pub(super) fn position(&self, conn: &rusqlite::Connection, id: i64) -> Result<i64, String> {
        let unmoved = self.session == id
            && sql(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM session_blocks WHERE session_id=?1
                     AND position=?2 AND block_id=?3 AND row_start=?4)",
                params![id, self.before, self.block, self.row],
                |r| r.get::<_, bool>(0),
            ))?;
        if !unmoved {
            return Err("History changed. Reload the conversation.".into());
        }
        Ok(self.before)
    }
}

impl Store {
    pub fn indexed_history_page(
        &self,
        id: i64,
        cursor: Option<&IndexedHistoryCursor>,
        page_turns: usize,
    ) -> Result<IndexedHistoryPage, String> {
        if !(1..=1000).contains(&page_turns) {
            return Err("History page size must be between 1 and 1000 turns".into());
        }
        let tx = sql(self.conn.unchecked_transaction())?;
        let revision = self.session_history_revision(id)?;
        let end = cursor
            .map(|c| c.position(&tx, id))
            .transpose()?
            .unwrap_or(i64::MAX);
        let before = sql(tx
            .query_row(
                "SELECT position,block_id,row_start FROM session_blocks
             WHERE session_id=?1 AND starts_turn=1
             AND position<?2 ORDER BY position DESC LIMIT 1 OFFSET ?3",
                params![id, end, page_turns - 1],
                |r| {
                    Ok(IndexedHistoryCursor {
                        session: id,
                        before: r.get(0)?,
                        block: r.get(1)?,
                        row: r.get(2)?,
                    })
                },
            )
            .optional())?
        .filter(|cursor| cursor.before > 0);
        let start = before.as_ref().map_or(0, |cursor| cursor.before);
        let mut transcript = Transcript::default();
        let mut turns = HashMap::new();
        let mut global_start = None;
        {
            let mut statement = sql(tx.prepare(
                "SELECT row_start,block_json FROM session_blocks
                 WHERE session_id=?1 AND position>=?2 AND position<?3 ORDER BY position",
            ))?;
            let mut records = sql(statement.query(params![id, start, end]))?;
            while let Some(record) = sql(records.next())? {
                let offset: usize = sql(record.get(0))?;
                if offset != *global_start.get_or_insert(offset) + transcript.rows.len() {
                    return Err("Invalid transcript row offset".into());
                }
                blocks::append_saved(
                    text_column(record, 1)?,
                    &mut transcript,
                    offset,
                    Some(&mut turns),
                )?;
            }
        }
        sql(tx.commit())?;
        if before.is_none() && cursor.is_none() {
            self.loaded_revisions.borrow_mut().insert(id, revision);
        }
        Ok(IndexedHistoryPage {
            rows: transcript.rows,
            revision,
            turns,
            global_start: global_start.unwrap_or(0),
            before,
        })
    }
}

#[cfg(test)]
mod tests;
