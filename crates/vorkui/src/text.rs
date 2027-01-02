//! Shaping, line breaks, hit testing and selection use one set of glyph
//! positions. Changing ink or moving a line leaves its shaping intact.
use crate::*;
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WrapBoundary {
    pub run_ix: usize,
    pub glyph_ix: usize,
}

#[derive(Clone, Debug)]
pub struct WrappedLine {
    pub text: SharedString,
    pub unwrapped_layout: Arc<LineLayout>,
    pub wrap_boundaries: Vec<WrapBoundary>,
    pub(crate) spans: Arc<[TextRun]>,
    pub(crate) rows: Vec<Row>,
}
pub type ShapedLine = WrappedLine;
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub bytes: Range<usize>,
    pub x: Pixels,
    pub width: Pixels,
}
impl TextAlign {
    pub(crate) fn offset(self, extra: Pixels) -> Pixels {
        match self {
            Self::Left => px(0.),
            Self::Center => extra / 2.,
            Self::Right => extra,
        }
    }
}

#[derive(Hash, PartialEq, Eq, Clone)]
struct ShapeKey {
    source: SharedString,
    size: u32,
    faces: Vec<FontRun>,
    fixed: Option<u32>,
}
struct ShapeEntry {
    layout: Arc<LineLayout>,
    used: u64,
    bytes: usize,
}
#[derive(Default)]
struct Shapes {
    entries: HashMap<ShapeKey, ShapeEntry>,
    clock: u64,
    bytes: usize,
}
impl Shapes {
    const BUDGET: usize = 4 * 1024 * 1024;
    fn insert(&mut self, key: ShapeKey, layout: &Arc<LineLayout>) {
        let bytes = key.source.len()
            + std::mem::size_of_val(key.faces.as_slice())
            + std::mem::size_of::<ShapeEntry>()
            + std::mem::size_of::<ShapeKey>()
            + std::mem::size_of::<LineLayout>()
            + layout
                .runs
                .iter()
                .map(|r| {
                    std::mem::size_of::<GlyphRun>()
                        + r.glyphs.capacity() * std::mem::size_of::<Glyph>()
                })
                .sum::<usize>();
        if bytes > Self::BUDGET / 4 {
            return;
        }
        if self.bytes + bytes > Self::BUDGET {
            let mut ages = self.entries.values().map(|v| v.used).collect::<Vec<_>>();
            let mid = ages.len() / 2;
            let cutoff = *ages.select_nth_unstable(mid).1;
            self.entries.retain(|_, entry| {
                if entry.used <= cutoff {
                    self.bytes -= entry.bytes;
                    false
                } else {
                    true
                }
            });
        }
        if self.bytes + bytes <= Self::BUDGET {
            self.bytes += bytes;
            self.entries.insert(
                key,
                ShapeEntry {
                    layout: layout.clone(),
                    used: self.clock,
                    bytes,
                },
            );
        }
    }
}
pub struct WindowTextSystem {
    fonts: Arc<MacText>,
    shapes: RefCell<Shapes>,
}
impl std::ops::Deref for WindowTextSystem {
    type Target = MacText;
    fn deref(&self) -> &MacText {
        &self.fonts
    }
}
impl WindowTextSystem {
    pub fn new(fonts: Arc<MacText>) -> Self {
        Self {
            fonts,
            shapes: Default::default(),
        }
    }
    pub fn shape_line(
        &self,
        text: SharedString,
        em: Pixels,
        runs: &[TextRun],
        cell_width: Option<Pixels>,
    ) -> ShapedLine {
        let mut faces: Vec<FontRun> = Vec::new();
        for span in runs {
            let font_id = self.resolve_font(&span.font);
            if let Some(prev) = faces.last_mut()
                && prev.font_id == font_id
            {
                prev.len += span.len;
            } else {
                faces.push(FontRun {
                    len: span.len,
                    font_id,
                })
            }
        }
        let key = ShapeKey {
            source: text.clone(),
            size: em.0.to_bits(),
            faces,
            fixed: cell_width.map(|v| v.0.to_bits()),
        };
        let mut cache = self.shapes.borrow_mut();
        cache.clock += 1;
        let now = cache.clock;
        let layout = if let Some(found) = cache.entries.get_mut(&key) {
            found.used = now;
            found.layout.clone()
        } else {
            let mut shaped = self.fonts.layout_line(&text, em, &key.faces);
            if let Some(advance) = cell_width {
                let mut cells = text.grapheme_indices(true).map(|(i, _)| i).peekable();
                let mut ix = 0usize;
                for run in &mut shaped.runs {
                    for glyph in &mut run.glyphs {
                        while cells.peek().is_some_and(|at| *at <= glyph.index) {
                            cells.next();
                            ix += 1;
                        }
                        glyph.position.x = advance * ix.saturating_sub(1) as f32;
                    }
                }
                shaped.width = advance * (ix + cells.count()) as f32;
            }
            let layout = Arc::new(shaped);
            cache.insert(key, &layout);
            layout
        };
        let row = Row {
            bytes: 0..text.len(),
            x: px(0.),
            width: layout.width,
        };
        WrappedLine {
            text,
            unwrapped_layout: layout,
            wrap_boundaries: vec![],
            spans: runs.into(),
            rows: vec![row],
        }
    }
    /// Measure a substring as an independent line, retaining its original fonts.
    /// Joining letters can change shape and width at the new line boundaries.
    pub fn fragment_width(&self, line: &ShapedLine, bytes: Range<usize>) -> Pixels {
        let spans = slice_runs(&line.spans, bytes.clone());
        self.shape_line((&line.text[bytes]).into(), line.font_size, &spans, None)
            .width()
    }

