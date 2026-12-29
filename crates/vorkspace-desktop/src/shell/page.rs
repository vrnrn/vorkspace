//! Geometry and typography shared by Home, Analytics, Tasks and Sessions.
use super::*;
use crate::controls::button;
use vorkspace_ui::radius;
use vorkui::Div;

const MAX_WIDTH: f32 = 1160.;
pub(super) const GAP: f32 = 16.;
pub(super) const SPLIT_WIDTH: f32 = 748.;
const CARD_PADDING: f32 = 20.;

pub(super) fn card_content_width(width: f32) -> f32 {
    // The border and padding both sit inside the card.
    (width - 2. * (CARD_PADDING + 1.)).max(0.)
}

fn gutter(width: f32) -> f32 {
    if width < 690. { 16. } else { 32. }
}

pub(super) fn inner_width(width: f32) -> f32 {
    (width - 2. * gutter(width)).clamp(0., MAX_WIDTH)
}

pub(super) fn surface(
    id: &'static str,
    label: &'static str,
    width: f32,
    scroll: &ScrollHandle,
) -> Div {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Group)
        .aria_label(label)
        .size_full()
        .min_w_0()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .reveal_focus()
        .bg(pane_fill())
        .text_color(content(0.9))
        .text_size(px(14.))
        .px(px(gutter(width)))
}

pub(super) fn page_frame(width: f32) -> Div {
    // A definite preferred width lets the layout engine size the page
    // without probing every nested card for its intrinsic width. The
    // percentage cap still follows the available space during a resize.
    div()
        .w(px(MAX_WIDTH))
        .max_w_full()
        .min_w_0()
        .mx_auto()
        .pt(px(gutter(width)))
        .pb(px(48.))
}

pub(super) fn heading(label: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_size(px(24.))
        .line_height(px(32.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(1.))
        .child(label.into())
}

pub(super) fn card() -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .p(px(CARD_PADDING))
        .rounded(px(radius::SURFACE))
        .bg(content(0.05))
        .border_1()
        .border_color(content(0.05))
        .text_color(content(0.95))
        .text_size(px(14.))
        .line_height(px(20.))
}
pub(super) fn title(label: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(16.))
        .line_height(px(22.))
        .child(label)
}
pub(super) fn row() -> Div {
    div().flex().items_center().min_w_0().gap(px(8.))
}
/// Leave the same room for a plain section title and for a button or
/// segmented control, so adjacent dashboard titles share a baseline.
pub(super) fn card_header() -> Div {
    row().min_h(px(26.)).justify_between().flex_wrap()
}
pub(super) fn stack(gap: f32) -> Div {
    div().flex().flex_col().min_w_0().gap(px(gap))
}
pub(super) fn quiet(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_color(content(0.65))
        .text_size(px(12.))
        .line_height(px(18.))
        .child(text.into())
}
pub(super) fn link(id: impl Into<vorkui::ElementId>, label: impl Into<SharedString>) -> Div {
    button(id, label, true)
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .min_h(px(24.))
        .line_height(px(20.))
        .text_color(content(0.7))
        .cursor_pointer()
        .hover(|d| d.text_color(content(1.)))
}
