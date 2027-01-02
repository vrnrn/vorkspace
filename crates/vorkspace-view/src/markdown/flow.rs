//! One paragraph that mixes prose with inline chips.
//!
//! Prose is shaped per run of text and broken here, so a paragraph costs one
//! box per visible line and chip rather than one per word. Measuring only
//! shapes; the boxes are built when the paragraph is placed.
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};
use unicode_segmentation::UnicodeSegmentation;
use vorkui::{
    AnyElement, App, AvailableSpace, Bounds, Display, Element, HighlightStyle, LayoutId, Pixels,
    ShapedLine, SharedString, Size, Style, StyledText, Window, WindowTextSystem, point, px, size,
};

/// Every line of prose and every chip is this tall.
pub(super) const LINE: f32 = 24.;
const CHIP_PADDING: f32 = 12.;
const CHIP_ICON: f32 = 18.;

pub(super) type Build = Box<dyn Fn(Range<usize>) -> AnyElement>;

pub(super) enum Piece {
    /// Prose that may break between words. It holds no line breaks.
    Text {
        text: SharedString,
        size: Pixels,
        highlights: Rc<Vec<(Range<usize>, HighlightStyle)>>,
        build: Build,
    },
    /// Inline code, kept whole unless it is wider than the paragraph.
    Chip {
        text: SharedString,
        size: Pixels,
        icon: bool,
        build: Build,
    },
    Break,
}

enum Shaped {
    Text(Prose),
    Chip { line: ShapedLine, extra: Pixels },
    Break,
}

struct Prose {
    line: ShapedLine,
    logical_widths: Option<Vec<Pixels>>,
}

impl Shaped {
    fn prose(line: ShapedLine) -> Self {
        let logical_widths = Prose::logical_widths(&line);
        Self::Text(Prose {
            line,
            logical_widths,
        })
    }
}

impl Prose {
    /// Core Text lays glyphs out in visual order. For Hebrew, Arabic or mixed
    /// runs, subtracting two caret positions does not measure the intervening
    /// text. Accumulate glyph advances in source order only for reordered lines.
    fn logical_widths(line: &ShapedLine) -> Option<Vec<Pixels>> {
        let glyphs = || line.runs().iter().flat_map(|run| &run.glyphs);
        if line.text.is_ascii() || glyphs().is_sorted_by_key(|g| g.index) {
            return None;
        }
        let mut widths = vec![px(0.); line.text.len() + 1];
        let width = line.width();
        let mut visual = glyphs().peekable();
        // Core Text may put the trailing space of an RTL line left of zero.
        // Include it in the visual span so its advance stays with the space.
        let origin = visual.peek().map_or(px(0.), |g| g.position.x.min(px(0.)));
        let mut left = px(0.);
        while let Some(glyph) = visual.next() {
            let right = visual.peek().map_or(width, |next| {
                (next.position.x - origin).max(left).min(width)
            });
            if let Some(slot) = widths.get_mut(glyph.index + 1) {
                *slot += right - left;
            }
            left = right;
        }
        let mut total = px(0.);
        for value in &mut widths {
            total += *value;
            *value = total;
        }
        Some(widths)
    }

