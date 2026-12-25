//! The agent's own to-do list, pinned above the message box while it is current.
use super::*;

impl Conversation {
    /// What a task is doing, for rows and cards outside its own chat.
    pub(crate) fn progress_line(&self, cx: &vorkui::App) -> String {
        let transcript = self.transcript.read(cx);
        transcript
            .todos()
            .and_then(|todos| Some(todos.current()?.text.clone()))
            .or_else(|| transcript.activity())
            .unwrap_or_default()
    }

    /// Finished and total steps of the current list.
    pub(crate) fn progress_steps(&self, cx: &vorkui::App) -> Option<(usize, usize)> {
        let todos = self.transcript.read(cx).todos()?;
        Some((todos.done(), todos.items.len()))
    }

    pub(super) fn todo_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let todos = self.transcript.read(cx).todos()?.clone();
        let done = todos.done();
        let total = todos.items.len();
        let collapsed = self.todos_collapsed;
        let title = if todos.finished() {
            "All steps done".to_owned()
        } else if collapsed {
            todos
                .current()
                .map(|item| item.text.clone())
                .unwrap_or_default()
        } else {
            "To-do".to_owned()
        };
        Some(
            div()
                .id("todo-card")
                .debug_selector(|| "todo-card".into())
                .role(Role::Group)
                .aria_label(format!("To-do list, {done} of {total} done"))
                .mb(px(6.))
                .rounded(px(radius::CONTAINER))
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.03))
                .flex()
                .flex_col()
                .child(
                    div()
                        .id("todo-card-toggle")
                        .debug_selector(|| "todo-card-toggle".into())
                        .role(Role::Button)
                        .map(vorkspace_ui::theme::tab_reachable)
                        .aria_label(if collapsed {
                            "Show the to-do list"
                        } else {
                            "Hide the to-do list"
                        })
                        .aria_expanded(!collapsed)
                        .h(px(32.))
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .cursor_pointer()
                        .hover(|s| s.text_color(content(0.9)))
                        .child(icon("list-todo", 14.).flex_shrink_0())
                        .child(div().min_w_0().flex_1().truncate().child(title))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_features(crate::panel_kit::tabular())
                                .child(format!("{done}/{total}")),
                        )
                        .child(icon(
                            if collapsed {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            12.,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.todos_collapsed = !this.todos_collapsed;
                            cx.notify();
                        })),
                )
                .when(!collapsed, |d| {
                    d.child(
                        div()
                            .id("todo-card-items")
                            .max_h(px(220.))
                            .overflow_y_scroll()
                            .px_3()
                            .pb(px(10.))
                            .child(crate::transcript::todo_items(&todos)),
                    )
                })
                .into_any_element(),
        )
    }
}
