//! A single working indicator in the compact sidebar. Static counts in the
//! expanded sidebar don't need an animation or their own session registry.
use super::*;
use vorkspace_ui::{radius, session_mark::ProgressDots};

impl Shell {
    fn running_count(&self, cx: &App) -> usize {
        self.sessions
            .iter()
            .filter(|(id, view)| {
                let chat = view.peek(cx);
                !self.deleting.contains(id) && chat.responding() && !chat.needs_approval()
            })
            .count()
    }

    pub(super) fn live_agents_preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.workspace.preferences.working_agents {
            return None;
        }
        let count = self.running_count(cx);
        if count == 0 {
            return None;
        }
        Some(
            div()
                .debug_selector(|| "sidebar-activity-card".into())
                .w_full()
                .px_2()
                .pb_2()
                .flex()
                .justify_center()
                .child(
                    crate::controls::button(
                        "compact-working",
                        format!(
                            "{count} working {}. Show sessions",
                            if count == 1 { "session" } else { "sessions" }
                        ),
                        true,
                    )
                    .debug_selector(|| "compact-working".into())
                    .size(px(32.))
                    .rounded(px(radius::CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
                    .child(ProgressDots)
                    .on_click(cx.listener(|this, _, _, cx| this.show_task_panel(cx))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "live_agents_tests.rs"]
mod tests;
