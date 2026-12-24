//! Spacing, typography and controls for compact native pages.
use vorkspace_ui::radius;
use vorkspace_ui::theme::content;
use vorkui::{
    Div, ElementId, FocusHandle, FontWeight, Hsla, IntoElement, Role, SharedString, div,
    prelude::*, px,
};

pub(crate) const TOOLBAR_HEIGHT: f32 = 36.;
pub(crate) const CONTROL_HEIGHT: f32 = 28.;
pub(crate) const ICON_SIZE: f32 = 14.;
pub(crate) const LABEL_SIZE: f32 = 13.;
pub(crate) const LABEL_LINE: f32 = 20.;
pub(crate) const META_SIZE: f32 = 12.;
pub(crate) const META_LINE: f32 = 18.;

pub(crate) fn divider() -> Hsla {
    content(0.10)
}

pub(crate) fn secondary_ink() -> Hsla {
    content(0.60)
}

pub(crate) fn toolbar() -> Div {
    div()
        .h(px(TOOLBAR_HEIGHT))
        .px(px(8.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.))
        .border_b_1()
        .border_color(divider())
}

pub(crate) fn field_frame() -> Div {
    div()
        .h(px(CONTROL_HEIGHT))
        .min_w_0()
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(radius::CONTROL))
        .bg(content(0.05))
        .text_color(secondary_ink())
}

/// Filters blend into their toolbar until the text field owns focus.
pub(crate) fn search_frame(focus: &FocusHandle) -> Div {
    field_frame()
        .bg(content(0.))
        .track_focus(focus)
        .focus(|style| style.bg(content(0.05)))
}

pub(crate) fn row(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Div {
    super::button(id, label, true)
        .min_w_0()
        .px(px(8.))
        .py(px(8.))
        .rounded(px(radius::CONTROL))
        .border_1()
        .border_color(content(0.))
        .cursor_pointer()
        .when(selected, |d| d.bg(content(0.10)))
        .when(!selected, |d| {
            d.hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
        })
}

pub(crate) fn label() -> Div {
    div()
        .text_size(px(LABEL_SIZE))
        .line_height(px(LABEL_LINE))
        .text_color(content(1.))
}

pub(crate) fn meta() -> Div {
    div()
        .text_size(px(META_SIZE))
        .line_height(px(META_LINE))
        .text_color(secondary_ink())
}

pub(crate) fn empty(
    icon: impl IntoElement,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> Div {
    let detail = detail.into();
    div()
        .size_full()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(16.))
        .gap(px(4.))
        .text_center()
        .text_color(secondary_ink())
        .child(
            vorkspace_ui::fluid::empty_mark(
                div()
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon),
                48.,
            )
            .mb(px(8.)),
        )
        .child(label().font_weight(FontWeight::MEDIUM).child(title.into()))
        .when(!detail.is_empty(), |d| {
            d.child(meta().max_w(px(360.)).child(detail))
        })
}

pub(crate) fn action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Div {
    super::button(id, label, enabled)
        .aria_disabled(!enabled)
        .h(px(CONTROL_HEIGHT))
        .px(px(8.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .rounded(px(radius::CONTROL))
        .border_1()
        .border_color(content(0.))
        .text_size(px(LABEL_SIZE))
        .line_height(px(LABEL_LINE))
        .text_color(content(0.8))
        .whitespace_nowrap()
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| {
                s.bg(vorkspace_ui::fluid::hover(0.05))
                    .text_color(content(1.))
            })
        })
        .when(!enabled, |d| d.opacity(0.4))
}

pub(crate) fn icon_action(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
) -> Div {
    let label = label.into();
    action(id, label.clone(), enabled)
        .size(px(CONTROL_HEIGHT))
        .px_0()
        .tooltip(move |_, cx| cx.new_entity(|_| super::Tooltip(label.clone())).into())
}

pub(crate) fn secondary(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    danger: bool,
    disabled: bool,
) -> Div {
    super::secondary_button(id, label, danger, disabled)
        .aria_disabled(disabled)
        .h(px(CONTROL_HEIGHT))
        .px(px(12.))
        .py_0()
        .gap(px(4.))
        .rounded(px(radius::CONTROL))
        .text_size(px(LABEL_SIZE))
        .line_height(px(LABEL_LINE))
}

pub(crate) fn tab(id: impl Into<ElementId>, label: impl Into<SharedString>, selected: bool) -> Div {
    super::button(id, label, true)
        .role(Role::Tab)
        .aria_selected(selected)
        .h_full()
        .flex()
        .items_center()
        .mr(px(16.))
        .border_b_2()
        .border_color(if selected { content(0.95) } else { content(0.) })
        .text_size(px(LABEL_SIZE))
        .line_height(px(LABEL_LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if selected {
            content(1.)
        } else {
            secondary_ink()
        })
        .cursor_pointer()
        .hover(|style| style.text_color(content(1.)))
}
