//! Settings pages, their navigation rail, and page-header actions.
use vorkspace_ui::radius;
mod data;
mod keymap;
#[cfg(test)]
mod layout_tests;
mod management;
mod model;
mod notification_preferences;
pub(crate) use notification_preferences::{ProjectNotifications, notification_project_id};
mod pages;
mod skill_document;
pub(crate) mod widgets;

pub(crate) use keymap::apply as apply_keybindings;
pub(crate) use model::Section;
pub(crate) use vorkspace_ui::preferences::Preferences;

use crate::{
    input::{self, Input},
    popover::{Align, Anchor, AnchorSlot, Side, popover},
    project_background::ProjectBackground,
};
use std::{cell::RefCell, collections::HashMap, time::Duration};
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    MouseMoveEvent, Role, ScrollHandle, SharedString, Subscription, Task, Window, div, prelude::*,
    px,
};

/// A session the Archive page lists.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArchivedSession {
    pub id: i64,
    pub title: String,
    pub provider: String,
    pub updated_at: u64,
}

/// What Settings shows about the workspace around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SettingsContext {
    pub bots: Vec<BotSetting>,
    /// The selected project, or empty outside one.
    pub cwd: String,
    pub project_label: String,
    pub archived: Vec<ArchivedSession>,
    pub archived_projects: Vec<String>,
    pub projects: Vec<(String, String)>,
}
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BotSetting {
    pub id: String,
    pub name: String,
    pub look: crate::avatar::BotLookConfig,
    pub projects: Vec<String>,
}

pub(crate) enum SettingsEvent {
    WhatsNew,
    CheckHarnessUpdates,
    NotificationPermission(crate::notifications::delivery::Permission),
    Changed {
        before: Box<Preferences>,
        after: Box<Preferences>,
    },
    Section(Section),
    OpenSession(i64),
    Archive(i64, bool),
    RestoreProject(String),
    Delete(i64),
    ChooseBackground,
    ResetBot(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SliderKind {
    SidebarOpacity,
    SidebarBlur,
    BackgroundEmpty,
    BackgroundSession,
}
impl SliderKind {
    fn id(self) -> &'static str {
        match self {
            SliderKind::SidebarOpacity => "sidebar-opacity",
            SliderKind::SidebarBlur => "blur",
            SliderKind::BackgroundEmpty => "background-empty",
            SliderKind::BackgroundSession => "background-session",
        }
    }
    fn label(self) -> &'static str {
        match self {
            SliderKind::SidebarOpacity => "Sidebar opacity",
            SliderKind::SidebarBlur => "Blur radius",
            SliderKind::BackgroundEmpty => "Empty chat background visibility",
            SliderKind::BackgroundSession => "Session background visibility",
        }
    }
    fn range(self) -> (u32, u32) {
        match self {
            SliderKind::SidebarOpacity => (15, 100),
            SliderKind::SidebarBlur => (0, 100),
            SliderKind::BackgroundEmpty | SliderKind::BackgroundSession => (5, 65),
        }
    }
    fn get(self, p: &Preferences) -> u32 {
        match self {
            SliderKind::SidebarOpacity => p.sidebar_opacity,
            SliderKind::SidebarBlur => p.sidebar_blur,
            SliderKind::BackgroundEmpty => p.chat_background_empty,
            SliderKind::BackgroundSession => p.chat_background_session,
        }
    }
    fn set(self, p: &mut Preferences, value: u32) {
        match self {
            SliderKind::SidebarOpacity => p.sidebar_opacity = value,
            SliderKind::SidebarBlur => p.sidebar_blur = value,
            SliderKind::BackgroundEmpty => p.chat_background_empty = value,
            SliderKind::BackgroundSession => p.chat_background_session = value,
        }
    }
}

#[derive(Clone)]
struct SliderTrack {
    bounds: AnchorSlot,
    focus: FocusHandle,
}

