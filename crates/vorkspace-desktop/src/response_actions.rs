use crate::popover::AnchorSlot;
use vorkspace_core::{agent::AccessMode, response::Target, transcript::Row};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{Role, SharedString, div, prelude::*, px};

pub(crate) enum Request {
    QuoteSelection { text: String },
    RecallPrompt { turn: usize },
    Target { turn: usize, anchor: AnchorSlot },
}
#[derive(Clone)]
pub(crate) struct Transfer {
    pub target: Target,
    pub from: String,
    pub session: i64,
    /// Saved rows that come before `history`, which may be a recent window.
    pub origin: usize,
    pub history: std::sync::Arc<Vec<Row>>,
    pub end: usize,
    pub cwd: String,
    pub title: String,
    pub access: AccessMode,
}
pub(crate) fn button(
    turn: usize,
    action: &'static str,
    label: impl Into<SharedString>,
    glyph: &'static str,
    active: bool,
) -> vorkui::Div {
    vorkspace_ui::theme::keyboard_reachable(div().id((action, turn)), true)
        .role(Role::Button)
        .aria_label(label.into())
        .group("response-action")
        .flex_shrink_0()
        .size(px(22.))
        .p(px(4.))
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .text_color(content(if active { 0.7 } else { 0.4 }))
        .when(active, |d| d.bg(content(0.08)))
        .hover(|s| {
            s.bg(vorkspace_ui::fluid::hover(0.08))
                .text_color(content(0.7))
        })
        .on_mouse_down(vorkui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            icon(glyph, 14.)
                .text_color(content(if active { 0.7 } else { 0.4 }))
                .group_hover("response-action", |s| s.text_color(content(0.7))),
        )
}
