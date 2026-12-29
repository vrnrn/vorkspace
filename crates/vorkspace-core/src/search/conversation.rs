//! Match visible conversation roles. For tool calls, search the summary, input and output.
use super::{recency, Hit, Target};
use crate::{session::Session, transcript::Row};
use regex::Regex;
use std::{
    borrow::Cow,
    ops::Range,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) fn snippet(text: &str, found: Range<usize>) -> String {
    let start = text[..found.start]
        .char_indices()
        .rev()
        .nth(41)
        .map_or(0, |(i, _)| i);
    let end = text[found.end..]
        .char_indices()
        .nth(42)
        .map_or(text.len(), |(i, _)| found.end + i);
    let mut preview = String::with_capacity(end - start + 6);
    if start > 0 {
        preview.push('…');
    }
    for (index, word) in text[start..end].split_whitespace().enumerate() {
        if index != 0 {
            preview.push(' ');
        }
        preview.push_str(word);
    }
    if end < text.len() {
        preview.push('…');
    }
    preview
}

// A tool can return JSON wrapped in an MCP text field. Prefer the matching
// string over escaped braces and IDs. Keep literal field-name hits searchable.
fn json_snippet(text: &str, pattern: &Regex, nested: bool) -> Option<String> {
    use serde_json::Value;
    fn matching_string<'a>(value: &'a Value, pattern: &Regex) -> Option<&'a str> {
        match value {
            Value::String(s) if pattern.is_match(s) => Some(s),
            Value::Array(rows) => rows.iter().find_map(|v| matching_string(v, pattern)),
            Value::Object(map) => map.values().find_map(|v| matching_string(v, pattern)),
            _ => None,
        }
    }
    if text.len() > crate::tool::OUTPUT_LIMIT || !text.trim_start().starts_with(['{', '[']) {
        return None;
    }
    let data = serde_json::from_str::<Value>(text).ok()?;
    let field = matching_string(&data, pattern)?;
    if !nested {
        if let Some(inner) = json_snippet(field, pattern, true) {
            return Some(inner);
        }
    }
    Some(snippet(field, pattern.find(field)?.range()))
}

fn matching_text<'a>(
    role: &str,
    text: &'a str,
    pattern: &Regex,
) -> Option<(Cow<'a, str>, Range<usize>)> {
    if !matches!(
        role,
        "user" | "assistant" | "tool" | "tasks" | "plan" | "image"
    ) {
        return None;
    }
    if role == "tool" {
        let Ok(tool) = serde_json::from_str::<crate::tool::ToolCall>(text) else {
            return Some((Cow::Borrowed(text), pattern.find(text)?.range()));
        };
        let (action, target) = tool.summary();
        let label = format!("{action}\n{target}");
        if pattern.as_str().contains('\n') {
            let combined = format!("{label}\n{}\n{}", tool.input, tool.output);
            let at = pattern.find(&combined)?.range();
            return Some((Cow::Owned(combined), at));
        }
        for part in [label, tool.input, tool.output] {
            if let Some(at) = pattern.find(&part).map(|m| m.range()) {
                return Some((Cow::Owned(part), at));
            }
        }
        return None;
    }
    Some((Cow::Borrowed(text), pattern.find(text)?.range()))
}

pub fn message_hit(
    session: &Session,
    row: usize,
    role: &str,
    text: &str,
    pattern: &Regex,
    live: bool,
) -> Option<Hit> {
    let (text, found) = matching_text(role, text, pattern)?;
    let title = if role == "tool" {
        json_snippet(&text, pattern, false).unwrap_or_else(|| snippet(&text, found))
    } else {
        snippet(&text, found)
    };
    // Repeated tool calls should not crowd out a recent question or reply.
    let score = if role == "tool" { 8 } else { 16 } + if live { 4 } else { 0 };
    Some(Hit {
        id: format!("message:{}:{row}", session.id),
        target: Target::Message {
            session: session.id,
            row,
        },
        highlights: pattern
            .find(&title)
            .map(|m| m.range())
            .into_iter()
            .collect(),
        title,
        meta: crate::session::display_title(&session.title, &session.provider).into(),
        provider: session.provider.clone(),
        score: score + recency(session.updated_at),
        updated_at: session.updated_at,
    })
}

pub fn messages(session: &Session, rows: &[Row], pattern: &Regex, cancel: &AtomicBool) -> Vec<Hit> {
    scan(rows, cancel, |start, role, text| {
        message_hit(session, start, role, text, pattern, true)
    })
}

/// Find within one chat only needs row numbers, not result labels or snippets.
pub fn matching_rows(rows: &[Row], pattern: &Regex, cancel: &AtomicBool) -> Vec<usize> {
    scan(rows, cancel, |start, role, text| {
        matches_message(role, text, pattern).then_some(start)
    })
}

pub(crate) fn matches_message(role: &str, text: &str, pattern: &Regex) -> bool {
    matching_text(role, text, pattern).is_some()
}

fn scan<T>(
    rows: &[Row],
    cancel: &AtomicBool,
    mut visit: impl FnMut(usize, &str, &str) -> Option<T>,
) -> Vec<T> {
    let mut hits = vec![];
    let mut start = 0;
    for message in rows.chunk_by(|_, row| !row.first) {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        let text = crate::transcript::message_text(message);
        if let Some(hit) = visit(start, &message[0].role, &text) {
            hits.push(hit);
        }
        start += message.len();
    }
    hits
}
