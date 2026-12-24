//! Project content search.
use std::{
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub(super) const MAX_MATCHES: usize = 500;
const MAX_FILE_BYTES: u64 = 512 * 1024;
#[derive(Default)]
pub struct SearchOptions {
    pub query: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub include: Option<String>,
    pub exclude: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SearchMatch {
    pub path: String,
    pub relative: String,
    pub line: u32,
    pub column: u32,
    pub preview: String,
    pub highlight: Option<std::ops::Range<usize>>,
}

#[derive(Clone, Debug)]
pub struct SearchResult {
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
}

// A single match can span an entire minified file. Keep the display slice
// bounded even for a greedy regex, and preserve the original column for the editor.
fn preview(line: &str, found: regex::Match<'_>) -> (String, Option<std::ops::Range<usize>>) {
    let start = line.ceil_char_boundary(found.start().saturating_sub(36));
    let end = line.floor_char_boundary((start + 256).min(line.len()));
    let mut text = String::with_capacity(end - start + 6);
    if start > 0 {
        text.push('…');
    }
    let left = text.len() + found.start() - start;
    let right = text.len() + found.end().min(end) - start;
    text.push_str(&line[start..end]);
    if end < line.len() {
        text.push('…');
    }
    (text, (left < right).then_some(left..right))
}

pub fn search_project(
    root: &Path,
    options: &SearchOptions,
    cancel: &AtomicBool,
) -> Result<SearchResult, String> {
    let expanded = crate::shell_env::expand_home(root);
    let root = expanded.as_path();
    let query = options.query.trim();
    if query.is_empty() || cancel.load(Ordering::Acquire) {
        return Ok(SearchResult {
            matches: Vec::new(),
            truncated: false,
        });
    }

    let include = path_filter(options.include.as_deref())?;
    let exclude = path_filter(options.exclude.as_deref())?;
    let matcher = matcher(options, query).map_err(|error| error.to_string())?;
    let mut matches = Vec::new();
    let truncated = crate::files::visit_project_files(root, cancel, |path, relative| {
        if include.as_ref().is_some_and(|set| !set.is_match(relative))
            || exclude.as_ref().is_some_and(|set| set.is_match(relative))
        {
            return true;
        }
        let Some(content) = read_text(path) else {
            return true;
        };
        for (index, line) in content.lines().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if let Some(found) = first_match(line, &matcher, options.whole_word) {
                if matches.len() == MAX_MATCHES {
                    return false;
                }
                let (preview, highlight) = preview(line, found);
                matches.push(SearchMatch {
                    path: path.to_string_lossy().into_owned(),
                    relative: relative.into(),
                    line: (index + 1) as u32,
                    column: line[..found.start()].chars().count() as u32 + 1,
                    preview,
                    highlight,
                });
            }
        }
        true
    })?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(SearchResult {
            matches: Vec::new(),
            truncated: false,
        });
    }
    Ok(SearchResult { matches, truncated })
}

fn read_text(path: &Path) -> Option<String> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_FILE_BYTES || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn matcher(options: &SearchOptions, query: &str) -> Result<regex::Regex, regex::Error> {
    let pattern = if options.regex {
        std::borrow::Cow::Borrowed(query)
    } else {
        std::borrow::Cow::Owned(regex::escape(query))
    };
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .build()
}

fn first_match<'a>(
    line: &'a str,
    matcher: &regex::Regex,
    whole_word: bool,
) -> Option<regex::Match<'a>> {
    matcher
        .find_iter(line)
        .find(|m| !whole_word || is_word_boundary(line, m.start(), m.len()))
}

fn is_word_boundary(line: &str, start: usize, len: usize) -> bool {
    let word = |ch: char| ch.is_alphanumeric() || ch == '_';
    !line[..start].chars().next_back().is_some_and(word)
        && !line[start + len..].chars().next().is_some_and(word)
}

