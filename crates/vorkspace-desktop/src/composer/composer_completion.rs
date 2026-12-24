//! The slash/@ layer lives beside Input, so typing never rebuilds the transcript
//! or shell. Its popover keeps native text/IME focus in the composer.
use crate::{
    input,
    popover::{Anchor, AnchorSlot, Side, popover},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use vorkspace_core::{
    composer::{self, Token, Trigger},
    files::ProjectFile,
    skills::DiscoveredSkill,
};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    App, Context, Entity, EventEmitter, Focusable, KeyBinding, MouseButton, Role, SharedString,
    Subscription, Window, actions, div, prelude::*, px,
};

actions!(completion, [Accept, Dismiss]);
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Accept, Some("Completion")),
        KeyBinding::new("escape", Dismiss, Some("Completion")),
    ]);
}
pub(crate) struct PlanPicked;
#[derive(Clone)]
struct Choice {
    label: String,
    detail: String,
    insertion: String,
    plan: bool,
    file: bool,
}
pub(crate) struct Completion {
    input: Entity<input::Input>,
    cwd: String,
    token: Option<Token>,
    dismissed: Option<Token>,
    skills: Vec<DiscoveredSkill>,
    provider: vorkspace_core::provider::Kind,
    native_commands: Vec<vorkspace_core::provider::NativeCommand>,
    native_loading: bool,
    native_revision: usize,
    disabled_paths: Vec<String>,
    known: std::collections::HashSet<String>,
    files: Option<Arc<Vec<ProjectFile>>>,
    file_matches: Option<vorkui::Task<()>>,
    choices: Vec<Choice>,
    active: usize,
    scroll: vorkui::ScrollHandle,
    loading: bool,
    loaded: Option<Instant>,
    error: Option<String>,
    generation: usize,
    cancel: Arc<AtomicBool>,
    anchor: AnchorSlot,
    composer_anchor: AnchorSlot,
    _observe: Subscription,
}
impl EventEmitter<PlanPicked> for Completion {}
impl Drop for Completion {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Completion {
    pub(crate) fn new(input: Entity<input::Input>, cwd: String, cx: &mut Context<Self>) -> Self {
        Self::create(input, cwd, cx)
    }
    fn create(input: Entity<input::Input>, cwd: String, cx: &mut Context<Self>) -> Self {
        input.update(cx, |input, cx| input.enable_inline_commands(cx));
        let observe = cx.observe(&input, |this, _, cx| this.sync(cx));
        Self {
            input,
            cwd,
            token: None,
            dismissed: None,
            skills: Vec::new(),
            provider: vorkspace_core::provider::Kind::Codex,
            native_commands: Vec::new(),
            native_loading: false,
            native_revision: 0,
            disabled_paths: Vec::new(),
            known: ["/plan", "/compact"]
                .map(str::to_owned)
                .into_iter()
                .collect(),
            files: None,
            file_matches: None,
            choices: Vec::new(),
            active: 0,
            scroll: vorkui::ScrollHandle::new(),
            loading: false,
            loaded: None,
            error: None,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            anchor: AnchorSlot::default(),
            composer_anchor: AnchorSlot::default(),
            _observe: observe,
        }
    }
    pub(crate) fn composer_probe(&self) -> impl IntoElement {
        // Include the composer's 1px border instead of measuring its padded
        // text area, so the menu's edges align with the whole input box.
        div()
            .absolute()
            .inset(px(-1.))
            .child(self.composer_anchor.layout_probe())
    }
    pub(crate) fn set_provider(&mut self, provider: &str, cx: &mut Context<Self>) {
        let provider = vorkspace_core::provider::Kind::from_id(provider);
        if self.provider != provider {
            for command in &self.native_commands {
                self.known.remove(&format!("/{}", command.invocation));
            }
            self.provider = provider;
            self.native_commands.clear();
            self.native_loading = false;
            self.native_revision = self.native_revision.wrapping_add(1);
            if self.trigger() == Some(Trigger::Skill) {
                self.load_native(cx);
                self.rank(cx);
            }
            self.highlight(cx);
            cx.notify();
        }
    }
    pub(crate) fn set_native_commands(
        &mut self,
        commands: Vec<vorkspace_core::provider::NativeCommand>,
        cx: &mut Context<Self>,
    ) {
        self.native_revision = self.native_revision.wrapping_add(1);
        for command in &self.native_commands {
            self.known.remove(&format!("/{}", command.invocation));
        }
        self.native_commands = commands
            .into_iter()
            .filter(|command| command.source == self.provider)
            .collect();
        self.known.extend(
            self.native_commands
                .iter()
                .map(|command| format!("/{}", command.invocation)),
        );
        self.highlight(cx);
        if self.trigger() == Some(Trigger::Skill) {
            self.rank(cx);
        }
        cx.notify();
    }
    fn trigger(&self) -> Option<Trigger> {
        self.token.as_ref().map(|token| token.trigger)
    }
    fn close_picker(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.generation = self.generation.wrapping_add(1);
        self.loading = false;
        self.native_loading = false;
        self.files = None;
        self.file_matches = None;
        self.error = None;
        self.choices.clear();
    }
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.dismissed = self.token.take();
        self.close_picker();
        cx.notify();
    }
    fn sync(&mut self, cx: &mut Context<Self>) {
        self.highlight(cx);
        let token = self.input.read(cx).completion_token();
        if token.is_some() && token == self.dismissed {
            return;
        }
        self.dismissed = None;
        if self.token == token {
            return;
        }
        let trigger = token.as_ref().map(|t| t.trigger);
        if self.trigger().is_some() && self.trigger() != trigger {
            self.close_picker();
        }
        self.token = token;
        self.active = 0;
        match trigger {
            Some(Trigger::Mention) if self.files.is_none() && !self.loading => self.load_files(cx),
            Some(Trigger::Skill) => {
                let disabled = cx
                    .try_global::<vorkspace_ui::preferences::Preferences>()
                    .map(|prefs| prefs.disabled_skill_paths.as_slice())
                    .unwrap_or_default();
                if self.disabled_paths != disabled {
                    self.disabled_paths = disabled.to_vec();
                    self.loaded = None;
                    self.close_picker();
                    self.skills.clear();
                }
                if !self.loading
                    && self
                        .loaded
                        .is_none_or(|at| at.elapsed() > Duration::from_secs(30))
                {
                    self.load_skills(cx);
                }
            }
            _ => {}
        }
        self.rank(cx);
        cx.notify();
    }
    fn load_files(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let cwd = self.cwd.clone();
        let generation = self.generation;
        let work = cx
            .background_executor()
            .spawn(async move { vorkspace_core::files::list_project_files(&cwd, &cancel) });
        cx.spawn(async move |this, cx| {
            let files = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading = false;
                match files {
                    Ok(files) => this.files = Some(Arc::new(files)),
                    Err(error) => this.error = Some(error),
                }
                this.rank(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn load_native(&mut self, cx: &mut Context<Self>) {
        if self.native_loading || !matches!(self.provider, vorkspace_core::provider::Kind::Omp) {
            return;
        }
        self.native_loading = true;
        let native_revision = self.native_revision;
        let provider = self.provider;
        let cwd = self.cwd.clone();
        let generation = self.generation;
        let cancel = self.cancel.clone();
        let work = cx.background_executor().spawn(async move {
            if cancel.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            let Some(binary) = vorkspace_core::provider::resolve(provider) else {
                return Ok(Vec::new());
            };
            vorkspace_core::provider::discover_commands(
                vorkspace_core::provider::Request {
                    kind: provider,
                    binary,
                    cwd: cwd.into(),
                    prompt: String::new(),
                    provider_id: None,
                    model: None,
                    settings: Default::default(),
                },
                cancel,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || this.provider != provider {
                    return;
                }
                this.native_loading = false;
                if this.native_revision != native_revision {
                    return;
                }
                match result {
                    Ok(commands) => this.set_native_commands(commands, cx),
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    fn load_skills(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        self.cancel = Arc::new(AtomicBool::new(false));
        self.load_native(cx);
        let cwd = self.cwd.clone();
        let generation = self.generation;
        let disabled = self.disabled_paths.clone();
        let work = cx.background_executor().spawn(async move {
            vorkspace_core::skills::list_skills(cwd, Some(disabled)).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let skills = work.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                this.loaded = Some(Instant::now());
                this.skills = skills;
                this.known.retain(|token| token.starts_with('@'));
                this.known.extend(["/plan".into(), "/compact".into()]);
                this.known.extend(
                    this.native_commands
                        .iter()
                        .map(|c| format!("/{}", c.invocation)),
                );
                this.known
                    .extend(this.skills.iter().map(|s| format!("/{}", s.name)));
                this.highlight(cx);
                this.rank(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn highlight(&self, cx: &mut Context<Self>) {
        let ranges = composer::highlight_ranges(&self.input.read(cx).content, &self.known);
        self.input
            .update(cx, |input, cx| input.highlight_composer_tokens(ranges, cx));
    }
    fn rank(&mut self, cx: &mut Context<Self>) {
        self.choices.clear();
        let Some(token) = &self.token else {
            return;
        };
        if token.trigger == Trigger::Mention {
            self.file_matches = None;
            let Some(files) = self.files.clone() else {
                return;
            };
            let query = token.query.clone();
            let task = cx.background_executor().spawn(async move {
                composer::rank_files(&files, &query, 60)
                    .into_iter()
                    .map(|file| Choice {
                        label: file.name.clone(),
                        detail: file.relative.clone(),
                        insertion: composer::mention_text(&file.relative),
                        plan: false,
                        file: true,
                    })
                    .collect::<Vec<_>>()
            });
            self.file_matches = Some(cx.spawn(async move |this, cx| {
                let matches = task.await;
                let _ = this.update(cx, |this, cx| {
                    let Some(token) = &this.token else {
                        return;
                    };
                    if let Some(choice) = matches
                        .first()
                        .filter(|choice| choice.detail == token.query)
                    {
                        this.known.insert(choice.insertion.clone());
                        this.highlight(cx);
                    }
                    this.choices = matches;
                    this.active = 0;
                    this.scroll.scroll_to_item(0);
                    this.file_matches = None;
                    cx.notify();
                });
            }));
            return;
        } else {
            let mut choices = Vec::new();
            for (id, label, detail) in [
                (
                    "compact",
                    "Compact context",
                    "Summarize older conversation context to free space",
                ),
                ("plan", "Plan mode", "Review a plan before building"),
            ] {
                if let Some(score) = composer::score(&token.query, &format!("{id} {label}")) {
                    choices.push((
                        score + 100,
                        Choice {
                            label: label.into(),
                            detail: detail.into(),
                            insertion: format!("/{id}"),
                            plan: id == "plan",
                            file: false,
                        },
                    ));
                }
            }
            for command in &self.native_commands {
                if let Some(score) = composer::score(
                    &token.query,
                    &format!(
                        "{} {} {}",
                        command.invocation,
                        command.description,
                        command.aliases.join(" ")
                    ),
                ) {
                    choices.push((
                        score,
                        Choice {
                            label: command.invocation.trim_start_matches('/').into(),
                            detail: {
                                let hint = command.input_hint.clone().unwrap_or_else(|| {
                                    command
                                        .subcommands
                                        .iter()
                                        .map(|subcommand| {
                                            subcommand.usage.as_deref().unwrap_or(&subcommand.name)
                                        })
                                        .collect::<Vec<_>>()
                                        .join(" · ")
                                });
                                [command.description.clone(), hint]
                                    .into_iter()
                                    .filter(|part| !part.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            },
                            insertion: format!("/{}", command.invocation),
                            plan: false,
                            file: false,
                        },
                    ));
                }
            }
            for skill in &self.skills {
                if matches!(
                    skill.name.as_str(),
                    "plan" | "compact" | "bot" | "vorkspace"
                ) {
                    continue;
                }
                if let Some(score) = composer::score(
                    &token.query,
                    &format!("{} {}", skill.name, skill.description),
                ) {
                    choices.push((
                        score,
                        Choice {
                            label: skill.name.trim_start_matches('/').into(),
                            detail: if skill.description.is_empty() {
                                format!("{} · {}", skill.scope, skill.source)
                            } else {
                                skill.description.clone()
                            },
                            insertion: format!("/{}", skill.name),
                            plan: false,
                            file: false,
                        },
                    ));
                }
            }
            choices.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.label.cmp(&y.label)));
            let limit = if self.native_commands.is_empty() {
                60
            } else {
                usize::MAX
            };
            self.choices = choices.into_iter().take(limit).map(|(_, c)| c).collect();
        }
        self.active = self.active.min(self.choices.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.active);
    }
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.choices.is_empty() {
            self.active =
                (self.active as isize + delta).rem_euclid(self.choices.len() as isize) as usize;
            self.scroll.scroll_to_item(self.active);
            cx.notify();
        }
    }
    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = self.choices.get(ix).cloned() else {
            return;
        };
        let Some(token) = self.token.take() else {
            return;
        };
        // Validate against the live caret; an asynchronously loaded catalog must
        // never replace a stale range after a move or IME composition.
        let live = self.input.read(cx);
        if live.completion_token().as_ref() != Some(&token) {
            return;
        }
        if choice.file {
            self.known.insert(choice.insertion.clone());
        }
        let insertion = format!("{} ", choice.insertion);
        let mut range = token.range;
        if self.input.read(cx).content[range.end..].starts_with(' ') {
            range.end += 1;
        }
        self.input.update(cx, |input, cx| {
            input.replace_completion(range, &insertion, window, cx)
        });
        self.close_picker();
        if choice.plan {
            cx.emit(PlanPicked);
        }
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
}
impl Render for Completion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.token.is_some() && self.input.focus_handle(cx).is_focused(window);
        let mut root = div()
            .debug_selector(|| "composer-text-field".into())
            .relative()
            .w_full()
            .child(self.anchor.layout_probe())
            .key_context(if open { "Completion" } else { "" })
            .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                if this.token.is_some() && !this.input.read(cx).is_composing() {
                    this.step(-1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                if this.token.is_some() && !this.input.read(cx).is_composing() {
                    this.step(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Submit, window, cx| {
                if this.token.is_some() && !this.input.read(cx).is_composing() {
                    if !this.choices.is_empty() {
                        this.pick(this.active, window, cx);
                    } else {
                        this.dismiss(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &Accept, window, cx| {
                this.pick(this.active, window, cx);
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                this.dismiss(cx);
                cx.stop_propagation();
            }))
            .child(self.input.clone());
        if open {
            let rows: Vec<_> = self
                .choices
                .iter()
                .enumerate()
                .map(|(ix, choice)| {
                    let command = choice.plan.then_some(input::Command::Plan);
                    div()
                        .id(("completion-row", ix))
                        .role(Role::ListItem)
                        .aria_label(choice.label.clone())
                        .px_3()
                        .py_1p5()
                        .rounded(px(radius::CONTROL))
                        .flex()
                        .items_center()
                        .gap_2()
                        .bg(if ix == self.active {
                            content(0.1)
                        } else {
                            content(0.)
                        })
                        .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
                        .child(
                            div()
                                .size(px(30.))
                                .flex_shrink_0()
                                .rounded(px(radius::CONTROL))
                                .bg(content(0.05))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if choice.file {
                                    vorkspace_ui::file_icons::file_type_icon(
                                        &choice.label,
                                        false,
                                        false,
                                        16.,
                                    )
                                } else {
                                    icon(
                                        command.map(input::Command::icon).unwrap_or("sparkles"),
                                        16.,
                                    )
                                    .text_color(
                                        command.map_or_else(accent_color, input::Command::color),
                                    )
                                    .into_any_element()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .truncate()
                                        .child(choice.label.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(content(0.45))
                                        .truncate()
                                        .child(choice.detail.clone()),
                                ),
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, window, cx| this.pick(ix, window, cx)))
                        .into_any_element()
                })
                .collect();
            let weak = cx.weak_entity();
            let title = if self
                .token
                .as_ref()
                .is_some_and(|t| t.trigger == Trigger::Mention)
            {
                "FILES"
            } else {
                "SKILLS & COMMANDS"
            };
            let anchor = if self.composer_anchor.get().is_some() {
                self.composer_anchor.clone()
            } else {
                self.anchor.clone()
            };
            let bounds = anchor.get().unwrap_or_default();
            let width = bounds
                .size
                .width
                .as_f32()
                .min((window.viewport_size().width.as_f32() - 16.).max(0.));
            let gap = 6.;
            // Limit the scrollable card to the room above the composer; the
            // shared popover placement then has no reason to flip below it.
            let max_height = (bounds.top().as_f32() - gap - 8.).clamp(0., 400.);
            root = root.child(
                popover("composer-completions", Anchor::Slot(anchor))
                    .side(Side::Top)
                    .gap(gap)
                    .width(width)
                    .max_height(max_height)
                    .on_dismiss(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| this.dismiss(cx));
                    })
                    .child(
                        div()
                            .id("composer-completion-list")
                            .role(Role::ListBox)
                            .aria_label(title)
                            .p_2()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .text_size(px(10.))
                                    .text_color(content(0.4))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .id("composer-completion-rows")
                                    .min_h_0()
                                    .max_h(px(320.))
                                    .pr_1()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.scroll)
                                    .children(rows),
                            )
                            .when(self.choices.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_3()
                                        .text_size(px(12.))
                                        .text_color(content(0.45))
                                        .child(SharedString::from(
                                            if self.loading || self.file_matches.is_some() {
                                                "Loading…".to_owned()
                                            } else {
                                                self.error
                                                    .clone()
                                                    .unwrap_or_else(|| "No matches".into())
                                            },
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .mt_1()
                                    .px_2()
                                    .pt_1p5()
                                    .pb_1()
                                    .border_t_1()
                                    .border_color(content(0.07))
                                    .child(vorkspace_ui::fluid::key_hints(&[
                                        ("↑↓", "navigate"),
                                        ("↵", "select"),
                                        ("tab", "select"),
                                        ("esc", "dismiss"),
                                    ])),
                            ),
                    ),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests;
