//! Report bodies belong to their owner and document ID. A roster edit never reads them.
use super::Store;
use crate::bot::{self, api::text, Document, Roster};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashMap;

fn metadata(row: &rusqlite::Row<'_>) -> rusqlite::Result<Document> {
    Ok(Document {
        id: row.get(0)?,
        kind: row.get(1)?,
        title: row.get(2)?,
        summary: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

impl Store {
    pub fn bot_documents(&self) -> Result<HashMap<String, Vec<Document>>, String> {
        let mut query = self.conn.prepare(
            "SELECT id,kind,title,summary,created_at,updated_at,bot_id FROM bot_documents ORDER BY rowid"
        ).map_err(|e| e.to_string())?;
        let entries = query
            .query_map([], |row| Ok((row.get::<_, String>(6)?, metadata(row)?)))
            .map_err(|e| e.to_string())?;
        let mut index = HashMap::new();
        for entry in entries {
            let (bot, document) = entry.map_err(|e| e.to_string())?;
            index.entry(bot).or_insert_with(Vec::new).push(document);
        }
        Ok(index)
    }

    pub fn bot_document_body(&self, bot: &str, document: &Document) -> Result<String, String> {
        self.conn
            .query_row(
                "SELECT body FROM bot_documents WHERE bot_id=?1 AND id=?2 AND updated_at=?3",
                params![bot, document.id, document.updated_at],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "Document changed or was removed".into())
    }

    fn write_document(&self, bot: &str, input: &Value) -> Result<Document, String> {
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("document");
        if !matches!(kind, "document" | "html") {
            return Err("Use document or html".into());
        }
        let title = text(input, "title", 512)?;
        let body = input["body"]
            .as_str()
            .filter(|s| s.len() <= 512 * 1024 && !s.trim().is_empty())
            .ok_or("Provide body (up to 524288 bytes)")?;
        let id = if input.get("id").is_some() {
            text(input, "id", 256)?
        } else {
            bot::new_id()
        };
        let summary: String = input["summary"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(4000)
            .collect();
        // A second edit within one millisecond must still invalidate an open reader.
        self.conn.query_row(
            "INSERT INTO bot_documents(bot_id,id,kind,title,summary,body,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?7)
             ON CONFLICT(bot_id,id) DO UPDATE SET kind=excluded.kind,title=excluded.title,
             summary=excluded.summary,body=excluded.body,updated_at=max(updated_at+1,excluded.updated_at)
             RETURNING id,kind,title,summary,created_at,updated_at",
            params![bot, id, kind, title, summary, body, crate::time::now_ms()], metadata
        ).map_err(|e| e.to_string())
    }

    /// Publish only committed output. A failed receipt rolls back the document and its card.
    pub fn publish_bot_output(
        &self,
        owner: &str,
        session: i64,
        request: &str,
        action: &str,
        input: &Value,
    ) -> Result<(Roster, Option<Document>, Value), String> {
        let tx = self.write_transaction()?;
        let mut roster = Roster::load(self)?;
        let bot = roster.get_mut(owner).ok_or("Bot is unavailable")?;
        let habit = bot.habit_sessions.contains(&session);
        if bot.session_id != Some(session) && !habit {
            return Err("This session no longer belongs to the Bot".into());
        }
        let (document, card, result) = match action {
            "artifacts.write" => {
                let doc = self.write_document(owner, input)?;
                let card = json!({"id":bot::new_id(),"type":"document","documentId":doc.id,
                    "title":doc.title,"summary":doc.summary});
                let result = json!(doc);
                (Some(doc), card, result)
            }
            "chat.card" => {
                let mut card = bot::cards::parse(input)?;
                card["id"] = json!(bot::new_id());
                (None, card.clone(), card)
            }
            _ => return Err("Unknown Bot output".into()),
        };
        if !habit {
            bot.pending_reports.push(format!("bot-card:{card}"));
            let encoded = serde_json::to_string(&roster).map_err(|e| e.to_string())?;
            self.save_setting("bot-roster", &encoded)?;
            *roster.storage_baseline.lock().map_err(|e| e.to_string())? =
                Some(std::sync::Arc::new(encoded));
        }
        self.finish_app_command_with_card(
            session,
            request,
            action,
            input,
            &Ok(result.clone()),
            habit.then_some(&card),
        )?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((roster, document, result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{bot::Bot, store::AppCommandAdmission};

    #[test]
    fn bot_output_is_scoped_and_a_failed_receipt_rolls_back_body_and_card() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("output.db");
        let db = Store::open_vorkspace(&path).unwrap();
        let mut roster = Roster::default();
        for owner in ["first", "second"] {
            let session = db.create("codex", "/test").unwrap().id;
            roster.bots.push(Bot {
                id: owner.into(),
                session_id: Some(session),
                ..Bot::default()
            });
        }
        roster.save(&db).unwrap();
        let write = "artifacts.write";
        let report = |body: &str| json!({"id":"same/key","title":"Plan","body":body});
        let first = roster.bots[0].session_id.unwrap();
        for bot in &roster.bots {
            let session = bot.session_id.unwrap();
            let input = report(&format!("body for {}", bot.id));
            db.admit_app_command(session, "a", write, &input).unwrap();
            let (_, _, reply) = db
                .publish_bot_output(&bot.id, session, "a", write, &input)
                .unwrap();
            assert_eq!(
                db.admit_app_command(session, "a", write, &input).unwrap(),
                AppCommandAdmission::Completed(Ok(reply))
            );
        }
        let old = db.bot_documents().unwrap()["first"][0].clone();
        let input = report("revised");
        db.admit_app_command(first, "b", write, &input).unwrap();
        let (_, next, _) = db
            .publish_bot_output("first", first, "b", write, &input)
            .unwrap();
        let new = next.unwrap();
        assert_eq!(new.created_at, old.created_at);
        assert!(new.updated_at > old.updated_at && db.bot_document_body("first", &old).is_err());
        assert!(db
            .publish_bot_output("first", first, "b", write, &report("stale"))
            .is_err());
        drop(db);

        let db = Store::open_existing(&path).unwrap();
        let docs = db.bot_documents().unwrap();
        assert_eq!(db.bot_document_body("first", &new).unwrap(), "revised");
        assert_eq!(
            db.bot_document_body("second", &docs["second"][0]).unwrap(),
            "body for second"
        );
        let mut roster = Roster::load(&db).unwrap();
        assert_eq!(roster.bots[0].pending_reports.len(), 2);
        assert!(!db
            .setting("bot-roster")
            .unwrap()
            .unwrap()
            .contains("revised"));
        roster.bots.remove(0);
        roster.save(&db).unwrap();
        assert_eq!(
            db.bot_documents().unwrap().keys().collect::<Vec<_>>(),
            vec!["second"]
        );
    }
}
