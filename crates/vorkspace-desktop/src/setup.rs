//! Meeting Chief: a name, then how to work. Every choice belongs to an existing
//! setting. This view only collects them.
mod face;

use crate::{
    bots::initial_access,
    controls::{button, secondary_button},
    input::{self, Input},
    popover::titlebar_drag_area,
    settings::{
        Preferences,
        widgets::{setting_card, setting_row},
    },
};
pub(crate) use face::{Arrival, Eyes, PATIENCE};
use face::{Face, ground, ink};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use vorkspace_core::{
    accounts::CliStatus, agent::AccessMode, bot::Bot, provider::Kind, store::SetupStep,
};
use vorkspace_ui::{fluid, radius, theme::*};
use vorkui::{
    AnyElement, BoxShadow, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, KeyDownEvent, MouseMoveEvent, Role, ScrollHandle, SharedString,
    Subscription, Task, Window, div, prelude::*, px, relative,
};

const COLUMN_WIDTH: f32 = 640.;
const LIST_WIDTH: f32 = 560.;
/// Below this, controls and choices stack.
const NARROW: f32 = 520.;
/// What each screen needs around its eyes and title. The second counts its
/// tallest state, so its eyes are one size in all of them.
const NAME_WORDS: f32 = 209. + TITLE_BAR_HEIGHT;
const WORK_WORDS: f32 = 350. + 2. * TITLE_BAR_HEIGHT;

pub(crate) enum SetupEvent {
    Step(SetupStep),
    Changed {
        before: Box<Preferences>,
        after: Box<Preferences>,
    },
    /// Leave setup, finished into Chief's chat or skipped to Home.
    Done {
        open_chat: bool,
    },
}

/// What the CLI checks have settled so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    /// None can be used so far, and a check is still running.
    Checking,
    /// At least one can be used.
    Ready,
    /// Nothing here can run Chief yet.
    Stuck,
}

pub(crate) struct SetupView {
    pub(crate) step: SetupStep,
    bot: Option<Bot>,
    prefs: Preferences,
    name: Entity<Input>,
    /// The suggestion or last saved name, before any unsubmitted typing.
    saved_name: String,
    /// One per `Kind::ALL`. `None` while its check runs.
    clis: [Option<CliStatus>; Kind::ALL.len()],
    generation: u64,
    cancel: Arc<AtomicBool>,
    /// The CLI a person picked, here or earlier. Nothing is picked for them.
    cli: Option<Kind>,
    /// The CLI list is showing, and stays through checking again.
    listing: bool,
    face: Face,
    blink: Option<Task<()>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _name_events: [Subscription; 1],
}
impl EventEmitter<SetupEvent> for SetupView {}
impl Focusable for SetupView {
    fn focus_handle(&self, cx: &vorkui::App) -> FocusHandle {
        if self.step == SetupStep::Name {
            self.name.focus_handle(cx)
        } else {
            self.focus.clone()
        }
    }
}
impl Drop for SetupView {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn suggested_name() -> Option<String> {
    if cfg!(test) {
        return Some("Sam".into());
    }
    vorkspace_core::account_first_name()
}

fn usable(status: Option<&CliStatus>) -> bool {
    matches!(status, Some(CliStatus::SignedIn | CliStatus::Unknown(_)))
}

impl SetupView {
    /// `step` is where an unfinished setup was left, or `None` to go through it again.
    pub(crate) fn new(
        step: Option<SetupStep>,
        bot: Option<Bot>,
        prefs: Preferences,
        cx: &mut Context<Self>,
    ) -> Self {
        // A name already left blank stays blank.
        let suggestion = (step == Some(SetupStep::Name) && prefs.profile_name.is_empty())
            .then(suggested_name)
            .flatten();
        let saved = suggestion.unwrap_or_else(|| prefs.profile_name.clone());
        let name = cx.new_entity(|cx| {
            let mut input = Input::field("What should I call you?", "Your name", ink(0.62), cx);
            input.set_ink(ink(1.));
            input.set_font_size(15.);
            input.set_max_chars(80);
            input.set_text(saved.clone(), cx);
            input
        });
        let submitted = cx.subscribe(&name, |this, _, _: &input::Submitted, cx| this.advance(cx));
        let mut this = Self {
            step: step.unwrap_or_default(),
            bot,
            cli: prefs.default_provider.as_deref().and_then(Kind::parse),
            prefs,
            name,
            saved_name: saved,
            clis: Default::default(),
            generation: 0,
            cancel: Default::default(),
            listing: false,
            face: Face::default(),
            blink: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _name_events: [submitted],
        };
        // Start now, so the answer is usually there by the time it is shown.
        this.check(cx);
        this
    }

