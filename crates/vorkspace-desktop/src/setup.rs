//! The first-launch steps: a name, the CLIs on this Mac, and how Chief starts.
//! Every choice belongs to an existing setting. This view only collects them.
use crate::{
    avatar,
    bots::initial_access,
    controls::{button, icon_button, primary_button, secondary_button},
    conversation::bot_settings::starting_access,
    input::{self, Input},
    pickers::{ModelList, ModelPicked, cached_model_name},
    popover::{
        Align, Anchor, AnchorSlot, Menu, MenuEvent, MenuItem, menu_popover, titlebar_drag_area,
    },
    settings::{
        Preferences,
        widgets::{segmented, setting_card, setting_row},
    },
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use vorkspace_core::{
    accounts::CliStatus, agent::AccessMode, bot::Bot, provider::Kind, store::SetupStep,
};
use vorkspace_ui::{clock::Instant, fluid, radius, reveal::ease_out, theme::*};
use vorkui::{
    AnyElement, ClipboardItem, Context, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, Role, ScrollHandle, SharedString, Subscription, Task, Window, div,
    prelude::*, px,
};

/// Chief's eyes stay shut for a moment, then open once.
const ASLEEP: Duration = Duration::from_millis(350);
const WAKING: Duration = Duration::from_millis(260);
const COLUMN_WIDTH: f32 = 560.;
/// Below this, a row's controls move under its label.
const NARROW: f32 = 520.;

pub(crate) enum SetupEvent {
    Step(SetupStep),
    Changed {
        before: Box<Preferences>,
        after: Box<Preferences>,
    },
    AddFolders,
    RemoveFolder(String),
    /// Leave setup for good, either into Chief's chat or to Home.
    Done {
        open_chat: bool,
    },
}

pub(crate) struct SetupView {
    pub(crate) step: SetupStep,
    bot: Option<Bot>,
    /// Opened again from Home or Settings, after the first launch.
    again: bool,
    prefs: Preferences,
    folders: Vec<String>,
    name: Entity<Input>,
    /// One per `Kind::ALL`. `None` while its check runs.
    clis: [Option<CliStatus>; Kind::ALL.len()],
    generation: u64,
    cancel: Arc<AtomicBool>,
    /// The chosen CLI. Until there is one, the best one found is used.
    cli: Option<Kind>,
    model_menu: Option<(Entity<Menu>, [Subscription; 2])>,
    model_anchor: AnchorSlot,
    pub(crate) error: Option<String>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    shown: Option<Instant>,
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

impl SetupView {
    /// `step` is where an unfinished setup was left, or `None` to go through it again.
    pub(crate) fn new(
        step: Option<SetupStep>,
        bot: Option<Bot>,
        prefs: Preferences,
        folders: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        // A name already left blank stays blank.
        let suggestion = (step == Some(SetupStep::Name) && prefs.profile_name.is_empty())
            .then(suggested_name)
            .flatten();
        let saved = suggestion.unwrap_or_else(|| prefs.profile_name.clone());
        let name = cx.new_entity(|cx| {
            let mut input = Input::field("Your name", "Your name", content(0.5), cx);
            input.set_max_chars(80);
            input.set_text(saved, cx);
            input
        });
        let submitted = cx.subscribe(&name, |this, _, _: &input::Submitted, cx| this.advance(cx));
        let mut this = Self {
            step: step.unwrap_or_default(),
            bot,
            again: step.is_none(),
            cli: prefs.default_provider.as_deref().and_then(Kind::parse),
            prefs,
            folders,
            name,
            clis: Default::default(),
            generation: 0,
            cancel: Default::default(),
            model_menu: None,
            model_anchor: AnchorSlot::default(),
            error: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            shown: None,
            _name_events: [submitted],
        };
        // Start now, so the answers are usually there by the time they are shown.
        this.check(cx);
        this
    }

    pub(crate) fn set_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        if &self.prefs != prefs {
            self.prefs = prefs.clone();
            cx.notify();
        }
    }
    pub(crate) fn set_folders(&mut self, folders: &[String], cx: &mut Context<Self>) {
        if self.folders != folders {
            self.folders = folders.to_vec();
            cx.notify();
        }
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
    /// The installed CLIs, and the chosen one before its check has finished.
    fn found(&self) -> Vec<Kind> {
        Kind::ALL
            .into_iter()
            .filter(|kind| match self.status(*kind) {
                Some(status) => *status != CliStatus::Missing,
                None => self.cli == Some(*kind),
            })
            .collect()
    }
    /// The CLI Chief will use: the choice if it is installed, else one that is
    /// signed in, else any that was found.
    fn selected(&self) -> Option<Kind> {
        let found = self.found();
        self.cli
            .filter(|kind| found.contains(kind))
            .or_else(|| {
                let ready = |kind: &&Kind| self.status(**kind) == Some(&CliStatus::SignedIn);
                found.iter().find(ready).copied()
            })
            .or(found.first().copied())
    }
    fn select(&mut self, kind: Kind, cx: &mut Context<Self>) {
        self.cli = Some(kind);
        self.edit(cx, |prefs| prefs.default_provider = Some(kind.id().into()));
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        match self.step {
            SetupStep::Name => {
                let name = self.name.read(cx).content.trim().to_owned();
                self.edit(cx, |prefs| prefs.profile_name = name);
                self.show(SetupStep::Clis, cx);
            }
            SetupStep::Clis => self.show(SetupStep::Chief, cx),
            SetupStep::Chief => {
                // A chat belongs to one CLI. Never start Chief's on a guess.
                let cli = self.selected();
                if let Some(kind) = cli {
                    self.select(kind, cx);
                } else if self.checking() {
                    return;
                }
                cx.emit(SetupEvent::Done {
                    open_chat: cli.is_some(),
                });
            }
        }
    }
    /// Escape and Back. The first step has nowhere to go back to, so it skips.
    pub(crate) fn back(&mut self, cx: &mut Context<Self>) {
        match self.step {
            SetupStep::Name => cx.emit(SetupEvent::Done { open_chat: false }),
            SetupStep::Clis => self.show(SetupStep::Name, cx),
            SetupStep::Chief => self.show(SetupStep::Clis, cx),
        }
    }
    fn show(&mut self, step: SetupStep, cx: &mut Context<Self>) {
        self.step = step;
        self.model_menu = None;
        self.error = None;
        self.scroll.set_offset(Default::default());
        cx.emit(SetupEvent::Step(step));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn step_for_capture(&mut self, step: SetupStep, cx: &mut Context<Self>) {
        self.show(step, cx);
    }

    fn open_models(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.prefs.default_models.get(kind.id()).cloned();
        let list = cx.new_entity(|cx| ModelList::new_for(kind, model, cx));
        let focus = list.read(cx).search_focus(cx);
        let picked = cx.subscribe_in(
            &list,
            window,
            |this, _, picked: &ModelPicked, window, cx| {
                let ModelPicked(kind, model) = picked;
                this.select(*kind, cx);
                this.edit(cx, |prefs| {
                    match model {
                        Some(model) => prefs.default_models.insert(kind.id().into(), model.clone()),
                        None => prefs.default_models.remove(kind.id()),
                    };
                });
                this.model_menu = None;
                window.focus(&this.focus, cx);
            },
        );
        let menu = cx.new_entity(|cx| {
            Menu::new(
                "Model",
                vec![MenuItem::Custom(list.into(), focus)],
                window,
                cx,
            )
            .width(400.)
        });
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            this.model_menu = None;
            cx.notify();
        });
        self.model_menu = Some((menu, [picked, closed]));
        cx.notify();
    }

    fn bot_name(&self) -> String {
        self.bot.as_ref().map_or("Chief".into(), Bot::label)
    }
    fn heading(&self) -> String {
        match self.step {
            SetupStep::Name => format!("Hi, I’m {}", self.bot_name()),
            SetupStep::Clis => "Check your CLIs".into(),
            SetupStep::Chief => format!("Set up {}", self.bot_name()),
        }
    }

    /// How far Chief's eyes are open this frame.
    fn open_eyes(&mut self, window: &mut Window, cx: &vorkui::App) -> f32 {
        if cx.reduce_motion() {
            return 1.;
        }
        let awake = self.shown.get_or_insert_with(Instant::now).elapsed();
        if awake >= ASLEEP + WAKING {
            return 1.;
        }
        window.request_animation_frame();
        ease_out(awake.saturating_sub(ASLEEP).as_secs_f32() / WAKING.as_secs_f32())
    }

    fn name_step(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let eyes = self.open_eyes(window, cx);
        let face = self.bot.as_ref().map(|bot| {
            div()
                .debug_selector(|| "setup-face".into())
                .mb_4()
                .child(avatar::waking_avatar(bot, eyes, 56.))
                .into_any_element()
        });
        let field = div()
            .debug_selector(|| "setup-name".into())
            .mt_2()
            .w(px(280.))
            .max_w_full()
            .rounded(px(radius::CONTROL))
            .bg(content(0.07))
            .border_1()
            .border_color(composer_border(
                self.name.focus_handle(cx).is_focused(window),
            ))
            .px_2()
            .py_1p5()
            .child(self.name.clone());
        face.into_iter()
            .chain([
                self.title().into_any_element(),
                lead("Tell me what you want. I’ll do it, or bring in teammates when they help.")
                    .into_any_element(),
                div()
                    .mt_5()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("What should I call you?")
                    .into_any_element(),
                field.into_any_element(),
                hint("Optional. It’s saved on this Mac, and my CLI sees it when we chat.")
                    .mt_2()
                    .into_any_element(),
            ])
            .collect()
    }

    fn title(&self) -> Div {
        let title = self.heading();
        div()
            .id("setup-title")
            .role(Role::Heading)
            .aria_label(&title)
            .text_size(px(20.))
            .line_height(px(28.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title)
    }

    fn cli_step(&self, stacked: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let checking = self.checking();
        let missing = self
            .clis
            .iter()
            .all(|status| *status == Some(CliStatus::Missing));
        let name = self.bot_name();
        let summary = if missing {
            format!("{name} needs one of these to reply. You can carry on and install it later.")
        } else {
            format!("{name} works through a CLI you’re signed in to. One is enough.")
        };
        let again = secondary_button("setup-check", "Check again", false, checking)
            .debug_selector(|| "setup-check".into())
            .child(if checking {
                "Checking…"
            } else {
                "Check again"
            })
            .when(!checking, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.check(cx)))
            });
        let rows = Kind::ALL
            .into_iter()
            .enumerate()
            .map(|(index, kind)| self.cli_row(index == 0, kind, stacked, cx));
        vec![
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(self.title())
                .child(again)
                .into_any_element(),
            lead(summary).into_any_element(),
            setting_card().mt_5().children(rows).into_any_element(),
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
        };
        let mut controls = Vec::new();
        match self.status(kind) {
            Some(CliStatus::Missing) => {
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

    fn chief_step(&self, stacked: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let name = self.bot_name();
        let chatting = self.bot.as_ref().is_some_and(|b| b.session_id.is_some());
        let summary = if chatting {
            format!(
                "{name}’s current chat keeps its own CLI, model and permissions. These apply to new conversations."
            )
        } else {
            "You can change any of this later, in the chat or in Settings.".into()
        };
        let mut rows = vec![self.choice_row(stacked, cx)];
        if let Some(kind) = self.selected() {
            rows.push(self.model_row(kind, stacked, cx));
            rows.push(self.access_row(kind, stacked, cx));
        }
        rows.extend(self.folder_rows(stacked, cx));
        vec![
            self.title().into_any_element(),
            lead(summary).into_any_element(),
            setting_card().mt_5().children(rows).into_any_element(),
        ]
    }

    fn choice_row(&self, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let found = self.found();
        let Some(selected) = self.selected() else {
            let detail: SharedString = if self.checking() {
                "Checking what’s on this Mac…".into()
            } else {
                "None found. Install one and sign in, then open setup again from Settings → General."
                    .into()
            };
            return setting_row(true, "CLI", Some(detail), vec![], stacked)
                .debug_selector(|| "setup-no-cli".into())
                .into_any_element();
        };
        let detail: SharedString = match self.status(selected) {
            Some(CliStatus::SignedIn) => "Installed and signed in.".into(),
            Some(CliStatus::SignedOut) => format!(
                "Not signed in yet. Run “{}” in a terminal before you send a message.",
                selected.login_hint()
            )
            .into(),
            Some(CliStatus::Unknown(reason)) => reason.clone().into(),
            _ => "Checking…".into(),
        };
        let control = if let [only] = found.as_slice() {
            div()
                .text_size(px(12.))
                .line_height(px(20.))
                .text_color(content(0.85))
                .child(only.label())
                .into_any_element()
        } else {
            let options: Vec<_> = found.iter().map(|k| (k.id(), k.label())).collect();
            segmented(
                "setup-cli",
                "CLI",
                selected.id(),
                &options,
                cx,
                |this: &mut Self, id, cx| this.select(Kind::from_id(id), cx),
            )
        };
        setting_row(true, "CLI", Some(detail), vec![control], stacked).into_any_element()
    }

    fn model_row(&self, kind: Kind, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = match self.prefs.default_models.get(kind.id()) {
            Some(model) => cached_model_name(kind, Some(model)),
            None => "Default".into(),
        };
        let open = self.model_menu.is_some();
        let control = secondary_button("setup-model", format!("Model: {label}"), false, false)
            .debug_selector(|| "setup-model".into())
            .aria_expanded(open)
            .max_w(px(240.))
            .child(self.model_anchor.probe())
            .child(div().min_w_0().truncate().child(label))
            .child(icon("chevron-down-hi", 14.))
            .relative()
            .on_click(cx.listener(move |this, _, window, cx| this.open_models(kind, window, cx)));
        setting_row(
            false,
            "Model",
            Some(format!("Default leaves the choice to {}.", kind.label()).into()),
            vec![control.into_any_element()],
            stacked,
        )
        .into_any_element()
    }

    fn access_row(&self, kind: Kind, stacked: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = initial_access(&self.prefs, kind);
        let mut modes: Vec<_> = starting_access(kind).collect();
        if current == AccessMode::ReadOnly {
            let read_only = (
                current.id(),
                current.label(),
                "Inspect without changing files.",
            );
            modes.insert(0, read_only);
        }
        let hint = modes
            .iter()
            .find(|(id, ..)| *id == current.id())
            .map_or("", |(_, _, hint)| *hint);
        let detail = if current == AccessMode::Supervised {
            hint.to_owned()
        } else {
            format!("{hint} Supervised asks you first.")
        };
        let control = if let [(_, label, _)] = modes.as_slice() {
            div()
                .text_size(px(12.))
                .line_height(px(20.))
                .text_color(content(0.85))
                .child(*label)
                .into_any_element()
        } else {
            let options: Vec<_> = modes.iter().map(|(id, label, _)| (*id, *label)).collect();
            segmented(
                "setup-access",
                "Permissions",
                current.id(),
                &options,
                cx,
                |this: &mut Self, id, cx| {
                    this.edit(cx, |prefs| prefs.default_access = Some(id.into()))
                },
            )
        };
        setting_row(
            false,
            "Permissions",
            Some(detail.into()),
            vec![control],
            // Several modes are wider than the room beside their explanation.
            stacked || modes.len() > 1,
        )
        .into_any_element()
    }

    fn folder_rows(&self, stacked: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let add = secondary_button("setup-add-folder", "Add folder", false, false)
            .debug_selector(|| "setup-add-folder".into())
            .child(icon("plus", 13.))
            .child("Add folder")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(SetupEvent::AddFolders)));
        let detail = if self.folders.is_empty() {
            "Shared with your whole team. You can also chat without one."
        } else {
            "Your whole team can use these and everything in them."
        };
        let mut rows = vec![
            setting_row(
                false,
                "Folders",
                Some(detail.into()),
                vec![add.into_any_element()],
                stacked,
            )
            .into_any_element(),
        ];
        rows.extend(self.folders.iter().enumerate().map(|(index, root)| {
            let remove = root.clone();
            div()
                .debug_selector(move || format!("setup-folder-{index}"))
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .h(px(32.))
                .border_t_1()
                .border_color(content(0.05))
                .text_size(px(12.))
                .text_color(content(0.85))
                .child(icon("folder", 14.))
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(200.))
                        .truncate()
                        .child(crate::workspace::project_name(root)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(content(0.5))
                        .child(crate::panel_kit::home_relative(Path::new(root))),
                )
                .child(
                    icon_button(
                        ("setup-remove-folder", index),
                        format!("Remove {root}"),
                        true,
                    )
                    .debug_selector(move || format!("setup-remove-folder-{index}"))
                    .cursor_pointer()
                    .hover(|s| s.bg(fluid::hover(0.1)))
                    .child(icon("x", 12.))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SetupEvent::RemoveFolder(remove.clone()))
                    })),
                )
                .into_any_element()
        }));
        rows
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let leave = if self.again { "Close" } else { "Skip setup" };
        let (next, waiting): (SharedString, bool) = match (self.step, self.selected()) {
            (SetupStep::Chief, None) if !self.checking() => ("Go to Home".into(), false),
            (SetupStep::Chief, cli) => {
                (format!("Talk to {}", self.bot_name()).into(), cli.is_none())
            }
            _ => ("Continue".into(), false),
        };
        div()
            .flex_shrink_0()
            .pt(px(20.))
            .flex()
            .items_center()
            .gap_2()
            .when(self.step != SetupStep::Name, |d| {
                d.child(
                    secondary_button("setup-back", "Back", false, false)
                        .debug_selector(|| "setup-back".into())
                        .child("Back")
                        .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                )
            })
            .child(
                primary_button("setup-next", next.clone(), waiting)
                    .debug_selector(|| "setup-next".into())
                    .child(next)
                    .on_click(cx.listener(|this, _, _, cx| this.advance(cx))),
            )
            .child(div().flex_1())
            .child(
                button("setup-skip", leave, true)
                    .debug_selector(|| "setup-skip".into())
                    .rounded(px(radius::CONTROL))
                    .px(px(6.))
                    // Its text, not its focus fill, meets the column's edge.
                    .mr(px(-6.))
                    .py_1()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(0.5))
                    .cursor_pointer()
                    .hover(|s| s.text_color(content(1.)))
                    .child(leave)
                    .on_click(
                        cx.listener(|_, _, _, cx| cx.emit(SetupEvent::Done { open_chat: false })),
                    ),
            )
    }
}

