use super::*;

impl Store {
    #[track_caller]
    pub fn refresh_bot_card(
        &self,
        session: i64,
        expected: &Value,
        desired: &Value,
    ) -> Result<Option<Row>, String> {
        let id = expected["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Card refresh requires a durable identity")?;
        if !expected.is_object() || !desired.is_object() || desired["id"] != expected["id"] {
            return Err("Card refresh cannot change its identity".into());
        }
        for key in ["type", "sessionId", "documentId", "repo", "number"] {
            if expected.get(key) != desired.get(key) {
                return Err("Card refresh cannot change its reference".into());
            }
        }

        self.require_writable()?;
        let tx = sql(self.conn.unchecked_transaction())?;
        // A running turn saves against the history it loaded and refuses any
        // other change to its rows. A card is cosmetic: the next refresh after
        // the turn settles applies it.
        if self.local_turn_active(session)? {
            return Ok(None);
        }
        let saved: Option<(i64, String)> = sql(self
            .conn
            .query_row(
                "SELECT position,block_json FROM session_blocks WHERE session_id=?1 AND block_id=?2",
                params![session, id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional())?;
        let Some((key, raw)) = saved else {
            return Ok(None);
        };
        let mut block = parse::<Value>(&raw)?;
        if block["id"].as_str() != Some(id) || !block["botCard"].is_object() {
            return Ok(None);
        }
        // Projection maps external session IDs to handles and injects the block
        // ID. Compare that representation, but never persist it over rich truth.
        let Some(mut row) = blocks::project(std::slice::from_ref(&block))?
            .into_iter()
            .find(|row| row.role == "bot-card")
        else {
            return Ok(None);
        };
        let current: Value = parse(&row.text)?;
        if current == *desired {
            return Ok(Some(row));
        }
        if current != *expected {
            return Ok(None);
        }
        let before = self.session_history_revision(session)?;
        let fields = block["botCard"].as_object_mut().unwrap();
        // Merge only changed fields. Keep opaque metadata and external IDs in
        // their original form; no prose, tool payload or receipt is reconstructed.
        for (name, value) in desired.as_object().unwrap() {
            if name != "id" && expected.get(name) != Some(value) {
                fields.insert(name.clone(), value.clone());
            }
        }
        for name in expected.as_object().unwrap().keys() {
            if name != "id" && !desired.as_object().unwrap().contains_key(name) {
                fields.remove(name);
            }
        }
        sql(self.conn.execute(
            "UPDATE session_blocks SET block_json=?3 WHERE session_id=?1 AND position=?2 AND block_id=?4",
            params![session,key,encode(&block)?,id],
        ))?;
        let revision = self.session_history_revision(session)?;
        sql(tx.commit())?;
        self.note_history_write(session);
        // A card edit may advance its own loaded revision but cannot bless a
        // stale view of the rest of this session.

        if let Some(loaded) = self.loaded_revisions.borrow_mut().get_mut(&session) {
            if *loaded == before {
                *loaded = revision;
            }
        }
        // A generic writer can still hold the old projected card after its
        // tail revision advances. Retain only a fixed-size card-content guard
        // until authoritative history reload, independently of suffix guards.
        self.refreshed_cards
            .borrow_mut()
            .entry(session)
            .or_default()
            .insert(
                id.to_owned(),
                Sha256::digest(desired.to_string().as_bytes()).into(),
            );
        row.text = desired.to_string();
        Ok(Some(row))
    }
    pub(super) fn card_rows_current(&self, session: i64, rows: &[Row]) -> Result<(), String> {
        let refreshed = self.refreshed_cards.borrow();
        let Some(cards) = refreshed.get(&session) else {
            return Ok(());
        };
        for row in rows.iter().filter(|row| row.role == "bot-card") {
            let card: Value = parse(&row.text)?;
            if let Some(current) = card["id"].as_str().and_then(|id| cards.get(id)) {
                if *current != <[u8; 32]>::from(Sha256::digest(card.to_string().as_bytes())) {
                    return Err(
                        "Card changed while this transcript was saving; reload before retrying"
                            .into(),
                    );
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
