//! Compact notifications retain the distorted glass of small menus.
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{Div, canvas, div, prelude::*, px};

pub(crate) fn backdrop(radius: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let quad = vorkui::fill(bounds, content(0.02))
                .effect(notification_glass(window.scale_factor()));
            window.paint_quad(quad.corner_radii(px(radius)));
        },
    )
    .absolute()
    .size_full()
}
pub(crate) fn glass_frame() -> Div {
    div()
        .relative()
        .w(px(340.))
        .max_w_full()
        .overflow_hidden()
        .rounded(px(radius::SURFACE))
        .border_1()
        .border_color(content(0.1))
        .text_color(content(1.))
        .shadow_lg()
        .child(backdrop(radius::SURFACE))
}

/// The icon or status badge identifies the alert. Keep the glass and
/// hairline continuous along the leading edge.
pub(crate) fn toast_frame() -> Div {
    glass_frame()
        .w_full()
        .occlude()
        .border_color(content(0.14))
        .bg(content(0.1))
}
