//! The command, skill and file picker lives beside Input, so typing never rebuilds the transcript
//! or shell. Its popover keeps native text/IME focus in the composer.
use crate::{
    input,
    popover::{Anchor, AnchorSlot, Side, popover},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use vorkspace_core::{
    agent::{AccessMode, BotContext, Settings},
    composer::{self, Token, Trigger},
    files::ProjectFile,
    provider::{Kind, NativeCommand},
    store::{Database, locked},
};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    App, Context, Entity, EventEmitter, Focusable, KeyBinding, MouseButton, Role, SharedString,
    Subscription, Window, actions, div, prelude::*, px,
};

const ROW_HEIGHT: f32 = 48.;
const VISIBLE_ROWS: usize = 6;

actions!(completion, [Accept, Dismiss]);
pub(crate) fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Accept, Some("Completion")),
        KeyBinding::new("escape", Dismiss, Some("Completion")),
    ]);
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Picked {
    Plan,
    Model,
    Permissions,
}

fn mentions_skill(text: &str, ranges: &[std::ops::Range<usize>], name: &str) -> bool {
    ranges
        .iter()
        .any(|range| text[range.clone()].strip_prefix('$') == Some(name))
}

fn invocation(command: &NativeCommand) -> String {
    if command.source == Kind::Codex && command.skill_path.is_some() {
        format!("${}", command.name)
    } else {
        format!("/{}", command.invocation)
    }
}

#[derive(Clone)]
struct Choice {
    label: String,
    detail: String,
    insertion: String,
    badge: Option<&'static str>,
}
fn command_choices(
    token: &Token,
    provider: Kind,
    commands: &[NativeCommand],
    project: bool,
) -> Vec<Choice> {
    let query = token.query.to_lowercase();
    let mut choices = Vec::new();
    if token.trigger == Trigger::Command {
        let mut local = |id: &str, detail: &str| {
            if let Some(score) = composer::score(&query, id) {
                choices.push((
                    // Keep the skills browser in view before the user types a filter.
                    score
                        + if query.is_empty() && id == "skills" {
                            101
                        } else {
                            100
                        },
                    Choice {
                        label: format!("/{id}"),
                        detail: detail.into(),
                        insertion: format!("/{id}"),
                        badge: Some(if id == "review" {
                            provider.label()
                        } else {
                            "Vorkspace"
                        }),
                    },
                ));
            }
        };
        local("compact", "Summarize older messages to free up context");
        local("plan", "Review a plan before building");
        if provider == Kind::Codex {
            local("model", "Choose a model and reasoning effort");
            local("permissions", "Choose what the agent can do");
            local("skills", "Browse Codex skills or type $ in your message");
            if project {
                local("mention", "Find a file in this folder");
                local(
                    "review",
                    "Review uncommitted changes or give specific instructions",
                );
            }
        }
    }
    for command in commands {
        if token.trigger == Trigger::Skill && command.skill_path.is_none() {
            continue;
        }
        // Do not match an automatically added provider prefix unless the
        // user is actually typing that prefix (e.g. /claude:plan).
        let name = if command.name != command.invocation && !command.invocation.starts_with(&query)
        {
            &command.name
        } else {
            &command.invocation
        };
        let score = composer::score(&query, name)
            .into_iter()
            .chain(
                name.rsplit_once(':')
                    .and_then(|(_, leaf)| composer::score(&query, leaf))
                    .map(|n| n.saturating_sub(1)),
            )
            .chain(
                command
                    .aliases
                    .iter()
                    .filter_map(|alias| composer::score(&query, alias)),
            )
            .max()
            .or_else(|| {
                (!query.is_empty() && command.description.to_lowercase().contains(&query))
                    .then_some(-1_000)
            });
        let Some(score) = score else { continue };
        let hint = command.input_hint.clone().unwrap_or_else(|| {
            command
                .subcommands
                .iter()
                .map(|sub| sub.usage.as_deref().unwrap_or(&sub.name))
                .collect::<Vec<_>>()
                .join(" · ")
        });
        let insertion = invocation(command);
        let skill = command.skill_path.is_some()
            || matches!(
                command.origin.as_deref(),
                Some("skill" | vorkspace_core::project_skills::LOCAL_ORIGIN)
            );
        choices.push((
            score,
            Choice {
                label: insertion.clone(),
                detail: [command.description.as_str(), &hint]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                insertion,
                badge: Some(if skill { "Skill" } else { provider.label() }),
            },
        ));
    }
    choices.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| x.label.cmp(&y.label)));
    choices.into_iter().map(|(_, choice)| choice).collect()
}

