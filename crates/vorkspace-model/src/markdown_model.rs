//! Native Markdown model for AgentMarkdown's Streamdown elements.
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::{iter::Peekable, sync::Arc};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strikethrough: bool,
    pub link: Option<Arc<str>>,
    pub checkbox: bool,
    pub math: bool,
    pub search: Option<bool>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct InlineRun {
    pub text: String,
    pub style: InlineStyle,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::enum_variant_names)] // Markdown terms: code block and block quote.
pub enum Block {
    Paragraph {
        runs: Vec<InlineRun>,
    },
    Heading {
        level: u8,
        runs: Vec<InlineRun>,
    },
    CodeBlock {
        language: Option<String>,
        code: String,
        /// False for a fence still open at the end of the text, such as one
        /// arriving in a streamed reply.
        closed: bool,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    BlockQuote {
        children: Vec<Block>,
    },
    Table {
        header: Vec<Vec<InlineRun>>,
        rows: Vec<Vec<Vec<InlineRun>>>,
        align: Vec<TableAlign>,
    },
    Rule,
    Math {
        tex: String,
    },
}
#[derive(Clone)]
pub struct TopBlock {
    pub block: Block,
}
#[derive(Clone, Default)]
pub struct BlockTree {
    pub blocks: Vec<Arc<TopBlock>>,
}
#[derive(Default)]
pub struct MarkdownParser {
    source: String,
    tree: BlockTree,
    // Source bytes and top-level blocks retained on the next append.
    settled: Option<(usize, usize)>,
}
impl MarkdownParser {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn set_text(&mut self, text: &str) {
        if self.settled.take().is_some() || self.source != text {
            self.source = text.into();
            self.tree = parse_full(text);
        }
    }
    pub fn tree(&self) -> &BlockTree {
        &self.tree
    }
    /// Retain independent paragraphs. The final answer always goes through
    /// set_text, without display-only Markdown repairs.
    pub fn set_stream(&mut self, text: &str) -> usize {
        self.set_stream_tail(0, text)
    }

    /// The caller owns the unchanged prefix before `offset`. Replacing the
    /// last storage row can still edit already settled text within that row.
    pub fn set_stream_tail(&mut self, offset: usize, text: &str) -> usize {
        let (bytes, blocks) = self
            .settled
            .filter(|&(bytes, _)| bytes <= offset || text.starts_with(&self.source[offset..bytes]))
            .unwrap_or_default();
        let keep = bytes.max(offset);
        self.source.truncate(keep);
        self.source.push_str(&text[keep - offset..]);
        self.tree.blocks.truncate(blocks);
        let tail = &self.source[bytes..];
        let split = independent_prefix(tail);
        if split > 0 {
            self.tree
                .blocks
                .extend(parse_full(&mend_stream(&tail[..split])).blocks);
        }
        self.settled = Some((bytes + split, self.tree.blocks.len()));
        if split < tail.len() {
            self.tree
                .blocks
                .extend(parse_full(&mend_stream(&tail[split..])).blocks);
        }
        blocks
    }