    pub fn shape_text(
        &self,
        text: SharedString,
        em: Pixels,
        runs: &[TextRun],
        width: Option<Pixels>,
        clamp: Option<usize>,
    ) -> Result<Vec<WrappedLine>> {
        let mut output = Vec::new();
        let mut at = 0;
        let mut available = clamp.unwrap_or(usize::MAX).max(1);
        for part in text.split('\n') {
            // Most labels are a single line. shape_line already owns a
            // copy of its runs, so only slice when splitting a paragraph.
            let mut line = if part.len() == text.len() {
                self.shape_line(text.clone(), em, runs, None)
            } else {
                let spans = slice_runs(runs, at..at + part.len());
                self.shape_line(part.into(), em, &spans, None)
            };
            if let Some(limit) = width
                && line.width() > limit
            {
                line.reflow(limit, available);
            }
            available = available.saturating_sub(line.rows.len());
            output.push(line);
            if available == 0 {
                break;
            }
            at += part.len() + 1;
        }
        Ok(output)
    }
}
fn slice_runs(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut at = 0;
    runs.iter()
        .filter_map(|span| {
            let start = at.max(range.start);
            at += span.len;
            let stop = at.min(range.end);
            (start < stop).then(|| TextRun {
                len: stop - start,
                ..span.clone()
            })
        })
        .collect()
}
impl LineLayout {
    pub fn x_for_index(&self, byte: usize) -> Pixels {
        if byte >= self.len {
            return self.width;
        }
        for run in &self.runs {
            let Some(first) = run.glyphs.first() else {
                continue;
            };
            if first.index > run.glyphs.last().unwrap().index {
                if let Some(g) = run.glyphs.iter().find(|g| g.index == byte) {
                    return g.position.x;
                }
            } else {
                let i = run.glyphs.partition_point(|g| g.index < byte);
                if let Some(g) = run.glyphs.get(i) {
                    return g.position.x;
                }
            }
        }
        self.width
    }
    pub fn closest_index_for_x(&self, x: Pixels) -> usize {
        let mut best = (self.len, (x - self.width).abs());
        for run in &self.runs {
            let i = run.glyphs.partition_point(|g| g.position.x < x);
            for glyph in &run.glyphs[i.saturating_sub(1)..(i + 1).min(run.glyphs.len())] {
                let d = (x - glyph.position.x).abs();
                if d <= best.1 {
                    best = (glyph.index, d);
                }
            }
        }
        best.0
    }
}
impl WrappedLine {
    pub fn byte_len(&self) -> usize {
        self.text.len()
    }
    pub fn runs(&self) -> &[GlyphRun] {
        &self.unwrapped_layout.runs
    }
    pub fn visual_rows(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.rows.iter().map(|row| row.bytes.clone())
    }
    /// How many rows this takes when it may be no wider than `width`.
    pub fn rows_within(&self, width: Pixels) -> usize {
        let mut line = self.clone();
        line.reflow(width, usize::MAX);
        line.rows.len()
    }
    pub fn wrap_boundaries(&self) -> &[WrapBoundary] {
        &self.wrap_boundaries
    }
    pub fn x_for_index(&self, i: usize) -> Pixels {
        self.unwrapped_layout.x_for_index(i)
    }
    pub fn closest_index_for_x(&self, x: Pixels) -> usize {
        self.unwrapped_layout.closest_index_for_x(x)
    }
    pub fn width(&self) -> Pixels {
        self.rows.iter().fold(px(0.), |w, row| w.max(row.width))
    }
    pub fn size(&self, lh: Pixels) -> Size<Pixels> {
        size(self.width(), lh * self.rows.len() as f32)
    }
    pub(crate) fn reflow(&mut self, max: Pixels, lines: usize) {
        self.wrap_boundaries.clear();
        self.rows.clear();
        let line = &self.unwrapped_layout;
        let mut x = px(0.);
        let mut start = 0;
        if line.width > max && lines > 1 {
            let glyphs: Vec<_> = line
                .runs
                .iter()
                .enumerate()
                .flat_map(|(run_ix, r)| {
                    r.glyphs
                        .iter()
                        .enumerate()
                        .map(move |(glyph_ix, g)| (WrapBoundary { run_ix, glyph_ix }, g))
                })
                .collect();
            let mut opportunity = None;
            let mut previous_space = false;
            let mut previous_byte = 0;
            for (ix, (_, g)) in glyphs.iter().enumerate() {
                if self.rows.len() + 1 == lines {
                    break;
                }
                let ch = self
                    .text
                    .get(g.index..)
                    .and_then(|s| s.chars().next())
                    .unwrap_or(' ');
                let space = ch.is_whitespace();
                if (previous_space && !space || ch >= '\u{2e80}') && g.index > start {
                    opportunity = Some(ix);
                }
                let end = glyphs
                    .get(ix + 1)
                    .map_or(line.width, |(_, next)| next.position.x);
                if !space && end - x > max && g.index > start && g.index != previous_byte {
                    let mut cut = opportunity.unwrap_or(ix);
                    if glyphs[cut].1.index <= start {
                        cut = ix;
                    }
                    let (boundary, first) = glyphs[cut];
                    self.wrap_boundaries.push(boundary);
                    self.rows.push(Row {
                        bytes: start..first.index,
                        x,
                        width: first.position.x - x,
                    });
                    start = first.index;
                    x = first.position.x;
                    opportunity = None;
                    if cut < ix && end - x > max && self.rows.len() + 1 < lines && g.index > start {
                        self.wrap_boundaries.push(glyphs[ix].0);
                        self.rows.push(Row {
                            bytes: start..g.index,
                            x,
                            width: g.position.x - x,
                        });
                        start = g.index;
                        x = g.position.x;
                    }
                }
                previous_byte = g.index;
                previous_space = space || matches!(ch, '-' | '/' | '\u{2010}');
            }
        }
        self.rows.push(Row {
            bytes: start..self.text.len(),
            x,
            width: line.width - x,
        });
    }
    pub(crate) fn position(
        &self,
        byte: usize,
        lh: Pixels,
        align: TextAlign,
        width: Pixels,
    ) -> Option<Point<Pixels>> {
        if byte > self.byte_len() {
            return None;
        }
        let row_ix = self
            .rows
            .partition_point(|r| r.bytes.end <= byte)
            .min(self.rows.len().saturating_sub(1));
        let row = self.rows.get(row_ix)?;
        Some(point(
            self.x_for_index(byte) - row.x + align.offset(width - row.width),
            lh * row_ix as f32,
        ))
    }
    pub fn position_for_index(&self, byte: usize, lh: Pixels) -> Option<Point<Pixels>> {
        self.position(byte, lh, TextAlign::Left, self.width())
    }
    fn hit(
        &self,
        p: Point<Pixels>,
        lh: Pixels,
        align: TextAlign,
        width: Pixels,
        nearest: bool,
    ) -> std::result::Result<usize, usize> {
        if p.y < px(0.) {
            return Err(0);
        }
        let Some(row) = self.rows.get((p.y / lh) as usize) else {
            return Err(self.byte_len());
        };
        let x = p.x - align.offset(width - row.width);
        if x < px(0.) {
            return Err(row.bytes.start);
        }
        if x > row.width {
            return Err(row.bytes.end);
        }
        let x = x + row.x;
        let index = if nearest {
            self.closest_index_for_x(x)
        } else {
            // A link or selection begins at the glyph under the mouse. A
            // caret instead chooses the nearer edge of that glyph.
            self.runs()
                .iter()
                .rev()
                .find_map(|run| {
                    let after = run.glyphs.partition_point(|g| g.position.x <= x);
                    Some(run.glyphs.get(after.checked_sub(1)?)?.index)
                })
                .unwrap_or(row.bytes.start)
        };
        Ok(index.clamp(row.bytes.start, row.bytes.end))
    }
    pub fn closest_index_for_position(
        &self,
        pos: Point<Pixels>,
        lh: Pixels,
    ) -> std::result::Result<usize, usize> {
        self.hit(pos, lh, TextAlign::Left, self.width(), true)
    }
}

