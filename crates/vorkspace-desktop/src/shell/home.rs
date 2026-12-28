//! Home is the absence of a selected pane. Its rows point back to the
//! conversation or saved work that owns them. It never creates a session.
use super::*;
use crate::controls::{button, primary_button, secondary_button};
use crate::notifications::delivery::Target;
use vorkspace_ui::{fluid, radius};
use vorkui::Div;

mod decisions;
#[cfg(test)]
pub(super) mod fixtures;
mod goals;
mod hiring;
mod main_bot;
mod skills;
#[cfg(test)]
pub(super) mod tests;
mod work;

#[derive(Default)]
pub(super) struct Home {
    scroll: ScrollHandle,
    work: work::Work,
    goals: goals::Goals,
    skills: skills::Skills,
    inbox_focus: Option<FocusHandle>,
    feedback: Option<&'static str>,
    main_bot_picker: bool,
    show_activity: bool,
    hiring: hiring::Hiring,
    pub(super) main_questions: usize,
}

impl Shell {
    pub(super) fn pending_home_count(&self) -> usize {
        self.notification_state.waiting + self.pages.home.main_questions
    }

    pub(super) fn home_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        if self.pending_home_count() > 0 {
            self.pages
                .home
                .inbox_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone()
        } else {
            self.focus.clone()
        }
    }

    pub(super) fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_title_tab_file_focus();
        self.remember_active_title_tab();
        self.prepare_app_selection(None, cx);
        self.quick_open = None;
        self.leave_settings(window, cx);
        self.dismiss_task_panel(cx);
        self.cancel_pane_drag(cx);
        self.panes.motion = None;
        self.tabs.drag = None;
        self.tabs.hover = None;
        self.files.slide = None;
        self.workspace.active = None;
        self.pages.home.scroll.set_offset(Default::default());
        self.pages.home.main_bot_picker = false;
        self.pages.home.show_activity = false;
        self.pages.home.feedback = None;
        self.finish_navigation(window, cx);
    }

    pub(super) fn home_page(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.pane_available_width();
        let compact = width < 490.;
        let activity = self.pages.home.show_activity;
        let waiting = self.pending_home_count() > 0;
        let first_run = !waiting
            && !activity
            && self.workspace.projects.is_empty()
            && self.workspace.project.is_empty()
            && self.directory.ordered().is_empty()
            && self
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .is_some_and(|roster| {
                    roster.bots.is_empty()
                        || matches!(roster.bots.as_slice(), [bot]
                    if Some(&bot.id) == self.workspace.main_bot.as_ref() && bot.projects.is_empty())
                });
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(78.))
                    .text_size(px(24.))
                    .line_height(px(32.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(1.))
                    .child("Home"),
            )
            .when(activity, |d| d.child(self.activity_actions(compact, cx)))
            .child(
                secondary_button("home-activity", "Team and activity", false, false)
                    .debug_selector(|| "home-activity".into())
                    .aria_expanded(activity)
                    .child("Activity")
                    .child(icon(
                        if activity {
                            "chevron-up"
                        } else {
                            "chevron-down"
                        },
                        12.,
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_home_activity(!this.pages.home.show_activity, cx);
                    })),
            );
        // While someone is waiting their chat is the primary action.
        // Don't repeat the same Bot as a second, unrelated shortcut.
        let main_bot = if !waiting || activity {
            self.main_bot_controls(cx)
        } else {
            None
        };
        let body = div()
            .mx_auto()
            .w_full()
            .max_w(px(COLUMN))
            .pt(px(if compact { 22. } else { 40. }))
            .pb(px(48.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(header)
            .when(!first_run, |d| d.child(self.inbox(compact, cx)))
            .children(main_bot)
            .when(first_run, |d| d.child(self.home_start(cx)))
            .when(activity, |d| {
                d.children(self.team_history(cx))
                    .children(self.goal_section(compact, cx))
                    .children(self.skill_draft_notice(cx))
                    .children(self.work_section(compact, cx))
                    .children(self.recent_sessions(cx))
            });
        div()
            .id("workspace-home")
            .debug_selector(|| "workspace-home".into())
            .role(Role::Group)
            .aria_label("Home")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.pages.home.scroll)
            .reveal_focus()
            .bg(pane_fill())
            .text_color(content(0.9))
            .text_size(px(14.))
            .px(px(if compact { 16. } else { 32. }))
            .child(body)
            .into_any_element()
    }

    fn set_home_activity(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.pages.home.show_activity == visible {
            return;
        }
        self.pages.home.show_activity = visible;
        if !visible {
            self.pages.home.main_bot_picker = false;
        }
        self.sync_home_visibility(cx);
        cx.notify();
    }

    fn activity_actions(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let create = if self.workspace.project.is_empty() {
            "Add folder…"
        } else {
            "New session"
        };
        // A new workspace with just its main Bot has nobody to review yet.
        let has_team = self.workspace.main_bot.is_none()
            || self
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .is_some_and(|roster| roster.bots.len() > 1);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                secondary_button("home-tasks", "View tasks", false, false)
                    .debug_selector(|| "home-tasks".into())
                    .child(icon("list-todo", 14.))
                    .when(!compact, |d| d.child("Tasks"))
                    .on_click(cx.listener(|this, _, window, cx| this.show_board(None, window, cx))),
            )
            .when(has_team && !self.workspace.projects.is_empty(), |d| {
                d.child(self.new_goal_button(compact, cx))
            })
            .child(
                (if self.workspace.main_bot.is_some() {
                    secondary_button("home-new-task", create, false, false)
                } else {
                    primary_button("home-new-task", create, false)
                })
                .debug_selector(|| "home-new-task".into())
                .child(
                    icon("plus", 13.).text_color(if self.workspace.main_bot.is_some() {
                        content(0.86)
                    } else {
                        fluid::on_ink()
                    }),
                )
                .child(create)
                .on_click(cx.listener(|this, _, _, cx| this.create(this.default_kind(), cx))),
            )
    }

    fn home_start(&self, cx: &mut Context<Self>) -> Div {
        let entry =
            |id: &'static str, glyph: &'static str, title: &'static str, detail: &'static str| {
                button(id, title, true)
                    .debug_selector(move || id.into())
                    .map(list_row)
                    .aria_description(detail)
                    .child(icon(glyph, 18.).text_color(content(0.7)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(title))
                            .child(quiet(detail)),
                    )
                    .child(icon("chevron-right", 12.).text_color(content(0.5)))
            };
        div()
            .debug_selector(|| "home-start".into())
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(
                div()
                    .text_color(content(0.65))
                    .child(if self.workspace.main_bot.is_some() { "Tell your main Bot what you need. If anything needs your input, you’ll see it here." } else { "If a Bot or session needs you, open it here to answer." }),
            )
            .child(
                section("Get started", None)
                    .child(
                        entry(
                            "home-new-task",
                            "folder",
                            "Choose shared folders…",
                            "Choose which folders your Bots and sessions can use.",
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.open_settings(crate::settings::Section::Filesystem, window, cx))),
                    )
                    .when_some(self.bots.clone(), |d, manager| {
                        d.child(
                            entry(
                                "home-new-bot",
                                "bot",
                                "Create a Bot",
                                "Give it a name, choose a provider and set up its work.",
                            )
                            .on_click(move |_, window, cx| {
                                manager.update(cx, |bots, cx| bots.create(Vec::new(), window, cx));
                            }),
                        )
                    })
                    .child(
                        entry(
                            "home-providers",
                            "settings",
                            "Set up providers",
                            "Check your command line tools and choose a default model.",
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_settings(crate::settings::Section::Providers, window, cx)
                        })),
                    ),
            )
    }

    fn recent_sessions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let recent = self
            .directory
            .ordered()
            .iter()
            .copied()
            .filter_map(|id| {
                let summary = self.session_summary(id, cx)?;
                if !summary.has_messages
                    || self.deleting.contains(&id)
                    || !self.session_available_here(id, cx)
                    || self.task_owner(id, cx).is_some()
                {
                    return None;
                }
                let title = if summary.title.trim().is_empty() {
                    "Untitled session"
                } else {
                    &summary.title
                };
                let project = project_name(&summary.cwd);
                Some(
                    button(
                        ("home-recent", id as usize),
                        format!("Open {title} in {project}"),
                        true,
                    )
                    .debug_selector(move || format!("home-recent-{id}"))
                    .map(list_row)
                    .py_2()
                    .child(provider_icon(&summary.provider, 16.))
                    .child(div().flex_1().min_w_0().truncate().child(title.to_owned()))
                    .child(
                        div()
                            .max_w(vorkui::relative(0.35))
                            .truncate()
                            .text_color(content(0.55))
                            .text_size(px(12.))
                            .child(project),
                    )
                    .child(icon("chevron-right", 12.))
                    .on_click(cx.listener(move |this, _, window, cx| this.open(id, window, cx))),
                )
            })
            .take(5)
            .collect::<Vec<_>>();
        (!recent.is_empty()).then(|| section("Recent sessions", None).children(recent))
    }

    fn home_chat(&mut self, session: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_notice_target(Target(session), window, cx) {
            self.pages.home.feedback = Some("This conversation is no longer available.");
            cx.notify();
        }
    }
}

