//! The source viewer shares native text selection with Input and retains glyph
//! runs for visible lines. Scroll position is independent of the caret.
use super::*;
use std::{cell::Cell, rc::Rc, sync::Arc};
use vorkspace_editor::editor_analysis::Analysis;
use vorkspace_ui::editor_scrollbar::{Metrics, WIDTH};

const TOP_PADDING: f32 = 8.;
const BOTTOM_PADDING: f32 = 32.;

pub(super) struct Code {
    geometry: Geometry,
    search_matches: Rc<Vec<Range<usize>>>,
    visible: Vec<(usize, WrappedLine)>,
    reveal: bool,
    restore_scroll: Option<(usize, f32)>,
    max_width: Pixels,
    wrap: bool,
    layout_width: Option<Pixels>,
    analysis: Arc<Analysis>,
    rail: Option<Bounds<Pixels>>,
    drag_offset: Option<f32>,
    hovered: bool,
    affinity: Cell<Option<(usize, bool)>>,
}
impl Code {
    fn new() -> Self {
        Self {
            geometry: Geometry::new(),
            search_matches: Rc::default(),
            visible: Vec::new(),
            reveal: true,
            restore_scroll: None,
            max_width: px(0.),
            wrap: true,
            layout_width: None,
            analysis: Arc::new(Analysis::default()),
            rail: None,
            drag_offset: None,
            hovered: false,
            affinity: Cell::new(None),
        }
    }
}

// Painting borrows these immutable arrays through one frame. Layout changes
// publish new arrays, so the painter never needs a duplicate line index.
#[derive(Clone)]
struct Geometry {
    offsets: Rc<Vec<usize>>,
    tops: Rc<Vec<f32>>,
    folded: Rc<Vec<vorkspace_editor::editor_analysis::Fold>>,
}

impl Geometry {
    fn new() -> Self {
        Self {
            offsets: Rc::new(vec![0]),
            tops: Rc::new(vec![TOP_PADDING, TOP_PADDING + 20.]),
            folded: Rc::default(),
        }
    }

    fn row(&self, offset: usize) -> usize {
        self.offsets
            .partition_point(|start| *start <= offset)
            .saturating_sub(1)
    }
    fn fold_at(&self, row: usize) -> Option<&vorkspace_editor::editor_analysis::Fold> {
        self.folded.iter().find(|f| self.row(f.from) == row)
    }
    fn hidden(&self, row: usize) -> bool {
        self.folded
            .iter()
            .any(|f| row > self.row(f.from) && row <= self.row(f.to))
    }
    fn display_row(&self, at: usize) -> usize {
        let row = self.row(at);
        self.folded
            .iter()
            .find(|f| row > self.row(f.from) && row <= self.row(f.to))
            .map_or(row, |f| self.row(f.from))
    }
    fn display_offset(&self, row: usize, at: usize) -> usize {
        let start = self.offsets[row];
        if let Some(f) = self.fold_at(row) {
            if at >= f.to {
                return f.from - start + "…".len() + at - f.to;
            }
            if at > f.from {
                return f.from - start;
            }
        }
        at.saturating_sub(start)
    }
    fn source_offset(&self, row: usize, at: usize) -> usize {
        let start = self.offsets[row];
        if let Some(f) = self.fold_at(row) {
            let prefix = f.from - start;
            if at > prefix {
                return f.to + at.saturating_sub(prefix + "…".len());
            }
        }
        start + at
    }
    fn source_end(&self, row: usize, len: usize) -> usize {
        let row = self.fold_at(row).map_or(row, |f| self.row(f.to));
        self.offsets.get(row + 1).map_or(len, |s| s - 1)
    }
    fn gutter(&self) -> f32 {
        let digits = (self.offsets.len().ilog10() + 1) as f32;

        4. + (digits * 7.5 + 12.).max(36.) + 12. + 1. + 6.
    }
    fn top(&self, row: usize, line_height: f32) -> f32 {
        self.tops
            .get(row)
            .copied()
            .unwrap_or(TOP_PADDING + row as f32 * line_height)
    }
    fn total(&self) -> f32 {
        self.tops.last().copied().unwrap_or(TOP_PADDING) + BOTTOM_PADDING
    }
    fn row_at_y(&self, y: f32) -> usize {
        self.tops
            .partition_point(|top| *top <= y)
            .saturating_sub(1)
            .min(self.offsets.len() - 1)
    }
}
impl Input {
    pub(crate) fn viewer(cx: &mut Context<Self>) -> Self {
        let mut input = Self::new(cx);
        input.code = Some(Code::new());
        input.code.as_mut().unwrap().wrap = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .is_none_or(|p| p.file_word_wrap);
        input.label = "Read-only file source".into();
        input.read_only = true;
        input.placeholder = "".into();
        input.font_size = 12.5;
        input.line_height = 20.;
        input
    }