#[derive(Clone, Default)]
pub struct TextLayout(Rc<RefCell<Typeset>>);
#[derive(Default)]
struct Typeset {
    lines: Rc<Vec<WrappedLine>>,
    bounds: Bounds<Pixels>,
    height: Pixels,
    align: TextAlign,
    len: usize,
}
impl TextLayout {
    pub(crate) fn set(&self, lines: Rc<Vec<WrappedLine>>, height: Pixels, align: TextAlign) {
        let len =
            lines.iter().map(WrappedLine::byte_len).sum::<usize>() + lines.len().saturating_sub(1);
        *self.0.borrow_mut() = Typeset {
            lines,
            height,
            align,
            len,
            ..Default::default()
        };
    }
    pub(crate) fn place(&self, bounds: Bounds<Pixels>) {
        self.0.borrow_mut().bounds = bounds;
    }
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().bounds
    }
    pub fn byte_len(&self) -> usize {
        self.0.borrow().len
    }
    pub fn line_height(&self) -> Pixels {
        self.0.borrow().height
    }
    pub fn line_layouts(&self) -> Rc<Vec<WrappedLine>> {
        self.0.borrow().lines.clone()
    }
    pub fn position_for_index(&self, mut at: usize) -> Option<Point<Pixels>> {
        let layout = self.0.borrow();
        let mut p = layout.bounds.origin;
        for line in layout.lines.iter() {
            if at <= line.byte_len() {
                return Some(
                    p + line.position(at, layout.height, layout.align, layout.bounds.size.width)?,
                );
            }
            at -= line.byte_len() + 1;
            p.y += line.size(layout.height).height;
        }
        None
    }
    pub fn index_for_position(&self, p: Point<Pixels>) -> std::result::Result<usize, usize> {
        let layout = self.0.borrow();
        let mut at = 0;
        let mut local = p - layout.bounds.origin;
        for line in layout.lines.iter() {
            let h = line.size(layout.height).height;
            if local.y < h {
                return line
                    .hit(
                        local,
                        layout.height,
                        layout.align,
                        layout.bounds.size.width,
                        false,
                    )
                    .map(|i| i + at)
                    .map_err(|i| i + at);
            }
            local.y -= h;
            at += line.byte_len() + 1;
        }
        Err(layout.len)
    }
    fn visit_range(
        &self,
        range: Range<usize>,
        continuation: bool,
        mut visit: impl FnMut(Bounds<Pixels>),
    ) {
        let layout = self.0.borrow();
        let mut at = 0;
        let mut origin = layout.bounds.origin;
        for line in layout.lines.iter() {
            for row in &line.rows {
                if at + row.bytes.start >= range.end {
                    return;
                }
                let left = row.bytes.start.max(range.start.saturating_sub(at));
                let right = row.bytes.end.min(range.end.saturating_sub(at));
                if left < right {
                    let x1 = line.x_for_index(left) - row.x;
                    let shift = layout.align.offset(layout.bounds.size.width - row.width);
                    let x2 = if continuation && range.end > at + row.bytes.end {
                        layout.bounds.size.width - shift
                    } else {
                        line.x_for_index(right) - row.x
                    };
                    let bounds = Bounds::new(
                        point(origin.x + shift + x1.min(x2), origin.y),
                        size((x2 - x1).abs(), layout.height),
                    );
                    visit(bounds);
                }
                origin.y += layout.height;
            }
            at += line.byte_len() + 1;
        }
    }
    pub fn for_each_link_bounds_for_range(
        &self,
        range: Range<usize>,
        visit: impl FnMut(Bounds<Pixels>),
    ) {
        self.visit_range(range, false, visit);
    }
    pub fn for_each_bounds_for_range(
        &self,
        range: Range<usize>,
        visit: impl FnMut(Bounds<Pixels>),
    ) {
        self.visit_range(range, true, visit);
    }
}

