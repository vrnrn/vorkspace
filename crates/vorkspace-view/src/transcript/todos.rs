//! To-do steps, drawn alike above the message box and in the chat.
use super::row_bodies::{GUTTER, gutter_line};
use vorkspace_core::tool::{TodoState, Todos};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Div, FontWeight, Role, div, prelude::*, px};

pub fn todo_items(todos: &Todos) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(todos.items.iter().enumerate().map(|(ix, item)| {
            let (glyph, color, ink) = match item.state {
                TodoState::Done => ("check-circle", success(), content(0.4)),
                TodoState::Active => ("circle-dot", accent_color(), content(1.)),
                TodoState::Pending => ("circle", content(0.4), content(0.6)),
            };
            div()
                .debug_selector(move || format!("todo-item-{ix}"))
                .w_full()
                .min_w_0()
                .flex()
                .gap_2()
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(ink)
                .child(
                    icon(glyph, 14.)
                        .mt(px(2.))
                        .flex_shrink_0()
                        .text_color(color),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .when(item.state == TodoState::Active, |d| {
                            d.font_weight(FontWeight::MEDIUM)
                        })
                        .when(item.state == TodoState::Done, |d| d.line_through())
                        .child(item.text.clone()),
                )
        }))
}

/// A list the chat keeps after it leaves the message box.
pub(super) fn settled(todos: &Todos) -> AnyElement {
    let (done, total) = (todos.done(), todos.items.len());
    div()
        .debug_selector(|| "settled-todos".into())
        .role(Role::Group)
        .aria_label(format!("To-do list, {done} of {total} done"))
        .w_full()
        .pt_1()
        .pb_2()
        .child(
            div()
                .h(px(28.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(14.))
                .child(icon("list-todo", 14.).text_color(content(0.55)))
                .child(div().font_weight(FontWeight::MEDIUM).child("To-do"))
                .child(
                    div()
                        .text_color(content(0.5))
                        .child(format!("{done}/{total}")),
                ),
        )
        .child(
            div()
                .relative()
                .pl(px(GUTTER))
                .py_1()
                .child(gutter_line(0., None, content(0.14)))
                .child(todo_items(todos)),
        )
        .into_any_element()
}
