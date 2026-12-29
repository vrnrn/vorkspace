//! The runner holds only the current turn. Its cursor starts at the stored tail,
//! so a normal Send neither loads nor hashes prior messages.
use super::*;
use sha2::{Digest, Sha256};

/// Metadata committed with a provider-acknowledged prompt.
pub enum Prompt<'a> {
    Initial {
        source: &'a ProviderSource,
        attempt: &'a str,
        title: Option<&'a str>,
        settings: &'a crate::agent::Settings,
        receipt: &'a crate::agent::TurnInfo,
    },
    LiveInput {
        input: &'a SubmissionReceipt,
        receipt: Option<&'a crate::agent::TurnInfo>,
    },
}

pub struct TurnHistory {
    pub(super) session: i64,
    pub(super) initial_version: i64,
    pub(super) version: i64,
    pub(super) position: usize,
    pub offset: usize,
    pub(super) ids: Vec<String>,
    pub(super) rows: Vec<[u8; 32]>,
    /// Loaded once per Claude thread. A resumed thread may have no known
    /// counters yet, while a new thread starts with a known empty count.
    pub(super) claude_totals: Option<(String, Option<Vec<crate::agent::usage::Meter>>)>,
    pub refresh: bool,
}

impl TurnHistory {
    /// The UI may advance an existing display cursor only across this
    /// writer's uninterrupted run of commits. A rebase needs a fresh read.
    pub fn committed_range(&self) -> Option<(i64, i64)> {
        (!self.refresh).then_some((self.initial_version, self.version))
    }

    pub(super) fn fingerprints(rows: &[Row]) -> impl Iterator<Item = [u8; 32]> + '_ {
        rows.iter().map(|row| {
            let mut hash = Sha256::new();
            hash.update((row.role.len() as u64).to_le_bytes());
            hash.update(row.role.as_bytes());
            hash.update([u8::from(row.first), u8::from(row.sent_at.is_some())]);
            hash.update(row.sent_at.unwrap_or_default().to_le_bytes());
            hash.update(row.text.as_bytes());
            hash.finalize().into()
        })
    }
}

impl Store {
    /// Rows and the first dirty index are relative to the active turn.
    #[track_caller]
    pub fn write_turn_rows(
        &self,
        id: i64,
        from: usize,
        rows: &[Row],
        prompt: Option<Prompt<'_>>,
        writer: &mut TurnHistory,
    ) -> Result<(), String> {
        if id != writer.session || from > rows.len() || from > writer.rows.len() {
            return Err("Invalid active turn position.".into());
        }
        self.write_history_rows(
            self.write_transaction()?,
            id,
            from,
            rows,
            prompt,
            Some(writer),
        )
    }
}