impl std::ops::Deref for WrappedLine {
    type Target = LineLayout;
    fn deref(&self) -> &Self::Target {
        &self.unwrapped_layout
    }
}
impl WrappedLine {
    pub fn paint(
        &self,
        origin: Point<Pixels>,
        height: Pixels,
        align: TextAlign,
        width: Option<Pixels>,
        w: &mut Window,
        _: &mut App,
    ) -> Result<()> {
        self.draw(
            origin,
            height,
            align,
            width.unwrap_or_else(|| self.width()),
            w,
        );
        Ok(())
    }
    fn draw(
        &self,
        origin: Point<Pixels>,
        height: Pixels,
        align: TextAlign,
        width: Pixels,
        w: &mut Window,
    ) {
        let baseline = (height - self.ascent - self.descent) / 2. + self.ascent;
        let clip = w.mask.bounds;
        let mut start = 0;
        for span in &*self.spans {
            let end = start + span.len;
            if span.background_color.is_some()
                || span.underline.is_some()
                || span.strikethrough.is_some()
            {
                for (n, row) in self.rows.iter().enumerate() {
                    let bytes = start.max(row.bytes.start)..end.min(row.bytes.end);
                    if bytes.is_empty() {
                        continue;
                    }
                    let x = self.x_for_index(bytes.start);
                    let advance = self.x_for_index(bytes.end) - x;
                    let pos = origin
                        + point(
                            x - row.x + align.offset(width - row.width),
                            height * n as f32,
                        );
                    if let Some(color) = span.background_color {
                        w.paint_quad(fill(Bounds::new(pos, size(advance, height)), color));
                    }
                    if let Some(line) = span.underline {
                        let pos = pos + point(px(0.), baseline + px(1.));
                        let ink = line.color.unwrap_or(span.color);
                        if line.wavy {
                            let mut path = PathBuilder::stroke(line.thickness);
                            path.move_to(pos);
                            for ix in 1..=(advance.0 / 2.).ceil() as i32 {
                                path.line_to(
                                    pos + point(
                                        px(2. * ix as f32).min(advance),
                                        px((ix % 2) as f32),
                                    ),
                                );
                            }
                            if let Ok(path) = path.build() {
                                w.paint_path(path, ink);
                            }
                        } else {
                            w.paint_quad(fill(
                                Bounds::new(pos, size(advance, line.thickness)),
                                ink,
                            ));
                        }
                    }
                    if let Some(line) = span.strikethrough {
                        let p = pos + point(px(0.), height * 0.5);
                        w.paint_quad(fill(
                            Bounds::new(p, size(advance, line.thickness)),
                            line.color.unwrap_or(span.color),
                        ));
                    }
                }
            }
            start = end;
        }
        let mut current = 0;
        let mut row = 0;
        let mut lo = 0usize;
        let mut hi = self.spans.first().map_or(0, |s| s.len);
        for run in &self.unwrapped_layout.runs {
            for glyph in &run.glyphs {
                let i = glyph.index;
                if i < lo {
                    current = 0;
                    lo = 0;
                    hi = self.spans.first().map_or(0, |s| s.len);
                }
                while i >= hi && current + 1 < self.spans.len() {
                    lo = hi;
                    current += 1;
                    hi += self.spans[current].len;
                }
                if i < self.rows[row].bytes.start {
                    row = 0;
                }
                while i >= self.rows[row].bytes.end && row + 1 < self.rows.len() {
                    row += 1;
                }
                let line = &self.rows[row];
                let top = origin.y + height * row as f32;
                if top >= clip.bottom() || top + height <= clip.top() {
                    continue;
                }
                let x = origin.x + align.offset(width - line.width) - line.x;
                let pos = point(x, top + baseline) + glyph.position;
                let color = self
                    .spans
                    .get(current)
                    .map_or(w.typography.color, |s| s.color);
                w.letter(
                    pos,
                    run.font_id,
                    glyph.id,
                    self.font_size,
                    color,
                    glyph.is_emoji,
                );
            }
        }
    }
}