fn glob_tokens(value: Option<&str>) -> impl Iterator<Item = &str> {
    value
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

fn path_filter(value: Option<&str>) -> Result<Option<regex::RegexSet>, String> {
    let mut patterns = Vec::new();
    for glob in glob_tokens(value) {
        let glob = glob.trim_start_matches("./").trim_end_matches('/');
        let mut pattern = regex::escape(glob).replace("\\*", ".*").replace("\\?", ".");
        if !glob.contains(['*', '?']) {
            pattern.push_str("(?:/.*)?");
        }
        patterns.push(format!(r"\A{pattern}\z"));
    }
    if patterns.is_empty() {
        return Ok(None);
    }
    regex::RegexSetBuilder::new(patterns)
        .dot_matches_new_line(true)
        .build()
        .map(Some)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(query: &str) -> SearchOptions {
        SearchOptions {
            query: query.into(),
            ..Default::default()
        }
    }
    #[test]
    fn finds_literal_content_and_unicode_columns_and_skips_binary() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("notes.txt"), "first\né🙂 Needle.*\n").unwrap();
        std::fs::write(dir.path().join("binary"), b"\0Needle.*").unwrap();
        let result =
            search_project(dir.path(), &options("needle.*"), &AtomicBool::new(false)).unwrap();
        assert_eq!(result.matches.len(), 1);
        assert_eq!((result.matches[0].line, result.matches[0].column), (2, 4));
        assert!(!result.truncated);
        assert!(
            search_project(dir.path(), &options("absent"), &AtomicBool::new(false))
                .unwrap()
                .matches
                .is_empty()
        );
        assert!(
            search_project(dir.path(), &options("needle"), &AtomicBool::new(true))
                .unwrap()
                .matches
                .is_empty()
        );
    }
    #[test]
    fn search_honors_filters_and_caps_results() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("many.txt"), "needle\n".repeat(2000)).unwrap();
        std::fs::write(dir.path().join("other.rs"), "needle\n").unwrap();
        let cancel = AtomicBool::new(false);
        let mut opts = options("needle");
        opts.include = Some("*.rs".into());
        let found = search_project(dir.path(), &opts, &cancel).unwrap();
        assert_eq!(found.matches.len(), 1);
        assert_eq!(found.matches[0].relative, "other.rs");
        let limited = search_project(dir.path(), &options("needle"), &cancel).unwrap();
        assert_eq!(limited.matches.len(), 500);
        assert!(limited.truncated);
        assert!(search_project(dir.path(), &options("nothing"), &cancel)
            .unwrap()
            .matches
            .is_empty());
    }

    #[test]
    fn search_preserves_literal_names_and_uses_the_regex_match_column() {
        let dir = tempfile::tempdir().unwrap();
        let relative = "a\\b\nnotes.txt";
        let path = dir.path().join(relative);
        std::fs::write(&path, "é🙂 target42\n").unwrap();
        std::fs::write(dir.path().join("binary"), b"\0target42").unwrap();
        let mut opts = options("target[0-9]+");
        opts.regex = true;
        let hits = search_project(dir.path(), &opts, &AtomicBool::new(false)).unwrap();
        assert_eq!(hits.matches.len(), 1);
        let first = &hits.matches[0];
        assert_eq!((first.relative.as_str(), first.column), (relative, 4));
        assert_eq!(Path::new(&first.path), path);
    }

    #[test]
    fn ordinary_folders_support_regex_and_anchored_globs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        for path in ["src/a.rs", "src/a.txt", "src/skip.rs", "outside.rs"] {
            std::fs::write(dir.path().join(path), "🙂 needle7").unwrap();
        }
        let mut opts = options("needle[0-9]+");
        opts.regex = true;
        opts.include = Some("src/*.rs".into());
        opts.exclude = Some("src/skip.?s".into());
        let hits = search_project(dir.path(), &opts, &AtomicBool::new(false)).unwrap();
        assert_eq!(hits.matches.len(), 1);
        assert_eq!(
            (hits.matches[0].relative.as_str(), hits.matches[0].column),
            ("src/a.rs", 3)
        );
        opts.query = "[".into();
        assert!(search_project(dir.path(), &opts, &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn long_line_has_bounded_utf8_preview_and_original_column() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!("{}β42{}", "𝄞.".repeat(40_000), "🙂".repeat(40_000));
        std::fs::write(dir.path().join("file"), text).unwrap();
        let mut opts = options("β.*$");
        opts.regex = true;
        let result = search_project(dir.path(), &opts, &AtomicBool::new(false)).unwrap();
        let hit = &result.matches[0];
        assert_eq!(hit.column, 80_001);
        assert!(hit.preview.len() <= 262);
        assert!(hit.preview.starts_with('…') && hit.preview.ends_with('…'));
        let marked = &hit.preview[hit.highlight.clone().unwrap()];
        assert!(marked.starts_with("β42🙂") && marked.ends_with('🙂'));
    }

    #[test]
    fn whole_word_unicode_does_not_slice_inside_utf8() {
        let mut opts = options("é");
        opts.whole_word = true;
        let line = "café é!";
        let matcher = matcher(&opts, "é").unwrap();
        let found = first_match(line, &matcher, true).unwrap();
        assert_eq!(line[..found.start()].chars().count() + 1, 6);
    }
}
