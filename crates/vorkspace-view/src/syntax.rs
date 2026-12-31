//! AgentMarkdown's existing Shiki Dark+ palette applied to native text runs.
use std::{ops::Range, sync::OnceLock};
use syntect::{
    easy::HighlightLines,
    highlighting::{Color, FontStyle, StyleModifier, Theme, ThemeItem},
    parsing::SyntaxSet,
    util::LinesWithEndings,
};
use vorkui::HighlightStyle;

pub(crate) const MAX_SOURCE_BYTES: usize = 500_000;

// Syntect covers each line continuously. Store only the exclusive end of
// each color run and a sentinel per line, including blank lines.
struct Run {
    end: u32,
    color: u32,
}
pub(crate) struct HighlightedDocument {
    runs: Vec<Run>,
    line_starts: Vec<u32>,
}
impl HighlightedDocument {
    pub(crate) fn replace_tail(&mut self, lines: usize, tail: Self) {
        let start = self.line_starts[lines];
        self.runs.truncate(start as usize);
        self.line_starts.truncate(lines);
        self.runs.extend(tail.runs);
        self.line_starts
            .extend(tail.line_starts.into_iter().map(|i| i + start));
    }

    pub(crate) fn spans(&self, line: usize) -> impl Iterator<Item = (Range<usize>, u32)> {
        let runs = match self.line_starts.get(line..).unwrap_or_default() {
            &[first, next, ..] => &self.runs[first as usize..next as usize],
            _ => &[],
        };
        let mut start = 0;
        runs.iter().map(move |run| {
            let end = run.end as usize;
            let range = start..end;
            start = end;
            (range, run.color)
        })
    }

    pub(crate) fn styles(&self, line: usize) -> Vec<(Range<usize>, HighlightStyle)> {
        self.spans(line)
            .map(|(range, color)| {
                (
                    range,
                    HighlightStyle {
                        color: Some(vorkspace_ui::theme::highlight_color(color)),
                        ..Default::default()
                    },
                )
            })
            .collect()
    }
}

fn color(value: &str) -> Option<Color> {
    let value = value.strip_prefix('#')?;
    let rgb = u32::from_str_radix(value, 16).ok()?;
    Some(Color {
        r: (rgb >> 16) as u8,
        g: (rgb >> 8) as u8,
        b: rgb as u8,
        a: 255,
    })
}
fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        let data: serde_json::Value =
            serde_json::from_str(include_str!("../assets/dark-plus.json")).unwrap();
        let mut theme = Theme::default();
        theme.settings.foreground = color("#D4D4D4");
        for token in data["tokenColors"].as_array().into_iter().flatten() {
            let scopes: Vec<_> = if let Some(s) = token["scope"].as_str() {
                vec![s]
            } else {
                token["scope"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str())
                    .collect()
            };
            for scope in scopes {
                if let Ok(scope) = scope.parse() {
                    let mut font = FontStyle::empty();
                    let font_style = token["settings"]["fontStyle"].as_str().unwrap_or("");
                    if font_style.contains("italic") {
                        font |= FontStyle::ITALIC;
                    }
                    if font_style.contains("bold") {
                        font |= FontStyle::BOLD;
                    }
                    theme.scopes.push(ThemeItem {
                        scope,
                        style: StyleModifier {
                            foreground: token["settings"]["foreground"].as_str().and_then(color),
                            font_style: (!font.is_empty()).then_some(font),
                            ..Default::default()
                        },
                    });
                }
            }
        }
        theme
    })
}
fn syntaxes() -> &'static SyntaxSet {
    static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn highlighter(language: &str) -> HighlightLines<'static> {
    let syntax = syntaxes();
    let ext = match language {
        "rust" => "rs",
        "javascript" => "js",
        "typescript" | "tsx" => "ts",
        "python" => "py",
        "bash" | "shell" => "sh",
        "markdown" => "md",
        other => other,
    };
    let definition = syntax
        .find_syntax_by_extension(ext)
        .or_else(|| syntax.find_syntax_by_token(language))
        .or_else(|| {
            matches!(ext, "ts" | "tsx" | "jsx" | "plaintext" | "text" | "")
                .then(|| syntax.find_syntax_by_extension("js"))
                .flatten()
        })
        .unwrap_or_else(|| syntax.find_syntax_plain_text());
    HighlightLines::new(definition, theme())
}

