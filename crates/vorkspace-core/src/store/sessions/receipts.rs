//! A receipt belongs to the last chunk of its prompt. Attachments have their
//! own rows after the prompt and never change the receipt key.
use super::*;
use crate::agent::{usage::Meter, TurnInfo};

pub(super) fn turn_key(rows: &[Row], offset: usize) -> Option<usize> {
    rows.iter()
        .rposition(Row::is_prompt)
        .map(|prompt| offset + prompt + 1)
}

pub(super) fn record_projected_turn(
    block: &Value,
    rows: &[Row],
    offset: usize,
    turns: &mut HashMap<usize, TurnInfo>,
) -> Result<(), String> {
    if let Some(key) = turn_key(rows, offset) {
        if !block["turn"].is_null() {
            let receipt =
                serde::Deserialize::deserialize(&block["turn"]).map_err(|e| e.to_string())?;
            turns.insert(key, receipt);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn project_turns(blocks: &[Value]) -> Result<HashMap<usize, TurnInfo>, String> {
    let mut turns = HashMap::new();
    let mut offset = 0;
    for block in blocks {
        let rows = blocks::project_block(block);
        record_projected_turn(block, &rows, offset, &mut turns)?;
        offset += rows.len();
    }
    Ok(turns)
}

// Only information that was absent can arrive late. A new picker selection
// must never overwrite the model or timing of a previous turn.
fn complete(saved: &mut TurnInfo, info: &TurnInfo) {
    if saved.provider.is_empty() {
        saved.provider.clone_from(&info.provider);
    }
    if saved.model.is_empty() {
        saved.model.clone_from(&info.model);
    }
    if saved.model_id.is_none() {
        saved.model_id.clone_from(&info.model_id);
    }
    if saved.provider_turn_id.is_none() {
        saved.provider_turn_id.clone_from(&info.provider_turn_id);
    }
    // Retrying a busy opening save can capture just the first background
    // result. Only the same unfinished prompt can extend that prefix.
    let partial = saved.completed_at.is_none()
        && info.completed_at.is_some()
        && !saved.billing.is_empty()
        && info.billing.len() > saved.billing.len()
        && info.billing.starts_with(&saved.billing);
    saved.started_at = saved.started_at.or(info.started_at);
    saved.completed_at = saved.completed_at.or(info.completed_at);
    saved.duration_ms = saved.duration_ms.or(info.duration_ms);
    if saved.context_breakdown.is_none() {
        saved.context_breakdown.clone_from(&info.context_breakdown);
    }
    if saved.habit_output.is_none() {
        saved.habit_output.clone_from(&info.habit_output);
    }
    if partial || (saved.billing.is_empty() && saved.metrics.is_none()) {
        saved.billing.clone_from(&info.billing);
    }
    let reading = info.metrics.filter(|metrics| metrics.reported());
    saved.metrics = if partial {
        reading.or(saved.metrics)
    } else {
        saved.metrics.or(reading)
    };
}

impl Store {
    #[cfg(any(test, feature = "test-support"))]
    pub fn turn_receipts(&self, id: i64) -> Result<HashMap<usize, TurnInfo>, String> {
        let mut query = sql(self.conn.prepare(
            "SELECT turn_key,json_extract(block_json,'$.turn') FROM session_blocks
             WHERE session_id=?1 AND turn_key IS NOT NULL",
        ))?;
        let mut records = sql(query.query([id]))?;
        let mut turns = HashMap::new();
        while let Some(record) = sql(records.next())? {
            if let Some(raw) = sql(record.get::<_, Option<String>>(1))? {
                turns.insert(sql(record.get(0))?, parse(&raw)?);
            }
        }
        Ok(turns)
    }

    /// Bind usage to the actual CLI thread. A Bot can start a new thread
    /// without replacing its local conversation or removing earlier charges.
    pub fn claude_totals<'a>(
        &self,
        writer: &'a mut TurnHistory,
        thread: &str,
        resumed: bool,
    ) -> Result<&'a mut Option<Vec<Meter>>, String> {
        let key = format!("claude-usage/{}/{thread}", writer.session);
        if writer
            .claude_totals
            .as_ref()
            .is_none_or(|(saved, _)| *saved != key)
        {
            let totals = if resumed {
                self.setting(&key)?.as_deref().map(parse).transpose()?
            } else {
                Some(Vec::new())
            };
            writer.claude_totals = Some((key, totals));
        }
        Ok(&mut writer.claude_totals.as_mut().unwrap().1)
    }

    /// Merge one late receipt against the same history that accepted its prompt.
    #[track_caller]
    pub fn save_turn_info(
        &self,
        id: i64,
        key: usize,
        info: &TurnInfo,
        writer: &mut TurnHistory,
    ) -> Result<(), String> {
        if writer.session != id {
            return Err("Turn history belongs to another conversation".into());
        }
        let tx = self.write_transaction()?;
        let before = self.session_history_revision(id)?;
        // A late receipt must follow the same prompt even if rows moved.
        let key = if let Some(first) = writer.ids.first() {
            sql(tx.query_row(
                "SELECT turn_key FROM session_blocks WHERE session_id=?1 AND block_id=?2",
                params![id, first],
                |row| row.get::<_, usize>(0),
            ))?
        } else {
            key
        };
        let raw: Option<String> = sql(tx.query_row(
            "SELECT json_extract(block_json,'$.turn') FROM session_blocks
             WHERE session_id=?1 AND turn_key=?2",
            params![id, key],
            |row| row.get(0),
        ))?;
        let stored: TurnInfo = raw.as_deref().map(parse).transpose()?.unwrap_or_default();
        let mut next = stored.clone();
        complete(&mut next, info);
        if next != stored {
            // A failed save must never advance the session counter past a
            // missing charge. Retrying a settled turn must not roll it back.
            if stored.completed_at.is_none() {
                if let Some((key, Some(totals))) = &writer.claude_totals {
                    self.save_setting(key, &encode(totals)?)?;
                }
            }
            sql(tx.execute(
                "UPDATE session_blocks SET block_json=json_set(block_json,'$.turn',json(?3))
                 WHERE session_id=?1 AND turn_key=?2",
                params![id, key, encode(&next)?],
            ))?;
        }
        let revision = self.session_history_revision(id)?;
        sql(tx.commit())?;
        if writer.version == before {
            writer.version = revision;
        } else {
            writer.refresh = true;
        }
        if let Some(loaded) = self.loaded_revisions.borrow_mut().get_mut(&id) {
            if *loaded == before {
                *loaded = revision;
            }
        }
        Ok(())
    }
}