pub struct StyledText {
    source: SharedString,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    families: Vec<(Range<usize>, SharedString)>,
    layout: TextLayout,
    resolved: Option<Rc<MeasuredText>>,

    link_ranges: Vec<Range<usize>>,
    accessible: bool,
}
struct MeasuredText {
    text: SharedString,
    em: Pixels,
    leading: Pixels,
    runs: Vec<TextRun>,
    style: TextStyle,
    shaper: Rc<WindowTextSystem>,
    layout: TextLayout,
    last: RefCell<Option<(Option<Pixels>, Size<Pixels>)>>,
}

impl StyledText {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            source: text.into(),
            highlights: vec![],
            families: vec![],
            layout: TextLayout::default(),
            resolved: None,
            link_ranges: vec![],
            accessible: true,
        }
    }
    pub fn with_highlights(
        mut self,
        parts: impl IntoIterator<Item = (Range<usize>, HighlightStyle)>,
    ) -> Self {
        self.highlights.extend(parts);
        self
    }
    pub fn with_font_family_overrides(mut self, parts: Vec<(Range<usize>, SharedString)>) -> Self {
        self.families = parts;
        self
    }
    pub fn layout(&self) -> &TextLayout {
        &self.layout
    }
    /// The text on one line, as it would be drawn in `style`. Callers that
    /// break lines themselves measure with this.
    pub fn shape(&self, style: &TextStyle, w: &Window) -> ShapedLine {
        w.text.shape_line(
            self.source.clone(),
            style.font_size.to_pixels(w.rem_size()),
            &self.runs(style),
            None,
        )
    }
    fn runs(&self, style: &TextStyle) -> Vec<TextRun> {
        let len = self.source.len();
        // Plain labels and individual Markdown words need no boundary table.
        if self.families.is_empty() {
            match self.highlights.as_slice() {
                [] => return vec![style.to_run(len)],
                [(range, highlight)] if len != 0 && range.start == 0 && range.end >= len => {
                    let mut span = style.to_run(len);
                    span.highlight(highlight);
                    return vec![span];
                }
                _ => {}
            }
        }
        let mut points = Vec::with_capacity(2 * (1 + self.highlights.len() + self.families.len()));
        points.extend([0, len]);
        for range in self
            .highlights
            .iter()
            .map(|p| &p.0)
            .chain(self.families.iter().map(|p| &p.0))
        {
            points.extend([range.start.min(len), range.end.min(len)]);
        }
        points.sort_unstable();
        points.dedup();
        let mut spans: Vec<_> = points
            .windows(2)
            .map(|p| style.to_run(p[1] - p[0]))
            .collect();

        // Apply layers in their original order, touching only the spans each
        // layer covers. Syntax and Find can overlap and later colors win.
        let starts = &points[..spans.len()];
        let covered = |range: &Range<usize>| {
            let first = starts.partition_point(|&p| p < range.start);
            let end = starts.partition_point(|&p| p < range.end);
            first.min(end)..end
        };
        for (range, highlight) in &self.highlights {
            for span in &mut spans[covered(range)] {
                span.highlight(highlight);
            }
        }
        for (range, font) in &self.families {
            for span in &mut spans[covered(range)] {
                span.font.family = font.clone();
            }
        }
        spans
    }
}

