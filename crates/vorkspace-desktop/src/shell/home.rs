//! Home is the absence of a selected pane. Its rows point back to the
//! conversation or saved work that owns them. It never creates a session.
use super::page::{self, GAP, quiet};
use super::*;
use crate::controls::{button, primary_button, secondary_button};
use crate::notifications::delivery::Target;
use vorkspace_ui::{fluid, radius};
use vorkui::Div;

mod actions;
mod cards;
mod decisions;
#[cfg(test)]
pub(super) mod fixtures;
mod hiring;
mod main_bot;
#[cfg(test)]
pub(super) mod tests;

#[derive(Default)]
pub(super) struct Home {
    scroll: ScrollHandle,
    greeting: Greeting,
    inbox_focus: Option<FocusHandle>,
    feedback: Option<&'static str>,
    main_bot_picker: bool,
    pub(super) period_anchor: AnchorSlot,
    cards: cards::Cards,
    actions: actions::Actions,
    hiring: hiring::Hiring,
}

impl Shell {
    pub(super) fn pending_home_count(&self) -> usize {
        self.notification_state.waiting
    }

    pub(super) fn home_focus(&mut self, cx: &mut Context<Self>) -> FocusHandle {
        if !self.pages.analytics.open && self.pending_home_count() > 0 {
            self.pages
                .home
                .inbox_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone()
        } else {
            self.focus.clone()
        }
    }

    pub(super) fn showing_home(&self) -> bool {
        !self.pages.analytics.open
            && self.workspace.active.is_none()
            && self.pages.search.is_none()
            && self.pages.settings.is_none()
    }

