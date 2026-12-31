//! A single working indicator in the compact sidebar. Static counts in the
//! expanded sidebar don't need an animation or their own session registry.
use super::*;
use vorkspace_ui::{radius, status_mark::Status};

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

    pub(super) fn session_failed(&self, id: i64) -> bool {
        self.workspace.unseen_finished.get(&id) == Some(&true)
    }

    pub(super) fn any_unseen_failure(&self) -> bool {
        self.workspace
            .unseen_finished
            .values()
            .any(|failed| *failed)
    }

    /// Everything the logo's underscore shows, most urgent first.
    pub(super) fn work_status(&self, cx: &App) -> (Status, &'static str) {
        let working = self.running_count(cx) > 0
            || self
                .bots
                .as_ref()
                .is_some_and(|bots| bots.read(cx).any_working(cx));
        let (color, label) = if self.any_unseen_failure() {
            (Some(danger()), "Vorkspace, session failed")
        } else if self.pending_home_count() > 0 {
            (Some(warning()), "Vorkspace, needs you")
        } else if working {
            (None, "Vorkspace, working")
        } else if !self.workspace.unseen_finished.is_empty() {
            (Some(success()), "Vorkspace, finished")
        } else {
            (None, "Vorkspace")
        };
        (Status { working, color }, label)
    }

    /// The logo above the sidebar's buttons: `vorkspace_` when it is open and
    /// `v_` when collapsed. It only shows how the work is going.
    pub(super) fn rail_logo(&self, cx: &mut Context<Self>) -> AnyElement {
        let (status, label) = self.work_status(cx);
        // Settings always shows its sidebar open.
        let full = self.workspace.project_rail_open || self.pages.settings.is_some();
        self.status_mark
            .update(cx, |mark, cx| mark.set(status, label, full, cx));
        self.status_mark.clone().into_any_element()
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
                    // The logo above already moves while work runs.
                    .child(vorkspace_ui::fluid::badge(count.to_string(), working()))
                    .on_click(cx.listener(|this, _, _, cx| this.show_task_panel(cx))),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
#[path = "live_agents_tests.rs"]
mod tests;
