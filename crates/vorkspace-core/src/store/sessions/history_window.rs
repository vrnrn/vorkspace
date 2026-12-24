//! Cursor reads are bound to one session revision. Only the requested
//! range is decoded, even when the earlier history contains large tools.
use super::*;

#[derive(Clone, Debug)]
pub struct IndexedHistoryCursor {
    session: i64,
    revision: i64,
    before: i64,
}

impl IndexedHistoryCursor {
    pub fn observe_turn_tail(&mut self, from: i64, to: i64) {
        if (from..=to).contains(&self.revision) {
            self.revision = to;
        }
    }
}

#[derive(Debug)]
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
        if cursor.is_some_and(|c| c.session != id || c.revision != revision) {
            return Err("History changed. Reload the conversation.".into());
        }
        let end = cursor.map_or(i64::MAX, |c| c.before);
        let start: i64 = sql(tx
            .query_row(
                "SELECT position FROM session_blocks WHERE session_id=?1 AND starts_turn=1
             AND position<?2 ORDER BY position DESC LIMIT 1 OFFSET ?3",
                params![id, end, page_turns - 1],
                |r| r.get(0),
            )
            .optional())?
        .unwrap_or(0);
        let mut rows = Vec::new();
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
                if offset != *global_start.get_or_insert(offset) + rows.len() {
                    return Err("Invalid transcript row offset".into());
                }
                let block: Value = parse(
                    sql(record.get_ref(1))?
                        .as_str()
                        .map_err(|e| e.to_string())?,
                )?;
                let projected = blocks::project_block(&block)?;
                record_projected_turn(&block, &projected, offset, &mut turns)?;
                rows.extend(projected);
            }
        }
        sql(tx.commit())?;
        let before = (start > 0).then_some(IndexedHistoryCursor {
            session: id,
            revision,
            before: start,
        });
        if before.is_none() && cursor.is_none() {
            self.refreshed_cards.borrow_mut().remove(&id);
            self.loaded_revisions.borrow_mut().insert(id, revision);
        }
        Ok(IndexedHistoryPage {
            rows,
            revision,
            turns,
            global_start: global_start.unwrap_or(0),
            before,
        })
    }
}

#[cfg(test)]
mod tests;