fn history_controls(
    previous: Option<(&'static str, &'static str)>,
    next: Option<(&'static str, &'static str)>,
    step: fn(&mut Shell, bool, &mut Context<Shell>),
    cx: &Context<Shell>,
) -> Option<Div> {
    (previous.is_some() || next.is_some()).then(|| {
        let controls = [(false, previous), (true, next)];
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .pt_1()
            .children(controls.into_iter().filter_map(|(forward, control)| {
                let (id, label) = control?;
                Some(
                    secondary_button(id, label, false, false)
                        .debug_selector(move || id.into())
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| step(this, forward, cx))),
                )
            }))
    })
}

fn section(title: &'static str, count: Option<usize>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .child(section_header(title, count))
}

fn section_header(title: &'static str, count: Option<usize>) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .mb_1()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(0.95))
        .child(title)
        .when_some(count.filter(|n| *n != 0), |d, count| {
            d.child(fluid::badge(count.to_string(), content(0.65)))
        })
}

fn list_row(row: Div) -> Div {
    row.w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(10.))
        .py(px(10.))
        .min_w_0()
        .rounded(px(radius::CONTROL))
        .cursor_pointer()
        .hover(|s| s.bg(fluid::hover(0.07)))
}

fn quiet(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(content(0.55))
        .child(text.into())
}
