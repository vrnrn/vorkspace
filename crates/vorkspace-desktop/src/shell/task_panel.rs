//! The right panel: tasks of the Bot in view, or the user's own, and the Bot's documents.
use super::*;
use vorkspace_ui::radius;

const WIDTH: f32 = 300.;
/// The toggle keeps this place whether the panel or the tabs hold it.
const BUTTON: f32 = 24.;
const EDGE: f32 = 8.;
/// Docking leaves the chat at least this much room. Below it, the panel floats.
const DOCKED_CHAT: f32 = 480.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PanelTab {
    #[default]
    Tasks,
    Documents,
}

#[derive(Default)]
pub(super) struct TaskPanelState {
    tab: PanelTab,
    /// Shown over the chat because the window is too narrow to dock it.
    pub(super) floating: bool,
    /// The docked width the measured pane area was painted beside.
    pub(super) painted: f32,
}

impl Shell {
    /// The Bot whose work the panel lists. A Bot's task keeps its Bot in view.
    pub(super) fn task_scope(&self, cx: &App) -> Option<String> {
        if !self.workspace.preferences.bots {
            return None;
        }
        self.workspace
            .active
            .and_then(|id| self.workspace.session_for_pane(id))
            .and_then(|id| self.task_owner(id, cx))
            .or_else(|| self.workspace_bot_context())
    }

    pub(super) fn task_owner(&self, session: i64, cx: &App) -> Option<String> {
        self.app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .task_owner(session)
            .filter(|_| self.workspace.preferences.bots)
            .map(str::to_owned)
    }

    fn task_panel_fits(&self) -> bool {
        // Panes beside each other need their own minimum before the panel.
        let panes = self.workspace.active_tab().map_or(0., |tab| {
            self.workspace.layout(tab).minimum_width(MIN_CHAT_WIDTH)
        });
        self.window.viewport_width - self.classic_rail_width() - self.docked_sidebar_width() - WIDTH
            >= panes.max(DOCKED_CHAT)
    }

    /// Room the title row keeps for the button while the panel is away.
    pub(super) fn task_panel_button_width(&self) -> f32 {
        if self.docked_task_panel_width() > 0. {
            0.
        } else {
            BUTTON + EDGE
        }
    }

    pub(super) fn docked_task_panel_width(&self) -> f32 {
        if self.workspace.task_panel_open && self.pages.settings.is_none() && self.task_panel_fits()
        {
            WIDTH
        } else {
            0.
        }
    }

    fn task_panel_floating(&self) -> bool {
        self.task_panel.floating && self.pages.settings.is_none() && !self.task_panel_fits()
    }

    pub(super) fn task_panel_visible(&self) -> bool {
        self.docked_task_panel_width() > 0. || self.task_panel_floating()
    }

    pub(super) fn show_task_panel(&mut self, cx: &mut Context<Self>) {
        if !self.task_panel_visible() {
            self.toggle_task_panel(cx);
        }
    }

    pub(super) fn toggle_task_panel(&mut self, cx: &mut Context<Self>) {
        if self.task_panel_fits() {
            self.task_panel.floating = false;
            self.workspace.task_panel_open = !self.workspace.task_panel_open;
            self.publish_layout(cx);
        } else {
            self.task_panel.floating = !self.task_panel.floating;
            self.invalidate_chrome(cx);
        }
        cx.notify();
    }

    /// Dismiss the floating panel. A docked one is part of the layout.
    pub(super) fn dismiss_task_panel(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.task_panel_floating() {
            return false;
        }
        self.toggle_task_panel(cx);
        true
    }