    pub(crate) fn set_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        if &self.prefs != prefs {
            if self.prefs.profile_name != prefs.profile_name
                && self.name.read(cx).content.as_str() == self.saved_name
            {
                self.saved_name.clone_from(&prefs.profile_name);
                self.name.update(cx, |input, cx| {
                    input.set_text(prefs.profile_name.clone(), cx)
                });
            }
            if self.prefs.default_provider != prefs.default_provider {
                self.cli = prefs.default_provider.as_deref().and_then(Kind::parse);
            }
            self.prefs = prefs.clone();
            cx.notify();
        }
    }
    pub(crate) fn eyes(&self) -> Option<Eyes> {
        self.face.eyes()
    }
    /// Another page covers this one. Nothing here may wake the app.
    pub(crate) fn rest(&mut self) {
        self.blink = None;
    }

    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        let before = self.prefs.clone();
        change(&mut self.prefs);
        if before != self.prefs {
            cx.emit(SetupEvent::Changed {
                before: Box::new(before),
                after: Box::new(self.prefs.clone()),
            });
        }
        cx.notify();
    }

    pub(crate) fn check(&mut self, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Default::default();
        self.generation += 1;
        self.clis = Default::default();
        let generation = self.generation;
        for (index, kind) in Kind::ALL.into_iter().enumerate() {
            let asked = ask(kind, self.cancel.clone(), cx);
            cx.spawn(async move |this, cx| {
                let status = asked.await;
                let _ = this.update(cx, |this, cx| {
                    if this.generation == generation {
                        this.clis[index] = Some(status);
                        this.listing = match this.answer() {
                            Answer::Checking => this.listing,
                            answer => answer == Answer::Stuck,
                        };
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn checking(&self) -> bool {
        self.clis.iter().any(Option::is_none)
    }
    fn status(&self, kind: Kind) -> Option<&CliStatus> {
        let index = Kind::ALL.iter().position(|other| *other == kind)?;
        self.clis[index].as_ref()
    }
    fn answer(&self) -> Answer {
        if Kind::ALL.iter().any(|kind| usable(self.status(*kind))) {
            Answer::Ready
        } else if self.checking() {
            Answer::Checking
        } else {
            Answer::Stuck
        }
    }
    /// The picked CLI, once it is known to work.
    fn chosen(&self) -> Option<Kind> {
        self.cli.filter(|kind| usable(self.status(*kind)))
    }
    fn installed(&self) -> bool {
        self.clis
            .iter()
            .any(|status| *status != Some(CliStatus::Missing))
    }
    /// Picking one that can't be used yet says what it needs. Only one that
    /// works becomes the default.
    fn select(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.cli = Some(kind);
        if self.chosen().is_some() {
            self.edit(cx, |prefs| prefs.default_provider = Some(kind.id().into()));
        }
        cx.notify();
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        if self.step == SetupStep::Name {
            self.saved_name = self.name.read(cx).content.to_string();
            let name = self.saved_name.trim().to_owned();
            self.edit(cx, |prefs| prefs.profile_name = name);
            self.show(SetupStep::Chief, cx);
            return;
        }
        if self.listing {
            if self.checking() {
            } else if self.installed() {
                self.check(cx);
            } else {
                cx.emit(SetupEvent::Done { open_chat: false });
            }
        } else if let Some(kind) = self.chosen() {
            // A chat belongs to one CLI. Never start Chief's on a guess.
            self.select(kind, cx);
            cx.emit(SetupEvent::Done { open_chat: true });
        }
    }
    /// Escape and Back. The first screen has nowhere to go back to, so it skips.
    pub(crate) fn back(&mut self, cx: &mut Context<Self>) {
        match self.step {
            SetupStep::Name => cx.emit(SetupEvent::Done { open_chat: false }),
            SetupStep::Chief => self.show(SetupStep::Name, cx),
        }
    }
    fn show(&mut self, step: SetupStep, cx: &mut Context<Self>) {
        self.step = step;
        self.scroll.set_offset(Default::default());
        cx.emit(SetupEvent::Step(step));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn will_blink(&self) -> bool {
        self.blink.is_some()
    }
    #[cfg(test)]
    pub(crate) fn select_for_capture(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.select(kind, cx);
    }

    /// Blink now and then, but only where somebody can see it.
    fn arm_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !face::lively(window, cx) {
            self.blink = None;
        } else if self.blink.is_none() {
            self.blink = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(face::BLINK_EVERY).await;
                let _ = this.update(cx, |this, cx| {
                    this.blink = None;
                    this.face.blink();
                    cx.notify();
                });
            }));
        }
    }

    fn bot_name(&self) -> String {
        self.bot.as_ref().map_or("Chief".into(), Bot::label)
    }
    fn heading(&self) -> String {
        match self.step {
            SetupStep::Name => format!("Hi, I’m {}.", self.bot_name()),
            SetupStep::Chief if !self.listing => "How should I work?".into(),
            SetupStep::Chief if self.installed() => "Sign me in to a CLI".into(),
            SetupStep::Chief => "I need a CLI to work with".into(),
        }
    }
    fn title(&self, size: f32) -> Div {
        let title = self.heading();
        div()
            .id("setup-title")
            .debug_selector(|| "setup-title".into())
            .role(Role::Heading)
            .aria_label(&title)
            .text_center()
            .text_size(px(size))
            .line_height(px((size * 1.15).round()))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title)
    }
    /// The room the face is drawn in.
    fn eyes_room(&self, radius: f32) -> Div {
        div()
            .debug_selector(|| "setup-eyes".into())
            .relative()
            .flex_shrink_0()
            .w(px(radius * 6.))
            .h(px(radius * 2.))
            .child(self.face.slot.probe())
    }

    fn name_screen(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = window.viewport_size();
        let (height, unit) = (view.height.as_f32(), face::unit(view));
        let title = (unit * 3.4).clamp(32., 64.);
        // The eyes sit a little above the middle, and give way to the words.
        let room = height - NAME_WORDS - title * 1.15;
        let radius = (unit * 9.5).min(room / 2.).max(16.);
        let above = (height * 0.37 - TITLE_BAR_HEIGHT - radius)
            .min(room - radius * 2.)
            .max(0.);
        let focused = self.name.focus_handle(cx).is_focused(window);
        let field = div()
            .debug_selector(|| "setup-name".into())
            .mt_3()
            .w(px(300.))
            .max_w_full()
            .h(px(40.))
            .px_3()
            .flex()
            .items_center()
            .rounded(px(radius::CONTAINER))
            .border_1()
            .border_color(ink(if focused { 1. } else { 0.55 }))
            .when(focused, |d| d.shadow(vec![outline(1., ink(1.))]))
            .child(self.name.clone());
        vec![
            div().h(px(above)).flex_shrink_0().into_any_element(),
            self.eyes_room(radius).into_any_element(),
            self.title(title).mt_6().into_any_element(),
            text(15., 1.)
                .mt_4()
                .child("What should I call you?")
                .into_any_element(),
            field.into_any_element(),
            self.footer(cx).into_any_element(),
        ]
    }

    fn work_screen(
        &self,
        narrow: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let view = window.viewport_size();
        let unit = face::unit(view);
        let title = (unit * 3.).clamp(30., 56.);
        let room = view.height.as_f32() - WORK_WORDS - title * 1.15;
        let radius = (unit * 4.2).clamp(28., 84.).min(room / 2.).max(16.);
        let body = if self.listing {
            self.cli_list(narrow, cx)
        } else if self.answer() == Answer::Ready || self.cli.is_some() {
            self.question(narrow, cx)
        } else {
            vec![
                text(14., 0.7)
                    .id("setup-checking")
                    .debug_selector(|| "setup-checking".into())
                    .role(Role::Status)
                    .mt_3()
                    .child("One moment. I’m checking which CLIs this Mac has.")
                    .into_any_element(),
            ]
        };
        let mut page = vec![
            self.eyes_room(radius).into_any_element(),
            self.title(title).mt_5().into_any_element(),
        ];
        page.extend(body);
        page.push(self.footer(cx).into_any_element());
        page
    }

    fn question(&self, narrow: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Without a CLI yet, show what the ones with a reviewer would do.
        let kind = self.cli.unwrap_or(Kind::Claude);
        let access = initial_access(&self.prefs, kind);
        let reviewer = AccessMode::Auto.for_provider(kind) == AccessMode::Auto;
        let choices = [
            (
                AccessMode::Auto,
                "Get on with it",
                // As long as the other, so nothing moves when the CLI changes.
                if reviewer {
                    "An AI reviewer decides what’s allowed. You can read it all.".into()
                } else {
                    format!(
                        "{} has no AI reviewer, so I’ll always ask you first.",
                        kind.label()
                    )
                },
                reviewer,
            ),
            (
                AccessMode::Supervised,
                "Ask me first",
                "You approve commands and file changes.".into(),
                true,
            ),
        ];
        let mut page = vec![
            div()
                .id("setup-access")
                .role(Role::RadioGroup)
                .aria_label("How should I work?")
                .mt(px(28.))
                .w_full()
                .flex()
                .when(narrow, |d| d.flex_col())
                .gap_3()
                .children(choices.map(|(mode, title, detail, enabled)| {
                    choice(mode, title, detail.into(), access == mode, enabled).when(enabled, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.edit(cx, |prefs| prefs.default_access = Some(mode.id().into()))
                        }))
                    })
                }))
                .into_any_element(),
        ];
        if !matches!(access, AccessMode::Supervised | AccessMode::Auto) {
            page.push(
                text(12., 0.7)
                    .mt_3()
                    .child(format!(
                        "I’m set to {} now. Pick one to change that.",
                        access.label()
                    ))
                    .into_any_element(),
            );
        }
        page.push(
            text(14., 0.85)
                .mt_5()
                .child("Which CLI should I use?")
                .into_any_element(),
        );
        page.push(
            div()
                .id("setup-clis")
                .role(Role::RadioGroup)
                .aria_label("Which CLI should I use?")
                .mt_2()
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_2()
                .children(Kind::ALL.map(|kind| self.cli_choice(kind, cx)))
                .into_any_element(),
        );
        page.push(self.cli_note(cx).into_any_element());
        if self
            .bot
            .as_ref()
            .is_some_and(|bot| bot.session_id.is_some())
        {
            page.push(
                text(12., 0.7)
                    .debug_selector(|| "setup-existing-chat".into())
                    .child("This is for new conversations. Our chat keeps its CLI and permissions.")
                    .into_any_element(),
            );
        }
        page
    }

    fn cli_choice(&self, kind: Kind, cx: &mut Context<Self>) -> Div {
        let id = kind.id();
        let selected = self.cli == Some(kind);
        let ready = usable(self.status(kind));
        face_button(
            SharedString::from(format!("setup-use-{id}")),
            kind.label(),
            selected,
            true,
        )
        .debug_selector(move || format!("setup-use-{id}"))
        .role(Role::RadioButton)
        .aria_selected(selected)
        .h(px(36.))
        .child(
            div()
                .when(!ready && !selected, |d| d.text_color(ink(0.62)))
                .child(kind.label()),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.select(kind, cx)))
    }

    /// What the picked CLI still needs. Its room is always kept, so picking
    /// another never moves the buttons.
    fn cli_note(&self, cx: &mut Context<Self>) -> Div {
        let mut help = false;
        let note = match self.cli {
            None => "Pick one to continue.".into(),
            Some(kind) => match self.status(kind) {
                None => format!("Checking {}…", kind.label()),
                Some(CliStatus::SignedIn) => String::new(),
                Some(CliStatus::Unknown(reason)) => format!("{reason} {}", unknown_step(kind)),
                Some(CliStatus::Unavailable(reason)) => {
                    help = true;
                    reason.clone()
                }
                Some(CliStatus::SignedOut) => {
                    help = true;
                    format!(
                        "{} isn’t signed in. Run “{}” in a terminal.",
                        kind.label(),
                        kind.login_hint()
                    )
                }
                Some(CliStatus::Missing) => {
                    help = true;
                    format!("I can’t find {} on this Mac.", kind.label())
                }
            },
        };
        let guide = self
            .cli
            .filter(|kind| {
                matches!(
                    self.status(*kind),
                    Some(CliStatus::Missing | CliStatus::Unavailable(_))
                )
            })
            .and_then(|kind| kind.install_guide());
        div()
            .id("setup-cli-note")
            .debug_selector(|| "setup-cli-note".into())
            .role(Role::Status)
            .mt_1()
            .min_h(px(30.))
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_center()
            .child(text(12., 0.7).child(note))
            .when_some(guide, |d, url| {
                d.child(
                    quiet_button("setup-guide", "Install guide")
                        .child("Install guide")
                        .text_color(ink(1.))
                        .on_click(move |_, _, cx| cx.open_url(url)),
                )
            })
            .when(help, |d| {
                d.child(
                    quiet_button("setup-recheck", "Check again")
                        .debug_selector(|| "setup-recheck".into())
                        .child("Check again")
                        .text_color(ink(1.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            // The button is about to go. Keep Return working.
                            window.focus(&this.focus, cx);
                            this.check(cx);
                        })),
                )
            })
    }

    fn cli_list(&self, narrow: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = Kind::ALL
            .into_iter()
            .enumerate()
            .map(|(index, kind)| self.cli_row(index == 0, kind, narrow, cx));
        vec![
            text(14., 0.85)
                .mt_2()
                .child("One of these is enough.")
                .into_any_element(),
            // An ink card, so the rows keep the look they have in Settings.
            setting_card()
                .debug_selector(|| "setup-cli-list".into())
                .mt_4()
                .w(px(LIST_WIDTH))
                .max_w_full()
                .bg(ink(1.))
                .text_color(content(1.))
                .children(rows)
                .into_any_element(),
        ]
    }

    fn cli_row(
        &self,
        first: bool,
        kind: Kind,
        stacked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = kind.id();
        let sign_in = format!(
            "Run “{}” in a terminal, then check again.",
            kind.login_hint()
        );
        let (state, label, tone, detail) = match self.status(kind) {
            None => (
                "checking",
                "Checking",
                content(0.3),
                "Looking for it on this Mac.".into(),
            ),
            Some(CliStatus::SignedIn) => {
                ("signed-in", "Signed in", success(), "Ready to use.".into())
            }
            Some(CliStatus::SignedOut) => (
                "signed-out",
                "Not signed in",
                warning(),
                format!("Installed. {sign_in}"),
            ),
            Some(CliStatus::Missing) => (
                "missing",
                "Not found",
                content(0.3),
                "Install it and sign in, then check again.".into(),
            ),
            Some(CliStatus::Unknown(reason)) => (
                "unknown",
                "Couldn’t check",
                content(0.6),
                format!("{reason} {}", unknown_step(kind)),
            ),
            Some(CliStatus::Unavailable(reason)) => {
                ("unavailable", "Unavailable", warning(), reason.clone())
            }
        };
        let mut controls = Vec::new();
        match self.status(kind) {
            Some(CliStatus::Missing | CliStatus::Unavailable(_)) => {
                if let Some(url) = kind.install_guide() {
                    controls.push(
                        secondary_button(
                            SharedString::from(format!("setup-install-{id}")),
                            format!("Open the {} install guide", kind.label()),
                            false,
                            false,
                        )
                        .child("Install guide")
                        .on_click(move |_, _, cx| cx.open_url(url))
                        .into_any_element(),
                    );
                }
            }
            Some(CliStatus::SignedOut) => controls.push(
                secondary_button(
                    SharedString::from(format!("setup-copy-{id}")),
                    format!("Copy {}", kind.login_hint()),
                    false,
                    false,
                )
                .debug_selector(move || format!("setup-copy-{id}"))
                .child("Copy command")
                .on_click(cx.listener(move |_, _, _, cx| {
                    let command = ClipboardItem::new_string(kind.login_hint().into());
                    cx.write_to_clipboard(command);
                }))
                .into_any_element(),
            ),
            _ => {}
        }
        let name = div()
            .flex()
            .items_center()
            .gap_2()
            .child(provider_icon(id, 16.))
            .child(kind.label())
            .child(fluid::badge(label, tone));
        setting_row(first, name, Some(detail.into()), controls, stacked)
            .id(SharedString::from(format!("setup-cli-{id}")))
            .debug_selector(move || format!("setup-{id}-{state}"))
            .role(Role::Group)
            .aria_label(format!("{}, {label}", kind.label()))
            .into_any_element()
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let talk = format!("Talk to {}", self.bot_name());
        let (next, ready): (SharedString, bool) = match self.step {
            SetupStep::Name => ("Continue".into(), true),
            SetupStep::Chief if self.listing => match (self.checking(), self.installed()) {
                (true, _) => ("Checking…".into(), false),
                (false, true) => ("Check again".into(), true),
                (false, false) => ("Go to Home".into(), true),
            },
            SetupStep::Chief => (talk.into(), self.chosen().is_some()),
        };
        let again = self.listing && !self.checking() && !self.installed();
        div()
            .mt_5()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .justify_center()
            .items_center()
            .gap_2()
            .child(
                face_button("setup-next", next.clone(), true, ready)
                    .debug_selector(|| "setup-next".into())
                    .h(px(36.))
                    .child(next)
                    .when(ready, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.advance(cx)))
                    }),
            )
            .when(again, |d| {
                d.child(
                    face_button("setup-check", "Check again", false, true)
                        .debug_selector(|| "setup-check".into())
                        .h(px(36.))
                        .child("Check again")
                        .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                )
            })
    }

    /// Back sits beside the window buttons, and Skip in the far corner.
    fn back_button(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        quiet_button("setup-back", "Back")
            .debug_selector(|| "setup-back".into())
            .absolute()
            .top(px((TITLE_BAR_HEIGHT - 28.) / 2.))
            .left(px(traffic_light_inset(
                window.ui_scale(),
                window.is_fullscreen(),
            ) + 4.))
            .child("Back")
            .on_click(cx.listener(|this, _, _, cx| this.back(cx)))
    }
    fn skip_button(&self, cx: &mut Context<Self>) -> Div {
        quiet_button("setup-skip", "Skip setup")
            .debug_selector(|| "setup-skip".into())
            .absolute()
            .bottom(px(16.))
            .right(px(16.))
            .child("Skip setup")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SetupEvent::Done { open_chat: false })))
    }
}