    pub(crate) fn selection_range(&self) -> Range<usize> {
        self.selection.clone()
    }
    pub(super) fn unfold_range(&mut self, range: &Range<usize>) {
        if let Some(code) = &mut self.code {
            let before = code.geometry.folded.len();
            Rc::make_mut(&mut code.geometry.folded).retain(|f| {
                !(range.start > f.from && range.start < f.to
                    || range.end > f.from && range.end < f.to)
            });
            if code.geometry.folded.len() != before {
                code.layout_width = None;
            }
        }
    }
    pub(crate) fn set_search_matches(
        &mut self,
        matches: Vec<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(code) = &mut self.code {
            code.search_matches = Rc::new(matches);
        }
        cx.notify();
    }
    fn toggle_fold_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(code) = &mut self.code else {
            return;
        };
        if let Some(n) = code
            .geometry
            .folded
            .iter()
            .position(|f| code.geometry.row(f.from) == row)
        {
            Rc::make_mut(&mut code.geometry.folded).remove(n);
        } else if let Some(fold) = code
            .analysis
            .folds
            .iter()
            .find(|f| code.geometry.row(f.from) == row)
            .cloned()
        {
            if self.selection.end > fold.from && self.selection.start < fold.to {
                self.selection = fold.from..fold.from;
            }
            Rc::make_mut(&mut code.geometry.folded).push(fold);
        }
        code.layout_width = None;
        cx.notify();
    }
    pub(super) fn fold(&mut self, _: &FoldCode, _: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = &self.code else {
            cx.propagate();
            return;
        };
        let row = code.geometry.row(self.cursor());
        if !code
            .geometry
            .folded
            .iter()
            .any(|f| code.geometry.row(f.from) == row)
        {
            self.toggle_fold_row(row, cx);
        }
    }
    pub(super) fn unfold(&mut self, _: &UnfoldCode, _: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = &self.code else {
            cx.propagate();
            return;
        };
        let row = code.geometry.display_row(self.cursor());
        if code.geometry.fold_at(row).is_some() {
            self.toggle_fold_row(row, cx);
        }
    }
    pub(super) fn fold_all(&mut self, _: &FoldAll, _: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = &mut self.code else {
            cx.propagate();
            return;
        };
        let mut folded = code.analysis.folds.clone();
        folded.sort_by_key(|f| f.from);
        let mut end = 0;
        folded.retain(|f| {
            if f.from < end {
                false
            } else {
                end = f.to;
                true
            }
        });
        code.geometry.folded = Rc::new(folded);
        code.layout_width = None;
        self.selection = 0..0;
        cx.notify();
    }
    pub(super) fn unfold_all(&mut self, _: &UnfoldAll, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code {
            Rc::make_mut(&mut code.geometry.folded).clear();
            code.layout_width = None;
            cx.notify();
        }
    }
    pub(super) fn code_fold_down(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        let (Some(code), Some(bounds)) = (&self.code, self.bounds) else {
            return false;
        };
        if e.position.x < bounds.left() - px(14.)
            || e.position.x >= bounds.left()
            || e.position.y < bounds.top()
            || e.position.y > bounds.bottom()
        {
            return false;
        }
        let row = code
            .geometry
            .row_at_y((e.position.y - bounds.top() + self.scroll_y).as_f32());
        self.toggle_fold_row(row, cx);
        true
    }
    pub(crate) fn word_wrap(&self) -> bool {
        self.code.as_ref().is_some_and(|c| c.wrap)
    }
    pub(crate) fn set_word_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code
            && code.wrap != wrap
        {
            code.wrap = wrap;
            code.layout_width = None;
            code.reveal = true;
            if wrap {
                self.scroll_x = px(0.);
            }
            cx.notify();
        }
    }
    pub(crate) fn set_editor_analysis(&mut self, analysis: Analysis, cx: &mut Context<Self>) {
        if let Some(code) = &mut self.code {
            Rc::make_mut(&mut code.geometry.folded).retain(|fold| analysis.folds.contains(fold));
            code.analysis = Arc::new(analysis);
            code.layout_width = None;
            cx.notify();
        }
    }
    pub(crate) fn cursor_location(&self) -> (usize, usize) {
        let at = self.cursor();
        let row = self.code.as_ref().map_or(0, |c| c.geometry.row(at));
        let start = self.code.as_ref().map_or(0, |c| c.geometry.offsets[row]);
        (row + 1, self.content[start..at].chars().count() + 1)
    }
    pub(crate) fn editor_line_count(&self) -> usize {
        self.code
            .as_ref()
            .map_or(1, |code| code.geometry.offsets.len())
    }
    pub(crate) fn jump_to(&mut self, line: usize, column: usize, cx: &mut Context<Self>) {
        let code = self.code.as_ref().unwrap();
        let row = line.saturating_sub(1).min(code.geometry.offsets.len() - 1);
        let start = code.geometry.offsets[row];
        let end = code
            .geometry
            .offsets
            .get(row + 1)
            .map_or(self.content.len(), |next| next - 1);
        let byte = self.content[start..end]
            .char_indices()
            .nth(column.saturating_sub(1))
            .map_or(end, |(offset, _)| start + offset);
        self.select_range(byte..byte, cx);
    }

    pub(crate) fn reload_file(
        &mut self,
        text: SharedString,
        preserve_viewport: bool,
        cx: &mut Context<Self>,
    ) {
        let edit = vorkspace_editor::editor_analysis::Edit::between(&self.content, &text);
        let relocate = |at: usize| {
            let offset = match edit {
                Some(edit) if at >= edit.old_end => at - edit.old_end + edit.new_end,
                Some(edit) if at > edit.start => edit.start,
                _ => at,
            };
            text.floor_char_boundary(offset)
        };
        let selection = relocate(self.selection.start)..relocate(self.selection.end);
        let code = self.code.as_ref().unwrap();
        let row = code.geometry.row_at_y(self.scroll_y.as_f32());
        let anchor = relocate(code.geometry.offsets[row]);
        let within_row = self.scroll_y.as_f32() - code.geometry.top(row, self.line_height);
        let analysis = code.analysis.clone();
        let collapsed = preserve_viewport.then(|| {
            code.geometry
                .folded
                .iter()
                .filter_map(|fold| {
                    if edit.is_none_or(|edit| fold.to <= edit.start) {
                        Some(fold.clone())
                    } else if edit.is_some_and(|edit| fold.from >= edit.old_end) {
                        Some(vorkspace_editor::editor_analysis::Fold {
                            from: relocate(fold.from),
                            to: relocate(fold.to),
                        })
                    } else {
                        None
                    }
                })
                .collect()
        });
        self.content = text;
        self.code_changed();
        if let Some(collapsed) = collapsed {
            self.selection = selection;
            let code = self.code.as_mut().unwrap();
            code.reveal = false;
            code.restore_scroll = Some((anchor, within_row));
            code.geometry.folded = Rc::new(collapsed);
            code.analysis = if let Some(edit) = edit {
                Arc::new(analysis.remapped(edit))
            } else {
                analysis
            };
        } else {
            self.scroll_x = px(0.);
            self.scroll_y = px(0.);
            self.select_range(0..0, cx);
        }
        cx.notify();
    }

    pub(super) fn folded_boundary(&self, at: usize, backwards: bool) -> Option<usize> {
        self.code.as_ref()?.geometry.folded.iter().find_map(|f| {
            if backwards && at == f.to {
                Some(f.from)
            } else if !backwards && at == f.from {
                Some(f.to)
            } else {
                None
            }
        })
    }
    pub(super) fn code_changed(&mut self) {
        if let Some(code) = &mut self.code {
            code.geometry.offsets = Rc::new(
                std::iter::once(0)
                    .chain(self.content.match_indices('\n').map(|(at, _)| at + 1))
                    .collect(),
            );
            code.visible.clear();
            code.geometry.folded = Rc::default();
            code.analysis = Arc::default();
            code.search_matches = Rc::default();
            code.restore_scroll = None;
            code.reveal = true;
            code.max_width = px(0.);
            code.layout_width = None;
            code.geometry.tops = Rc::new(
                (0..=code.geometry.offsets.len())
                    .map(|row| TOP_PADDING + row as f32 * self.line_height)
                    .collect(),
            );
            code.affinity.set(None);
        }
    }
    pub(super) fn reveal_code(&mut self) {
        if let Some(code) = &mut self.code {
            code.reveal = true;
        }
    }
    pub(super) fn code_position(&self, at: usize) -> Point<Pixels> {
        let code = self.code.as_ref().unwrap();
        let row = code.geometry.display_row(at);
        let p = code
            .visible
            .iter()
            .find(|(ix, _)| *ix == row)
            .map(|(_, line)| {
                line_position(
                    line,
                    code.geometry.display_offset(row, at),
                    self.line_height(),
                    code.affinity.get() == Some((at, true)),
                )
            })
            .unwrap_or_default();
        p + point(px(0.), px(code.geometry.top(row, self.line_height)))
    }
    pub(super) fn code_index(&self, p: Point<Pixels>) -> usize {
        let code = self.code.as_ref().unwrap();
        let row = code.geometry.row_at_y(p.y.as_f32());
        let start = code.geometry.offsets[row];
        let at = code
            .visible
            .iter()
            .find(|(ix, _)| *ix == row)
            .map_or(start, |(_, line)| {
                code.geometry.source_offset(
                    row,
                    line.closest_index_for_position(
                        point(p.x, p.y - px(code.geometry.top(row, self.line_height))),
                        self.line_height(),
                    )
                    .unwrap_or_else(|ix| ix),
                )
            });
        if let Some((_, line)) = code.visible.iter().find(|(ix, _)| *ix == row) {
            let local_y = (p.y.as_f32() - code.geometry.top(row, self.line_height)).max(0.);
            let downstream = line_position(
                line,
                code.geometry.display_offset(row, at),
                self.line_height(),
                false,
            );
            code.affinity.set(Some((
                at,
                (local_y / self.line_height).floor()
                    < (downstream.y.as_f32() / self.line_height).floor(),
            )));
        }
        at
    }
    pub(super) fn code_vertical(&self, down: bool) -> usize {
        let code = self.code.as_ref().unwrap();
        if code.wrap {
            let p = self.code_position(self.cursor());
            return self.code_index(point(
                p.x,
                (p.y + self.line_height() * if down { 1. } else { -1. }).max(px(0.)),
            ));
        }
        let row = code.geometry.row(self.cursor());
        let col = self.content[code.geometry.offsets[row]..self.cursor()]
            .graphemes(true)
            .count();
        let mut row = if down {
            (row + 1).min(code.geometry.offsets.len() - 1)
        } else {
            row.saturating_sub(1)
        };
        while code.geometry.hidden(row) && row > 0 && row + 1 < code.geometry.offsets.len() {
            if down {
                row += 1;
            } else {
                row -= 1;
            }
        }
        let start = code.geometry.offsets[row];
        let end = code
            .geometry
            .offsets
            .get(row + 1)
            .map_or(self.content.len(), |s| s - 1);
        start
            + self.content[start..end]
                .grapheme_indices(true)
                .nth(col)
                .map_or(end - start, |(at, _)| at)
    }
    pub(super) fn code_scroll(
        &mut self,
        e: &vorkui::ScrollWheelEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(code) = &mut self.code {
            let delta = e.delta.pixel_delta(px(self.line_height));
            let height = self.bounds.map_or(px(0.), |b| b.size.height);
            self.scroll_y = (self.scroll_y - delta.y)
                .max(px(0.))
                .min((px(code.geometry.total()) - height).max(px(0.)));
            self.scroll_x = (self.scroll_x - delta.x).max(px(0.)).min(code.max_width);
            code.reveal = false;
            cx.stop_propagation();
            cx.notify();
        }
    }
    pub(super) fn code_scrollbar_down(
        &mut self,
        e: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(code) = &mut self.code else {
            return false;
        };
        let Some(rail) = code.rail.filter(|b| b.contains(&e.position)) else {
            return false;
        };
        cx.stop_propagation();
        let metrics = Metrics::new(
            self.scroll_y.as_f32(),
            code.geometry.total(),
            rail.size.height.as_f32(),
            rail.size.height.as_f32(),
        );
        if !metrics.scrollable {
            return true;
        }
        let y = (e.position.y - rail.top()).as_f32();
        let offset = if e.position.x >= rail.left() + px(3.)
            && e.position.x <= rail.right() - px(3.)
            && y >= metrics.thumb_top
            && y <= metrics.thumb_top + metrics.thumb_height
        {
            y - metrics.thumb_top
        } else {
            metrics.thumb_height / 2.
        };
        code.drag_offset = Some(offset);
        self.scroll_y = px(metrics.scroll_from_pointer(y, offset));
        code.reveal = false;
        cx.notify();
        true
    }
    pub(super) fn code_scrollbar_move(
        &mut self,
        e: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(code) = &mut self.code else {
            return false;
        };
        let Some(rail) = code.rail else {
            return false;
        };
        let hovered = rail.contains(&e.position);
        if code.hovered != hovered {
            code.hovered = hovered;
            cx.notify();
        }
        if let Some(offset) = code.drag_offset {
            if e.pressed_button != Some(MouseButton::Left) {
                code.drag_offset = None;
                return false;
            }
            let metrics = Metrics::new(
                self.scroll_y.as_f32(),
                code.geometry.total(),
                rail.size.height.as_f32(),
                rail.size.height.as_f32(),
            );
            self.scroll_y =
                px(metrics.scroll_from_pointer((e.position.y - rail.top()).as_f32(), offset));
            code.reveal = false;
            cx.notify();
            return true;
        }
        false
    }
    pub(super) fn code_scrollbar_up(&mut self) {
        if let Some(code) = &mut self.code {
            code.drag_offset = None;
        }
    }
}

