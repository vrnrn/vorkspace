//! Session preferences exclude turn history. SQLite projects the sidebar fields.
use super::*;

impl Store {
    /// Read scalar preferences without projecting historical turn receipts.
    pub fn agent_preferences(&self, id: i64) -> Result<Option<Settings>, String> {
        let raw: Option<String> = sql(self
            .conn
            .query_row(
                "SELECT preferences FROM sessions WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .optional())?;
        raw.as_deref().map(parse).transpose()
    }

    pub(in crate::store) fn agent_configuration(
        &self,
        id: i64,
    ) -> Result<Option<(LocalAgentBinding, Settings)>, String> {
        let row = sql(self
            .conn
            .query_row(
                "SELECT harness, provider_session_id, preferences,cwd FROM sessions WHERE id=?1",
                [id],
                |r| {
                    Ok((
                        LocalAgentBinding {
                            provider: r.get(0)?,
                            provider_id: r.get(1)?,
                            project: r.get(3)?,
                        },
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional())?;
        row.map(|(binding, preferences)| Ok((binding, parse(&preferences)?)))
            .transpose()
    }

    pub fn save_agent_preferences(&self, id: i64, settings: &Settings) -> Result<(), String> {
        self.require_writable()?;
        let changed = sql(self.conn.execute(
            "UPDATE sessions SET preferences=?2 WHERE id=?1",
            params![id, encode(settings)?],
        ))?;
        if changed == 0 {
            return Err("Session no longer exists".into());
        }
        Ok(())
    }
}
