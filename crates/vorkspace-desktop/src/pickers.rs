use vorkspace_ui::radius;
// The pickers that open as flyouts beside a menu row: the model flyout and
// the searchable project picker. Each
// owns a search field; arrows and Enter in it move and pick in the list.
use crate::{input, workspace::project_name};
use vorkspace_core::catalog::{self, ModelRows};
use vorkspace_core::provider::Kind;
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable, Role,
    SharedString, Subscription, Window, div, prelude::*, px,
};

/// Friendly names used before a provider's live catalog arrives.
pub(crate) const CLAUDE_MODELS: &[(&str, &str)] = &[
    ("claude-sonnet-5", "Claude Sonnet 5"),
    ("claude-opus-5", "Claude Opus 5"),
    ("claude-opus-5-5", "Claude Opus 5.5"),
    ("claude-fable-5", "Claude Fable 5"),
    ("claude-opus-4-6", "Opus 4.6"),
    ("claude-sonnet-4-6", "Sonnet 4.6"),
    ("claude-haiku-4-5", "Haiku 4.5"),
    ("claude-opus-4-5", "Opus 4.5"),
];

/// The display name for a model id; `None` is the provider's default.
pub(crate) fn model_name(kind: Kind, model: Option<&str>) -> SharedString {
    if model.is_some_and(contains_account_id) {
        return kind.label().into();
    }
    match model {
        None => kind.label().into(),
        Some("sonnet") => "Sonnet".into(),
        Some("opus") => "Opus".into(),
        Some("haiku") => "Haiku".into(),
        Some(id) => CLAUDE_MODELS
            .iter()
            .find(|(model, _)| *model == id)
            .map_or_else(
                || {
                    if let Some(name) = id.strip_prefix("gpt-") {
                        let parts = name
                            .split('-')
                            .map(|part| match part {
                                "codex" => "Codex".into(),
                                "sol" => "Sol".into(),
                                "astra" => "Astra".into(),
                                "mini" => "Mini".into(),
                                "max" => "Max".into(),
                                other => other.to_owned(),
                            })
                            .collect::<Vec<String>>()
                            .join("-");
                        format!("GPT-{parts}").into()
                    } else {
                        id.to_owned().into()
                    }
                },
                |(_, name)| (*name).into(),
            ),
    }
}

/// Account metadata is never a model label, including stale fixture responses.
pub(crate) fn model_display_name(kind: Kind, id: &str, name: &str) -> SharedString {
    if name.trim().is_empty() || contains_account_id(name) {
        model_name(kind, Some(id))
    } else {
        name.to_owned().into()
    }
}
/// A model's name from a cached catalog, else its friendly fallback.
pub(crate) fn cached_model_name(kind: Kind, id: Option<&str>) -> SharedString {
    id.and_then(|id| catalog::cached_name(kind, id).map(|name| model_display_name(kind, id, &name)))
        .unwrap_or_else(|| model_name(kind, id))
}
/// saveRecentModelChoice: the pick moves to the front of the six recents.
pub(crate) fn remember_model(kind: Kind, model: Option<String>, cx: &mut vorkui::App) {
    crate::preference_writes::remember(cx, |prefs| {
        let choice = vorkspace_ui::preferences::ModelChoice {
            provider: kind.id().into(),
            model,
        };
        prefs.recent_models.retain(|old| old != &choice);
        prefs.recent_models.insert(0, choice);
        prefs.recent_models.truncate(6);
    });
}
fn contains_account_id(value: &str) -> bool {
    value.match_indices("account-").any(|(offset, _)| {
        let tail = &value[offset + "account-".len()..];
        let end = tail
            .find(|c: char| !c.is_ascii_hexdigit() && c != '-')
            .unwrap_or(tail.len());
        let token = tail[..end].trim_end_matches('-');
        let canonical = token.len() == 36
            && token.bytes().enumerate().all(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            });
        (token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit())) || canonical
    })
}

#[cfg(test)]
mod model_label_tests;