pub(crate) struct SettingsView {
    pub(crate) section: Section,
    prefs: Preferences,
    notification_state: notification_preferences::State,
    ctx: SettingsContext,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The row or group search just landed on, flashing for 1.8s.
    revealed: Option<&'static str>,
    pending_scroll: bool,
    _reveal: Option<Task<()>>,
    targets: RefCell<HashMap<&'static str, AnchorSlot>>,
    slider_tracks: RefCell<HashMap<SliderKind, SliderTrack>>,
    slider_drag: Option<SliderKind>,
    select_open: Option<&'static str>,
    select_active: usize,
    select_scroll: ScrollHandle,
    select_focus: FocusHandle,
    select_anchors: RefCell<HashMap<&'static str, AnchorSlot>>,
    /// The last displayed rows, including catalogs too large
    /// for the shared cache.
    discovered_catalogs:
        HashMap<(vorkspace_core::provider::Kind, u64), vorkspace_core::catalog::ModelRows>,
    catalogs_loading: Vec<(vorkspace_core::provider::Kind, u64)>,
    models_open: Option<vorkspace_core::provider::Kind>,
    model_menu_anchors: RefCell<HashMap<vorkspace_core::provider::Kind, AnchorSlot>>,
    model_filter: Entity<Input>,
    model_active: Option<String>,
    model_scroll: ScrollHandle,
    search: Entity<Input>,
    search_query: String,
    search_active: usize,
    search_anchor: AnchorSlot,
    keybinding_filter: Entity<Input>,
    keybinding_query: String,
    /// The Keybindings row recording new keys.
    recording: Option<String>,
    recording_preview: String,
    recorder_focus: FocusHandle,
    recording_error: Option<String>,
    management: Option<management::Editor>,
    management_generation: u64,
    binary_anchors: RefCell<HashMap<vorkspace_core::provider::Kind, AnchorSlot>>,
    discovery: data::Discovery,
    discovery_scope: Option<(data::DiscoveryPage, String)>,
    discovery_loading: bool,
    discovery_task: Option<Task<()>>,
    skill_preview: Option<std::path::PathBuf>,
    skill_preview_text: Option<Result<std::sync::Arc<skill_document::DocumentData>, String>>,
    skill_preview_generation: u64,
    skill_preview_task: Option<Task<()>>,
    skill_documents: HashMap<(std::path::PathBuf, bool), Entity<skill_document::SkillDocument>>,
    skill_surface: AnchorSlot,
    skill_filter: Entity<Input>,
    skill_query: String,
    chat_background_preview: Entity<ProjectBackground>,
    _subscriptions: Vec<Subscription>,
}
impl EventEmitter<SettingsEvent> for SettingsView {}
impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

struct SettingsInputs {
    search: Entity<Input>,
    keybinding_filter: Entity<Input>,
    chat_background_preview: Entity<ProjectBackground>,
    model_filter: Entity<Input>,
    skill_filter: Entity<Input>,
}