impl TextRun {
    fn highlight(&mut self, hl: &HighlightStyle) {
        if let Some(color) = hl.color {
            self.color = color;
        }
        if let Some(fade) = hl.fade_out {
            self.color = self.color.opacity(1. - fade);
        }
        if let Some(weight) = hl.font_weight {
            self.font.weight = weight;
        }
        if let Some(italic) = hl.font_style {
            self.font.style = italic;
        }
        self.background_color = hl.background_color.or(self.background_color);
        self.underline = hl.underline.or(self.underline);
        self.strikethrough = hl.strikethrough.or(self.strikethrough);
    }
}

impl MeasuredText {
    fn truncate(&self, line: &WrappedLine, limit: Pixels) -> WrappedLine {
        let mut tail = line
            .spans
            .first()
            .cloned()
            .unwrap_or_else(|| self.style.to_run(0));
        tail.len = "…".len();
        let dots = self
            .shaper
            .shape_line("…".into(), self.em, std::slice::from_ref(&tail), None);
        let width = (limit - dots.width()).max(px(0.));
        let mut s = String::new();
        let spans = if self.style.truncate == Truncate::Head {
            let offset = line.width() - width;
            let cut = line
                .text
                .grapheme_indices(true)
                .find(|(i, _)| line.x_for_index(*i) >= offset)
                .map_or(line.byte_len(), |(i, _)| i);
            s.push('…');
            s.push_str(&line.text[cut..]);
            let mut spans = vec![tail];
            spans.extend(slice_runs(&line.spans, cut..line.byte_len()));
            spans
        } else {
            let start = line.rows.last().map_or(0, |row| row.bytes.start);
            let x = line.x_for_index(start) + width;
            let cut = line.text[start..]
                .grapheme_indices(true)
                .map(|(ix, _)| ix + start)
                .take_while(|&i| line.x_for_index(i) <= x)
                .last()
                .unwrap_or(start);
            s.push_str(&line.text[..cut]);
            s.push('…');
            let mut spans = slice_runs(&line.spans, 0..cut);
            spans.push(tail);
            spans
        };
        let mut text = self.shaper.shape_line(s.into(), self.em, &spans, None);
        if line.rows.len() > 1 {
            text.reflow(limit, line.rows.len());
        }
        text
    }
    /// Bounds are snapped to device pixels, which can leave them slightly narrower
    /// than the width this text was measured for. Keep the measured width then, so a
    /// label that fits never wraps at a fractional interface scale.
    fn settle(&self, snapped: Pixels, device_pixel: Pixels) {
        let measured = self.last.borrow().and_then(|(limit, size)| {
            limit
                .into_iter()
                .chain([size.width])
                .find(|width| (*width - snapped).abs() <= device_pixel)
        });
        self.fit(Some(measured.unwrap_or(snapped)));
    }
    fn fit(&self, limit: Option<Pixels>) -> Size<Pixels> {
        let limit = if self.style.nowrap && self.style.truncate == Truncate::None {
            None
        } else {
            limit
        };
        if let Some((last, result)) = *self.last.borrow()
            && last == limit
        {
            return result;
        }
        let wrap = if self.style.nowrap { None } else { limit };
        let mut lines = self
            .shaper
            .shape_text(
                self.text.clone(),
                self.em,
                &self.runs,
                wrap,
                self.style.line_clamp,
            )
            .unwrap();
        if let Some(max) = limit
            && (self.style.truncate != Truncate::None || self.style.line_clamp.is_some())
            && let Some(last) = lines.last_mut()
            && last.rows.last().is_some_and(|row| row.width > max)
        {
            *last = self.truncate(last, max);
        }
        let mut result = Size::default();
        for line in &lines {
            let s = line.size(self.leading);
            result.width = Pixels::max(result.width, s.width);
            result.height += s.height;
        }
        result.width = result.width.ceil();
        self.layout
            .set(Rc::new(lines), self.leading, self.style.text_align);
        self.last.replace(Some((limit, result)));
        result
    }
}
impl Element for StyledText {
    type Layout = ();
    type Geometry = ();
    fn request_layout(&mut self, w: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let style = w.text_style();
        let spec = Rc::new(MeasuredText {
            text: self.source.clone(),
            em: style.font_size.to_pixels(w.rem_size()),
            leading: style.height(w.rem_size()),
            runs: self.runs(&style),
            style,
            shaper: w.text.clone(),
            layout: self.layout.clone(),
            last: Default::default(),
        });
        self.resolved = Some(spec.clone());
        let style = Style {
            display: Display::Block,
            ..Default::default()
        };
        let id = w.measure_content(style, move |width| spec.fit(width));
        (id, ())
    }
    fn prepaint(&mut self, b: Bounds<Pixels>, _: &mut (), w: &mut Window, _: &mut App) {
        if let Some(spec) = &self.resolved {
            spec.settle(b.size.width, px(1. / w.scale_factor()));
        }
        self.layout.place(b);
    }
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        w: &mut Window,
        _: &mut App,
    ) {
        if !bounds.intersects(&w.mask.bounds) {
            return;
        }
        let block = self.layout.0.borrow();
        let mut at = bounds.origin;
        for line in block.lines.iter() {
            line.draw(at, block.height, block.align, bounds.size.width, w);
            at.y += block.height * line.rows.len() as f32;
        }
        drop(block);
        for range in &self.link_ranges {
            self.layout
                .for_each_link_bounds_for_range(range.clone(), |b| {
                    w.cursor_region(b, CursorStyle::PointingHand);
                });
        }
        if self.accessible && w.access.enabled {
            w.access.text(bounds, &self.source);
        }
    }
}