// VorkUI resolves an index at a soft boundary to the end of the previous row.
// Keep the clicked/navigation side of that boundary for the caret and IME.
fn line_position(line: &WrappedLine, at: usize, lh: Pixels, upstream: bool) -> Point<Pixels> {
    if !upstream {
        for (row, boundary) in line.wrap_boundaries().iter().enumerate() {
            let glyph = &line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix];
            if glyph.index == at {
                return point(px(0.), lh * (row + 1));
            }
        }
    }
    line.position_for_index(at, lh).unwrap_or_default()
}

fn paint_rail(i: &Input, rail: Bounds<Pixels>, scroll: Pixels, w: &mut Window) {
    let code = i.code.as_ref().unwrap();
    let height = rail.size.height.as_f32();
    let total = code.geometry.total().max(1.);
    let metrics = Metrics::new(scroll.as_f32(), total, height, height);
    w.with_content_mask(Some(ContentMask { bounds: rail }), |w| {
        w.paint_quad(fill(
            Bounds::new(rail.origin, size(px(1.), rail.size.height)),
            vorkspace_ui::theme::content(0.07),
        ));
        if metrics.scrollable {
            w.paint_quad(
                fill(
                    Bounds::new(
                        rail.origin + point(px(3.), px(metrics.thumb_top)),
                        size(px(WIDTH - 6.), px(metrics.thumb_height)),
                    ),
                    vorkspace_ui::theme::content(if code.hovered || code.drag_offset.is_some() {
                        0.38 * 0.88
                    } else {
                        0.30 * 0.72
                    }),
                )
                .corner_radii(px(2.)),
            );
        }
        let cursor_y = code.geometry.row(i.cursor()) as f32
            / code.geometry.offsets.len().max(1) as f32
            * height;
        let mut cursor_color = vorkspace_ui::theme::accent_color();
        cursor_color.a *= if i.focus.is_focused(w) { 1. } else { 0.6 };
        w.paint_quad(fill(
            Bounds::new(
                rail.origin + point(px(0.), px(cursor_y)),
                size(rail.size.width, px(2.)),
            ),
            cursor_color,
        ));
    });
}

