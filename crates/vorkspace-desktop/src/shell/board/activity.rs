//! Short previews for the session events written by Store::sync_session.
//! The ticket's stored text and the conversation itself stay intact.
use vorkspace_core::work::Entry;
use vorkspace_model::markdown_model::{Block, parse_full};

pub(super) struct Event<'a> {
    pub state: &'a str,
    pub title: &'a str,
    pub preview: Option<String>,
}

/// Human notes, Bot updates and questions remain full-length, including
/// entries with a link back to a primary conversation.
pub(super) fn session_event<'a>(entry: &'a Entry, newer: Option<&Entry>) -> Option<Event<'a>> {
    entry.session?;
    let (header, result) = entry.text.split_once('\n').unwrap_or((&entry.text, ""));
    let (state, title) = header.split_once(" · ")?;
    let preview = match state {
        "Queued" | "Running" | "Removed" if result.is_empty() => None,
        "Completed" | "Stopped" | "Failed" => excerpt(result).filter(|text| {
            !text.eq_ignore_ascii_case(title)
                && !newer.is_some_and(|note| note.session.is_none() && note.text.contains(text))
        }),
        _ => return None,
    };
    Some(Event {
        state,
        title,
        preview,
    })
}

/// Use one sentence of prose. The provider summary can end in the middle
/// of a Markdown destination, so never display an unparsed link or a path.
fn excerpt(result: &str) -> Option<String> {
    let line = result.lines().map(str::trim).find(|s| !s.is_empty())?;
    let line = line.trim_start_matches("• ");
    let text: String;
    let prose = if line.contains(['[', '*', '`', '<', '~', '_']) {
        let tree = parse_full(line);
        let (Block::Paragraph { runs } | Block::Heading { runs, .. }) = &tree.blocks.first()?.block
        else {
            return None;
        };
        text = runs.iter().map(|run| run.text.as_str()).collect();
        text.trim()
    } else {
        line
    };
    let mut words = String::new();
    for word in prose.split_whitespace() {
        let bare = word.trim_start_matches(['(', '[', '"', '\'']);
        if bare.starts_with(['/', '\\'])
            || bare.starts_with("~/")
            || word.contains("](")
            || word.contains(":/")
            || word.contains(":\\")
            || word.contains("=/")
        {
            return None;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(word);
        if word.ends_with(['.', '!', '?', '。', '！', '？']) {
            break;
        }
    }
    if words.is_empty() || words.ends_with(':') || !words.chars().any(char::is_alphanumeric) {
        return None;
    }
    if let Some((end, _)) = words.char_indices().nth(150) {
        let short = &words[..end];
        let stop = short.rfind(' ').filter(|i| *i > end / 2).unwrap_or(end);
        words.truncate(stop);
        words.push('…');
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_previews_are_short_plain_prose_and_never_guess_incomplete_links() {
        for (body, expected) in [
            (
                "Verified on Python 3.11.16. More details.",
                Some("Verified on Python 3.11.16."),
            ),
            (
                "Shipped the queue.\n• [cli.py](/Users/me/app/cli.py)",
                Some("Shipped the queue."),
            ),
            (
                "**Fixed** [queue.py](/Users/me/queue.py) in `retry`.",
                Some("Fixed queue.py in retry."),
            ),
            (
                "• [Read the report](https://example.org/test)",
                Some("Read the report"),
            ),
            ("Saved [report](/Users/me/ap…", None),
            ("See /Users/me/my-app/test.py", None),
            ("Report at `/tmp/output`.", None),
            ("Output:\n• /tmp/build", None),
            ("", None),
        ] {
            assert_eq!(excerpt(body).as_deref(), expected, "{body}");
        }
        let preview = excerpt(&"長い説明".repeat(100)).unwrap();
        assert!(preview.ends_with('…') && preview.chars().count() <= 151);
    }

    #[test]
    fn owner_notes_and_questions_survive_and_repeated_summaries_appear_once() {
        let row = |session, text: &str| Entry {
            session,
            text: text.into(),
            at: 5,
            actor: "chief".into(),
        };
        let note = row(
            None,
            "In review → Done · All 32 tests passed.\nOne browser check remains.",
        );
        let report = row(
            Some(4),
            "Completed · Review the queue\nAll 32 tests passed.\nDetails follow.",
        );
        let event = session_event(&report, Some(&note)).unwrap();
        assert_eq!(event.title, "Review the queue");
        assert_eq!(event.preview, None);
        assert_eq!(
            session_event(&report, None).unwrap().preview.as_deref(),
            Some("All 32 tests passed.")
        );
        assert!(session_event(&note, None).is_none());
        assert!(session_event(&row(None, &report.text), None).is_none());
        assert!(session_event(&row(Some(5), "Needs input · Keep the old index?"), None).is_none());
        let retry = row(Some(4), "Failed · Start server\nThe port is busy.");
        assert_eq!(
            session_event(&retry, None).unwrap().preview.as_deref(),
            Some("The port is busy.")
        );
    }
}