fn search_field<T: 'static>(
    label: &'static str,
    placeholder: &'static str,
    placeholder_alpha: f32,
    cx: &mut Context<T>,
) -> Entity<input::Input> {
    cx.new_entity(|cx| input::Input::field(label, placeholder, content(placeholder_alpha), cx))
}

struct ModelEntry {
    kind: Kind,
    id: Option<String>,
    name: SharedString,
    enabled: bool,
}

/// The model the next turn uses; `None` is the provider's default.
pub(crate) struct ModelPicked(pub Kind, pub Option<String>);

/// ModelFlyout: providers down a rail on the left, a search field over the
/// selected provider's models on the right. Switching providers is available
/// between turns.
pub(crate) struct ModelList {
    provider: Kind,
    current: Option<String>,
    catalogs: Vec<(Kind, ModelRows)>,
    errors: Vec<(Kind, String)>,
    pick_error: Option<String>,
    loading: Vec<Kind>,
    missing: Vec<Kind>,
    hidden: Vec<String>,
    tab: Kind,
    highlighted: usize,
    search: Entity<input::Input>,
    _changed: Subscription,
}
impl EventEmitter<ModelPicked> for ModelList {}
impl ModelList {
    pub(crate) fn new_for(provider: Kind, current: Option<String>, cx: &mut Context<Self>) -> Self {
        let search = search_field("Search models", "Search models", 0.4, cx);
        let changed = cx.subscribe(&search, |this, _, _: &input::Changed, cx| {
            this.highlighted = this.current_index(cx);
            cx.notify();
        });
        let prefs = cx.try_global::<vorkspace_ui::preferences::Preferences>();
        let hidden = prefs
            .map(|p| p.hidden_providers.clone())
            .unwrap_or_default();
        let tab = prefs
            .and_then(|p| p.model_picker_tab.as_deref())
            .and_then(Kind::parse)
            .filter(|kind| !hidden.iter().any(|id| id == kind.id()))
            .unwrap_or(provider);
        let mut list = Self {
            provider,
            current,
            catalogs: Vec::new(),
            errors: Vec::new(),
            pick_error: None,
            loading: Vec::new(),
            missing: Vec::new(),
            hidden,
            tab,
            highlighted: 0,
            search,
            _changed: changed,
        };
        list.highlighted = list.current_index(cx);
        list.probe_installed(cx);
        list.discover(list.tab, cx);
        list
    }

    fn probe_installed(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let work = cx.background_executor().spawn(async move {
            Kind::ALL
                .into_iter()
                .filter(|kind| vorkspace_core::provider::resolve(*kind).is_none())
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let missing = work.await;
            let _ = this.update(cx, |this, cx| this.apply_installation_probe(missing, cx));
        })
        .detach();
    }

    fn apply_installation_probe(&mut self, missing: Vec<Kind>, cx: &mut Context<Self>) {
        // A completed catalog outranks an older filesystem probe that finished out of order.

        for kind in missing {
            if !self.catalogs.iter().any(|(provider, _)| *provider == kind)
                && !self.missing.contains(&kind)
            {
                self.missing.push(kind);
            }
        }
        self.use_visible_tab(cx);
        if self.query(cx).is_empty() {
            self.highlighted = self.current_index(cx);
        }
        cx.notify();
    }

    fn use_visible_tab(&mut self, cx: &mut Context<Self>) {
        if !self.provider_visible(self.tab) {
            self.tab = self.provider;
            if !self.catalogs.iter().any(|(k, _)| *k == self.tab)
                && !self.errors.iter().any(|(k, _)| *k == self.tab)
            {
                self.discover(self.tab, cx);
            }
            self.highlighted = self.current_index(cx);
        }
    }

    fn provider_visible(&self, kind: Kind) -> bool {
        kind == self.provider
            || (!self.hidden.iter().any(|id| id == kind.id()) && !self.missing.contains(&kind))
    }

