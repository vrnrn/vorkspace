//! Preferences and Bot dispatch use the same transaction as the owning session.
use super::*;

impl Store {
    pub fn setting(&self, key: &str) -> Result<Option<String>, String> {
        sql(
            sql(self.conn.prepare("SELECT value FROM settings WHERE key=?1"))?
                .query_row([key], |row| row.get(0))
                .optional(),
        )
    }

    pub fn save_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.require_writable()?;
        #[cfg(any(test, feature = "test-support"))]
        self.check_setting_for_test(key, value)?;
        sql(sql(self.conn.prepare(
            "INSERT INTO settings(key,value) VALUES(?1,?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value!=excluded.value",
        ))?
        .execute(params![key, value]))?;
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn save_settings(&self, values: &[(&str, &str)]) -> Result<(), String> {
        self.require_writable()?;
        let tx = sql(self.conn.unchecked_transaction())?;
        for &(key, value) in values {
            self.save_setting(key, value)?;
        }
        sql(tx.commit())
    }

    pub(super) fn delete_session_settings(&self, id: i64) -> Result<bool, String> {
        let linked = self.delete_bot_work_session(id)?;
        self.retire_chat_decisions(id)?;
        self.delete_accepted_prompt_locators(id)?;
        sql(self
            .conn
            .execute("DELETE FROM settings WHERE key='bot-context:'||?1", [id]))?;
        sql(self.conn.execute(
            "DELETE FROM settings WHERE key GLOB ?1 OR key GLOB ?2",
            [format!("claude-usage/{id}/*"), format!("work-stop/{id}/*")],
        ))?;
        Ok(linked)
    }
}
