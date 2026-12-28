//! A block owns a contiguous range of transcript rows. Changes to a streaming
//! suffix seek directly to the owning block, including after a cold reopen.
use super::*;

const CHANGED: &str =
    "This conversation changed elsewhere. Reopen it before saving. Its data was preserved.";

fn bot_card_block(mut card: Value, posted_at: u64) -> Result<Value, String> {
    let id = card
        .as_object_mut()
        .and_then(|object| object.remove("id"))
        .filter(|id| id.as_str().is_some_and(|id| !id.is_empty()))
        .ok_or("Bot card has no saved ID")?;
    Ok(serde_json::json!({
        "id": id, "role": "assistant", "text": "", "sentAt": posted_at, "botCard": card,
    }))
}

impl Store {
    pub fn save_context_usage_if_owner(
        &self,
        source: &crate::store::ProviderSource,
        usage: &Usage,
    ) -> Result<bool, String> {
        self.require_writable()?;
        let changed = sql(self.conn.execute(
            "UPDATE sessions SET context_used=?2,context_window=?3
             WHERE id=?1 AND harness=?4 AND provider_session_id IS ?5 AND cwd=?6",
            params![
                source.session,
                usage.used.min(i64::MAX as u64) as i64,
                usage.window.map(|n| n.min(i64::MAX as u64) as i64),
                source.provider,
                source.provider_id,
                source.project
            ],
        ))?;
        Ok(changed != 0)
    }

    // SQLite updates the schema cookie on DDL. Never trust an unchanged
    // revision after a trigger has been removed or replaced.
    fn check_schema(&self) -> Result<(), String> {
        let cookie: i64 = sql(self
            .conn
            .query_row("PRAGMA main.schema_version", [], |r| r.get(0)))?;
        if self.schema_cookie.get() == cookie {
            return Ok(());
        }
        crate::database::check_schema(&self.conn)?;
        self.schema_cookie.set(cookie);
        Ok(())
    }

    pub fn session_history_revision(&self, id: i64) -> Result<i64, String> {
        self.check_schema()?;
        sql(sql(self
            .conn
            .prepare("SELECT revision FROM session_history_revisions WHERE session_id=?1"))?
        .query_row([id], |row| row.get(0)))
    }

    pub fn observe_turn_tail(&self, id: i64, from: i64, to: i64) {
        if let Some(seen) = self
            .loaded_revisions
            .borrow_mut()
            .get_mut(&id)
            .filter(|seen| (from..=to).contains(seen))
        {
            *seen = to;
        }
    }