    fn discover(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if cfg!(test) || self.loading.contains(&kind) {
            return;
        }
        self.loading.push(kind);
        self.errors.retain(|(k, _)| *k != kind);
        let work = cx
            .background_executor()
            .spawn(async move { catalog::models(kind) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.loading.retain(|k| *k != kind);
                match result {
                    Ok(models) => {
                        this.catalogs.retain(|(k, _)| *k != kind);
                        this.catalogs.push((kind, models));
                    }
                    Err(error) => this.errors.push((kind, error)),
                }
                this.missing.retain(|k| *k != kind);
                if this
                    .errors
                    .iter()
                    .any(|(k, error)| *k == kind && error.contains("CLI not installed"))
                {
                    this.missing.push(kind);
                }
                this.use_visible_tab(cx);
                if this.query(cx).is_empty() {
                    this.highlighted = this.current_index(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn search_focus(&self, cx: &vorkui::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
    fn query(&self, cx: &vorkui::App) -> String {
        self.search.read(cx).content.to_lowercase()
    }
    fn entries(&self, cx: &vorkui::App) -> Vec<ModelEntry> {
        let kind = self.tab;
        let enabled = self.enabled(kind);
        let mut entries = vec![ModelEntry {
            kind,
            id: None,
            name: "Default".into(),
            enabled,
        }];
        if let Some(prefs) = cx.try_global::<vorkspace_ui::preferences::Preferences>() {
            for choice in &prefs.recent_models {
                if choice.provider == kind.id()
                    && choice.model.is_some()
                    && !entries.iter().any(|entry| entry.id == choice.model)
                {
                    entries.push(ModelEntry {
                        kind,
                        id: choice.model.clone(),
                        name: self.saved_model_name(kind, choice.model.as_deref()),
                        enabled,
                    });
                }
            }
        }
        if let Some((_, catalog)) = self.catalogs.iter().find(|(k, _)| *k == kind) {
            let additional: Vec<_> = catalog
                .iter()
                .filter(|model| {
                    model.id != "default"
                        && !entries
                            .iter()
                            .any(|entry| entry.id.as_deref() == Some(model.id.as_str()))
                })
                .map(|model| ModelEntry {
                    kind,
                    id: Some(model.id.clone()),
                    name: model_display_name(kind, &model.id, &model.name),
                    enabled,
                })
                .collect();
            entries.extend(additional);
        } else if kind == Kind::Claude {
            // Stable CLI aliases remain usable while discovery is loading.
            let additional: Vec<_> = [("sonnet", "Sonnet"), ("opus", "Opus"), ("haiku", "Haiku")]
                .into_iter()
                .filter(|(id, _)| !entries.iter().any(|entry| entry.id.as_deref() == Some(*id)))
                .map(|(id, name)| ModelEntry {
                    kind,
                    id: Some(id.into()),
                    name: name.into(),
                    enabled,
                })
                .collect();
            entries.extend(additional);
        }
        // An override from the environment that the catalog doesn't name.
        if kind == self.provider
            && let Some(id) = &self.current
            && !entries.iter().any(|e| e.id.as_ref() == Some(id))
        {
            entries.push(ModelEntry {
                kind,
                id: Some(id.clone()),
                name: model_name(kind, Some(id)),
                enabled,
            });
        }
        let query = self.query(cx);
        let hidden = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .map(|prefs| prefs.hidden_models.clone())
            .unwrap_or_default();
        entries
            .into_iter()
            .filter(|e| {
                // The model in use stays listed so the picker never hides what
                // the conversation is running.
                let current = kind == self.provider && e.id == self.current;
                current
                    || e.id.as_deref().is_none_or(|id| {
                        !hidden.contains(&vorkspace_ui::preferences::model_key(kind.id(), id))
                    })
            })
            .filter(|e| {
                query.is_empty()
                    || format!("{} {}", e.name, kind.label())
                        .to_lowercase()
                        .contains(&query)
            })
            .collect()
    }
    fn enabled(&self, kind: Kind) -> bool {
        !self.missing.contains(&kind)
    }
    fn saved_model_name(&self, kind: Kind, id: Option<&str>) -> SharedString {
        self.catalogs
            .iter()
            .find(|(provider, _)| *provider == kind)
            .and_then(|(_, models)| models.iter().find(|model| Some(model.id.as_str()) == id))
            .map(|model| model_display_name(kind, &model.id, &model.name))
            .unwrap_or_else(|| model_name(kind, id))
    }
    fn current_index(&self, cx: &vorkui::App) -> usize {
        self.entries(cx)
            .iter()
            .position(|entry| entry.kind == self.provider && entry.id == self.current)
            .unwrap_or(0)
    }
    fn select_tab(&mut self, tab: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.pick_error = None;
        crate::preference_writes::remember(cx, |prefs| {
            prefs.model_picker_tab = Some(tab.id().into());
        });
        if !self.catalogs.iter().any(|(k, _)| *k == tab)
            && !self.errors.iter().any(|(k, _)| *k == tab)
        {
            self.discover(tab, cx);
        }
        self.search.update(cx, |search, cx| {
            search.take(cx);
        });
        self.highlighted = self.current_index(cx);
        window.focus(&self.search.focus_handle(cx), cx);
        cx.notify();
    }
    fn step(&mut self, direction: isize, cx: &mut Context<Self>) {
        let count = self.entries(cx).len();
        if count > 0 {
            self.highlighted =
                (self.highlighted as isize + direction).clamp(0, count as isize - 1) as usize;
            cx.notify();
        }
    }
    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.entries(cx).into_iter().nth(ix)
            && entry.enabled
        {
            cx.emit(ModelPicked(entry.kind, entry.id));
        }
    }
    pub(crate) fn reject_pick(&mut self, error: String, cx: &mut Context<Self>) {
        self.pick_error = Some(error);
        cx.notify();
    }
    fn tab(&self, tab: Kind, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.tab == tab;
        let id = match tab {
            Kind::Claude => "model-tab-claude",
            Kind::Codex => "model-tab-codex",
            kind => kind.id(),
        };
        div()
            .id(id)
            .role(Role::Tab)
            .aria_label(tab.label())
            .aria_selected(selected)
            .group(id)
            .cursor(CursorStyle::Arrow)
            .flex_shrink_0()
            .size(px(32.))
            .rounded(px(radius::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .when(selected, |d| d.bg(content(0.12)))
            .when(!selected, |d| {
                d.hover(|s| s.bg(vorkspace_ui::fluid::hover(0.08)))
            })
            .child(provider_icon(tab.id(), 16.))
            // Hovering an unselected provider selects it, as in the rail.
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                if *hovered {
                    this.select_tab(tab, window, cx);
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.select_tab(tab, window, cx)))
            .into_any()
    }
}
impl Render for ModelList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = self.entries(cx);
        let loading = self.loading.contains(&self.tab);
        let error = self
            .errors
            .iter()
            .find(|(kind, _)| *kind == self.tab)
            .map(|(_, error)| error.clone());
        let empty = entries.is_empty().then_some("No matching models");
        let rows: Vec<AnyElement> = entries
            .into_iter()
            .enumerate()
            .map(|(ix, entry)| {
                let highlighted = self.highlighted == ix && entry.enabled;
                let current = entry.kind == self.provider && entry.id == self.current;
                div()
                    .id(("model-option", ix))
                    .debug_selector(move || format!("model-option-{ix}"))
                    .role(Role::ListBoxOption)
                    .aria_label(entry.name.clone())
                    .aria_selected(current)
                    .when(!entry.enabled, |d| {
                        d.aria_description(if self.missing.contains(&entry.kind) {
                            "Install this provider's CLI and sign in, then retry model discovery"
                        } else {
                            "Wait for the current turn to finish before switching providers"
                        })
                    })
                    .cursor(CursorStyle::Arrow)
                    .flex_shrink_0()
                    .h(px(32.))
                    .px_1()
                    .rounded(px(radius::CONTAINER))
                    .flex()
                    .items_center()
                    .text_size(px(13.))
                    .text_color(content(if entry.enabled { 1. } else { 0.3 }))
                    .when(highlighted, |d| d.bg(content(0.1)))
                    .when(!highlighted && entry.enabled, |d| {
                        d.hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px(px(6.))
                            .truncate()
                            .child(entry.name),
                    )
                    .when(current, |d| {
                        d.child(
                            div()
                                .size(px(24.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("check-2", 14.).text_color(content(0.55))),
                        )
                    })
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.highlighted = ix;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(ix, cx)))
                    .into_any()
            })
            .collect();
        div()
            .id("model-flyout")
            .role(Role::Dialog)
            .aria_label("Models")
            .size_full()
            .min_h_0()
            .flex()
            .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                this.step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                this.step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Submit, _, cx| {
                this.pick(this.highlighted, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .id("model-providers")
                    .role(Role::TabList)
                    .aria_label("Providers")
                    .w(px(44.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .items_center()
                    .gap_1()
                    .p(px(6.))
                    .border_r_1()
                    .border_color(content(0.07))
                    .children(
                        Kind::ALL
                            .into_iter()
                            .filter(|kind| self.provider_visible(*kind))
                            .map(|kind| self.tab(kind, cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py(px(10.))
                            .border_b_1()
                            .border_color(content(0.07))
                            .text_color(content(1.))
                            .child(icon("search", 14.).text_color(content(0.5)))
                            .child(div().flex_1().min_w_0().child(self.search.clone())),
                    )
                    .when_some(self.pick_error.clone(), |d, error| {
                        d.child(
                            div()
                                .role(Role::Status)
                                .px_3()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(status(StatusColor::Warning, 1.))
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .id("model-list")
                            .role(Role::ListBox)
                            .aria_label("Models")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .p_1()
                            .flex()
                            .flex_col()
                            .when_some(empty, |d, text| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_3()
                                        .text_size(px(12.))
                                        .text_color(content(0.5))
                                        .child(text),
                                )
                            })
                            .children(rows)
                            .when(loading, |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_2()
                                        .text_size(px(12.))
                                        .text_color(content(0.5))
                                        .child("Loading models…"),
                                )
                            })
                            .when_some(error, |d, error| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_2()
                                        .text_size(px(12.))
                                        .text_color(content(0.5))
                                        .child(error)
                                        .child(
                                            div()
                                                .id("retry-models")
                                                .role(Role::Button)
                                                .map(vorkspace_ui::theme::tab_reachable)
                                                .aria_label("Retry model discovery")
                                                .py_2()
                                                .child("Retry")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.discover(this.tab, cx);
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            }),
                    ),
            )
    }
}

pub(crate) enum ProjectPicked {
    Project(String),
    New,
}

/// ProjectPickerPopover: a search field over the projects, the current one
/// first and checked, and "Manage folders…" at the foot.
pub(crate) struct ProjectPicker {
    projects: Vec<String>,
    current: String,
    active: usize,
    search: Entity<input::Input>,
    _changed: Subscription,
}
impl EventEmitter<ProjectPicked> for ProjectPicker {}
impl ProjectPicker {
    pub(crate) fn new(projects: &[String], current: &str, cx: &mut Context<Self>) -> Self {
        let search = search_field("Search folders", "Search folders…", 0.35, cx);
        let changed = cx.subscribe(&search, |this, _, _: &input::Changed, cx| {
            this.active = 0;
            cx.notify();
        });
        let mut projects: Vec<String> = projects.to_vec();
        if let Some(ix) = projects.iter().position(|p| p == current) {
            let first = projects.remove(ix);
            projects.insert(0, first);
        }
        Self {
            projects,
            current: current.into(),
            active: 0,
            search,
            _changed: changed,
        }
    }
    pub(crate) fn search_focus(&self, cx: &vorkui::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
    fn matches(&self, cx: &vorkui::App) -> Vec<String> {
        let query = self.search.read(cx).content.to_lowercase();
        self.projects
            .iter()
            .filter(|path| {
                query.is_empty()
                    || format!("{}\n{}", project_name(path), path)
                        .to_lowercase()
                        .contains(&query)
            })
            .cloned()
            .collect()
    }
    fn step(&mut self, direction: isize, cx: &mut Context<Self>) {
        let count = self.matches(cx).len();
        if count > 0 {
            self.active = (self.active as isize + direction).clamp(0, count as isize - 1) as usize;
            cx.notify();
        }
    }
    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.matches(cx).into_iter().nth(ix) {
            cx.emit(ProjectPicked::Project(path));
        }
    }
}
fn pretty_parent(path: &str) -> String {
    std::path::Path::new(path)
        .parent()
        .map(crate::panel_kit::home_relative)
        .unwrap_or_default()
}
impl Render for ProjectPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let matches = self.matches(cx);
        let focused = self.search.focus_handle(cx).is_focused(window);
        let rows: Vec<AnyElement> = matches
            .into_iter()
            .enumerate()
            .map(|(ix, path)| {
                let active = self.active == ix;
                let current = path == self.current;
                div()
                    .id(("project-option", ix))
                    .role(Role::ListBoxOption)
                    .aria_label(project_name(&path))
                    .aria_description(path.clone())
                    .aria_selected(current)
                    .cursor(CursorStyle::Arrow)
                    .flex_shrink_0()
                    .h(px(36.))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(radius::CONTAINER))
                    .flex()
                    .items_center()
                    .text_color(content(if active { 1. } else { 0.75 }))
                    .when(active, |d| d.bg(content(0.1)))
                    .when(!active, |d| {
                        d.hover(|s| {
                            s.bg(vorkspace_ui::fluid::hover(0.05))
                                .text_color(content(1.))
                        })
                    })
                    .child(
                        div()
                            .size(px(16.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if current {
                                icon("check-2", 14.)
                                    .text_color(content(1.))
                                    .into_any_element()
                            } else {
                                crate::project_mark::project_icon(&path, 14.)
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_shrink_0()
                            .max_w(px(286. - 12. - 20. - 36.))
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(vorkui::FontWeight::MEDIUM)
                            .child(project_name(&path)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .max_w(px(112.))
                            .truncate()
                            .text_ellipsis_start()
                            .font_family(vorkspace_ui::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(pretty_parent(&path)),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.active = ix;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(ix, cx)))
                    .into_any()
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .id("project-picker")
            .role(Role::Dialog)
            .aria_label("Folder picker")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                this.step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                this.step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Submit, _, cx| {
                this.pick(this.active, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .h(px(44.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px_3()
                    .border_b_1()
                    .border_color(content(0.07))
                    .text_color(content(1.))
                    .child(icon("search", 16.).text_color(content(if focused {
                        0.7
                    } else {
                        0.45
                    })))
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(
                div()
                    .id("project-list")
                    .role(Role::ListBox)
                    .aria_label("Folders")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(20.))
                                .flex()
                                .justify_center()
                                .text_size(px(12.))
                                .text_color(content(0.45))
                                .child("No folders found"),
                        )
                    })
                    .children(rows),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(content(0.07))
                    .p(px(6.))
                    .child(
                        div()
                            .id("project-new")
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label("Manage folders…")
                            .group("project-new")
                            .cursor(CursorStyle::Arrow)
                            .h(px(36.))
                            .px(px(10.))
                            .gap(px(10.))
                            .rounded(px(radius::CONTAINER))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .text_color(content(0.75))
                            .hover(|s| {
                                s.bg(vorkspace_ui::fluid::hover(0.08))
                                    .text_color(content(1.))
                            })
                            .child(
                                icon("plus", 16.)
                                    .text_color(content(0.75))
                                    .group_hover("project-new", |s| s.text_color(content(1.))),
                            )
                            .child("Manage folders…")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProjectPicked::New))),
                    ),
            )
    }
}
