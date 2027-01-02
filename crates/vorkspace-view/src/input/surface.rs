use super::*;
use std::{cell::RefCell, rc::Rc};
use vorkspace_ui::theme;

impl Render for Input {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = self
            .events(cx)
            .w_full()
            .min_w_0()
            .relative()
            .role(if self.single_line {
                Role::TextInput
            } else {
                Role::MultilineTextInput
            })
            .aria_label(&self.label);
        if self.code.is_some() {
            return field
                .h_full()
                .min_h_0()
                .child(code::CodeElement { input: cx.entity() });
        }
        field
            .cursor(CursorStyle::IBeam)
            .flex_shrink_0()
            .when_some(self.prompt_suggestion.as_ref(), |d, hint| {
                d.aria_description(format!(
                    "Suggested prompt. “{hint}”\nPress Tab or Right Arrow to insert it, or Escape to dismiss."
                ))
            })
            .when(!self.content.is_empty(), |d| {
                d.aria_value(self.content.as_str())
            })
            .child(Field(cx.entity()))
    }
}

impl Input {
    fn display_at(&self, byte: usize) -> usize {
        self.command_layout()
            .map_or(byte, |command| command.to_display(byte))
    }
    fn source_at(&self, display: usize) -> usize {
        self.clip_offset(
            self.command_layout()
                .map_or(display, |command| command.to_source(display)),
        )
    }
    pub(super) fn position(&self, at: usize) -> Point<Pixels> {
        if self.code.is_some() {
            return self.code_position(at);
        }
        let mut at = self.display_at(at);
        let mut top = px(0.);
        for line in self.lines.iter() {
            if at <= line.byte_len() {
                return point(px(0.), top)
                    + line
                        .position_for_index(at, self.line_height())
                        .unwrap_or_default();
            }
            at -= line.byte_len() + 1;
            top += line.size(self.line_height()).height;
        }
        point(px(0.), top)
    }
    pub(super) fn index(&self, mut p: Point<Pixels>) -> usize {
        if self.code.is_some() {
            return self.code_index(p);
        }
        let mut start = 0;
        for line in self.lines.iter() {
            let height = line.size(self.line_height()).height;
            if p.y < height {
                let i = line
                    .closest_index_for_position(p, self.line_height())
                    .unwrap_or_else(|i| i);
                return self.source_at(start + i);
            }
            start += line.byte_len() + 1;
            p.y -= height;
        }
        self.content.len()
    }
    fn origin(&self, bounds: Bounds<Pixels>) -> Point<Pixels> {
        let mut origin = bounds.origin - point(self.scroll_x, self.scroll_y);
        if self.centered
            && let Some(line) = self.lines.first()
        {
            origin.x += ((bounds.size.width - line.width()) * 0.5).max(px(0.));
        }
        origin
    }
    pub(super) fn mouse_index(&self, position: Point<Pixels>) -> usize {
        self.bounds
            .map_or(0, |bounds| self.index(position - self.origin(bounds)))
    }
    pub(super) fn range_bounds(
        &self,
        bytes: Range<usize>,
        bounds: Bounds<Pixels>,
    ) -> Bounds<Pixels> {
        let start = self.origin(bounds) + self.position(bytes.start);
        let end = self.origin(bounds) + self.position(bytes.end);
        let right = if start.y == end.y {
            end.x
        } else {
            bounds.right()
        };
        Bounds::new(
            start,
            size((right - start.x).max(px(1.)), self.line_height()),
        )
    }
    pub fn selection_anchor(&self) -> Option<Bounds<Pixels>> {
        let bounds = self.bounds?;
        if self.selection.is_empty() {
            return None;
        }
        let anchor = self
            .range_bounds(self.selection.clone(), bounds)
            .intersect(&bounds);
        (!anchor.is_empty()).then_some(anchor)
    }
    fn runs(&self, text: &str, style: &vorkui::TextStyle) -> Vec<TextRun> {
        let mode = self.command_layout();
        let mut spans = vec![];
        for range in &self.highlights {
            if range.end <= self.content.len() {
                spans.push((
                    self.display_at(range.start)..self.display_at(range.end),
                    theme::accent_color(),
                ));
            }
        }
        if let Some(command) = mode {
            spans.push((command.name_range(), command.mode.color()));
        }
        let marked = self
            .marked
            .as_ref()
            .map(|r| self.display_at(r.start)..self.display_at(r.end));
        let mut cuts = vec![0, text.len()];
        for (range, _) in &spans {
            cuts.extend([range.start, range.end]);
        }
        if let Some(range) = &marked {
            cuts.extend([range.start, range.end]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let font = style.font();
        let normal = self.text_color(self.content.is_empty(), style.color);
        cuts.windows(2)
            .map(|pair| {
                let start = pair[0];
                let color = spans
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains(&start))
                    .map_or(normal, |(_, color)| *color);
                let underline = marked
                    .as_ref()
                    .is_some_and(|r| r.contains(&start))
                    .then(|| vorkui::UnderlineStyle {
                        thickness: px(1.),
                        ..Default::default()
                    });
                TextRun {
                    font: font.clone(),
                    len: pair[1] - start,
                    color,
                    underline,
                    ..Default::default()
                }
            })
            .collect()
    }
    fn arrange(&mut self, bounds: Bounds<Pixels>, lines: Vec<WrappedLine>) {
        self.bounds = Some(bounds);
        self.lines = Rc::new(lines);
        self.height = bounds.size.height.0;
        if self.content.is_empty() {
            self.scroll_x = px(0.);
            self.scroll_y = px(0.);
            return;
        }
        let caret = self.position(self.cursor());
        if self.single_line {
            self.scroll_y = px(0.);
            // A shorter replacement or wider field can leave the old
            // offset beyond the end of the text, hiding the entire value.
            let line_end = self.lines.first().map_or(px(0.), |line| line.width());
            let available = (bounds.size.width - px(2.)).max(px(0.));
            self.scroll_x = self
                .scroll_x
                .min(caret.x)
                .min(line_end - available)
                .max(caret.x - available)
                .max(px(0.));
        } else {
            let total = self.lines.iter().fold(px(0.), |height, line| {
                height + line.size(self.line_height()).height
            });
            if !self.manual_scroll {
                self.scroll_y = self
                    .scroll_y
                    .min(caret.y)
                    .max(caret.y + self.line_height() - bounds.size.height);
            }
            self.scroll_y = self
                .scroll_y
                .clamp(px(0.), (total - bounds.size.height).max(px(0.)));
        }
    }
}

struct Field(Entity<Input>);
struct Shaping {
    text: SharedString,
    runs: Vec<TextRun>,
    engine: Rc<vorkui::WindowTextSystem>,
    em: Pixels,
    height: Pixels,
    min: Pixels,
    max: Pixels,
    wrap: bool,
    width: Option<Pixels>,
    result: Option<Size<Pixels>>,
    lines: Vec<WrappedLine>,
}
impl Shaping {
    fn fit(&mut self, available: Option<Pixels>) -> Size<Pixels> {
        let width = available.filter(|_| self.wrap);
        if self.width == width
            && let Some(result) = self.result
        {
            return result;
        }
        self.width = width;
        self.lines = self
            .engine
            .shape_text(self.text.clone(), self.em, &self.runs, width, None)
            .unwrap_or_default();
        let mut extent = size(px(0.), px(0.));
        for line in self.lines.iter() {
            let line = line.size(self.height);
            extent.width = extent.width.max(line.width);
            extent.height += line.height;
        }
        extent.height = extent.height.clamp(self.min, self.max);
        self.result = Some(extent);
        extent
    }
}
impl Element for Field {
    type Layout = Rc<RefCell<Shaping>>;
    type Geometry = Option<vorkui::AnyElement>;
    fn request_layout(&mut self, w: &mut Window, cx: &mut App) -> (LayoutId, Self::Layout) {
        let i = self.0.read(cx);
        let text = i.display_text().0;
        let plan = Rc::new(RefCell::new(Shaping {
            runs: i.runs(&text, &w.text_style()),
            text,
            engine: w.text_system().clone(),
            em: px(i.font_size),
            height: i.line_height(),
            min: px(i.min_height),
            max: px(i.max_height),
            wrap: !i.single_line,
            width: None,
            result: None,
            lines: vec![],
        }));
        let fit = plan.clone();
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let id = w.measure_content(style, move |width| fit.borrow_mut().fit(width));
        (id, plan)
    }
    fn prepaint(
        &mut self,
        b: Bounds<Pixels>,
        data: &mut Self::Layout,
        w: &mut Window,
        cx: &mut App,
    ) -> Self::Geometry {
        let mut plan = data.borrow_mut();
        plan.fit(Some(b.size.width));
        let lines = std::mem::take(&mut plan.lines);
        self.0.update(cx, |i, _| i.arrange(b, lines));
        let i = self.0.read(cx);
        let command = i.command_layout()?;
        let side = px(i.font_size);
        let slot = i.lines.first()?.x_for_index(command.icon_range().end);
        let origin = i.origin(b) + point((slot - side) * 0.5, (i.line_height() - side) * 0.5);
        let mut icon = theme::icon(command.mode.icon(), side.0)
            .text_color(command.mode.color())
            .into_any_element();
        icon.layout_as_root(
            size(
                vorkui::AvailableSpace::Definite(side),
                vorkui::AvailableSpace::Definite(side),
            ),
            w,
            cx,
        );
        icon.prepaint_at(origin, w, cx);
        Some(icon)
    }
    fn paint(
        &mut self,
        b: Bounds<Pixels>,
        _: &mut Self::Layout,
        icon: &mut Self::Geometry,
        w: &mut Window,
        cx: &mut App,
    ) {
        let i = self.0.read(cx);
        w.handle_input(&i.focus, ElementInputHandler::new(b, self.0.clone()), cx);
        let focus = i.focus.is_focused(w);
        let caret = (focus && i.selection.is_empty() && !i.read_only)
            .then(|| i.range_bounds(i.selection.clone(), b));
        let selected = i.display_at(i.selection.start)..i.display_at(i.selection.end);
        let lines = i.lines.clone();
        let origin = i.origin(b);
        let lh = i.line_height();
        let ink = i.ink.unwrap_or_else(|| content(1.));
        w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
            let mut y = origin.y;
            let mut byte = 0;
            for line in lines.iter() {
                if y >= b.bottom() {
                    break;
                }
                if y + line.size(lh).height > b.top() {
                    if !selected.is_empty() {
                        for (n, row) in line.visual_rows().enumerate() {
                            let a = selected.start.max(byte + row.start);
                            let end = selected.end.min(byte + row.end);
                            if a >= end {
                                continue;
                            }
                            let x =
                                origin.x + line.x_for_index(a - byte) - line.x_for_index(row.start);
                            let pos = point(x, y + lh * n as f32);
                            let rect = Bounds::new(
                                pos,
                                size(
                                    line.x_for_index(end - byte) - line.x_for_index(a - byte),
                                    lh,
                                ),
                            );
                            let mut color = theme::accent_color();
                            color.a = if focus { 0.32 } else { 0.17 };
                            w.paint_quad(fill(rect, color));
                        }
                    }
                    let _ = line.paint(point(origin.x, y), lh, TextAlign::Left, None, w, cx);
                }
                y += line.size(lh).height;
                byte += line.byte_len() + 1;
            }
            if let Some(icon) = icon {
                icon.paint(w, cx);
            }
            if let Some(rect) = caret {
                w.paint_quad(fill(rect, ink));
            }
        });
    }
}