    pub fn settled_blocks(&self) -> usize {
        self.settled.map_or(0, |(_, count)| count)
    }
}

// A blank line closes plain prose and ATX headings. Stop before indentation,
// list markers, fences, HTML, math and reference links. A later definition
// can change an earlier reference anywhere in the document.
fn independent_prefix(text: &str) -> usize {
    let mut end = 0;
    let mut split = 0;
    for line in text.split_inclusive('\n') {
        end += line.len();
        if line == "\n" || line == "\r\n" {
            split = end;
        } else if !line.starts_with(|c: char| c.is_alphabetic() || c == '#')
            || line.contains(['[', '<', '$'])
        {
            break;
        }
    }
    split
}

// Repair unfinished prose blocks while streaming, leaving literal
// fences untouched. Repairs affect only the display tree, never stored text.
fn mend_stream(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 32);
    let mut prose = String::new();
    let mut fence = None;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_start_matches(' ');
        let indent = line.len() - trimmed.len();
        let marker = trimmed.as_bytes().first().copied().unwrap_or(0);
        let width = trimmed.bytes().take_while(|b| *b == marker).count();
        let is_fence = indent <= 3 && matches!(marker, b'`' | b'~') && width >= 3;
        if let Some((opened, count)) = fence {
            out.push_str(line);
            if is_fence && marker == opened && width >= count && trimmed[width..].trim().is_empty()
            {
                fence = None;
            }
        } else if is_fence {
            out.push_str(&mend_prose(&prose));
            prose.clear();
            out.push_str(line);
            fence = Some((marker, width));
        } else {
            prose.push_str(line);
            if line.trim().is_empty() {
                out.push_str(&mend_prose(&prose));
                prose.clear();
            }
        }
    }
    out.push_str(&mend_prose(&prose));
    out
}
fn mend_prose(source: &str) -> String {
    let mut text = source.to_owned();
    let mut stack: Vec<String> = Vec::new();
    let mut brackets = Vec::new();
    let mut code = None;
    let mut at = 0;
    let mut line_checked = 0;
    let mut line_blank = true;
    while at < text.len() {
        let byte = text.as_bytes()[at];
        if byte == b'\\' {
            at += 1;
            if at < text.len() {
                at += text[at..].chars().next().unwrap().len_utf8();
            }
            continue;
        }
        if byte == b'`' {
            let n = text[at..].bytes().take_while(|b| *b == b'`').count();
            match code {
                Some(width) if width == n => code = None,
                None => code = Some(n),
                _ => {}
            }
            at += n;
            continue;
        }
        if code.is_some() {
            at += text[at..].chars().next().unwrap().len_utf8();
            continue;
        }
        if byte == b'<'
            && !text[at..].contains('>')
            && text[at + 1..]
                .trim_start_matches('/')
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
        {
            text.truncate(at);
            break;
        }
        if byte == b'[' {
            brackets.push(at);
        }
        if byte == b']'
            && let Some(open) = brackets.pop()
            && text.as_bytes().get(at + 1) == Some(&b'(')
        {
            let mut depth = 1;
            let mut end = at + 2;
            while end < text.len() {
                match text.as_bytes()[end] {
                    b'\\' => {
                        end = (end + 2).min(text.len());
                        continue;
                    }
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                end += 1;
            }
            if depth != 0 {
                if open > 0 && text.as_bytes()[open - 1] == b'!' {
                    text.truncate(open - 1);
                } else {
                    text.truncate(at + 2);
                    text.push_str("streamdown:incomplete-link)");
                }
                break;
            }
            at = end + 1;
            continue;
        }
        if matches!(byte, b'*' | b'_' | b'~') {
            let n = text[at..].bytes().take_while(|b| *b == byte).count();
            let previous = text[..at].chars().next_back();
            let next = text[at + n..].chars().next();
            // Scan each prefix byte only once, including text skipped by
            // escapes, code and links. Rescanning the line at every delimiter
            // makes long lines of identifiers quadratic during live repair.
            for ch in text[line_checked..at].chars() {
                line_blank = if ch == '\n' {
                    true
                } else {
                    line_blank && ch.is_whitespace()
                };
            }
            line_checked = at;
            let rule = n >= 3
                && line_blank
                && text[at..]
                    .split('\n')
                    .next()
                    .unwrap_or("")
                    .chars()
                    .all(|c| c == byte as char || c.is_whitespace());
            let list = line_blank && n == 1 && byte == b'*' && next.is_none_or(char::is_whitespace);
            let intraword = byte == b'_'
                && previous.is_some_and(char::is_alphanumeric)
                && next.is_some_and(char::is_alphanumeric);
            if !rule && !list && !intraword && (byte != b'~' || n == 2) && n <= 3 {
                let delimiter = text[at..at + n].to_owned();
                if previous.is_some_and(|c| !c.is_whitespace()) && stack.last() == Some(&delimiter)
                {
                    stack.pop();
                } else if next.is_some_and(|c| !c.is_whitespace()) {
                    stack.push(delimiter);
                }
            }
            at += n;
        } else {
            at += text[at..].chars().next().unwrap().len_utf8();
        }
    }
    if code.is_none()
        && let Some(open) = brackets.last().copied()
    {
        if open > 0 && text.as_bytes()[open - 1] == b'!' {
            text.truncate(open - 1);
        } else if !text[open + 1..].trim().is_empty() {
            text.push_str("](streamdown:incomplete-link)");
        }
    }
    let whitespace = text.len() - text.trim_end().len();
    let tail = text.split_off(text.len() - whitespace);
    if let Some(width) = code {
        text.push_str(&"`".repeat(width));
    }
    for delimiter in stack.into_iter().rev() {
        text.push_str(&delimiter);
    }
    text.push_str(&tail);
    let last = text.trim_end().rsplit('\n').next().unwrap_or("");
    if matches!(last.trim(), "-" | "--" | "=" | "==") && text.trim_end().contains('\n') {
        let at = text.trim_end().len();
        text.insert(at, '\u{200b}');
    }
    text
}
type Events<'a> = Peekable<pulldown_cmark::OffsetIter<'a>>;

pub fn parse_full(text: &str) -> BlockTree {
    let mut events = Parser::new_ext(
        text,
        Options::ENABLE_TABLES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_MATH,
    )
    .into_offset_iter()
    .peekable();
    BlockTree {
        blocks: blocks(&mut events, text.trim_end(), None, 0)
            .into_iter()
            .map(|block| Arc::new(TopBlock { block }))
            .collect(),
    }
}

/// At the end of a stream the parser emits an end event even for an open
/// fence. A real closing line falls outside the range of the code itself.
/// Shorter, mismatched or indented markers are included in the code.
fn fence_complete(source: &str, range: std::ops::Range<usize>, content_end: usize) -> bool {
    range.end < source.len()
        || (content_end < source.len()
            && (source.ends_with("```") || source.ends_with("~~~"))
            && source[range.start..].contains(['\r', '\n']))
}

fn blocks(
    events: &mut Events<'_>,
    source: &str,
    until: Option<TagEnd>,
    depth: usize,
) -> Vec<Block> {
    let mut out = Vec::new();
    while let Some((event, range)) = events.next() {
        match event {
            Event::End(end) if until == Some(end) => break,
            Event::Start(
                tag @ (Tag::Strong | Tag::Emphasis | Tag::Strikethrough | Tag::Link { .. }),
            ) => {
                let mut runs = vec![];
                inline_span(events, tag, &mut runs);
                if let Some(Block::Paragraph { runs: previous }) = out.last_mut() {
                    previous.extend(runs);
                } else {
                    out.push(Block::Paragraph { runs });
                }
            }
            Event::Start(tag) if depth < 32 => match tag {
                Tag::Paragraph => out.push(Block::Paragraph {
                    runs: inlines(events, TagEnd::Paragraph),
                }),
                Tag::Heading { level, .. } => {
                    let number = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    out.push(Block::Heading {
                        level: number,
                        runs: inlines(events, TagEnd::Heading(level)),
                    });
                }
                Tag::CodeBlock(kind) => {
                    let mut code = String::new();
                    let mut content_end = range.start;
                    for (event, span) in events.by_ref() {
                        match event {
                            Event::End(TagEnd::CodeBlock) => break,
                            Event::Text(text) => {
                                code.push_str(&text);
                                content_end = span.end;
                            }
                            _ => {}
                        }
                    }
                    let (language, closed) = match kind {
                        CodeBlockKind::Fenced(info) => (
                            (!info.is_empty()).then(|| info.into_string()),
                            fence_complete(source, range, content_end),
                        ),
                        CodeBlockKind::Indented => (None, true),
                    };
                    out.push(Block::CodeBlock {
                        language,
                        code,
                        closed,
                    });
                }
                Tag::BlockQuote(kind) => out.push(Block::BlockQuote {
                    children: blocks(events, source, Some(TagEnd::BlockQuote(kind)), depth + 1),
                }),
                Tag::List(start) => {
                    let mut items = Vec::new();
                    while let Some((event, _)) = events.next() {
                        match event {
                            Event::End(TagEnd::List(_)) => break,
                            Event::Start(Tag::Item) => {
                                items.push(blocks(events, source, Some(TagEnd::Item), depth + 1))
                            }
                            _ => {}
                        }
                    }
                    out.push(Block::List {
                        ordered_start: start,
                        items,
                    });
                }
                Tag::Table(alignment) => {
                    let align = alignment
                        .into_iter()
                        .map(|a| match a {
                            Alignment::Center => TableAlign::Center,
                            Alignment::Right => TableAlign::Right,
                            _ => TableAlign::Left,
                        })
                        .collect();
                    let mut rows = Vec::new();
                    let mut row = Vec::new();
                    let mut header = Vec::new();
                    let mut head = false;
                    while let Some((event, _)) = events.next() {
                        match event {
                            Event::End(TagEnd::Table) => break,
                            Event::Start(Tag::TableHead) => head = true,
                            Event::Start(Tag::TableCell) => {
                                row.push(inlines(events, TagEnd::TableCell))
                            }
                            Event::End(TagEnd::TableHead) => {
                                header = std::mem::take(&mut row);
                                head = false;
                            }
                            Event::End(TagEnd::TableRow) if !head => {
                                rows.push(std::mem::take(&mut row))
                            }
                            _ => {}
                        }
                    }
                    out.push(Block::Table {
                        header,
                        rows,
                        align,
                    });
                }
                _ => {}
            },
            Event::Rule => out.push(Block::Rule),
            Event::DisplayMath(tex) => out.push(Block::Math {
                tex: tex.into_string(),
            }),
            // Tight list items have no paragraph event around their inline runs.
            event @ (Event::Text(_)
            | Event::Code(_)
            | Event::TaskListMarker(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::InlineMath(_)) => {
                let mut runs = vec![];
                append_run(&mut runs, event, InlineStyle::default());
                while let Some((next, _)) = events.peek() {
                    if matches!(
                        next,
                        Event::Start(
                            Tag::List(_) | Tag::BlockQuote(_) | Tag::CodeBlock(_) | Tag::Paragraph
                        ) | Event::End(TagEnd::Item)
                    ) {
                        break;
                    }
                    if matches!(next, Event::End(_)) {
                        break;
                    }
                    let (next, _) = events.next().unwrap();
                    match next {
                        Event::Start(tag) => inline_span(events, tag, &mut runs),
                        event => append_run(&mut runs, event, InlineStyle::default()),
                    }
                }
                if let Some(Block::Paragraph { runs: previous }) = out.last_mut() {
                    previous.extend(runs);
                } else {
                    out.push(Block::Paragraph { runs });
                }
            }
            _ => {}
        }
    }
    out
}
fn inlines(events: &mut Events<'_>, end: TagEnd) -> Vec<InlineRun> {
    let mut out = Vec::new();
    while let Some((event, _)) = events.next() {
        match event {
            Event::End(tag) if tag == end => break,
            Event::Start(tag) => inline_span(events, tag, &mut out),
            event => append_run(&mut out, event, InlineStyle::default()),
        }
    }
    out
}
impl InlineStyle {
    fn enter(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Strong => self.bold = true,
            Tag::Emphasis => self.italic = true,
            Tag::Strikethrough => self.strikethrough = true,
            Tag::Link { dest_url, .. } if dest_url.as_ref() != "streamdown:incomplete-link" => {
                self.link = Some(Arc::from(dest_url.as_ref()));
            }
            _ => {}
        }
    }
}

// A single line of emphasis markers can nest thousands of times. Keep
// ancestors on the heap and share link targets across nested styles.
fn inline_span(events: &mut Events<'_>, tag: Tag<'_>, out: &mut Vec<InlineRun>) {
    let mut parents = Vec::new();
    let mut end = tag.to_end();
    let mut style = InlineStyle::default();
    style.enter(tag);
    for (event, _) in events.by_ref() {
        match event {
            Event::End(tag) if tag == end => {
                let Some(parent) = parents.pop() else { break };
                (end, style) = parent;
            }
            Event::Start(tag) => {
                parents.push((end, style.clone()));
                end = tag.to_end();
                style.enter(tag);
            }
            event => append_run(out, event, style.clone()),
        }
    }
}

fn append_run(out: &mut Vec<InlineRun>, event: Event<'_>, mut style: InlineStyle) {
    let text = match event {
        Event::Text(text) => text,
        Event::Code(text) => {
            style.code = true;
            text
        }
        Event::SoftBreak => " ".into(),
        Event::HardBreak => "\n".into(),
        Event::TaskListMarker(checked) => {
            // Keep one text representation for display, search and selection.
            style.checkbox = true;
            if checked {
                "☑ ".into()
            } else {
                "☐ ".into()
            }
        }
        Event::InlineMath(text) => {
            style.math = true;
            text
        }
        _ => return,
    };
    // Markdown punctuation can split one word into many parser events.
    // Coalesce prose before allocating text and laying out a run per event.
    // Code chips, math and checkboxes keep their own boundaries.
    if !style.code
        && !style.math
        && !style.checkbox
        && let Some(last) = out.last_mut()
        && last.style == style
    {
        last.text.push_str(&text);
    } else {
        out.push(InlineRun {
            text: text.into_string(),
            style,
        });
    }
}

#[cfg(test)]
mod repair_tests {
    use super::*;

    #[test]
    fn deep_emphasis_restores_the_surrounding_link_and_plain_text() {
        let stars = "*".repeat(16384);
        let tree = parse_full(&format!("[{stars}deep{stars} here](file.rs) after"));
        let Block::Paragraph { runs } = &tree.blocks[0].block else {
            panic!()
        };
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "deep");
        assert!(runs[0].style.bold);
        assert!(!runs[1].style.bold);
        assert_eq!(runs[1].style.link.as_deref(), Some("file.rs"));
        assert_eq!(runs[2].style, InlineStyle::default());
    }

    #[test]
    fn punctuation_and_breaks_do_not_fragment_plain_prose() {
        let tree = parse_full("log[0][n] &amp; **a[b]**\nline  \nend");
        let Block::Paragraph { runs } = &tree.blocks[0].block else {
            panic!()
        };
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].text, "log[0][n] & ");
        assert_eq!(runs[1].text, "a[b]");
        assert!(runs[1].style.bold);
        assert_eq!(runs[2].text, " line\nend");
        assert_eq!(runs[2].style, InlineStyle::default());
    }

    #[test]
    fn incremental_prose_matches_whole_stream_across_character_boundaries_and_replacements() {
        let mut parser = MarkdownParser::new();
        let mut reused = 0;
        for input in [
            "Hello **world**.\n\n# Plots\n\nTrees 🌲\n\nThree stems\n\n",
            "Hello **world**.\n\n# Plots\n\n* West\n\n* East\n\n~~~rs\nfn f() {}\n~~~",
            "Heading\n===\n\n> quoted\n\n- [x] Ready\n\n$$x^2$$",
            "Words [reference].\n\nMore.\n\n[reference]: https://example.org",
            "Line\r\n\r\nText\r\n\r\nA|B\n-| -\n1|2\n\nLast **bold",
        ] {
            for end in input.char_indices().map(|(at, _)| at).chain([input.len()]) {
                let text = &input[..end];
                reused += parser.set_stream(text);
                let reference = parse_full(&mend_stream(text));
                assert!(
                    parser
                        .tree()
                        .blocks
                        .iter()
                        .map(|b| &b.block)
                        .eq(reference.blocks.iter().map(|b| &b.block)),
                    "{text:?}"
                );
            }
        }
        assert!(reused > 0);
        parser.set_text("Last **bold");
        assert_eq!(
            parser.tree().blocks[0].block,
            parse_full("Last **bold").blocks[0].block
        );
    }

    #[test]
    fn line_context_survives_escaped_newlines_code_links_and_unicode_whitespace() {
        for (source, expected) in [
            ("identifier_name *tail", "identifier_name *tail*"),
            ("prefix\n\t* item\n**tail", "prefix\n\t* item\n**tail**"),
            ("prefix\\\n* item", "prefix\\\n* item"),
            ("`code\n_` **tail", "`code\n_` **tail**"),
            (
                "[label](path\nvalue_name) *tail",
                "[label](path\nvalue_name) *tail*",
            ),
            (" \u{2003}___\n**tail", " \u{2003}___\n**tail**"),
            ("prefix\u{2028}***", "prefix\u{2028}***"),
            (" \t*** \n* item", " \t*** \n* item"),
        ] {
            assert_eq!(mend_prose(source), expected, "source={source:?}");
        }
    }

    #[test]
    fn long_identifier_lines_keep_literal_underscores_and_streaming_repairs() {
        let line = "synthetic_value_name ".repeat(25_000);
        assert_eq!(mend_prose(&line), line);
        let unfinished = format!("{line}**tail");
        assert_eq!(mend_prose(&unfinished), format!("{unfinished}**"));
        let fenced = format!("```text\n{unfinished}\n```\n");
        assert_eq!(mend_stream(&fenced), fenced);
    }

    #[test]
    #[ignore = "explicit live Markdown repair CPU scaling measurement"]
    fn repair_scaling() {
        for bytes in [16_384, 65_536, 262_144, 524_288] {
            let source = "synthetic_value_name ".repeat(bytes / 21);
            for sample in 0..3 {
                let start = std::time::Instant::now();
                let repaired = mend_prose(std::hint::black_box(&source));
                let elapsed = start.elapsed();
                assert_eq!(repaired, source);
                eprintln!(
                    "repair bytes={} sample={sample} elapsed_us={}",
                    source.len(),
                    elapsed.as_micros()
                );
            }
        }
    }
}