pub(crate) fn highlight(source: &str, language: &str) -> Option<HighlightedDocument> {
    highlight_from(source, language, None, false).map(|(doc, _)| doc)
}

/// Colors a document from the top, only as far as it has been read.
pub(crate) struct LazyHighlight {
    source: String,
    language: String,
    /// `None` once parsing has finished or failed.
    cursor: Option<Box<HighlightCursor>>,
    doc: HighlightedDocument,
}

impl LazyHighlight {
    /// Parse at least this many lines at a time, so scrolling stays even.
    const STEP: usize = 64;

    pub(crate) fn new(source: String, language: &str) -> Self {
        let cursor = HighlightCursor {
            parser: highlighter(language),
            offset: 0,
            lines: 0,
        };
        Self {
            source,
            language: language.into(),
            cursor: Some(Box::new(cursor)),
            doc: HighlightedDocument {
                runs: Vec::new(),
                line_starts: vec![0],
            },
        }
    }

    pub(crate) fn styles(&mut self, line: usize) -> Vec<(Range<usize>, HighlightStyle)> {
        if let Some(cursor) = self.cursor.take_if(|cursor| line >= cursor.lines) {
            let (from, lines) = (cursor.offset, cursor.lines);
            let end = self.source[from..]
                .match_indices('\n')
                .nth(line - lines + Self::STEP)
                .map_or(self.source.len(), |(at, _)| from + at + 1);
            if let Some((tail, next)) =
                highlight_from(&self.source[..end], &self.language, Some(cursor), true)
            {
                self.doc.replace_tail(lines, tail);
                self.cursor = next.filter(|_| end < self.source.len());
            }
        }
        self.doc.styles(line)
    }
}

#[cfg(test)]
#[test]
fn colors_read_in_any_order_match_a_whole_parse() {
    let mut source = String::from("/* a comment\nthat spans\n");
    source.push_str(&"still inside\n".repeat(200));
    source.push_str("*/ let s = \"é\";\n");
    source.push_str(&"fn main() { return 1; }\n\n".repeat(200));
    let whole = highlight(&source, "rs").unwrap();
    let count = source.lines().count();
    for order in [
        vec![0, 1, 199, 203, 204, count - 1],
        vec![count - 1, 0, 300],
    ] {
        let mut lazy = LazyHighlight::new(source.clone(), "rs");
        for line in order {
            assert_eq!(lazy.styles(line), whole.styles(line), "line {line}");
        }
        assert!(lazy.cursor.is_none(), "the end was reached");
    }
    let mut top = LazyHighlight::new(source, "rs");
    top.styles(0);
    assert!(top.cursor.unwrap().lines < 100, "the rest waits");
}

/// Parser state at the last newline. A later chunk can still change the
/// meaning of the unfinished line, including multiline comments and strings.
struct HighlightCursor {
    parser: HighlightLines<'static>,
    offset: usize,
    lines: usize,
}

// Oniguruma parser state must stay on the thread that created it. Only
// an unfinished streaming fence needs a parser between requests. Dropping
// its sender releases the thread, even if the transcript closes mid-line.
pub(crate) struct HighlightStream {
    send: std::sync::mpsc::Sender<(vorkui::SharedString, usize)>,
    receive: async_channel::Receiver<(HighlightedDocument, usize)>,
    pub(crate) lines: usize,
}