pub struct InteractiveText {
    key: ElementId,
    text: StyledText,
}
impl InteractiveText {
    pub fn new(key: impl Into<ElementId>, text: StyledText) -> Self {
        Self {
            key: key.into(),
            text,
        }
    }
    pub fn with_link_cursors(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.text.link_ranges = ranges;
        self
    }
    pub fn with_accessibility(mut self, on: bool) -> Self {
        self.text.accessible = on;
        self
    }
}
impl Element for InteractiveText {
    type Layout = ();
    type Geometry = ();
    fn id(&self) -> Option<ElementId> {
        Some(self.key.clone())
    }
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        self.text.request_layout(w, cx)
    }
    fn prepaint(&mut self, b: Bounds<Pixels>, l: &mut (), w: &mut Window, cx: &mut App) {
        self.text.prepaint(b, l, w, cx)
    }
    fn paint(&mut self, b: Bounds<Pixels>, l: &mut (), g: &mut (), w: &mut Window, cx: &mut App) {
        self.text.paint(b, l, g, w, cx)
    }
}
macro_rules! text_element {
    ($($kind:ty),*) => {
        $(
            impl IntoElement for $kind {
                fn into_any_element(self) -> AnyElement {
                    StyledText::new(self).into_any_element()
                }
            }
        )*
    };
}
text_element!(SharedString, String, &'static str);

#[test]
fn overlapping_highlights_keep_byte_offsets_and_layer_order() {
    let style = TextStyle::default();
    let syntax = HighlightStyle {
        color: Some(white()),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    let found = HighlightStyle {
        background_color: Some(black()),
        fade_out: Some(0.5),
        ..Default::default()
    };
    let runs = StyledText::new("aébc")
        .with_highlights([(1..4, syntax), (0..3, found)])
        .with_font_family_overrides(vec![(3..9, "Code".into()), (4..5, "Body".into())])
        .runs(&style);
    assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), [1, 2, 1, 1]);
    assert_eq!(runs[1].color, white().opacity(0.5));
    assert_eq!(runs[1].background_color, Some(black()));
    assert_eq!(runs[2].background_color, None);
    assert_eq!(runs[2].font.weight, FontWeight::SEMIBOLD);
    assert_eq!(runs[2].font.family, "Code");
    assert_eq!(runs[3].font.family, "Body");
    assert_eq!(runs[3].color, style.color);
}
