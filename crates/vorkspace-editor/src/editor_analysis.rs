//! Bounded highlighting, folds and Find with the bundled Lezer and CodeMirror grammars.
use rquickjs::{Context, Function, Promise, Runtime};
use serde::Deserialize;
use std::time::Duration;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Analysis {
    pub folds: Vec<Fold>,
    pub tokens: Vec<Token>,
}
#[derive(Clone, Debug, Deserialize)]
pub struct Token {
    pub from: usize,
    pub to: usize,
    pub kind: TokenKind,
}

/// Semantic highlighting shared by both parsers. The JS wire names remain
/// compatible with the embedded language definitions and desktop theme.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub enum TokenKind {
    #[serde(rename = "var(--syntax-keyword)")]
    Keyword,
    #[serde(rename = "var(--syntax-callable)")]
    Callable,
    #[serde(rename = "var(--syntax-string)")]
    String,
    #[serde(rename = "var(--syntax-type)")]
    Type,
    #[serde(rename = "var(--syntax-tag)")]
    Tag,
    #[serde(rename = "var(--syntax-number)")]
    Number,
    #[serde(rename = "var(--syntax-comment)")]
    Comment,
    #[serde(rename = "var(--syntax-property)")]
    Property,
    #[serde(rename = "var(--syntax-meta)")]
    Meta,
    #[serde(rename = "var(--color-markdown-heading)")]
    Heading,
    #[serde(rename = "var(--syntax-invalid)")]
    Invalid,
    #[default]
    #[serde(other)]
    Text,
}

impl AsRef<str> for TokenKind {
    fn as_ref(&self) -> &str {
        match self {
            Self::Keyword => "var(--syntax-keyword)",
            Self::Callable => "var(--syntax-callable)",
            Self::String => "var(--syntax-string)",
            Self::Type => "var(--syntax-type)",
            Self::Tag => "var(--syntax-tag)",
            Self::Number => "var(--syntax-number)",
            Self::Comment => "var(--syntax-comment)",
            Self::Property => "var(--syntax-property)",
            Self::Meta => "var(--syntax-meta)",
            Self::Heading => "var(--color-markdown-heading)",
            Self::Invalid => "var(--syntax-invalid)",
            Self::Text => "",
        }
    }
}
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Fold {
    pub from: usize,
    pub to: usize,
}
#[derive(Clone, Debug, Deserialize)]
pub struct SearchMatch {
    pub from: usize,
    pub to: usize,
}
#[derive(Clone, Debug, Default, Deserialize)]
pub struct SearchResult {
    pub matches: Vec<SearchMatch>,
    pub invalid: bool,
}
/// CPU time used by this thread. These interpreters run to completion on the
/// calling thread and cannot block, so limiting this bounds their work exactly
/// as a wall clock would, without charging them for time a busy machine gave to
/// other processes.
fn thread_cpu_time() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid out-pointer for a clock id that every Unix target provides.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}
fn runtime() -> Result<(Runtime, Context), String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(256 * 1024 * 1024);
    runtime.set_max_stack_size(4 * 1024 * 1024);
    let deadline = thread_cpu_time() + Duration::from_secs(3);
    runtime.set_interrupt_handler(Some(Box::new(move || thread_cpu_time() > deadline)));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    Ok((runtime, context))
}
pub fn search(
    source: &str,
    query: &str,
    case: bool,
    word: bool,
    regex: bool,
) -> Result<SearchResult, String> {
    let (_runtime, context) = runtime()?;
    let json = context
        .with(|ctx| -> rquickjs::Result<String> {
            ctx.eval::<(), _>(include_str!("../assets/native-search.js"))?;
            let function: Function = ctx.globals().get("vorkspaceSearch")?;
            function.call((source, query, case, word, regex))
        })
        .map_err(|e| e.to_string())?;
    let mut result: SearchResult = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    // Convert all positions in one pass, even when the file has many matches.
    if !result.matches.is_empty() {
        let offsets = byte_offsets(source);
        for m in &mut result.matches {
            m.from = offsets[m.from.min(offsets.len() - 1)];
            m.to = offsets[m.to.min(offsets.len() - 1)];
        }
    }
    Ok(result)
}
fn byte_offsets(source: &str) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(source.len() + 1);
    for (at, ch) in source.char_indices() {
        offsets.extend(std::iter::repeat_n(at, ch.len_utf16()));
    }
    offsets.push(source.len());
    offsets
}
/// The one contiguous replacement between two texts, found by trimming their
/// common prefix and suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub old_end: usize,
    pub new_end: usize,
}
impl Edit {
    pub fn between(old: &str, new: &str) -> Option<Self> {
        if old == new {
            return None;
        }
        let (a, b) = (old.as_bytes(), new.as_bytes());
        let mut start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let room = a.len().min(b.len()) - start;
        let suffix = a
            .iter()
            .rev()
            .zip(b.iter().rev())
            .take(room)
            .take_while(|(x, y)| x == y)
            .count();
        // The shared bytes are identical, so both texts agree on boundaries.
        while !old.is_char_boundary(start) {
            start -= 1;
        }
        let (mut old_end, mut new_end) = (a.len() - suffix, b.len() - suffix);
        while !old.is_char_boundary(old_end) {
            old_end += 1;
            new_end += 1;
        }
        Some(Self {
            start,
            old_end,
            new_end,
        })
    }
    /// Where `from..to` lands after the edit. Ranges around the edit stretch
    /// over the new text, ranges cut by it are trimmed, and ranges inside the
    /// replaced text are gone.
    pub(crate) fn map(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let shift = |at: usize| at - self.old_end + self.new_end;
        if to <= self.start {
            return Some((from, to));
        }
        if from >= self.old_end {
            return Some((shift(from), shift(to)));
        }
        let from = if from <= self.start {
            from
        } else {
            self.new_end
        };
        let to = if to >= self.old_end {
            shift(to)
        } else {
            self.start
        };
        (from < to).then_some((from, to))
    }
}
impl Analysis {
    /// Last results moved through an edit, so the buffer keeps its colours,
    /// and folds while fresh analysis runs.
    pub fn remapped(&self, edit: Edit) -> Self {
        let tokens = self
            .tokens
            .iter()
            .filter_map(|t| {
                let (from, to) = edit.map(t.from, t.to)?;
                Some(Token {
                    from,
                    to,
                    kind: t.kind,
                })
            })
            .collect();
        let folds = self
            .folds
            .iter()
            .filter_map(|f| {
                let (from, to) = edit.map(f.from, f.to)?;
                Some(Fold { from, to })
            })
            .collect();
        Self { folds, tokens }
    }
}
pub fn analyze(path: &str, source: &str) -> Result<Analysis, String> {
    // Allow about one second per 64 KiB so large files can finish parsing.
    let budget = Duration::from_secs(source.len().div_ceil(64 * 1024).clamp(2, 30) as u64);
    analyze_within(path, source, budget)
}