fn unknown_step(kind: Kind) -> String {
    match kind {
        Kind::Omp => "Run it in a terminal to see your account.".into(),
        kind => format!("If it isn’t, run “{}” in a terminal.", kind.login_hint()),
    }
}

fn text(size: f32, alpha: f32) -> Div {
    div()
        .text_center()
        .text_size(px(size))
        .line_height(px((size * 1.45).round()))
        .text_color(ink(alpha))
}

/// A hard edge this far out. Two of them make a focus ring that shows on the
/// off-white ground and around an ink fill.
fn outline(spread: f32, color: vorkui::Hsla) -> BoxShadow {
    BoxShadow::new(px(0.), px(0.), color).spread_radius(px(spread))
}
fn with_ring(button: Div, fill: vorkui::Hsla) -> Div {
    button.bg(fill).focus_visible(move |s| {
        s.bg(fill)
            .border_color(ink(1.))
            .shadow(vec![outline(4., ink(1.)), outline(2., ground())])
    })
}

/// A button on the off-white: solid ink, or an ink outline.
fn face_button(
    id: impl Into<vorkui::ElementId>,
    label: impl Into<SharedString>,
    solid: bool,
    enabled: bool,
) -> Div {
    let fill = if solid { ink(1.) } else { ground() };
    with_ring(button(id, label, enabled), fill)
        .px(px(16.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(radius::CONTAINER))
        .border_1()
        .border_color(ink(if solid { 1. } else { 0.55 }))
        .text_color(if solid { ground() } else { ink(1.) })
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .when(enabled, |d| d.cursor_pointer())
        .when(!enabled, |d| d.opacity(0.4))
}

fn quiet_button(id: &'static str, label: &'static str) -> Div {
    with_ring(button(id, label, true), ground())
        .rounded(px(radius::CONTROL))
        .px_2()
        .py_1()
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(ink(0.7))
        .cursor_pointer()
        .hover(|s| s.text_color(ink(1.)))
}

fn choice(
    mode: AccessMode,
    title: &'static str,
    detail: SharedString,
    selected: bool,
    enabled: bool,
) -> Div {
    face_button(
        SharedString::from(format!("setup-access-{}", mode.id())),
        title,
        selected,
        enabled,
    )
    .debug_selector(move || format!("setup-access-{}", mode.id()))
    .role(Role::RadioButton)
    .aria_selected(selected)
    .aria_description(detail.clone())
    .min_w_0()
    .flex_1()
    .flex_shrink(1.)
    .flex_col()
    .items_start()
    .justify_start()
    .gap_1()
    .p(px(20.))
    .rounded(px(radius::SURFACE))
    .child(
        div()
            .text_size(px(18.))
            .line_height(px(25.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title),
    )
    .child(
        div()
            .debug_selector(move || format!("setup-access-{}-detail", mode.id()))
            .text_size(px(14.))
            .line_height(px(20.))
            .font_weight(FontWeight::NORMAL)
            .opacity(0.8)
            .child(detail),
    )
}

/// Ask off the main thread. Tests answer through `TestClis`, never a real CLI.
fn ask(kind: Kind, cancel: Arc<AtomicBool>, cx: &mut Context<SetupView>) -> Task<CliStatus> {
    #[cfg(test)]
    {
        let clis = cx.try_global::<TestClis>().map(|clis| clis.0.clone());
        cx.spawn(async move |_, _| {
            let (reply, answer) = async_channel::bounded(1);
            let request = Asked {
                kind,
                cancel,
                reply,
            };
            match clis {
                Some(clis) if clis.send(request).await.is_ok() => match answer.recv().await {
                    Ok(status) => status,
                    Err(_) => std::future::pending().await,
                },
                _ => std::future::pending().await,
            }
        })
    }
    #[cfg(not(test))]
    cx.background_executor()
        .spawn(async move { vorkspace_core::accounts::status(kind, &cancel) })
}

#[cfg(test)]
pub(crate) struct Asked {
    pub kind: Kind,
    pub cancel: Arc<AtomicBool>,
    pub reply: async_channel::Sender<CliStatus>,
}
#[cfg(test)]
pub(crate) struct TestClis(pub async_channel::Sender<Asked>);
#[cfg(test)]
impl vorkui::Global for TestClis {}

impl Render for SetupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.arm_blink(window, cx);
        let narrow = window.viewport_size().width < px(NARROW + 48.);
        let (page, centered) = match self.step {
            SetupStep::Name => (self.name_screen(window, cx), false),
            SetupStep::Chief => (self.work_screen(narrow, window, cx), true),
        };
        div()
            .id("setup")
            .debug_selector(|| "setup".into())
            .role(Role::Group)
            .aria_label(self.heading())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // A focused button handles Return itself.
                if event.keystroke.key == "enter" && !event.is_held && this.focus.is_focused(window)
                {
                    this.advance(cx);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if face::lively(window, cx) && this.face.glance(event.position) {
                    cx.notify();
                }
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_color(ink(1.))
            .child(self.face.paint())
            .child(
                titlebar_drag_area()
                    .w_full()
                    .h(px(TITLE_BAR_HEIGHT))
                    .flex_shrink_0(),
            )
            .when(self.step == SetupStep::Chief, |d| {
                d.child(self.back_button(window, cx))
            })
            .child(
                div()
                    .id("setup-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .reveal_focus()
                    .child(
                        div()
                            .min_h(relative(1.))
                            .w_full()
                            .px_6()
                            .pb_5()
                            .flex()
                            .flex_col()
                            .items_center()
                            // Level with the middle of the window, not of the
                            // room under the title bar.
                            .when(centered, |d| d.justify_center().pb(px(TITLE_BAR_HEIGHT)))
                            .child(
                                div()
                                    .w(px(COLUMN_WIDTH))
                                    .max_w_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .children(page),
                            ),
                    ),
            )
            .child(self.skip_button(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of ink at an alpha on the off-white ground.
    fn contrast(alpha: f32) -> f32 {
        let (ink, ground) = (vorkui::Rgba::from(ink(1.)), vorkui::Rgba::from(ground()));
        let light = |ink: f32, ground: f32| {
            let c = ink * alpha + ground * (1. - alpha);
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let mixed = 0.2126 * light(ink.r, ground.r)
            + 0.7152 * light(ink.g, ground.g)
            + 0.0722 * light(ink.b, ground.b);
        let paper =
            0.2126 * ground.r.powf(2.2) + 0.7152 * ground.g.powf(2.2) + 0.0722 * ground.b.powf(2.2);
        (paper + 0.05) / (mixed + 0.05)
    }

    #[test]
    fn ink_reads_clearly_on_the_off_white() {
        // The quietest text, then the quietest outline.
        assert!(contrast(0.62) >= 4.5, "{}", contrast(0.62));
        assert!(contrast(0.55) >= 3., "{}", contrast(0.55));
    }
}
