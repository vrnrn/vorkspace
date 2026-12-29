//! Passive previews keep clickable destinations and the original message
//! in the conversation. Only display the text a reader would copy.
use super::{rows, selection_text};
use vorkspace_model::markdown_model::{Block, parse_full};

/// Use one sentence of prose. The provider summary can end in the middle
/// of a Markdown destination, so never display an unparsed link or a path.
pub fn report_preview(result: &str, limit: usize) -> Option<String> {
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
    if let Some((end, _)) = words.char_indices().nth(limit) {
        let short = &words[..end];
        let stop = short.rfind(' ').filter(|i| *i > end / 2).unwrap_or(end);
        words.truncate(stop);
        words.push('…');
    }
    Some(words)
}

/// Format the bounded excerpt from a saved result once on the reader thread.
pub fn report_text(markdown: &str) -> String {
    let mut text = String::with_capacity(markdown.len());
    for row in parse_full(markdown)
        .blocks
        .iter()
        .flat_map(|b| rows(&b.block))
    {
        if !text.is_empty() {
            if row.gap > 0. || !matches!(row.part, super::Part::Text { .. }) {
                text.push('\n');
            }
            if row.gap >= 16. {
                text.push('\n');
            }
        }
        if let Some(marker) = &row.marker {
            text.push_str(marker);
            text.push(' ');
        }
        text.push_str(&selection_text(&row));
    }
    text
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
            assert_eq!(report_preview(body, 150).as_deref(), expected, "{body}");
        }
        let preview = report_preview(&"長い説明".repeat(100), 150).unwrap();
        assert!(preview.ends_with('…') && preview.chars().count() <= 151);
    }

    #[test]
    fn expanded_reports_show_link_labels_lists_and_the_commands_as_written() {
        let body = "Ran **checks** in [core.rs](/tmp/code/core.rs)\n\n- First\n- Second\n\n```sh\necho 'ok'\n```";
        assert_eq!(
            report_text(body),
            "Ran checks in core.rs\n• First\n• Second\n\necho 'ok'"
        );
    }
}