pub(crate) struct Completion {
    input: Entity<input::Input>,
    cwd: String,
    source: (Database, i64),
    token: Option<Token>,
    dismissed: Option<Token>,
    provider: Kind,
    bot: Option<Box<vorkspace_core::agent::BotContext>>,
    native_commands: Vec<NativeCommand>,
    project_commands: Vec<NativeCommand>,
    native_checked: Option<Instant>,
    selected_skills: Vec<(String, String)>,
    native_loading: bool,
    known: std::collections::HashSet<String>,
    files: Option<Arc<Vec<ProjectFile>>>,
    file_matches: Option<vorkui::Task<()>>,
    choices: Vec<Choice>,
    active: usize,
    navigated: bool,
    scroll: vorkui::ListState,
    loading: bool,
    error: Option<String>,
    generation: usize,
    cancel: Arc<AtomicBool>,
    anchor: AnchorSlot,
    composer_anchor: AnchorSlot,
    _observe: Subscription,
}
impl EventEmitter<Picked> for Completion {}
impl Drop for Completion {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
impl Completion {
    pub(crate) fn new(
        input: Entity<input::Input>,
        cwd: String,
        source: (Database, i64),
        cx: &mut Context<Self>,
    ) -> Self {
        input.update(cx, |input, cx| input.enable_inline_commands(cx));
        let observe = cx.observe(&input, |this, _, cx| this.sync(cx));
        Self {
            input,
            cwd,
            source,
            token: None,
            dismissed: None,
            provider: Kind::Codex,
            bot: None,
            native_checked: None,
            selected_skills: Vec::new(),
            native_commands: Vec::new(),
            project_commands: Vec::new(),
            native_loading: false,
            known: ["/plan", "/compact", "/review"]
                .map(str::to_owned)
                .into_iter()
                .collect(),
            files: None,
            file_matches: None,
            choices: Vec::new(),
            active: 0,
            navigated: false,
            scroll: vorkui::ListState::uniform(0, px(ROW_HEIGHT)),
            loading: false,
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
    pub(crate) fn for_bot(
        &mut self,
        launch: &vorkspace_core::agent::BotContext,
        cx: &mut Context<Self>,
    ) {
        if self
            .bot
            .as_ref()
            .is_some_and(|b| b.projects == launch.projects)
        {
            return;
        }
        self.bot = Some(Box::new(vorkspace_core::agent::BotContext {
            initial_soul: None,
            ..launch.clone()
        }));
        self.reset_catalog(cx);
    }

    pub(crate) fn set_provider(&mut self, provider: &str, cx: &mut Context<Self>) {
        let provider = Kind::from_id(provider);
        if self.provider == provider {
            return;
        }
        self.provider = provider;
        self.reset_catalog(cx);
    }

    fn reset_catalog(&mut self, cx: &mut Context<Self>) {
        self.close_picker();
        self.token = None;
        self.dismissed = None;
        self.selected_skills.clear();
        self.known
            .retain(|s| s.starts_with('@') || matches!(s.as_str(), "/plan" | "/compact"));
        if self.provider == Kind::Codex && self.bot.is_none() {
            self.known.insert("/review".into());
        }
        self.native_commands.clear();
        self.project_commands.clear();
        self.native_checked = None;
        self.sync(cx);
        cx.notify();
    }

    pub(crate) fn set_native_commands(
        &mut self,
        commands: Vec<NativeCommand>,
        cx: &mut Context<Self>,
    ) {
        if !commands.is_empty() && commands.iter().all(|c| c.source != self.provider) {
            return;
        }
        // A running session's inventory supersedes any earlier discovery.
        self.cancel_native_discovery();
        self.native_checked = Some(Instant::now());
        // Publication fills the gap before the provider next reports its
        // catalog. That report owns availability, including an empty list.
        self.project_commands.clear();
        self.replace_commands(commands, cx);
    }

    /// Names and aliases already advertised by this composer catalog.
    pub(crate) fn project_skill_names(&self) -> Vec<String> {
        self.native_commands
            .iter()
            .flat_map(|command| {
                std::iter::once(command.name.clone())
                    .chain(command.aliases.clone())
                    .chain(std::iter::once(command.invocation.clone()))
            })
            .collect()
    }

    /// A local file publication updates only this provider/project's existing
    /// composer catalog and retires any discovery started before the mutation.
    pub(crate) fn set_project_skill(
        &mut self,
        name: &str,
        command: Option<NativeCommand>,
        cx: &mut Context<Self>,
    ) {
        self.cancel_native_discovery();
        let removing = command.is_none();
        self.project_commands.retain(|command| command.name != name);
        if let Some(command) = command.filter(|command| command.source == self.provider) {
            self.project_commands.push(command);
            if self.project_commands.len() > 128 {
                self.project_commands.remove(0);
            }
        }
        let native = self
            .native_commands
            .iter()
            .filter(|command| {
                command.origin.as_deref() != Some(vorkspace_core::project_skills::LOCAL_ORIGIN)
                    && !(removing
                        && command.name == name
                        && (command.skill_path.is_some()
                            || command.origin.as_deref() == Some("skill")))
            })
            .cloned()
            .collect();
        self.replace_commands(native, cx);
    }

    fn replace_commands(&mut self, commands: Vec<NativeCommand>, cx: &mut Context<Self>) {
        for command in &self.native_commands {
            self.known.remove(&invocation(command));
        }
        self.native_commands = commands
            .into_iter()
            .filter(|c| c.source == self.provider)
            .collect();
        for command in &self.project_commands {
            if !self.native_commands.iter().any(|native| {
                native.name == command.name
                    || native.aliases.contains(&command.name)
                    || native.invocation == command.invocation
            }) {
                self.native_commands.push(command.clone());
            }
        }
        self.known
            .extend(self.native_commands.iter().map(invocation));
        self.selected_skills.retain(|(name, path)| {
            self.native_commands
                .iter()
                .any(|c| c.name == *name && c.skill_path.as_ref() == Some(path))
        });
        self.highlight(cx);
        if matches!(self.trigger(), Some(Trigger::Command | Trigger::Skill)) {
            self.error = None;
            self.rank(cx);
        }
        cx.notify();
    }

    pub(crate) fn has_selected_skills(&self) -> bool {
        !self.selected_skills.is_empty()
    }

    pub(crate) fn codex_skills(&self, text: &str) -> Vec<(String, String)> {
        if self.selected_skills.is_empty() {
            return Vec::new();
        }
        let ranges = composer::highlight_ranges(text, &self.known);
        self.selected_skills
            .iter()
            .filter(|(name, _)| mentions_skill(text, &ranges, name))
            .cloned()
            .collect()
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
        let input = self.input.read(cx);
        let token = input
            .completion_token()
            .filter(|token| match token.trigger {
                Trigger::Mention => self.bot.is_none(),
                Trigger::Skill => self.provider == Kind::Codex,
                Trigger::Command => input.content[..token.range.start].trim().is_empty(),
            });
        if token.is_some() && token == self.dismissed {
            return;
        }
        self.dismissed = None;
        if self.token == token {
            return;
        }
        let trigger = token.as_ref().map(|t| t.trigger);
        let previous_trigger = self.trigger();
        if previous_trigger.is_some() && previous_trigger != trigger {
            self.close_picker();
        }
        self.token = token;
        self.active = 0;
        self.navigated = false;
        if trigger == Some(Trigger::Mention) && self.files.is_none() && !self.loading {
            self.load_files(cx);
        }
        self.rank(cx);
        cx.notify();
    }
    /// Picker discovery is read-only and does not reserve a provider turn.
    /// Never use the directory captured when the conversation first opened
    /// as proof that a folder can still be scanned or a CLI may start there.
    fn discovery_settings(
        source: &(Database, i64),
        cwd: &str,
        bot: Option<BotContext>,
    ) -> Result<Settings, String> {
        let mut settings = Settings {
            bot,
            access: AccessMode::ReadOnly,
            ..Default::default()
        };
        let db = locked(&source.0)?;
        let session = db
            .session(source.1)?
            .filter(|session| session.cwd == cwd)
            .ok_or("This session’s folder changed. Reopen the session.")?;
        db.bind_filesystem(&session, &mut settings)?;
        Ok(settings)
    }

    pub(crate) fn folders_changed(&mut self, cx: &mut Context<Self>) {
        self.reset_catalog(cx);
    }

    fn load_files(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let cwd = self.cwd.clone();
        let generation = self.generation;
        let source = self.source.clone();
        let work = cx.background_executor().spawn(async move {
            Self::discovery_settings(&source, &cwd, None)?;
            vorkspace_core::files::list_project_files(&cwd, &cancel)
        });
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
    fn load_native(
        &mut self,
        resolve: impl FnOnce(Kind) -> Option<std::path::PathBuf> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.native_loading
            || !self.provider.is_supported()
            || self.error.is_some()
            || self
                .native_checked
                .is_some_and(|t| t.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        self.native_loading = true;
        self.cancel = Arc::new(AtomicBool::new(false));
        let provider = self.provider;
        let source = self.source.clone();
        let bot = self.bot.as_deref().cloned();
        let cwd = self.cwd.clone();
        let generation = self.generation;
        let cancel = self.cancel.clone();
        let cancelled = cancel.clone();
        let delay = cx.background_executor().timer(Duration::from_millis(80));
        let work = cx.background_executor().spawn(async move {
            delay.await;
            if cancel.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            let settings = Self::discovery_settings(&source, &cwd, bot)?;
            if cancel.load(Ordering::Relaxed) {
                return Err("Stopped".into());
            }
            let Some(binary) = resolve(provider) else {
                return Err(format!("Couldn’t find {}.", provider.label()));
            };
            vorkspace_core::provider::discover_commands(
                vorkspace_core::provider::Request {
                    kind: provider,
                    binary,
                    cwd: cwd.into(),
                    prompt: String::new(),
                    provider_id: None,
                    model: None,
                    settings,
                },
                cancel,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.apply_native_discovery(generation, provider, &cancelled, result, cx);
            });
        })
        .detach();
    }

    fn cancel_native_discovery(&mut self) {
        if self.native_loading {
            self.cancel.store(true, Ordering::Relaxed);
            self.native_loading = false;
        }
    }

    fn apply_native_discovery(
        &mut self,
        generation: usize,
        provider: Kind,
        cancelled: &AtomicBool,
        result: Result<Vec<NativeCommand>, String>,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation
            || self.provider != provider
            || cancelled.load(Ordering::Relaxed)
        {
            return;
        }
        self.native_loading = false;
        match result {
            Ok(commands) => self.set_native_commands(commands, cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
    fn highlight(&mut self, cx: &mut Context<Self>) {
        let text = &self.input.read(cx).content;
        let ranges = composer::highlight_ranges(text, &self.known);
        self.selected_skills
            .retain(|(name, _)| mentions_skill(text, &ranges, name));
        self.input
            .update(cx, |input, cx| input.highlight_composer_tokens(ranges, cx));
    }
    fn rank(&mut self, cx: &mut Context<Self>) {
        // A catalog update can move the row the keyboard selected.
        let selected = self
            .choices
            .get(self.active)
            .filter(|_| self.navigated)
            .map(|choice| choice.insertion.clone());
        self.choices.clear();
        self.navigated = false;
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
                        badge: None,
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
                    this.scroll
                        .reset_with_uniform_height(this.choices.len(), px(ROW_HEIGHT));
                    this.file_matches = None;
                    cx.notify();
                });
            }));
            return;
        }
        self.choices = command_choices(
            token,
            self.provider,
            &self.native_commands,
            self.bot.is_none(),
        );
        let selected = selected.and_then(|insertion| {
            self.choices
                .iter()
                .position(|choice| choice.insertion == insertion)
        });
        self.navigated = selected.is_some();
        self.active =
            selected.unwrap_or_else(|| self.active.min(self.choices.len().saturating_sub(1)));
        self.scroll
            .reset_with_uniform_height(self.choices.len(), px(ROW_HEIGHT));
        self.scroll.scroll_to_reveal_item(self.active);
    }
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.choices.is_empty() {
            self.active =
                (self.active as isize + delta).rem_euclid(self.choices.len() as isize) as usize;
            self.navigated = true;
            self.scroll.scroll_to_reveal_item(self.active);
            cx.notify();
        }
    }
    fn submit_choice(&self, token: &Token, cx: &App) -> Option<usize> {
        if token.trigger == Trigger::Mention || self.navigated {
            return self.choices.get(self.active).map(|_| self.active);
        }
        // A suggestion must match the entire typed token, including text
        // after the caret. Partial or fuzzy hits leave the prompt unchanged.
        let typed = self.input.read(cx).content.get(token.range.clone())?;
        self.choices.iter().position(|choice| {
            choice.insertion.eq_ignore_ascii_case(typed)
                || (token.trigger == Trigger::Command
                    && choice.insertion.starts_with('$')
                    && choice.insertion[1..].eq_ignore_ascii_case(&typed[1..]))
        })
    }
    /// The picker and a typed command submitted with Send use the same local shortcut.
    pub(crate) fn shortcut(&self, text: &str) -> Option<(&'static str, Option<Picked>)> {
        if self.provider != Kind::Codex {
            return None;
        }
        if text.eq_ignore_ascii_case("/model") {
            Some(("", Some(Picked::Model)))
        } else if text.eq_ignore_ascii_case("/permissions") {
            Some(("", Some(Picked::Permissions)))
        } else if text.eq_ignore_ascii_case("/skills") {
            Some(("$", None))
        } else if self.bot.is_none() && text.eq_ignore_ascii_case("/mention") {
            Some(("@", None))
        } else {
            None
        }
    }

