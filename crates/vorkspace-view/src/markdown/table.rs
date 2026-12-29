//! Compact columns and a layout-derived horizontal navigation strip.
use super::*;
use vorkui::{
    AvailableSpace, Bounds, Element, ElementId, LayoutId, RenderOnce, ScrollHandle, Style, point,
    relative, size,
};

#[cfg(test)]
mod tests;

const COMPACT_MIN: f32 = 64.;
const PROSE_MIN: f32 = 160.;
const HINT_HEIGHT: f32 = 30.;
const EDGE_TOLERANCE: f32 = 0.5;

pub(super) fn column_widths<'a>(
    rows: impl Iterator<Item = &'a Vec<Vec<InlineRun>>> + Clone,
) -> Arc<[f32]> {
    let count = rows.clone().map(Vec::len).max().unwrap_or(1).max(1);
    let mut widths = vec![COMPACT_MIN; count];
    // Sample the whole table once. Virtual chunks share the same preferred
    // widths, while short labels no longer reserve a prose-sized column.
    for row in rows {
        for (col, cell) in row.iter().enumerate() {
            let chars = runs_text(cell)
                .lines()
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(0);
            widths[col] = widths[col].max((chars as f32 * 6. + 20.).clamp(COMPACT_MIN, 480.));
        }
    }
    widths.into()
}

fn minimum(width: f32) -> f32 {
    width.min(PROSE_MIN)
}