impl SettingsInputs {
    fn create(cx: &mut Context<SettingsView>) -> Self {
        let search = cx.new_entity(|cx| {
            let mut input = Input::field("Search settings", "Search settings", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let keybinding_filter = cx.new_entity(|cx| {
            let mut input = Input::field("Filter keybindings", "Filter", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let chat_background_preview = cx.new_entity(|_| ProjectBackground::preview());
        let model_filter = cx.new_entity(|cx| {
            let mut input = Input::field("Search models", "Search models", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        let skill_filter = cx.new_entity(|cx| {
            let mut input = Input::field("Filter skills", "Filter", content(0.35), cx);
            input.set_font_size(12.);
            input
        });
        Self {
            search,
            keybinding_filter,
            chat_background_preview,
            model_filter,
            skill_filter,
        }
    }
    fn subscribe(&self, cx: &mut Context<SettingsView>) -> Vec<Subscription> {
        let Self {
            search,
            keybinding_filter,
            model_filter,
            skill_filter,
            ..
        } = self;
        let mut subscriptions = vec![
            cx.subscribe(model_filter, |this, _, _: &input::Changed, cx| {
                this.model_active = None;
                this.model_scroll.set_offset(vorkui::point(px(0.), px(0.)));
                cx.notify();
            }),
            cx.subscribe(skill_filter, |this, input, _: &input::Changed, cx| {
                this.skill_query = input.read(cx).content.to_string();
                cx.notify();
            }),
            cx.subscribe(search, |this, input, _: &input::Changed, cx| {
                this.search_query = input.read(cx).content.to_string();
                this.search_active = 0;
                cx.notify();
            }),
            cx.subscribe(search, |this, _, _: &input::Submitted, cx| {
                let results = this.search_results();
                if let Some(result) = results.get(this.search_active).cloned() {
                    this.go(result, cx);
                }
            }),
            cx.subscribe(keybinding_filter, |this, input, _: &input::Changed, cx| {
                this.keybinding_query = input.read(cx).content.to_string();
                cx.notify();
            }),
        ];
        if let Some(center) = crate::accounts::get(cx) {
            subscriptions.push(cx.observe(&center, |this, _, cx| {
                if matches!(this.section, Section::Providers) {
                    this.load_catalogs(false, cx);
                }
                cx.notify();
            }));
        }
        let recorder = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let _ = recorder.update(cx, |this, cx| {
                if this.recording.is_some() && this.recorder_focus.is_focused(window) {
                    this.record_key(&event.keystroke, cx);
                    if this.recording.is_none() {
                        window.focus(&this.focus, cx);
                    }
                }
            });
        }));
        subscriptions
    }
}

impl SettingsView {
    pub(crate) fn new(
        section: Section,
        prefs: Preferences,
        ctx: SettingsContext,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(center) = crate::accounts::get(cx) {
            center.update(cx, |center, _| center.hide_emails());
        }
        let inputs = SettingsInputs::create(cx);
        let subscriptions = inputs.subscribe(cx);
        let SettingsInputs {
            search,
            keybinding_filter,
            chat_background_preview,
            model_filter,
            skill_filter,
        } = inputs;
        let mut this = Self {
            section,
            prefs,
            notification_state: notification_preferences::State::default(),
            ctx,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            revealed: None,
            pending_scroll: false,
            _reveal: None,
            targets: Default::default(),
            slider_tracks: Default::default(),
            slider_drag: None,
            select_open: None,
            select_active: 0,
            select_scroll: ScrollHandle::new(),
            select_focus: cx.focus_handle(),
            select_anchors: Default::default(),
            discovered_catalogs: HashMap::new(),
            catalogs_loading: Vec::new(),
            models_open: None,
            model_menu_anchors: Default::default(),
            model_filter,
            model_active: None,
            model_scroll: ScrollHandle::new(),
            search,
            search_query: String::new(),
            search_active: 0,
            search_anchor: AnchorSlot::default(),
            keybinding_filter,
            keybinding_query: String::new(),
            recording: None,
            recording_preview: String::new(),
            recorder_focus: cx.focus_handle(),
            recording_error: None,
            management: None,
            management_generation: 0,
            binary_anchors: RefCell::default(),
            discovery: data::Discovery::default(),
            discovery_scope: None,
            discovery_loading: false,
            discovery_task: None,
            skill_preview: None,
            skill_preview_text: None,
            skill_preview_generation: 0,
            skill_preview_task: None,
            skill_documents: HashMap::new(),
            skill_surface: AnchorSlot::default(),
            skill_filter,
            skill_query: String::new(),
            chat_background_preview,
            _subscriptions: subscriptions,
        };
        if this.prefs.notifications {
            this.probe_notification_permission(false, cx);
        }
        this.notification_deadline(cx);
        this.refresh(cx);
        this
    }

    fn discovery_page(section: Section) -> Option<data::DiscoveryPage> {
        use data::DiscoveryPage;
        match section {
            Section::Providers => Some(DiscoveryPage::Providers),
            Section::Skills => Some(DiscoveryPage::Skills),
            _ => None,
        }
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.discovery_task = None;
        let scope = Self::discovery_page(self.section).map(|page| (page, self.ctx.cwd.clone()));
        if self.discovery_scope != scope {
            self.discovery = data::Discovery::default();
            self.discovery_scope = scope.clone();
        }
        let Some((page, cwd)) = scope else {
            self.discovery_loading = false;
            return;
        };
        if page == data::DiscoveryPage::Providers
            && let Some(center) = crate::accounts::get(cx)
        {
            center.update(cx, |center, cx| {
                for kind in vorkspace_core::accounts::PROVIDERS {
                    center.load_provider(kind, true, cx);
                }
            });
        }
        let expected = (page, cwd.clone());
        self.discovery_loading = true;
        let work = cx
            .background_executor()
            .spawn(async move { data::discover(page, &cwd) });
        self.discovery_task = Some(cx.spawn(async move |this, cx| {
            let data = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.discovery_scope.as_ref() != Some(&expected) {
                    return;
                }
                this.discovery = data;
                this.discovery_loading = false;
                match page {
                    data::DiscoveryPage::Providers => this.load_catalogs(true, cx),
                    data::DiscoveryPage::Skills => this.refresh_skill_preview(cx),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
    fn discovered_models(
        &self,
        kind: vorkspace_core::provider::Kind,
    ) -> Option<vorkspace_core::catalog::ModelRows> {
        use vorkspace_core::catalog;
        let generation = catalog::generation(kind);
        catalog::cached_models_for(kind)
            .or_else(|| self.discovered_catalogs.get(&(kind, generation)).cloned())
    }
    /// Load every installed provider's model list off the render path.
    fn load_catalogs(&mut self, force: bool, cx: &mut Context<Self>) {
        for (kind, path) in self.discovery.binaries.clone() {
            let generation = vorkspace_core::catalog::generation(kind);
            let key = (kind, generation);
            self.discovered_catalogs
                .retain(|old, _| old.0 != kind || old == &key);
            if path.is_none()
                || self.catalogs_loading.contains(&key)
                || (!force && self.discovered_catalogs.contains_key(&key))
            {
                continue;
            }
            self.catalogs_loading.push(key);
            let work = cx
                .background_executor()
                .spawn(async move { vorkspace_core::catalog::models(kind) });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.catalogs_loading.retain(|loading| *loading != key);
                    if let Ok(models) = result
                        && vorkspace_core::catalog::generation(key.0) == key.1
                    {
                        this.discovered_catalogs.insert(key, models);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }
    pub(crate) fn set_context(&mut self, ctx: SettingsContext, cx: &mut Context<Self>) {
        if self.ctx != ctx {
            let project_changed = self.ctx.cwd != ctx.cwd;
            self.ctx = ctx;
            if project_changed && Self::discovery_page(self.section).is_some() {
                self.refresh(cx);
            }
            cx.notify();
        }
    }
    pub(crate) fn set_preferences(&mut self, prefs: &Preferences, cx: &mut Context<Self>) {
        if &self.prefs != prefs {
            self.prefs = prefs.clone();
            self.notification_deadline(cx);
            cx.notify();
        }
    }
    fn search_results(&self) -> Vec<model::SearchResult> {
        model::search(&self.search_query)
    }
    pub(crate) fn section(&self) -> Section {
        self.section
    }

    pub(crate) fn select_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section != section {
            let previous_discovery = Self::discovery_page(self.section);
            if let Some(center) = crate::accounts::get(cx) {
                center.update(cx, |center, _| center.hide_emails());
            }
            self.management = None;
            self.management_generation += 1;
            self.section = section;
            if Self::discovery_page(section) != previous_discovery {
                self.refresh(cx);
            }
            self.select_open = None;
            self.models_open = None;
            self.recording = None;
            self.scroll.set_offset(vorkui::point(px(0.), px(0.)));
            cx.notify();
        }
    }
    /// Consume Escape at the innermost Settings surface before the shell closes Settings.
    pub(crate) fn dismiss_transient(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dismiss_notification_transient(window, cx) {
            return true;
        }
        if self.recording.take().is_some() {
            self.recording_preview.clear();
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.models_open.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.select_open.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if !self.search_query.is_empty() {
            self.search_query.clear();
            self.search
                .update(cx, |i, cx| i.set_text(String::new(), cx));
            window.focus(&self.focus, cx);
            cx.notify();
            return true;
        }
        if self.management.is_some() {
            self.close_management(window, cx);
            return true;
        }
        self.dismiss_skill_preview(window, cx)
    }
    fn update(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Preferences)) {
        let before = self.prefs.clone();
        change(&mut self.prefs);
        self.search_active = 0;
        self.notification_deadline(cx);
        if before != self.prefs {
            cx.emit(SettingsEvent::Changed {
                before: Box::new(before),
                after: Box::new(self.prefs.clone()),
            });
        }
        cx.notify();
    }
    fn restore_defaults(&mut self, cx: &mut Context<Self>) {
        self.update(cx, |p| p.restore_appearance());
    }
    /// Jump to a search result, on this page or another.
    fn go(&mut self, result: model::SearchResult, cx: &mut Context<Self>) {
        if result.section != self.section {
            self.select_section(result.section, cx);
            cx.emit(SettingsEvent::Section(self.section));
        }
        self.revealed = result.setting;
        self.pending_scroll = self.revealed.is_some();
        self.search_query.clear();
        self.search
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self._reveal = self.revealed.map(|_| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1800))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.revealed = None;
                    this.pending_scroll = false;
                    cx.notify();
                });
            })
        });
        cx.notify();
    }
    /// Centre the revealed row in the page once it has been laid out.
    fn scroll_to_revealed(&mut self) {
        self.pending_scroll = false;
        let target = self
            .revealed
            .and_then(|id| self.targets.borrow().get(id).and_then(|slot| slot.get()));
        let Some(target) = target else {
            return;
        };
        let offset = self.scroll.offset();
        let delta = target.center().y - self.scroll.bounds().center().y;
        let max = self.scroll.max_offset().y;
        let y = (offset.y - delta).clamp(-max, px(0.));
        self.scroll.set_offset(vorkui::point(offset.x, y));
    }

    /// The breadcrumb, Restore defaults action, and settings search.
    pub(crate) fn header(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let results = self.search_results();
        let open = !self.search_query.trim().is_empty();
        let weak = cx.weak_entity();
        div()
            .id("settings-header")
            .debug_selector(|| "settings-header".into())
            .h_full()
            .min_w_0()
            .flex_1()
            .flex()
            .items_center()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(13.))
                    .px_3()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(content(0.45))
                            .child("Settings"),
                    )
                    .child(div().flex_shrink_0().text_color(content(0.25)).child("/"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(content(1.))
                            .child(self.section.label()),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pr_2()
                    .when(self.section == Section::Appearance, |d| {
                        d.child(self.settings_restore_button(cx))
                    })
                    .child(self.settings_search_field(results, open, weak, cx)),
            )
            .into_any_element()
    }

    fn settings_restore_button(&self, cx: &mut Context<Self>) -> vorkui::Div {
        div()
            .id("restore-defaults")
            .role(Role::Button)
            .map(vorkspace_ui::theme::tab_reachable)
            .aria_label("Restore defaults")
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .rounded(px(radius::CONTROL))
            .px_2()
            .py_1()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(content(0.5))
            .cursor_pointer()
            .hover(|s| {
                s.bg(vorkspace_ui::fluid::hover(0.1))
                    .text_color(content(1.))
            })
            .child(
                icon("rotate-ccw", 14.)
                    .text_color(vorkui::transparent_black())
                    .map(|i| i.text_color(content(0.5))),
            )
            .child("Restore defaults")
            .on_click(cx.listener(|this, _, _, cx| this.restore_defaults(cx)))
    }

    fn settings_search_field(
        &self,
        results: Vec<model::SearchResult>,
        open: bool,
        weak: vorkui::WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .id("settings-search")
            .relative()
            .flex_shrink_0()
            .child(self.search_anchor.probe())
            .child(
                crate::controls::page::search_frame(&self.search.focus_handle(cx))
                    .w(px(192.))
                    .child(icon("search-01", 14.).text_color(content(0.45)))
                    .child(div().min_w_0().flex_1().child(self.search.clone()))
                    .when(!self.search_query.is_empty(), |d| {
                        d.child(self.settings_search_clear(cx))
                    }),
            )
            .on_key_down(cx.listener(|this, event: &vorkui::KeyDownEvent, _, cx| {
                if this.search_query.trim().is_empty() {
                    return;
                }
                let count = this.search_results().len();
                match event.keystroke.key.as_str() {
                    "down" => {
                        this.search_active = (this.search_active + 1).min(count.saturating_sub(1))
                    }
                    "up" => this.search_active = this.search_active.saturating_sub(1),
                    "escape" => {
                        this.search_query.clear();
                        this.search
                            .update(cx, |i, cx| i.set_text(String::new(), cx));
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .when(open, |d| {
                let active = self.search_active;
                d.child(self.settings_search_results(results, active, weak, cx))
            })
    }

    fn settings_search_clear(&self, cx: &mut Context<Self>) -> vorkui::Div {
        div()
            .id("clear-settings-search")
            .role(Role::Button)
            .map(vorkspace_ui::theme::tab_reachable)
            .aria_label("Clear settings search")
            .size_4()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::SMALL))
            .cursor_pointer()
            .child(icon("x", 12.).text_color(content(0.45)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.search
                    .update(cx, |i, cx| i.set_text(String::new(), cx));
                this.search_query.clear();
                window.focus(&this.search.focus_handle(cx), cx);
                cx.notify();
            }))
    }

    fn settings_search_results(
        &self,
        results: Vec<model::SearchResult>,
        active: usize,
        weak: vorkui::WeakEntity<Self>,
        cx: &mut Context<Self>,
    ) -> crate::popover::Popover {
        popover(
            "settings-search-results",
            Anchor::Slot(self.search_anchor.clone()),
        )
        .side(Side::Bottom)
        .align(Align::End)
        .width(300.)
        .max_height(320.)
        .padding(4.)
        .on_dismiss(move |_, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.search_query.clear();
                this.search
                    .update(cx, |i, cx| i.set_text(String::new(), cx));
                cx.notify();
            });
        })
        .child(self.settings_search_list(results, active, cx))
    }

    fn settings_search_list(
        &self,
        results: Vec<model::SearchResult>,
        active: usize,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .id("settings-search-list")
            .role(Role::ListBox)
            .aria_label("Settings search results")
            .flex()
            .flex_col()
            .when(results.is_empty(), |d| {
                d.child(
                    div()
                        .px_2()
                        .py(px(6.))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(content(0.45))
                        .child("No matching settings"),
                )
            })
            .children(results.into_iter().enumerate().map(|(ix, result)| {
                let tag = if result.setting.is_some() {
                    result.section.label()
                } else {
                    "Page"
                };
                let label = result.label;
                div()
                    .id(("settings-result", ix))
                    .debug_selector(move || format!("settings-result-{ix}"))
                    .role(Role::ListBoxOption)
                    .aria_label(label)
                    .aria_selected(ix == active)
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(radius::CONTAINER))
                    .px_2()
                    .py(px(6.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(1.))
                    .cursor_pointer()
                    .map(|d| {
                        if ix == active {
                            d.bg(content(0.1))
                        } else {
                            d.hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
                        }
                    })
                    .child(div().min_w_0().flex_1().truncate().child(label))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(tag),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.search_active != ix {
                            this.search_active = ix;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(result.clone(), cx)))
            }))
    }
}

/// SettingsNav: the rail body while Settings is open.
pub(crate) fn nav(
    section: Section,
    select: impl Fn(Section, &mut Window, &mut App) + Clone + 'static,
    back: impl Fn(&mut Window, &mut App) + 'static,
    trailing: impl IntoElement,
) -> AnyElement {
    div()
        .id("settings-nav")
        .debug_selector(|| "settings-nav".into())
        .role(Role::Navigation)
        .aria_label("Settings")
        .size_full()
        .flex()
        .flex_col()
        .child(nav_sections(section, select))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap_1()
                .p_2()
                .child(
                    nav_row(
                        "settings-nav-back".into(),
                        "Back",
                        "arrow-left",
                        false,
                        false,
                    )
                    .min_w_0()
                    .flex_1()
                    .h(px(32.))
                    .on_click(move |_, window, cx| back(window, cx)),
                )
                .child(trailing),
        )
        .into_any_element()
}

fn nav_sections(
    section: Section,
    select: impl Fn(Section, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    div()
        .id("settings-nav-scroll")
        .min_h_0()
        .flex_1()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .px_2()
        .py_3()
        .child({
            let order: Vec<Section> = model::GROUPS
                .iter()
                .flat_map(|(_, sections)| sections.iter())
                .copied()
                .collect();
            let selected = order.iter().position(|item| *item == section);
            vorkspace_ui::glide::GlideList::new(
                "settings-nav-glide",
                selected,
                div().flex().flex_col().gap_5(),
                content(0.1),
                radius::CONTROL,
                move |glide| {
                    let ready = glide.ready();
                    model::GROUPS
                        .iter()
                        .map(|(group, sections)| {
                            div()
                                .flex()
                                .flex_col()
                                .gap_px()
                                .child(
                                    div()
                                        .px_2()
                                        .pb_1()
                                        .text_size(px(12.))
                                        .line_height(px(16.))
                                        .font_weight(vorkui::FontWeight::SEMIBOLD)
                                        .text_color(content(0.35))
                                        .child(*group),
                                )
                                .children(sections.iter().map(|&item| {
                                    let select = select.clone();
                                    let index = order
                                        .iter()
                                        .position(|other| *other == item)
                                        .unwrap_or(usize::MAX);
                                    nav_row(
                                        format!("settings-nav-{}", item.id()).into(),
                                        item.label(),
                                        item.icon(),
                                        item == section,
                                        ready,
                                    )
                                    .child(glide.probe(index))
                                    .on_click(move |_, window, cx| select(item, window, cx))
                                }))
                                .into_any_element()
                        })
                        .collect()
                },
            )
        })
        .into_any_element()
}

fn nav_row(
    id: SharedString,
    label: &'static str,
    path: &'static str,
    active: bool,
    ready: bool,
) -> vorkui::Div {
    div()
        .id(id.clone())
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(active)
        .map(vorkspace_ui::theme::tab_reachable)
        .relative()
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(radius::CONTROL))
        .px_2()
        .py(px(6.))
        .cursor_pointer()
        .map(|d| {
            if active {
                // The glide's thumb draws the selection once measured.
                d.when(!ready, |d| d.bg(content(0.1)))
                    .text_color(content(1.))
            } else {
                d.text_color(content(0.5)).hover(|s| {
                    s.bg(vorkspace_ui::fluid::hover(0.08))
                        .text_color(content(1.))
                })
            }
        })
        .child(
            vorkui::svg()
                .path(path)
                .size(px(16.))
                .flex_shrink_0()
                .opacity(0.7)
                .text_color(if active { content(1.) } else { content(0.5) }),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(14.))
                .line_height(px(17.5))
                .font_weight(vorkui::FontWeight::MEDIUM)
                .child(label),
        )
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_scroll {
            let weak = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.scroll_to_revealed();
                    cx.notify();
                });
            });
        }
        self.notification_window_state(window, cx);
        let page = self.page(window, cx);
        let narrow = self.narrow();
        div()
            .id("settings-view")
            .debug_selector(|| "settings-view".into())
            .role(Role::Region)
            .aria_label("Settings")
            .track_focus(if self.recording.is_some() {
                &self.recorder_focus
            } else {
                &self.focus
            })
            .key_context("SettingsView")
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(kind) = this.slider_drag {
                    if event.pressed_button == Some(MouseButton::Left) {
                        this.slide(kind, event.position.x, cx);
                    } else {
                        this.slider_drag = None;
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.slider_drag = None),
            )
            .children(if self.section == Section::Skills {
                page
            } else {
                vec![
                    div()
                        .id("settings-scroll")
                        .min_h_0()
                        .flex_1()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .child(
                            div()
                                .mx_auto()
                                .w_full()
                                .max_w(px(1024.))
                                .map(|d| {
                                    if narrow {
                                        d.px_5().pt_6().pb_16()
                                    } else {
                                        d.px_8().pt_8().pb_16()
                                    }
                                })
                                .child(widgets::page_header(
                                    self.section.label(),
                                    self.section.description(),
                                ))
                                .children(page),
                        )
                        .into_any_element(),
                ]
            })
            .children(self.management_overlay(window, cx))
            .children(self.notification_overlay(cx))
    }
}