    pub(super) fn prepare_static_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    }

    /// A mouse-opened picker leaves focus on the previous control. Handle
    /// Escape at the workspace boundary even when the card lacks focus.
    pub(super) fn dismiss_home_controls(&mut self, cx: &mut Context<Self>) -> bool {
        let home = &mut self.pages.home;
        if home.actions.picker.is_some() {
            self.cancel_action(cx);
        } else if std::mem::take(&mut home.main_bot_picker) {
            cx.notify();
        } else {
            return false;
        }
        true
    }

    pub(crate) fn show_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.showing_home() {
            self.pages.home.greeting.rotate();
        }
        self.prepare_static_page(window, cx);
        self.pages.home.scroll.set_offset(Default::default());
        self.pages.home.main_bot_picker = false;
        self.pages.home.actions.picker = None;
        self.pages.home.feedback = None;
        self.finish_navigation(window, cx);
    }

    /// Cached, because the sidebar's logo redraws the window while work runs and
    /// rebuilding these cards costs far more than everything around them.
    pub(super) fn home_page(&self) -> AnyElement {
        self.home_frame
            .clone()
            .cached(StyleRefinement::default().size_full())
            .into_any_element()
    }

    /// Get started is for a workspace whose setup was skipped, or one with no
    /// main Bot to set up. Afterwards Home is Home, even while it is empty.
    fn home_first_run(&self, cx: &App) -> bool {
        (self.workspace.setup_skipped || self.workspace.main_bot.is_none())
            && self.pending_home_count() == 0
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
                })
    }

    pub(super) fn home_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let width = self.pane_available_width();
        let inner = page::inner_width(width);
        let first_run = self.home_first_run(cx);
        // Only one route to a waiting Bot. The conversation owns the decision.
        let main_bot = self.main_bot_controls(cx);
        let greeting = self
            .pages
            .home
            .greeting
            .text(&self.workspace.preferences.profile_name);
        let header = page::row()
            .w_full()
            .flex_wrap()
            .gap_3()
            .child(
                // Let the greeting claim its natural width before the actions
                // wrap. Only truncate when the whole row can't hold the name.
                div()
                    .flex_grow(1.)
                    .min_w_0()
                    .max_w_full()
                    .flex()
                    .when(inner >= 800., |d| d.items_end().gap_3())
                    .when(inner < 800., |d| d.flex_col().gap_0p5())
                    .child(
                        page::heading(greeting)
                            .debug_selector(|| "home-greeting".into())
                            .truncate(),
                    )
                    .child(
                        quiet(chrono::Local::now().format("%A, %B %-d").to_string())
                            .debug_selector(|| "home-date".into())
                            .when(inner >= 800., |d| d.pb(px(3.)))
                            .flex_shrink_0()
                            .truncate(),
                    ),
            )
            .when(
                self.app_core
                    .read(cx)
                    .bot_roster
                    .read(cx)
                    .work_queue_paused(),
                |d| {
                    d.child(
                        page::row()
                            .child(quiet("Queue paused").text_color(warning()))
                            .child(self.queue_button(true, cx)),
                    )
                },
            )
            .children(main_bot);
        let body = page::page_frame(width)
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(header.mb_2())
            .children(self.main_bot_picker(cx))
            .child(self.home_cards(inner, first_run, cx));
        page::surface("workspace-home", "Home", width, &self.pages.home.scroll)
            .child(body)
            .into_any_element()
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
        section("Get started", None)
            .debug_selector(|| "home-start".into())
            // With Chief, the header already offers Add folder.
            .when(self.workspace.main_bot.is_none(), |d| {
                d.child(
                    entry(
                        "home-new-task",
                        "folder",
                        "Choose shared folders…",
                        "Choose which folders your Bots and sessions can use.",
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_settings(crate::settings::Section::Filesystem, window, cx)
                    })),
                )
            })
            .when(self.workspace.main_bot.is_some(), |d| {
                d.child(
                    entry(
                        "home-setup",
                        "sliders",
                        "Finish setup",
                        "Your name and how your main Bot works.",
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.open_setup(window, cx))),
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
            )
            .when_some(self.bots.clone(), |d, manager| {
                let (title, detail) = if self.workspace.main_bot.is_some() {
                    (
                        "Add a teammate",
                        "Optional. Your main Bot can work on its own.",
                    )
                } else {
                    ("Create a Bot", "Choose a name, a provider and a model.")
                };
                d.child(entry("home-new-bot", "bot", title, detail).on_click(
                    move |_, window, cx| {
                        manager.update(cx, |bots, cx| bots.create(window, cx));
                    },
                ))
            })
    }

    fn home_chat(&mut self, session: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_notice_target(Target(session), window, cx) {
            self.pages.home.feedback = Some("This conversation is no longer available.");
            cx.notify();
        }
    }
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
    page::card_header()
        .w_full()
        .justify_start()
        .mb_1()
        .child(page::title(title))
        .when_some(count.filter(|n| *n != 0), |d, count| {
            d.child(fluid::badge(count.to_string(), content(0.65)))
        })
}

pub(super) fn list_row(row: Div) -> Div {
    row.w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .px_1()
        .py(px(10.))
        .min_w_0()
        .rounded(px(radius::CONTROL))
        .cursor_pointer()
        .hover(|s| s.bg(fluid::hover(0.07)))
}

/// Choose once per visit. A refresh of a task or usage card must not
/// change the salutation while the user reads Home.
struct Greeting(usize);

impl Default for Greeting {
    fn default() -> Self {
        // Save “Welcome back” for a return visit to Home.
        let mut greeting = Self(0);
        greeting.rotate();
        greeting
    }
}

impl Greeting {
    const OPTIONS: [(&'static str, &'static str); 4] = [
        ("Welcome back", ""),
        ("Hello", ""),
        ("What are we building today", "?"),
        ("Hey", ""),
    ];

    fn rotate(&mut self) {
        let n = Self::OPTIONS.len();
        self.0 = (self.0 + rand::random_range(1..n)) % n;
    }

    fn text(&self, name: &str) -> String {
        let (greeting, punctuation) = Self::OPTIONS[self.0];
        let mut text = greeting.to_owned();
        let name = name.trim();
        if !name.is_empty() {
            text.push_str(", ");
            text.push_str(name);
        }
        text.push_str(punctuation);
        text
    }
}