pub(super) fn render(
    row: &MarkdownRow,
    id: SharedString,
    tone: Tone,
    selection: Option<Selection>,
    origin: &Origin,
) -> Table {
    let Part::Table {
        cells,
        columns,
        align,
        header,
        last,
    } = &row.part
    else {
        unreachable!("table renderer requires a table row")
    };
    let minimum = columns.iter().copied().map(minimum).sum();
    // The selection joins cells with tabs and rows with newlines. Count
    // their UTF-8 bytes as we draw instead of re-reading all preceding cells.
    let mut offset = 0;
    let contents = div()
        .w_full()
        .min_w(px(minimum))
        .flex()
        .flex_col()
        // The grid owns its width. Fractional flex distribution inside a row
        // must not inflate the enclosing viewport's scrollable content size.
        .overflow_hidden()
        .children(cells.iter().enumerate().map(|(ix, cells)| {
            offset += usize::from(ix != 0);
            div()
                .w_full()
                .flex()
                .when(ix > 0 || !*header, |d| {
                    d.border_t_1().border_color(content(0.05))
                })
                .children(columns.iter().enumerate().map(|(col, width)| {
                    let cell = cells.get(col).map(Vec::as_slice).unwrap_or_default();
                    let text = runs_text(cell);
                    offset += usize::from(col != 0 && col < cells.len());
                    let start = offset;
                    offset += text.len();
                    let selector = format!("markdown-table-cell-{id}-{ix}-{col}");
                    div()
                        .debug_selector(move || selector.clone())
                        .w(px(*width))
                        .min_w(px(self::minimum(*width)))
                        .flex_grow(*width)
                        .flex_shrink_1()
                        .px(px(10.))
                        .py_2()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .when(*header && ix == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .when(
                            !(*header && ix == 0) && vorkspace_ui::fluid::is_numeric(&text),
                            |d| {
                                d.font_family(vorkspace_ui::fonts::MONO)
                                    .font_features(crate::panel_kit::tabular())
                            },
                        )
                        .when(align.get(col) == Some(&TableAlign::Center), |d| {
                            d.text_center()
                        })
                        .when(align.get(col) == Some(&TableAlign::Right), |d| {
                            d.text_right()
                        })
                        .child(inline_selected(
                            cell,
                            format!("{id}-{ix}-{col}").into(),
                            tone,
                            12.,
                            selection.as_ref().map(|selection| selection.offset(start)),
                            row.infer_file_links,
                            origin,
                        ))
                }))
        }))
        .into_any_element();
    Table {
        id,
        contents,
        minimum,
        header: *header,
        last: *last,
        scroll: None,
    }
}

pub(super) struct Table {
    id: SharedString,
    contents: AnyElement,
    minimum: f32,
    header: bool,
    last: bool,
    scroll: Option<ScrollHandle>,
}
vorkui::component!(Table);

impl RenderOnce for Table {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = self.scroll.unwrap_or_else(|| {
            window
                .use_keyed_state(("markdown-table-scroll", self.id.clone()), cx, |_, _| {
                    ScrollHandle::new()
                })
                .read(cx)
                .clone()
        });
        let viewport_selector = format!("markdown-table-viewport-{}", self.id);
        div()
            .id(self.id.clone())
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_t(px(if self.header { radius::CONTAINER } else { 0. }))
            .rounded_b(px(if self.last { radius::CONTAINER } else { 0. }))
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.06))
            .child(Viewport {
                child: div()
                    .id("table-viewport")
                    .debug_selector(move || viewport_selector.clone())
                    .w_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .track_scroll(&scroll)
                    .child(self.contents),
                minimum: self.minimum,
            })
            .child(OverflowHint {
                id: self.id,
                minimum: self.minimum,
                scroll,
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Directions {
    left: bool,
    right: bool,
}

fn directions(offset: f32, limit: f32) -> Directions {
    let offset = (-offset).clamp(0., limit.max(0.));
    Directions {
        left: offset > EDGE_TOLERANCE,
        right: limit - offset > EDGE_TOLERANCE,
    }
}

fn hint_height(minimum: f32, width: Option<Pixels>) -> f32 {
    if needs_scroll(minimum, width) {
        HINT_HEIGHT
    } else {
        0.
    }
}

fn needs_scroll(minimum: f32, width: Option<Pixels>) -> bool {
    width.is_some_and(|width| minimum - width.as_f32() > EDGE_TOLERANCE)
}

struct Viewport {
    child: Div,
    minimum: f32,
}

impl Element for Viewport {
    type Layout = <Div as Element>::Layout;
    type Geometry = ();

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.child)
    }

    fn request_layout(&mut self, window: &mut Window, cx: &mut App) -> (LayoutId, Self::Layout) {
        self.child.request_layout(window, cx)
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        layout: &mut Self::Layout,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !needs_scroll(self.minimum, Some(bounds.size.width)) {
            // A fitting grid has no scroll range. Flex arithmetic and snapping
            // can otherwise report a few fractional pixels of phantom overflow.
            self.child = std::mem::take(&mut self.child).overflow_hidden();
        }
        self.child.prepaint(bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        layout: &mut Self::Layout,
        geometry: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(bounds, layout, geometry, window, cx);
    }
}

struct OverflowHint {
    id: SharedString,
    minimum: f32,
    scroll: ScrollHandle,
}

impl Element for OverflowHint {
    type Layout = ();
    type Geometry = Option<AnyElement>;

    fn request_layout(&mut self, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.min_size.width = px(0.).into();
        let minimum = self.minimum;
        (
            window.measure_content(style, move |width| {
                size(
                    width.unwrap_or(px(minimum)),
                    px(hint_height(minimum, width)),
                )
            }),
            (),
        )
    }

    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        // The preceding viewport has already placed and clamped its handle for
        // this frame. Never derive the arrows from the previous render's bounds.
        let limit = self.scroll.max_offset().x.as_f32();
        if bounds.size.height <= px(0.) || limit <= EDGE_TOLERANCE {
            return None;
        }
        let arrows = directions(self.scroll.offset().x.as_f32(), limit);
        let label = match (arrows.left, arrows.right) {
            (false, true) => "More columns to the right",
            (true, false) => "More columns to the left",
            _ => "More columns on both sides",
        };
        let hidden_direction = match (arrows.left, arrows.right) {
            (false, true) => "right",
            (true, false) => "left",
            _ => "both",
        };
        let label_selector = format!("markdown-table-more-{hidden_direction}-{}", self.id);
        let id = self.id.clone();
        let button = |left: bool| {
            let enabled = if left { arrows.left } else { arrows.right };
            let direction = if left { "left" } else { "right" };
            let selector = format!("markdown-table-scroll-{direction}-{id}");
            let scroll = self.scroll.clone();
            crate::controls::button(
                SharedString::from(selector.clone()),
                format!("Scroll table {direction} to reveal more columns"),
                enabled,
            )
            .debug_selector(move || selector.clone())
            .size(px(28.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::CONTROL))
            .text_color(content(if enabled { 0.85 } else { 0.24 }))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            })
            .child(icon(
                if left {
                    "chevron-left"
                } else {
                    "chevron-right"
                },
                15.,
            ))
            .on_click(move |_, window, cx| {
                if enabled {
                    let page = (scroll.bounds().size.width * 0.8).max(px(64.));
                    let current = scroll.offset();
                    let next = (current.x + if left { page } else { -page })
                        .clamp(-scroll.max_offset().x, px(0.));
                    scroll.set_offset(point(next, current.y));
                    window.refresh();
                }
                cx.stop_propagation();
            })
        };
        let selector = format!("markdown-table-overflow-{}", self.id);
        let mut hint = div()
            .debug_selector(move || selector.clone())
            .w_full()
            .h(px(HINT_HEIGHT))
            .flex()
            .items_center()
            .gap_1()
            .px(px(4.))
            .border_t_1()
            .border_color(content(0.09))
            .bg(content(0.025))
            .child(button(true))
            .child(
                div()
                    .debug_selector(move || label_selector.clone())
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_center()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.72))
                    .child(label),
            )
            .child(button(false))
            .into_any_element();
        hint.layout_as_root(
            size(
                AvailableSpace::Definite(bounds.size.width),
                AvailableSpace::Definite(bounds.size.height),
            ),
            window,
            cx,
        );
        hint.prepaint_at(bounds.origin, window, cx);
        Some(hint)
    }

    fn paint(
        &mut self,
        _: Bounds<Pixels>,
        _: &mut (),
        hint: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(hint) = hint {
            hint.paint(window, cx)
        }
    }
}