impl HighlightStream {
    pub(crate) fn start(language: String) -> Option<Self> {
        let (send, jobs) = std::sync::mpsc::channel::<(vorkui::SharedString, usize)>();
        let (results, receive) = async_channel::bounded(1);
        std::thread::Builder::new()
            .name("code colors".into())
            .spawn(move || {
                let mut cursor = None;
                for (source, len) in jobs {
                    let Some((tail, Some(next))) =
                        highlight_from(&source[..len], &language, cursor, true)
                    else {
                        break;
                    };
                    if results.try_send((tail, next.lines)).is_err() {
                        break;
                    }
                    cursor = Some(next);
                }
            })
            .ok()?;
        Some(Self {
            send,
            receive,
            lines: 0,
        })
    }

    pub(crate) async fn update(
        &mut self,
        source: vorkui::SharedString,
        len: usize,
    ) -> Option<HighlightedDocument> {
        self.send.send((source, len)).ok()?;
        let (tail, lines) = self.receive.recv().await.ok()?;
        self.lines = lines;
        Some(tail)
    }
}

fn highlight_from(
    source: &str,
    language: &str,
    cursor: Option<Box<HighlightCursor>>,
    growing: bool,
) -> Option<(HighlightedDocument, Option<Box<HighlightCursor>>)> {
    if source.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let (mut highlighter, offset, lines) = match cursor {
        Some(cursor) => (cursor.parser, cursor.offset, cursor.lines),
        None => (highlighter(language), 0, 0),
    };
    let syntax = syntaxes();
    let mut next = None;
    let mut runs: Vec<Run> = Vec::new();
    let mut line_starts = vec![0];
    for line in LinesWithEndings::from(source.get(offset..)?) {
        let owned;
        let line = if line.ends_with('\n') {
            line
        } else {
            if growing {
                let (highlight, parse) = highlighter.state();
                highlighter = HighlightLines::from_state(theme(), highlight.clone(), parse.clone());
                next = Some(Box::new(HighlightCursor {
                    parser: HighlightLines::from_state(theme(), highlight, parse),
                    offset: source.len() - line.len(),
                    lines: lines + line_starts.len() - 1,
                }));
            }
            owned = format!("{line}\n");
            &owned
        };
        let first = runs.len();
        let limit = line.trim_end_matches(['\n', '\r']).len();
        let mut start = 0;
        for (style, text) in highlighter.highlight_line(line, syntax).ok()? {
            let end = (start + text.len()).min(limit);
            if end <= start {
                continue;
            }
            let Color { r, g, b, .. } = style.foreground;
            let color = u32::from_be_bytes([0, r, g, b]);
            if runs.len() > first
                && let Some(last) = runs.last_mut()
                && last.color == color
            {
                last.end = end as u32;
            } else {
                runs.push(Run {
                    end: end as u32,
                    color,
                });
            }
            start = end;
        }
        line_starts.push(runs.len() as u32);
    }
    if growing && next.is_none() {
        next = Some(Box::new(HighlightCursor {
            parser: highlighter,
            offset: source.len(),
            lines: lines + line_starts.len() - 1,
        }));
    }
    Some((HighlightedDocument { runs, line_starts }, next))
}

#[cfg(test)]
#[test]
fn growing_fence_matches_fresh_parsing_across_split_lines() {
    let mut full = String::new();
    let mut doc = None::<HighlightedDocument>;
    let mut cursor = None::<Box<HighlightCursor>>;
    for chunk in [
        "fn a",
        "() {\r\n    /* blue",
        "β\n\n",
        "end */ let s = \"",
        "a\nb\";\n",
        "}",
    ] {
        full.push_str(chunk);
        let lines = cursor.as_ref().map_or(0, |c| c.lines);
        let (tail, next) = highlight_from(&full, "rust", cursor, true).unwrap();
        if let Some(doc) = doc.as_mut() {
            doc.replace_tail(lines, tail);
        } else {
            doc = Some(tail);
        }
        cursor = next;
        let expected = highlight(&full, "rust").unwrap();
        let actual = doc.as_ref().unwrap();
        assert_eq!(actual.line_starts, expected.line_starts);
        for n in 0..actual.line_starts.len() {
            assert!(actual.spans(n).eq(expected.spans(n)));
        }
    }
}