    fn advance(&self, byte: usize) -> Pixels {
        self.logical_widths
            .as_ref()
            .map_or_else(|| self.line.x_for_index(byte), |widths| widths[byte])
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Placed {
    piece: usize,
    bytes: Range<usize>,
    x: Pixels,
    top: Pixels,
    height: Pixels,
    /// A chip wider than the paragraph wraps inside its own box.
    width: Option<Pixels>,
}

#[derive(Default)]
struct Lines {
    limit: Option<Pixels>,
    size: Size<Pixels>,
    placed: Vec<Placed>,
}

pub(super) struct Flow {
    pieces: Vec<Piece>,
    lines: Rc<RefCell<Option<Lines>>>,
    shaped: Rc<Vec<Shaped>>,
    children: Vec<AnyElement>,
}

impl Flow {
    pub(super) fn new(pieces: Vec<Piece>) -> Self {
        Self {
            pieces,
            lines: Rc::default(),
            shaped: Rc::default(),
            children: Vec::new(),
        }
    }
}

/// Ends of the words in `text`: where each stops, and where the next begins.
fn words(text: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let start = Cell::new(0);
    std::iter::from_fn(move || {
        let from = start.get();
        if from == text.len() {
            return None;
        }
        let mut end = from;
        let mut spaced = false;
        let mut opens = false;
        for (ix, ch) in text[from..].char_indices() {
            let at = from + ix;
            let space = ch.is_whitespace();
            // The same places an ordinary paragraph may break.
            if at > from && !space && (spaced || opens || ch >= '\u{2e80}') {
                start.set(at);
                return Some((end, at));
            }
            if !space {
                end = at + ch.len_utf8();
            }
            spaced = space;
            opens = matches!(ch, '-' | '/' | '\u{2010}');
        }
        start.set(text.len());
        Some((end, text.len()))
    })
}

fn flow(system: &WindowTextSystem, shaped: &[Shaped], limit: Option<Pixels>) -> Lines {
    // Nothing useful fits below one line's height, and measuring for a
    // minimum width must not break every letter.
    let max = limit.map_or(px(f32::MAX), |limit| limit.max(px(LINE)));
    let line = px(LINE);
    let mut placed = Vec::new();
    let (mut x, mut top, mut widest) = (px(0.), px(0.), px(0.));
    let mut ended = false;
    for (piece, item) in shaped.iter().enumerate() {
        match item {
            Shaped::Break => {
                top += line;
                x = px(0.);
                ended = true;
                continue;
            }
            Shaped::Chip { line: text, extra } => {
                let natural = text.width().ceil() + *extra;
                // Punctuation right after a chip stays with it.
                let tail = match shaped.get(piece + 1) {
                    Some(Shaped::Text(next)) => words(&next.line.text)
                        .next()
                        .filter(|_| !next.line.text.starts_with(char::is_whitespace))
                        .map_or(px(0.), |(end, _)| next.advance(end)),
                    _ => px(0.),
                };
                let keep = if natural + tail <= max {
                    natural + tail
                } else {
                    natural.min(max)
                };
                if x > px(0.) && x + keep > max {
                    top += line;
                    x = px(0.);
                }
                let (width, height) = if natural > max {
                    (Some(max), line * text.rows_within(max - *extra) as f32)
                } else {
                    (None, line)
                };
                placed.push(Placed {
                    piece,
                    bytes: 0..text.text.len(),
                    x,
                    top,
                    height,
                    width,
                });
                x += natural.min(max);
                widest = widest.max(x);
                if height > line {
                    // Whatever follows starts below the wrapped chip.
                    top += height - line;
                    x = max;
                }
            }
            Shaped::Text(text) => {
                let source = text.line.text.as_str();
                let at = |byte| text.advance(byte);
                // A split Arabic word is shaped again when its child is built.
                // Check only fragments that might fit, never the entire remaining
                // suffix of a long word on every line.
                let span = |from: usize, to: usize| {
                    let width = at(to) - at(from);
                    if text.logical_widths.is_some()
                        && width <= max
                        && ((from > 0 && !source[..from].ends_with(char::is_whitespace))
                            || (to < source.len()
                                && !source[to..].starts_with(char::is_whitespace)))
                    {
                        system.fragment_width(&text.line, from..to)
                    } else {
                        width
                    }
                };
                let mut start = 0;
                let mut word = 0;
                let mut push = |bytes: Range<usize>, x: Pixels, top: Pixels| {
                    let kept = source[bytes.clone()].trim_end().len();
                    if kept > 0 {
                        let end = if bytes.end == source.len() {
                            bytes.end
                        } else {
                            bytes.start + kept
                        };
                        widest = widest.max(x + span(bytes.start, bytes.start + kept));
                        placed.push(Placed {
                            piece,
                            bytes: bytes.start..end,
                            x,
                            top,
                            height: line,
                            width: None,
                        });
                    }
                };
                for (end, next) in words(source) {
                    if x == px(0.) && start == word {
                        // A space never starts a line.
                        let skipped = source[word..end.max(word)]
                            .find(|ch: char| !ch.is_whitespace())
                            .unwrap_or(end.max(word) - word);
                        start = word + skipped;
                    }
                    if end > start && (word > start || x > px(0.)) && x + span(start, end) > max {
                        push(start..word, x, top);
                        top += line;
                        x = px(0.);
                        let skipped = source[word..end]
                            .find(|ch: char| !ch.is_whitespace())
                            .unwrap_or(0);
                        start = word + skipped;
                    }
                    // Keep combining marks with their base, even at a forced break.
                    while end > start && x + span(start, end) > max {
                        let mut cut = start;
                        for (ix, cluster) in source[start..end].grapheme_indices(true) {
                            let after = start + ix + cluster.len();
                            if cut > start && at(after) - at(start) > max {
                                break;
                            }
                            cut = after;
                        }
                        while text.logical_widths.is_some() && span(start, cut) > max {
                            let Some((offset, _)) =
                                source[start..cut].grapheme_indices(true).next_back()
                            else {
                                break;
                            };
                            if offset == 0 {
                                break;
                            }
                            cut = start + offset;
                        }
                        if cut >= end {
                            break;
                        }
                        push(start..cut, x, top);
                        top += line;
                        x = px(0.);
                        start = cut;
                    }
                    word = next;
                }
                if start < source.len() {
                    push(start..source.len(), x, top);
                    if x > px(0.) || !source[start..].trim().is_empty() {
                        x += span(start, source.len());
                    }
                }
            }
        }
        ended = false;
    }
    let height = if placed.is_empty() || ended {
        top
    } else {
        top + line
    };
    Lines {
        limit,
        size: size(widest.ceil(), height),
        placed,
    }
}

impl Element for Flow {
    type Layout = ();
    type Geometry = ();

    fn request_layout(&mut self, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let mut style = window.text_style();
        let shaped: Rc<Vec<_>> = Rc::new(
            self.pieces
                .iter()
                .map(|piece| match piece {
                    Piece::Text {
                        text,
                        size,
                        highlights,
                        ..
                    } => {
                        style.font_size = (*size).into();
                        let text = StyledText::new(text.clone())
                            .with_highlights(highlights.iter().cloned());
                        Shaped::prose(text.shape(&style, window))
                    }
                    Piece::Chip {
                        text, size, icon, ..
                    } => {
                        let mut style = style.clone();
                        style.font_size = (*size).into();
                        style.font_family = vorkspace_ui::fonts::MONO.into();
                        Shaped::Chip {
                            line: StyledText::new(text.clone()).shape(&style, window),
                            extra: px(CHIP_PADDING + if *icon { CHIP_ICON } else { 0. }),
                        }
                    }
                    Piece::Break => Shaped::Break,
                })
                .collect(),
        );
        self.shaped = shaped.clone();
        let lines = self.lines.clone();
        let style = Style {
            display: Display::Block,
            ..Default::default()
        };
        let system = window.text_system().clone();
        let id = window.measure_content(style, move |limit| {
            let mut lines = lines.borrow_mut();
            if let Some(lines) = lines.as_ref().filter(|lines| lines.limit == limit) {
                return lines.size;
            }
            lines.insert(flow(&system, &shaped, limit)).size
        });
        (id, ())
    }

    fn prepaint(&mut self, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        // Bounds snap to device pixels. Keep the measured breaks when the width
        // only moved by that much, so a line that fit never wraps.
        let device = px(1. / window.scale_factor());
        let mut lines = self.lines.borrow_mut();
        let near = |width: Pixels| (width - bounds.size.width).abs() <= device;
        if !lines
            .as_ref()
            .is_some_and(|lines| near(lines.size.width) || lines.limit.is_some_and(near))
        {
            *lines = Some(flow(
                window.text_system(),
                &self.shaped,
                Some(bounds.size.width),
            ));
        }
        self.children.clear();
        for placed in &lines.as_ref().unwrap().placed {
            let top = bounds.top() + placed.top;
            let build = match &self.pieces[placed.piece] {
                Piece::Text { build, .. } | Piece::Chip { build, .. } => build,
                Piece::Break => continue,
            };
            let mut child = build(placed.bytes.clone());
            let width = placed
                .width
                .map_or(AvailableSpace::MaxContent, AvailableSpace::Definite);
            child.layout_as_root(size(width, AvailableSpace::MinContent), window, cx);
            child.prepaint_at(point(bounds.left() + placed.x, top), window, cx);
            self.children.push(child);
        }
    }

    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in &mut self.children {
            child.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vorkui::{Context, IntoElement, Render, TestAppContext, div};

    type Check = Box<dyn FnOnce(&Window)>;
    type Shape<'a> = &'a dyn Fn(&str) -> ShapedLine;
    struct Shaper(Option<Check>);
    impl Render for Shaper {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            if let Some(check) = self.0.take() {
                check(window);
            }
            div()
        }
    }

    fn with_shapes(check: impl Fn(Shape, &WindowTextSystem) + 'static) {
        let cx = &mut TestAppContext::new();
        cx.add_window_view(move |_, _| {
            Shaper(Some(Box::new(move |window| {
                let style = window.text_style();
                check(
                    &|text| StyledText::new(text.to_owned()).shape(&style, window),
                    window.text_system(),
                );
            })))
        });
        cx.run_until_parked();
    }

    fn chip(line: ShapedLine) -> Shaped {
        Shaped::Chip {
            line,
            extra: px(CHIP_PADDING),
        }
    }

    /// The words of each line, chips in brackets.
    fn lines(system: &WindowTextSystem, shaped: &[Shaped], limit: Pixels) -> Vec<String> {
        let flowed = flow(system, shaped, Some(limit));
        let mut out: Vec<(Pixels, String)> = Vec::new();
        for placed in &flowed.placed {
            if out.last().is_none_or(|(top, _)| *top != placed.top) {
                out.push((placed.top, String::new()));
            }
            let line = &mut out.last_mut().unwrap().1;
            match &shaped[placed.piece] {
                Shaped::Text(text) => line.push_str(&text.line.text[placed.bytes.clone()]),
                Shaped::Chip { line: chip, .. } => line.push_str(&format!("[{}]", chip.text)),
                Shaped::Break => unreachable!(),
            }
        }
        out.into_iter().map(|(_, line)| line).collect()
    }

    #[test]
    fn prose_breaks_between_words_and_never_starts_a_line_with_a_space() {
        with_shapes(|shape, system| {
            let text = "one two three four five six seven";
            let shaped = [Shaped::prose(shape(text))];
            let limit = shape("one two three").width() + px(1.);
            let broken = lines(system, &shaped, limit);
            assert!(broken.len() > 1);
            assert_eq!(broken.join(" "), text);
            assert!(flow(system, &shaped, Some(limit)).size.width <= limit.ceil());
            // Without a limit it is one line, as wide as the text.
            let open = flow(system, &shaped, None);
            assert_eq!(open.placed.len(), 1);
            assert_eq!(open.size, size(shape(text).width().ceil(), px(LINE)));
        });
    }

    #[test]
    fn right_to_left_prose_wraps_and_leaves_room_for_adjacent_code() {
        with_shapes(|shape, system| {
            for word in ["שלום", "مرحبا", "read שלום"] {
                let width = shape(word).width();
                let shaped = [Shaped::prose(shape(word)), chip(shape("x"))];
                let open = flow(system, &shaped, None);
                assert_eq!(open.placed.len(), 2);
                assert_eq!(open.placed[1].top, px(0.));
                assert!(
                    (open.placed[1].x - width).abs() < px(0.1),
                    "{word} {width:?} {:?}",
                    open.placed
                );
                let narrow = flow(system, &shaped, Some(width + px(1.)));
                assert_eq!(narrow.placed[1].top, px(LINE));
            }
            let prose = "אבג דהו זחט ";
            let shaped = [Shaped::prose(shape(prose))];
            let limit = shape("אבג")
                .width()
                .max(shape("דהו").width())
                .max(shape("זחט").width())
                .max(px(LINE))
                + px(2.);
            let broken = lines(system, &shaped, limit);
            assert_eq!(
                broken.iter().map(|s| s.trim()).collect::<Vec<_>>(),
                ["אבג", "דהו", "זחט"]
            );
            assert!(flow(system, &shaped, Some(limit)).size.width <= limit.ceil());
        });
    }

    #[test]
    fn wrapped_arabic_fragments_fit_after_reshaping_and_stay_clear_of_code() {
        with_shapes(|shape, system| {
            for (word, limit) in [
                ("باستخدام", px(24.)),
                ("مُسْتَخْدِمُونَ", px(32.)),
                ("وباستخدامالمكتباتالعربيةللمشروعات", px(90.)),
            ] {
                let shaped = [
                    chip(shape("x")),
                    Shaped::prose(shape(word)),
                    chip(shape("y")),
                ];
                let flowed = flow(system, &shaped, Some(limit));
                let mut joined = String::new();
                for (i, part) in flowed
                    .placed
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.piece == 1)
                {
                    let text = &word[part.bytes.clone()];
                    assert!(
                        word.grapheme_indices(true)
                            .any(|(i, _)| i == part.bytes.start)
                    );
                    joined.push_str(text);
                    let right = part.x + shape(text).width();
                    assert!(
                        right <= limit,
                        "{text:?} reaches {right:?}, beyond {limit:?}"
                    );
                    if let Some(next) = flowed.placed.get(i + 1).filter(|p| p.top == part.top) {
                        assert!(right <= next.x, "{text:?} overlaps the next chip");
                    }
                }
                assert_eq!(joined, word);
            }
        });
    }

    #[test]
    fn punctuation_after_a_chip_moves_to_the_next_line_with_it() {
        with_shapes(|shape, system| {
            let shaped = [
                Shaped::prose(shape("Read the ")),
                chip(shape("store")),
                Shaped::prose(shape(", then stop")),
            ];
            let through_chip = shape("Read the ").width()
                + shape("store").width().ceil()
                + px(CHIP_PADDING)
                + px(0.5);
            let broken = lines(system, &shaped, through_chip);
            assert_eq!(broken[0], "Read the ");
            assert!(broken[1].starts_with("[store],"), "{broken:?}");
        });
    }

    #[test]
    fn a_word_or_chip_wider_than_the_line_still_fits() {
        with_shapes(|shape, system| {
            let long = "abcdefghijklmnopqrstuvwxyz";
            let limit = shape("abcdefgh").width();
            let shaped = [Shaped::prose(shape(long))];
            assert_eq!(lines(system, &shaped, limit).concat(), long);
            assert!(flow(system, &shaped, Some(limit)).size.width <= limit.ceil());

            let shaped = [chip(shape(long)), Shaped::prose(shape(" after"))];
            let flowed = flow(system, &shaped, Some(limit + px(CHIP_PADDING)));
            assert!(flowed.placed[0].height > px(LINE));
            assert_eq!(flowed.placed[1].top, flowed.placed[0].height);
            assert_eq!(flowed.size.height, flowed.placed[0].height + px(LINE));
        });
    }

    #[test]
    fn a_written_line_break_starts_a_line() {
        with_shapes(|shape, system| {
            let shaped = [
                Shaped::prose(shape("first ")),
                Shaped::Break,
                chip(shape("second")),
                Shaped::Break,
            ];
            assert_eq!(lines(system, &shaped, px(500.)), ["first ", "[second]"]);
            assert_eq!(flow(system, &shaped, None).size.height, px(LINE * 2.));
        });
    }
}