    /// The sidebar's Tasks entry: a blank task beside the user's own list.
    pub(super) fn open_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.task_panel.tab = PanelTab::Tasks;
        self.leave_settings(window, cx);
        self.show_task_panel(cx);
        let blank = self.directory.ordered().iter().copied().find(|id| {
            let session = self.session_metadata(*id, cx);
            session.summary.cwd == self.workspace.project
                && !session.summary.archived
                && !session.summary.has_messages
                && !session.busy
                && self.workspace.tab_of(*id).is_some()
                && self.task_owner(*id, cx).is_none()
        });
        match blank {
            Some(id) => self.open(id, window, cx),
            None => self.create(self.default_kind(), cx),
        }
    }

    /// The entry in the left sidebar. It reads like a Bot, but holds the
    /// tasks the user started without one.
    pub(super) fn rail_tasks_entry(&self, cx: &mut Context<Self>) -> AnyElement {
        let own: Vec<_> = self
            .sidebar_session_ids(cx)
            .into_iter()
            .filter(|id| self.task_owner(*id, cx).is_none())
            .collect();
        let working = own
            .iter()
            .filter(|id| {
                let session = self.session_metadata(**id, cx);
                session.responding() || session.needs_approval()
            })
            .count();
        let unread = own
            .iter()
            .filter(|id| self.unseen_finished.contains(id))
            .count();
        let active = self.pages.search.is_none()
            && self.task_scope(cx).is_none()
            && self
                .workspace
                .active
                .and_then(|id| self.workspace.session_for_pane(id))
                .is_some();
        div()
            .px_2()
            .pb_3()
            .child(
                div()
                    .id("rail-tasks")
                    .debug_selector(|| "rail-tasks".into())
                    .role(Role::Button)
                    .aria_label(match (working, unread) {
                        (0, 0) => "Tasks".into(),
                        (0, unread) => format!("Tasks, {unread} finished"),
                        (working, _) => format!("Tasks, {working} working"),
                    })
                    .aria_selected(active)
                    .map(vorkspace_ui::theme::tab_reachable)
                    .h(px(32.))
                    .px_2()
                    .rounded(px(radius::CONTROL))
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(14.))
                    .text_color(content(if active { 1. } else { 0.75 }))
                    .when(active, |d| d.bg(content(0.1)))
                    .hover(|s| {
                        s.bg(vorkspace_ui::fluid::hover(0.08))
                            .text_color(content(1.))
                    })
                    .child(icon("list-todo", 16.).flex_shrink_0())
                    .child(div().flex_1().min_w_0().truncate().child("Tasks"))
                    .when(working > 0, |d| {
                        d.child(vorkspace_ui::session_mark::ProgressDots)
                    })
                    .when(working + unread > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(content(0.5))
                                .child(if working > 0 { working } else { unread }.to_string()),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_tasks(window, cx))),
            )
            .into_any_element()
    }

    fn panel_tab(
        &self,
        tab: PanelTab,
        selected: PanelTab,
        label: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = match tab {
            PanelTab::Tasks => "task-panel-tasks",
            PanelTab::Documents => "task-panel-documents",
        };
        let active = tab == selected;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Tab)
            .aria_label(label.clone())
            .aria_selected(active)
            .map(vorkspace_ui::theme::tab_reachable)
            .h(px(26.))
            .px_2()
            .rounded(px(radius::CONTROL))
            .flex()
            .items_center()
            .text_size(px(13.))
            .text_color(content(if active { 1. } else { 0.5 }))
            .font_weight(FontWeight::MEDIUM)
            .when(active, |d| d.bg(content(0.08)))
            .hover(|s| s.text_color(content(1.)))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.task_panel.tab = tab;
                this.invalidate_chrome(cx);
            }))
            .into_any_element()
    }

    /// One button in one place, as the left sidebars have.
    pub(super) fn task_panel_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.task_panel_visible();
        icon_button("task-panel-toggle", TOGGLE_TASKS_LABEL, "panel-right")
            .debug_selector(|| "task-panel-toggle".into())
            .aria_expanded(open)
            .size(px(BUTTON))
            .flex_shrink_0()
            .when(open, |b| b.bg(content(0.08)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_task_panel(cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    pub(super) fn task_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.task_panel_visible() {
            self.rail.time_refresh = None;
            return div().into_any_element();
        }
        let scope = self.task_scope(cx);
        let bots = self.bots.clone();
        let documents = scope
            .as_ref()
            .zip(bots.as_ref())
            .map_or(0, |(bot, bots)| bots.read(cx).documents(bot, cx).len());
        let tab = if scope.is_some() {
            self.task_panel.tab
        } else {
            PanelTab::Tasks
        };
        let body = match (&scope, &bots, tab) {
            (Some(bot), Some(bots), PanelTab::Documents) => {
                self.rail.time_refresh = None;
                bots.update(cx, |bots, cx| bots.documents_page(bot, cx))
            }
            _ => self.rail_sessions_section(cx),
        };
        let settings = scope.clone().zip(bots);
        div()
            .id("task-panel")
            .debug_selector(|| "task-panel".into())
            .role(Role::Complementary)
            .aria_label("Tasks and documents")
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(TITLE_BAR_HEIGHT))
                    .flex_shrink_0()
                    .pl_2()
                    .pr(px(EDGE))
                    // The title row beside it centres above its own rule.
                    .pb(px(1.))
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(self.panel_tab(PanelTab::Tasks, tab, "Tasks".into(), cx))
                    .when(scope.is_some(), |d| {
                        d.child(self.panel_tab(
                            PanelTab::Documents,
                            tab,
                            if documents == 0 {
                                "Documents".into()
                            } else {
                                format!("Documents {documents}")
                            },
                            cx,
                        ))
                    })
                    .child(titlebar_drag_area().flex_1().h_full())
                    .when_some(settings, |d, (bot, bots)| {
                        d.child(
                            icon_button("task-panel-settings", "Bot settings", "settings")
                                .debug_selector(|| "task-panel-settings".into())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.dismiss_task_panel(cx);
                                    bots.update(cx, |bots, cx| {
                                        bots.open_bot_settings(&bot, window, cx)
                                    });
                                })),
                        )
                    })
                    .child(self.task_panel_toggle(cx)),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .into_any_element()
    }

    /// Panes lay out from last frame's measurement. Correct it in the frame
    /// that docks or undocks the panel, as a window resize does.
    pub(super) fn settle_task_panel_width(&mut self) {
        let docked = self.docked_task_panel_width();
        let change = self.task_panel.painted - docked;
        if change != 0.
            && let Some(mut bounds) = self.panes.viewport.get()
        {
            bounds.size.width = px((bounds.size.width.as_f32() + change).max(0.));
            self.panes.viewport.set(Some(bounds));
        }
        self.task_panel.painted = docked;
    }

    fn task_panel_view(&self) -> impl IntoElement + use<> {
        self.task_panel_frame
            .clone()
            .cached(StyleRefinement::default().size_full())
    }

    /// Beside the pane and as tall as the window, like the left sidebar. The
    /// pane's own rounded edge separates them.
    pub(super) fn docked_task_panel(&self) -> Option<AnyElement> {
        (self.docked_task_panel_width() > 0.).then(|| {
            div()
                .debug_selector(|| "task-panel-frame".into())
                // The pane beside it draws the last pixel, its rounded edge.
                .w(px(WIDTH - 1.))
                .h_full()
                .flex_shrink_0()
                .child(self.task_panel_view())
                .into_any_element()
        })
    }

    /// Over the pane when the window has no room beside it.
    pub(super) fn floating_task_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.task_panel_floating() {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("task-panel-dismiss")
                        .absolute()
                        .inset_0()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.dismiss_task_panel(cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .top_3()
                        .right_3()
                        .bottom_3()
                        .left(px(12.))
                        .flex()
                        .justify_end()
                        .child(
                            div()
                                .w(px(WIDTH))
                                .max_w_full()
                                .h_full()
                                .rounded(px(radius::MODAL))
                                .border_1()
                                .border_color(content(0.08))
                                .bg(floating_fill())
                                .shadow_lg()
                                .overflow_hidden()
                                .occlude()
                                .child(self.task_panel_view()),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests;