    fn check_history(&self, id: i64) -> Result<(), String> {
        if let Some(expected) = self.loaded_revisions.borrow().get(&id).copied() {
            if self.session_history_revision(id)? != expected {
                return Err(CHANGED.into());
            }
        } else {
            self.check_schema()?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::store) fn read_blocks(&self, id: i64) -> Result<Vec<Value>, String> {
        self.blocks_from(id, 0)
    }

    fn blocks_from(&self, id: i64, from: i64) -> Result<Vec<Value>, String> {
        let mut query = sql(self.conn.prepare(
            "SELECT block_json FROM session_blocks WHERE session_id=?1 AND position>=?2 ORDER BY position"
        ))?;
        let mut cursor = sql(query.query(params![id, from]))?;
        let mut blocks = Vec::new();
        while let Some(row) = sql(cursor.next())? {
            blocks.push(parse(
                sql(row.get_ref(0))?.as_str().map_err(|e| e.to_string())?,
            )?);
        }
        Ok(blocks)
    }

    pub fn load(&self, id: i64) -> Result<Transcript, String> {
        self.project_history(id, None)
    }

    pub(in crate::store) fn project_history(
        &self,
        id: i64,
        mut turns: Option<&mut HashMap<usize, crate::agent::TurnInfo>>,
    ) -> Result<Transcript, String> {
        let tx = sql(self
            .conn
            .is_autocommit()
            .then(|| self.conn.unchecked_transaction())
            .transpose())?;
        let revision = self.session_history_revision(id)?;
        let mut rows = Vec::new();
        {
            let mut query = sql(self.conn.prepare(
                "SELECT block_json FROM session_blocks WHERE session_id=?1 ORDER BY position",
            ))?;
            let mut cursor = sql(query.query([id]))?;
            while let Some(row) = sql(cursor.next())? {
                let block: Value =
                    parse(sql(row.get_ref(0))?.as_str().map_err(|e| e.to_string())?)?;
                let projected = blocks::project_block(&block)?;
                if let Some(turns) = turns.as_deref_mut() {
                    record_projected_turn(&block, &projected, rows.len(), turns)?;
                }
                rows.extend(projected);
            }
        }
        if let Some(tx) = tx {
            sql(tx.commit())?;
        }
        self.loaded_revisions.borrow_mut().insert(id, revision);
        Ok(Transcript { rows })
    }

    // Only the suffix beginning at a block boundary is replaced. A pure
    // append must not be able to move an existing block with the same ID.
    fn save_suffix(
        &self,
        id: i64,
        position: usize,
        mut offset: usize,
        previous: &[Value],
        next: &[Value],
        mut writer: Option<&mut Vec<[u8; 32]>>,
    ) -> Result<(), String> {
        let mut insert = sql(self.conn.prepare(
            "INSERT INTO session_blocks(session_id,block_id,position,block_json,turn_key,starts_turn,row_start,row_count)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(session_id,position) DO UPDATE SET block_id=excluded.block_id,
             block_json=excluded.block_json,turn_key=excluded.turn_key,
             starts_turn=excluded.starts_turn,row_start=excluded.row_start,row_count=excluded.row_count
             WHERE session_blocks.block_json!=excluded.block_json OR session_blocks.row_start!=excluded.row_start"
        ))?;
        let mut shifted = false;
        for (n, block) in next.iter().enumerate() {
            let projected = blocks::project_block(block)?;
            let changed = previous.get(n) != Some(block);
            if changed || shifted {
                let key = block["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or("Missing history block ID")?;
                let prompt = turn_key(&projected, offset);
                let boundary = position + n == 0 || (prompt.is_some() && block["internal"] != true);
                sql(insert.execute(params![
                    id,
                    key,
                    position + n,
                    encode(block)?,
                    prompt,
                    boundary,
                    offset,
                    projected.len()
                ]))?;
                shifted = true;
            }
            offset += projected.len();
            if let Some(rows) = &mut writer {
                rows.extend(TurnHistory::fingerprints(&projected));
            }
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn replace_blocks(&self, id: i64, blocks: &[Value]) -> Result<(), String> {
        let mut query = sql(self.conn.prepare(
            "SELECT position,block_id FROM session_blocks WHERE session_id=?1 ORDER BY position",
        ))?;
        let mut records = sql(query.query([id]))?;
        let mut displaced = Vec::new();
        while let Some(row) = sql(records.next())? {
            let pos: usize = sql(row.get(0))?;
            let key = sql(row.get_ref(1))?.as_str().map_err(|e| e.to_string())?;
            if blocks.get(pos).and_then(|b| b["id"].as_str()) != Some(key) {
                displaced.push(pos);
            }
        }
        drop(records);
        let mut remove = sql(self
            .conn
            .prepare("DELETE FROM session_blocks WHERE session_id=?1 AND position=?2"))?;
        for pos in displaced {
            sql(remove.execute(params![id, pos]))?;
        }
        self.save_suffix(id, 0, 0, &[], blocks, None)?;
        self.refresh_message_status(id)?;
        self.note_history_write(id);
        Ok(())
    }

    pub(in crate::store) fn history_end(&self, id: i64) -> Result<(usize, usize), String> {
        Ok(sql(self
            .conn
            .query_row(
                "SELECT position+1,row_start+row_count FROM session_blocks
             WHERE session_id=?1 ORDER BY position DESC LIMIT 1",
                [id],
                |r| Ok((r.get::<_, usize>(0)?, r.get::<_, usize>(1)?)),
            )
            .optional())?
        .unwrap_or_default())
    }

    /// Publish cards for the current primary chat. Their tool results remain
    /// replayable after presentation, and an interrupted append is safe to retry.
    pub fn append_pending_cards(
        &self,
        owner: &str,
        session: i64,
    ) -> Result<crate::store::CardDelivery, String> {
        use crate::store::CardDelivery;
        let tx = self.write_transaction()?;
        let roster = crate::bot::Roster::load(self)?;
        if roster.get(owner).and_then(|bot| bot.session_id) != Some(session) {
            return Err("This session no longer belongs to the Bot".into());
        }
        if self.local_turn_active(session)? {
            return Ok(CardDelivery::WaitingForTurn);
        }
        let cards = self.app_cards(session)?;
        if cards.is_empty() {
            return Ok(CardDelivery::Current);
        }
        let posted_at = crate::time::now_ms();
        let mut blocks = Vec::new();
        {
            let mut exists = sql(tx.prepare(
                "SELECT EXISTS(SELECT 1 FROM session_blocks WHERE session_id=?1 AND block_id=?2
                 AND json_type(block_json,'$.botCard')='object')",
            ))?;
            for card in cards {
                let block = bot_card_block(card, posted_at)?;
                let id = block["id"].as_str().expect("validated Bot card ID");
                if !sql(exists.query_row(params![session, id], |row| row.get::<_, bool>(0)))? {
                    blocks.push(block);
                }
            }
        }
        let appended = if blocks.is_empty() {
            CardDelivery::Current
        } else {
            let from = self.session_history_revision(session)?;
            let (position, offset) = self.history_end(session)?;
            self.save_suffix(session, position, offset, &[], &blocks, None)?;
            sql(tx.execute(
                "UPDATE sessions SET updated_at=MAX(updated_at,?2),has_messages=1 WHERE id=?1",
                params![session, posted_at],
            ))?;
            CardDelivery::Posted(crate::store::AppendedCards {
                from,
                to: self.session_history_revision(session)?,
                start: offset,
                rows: blocks::project(&blocks)?,
            })
        };
        sql(tx.execute(
            "UPDATE app_command_receipts SET card_json=NULL
             WHERE caller_session_id=?1 AND phase='settled' AND card_json IS NOT NULL",
            [session],
        ))?;
        sql(tx.commit())?;
        Ok(appended)
    }

    /// Publish a habit result as an independent history tail. A recovered
    /// occurrence uses the same block ID, even if the Bot's chat was reset.
    pub fn append_habit_report(
        &self,
        bot: &str,
        occurrence: &str,
        completed_at: u64,
        report: &str,
        cards: &[Value],
    ) -> Result<Option<i64>, String> {
        let tx = self.write_transaction()?;
        let block_id = format!("habit-report:{occurrence}");
        if let Some(saved) = sql(tx
            .query_row(
                "SELECT session_id FROM session_blocks WHERE block_id=?1 LIMIT 1",
                [&block_id],
                |row| row.get(0),
            )
            .optional())?
        {
            return Ok(Some(saved));
        }
        let roster = crate::bot::Roster::load(self)?;
        let Some(session) = roster.get(bot).and_then(|bot| bot.session_id) else {
            return Ok(None);
        };
        let (position, offset) = self.history_end(session)?;
        let mut blocks = vec![serde_json::json!({
            "id": block_id,
            "habitReport": block_id,
            "role": "assistant",
            "text": format!("**Habit report**\n\n{report}"),
            "sentAt": completed_at,
        })];
        for card in cards {
            let mut block = bot_card_block(card.clone(), completed_at)?;
            block["habitReport"] = serde_json::json!(block_id);
            blocks.push(block);
        }
        self.save_suffix(session, position, offset, &[], &blocks, None)?;
        sql(tx.execute(
            "UPDATE sessions SET updated_at=MAX(updated_at,?2),has_messages=1 WHERE id=?1",
            params![session, completed_at],
        ))?;
        sql(tx.commit())?;
        Ok(Some(session))
    }

    pub fn has_unread_habit_report(&self, session: i64, seen_rows: usize) -> Result<bool, String> {
        sql(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM session_blocks WHERE session_id=?1 AND row_start>=?2
             AND row_count>0 AND block_id LIKE 'habit-report:%')",
            params![session, seen_rows],
            |row| row.get(0),
        ))
    }

    #[cfg(any(test, feature = "test-support"))]
    fn refresh_message_status(&self, id: i64) -> Result<(), String> {
        sql(self.conn.execute(
            "UPDATE sessions SET has_messages=EXISTS(SELECT 1 FROM session_blocks WHERE session_id=?1 AND row_count>0)
             WHERE id=?1",
            [id],
        ))?;
        Ok(())
    }

    fn suffix_start(&self, id: i64, start: usize, rows: &[Row]) -> Result<(usize, usize), String> {
        if rows
            .first()
            .is_some_and(|r| r.first && r.role != crate::transcript::attachments::ROLE)
        {
            let tail = self.history_end(id)?;
            if tail.1 == start {
                return Ok(tail);
            }
        }
        Ok(sql(self.conn.query_row(
            "SELECT position,row_start FROM session_blocks WHERE session_id=?1 AND row_start<=?2 AND row_count>0
             ORDER BY row_start DESC,position DESC LIMIT 1",
            params![id,start],|r| Ok((r.get(0)?,r.get(1)?))
        ).optional())?.unwrap_or_default())
    }

    pub fn last_compaction(&self, id: i64) -> Result<Option<String>, String> {
        let mut sql_stmt = sql(self.conn.prepare(
            "SELECT json_extract(block_json,'$.text') FROM session_blocks WHERE session_id=?1
              AND instr(block_json, 'contextCompaction')>0 AND json_extract(block_json,'$.role')='tool'
              ORDER BY position DESC"))?;
        let mut rows = sql(sql_stmt.query([id]))?;
        while let Some(row) = sql(rows.next())? {
            let text: String = sql(row.get(0))?;
            if let Ok(tool) = serde_json::from_str::<crate::tool::ToolCall>(&text) {
                if tool.is_compaction() {
                    return Ok(Some(tool.id));
                }
            }
        }
        Ok(None)
    }

    pub fn start_turn_history(&self, id: i64) -> Result<TurnHistory, String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        let version = self.session_history_revision(id)?;
        let (position, offset) = self.history_end(id)?;
        sql(tx.commit())?;
        Ok(TurnHistory {
            session: id,
            initial_version: version,
            version,
            position,
            offset,
            ids: Vec::new(),
            rows: Vec::new(),
            refresh: false,
        })
    }

    // A separately edited response must survive a late flush. Only rebuild the
    // active turn in this exceptional path. Keep the stable IDs and metadata of
    // unchanged blocks, then place independent additions after the turn.
    fn rebase_turn(
        &self,
        writer: &TurnHistory,
        rows: &[Row],
        version: i64,
    ) -> Result<(usize, usize, Vec<Value>, Vec<Value>), String> {
        let id = writer.session;
        let first = writer.ids.first();
        let (position, offset) = match first {
            Some(key) => sql(self.conn.query_row(
                "SELECT position,row_start FROM session_blocks WHERE session_id=?1 AND block_id=?2",
                params![id, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            ))?,
            None => self.history_end(id)?,
        };
        let previous = self.blocks_from(id, position as i64)?;
        let mut next = blocks::merge(&[], 0, rows)?;
        let mut other = Vec::new();
        let mut passive_append_only = true;
        let mut index = 0;
        let mut fresh_index = 0;
        let mut start = 0;
        for block in &previous {
            let key = block["id"].as_str().ok_or("Missing block ID")?;
            if writer.ids.get(index).is_none_or(|owned| owned != key) {
                passive_append_only &=
                    index == writer.ids.len() && block["habitReport"].is_string();
                other.push(block.clone());
                continue;
            }
            let projected = blocks::project_block(block)?;
            // Follow-up prompts can move down when the preceding reply
            // grows. Only the CLI can start answering a later prompt.
            if block["role"] == "user" {
                while next.get(fresh_index).is_some_and(|b| b["role"] != "user") {
                    fresh_index += 1;
                }
            }
            let fresh = next
                .get_mut(fresh_index)
                .ok_or("A turn cannot remove saved messages")?;
            fresh_index += 1;
            let expected = writer
                .rows
                .get(start..start + projected.len())
                .is_some_and(|stored| {
                    stored
                        .iter()
                        .copied()
                        .eq(TurnHistory::fingerprints(&projected))
                });
            passive_append_only &= expected;
            if block["role"] == "user" || block["text"] == fresh["text"] {
                *fresh = block.clone();
            } else if expected && block["role"] == fresh["role"] {
                let text = fresh["text"].take();
                *fresh = block.clone();
                fresh["text"] = text;
            } else {
                other.push(block.clone());
            }
            start += projected.len();
            index += 1;
        }
        if index != writer.ids.len() {
            return Err("The current turn was removed from this conversation.".into());
        }
        if writer.version != version && (!passive_append_only || other.is_empty()) {
            self.record_history_refusal(
                id,
                "turn rows",
                writer,
                version,
                &blocks::project(&previous)?,
            );
        }
        // Unique position and block ID indexes prevent moving a suffix in
        // place. The removal and reinsertion share one transaction.
        sql(self.conn.execute(
            "DELETE FROM session_blocks WHERE session_id=?1 AND position>=?2",
            params![id, position],
        ))?;
        Ok((position, offset, next, other))
    }

    #[track_caller]
    pub(in crate::store) fn write_history_rows(
        &self,
        tx: rusqlite::Transaction<'_>,
        id: i64,
        start: usize,
        rows: &[Row],
        prompt: Option<crate::store::Prompt<'_>>,
        writer: Option<&mut TurnHistory>,
    ) -> Result<(), String> {
        let mut writer_rows = Vec::new();
        let version = self.session_history_revision(id)?;
        let mut other = Vec::new();
        let rebase = writer
            .as_ref()
            .is_some_and(|w| w.version != version || w.refresh);
        let (position, offset, previous, mut next) = match writer.as_deref() {
            Some(w) if rebase => {
                let (position, offset, active, following) = self.rebase_turn(w, rows, version)?;
                other = following;
                (position, offset, Vec::new(), active)
            }
            _ => {
                let (start, rows) = if let Some(w) = writer.as_deref() {
                    (w.offset + start, &rows[start..])
                } else {
                    self.check_history(id)?;
                    (start, rows)
                };
                let (position, offset) = self.suffix_start(id, start, rows)?;
                let previous = self.blocks_from(id, position as i64)?;
                let next =
                    blocks::merge(&previous, start.checked_sub(offset).ok_or(CHANGED)?, rows)?;
                (position, offset, previous, next)
            }
        };
        if let Some(prompt) = prompt {
            use crate::store::Prompt;
            if !rows.iter().any(Row::is_prompt) {
                return Err("Delivery requires a user message in this update".into());
            }
            let block = next
                .iter_mut()
                .rev()
                .find(|b| b["role"] == "user")
                .ok_or("Delivery requires a saved user message")?;
            let (receipt, message_id) = match prompt {
                Prompt::Initial {
                    source,
                    attempt,
                    title,
                    settings,
                    receipt,
                } => {
                    if source.session != id {
                        return Err("The prompt belongs to another conversation".into());
                    }
                    self.save_turn_preferences(source, settings)?;
                    self.accept_dispatch(&tx, id, attempt)?;
                    if let Some(title) = title {
                        let label = crate::kind::Kind::display_label(&source.provider);
                        self.replace_title(id, &format!("New {label} session"), title)?;
                    }
                    let message_id: String = sql(tx.query_row("SELECT user_turn_id FROM local_submissions WHERE session_id=?1 AND attempt_id=?2",params![id,attempt],|row|row.get(0)))?;
                    (Some(receipt), message_id)
                }
                Prompt::LiveInput { input, receipt } => {
                    if input.session_id != id {
                        return Err("The message belongs to another conversation".into());
                    }
                    self.settle_live_input(&tx, input, "completed", None)?;
                    (receipt, input.user_turn_id.clone())
                }
            };
            self.index_accepted_prompt(id, &message_id, block)?;
            if let Some(receipt) = receipt {
                block["turn"] = serde_json::to_value(receipt).map_err(|e| e.to_string())?;
            }
        }
        self.save_suffix(
            id,
            position,
            offset,
            &previous,
            &next,
            writer.as_ref().map(|_| &mut writer_rows),
        )?;
        if !other.is_empty() {
            self.save_suffix(
                id,
                position + next.len(),
                offset + writer_rows.len(),
                &[],
                &other,
                None,
            )?;
        }
        if !rows.is_empty() {
            sql(self.conn.execute(
                "UPDATE sessions SET updated_at=?2,has_messages=EXISTS(
                    SELECT 1 FROM session_blocks WHERE session_id=?1 AND row_count>0
                 ) WHERE id=?1",
                params![id, crate::time::now_ms()],
            ))?;
        }
        let revision = self.session_history_revision(id)?;
        sql(tx.commit())?;
        self.note_history_write(id);
        if let Some(writer) = writer {
            if rebase {
                writer.position = position;
                writer.offset = offset;
                writer.refresh = true;
            }
            writer.version = revision;
            writer.ids.truncate(position - writer.position);
            writer.ids.extend(
                next.iter()
                    .map(|block| block["id"].as_str().unwrap().to_owned()),
            );
            writer.rows.truncate(offset - writer.offset);
            writer.rows.extend(writer_rows);
        }
        self.loaded_revisions.borrow_mut().insert(id, revision);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
