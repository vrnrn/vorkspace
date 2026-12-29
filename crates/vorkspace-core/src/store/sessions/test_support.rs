//! Fixtures use the session schema and keep temporary files alive with the store.
use super::*;

impl Store {
    /// Leave one confirmed user message running, as a provider turn would.
    pub fn accept_test_request(&self, session: i64, id: &str) -> Result<(), String> {
        self.reserve_local_submission(
            session,
            crate::store::SubmissionInput {
                attempt_id: id.into(),
                user_turn_id: id.into(),
                payload_json: serde_json::json!({"text":"Build undo"}).to_string(),
                user_turn: Some(serde_json::json!({
                    "id":id,"role":"user","text":"Build undo","internal":false
                })),
            },
        )?;
        self.dispatch_local_submission(id)?;
        let tx = self.write_transaction()?;
        self.accept_dispatch(&tx, session, id)?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn seed_turn(
        &self,
        session: i64,
        key: usize,
        info: crate::agent::TurnInfo,
    ) -> Result<(), String> {
        let mut writer = self.start_turn_history(session)?;
        self.save_turn_info(session, key, &info, &mut writer)?;
        Ok(())
    }

    pub fn test_live_input(&self, id: i64, message: &str) -> crate::store::SubmissionReceipt {
        self.test_live_text(id, message, "test")
    }

    fn test_live_text(
        &self,
        id: i64,
        message: &str,
        text: &str,
    ) -> crate::store::SubmissionReceipt {
        let input = crate::store::SubmissionInput {
            attempt_id: crate::session::new_id(),
            user_turn_id: message.into(),
            payload_json: "{}".into(),
            user_turn: Some(
                serde_json::json!({"id":message,"role":"user","text":text,"attachments":[]}),
            ),
        };
        let attempt = input.attempt_id.clone();
        self.reserve_local_submission(id, input).unwrap();
        let claim = self.dispatch_local_submission(&attempt).unwrap();
        assert!(claim.claimed);
        claim.receipt
    }

    /// Accept an ordinary message with matching source text in a UI fixture.
    pub fn deliver_test_prompt(
        &self,
        session: i64,
        start: usize,
        message: &str,
        text: &str,
    ) -> Result<(), String> {
        let prompt = crate::store::Prompt::LiveInput {
            input: &self.test_live_text(session, message, text),
            receipt: None,
        };
        self.write_history_rows(
            self.write_transaction()?,
            session,
            start,
            &[Row {
                role: "user".into(),
                text: text.into(),
                first: true,
                sent_at: None,
            }],
            Some(prompt),
            None,
        )
    }

    pub fn deliver_message(
        &self,
        session: i64,
        start: usize,
        rows: &[Row],
        message: &str,
    ) -> Result<(), String> {
        let prompt = crate::store::Prompt::LiveInput {
            input: &self.test_live_input(session, message),
            receipt: None,
        };
        self.write_history_rows(
            self.write_transaction()?,
            session,
            start,
            rows,
            Some(prompt),
            None,
        )
    }

    /// Create or reopen a fixture at a caller-owned temporary path. The memory
    /// marker creates an owned temporary directory for disk-backed tests.
    pub fn test(path: &Path) -> Result<Self, String> {
        let directory = (path == Path::new(":memory:"))
            .then(|| tempfile::tempdir().map(std::sync::Arc::new))
            .transpose()
            .map_err(|error| error.to_string())?;
        let path = directory
            .as_ref()
            .map(|directory| directory.path().join("vorkspace.db"))
            .unwrap_or_else(|| path.to_owned());
        let mut store = Self::open_vorkspace(&path)?;
        store.test_directory = directory;
        Ok(store)
    }

    pub fn seed_blocks(&self, id: i64, blocks: &[Value]) -> Result<(), String> {
        let tx = sql(self.conn.unchecked_transaction())?;
        self.replace_blocks(id, blocks)?;
        sql(tx.commit())
    }

    /// Another writer moved this conversation to a different provider thread.
    pub fn replace_provider_thread_for_test(&self, id: i64, provider: &str) {
        self.conn
            .execute(
                "UPDATE sessions SET provider_session_id=?2 WHERE id=?1",
                params![id, provider],
            )
            .unwrap();
    }

    /// Fail changed settings writes at their persistence boundary without
    /// making unrelated reads or rollback cleanup fail.
    pub fn fail_setting_for_test(&self, failure: Option<(&str, &str)>) {
        *self.setting_write_failure.borrow_mut() =
            failure.map(|(prefix, error)| (prefix.into(), error.into()));
    }

    pub(super) fn check_setting_for_test(&self, key: &str, value: &str) -> Result<(), String> {
        if let Some((prefix, error)) = self.setting_write_failure.borrow().as_ref() {
            if key.starts_with(prefix) && self.setting(key)?.as_deref() != Some(value) {
                return Err(error.clone());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_only_connection_observes_settings_and_refuses_writes() {
        let store = Store::test(Path::new(":memory:")).unwrap();
        let path = store.database_path().to_owned();
        let id = store.create("codex", "/project").unwrap().id;
        store.save_setting("fixture", "saved").unwrap();
        let reader = Store::read_vorkspace(&path).unwrap();

        assert!(path.exists());
        assert_eq!(reader.sessions().unwrap()[0].id, id);
        assert_eq!(reader.setting("fixture").unwrap().as_deref(), Some("saved"));
        assert!(reader.save_setting("fixture", "changed").is_err());
        let reopened = Store::test(&path).unwrap();
        assert_eq!(reopened.sessions().unwrap()[0].id, id);
        assert_eq!(
            reopened.setting("fixture").unwrap().as_deref(),
            Some("saved")
        );
        drop(reopened);
        drop(reader);
        drop(store);
        assert!(!path.parent().unwrap().exists());
    }
}
