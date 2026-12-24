//! One optional autosave per chat. A Send never reads or updates this table.
use super::*;
use rusqlite::OptionalExtension;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct ComposerDraft {
    pub id: String,
    pub payload: Value,
}

fn validate(payload: &Value) -> Result<(), String> {
    let text = payload["text"]
        .as_str()
        .ok_or("Composer draft text is missing")?;
    let utf16 = text.encode_utf16().count() as u64;
    let start = payload["selectionStart"]
        .as_u64()
        .ok_or("Composer draft selection is missing")?;
    let end = payload["selectionEnd"]
        .as_u64()
        .ok_or("Composer draft selection is missing")?;
    if payload["cwd"].as_str().is_none()
        || start > end
        || end > utf16
        || text.len() > 8 * 1024 * 1024
        || payload["attachments"]
            .as_array()
            .is_none_or(|a| a.len() > 128)
    {
        return Err("Composer draft has invalid fields or exceeds supported limits".into());
    }
    if payload["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|file| file["path"].as_str().is_none_or(str::is_empty))
    {
        return Err("Missing attachment reference".into());
    }
    Ok(())
}

impl Store {
    pub fn composer_draft(&self, session: i64) -> Result<Option<ComposerDraft>, String> {
        let Some((id, raw)) = self
            .conn
            .query_row(
                "SELECT message_id,payload_json FROM unsent_drafts WHERE session_id=?1",
                [session],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        if raw.len() > 10 * 1024 * 1024 {
            return Err("Draft is too large.".into());
        }
        let payload = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        validate(&payload)?;
        Ok(Some(ComposerDraft { id, payload }))
    }

    pub fn save_composer_draft(
        &self,
        session: i64,
        message_id: &str,
        payload: &Value,
    ) -> Result<(), String> {
        validate(payload)?;
        if payload["text"] == "" && payload["attachments"].as_array().is_some_and(Vec::is_empty) {
            self.conn
                .execute("DELETE FROM composer_drafts WHERE session_id=?1", [session])
                .map_err(|e| e.to_string())?;
            return Ok(());
        }
        let raw = payload.to_string();
        if raw.len() > 10 * 1024 * 1024 {
            return Err("Draft is too large.".into());
        }
        self.conn
            .execute(
                "INSERT INTO composer_drafts(session_id, message_id, payload_json)
            VALUES (?1,?2,?3) ON CONFLICT(session_id) DO UPDATE
            SET message_id=excluded.message_id,payload_json=excluded.payload_json",
                params![session, message_id, raw],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}