    fn pick(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(choice) = self.choices.get(ix).cloned() else {
            return;
        };
        let Some(token) = self.token.as_ref() else {
            return;
        };
        // Validate against the live caret; an asynchronously loaded catalog must
        // never replace a stale range after a move or IME composition.
        let live = self.input.read(cx);
        if live.completion_token().as_ref() != Some(token) {
            return;
        }
        if token.trigger == Trigger::Mention {
            self.known.insert(choice.insertion.clone());
        }
        if let Some(name) = choice.insertion.strip_prefix('$')
            && let Some(path) = self
                .native_commands
                .iter()
                .find(|c| c.name == name)
                .and_then(|c| c.skill_path.as_ref())
            && !self.selected_skills.iter().any(|(n, _)| n == name)
        {
            self.selected_skills.push((name.into(), path.clone()));
        }
        let (insertion, picked) = match self.shortcut(&choice.insertion) {
            Some((replacement, action)) => (replacement.to_owned(), action),
            None => (
                format!("{} ", choice.insertion),
                (choice.insertion == "/plan").then_some(Picked::Plan),
            ),
        };
        let mut range = token.range.clone();
        self.token = None;
        if !matches!(insertion.as_str(), "$" | "@")
            && self.input.read(cx).content[range.end..].starts_with(' ')
        {
            range.end += 1;
        }
        self.input.update(cx, |input, cx| {
            input.replace_completion(range, &insertion, window, cx)
        });
        self.close_picker();
        if let Some(picked) = picked {
            cx.emit(picked);
        }
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
    fn row(&self, ix: usize, cx: &mut Context<Self>) -> vorkui::AnyElement {
        let Some(choice) = self.choices.get(ix) else {
            return div().into_any_element();
        };
        let (symbol, tint) = match choice.insertion.as_str() {
            "/plan" => (input::Command::Plan.icon(), input::Command::Plan.color()),
            "/compact" => ("fold-vertical", content(0.8)),
            "/model" => ("bot", content(0.8)),
            "/permissions" => ("square-lock", content(0.8)),
            "/mention" => ("file", content(0.8)),
            "/review" => ("search", content(0.8)),
            _ if choice.badge.is_some_and(|s| s == self.provider.label()) => {
                ("terminal", content(0.8))
            }
            _ => ("sparkles", accent_color()),
        };
        let insertion = choice.insertion.clone();
        div()
            .id(("completion-row", ix))
            .debug_selector(move || format!("completion-row-{ix}"))
            .w_full()
            .role(Role::ListItem)
            .aria_label(choice.label.clone())
            .px_3()
            .h(px(ROW_HEIGHT))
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
                    .child(if choice.badge.is_none() {
                        vorkspace_ui::file_icons::file_type_icon(&choice.label, false, false, 16.)
                    } else {
                        icon(symbol, 16.).text_color(tint).into_any_element()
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
            .when_some(
                choice
                    .badge
                    .filter(|_| self.trigger() != Some(Trigger::Skill)),
                |d, badge| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.5))
                            .child(badge),
                    )
                },
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(row) = this.choices.iter().position(|c| c.insertion == insertion) {
                    this.pick(row, window, cx);
                }
            }))
            .into_any_element()
    }
}
impl Render for Completion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.token.is_some() && self.input.focus_handle(cx).is_focused(window);
        // A restored draft in a background pane must never start a CLI.
        if open && !cfg!(test) && matches!(self.trigger(), Some(Trigger::Command | Trigger::Skill))
        {
            self.load_native(vorkspace_core::provider::resolve, cx);
        }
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
                if let Some(token) = &this.token
                    && !this.input.read(cx).is_composing()
                {
                    if let Some(choice) = this.submit_choice(token, cx) {
                        this.pick(choice, window, cx);
                        cx.stop_propagation();
                    } else {
                        let command = token.trigger != Trigger::Mention;
                        this.dismiss(cx);
                        if !command {
                            cx.stop_propagation();
                        }
                    }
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
            let entity = cx.entity();
            let rows = vorkui::list(self.scroll.clone(), move |ix, _, cx| {
                entity.update(cx, |this, cx| this.row(ix, cx))
            });
            let weak = cx.weak_entity();
            let title = match self.trigger() {
                Some(Trigger::Mention) => "FILES",
                Some(Trigger::Skill) => "CODEX SKILLS",
                _ if self.provider == Kind::Omp => "COMMANDS",
                _ => "COMMANDS AND SKILLS",
            };
            let anchor = if self.composer_anchor.get().is_some() {
                self.composer_anchor.clone()
            } else {
                self.anchor.clone()
            };
            let count = self.choices.len();
            let detail = if self.native_loading {
                Some(format!("Loading {}…", self.provider.label()))
            } else if self.error.is_some() {
                Some(format!("{} unavailable", self.provider.label()))
            } else if count > VISIBLE_ROWS {
                Some(format!("{} of {count}", self.active + 1))
            } else {
                None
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
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(title)
                                    .when_some(detail.filter(|_| count > 0), |d, detail| {
                                        d.child(detail)
                                    }),
                            )
                            .child(
                                div()
                                    .id("composer-completion-rows")
                                    .min_h_0()
                                    .h(px(ROW_HEIGHT * count.min(VISIBLE_ROWS) as f32))
                                    .overflow_hidden()
                                    .child(rows.size_full()),
                            )
                            .when(self.choices.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_3()
                                        .text_size(px(12.))
                                        .text_color(content(0.45))
                                        .child(SharedString::from(
                                            if self.loading
                                                || self.native_loading
                                                || self.file_matches.is_some()
                                            {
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
                                        ("tab", "complete"),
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
