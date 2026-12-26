//! Composer tokens and turn preparation, independent of the UI.
use crate::files::ProjectFile;
use std::{
    borrow::Cow,
    io::Read,
    ops::Range,
    path::{Path, PathBuf},
};

pub const MAX_ATTACHMENTS: usize = 20;
pub const MAX_EMBED_BYTES: u64 = 20 * 1024 * 1024;

/// Quote selected rendered text into the draft without replacing what is there.
pub fn append_selection_quote(draft: &str, text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = normalized.trim();
    if text.is_empty() {
        return draft.into();
    }
    let quote = text
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let separator = if draft.is_empty() || draft.ends_with("\n\n") {
        ""
    } else if draft.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{draft}{separator}{quote}\n\n")
}

#[cfg(test)]
mod quote_tests {
    use super::*;
    #[test]
    fn quote_preserves_existing_draft_blank_lines_and_unicode() {
        assert_eq!(
            append_selection_quote("draft", " one\r\n\r\ncafé 🙂 "),
            "draft\n\n> one\n>\n> café 🙂\n\n"
        );
        assert_eq!(append_selection_quote("draft\n", "x"), "draft\n\n> x\n\n");
        assert_eq!(append_selection_quote("draft\n\n", "x"), "draft\n\n> x\n\n");
        assert_eq!(append_selection_quote("unchanged", " \r\n "), "unchanged");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    Command,
    Skill,
    Mention,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub trigger: Trigger,
    pub range: Range<usize>,
    pub query: String,
}

/// Claude can disambiguate two commands with a project prefix such as
/// apps/web:review. Do not mistake ordinary absolute paths for that prefix.
pub(crate) fn namespaced_command(word: &str) -> bool {
    word.split_once(':').is_some_and(|(prefix, name)| {
        !name.is_empty()
            && !name.contains('/')
            && prefix
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."))
    })
}

/// Byte offsets match the native editor. A trigger must start on a word boundary;
/// paths, URLs, emails, selections and IME marked text never become commands.
pub fn token_at(text: &str, cursor: usize) -> Option<Token> {
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let start = text[..cursor]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let fragment = &text[start..cursor];
    let trigger = match fragment.chars().next()? {
        '/' => Trigger::Command,
        '$' => Trigger::Skill,
        '@' => Trigger::Mention,
        _ => return None,
    };
    let end = text[cursor..]
        .find(char::is_whitespace)
        .map_or(text.len(), |i| cursor + i);
    let query = &fragment[1..];
    let word = &text[start + 1..end];
    if query.contains(['@', '\n', '\r'])
        || (trigger == Trigger::Command
            && (word.contains('\\') || (word.contains(['/', '.']) && !namespaced_command(word))))
        || (trigger == Trigger::Skill
            && ((!word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()))
                || !word
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))))
    {
        return None;
    }
    let prefix = &text[..start];
    let line = prefix.rsplit(['\r', '\n']).next().unwrap_or(prefix);
    if line.trim_start().starts_with('>') {
        return None;
    }
    Some(Token {
        trigger,
        range: start..end,
        query: query.to_owned(),
    })
}

pub fn consume_command<'a>(text: &'a str, command: &str) -> Option<&'a str> {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    text[..end]
        .strip_prefix('/')?
        .eq_ignore_ascii_case(command)
        .then(|| text[end..].trim_start())
}

/// Prefer leaf and consecutive matches, then a compact fuzzy subsequence.
pub fn score(query: &str, value: &str) -> Option<i64> {
    score_folded(&query.to_lowercase(), value)
}