fn analyze_within(path: &str, source: &str, budget: Duration) -> Result<Analysis, String> {
    let runtime = Runtime::new().map_err(|e| e.to_string())?;
    runtime.set_memory_limit(64 * 1024 * 1024);
    runtime.set_max_stack_size(2 * 1024 * 1024);
    let deadline = thread_cpu_time() + budget;
    runtime.set_interrupt_handler(Some(Box::new(move || thread_cpu_time() > deadline)));
    let context = Context::full(&runtime).map_err(|e| e.to_string())?;
    let json = context
        .with(|ctx| -> rquickjs::Result<String> {
            ctx.eval::<(), _>(include_str!("../assets/native-editor.js"))?;
            let function: Function = ctx.globals().get("vorkspaceAnalyze")?;
            function.call::<_, Promise>((path, source))?.finish()
        })
        // An interrupted job leaves the async call pending forever, which
        // rquickjs reports as a dead lock. Name the real cause.
        .map_err(|e| {
            if thread_cpu_time() > deadline {
                format!("analysis exceeded its {budget:?} budget")
            } else {
                e.to_string()
            }
        })?;
    let mut analysis: Analysis = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    // CodeMirror offsets are UTF-16, while native selection uses UTF-8.
    let offsets = byte_offsets(source);
    let byte = |at: usize| offsets[at.min(offsets.len() - 1)];
    for token in &mut analysis.tokens {
        token.from = byte(token.from);
        token.to = byte(token.to);
    }
    for fold in &mut analysis.folds {
        fold.from = byte(fold.from);
        fold.to = byte(fold.to);
    }
    Ok(analysis)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_classes_decode_to_semantic_kinds_and_unknown_classes_keep_plain_text() {
        for kind in [
            TokenKind::Keyword,
            TokenKind::Callable,
            TokenKind::String,
            TokenKind::Type,
            TokenKind::Tag,
            TokenKind::Number,
            TokenKind::Comment,
            TokenKind::Property,
            TokenKind::Meta,
            TokenKind::Heading,
            TokenKind::Invalid,
        ] {
            let wire = serde_json::to_string(kind.as_ref()).unwrap();
            assert_eq!(serde_json::from_str::<TokenKind>(&wire).unwrap(), kind);
        }
        assert_eq!(
            serde_json::from_str::<TokenKind>("\"var(--future-style)\"").unwrap(),
            TokenKind::Text
        );
        assert_eq!(TokenKind::Text.as_ref(), "");
    }
}

#[cfg(test)]
mod parity_tests;

#[cfg(test)]
mod edit_tests {
    use super::*;

    #[test]
    fn edits_trim_shared_text_on_character_boundaries() {
        assert_eq!(Edit::between("abc", "abc"), None);
        assert_eq!(
            Edit::between("let a;", "let ab;"),
            Some(Edit {
                start: 5,
                old_end: 5,
                new_end: 6
            })
        );
        // é and è share their first UTF-8 byte; the edit covers whole chars.
        assert_eq!(
            Edit::between("aéb", "aèb"),
            Some(Edit {
                start: 1,
                old_end: 3,
                new_end: 3
            })
        );
    }

    #[test]
    fn remapping_keeps_colours_through_an_edit() {
        let token = |from, to| Token {
            from,
            to,
            kind: TokenKind::String,
        };
        let analysis = Analysis {
            tokens: vec![token(0, 3), token(4, 9), token(10, 12)],
            ..Default::default()
        };
        // Typing inside the middle token stretches it; later ones shift.
        let typed = Edit::between("let \"abc\" x;", "let \"abXc\" x;").unwrap();
        let spans: Vec<_> = analysis
            .remapped(typed)
            .tokens
            .iter()
            .map(|t| (t.from, t.to))
            .collect();
        assert_eq!(spans, [(0, 3), (4, 10), (11, 13)]);
        // Deleting a token's whole text drops it.
        let gone = Edit {
            start: 4,
            old_end: 9,
            new_end: 4,
        };
        assert_eq!(analysis.remapped(gone).tokens.len(), 2);
    }
}