fn unknown_step(kind: Kind) -> String {
    match kind {
        Kind::Omp => "Run it in a terminal to see your account.".into(),
        kind => format!("If it isn’t, run “{}” in a terminal.", kind.login_hint()),
    }
}

fn lead(text: impl Into<SharedString>) -> Div {
    div()
        .mt_2()
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(content(0.7))
        .child(text.into())
}
fn hint(text: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(content(0.5))
        .child(text)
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
        let narrow = window.viewport_size().width < px(NARROW + 48.);
        let body = match self.step {
            SetupStep::Name => self.name_step(window, cx),
            SetupStep::Clis => self.cli_step(narrow, cx),
            SetupStep::Chief => self.chief_step(narrow, cx),
        };
        let error = self.error.clone().map(|error| {
            div()
                .id("setup-error")
                .debug_selector(|| "setup-error".into())
                .role(Role::Alert)
                .mt_3()
                .text_size(px(12.))
                .text_color(danger())
                .child(error)
        });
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
            .size_full()
            .flex()
            .flex_col()
            .bg(pane_fill())
            .text_color(content(1.))
            .child(
                titlebar_drag_area()
                    .w_full()
                    .h(px(TITLE_BAR_HEIGHT))
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .pb(px(TITLE_BAR_HEIGHT))
                    .child(
                        div()
                            .w(px(COLUMN_WIDTH))
                            .max_w_full()
                            .max_h_full()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("setup-scroll")
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .reveal_focus()
                                    .children(body)
                                    .children(error),
                            )
                            .child(self.footer(cx)),
                    ),
            )
            .children(self.model_menu.as_ref().map(|(menu, _)| {
                menu_popover(menu, Anchor::Slot(self.model_anchor.clone()), cx).align(Align::End)
            }))
    }
}