pub(super) struct CodeElement {
    pub input: Entity<Input>,
}
pub(super) struct CodePaint {
    lines: Vec<(usize, WrappedLine)>,
    scroll: Point<Pixels>,
    text_bounds: Bounds<Pixels>,
}
fn shape(i: &Input, row: usize, width: Option<Pixels>, w: &mut Window) -> WrappedLine {
    let code = i.code.as_ref().unwrap();
    let start = code.geometry.offsets[row];
    let end = code.geometry.source_end(row, i.content.len());
    let text: SharedString = if let Some(fold) = code.geometry.fold_at(row) {
        format!(
            "{}…{}",
            &i.content[start..fold.from],
            &i.content[fold.to..end]
        )
        .into()
    } else {
        i.content[start..end].to_string().into()
    };
    let base = TextRun {
        len: text.len(),
        font: vorkui::font(vorkspace_ui::fonts::FIXED_FONT),
        color: vorkspace_ui::theme::content(1.),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::new();
    let tokens = &code.analysis.tokens;
    let first = tokens.partition_point(|t| t.to <= start);
    let mut spans = Vec::new();
    for token in tokens.iter().skip(first).take_while(|t| t.from < end) {
        let from = token.from.max(start);
        let to = token.to.min(end);
        let color = vorkspace_ui::theme::syntax_color(token.kind.as_ref());
        if let Some(fold) = code.geometry.fold_at(row) {
            if from < fold.from {
                spans.push((from - start, to.min(fold.from) - start, color));
            }
            if to > fold.to {
                spans.push((
                    code.geometry.display_offset(row, from.max(fold.to)),
                    code.geometry.display_offset(row, to),
                    color,
                ));
            }
        } else {
            spans.push((from - start, to - start, color));
        }
    }
    if let Some(fold) = code.geometry.fold_at(row) {
        spans.push((
            fold.from - start,
            fold.from - start + "…".len(),
            vorkspace_ui::theme::content(0.4),
        ));
    }
    spans.sort_by_key(|s| s.0);
    let mut at = 0;
    for (from, to, color) in spans {
        if from > at {
            runs.push(TextRun {
                len: from - at,
                ..base.clone()
            });
        }
        if to > from {
            runs.push(TextRun {
                len: to - from,
                color,
                ..base.clone()
            });
        }
        at = to;
    }
    if at < text.len() || runs.is_empty() {
        runs.push(TextRun {
            len: text.len() - at,
            ..base
        });
    }
    w.text_system()
        .shape_text(text, px(i.font_size), &runs, width, None)
        .unwrap()
        .remove(0)
}
impl Element for CodeElement {
    type Layout = ();
    type Geometry = CodePaint;
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (w.request_layout(style, [], cx), ())
    }
    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> CodePaint {
        // Measure wrapped block heights only when the document or pane width
        // changes. Short lines use a conservative UTF-8 byte-width bound;
        // offscreen lines do not retain glyph runs.
        self.input.update(cx, |i, _| {
            let code = i.code.as_ref().unwrap();
            let gutter = px(code.geometry.gutter());
            let width = (bounds.size.width - gutter - px(WIDTH + 12.)).max(px(1.));
            if code.layout_width != Some(width) {
                let mut tops = Vec::with_capacity(code.geometry.offsets.len() + 1);
                let mut y = TOP_PADDING;
                let sample = w.text_system().shape_line(
                    "M".into(),
                    px(i.font_size),
                    &[TextRun {
                        len: 1,
                        font: vorkui::font(vorkspace_ui::fonts::FIXED_FONT),
                        color: vorkspace_ui::theme::content(1.),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                for row in 0..code.geometry.offsets.len() {
                    tops.push(y);
                    if code.geometry.hidden(row) {
                        continue;
                    }
                    let start = code.geometry.offsets[row];
                    let end = code
                        .geometry
                        .offsets
                        .get(row + 1)
                        .map_or(i.content.len(), |n| n - 1);
                    let text = &i.content[start..end];
                    let short = !text.contains('\t') && sample.width * text.len() <= width;
                    y += if !code.wrap || short {
                        i.line_height
                    } else {
                        shape(i, row, Some(width), w)
                            .size(i.line_height())
                            .height
                            .as_f32()
                    };
                }
                tops.push(y);
                let code = i.code.as_mut().unwrap();
                code.geometry.tops = Rc::new(tops);
                code.layout_width = Some(width);
            }
        });
        let i = self.input.read(cx);
        let code = i.code.as_ref().unwrap();
        let gutter = px(code.geometry.gutter());
        let text_bounds = Bounds::new(
            bounds.origin + point(gutter, px(0.)),
            size(
                (bounds.size.width - gutter - px(WIDTH + 12.)).max(px(1.)),
                bounds.size.height,
            ),
        );
        let wrap = code.wrap.then_some(text_bounds.size.width);
        let mut scroll = point(i.scroll_x, i.scroll_y);
        if let Some((anchor, within_row)) = code.restore_scroll {
            let row = code.geometry.display_row(anchor);
            let height =
                code.geometry.top(row + 1, i.line_height) - code.geometry.top(row, i.line_height);
            scroll.y =
                px(code.geometry.top(row, i.line_height) + within_row.min(height.max(1.) - 1.));
        } else if code.reveal {
            let row = code.geometry.display_row(i.cursor());
            let caret_line = shape(i, row, wrap, w);
            let p = line_position(
                &caret_line,
                code.geometry.display_offset(row, i.cursor()),
                i.line_height(),
                code.affinity.get() == Some((i.cursor(), true)),
            );
            let y = px(code.geometry.top(row, i.line_height)) + p.y;
            if y < scroll.y {
                scroll.y = y;
            }
            if y + i.line_height() > scroll.y + bounds.size.height {
                scroll.y = y + i.line_height() - bounds.size.height;
            }
            if p.x < scroll.x {
                scroll.x = p.x;
            }
            if p.x + px(8.) > scroll.x + text_bounds.size.width {
                scroll.x = p.x + px(8.) - text_bounds.size.width;
            }
        }
        if code.wrap {
            scroll.x = px(0.);
        }
        scroll.y = scroll
            .y
            .max(px(0.))
            .min((px(code.geometry.total()) - bounds.size.height).max(px(0.)));
        let start = code.geometry.row_at_y(scroll.y.as_f32());
        let end = (code
            .geometry
            .row_at_y((scroll.y + bounds.size.height).as_f32())
            + 2)
        .min(code.geometry.offsets.len());
        let lines = (start..end)
            .filter(|row| !code.geometry.hidden(*row))
            .map(|row| (row, shape(i, row, wrap, w)))
            .collect();
        CodePaint {
            lines,
            scroll,
            text_bounds,
        }
    }
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut CodePaint,
        w: &mut Window,
        cx: &mut App,
    ) {
        let i = self.input.read(cx);
        let code = i.code.as_ref().unwrap();
        let lh = i.line_height();
        // The gutter and scrollbar are controls. Only the text viewport
        // owns the I-beam, including blank space where a click can place the caret.
        if code.drag_offset.is_none() {
            w.cursor_region(state.text_bounds, CursorStyle::IBeam);
        }
        let cursor = i.cursor();
        let selected = i.selection.clone();
        let focused = i.focus.is_focused(w);
        let line_height = i.line_height;
        let code_affinity = code.affinity.get();
        let rail = Bounds::new(
            point(bounds.right() - px(WIDTH), bounds.top()),
            size(px(WIDTH), bounds.size.height),
        );
        paint_rail(i, rail, state.scroll.y, w);
        let content_len = i.content.len();
        let geometry = code.geometry.clone();
        let analysis = code.analysis.clone();
        let search_matches = code.search_matches.clone();
        w.with_content_mask(Some(ContentMask { bounds }), |w| {
            for (row, _) in &state.lines {
                let top = geometry.top(*row, line_height);
                if analysis.folds.iter().any(|f| geometry.row(f.from) == *row) {
                    let arrow: SharedString = if geometry.fold_at(*row).is_some() {
                        "›"
                    } else {
                        "⌄"
                    }
                    .into();
                    let arrow_line = w.text_system().shape_line(
                        arrow,
                        px(12.),
                        &[TextRun {
                            len: if geometry.fold_at(*row).is_some() {
                                "›".len()
                            } else {
                                "⌄".len()
                            },
                            font: vorkui::font(vorkspace_ui::fonts::FIXED_FONT),
                            color: vorkspace_ui::theme::content(0.45),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }],
                        None,
                    );
                    let _ = arrow_line.paint(
                        point(
                            state.text_bounds.left() - px(12.),
                            bounds.top() + px(top) - state.scroll.y,
                        ),
                        lh,
                        TextAlign::Left,
                        None,
                        w,
                        cx,
                    );
                }
                let number: SharedString = (row + 1).to_string().into();
                let len = number.len();
                let line = w.text_system().shape_line(
                    number,
                    px(11.),
                    &[TextRun {
                        len,
                        font: vorkui::font(vorkspace_ui::fonts::FIXED_FONT),
                        color: vorkspace_ui::theme::content(0.3),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                let _ = line.paint(
                    point(
                        state.text_bounds.left() - px(26.) - line.width,
                        bounds.top() + px(top) - state.scroll.y,
                    ),
                    lh,
                    TextAlign::Left,
                    None,
                    w,
                    cx,
                );
            }
        });
        w.with_content_mask(
            Some(ContentMask {
                bounds: state.text_bounds,
            }),
            |w| {
                for (row, line) in &state.lines {
                    let start = geometry.offsets[*row];
                    let top = geometry.top(*row, line_height);
                    let y = bounds.top() + px(top) - state.scroll.y;
                    let x = state.text_bounds.left() - state.scroll.x;
                    if cursor >= start && cursor <= geometry.source_end(*row, content_len) {
                        w.paint_quad(fill(
                            Bounds::new(
                                point(state.text_bounds.left(), y),
                                size(state.text_bounds.size.width, line.size(lh).height),
                            ),
                            vorkspace_ui::theme::content(0.1),
                        ));
                    }
                    let end = geometry.source_end(*row, content_len);
                    let first = search_matches.partition_point(|range| range.end <= start);
                    for range in search_matches[first..]
                        .iter()
                        .take_while(|range| range.start <= end)
                    {
                        let a = geometry
                            .display_offset(*row, range.start)
                            .min(line.byte_len());
                        let b = geometry
                            .display_offset(*row, range.end)
                            .min(line.byte_len());
                        if a < b {
                            let a = line_position(line, a, lh, false);
                            let b = line.position_for_index(b, lh).unwrap_or_default();
                            if a.y == b.y {
                                w.paint_quad(fill(
                                    Bounds::new(
                                        point(x + a.x, y + a.y),
                                        size((b.x - a.x).max(px(2.)), lh),
                                    ),
                                    rgb(0xe2c08d).opacity(0.46),
                                ));
                            }
                        }
                    }
                    let a = geometry
                        .display_offset(*row, selected.start)
                        .min(line.byte_len());
                    let b = geometry
                        .display_offset(*row, selected.end)
                        .min(line.byte_len());
                    if a < b
                        || (selected.start <= start + line.byte_len()
                            && selected.end > start + line.byte_len())
                    {
                        let a = line_position(line, a, lh, false);
                        let b = line.position_for_index(b, lh).unwrap_or_default();
                        let mut sy = a.y;
                        while sy <= b.y {
                            let left = if sy == a.y { a.x } else { px(0.) };
                            let right = if sy == b.y && selected.end <= start + line.byte_len() {
                                b.x
                            } else {
                                state.text_bounds.size.width
                            };
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x + left, y + sy),
                                    size((right - left).max(px(2.)), lh),
                                ),
                                vorkspace_ui::theme::text_selection(),
                            ));
                            sy += lh;
                        }
                    }
                    let _ = line.paint(point(x, y), lh, TextAlign::Left, None, w, cx);
                    if focused
                        && selected.is_empty()
                        && cursor >= start
                        && cursor <= geometry.source_end(*row, content_len)
                    {
                        let p = line_position(
                            line,
                            geometry.display_offset(*row, cursor),
                            lh,
                            code_affinity == Some((cursor, true)),
                        );
                        w.paint_quad(fill(
                            Bounds::new(point(x + p.x, y + p.y), size(px(1.5), lh)),
                            vorkspace_ui::theme::content(1.),
                        ));
                    }
                }
            },
        );
        self.input.update(cx, |i, _| {
            i.bounds = Some(state.text_bounds);
            i.scroll_x = state.scroll.x;
            i.scroll_y = state.scroll.y;
            let code = i.code.as_mut().unwrap();
            code.reveal = false;
            code.rail = Some(rail);
            code.restore_scroll = None;
            for (_, line) in &state.lines {
                code.max_width = code
                    .max_width
                    .max(line.width() - state.text_bounds.size.width + px(20.));
            }
            code.visible = std::mem::take(&mut state.lines);
        });
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod feature_tests {
    use super::*;
    use vorkui::{TestAppContext, WindowBounds, WindowOptions};
    fn editor(cx: &mut TestAppContext) -> vorkui::WindowHandle<Input> {
        cx.update(|cx| {
            bind(cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(500.), px(300.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new_entity(Input::viewer),
            )
            .unwrap()
        })
    }
    #[test]
    fn folds_keep_source_offsets_and_expand_when_search_reveals_hidden_text() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = editor(cx);
        let source = "function hello() {\n  const emoji = '🙂';\n  return emoji;\n}\n";
        window
            .update(cx, |i, _, cx| {
                i.set_text(source.into(), cx);
                i.set_editor_analysis(
                    vorkspace_editor::editor_syntax::analyze("a.js", source).unwrap(),
                    cx,
                );
                i.toggle_fold_row(0, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |i, _, cx| {
                let code = i.code.as_ref().unwrap();
                let fold = code.geometry.folded[0].clone();
                assert_eq!(i.content.as_str(), source);
                assert!(
                    code.geometry.hidden(1) && code.geometry.hidden(2) && code.geometry.hidden(3)
                );
                assert_eq!(i.next(fold.from), fold.to);
                let p = i.code_position(fold.to);
                assert_eq!(i.code_index(p), fold.to);
                i.reload_file(format!("// header\n{}", i.content).into(), true, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |i, _, cx| {
                assert_eq!(
                    i.code.as_ref().unwrap().geometry.folded.len(),
                    1,
                    "a disk refresh that inserts text before a fold keeps it collapsed"
                );
                let at = i.content.find("emoji").unwrap();
                i.select_range(at..at + 5, cx);
                assert!(i.code.as_ref().unwrap().geometry.folded.is_empty());
            })
            .unwrap();
    }
}
