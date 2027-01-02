//! Incremental, UTF-8-safe transcript blocks. Even a giant single answer is virtualizable.
use memchr::memchr_iter;
use serde::{Deserialize, Serialize};
use std::borrow::{Borrow, Cow};

pub mod attachments;

pub const ROW_BYTES: usize = 2048;
pub const SESSION_BOUNDARY: &str = "session-boundary";
/// Error rows are visible to readers, search and future conversation summaries.
/// Keep provider diagnostics in the run result, out of the conversation.
pub const INTERRUPTED_REPLY: &str = "Reply interrupted";
const ROW_LINES: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interjection {
    pub text: String,
    pub custom_type: String,
    pub severity: Option<String>,
}
impl Interjection {
    pub fn label(&self) -> &str {
        match self.custom_type.as_str() {
            "advisor" => "Advisor",
            "custom" => "Notice",
            label => label,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub role: String,
    pub text: String,
    pub first: bool,
    /// Wall-clock send time, when known, on the first row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
}
impl Row {
    pub fn is_prompt(&self) -> bool {
        matches!(self.role.as_str(), "user" | "bot-system")
    }

    /// A missing-session divider ends the previous reply without starting
    /// a new prompt. Leave it outside the reply's actions and exports.
    pub fn ends_response(&self) -> bool {
        self.is_prompt() || self.role == SESSION_BOUNDARY
    }
}

/// Rows store one logical message in bounded chunks. Most messages fit in
/// one row (including large tool calls), so only join when necessary.
pub fn message_text(rows: &[impl Borrow<Row>]) -> Cow<'_, str> {
    if let [row] = rows {
        return Cow::Borrowed(&row.borrow().text);
    }
    let bytes = rows.iter().map(|row| row.borrow().text.len()).sum();
    let mut text = String::with_capacity(bytes);
    for row in rows {
        text.push_str(&row.borrow().text);
    }
    Cow::Owned(text)
}

#[derive(Default, Debug)]
pub struct Transcript {
    pub rows: Vec<Row>,
}

impl Transcript {
    pub fn begin(&mut self, role: &str) -> usize {
        self.begin_at(self.rows.len(), role)
    }
    pub fn begin_at(&mut self, ix: usize, role: &str) -> usize {
        self.rows.insert(
            ix,
            Row {
                role: role.into(),
                text: String::new(),
                first: true,
                sent_at: Some(crate::time::now_ms()),
            },
        );
        ix
    }

    /// Reopen a saved message with its original timestamp. Keep a tool whole
    /// and use the same row boundaries as live text for everything else.
    pub(crate) fn push_saved(&mut self, role: &str, text: Cow<'_, str>, sent_at: Option<u64>) {
        let mut row = Row {
            role: role.into(),
            text: String::new(),
            first: true,
            sent_at,
        };
        if role == "tool" || chunk_end(&text, 0, 0) == text.len() {
            row.text = text.into_owned();
            self.rows.push(row);
        } else {
            self.rows.push(row);
            self.append(&text);
        }
    }

    /// Returns the first changed row. Earlier rows retain their identities and content.
    pub fn append(&mut self, text: &str) -> usize {
        let changed = self
            .rows
            .len()
            .checked_sub(1)
            .expect("begin a message before appending");
        self.append_at(changed, text);
        changed
    }

    /// A CLI may keep streaming a reply above a newly accepted user message.
    /// Return the last row of the extended reply, preserving all later rows.
    pub fn append_at(&mut self, mut at: usize, mut text: &str) -> usize {
        while !text.is_empty() {
            let last = &mut self.rows[at];
            let lines = memchr_iter(b'\n', last.text.as_bytes()).count();
            let end = chunk_end(text, last.text.len(), lines);
            last.text.push_str(&text[..end]);
            text = &text[end..];
            if !text.is_empty() {
                let role = last.role.clone();
                at += 1;
                self.rows.insert(
                    at,
                    Row {
                        role,
                        text: String::new(),
                        first: false,
                        sent_at: None,
                    },
                );
            }
        }
        at
    }
}

/// Bound height as well as bytes, including newline floods.
fn chunk_end(text: &str, bytes: usize, lines: usize) -> usize {
    if lines >= ROW_LINES {
        return 0;
    }
    let end = text.floor_char_boundary(ROW_BYTES.saturating_sub(bytes).min(text.len()));
    memchr_iter(b'\n', &text.as_bytes()[..end])
        .nth(ROW_LINES - lines - 1)
        .map_or(end, |ix| ix + 1)
}

/// What a streamed snapshot adds to the text already shown. Tokens append
/// verbatim. Completed snapshots contribute only missing suffixes.
pub(crate) fn snapshot_remainder<'a>(already: &str, snapshot: &'a str) -> &'a str {
    if let Some(suffix) = snapshot.strip_prefix(already) {
        suffix
    } else if already.starts_with(snapshot) {
        ""
    } else {
        snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn giant_unicode_message_and_newline_flood_are_bounded() {
        let mut transcript = Transcript::default();
        transcript.begin("assistant");
        let source = "🙂e\u{301}漢字\n".repeat(40_000);
        transcript.append(&source);
        assert!(transcript.rows.iter().all(|r| r.text.len() <= ROW_BYTES));
        assert!(transcript
            .rows
            .iter()
            .all(|r| r.text.matches('\n').count() <= 12));
        assert_eq!(message_text(&transcript.rows), source);
        assert!(matches!(
            message_text(&transcript.rows[..1]),
            Cow::Borrowed(_)
        ));
    }
    #[test]
    fn saved_messages_use_the_same_chunks_as_live_deltas() {
        let mut live = Transcript::default();
        let mut saved = Transcript::default();
        for text in [
            String::new(),
            "\n".repeat(ROW_LINES),
            format!("{}🙂\nrest", "x".repeat(ROW_BYTES - 1)),
            "α🙂\n".repeat(57),
            "🦀漢字".repeat(1700),
        ] {
            let start = live.begin("assistant");
            live.rows[start].sent_at = Some(42);
            for ch in text.chars() {
                live.append(ch.encode_utf8(&mut [0; 4]));
            }
            saved.push_saved("assistant", text.into(), Some(42));
        }
        assert_eq!(saved.rows, live.rows);
    }

    #[test]
    fn append_changes_only_tail_and_preserves_blank_lines() {
        let mut t = Transcript::default();
        t.begin("assistant");
        t.append(&"x".repeat(ROW_BYTES));
        let prefix = t.rows[0].clone();
        t.append("\n");
        t.append("\n");
        assert_eq!(t.rows[0], prefix);
        assert_eq!(t.rows[1].text, "\n\n");
        assert_eq!(snapshot_remainder("Hello", "Hello world"), " world");
        assert_eq!(snapshot_remainder("Hello world", "Hello"), "");
        assert_eq!(snapshot_remainder("Hello", "Hello"), "");
    }
}