fn score_folded(query: &str, value: &str) -> Option<i64> {
    if query.is_empty() {
        return Some(0);
    }
    let value = if value
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(value.to_lowercase())
    };
    if value.as_ref() == query {
        return Some(10_000);
    }
    let leaf = value.rsplit('/').next().unwrap_or(&value);
    if leaf.starts_with(query) {
        return Some(5_000 - value.len() as i64);
    }
    if let Some(at) = value.find(query) {
        return Some(3_000 - at as i64 - value.len() as i64);
    }
    let mut rest = value.as_ref();
    let mut gaps = 0;
    for ch in query.chars() {
        let at = rest.find(ch)?;
        gaps += at;
        rest = &rest[at + ch.len_utf8()..];
    }
    Some(1_000 - gaps as i64 - value.len() as i64)
}
pub fn rank_files<'a>(files: &'a [ProjectFile], query: &str, limit: usize) -> Vec<&'a ProjectFile> {
    if limit == 0 {
        return Vec::new();
    }
    let query = query.to_lowercase();
    let mut matches: Vec<_> = files
        .iter()
        .filter_map(|f| score_folded(&query, &f.relative).map(|s| (s, f)))
        .collect();
    let order = |(a, x): &(i64, &ProjectFile), (b, y): &(i64, &ProjectFile)| {
        b.cmp(a).then_with(|| x.relative.cmp(&y.relative))
    };
    if matches.len() > limit {
        matches.select_nth_unstable_by(limit, order);
        matches.truncate(limit);
    }
    matches.sort_unstable_by(order);
    matches.into_iter().map(|(_, file)| file).collect()
}
pub fn validate_attachments(paths: &[PathBuf]) -> Result<(), String> {
    if paths.len() > MAX_ATTACHMENTS {
        return Err(format!("Attach up to {MAX_ATTACHMENTS} files at a time."));
    }
    let mut total = 0;
    for path in paths {
        let meta = path
            .metadata()
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!("{} is not a file.", path.display()));
        }
        total += meta.len();
        if total > MAX_EMBED_BYTES {
            return Err("Attachments must total 20 MB or less.".into());
        }
    }
    Ok(())
}
pub use crate::transcript::attachments::image_mime;
pub fn image_data(path: &Path) -> Result<String, String> {
    use base64::Engine;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_EMBED_BYTES + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_EMBED_BYTES {
        return Err("Image is larger than 20 MB.".into());
    }
    Ok(base64::engine::general_purpose::STANDARD.encode(data))
}
/// Decode a saved image attachment off the UI thread.
pub fn decode_image_data(data: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    let data = data
        .strip_prefix("data:")
        .and_then(|data| data.split_once(',').map(|(_, data)| data))
        .unwrap_or(data);
    if data.len() as u64 > MAX_EMBED_BYTES.div_ceil(3) * 4 {
        return Err("Image is larger than 20 MB.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_EMBED_BYTES {
        return Err("Image is larger than 20 MB.".into());
    }
    Ok(bytes)
}
/// Add context for project-file mentions and explicit attachments.
pub fn prepare_prompt(text: &str, cwd: &str, attachments: &[PathBuf]) -> Result<String, String> {
    validate_attachments(attachments)?;
    let mut blocks = Vec::new();
    // Mentions use full project-relative paths, including quoted paths with spaces.
    let mentions = mentions(text);
    if let Some(Ok(root)) = (!mentions.is_empty()).then(|| Path::new(cwd).canonicalize()) {
        for relative in mentions {
            if let Ok(path) = root.join(relative).canonicalize() {
                if !path.starts_with(&root) || !path.is_file() {
                    continue;
                }
                blocks.push(format!("Referenced project file: {}", path.display()));
            }
        }
    }
    blocks.extend(attachment_context(attachments)?);
    let text = if text.trim().is_empty() && !attachments.is_empty() {
        "The user attached these files. Use the conversation to determine what to do with them; ask if the intent is unclear."
    } else {
        text
    };
    if blocks.is_empty() {
        Ok(text.to_owned())
    } else {
        Ok(format!("{}\n\n---\n\n{text}", blocks.join("\n\n")))
    }
}

/// Plain text the user attached, separate from any command arguments.
pub(crate) fn attachment_context(attachments: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut blocks = Vec::with_capacity(attachments.len());
    let mut context_bytes = 0;
    for path in attachments {
        let mut block = format!("Attached file: {}", path.display());
        if image_mime(path).is_none() {
            if let Ok(body) = read_text(path, 128 * 1024) {
                if !body.contains('\0') {
                    context_bytes += body.len();
                    if context_bytes > 512 * 1024 {
                        return Err("Attachments exceed the 512 KB text context limit.".into());
                    }
                    block.push_str(&format!("\n<attached_file>\n{body}\n</attached_file>"));
                }
            }
        }
        blocks.push(block);
    }
    Ok(blocks)
}

fn read_text(path: &Path, max: usize) -> Result<String, String> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(max as u64 + 1).read_to_end(&mut data))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() > max {
        return Err(format!(
            "{} exceeds the text attachment limit ({max} bytes).",
            path.display()
        ));
    }
    String::from_utf8(data).map_err(|e| e.to_string())
}
pub fn mention_text(relative: &str) -> String {
    if relative
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\\'))
    {
        format!(
            "@\"{}\"",
            relative.replace('\\', "\\\\").replace('"', "\\\"")
        )
    } else {
        format!("@{relative}")
    }
}
pub fn highlight_ranges(
    text: &str,
    known: &std::collections::HashSet<String>,
) -> Vec<Range<usize>> {
    if !text.contains(['@', '/', '$']) {
        return Vec::new();
    }
    static TOKENS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = TOKENS.get_or_init(|| {
        regex::Regex::new(r#"(?m)(?:^|\s)([/$][^\s]+|@"(?:\\.|[^"\r\n])*"|@[^\s]+)"#)
            .expect("composer token pattern")
    });
    pattern
        .captures_iter(text)
        .filter_map(|capture| {
            let token = capture.get(1)?;
            if !known.contains(token.as_str()) {
                return None;
            }
            let line_start = text[..token.start()].rfind('\n').map_or(0, |i| i + 1);
            (!text[line_start..token.start()]
                .trim_start()
                .starts_with('>'))
            .then(|| token.range())
        })
        .collect()
}
fn mentions(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('>'))
        .flat_map(mentions_in_line)
        .collect()
}
fn mentions_in_line(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut chars = text.chars().peekable();
    let mut boundary = true;
    while let Some(c) = chars.next() {
        if c == '@' && boundary {
            let quoted = chars.peek() == Some(&'"');
            if quoted {
                chars.next();
            }
            let mut path = String::new();
            let mut complete = !quoted;
            while let Some(&next) = chars.peek() {
                if !quoted && next.is_whitespace() {
                    break;
                }
                chars.next();
                if quoted && next == '"' {
                    complete = true;
                    break;
                }
                if quoted && next == '\\' && matches!(chars.peek(), Some('"' | '\\')) {
                    path.push(chars.next().expect("peeked escape"));
                } else {
                    path.push(next);
                }
            }
            if complete && !path.is_empty() {
                result.push(path);
            }
        }
        boundary = c.is_whitespace();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_boundaries_and_unicode() {
        let text = "漢字 /rev tail";
        assert_eq!(token_at(text, 11).unwrap().range, 7..11);
        assert!(token_at("https://host", 12).is_none());
        assert!(token_at("me@host", 7).is_none());
        assert!(token_at("> /review", 9).is_none());
        let after_quote = "> quoted text\n@src";
        assert_eq!(
            token_at(after_quote, after_quote.len()).unwrap().query,
            "src"
        );
        assert!(token_at("/tmp/file", 9).is_none());
        let qualified = "/apps/web:review";
        assert_eq!(
            token_at(qualified, qualified.len()).unwrap().query,
            "apps/web:review"
        );
        assert_eq!(token_at("@src/ma", 7).unwrap().trigger, Trigger::Mention);
    }
    #[test]
    fn skill_tokens_keep_namespaces_and_ignore_quotes_prices_and_shell_syntax() {
        let text = "Try 漢字 $tools:pr_review-2 next";
        let start = text.find('$').unwrap();
        let token = token_at(text, start + 6).unwrap();
        assert_eq!(token.trigger, Trigger::Skill);
        assert_eq!(token.query, "tools");
        assert_eq!(&text[token.range], "$tools:pr_review-2");
        assert_eq!(token_at("$", 1).unwrap().trigger, Trigger::Skill);
        for text in [
            "$10",
            "$12.50",
            "a$b",
            "$$",
            "$HOME/bin",
            "$(pwd)",
            "> $name",
            "xy $foo!",
        ] {
            assert!(token_at(text, text.len()).is_none(), "{text}");
        }
        assert!(token_at("$HOME/bin", 4).is_none());
        let text = "$sk $skill /say_hello /say_hello/path\n> $sk\n$sk/other $sk";
        let ranges = highlight_ranges(text, &["$sk".into(), "/say_hello".into()].into());
        assert_eq!(
            ranges.into_iter().map(|r| &text[r]).collect::<Vec<_>>(),
            ["$sk", "/say_hello", "$sk"]
        );
    }

    #[test]
    fn replacement_and_commands_have_exact_boundaries() {
        assert_eq!(consume_command(" /PLAN fix this", "plan"), Some("fix this"));
        assert_eq!(consume_command("/plan-extra", "plan"), None);
        assert_eq!(
            mentions("Use @\"src/my file.rs\" and @src/lib.rs"),
            vec!["src/my file.rs", "src/lib.rs"]
        );
        assert_eq!(
            mentions("> @quoted.rs\n  > @also-quoted.rs\nUse @actual.rs"),
            vec!["actual.rs"]
        );
        let literal = r#"src/a\b\"c"#;
        assert_eq!(mentions(&mention_text(literal)), vec![literal]);
        assert_eq!(
            mentions(r#"@"src/unclosed and @other.rs"#),
            Vec::<String>::new()
        );
        assert!(score("cpr", "src/composer.rs").is_some());
        assert!(score("xyz", "src/composer.rs").is_none());
    }
    #[test]
    fn text_attachments_reach_the_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let file = root.join("context.txt");
        std::fs::write(&file, "useful context").unwrap();
        let prompt = prepare_prompt("Read this file", root.to_str().unwrap(), &[file]).unwrap();
        assert!(prompt.contains("useful context"));
        assert!(prompt.ends_with("Read this file"));
    }
}
