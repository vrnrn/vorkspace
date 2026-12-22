//! Generated sidebar titles.
use crate::{
    agent::Settings,
    kind::Kind,
    provider::{self, Request},
};
use std::{
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

pub use crate::session::display_title;

const PROMPT: &str = r#"Generate a title that will help the user recognize this coding session weeks later.
Do not call tools. Reply with just the title on one line.

Before answering, silently reduce the request to:
- Subject: What system, feature, or problem is this really about?
- Outcome: What does the user ultimately want to understand or change?
- Incidental instructions: What only describes how the agent should do the work?

Title the subject and outcome. Discard incidental instructions.

Editorial rules:
- 3-8 words, fewer than 40 characters.
- Use a compact noun phrase or clear action phrase.
- Capture the umbrella goal when the request lists several symptoms or steps.
- Name the product change, not the mock, plan, report, branch, or PR used to produce it.
- Models, subagents, tools, and output formats do not belong in the title unless they are themselves the topic.
- Do not claim the work is complete.
- Do not copy and truncate the user's message.
- Avoid quotes, labels, filler, and trailing punctuation."#;

pub(crate) fn supports(kind: Kind) -> bool {
    matches!(kind, Kind::Codex | Kind::Claude | Kind::Pi | Kind::Omp)
}
pub(crate) fn prompt(message: &str) -> String {
    format!(
        "{PROMPT}\n\nUser message:\n{}",
        crate::response::limit(message, 8_000)
    )
}
pub(crate) fn sanitize(raw: &str) -> String {
    let normalized = raw
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['\'', '"', '`'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if normalized.chars().count() <= 50 {
        normalized
    } else {
        format!(
            "{}...",
            normalized.chars().take(47).collect::<String>().trim_end()
        )
    }
}
pub(crate) fn parse(raw: &str) -> Option<String> {
    let title = sanitize(raw);
    if title.contains(['{', '}']) || !(2..=10).contains(&title.split_whitespace().count()) {
        return None;
    }
    Some(title)
}
pub fn generate_for(
    kind: Kind,
    cwd: &Path,
    message: &str,
    account: crate::accounts::Profile,
    cancel: Arc<AtomicBool>,
) -> Option<String> {
    if !supports(kind) {
        return None;
    }
    let binary = provider::resolve(kind)?;
    let model = match kind {
        Kind::Codex => Some("gpt-5.6-luna".into()),
        Kind::Claude => Some("claude-haiku-4-5".into()),
        _ => None,
    };
    let output = provider::run_text(
        Request {
            kind,
            binary,
            cwd: cwd.into(),
            prompt: prompt(message),
            provider_id: None,
            model,
            settings: Settings {
                account,
                ..Default::default()
            },
        },
        cancel,
    )
    .ok()?;
    parse(&output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn title_accepts_a_short_phrase() {
        assert_eq!(
            parse("Fix session links").as_deref(),
            Some("Fix session links")
        );
        assert!(parse("{broken title}").is_none());
        assert!(parse("single").is_none());
    }
    #[test]
    fn title_and_prompt_limits_preserve_unicode() {
        assert_eq!(
            sanitize("  `Fix   session links`\nignored"),
            "Fix session links"
        );
        assert_eq!(sanitize(&"🙂".repeat(70)).chars().count(), 50);
        assert!(prompt(&"🙂".repeat(9_000)).chars().count() < PROMPT.len() + 8_050);
    }
    #[test]
    fn saved_manual_names_and_deleted_sessions_reject_late_results() {
        let mut db = crate::store::Store::test(Path::new(":memory:")).unwrap();
        let session = db.create("codex", "/tmp").unwrap();
        assert!(db
            .replace_title(session.id, &session.title, "Initial prompt")
            .unwrap());
        db.title(session.id, "Manual name").unwrap();
        assert!(!db
            .replace_title(session.id, "Initial prompt", "Generated name")
            .unwrap());
        let deleted = db.create("codex", "/tmp").unwrap();
        db.delete(deleted.id).unwrap();
        assert!(!db
            .replace_title(deleted.id, &deleted.title, "Generated name")
            .unwrap());
        assert!(db
            .replace_title(99_999, "Initial prompt", "Generated name")
            .is_err());
        assert_eq!(db.sessions().unwrap()[0].title, "Manual name");
    }
}
