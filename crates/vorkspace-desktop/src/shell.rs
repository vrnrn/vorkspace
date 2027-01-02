mod state;
use state::{
    AppPages, FilePanes, PaneState, ProjectRailState, SidebarState, TabStripState, WindowState,
};
mod app_commands;
mod app_core;
mod menus;
mod pane_placement;
mod pane_tree;
mod session_rows;
mod tab_strip;
mod task_panel;
mod titlebar;
mod workspace_commands;
pub(crate) use app_core::{AppCore, PreparedCore, bot_write_barriers};
mod analytics;
mod app_panes;
mod board;
pub(crate) mod bots;
mod classic_rail;
mod classic_sidebar;
mod file_panes;
#[cfg(test)]
mod fluid_capture_tests;
#[cfg(test)]
mod glide_tests;
mod home;
#[cfg(test)]
mod hover_cursor_tests;
#[cfg(test)]
mod image_lightbox_tests;
mod layout;
mod live_agents;
#[cfg(test)]
mod load_tests;
#[cfg(test)]
mod navigation_tests;
mod notifications;
mod page;
#[cfg(test)]
mod perf_tests;
mod quick_open;
#[cfg(test)]
mod readme_capture_tests;
mod search;
mod session_directory;
mod session_filters;
mod session_groups;
mod session_loading;
use session_directory::SessionDirectory;
use session_loading::SessionHistory;
mod session_rail;
mod settings;
mod setup;
mod shortcuts;
mod title_tabs;
#[cfg(test)]
mod titlebar_tests;
#[cfg(test)]
mod ui_parity_tests;

use crate::popover::titlebar_drag_area;
use crate::{
    conversation::{Conversation, SessionChanged},
    file_tools::{explorer::Explorer, file_viewer},
    input,
    pickers::{ProjectPicked, ProjectPicker},
    popover::{
        Anchor, AnchorSlot, Menu, MenuAction, MenuEvent, MenuItem, MenuStyle, Side, menu_popover,
        popover,
    },
    resource_pressure::{ResourceMonitor, StopSession},
    response_actions::Transfer,
    workspace::{TabId, VisitHistory, Workspace, project_name},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use vorkspace_core::store::{Database, locked, with_reader};
use vorkspace_core::{provider::Kind, store::Session};
use vorkspace_model::pane_layout::{Edge, LayoutLeaf, PaneNode, Rect, SplitDir};
use vorkspace_ui::{
    pane_motion::{PaneSlide, ResizeSettle},
    session_mark::{Completion, SessionMark, State as MarkState},
    status_mark::StatusMark,
    theme::*,
};
use vorkui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, Entity, FocusHandle, Focusable,
    FontWeight, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Role,
    ScrollHandle, SharedString, StyleRefinement, Subscription, Window, actions, div, prelude::*,
    px, rgba,
};

actions!(
    workspace,
    [
        NewCodex,
        NewClaude,
        OpenProject,
        ShowHome,
        ShowNextWaiting,
        ShowBoard,
        ShowSessions,
        CloseTab,
        CloseAllTabs,
        VisitBack,
        VisitForward,
        NextTab,
        PreviousTab,
        ToggleSidebar,
        FocusSearch,
        SearchFiles,
        FocusNext,
        FocusPrevious,
        CloseOtherTabs,
        PreviousSession,
        NextSession,
        PreviousSessionInTab,
        NextSessionInTab,
        PreviousProject,
        NextProject,
        SwitchModel,
        ToggleRightPanel,
        ToggleTaskPanel,
        SplitRight,
        SplitDown,
        FocusPaneLeft,
        FocusPaneRight,
        FocusPaneUp,
        FocusPaneDown,
        OpenSettings,
        GoToFile,
        OpenCommandPalette,
        OpenAppearance,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullScreen
    ]
);

#[derive(Clone, Copy)]
enum ChromeKind {
    Sidebar,
    ProjectRail,
    TaskPanel,
    Tabs,
    Home,
}
struct Chrome {
    owner: vorkui::WeakEntity<Shell>,
    kind: ChromeKind,
    renders: usize,
}
impl Render for Chrome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let kind = self.kind;
        // Home shows state from all over the shell, so any change to the shell
        // redraws it. The other frames are told when theirs changes.
        if matches!(kind, ChromeKind::Home)
            && let Some(shell) = self.owner.upgrade()
        {
            shell.read(cx);
        }
        self.owner
            .update(cx, |shell, cx| match kind {
                ChromeKind::Sidebar => shell.sidebar(cx),
                ChromeKind::Tabs => shell.tabs(window, cx),
                ChromeKind::TaskPanel => shell.task_panel(cx),
                ChromeKind::ProjectRail => shell.classic_project_rail(window, cx),
                ChromeKind::Home => shell.home_content(cx),
            })
            .unwrap_or_else(|_| div().into_any())
    }
}

vorkui::action_type!(workspace, ActivateTab);
/// `Tab: Activate 1–8` with the slot, or `Tab: Activate Last` with -1.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActivateTab(pub isize);

pub(crate) use shortcuts::bind_keys;

/// The next or previous item, wrapping; from
/// outside the list, the first or last.
fn adjacent<T: PartialEq + Clone>(items: &[T], current: Option<&T>, step: isize) -> Option<T> {
    if items.is_empty() {
        return None;
    }
    let len = items.len() as isize;
    match current.and_then(|c| items.iter().position(|item| item == c)) {
        Some(ix) => Some(items[(ix as isize + step.signum()).rem_euclid(len) as usize].clone()),
        None if step < 0 => items.last().cloned(),
        None => items.first().cloned(),
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum MenuTarget {
    Tab(i64),
    Tabs(Vec<TabId>),
    Session(i64),
    /// The sidebar project header's menu.
    Header,
    SessionFilter,
    CostPeriod,
    Project(String),
}
pub(crate) struct ShellMenu {
    pub(crate) target: MenuTarget,
    anchor: Anchor,
    menu: Entity<Menu>,
    _events: Vec<Subscription>,
}
// The tab strip's padding; the trailing side also has the 2px gap before the
// strip's drag area.
const STRIP_LEAD: f32 = 6.;
const STRIP_TRAIL: f32 = 6.;
const STRIP_PAD: f32 = STRIP_LEAD + STRIP_TRAIL;
/// The selected title tab shrinks with the others only down to this.
const SELECTED_TAB_MIN_WIDTH: f32 = 112.;
/// Narrower tabs drop their close button.
const TAB_CLOSE_MIN_WIDTH: f32 = 72.;
/// The new-tab button and its leading margin.
const STRIP_NEW_TAB: f32 = TAB_PLATE_HEIGHT + 2.;
// Title bar labels, with their shortcuts.
const TOGGLE_SIDEBAR_LABEL: &str = "Toggle sidebar (⌘B)";
const TOGGLE_TASKS_LABEL: &str = "Toggle sessions panel (⌥⌘B)";
const TOGGLE_EXPLORER_LABEL: &str = "Toggle Explorer (⇧⌘B)";
const MOD: &str = "⌘";
const REVEAL_LABEL: &str = "Reveal in Finder";

struct TabDrag {
    id: TabId,
    from: usize,
    to: usize,
    origin: Pixels,
    offset: Pixels,
    active: bool,
    bounds: Vec<Bounds<Pixels>>,
    /// Pulled far enough below the strip to drop on a pane.
    armed: bool,
}

/// What a pane drop carries: a split pane by its header (with every pane in its
/// spot), one pane by its title there, a title tab pulled down out of the
/// strip, or a sidebar session.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DragSource {
    Pane(i64),
    Title(i64),
    File(i64),
    Tab(i64),
    Session(i64),
}
impl DragSource {
    fn session(self) -> i64 {
        match self {
            DragSource::Pane(id)
            | DragSource::Title(id)
            | DragSource::File(id)
            | DragSource::Tab(id)
            | DragSource::Session(id) => id,
        }
    }
}
/// A pane drag, and drops onto panes from the title bar or sidebar.
struct PaneDrag {
    source: DragSource,
    start: Point<Pixels>,
    position: Point<Pixels>,
    active: bool,
    over: Option<(i64, Edge)>,
    /// A pane pulled onto the title strip becomes a tab at this index.
    insert: Option<usize>,
    /// Over this pane's title, the drop shares its spot.
    join: Option<i64>,
}
struct SashDrag {
    tab: i64,
    path: Vec<usize>,
    index: usize,
    dir: SplitDir,
    group: Rect,
}
/// Something the user resizes by dragging its edge.
#[derive(Clone, PartialEq)]
enum ResizeTarget {
    Sidebar,
    ProjectRail,
    /// A pane sash, with its group's length in pixels.
    Sash {
        tab: i64,
        path: Vec<usize>,
        index: usize,
        span: f32,
    },
}
/// A pane split into the tree pushes in from its edge while its neighbours
/// follow; a closed pane's neighbours grow back over its room.
struct PaneMotion {
    tab: i64,
    from: HashMap<i64, Rect>,
    entering: HashMap<i64, Edge>,
    /// Closed panes riding their edge out: the old leaf, its edge and the
    /// collapsed rect it ends at.
    leaving: Vec<(LayoutLeaf, Edge, Rect)>,
    /// The split header grows as a lone pane gains a neighbour, and shrinks
    /// as the split closes back to one pane.
    header: Option<bool>,
    slide: PaneSlide,
}
struct TabCopy {
    headline: String,
    /// Every pane in layout order; the tab shows one line at a time.
    panes: Vec<TabPane>,
    /// The pane in `panes` that has focus.
    focus: usize,
}
/// One line of a tab's headline: a chat, or the file beside it.
struct TabPane {
    /// The pane's leaf, and whether this is its file side.
    key: (i64, bool),
    title: String,
    mark: PaneMark,
}
enum PaneMark {
    /// The provider, with the session id when its mark is lit.
    Session(String, Option<i64>),
    /// A file's name, or `None` for changes and commits.
    File(String),
    /// A registered workspace app pane's icon.
    App(&'static str),
    /// The same appearance snapshot used by the Bot's sidebar avatar.
    Bot(crate::avatar::BotLookConfig),
}
/// Below this a chat column stops being comfortable to read.
const MIN_CHAT_WIDTH: f32 = 420.;
const MAX_SESSION_STACK: usize = 3;
const PANE_LIMIT_MESSAGE: &str = "Not enough room to tile here. Widen the window or use another tab; columns can contain up to three panes.";
/// A sideways tab drag sags; only a deliberate pull below the strip
/// targets a pane (TitleBar's PANE_DROP_PULL).
const PANE_DROP_PULL: f32 = 32.;

pub(crate) struct Shell {
    bots: Option<Entity<crate::bots::Bots>>,
    quick_open: Option<quick_open::Open>,
    image_lightbox: Option<(Entity<crate::image_lightbox::ImageLightbox>, Subscription)>,
    /// On-demand sampling for Analytics → Execution.
    resources: Entity<ResourceMonitor>,
    sidebar_frame: Entity<Chrome>,
    project_rail_frame: Entity<Chrome>,
    home_frame: Entity<Chrome>,
    status_mark: Entity<StatusMark>,
    task_panel_frame: Entity<Chrome>,
    task_panel: task_panel::TaskPanelState,
    sidebar_search: Entity<input::Input>,
    tabs_frame: Entity<Chrome>,
    store: Database,
    sessions: HashMap<i64, Entity<Conversation>>,
    /// Lightweight history index; only opened chats own VorkUI entities.
    directory: SessionDirectory,
    session_history: SessionHistory,
    session_marks: HashMap<i64, Entity<SessionMark>>,
    tab_marks: HashMap<i64, Entity<SessionMark>>,
    busy_sessions: HashSet<i64>,
    notification_state: notifications::State,
    sidebar: SidebarState,
    deleting: HashSet<i64>,
    session_removal_epoch: u64,
    /// Canonical views for open Bot conversations.
    bot_conversations: crate::bots::BotConversations,
    pages: AppPages,
    pub(crate) workspace: Workspace,
    focus: FocusHandle,
    project_rail_toggle_focus: FocusHandle,
    sidebar_focus: FocusHandle,
    pub(crate) window: WindowState,
    pub(crate) menu: Option<ShellMenu>,
    app_core: Entity<AppCore>,
    rail: ProjectRailState,
    history: VisitHistory,
    /// User navigation invalidates pending requests that would otherwise
    /// focus a new session in a tab or project the user has already left.
    navigation_revision: u64,
    tabs: TabStripState,
    error: Option<String>,
    explorer: Option<Entity<Explorer>>,
    files: FilePanes,
    pending_composer_focus: Option<i64>,
    panes: PaneState,
    /// A resize bouncing off the limit it was dragged into.
    resize_settle: Option<(ResizeTarget, ResizeSettle)>,
    /// The drag is pressing past its limit, so it has already bounced.
    resize_pinned: bool,
    observations: Vec<Subscription>,
}
impl Shell {
    fn open_image(
        &mut self,
        open: &crate::image_lightbox::Open,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((old, _)) = &self.image_lightbox {
            old.update(cx, |view, cx| view.reject_replacement(cx));
            cx.stop_propagation();
            return;
        }
        let owner = open.draft_session.and_then(|id| {
            self.sessions.get(&id).cloned().or_else(|| {
                self.bots
                    .as_ref()
                    .and_then(|bots| bots.read(cx).conversation_for_session(id, cx))
            })
        });
        let owner = owner
            .as_ref()
            .map(crate::conversation::composer_features::annotation_owner);
        let view = cx.new_entity(|cx| {
            crate::image_lightbox::ImageLightbox::new(open.clone(), owner, window, cx)
        });
        let closed = cx.subscribe(&view, |this, _, _: &crate::image_lightbox::Closed, cx| {
            this.image_lightbox = None;
            cx.notify();
        });
        self.image_lightbox = Some((view, closed));
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn new(
        store: Database,
        summaries: Vec<Session>,
        cwd: String,
        saved: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        vorkspace_ui::clock::use_test_clock(cx);
        let mut workspace =
            Workspace::restore_sessions(saved.as_deref(), &summaries, &cwd).unwrap();
        // Fixtures share the folders they name, the way Settings would.
        let roots = {
            let db = locked(&store).unwrap();
            if db.filesystem_roots().unwrap().is_empty() {
                let mut roots = workspace.projects.clone();
                if !cwd.is_empty() && !roots.contains(&cwd) {
                    roots.push(cwd.clone());
                }
                db.share_for_test(&roots).unwrap();
            }
            db.filesystem_roots().unwrap()
        };
        workspace.apply_filesystem(&roots);
        Self::restored(store, summaries, workspace, cx)
    }

    /// Open a fixture with exactly the folders its roster shares.
    #[cfg(test)]
    pub(crate) fn restored(
        store: Database,
        summaries: Vec<Session>,
        workspace: Workspace,
        cx: &mut Context<Self>,
    ) -> Self {
        vorkspace_ui::clock::use_test_clock(cx);
        let (metadata, core) = locked(&store)
            .map(|db| {
                (
                    db.session_sidebar_metadata(&workspace.projects),
                    PreparedCore::read(&db),
                )
            })
            .unwrap_or_default();
        let core = AppCore::install(&store, core, cx);
        Self::new_with_metadata(core, &summaries, workspace, &metadata, cx)
    }
    /// Add a folder the way Settings does.
    #[cfg(test)]
    pub(crate) fn share(&mut self, folder: &str, cx: &mut Context<Self>) {
        {
            let db = locked(&self.store).unwrap();
            let mut roots = db.filesystem_roots().unwrap();
            if !roots.iter().any(|root| root == folder) {
                roots.push(folder.to_owned());
            }
            db.share_for_test(&roots).unwrap();
        }
        if !self.workspace.has_project(folder) {
            self.workspace.projects.push(folder.to_owned());
        }
        let folder = folder.to_owned();
        let roster = self.app_core.read(cx).bot_roster.clone();
        roster.update(cx, |roster, cx| {
            roster.update_roster(
                move |r| {
                    if !r.filesystem.contains(&folder) {
                        r.filesystem.push(folder);
                    }
                },
                cx,
            )
        });
    }

    pub(crate) fn new_with_metadata(
        app_core: Entity<AppCore>,
        summaries: &[Session],
        workspace: Workspace,
        sidebar_metadata: &vorkspace_core::store::SessionSidebarMetadata,
        cx: &mut Context<Self>,
    ) -> Self {
        vorkspace_ui::fluid::init(cx);
        let store = app_core.read(cx).store.clone();
        crate::accounts::install(cx);
        app_core.update(cx, |core, cx| {
            core.initialize_preferences(&workspace, cx);
        });
        let owner = cx.weak_entity();
        let sidebar_frame = cx.new_entity(|_| Chrome {
            owner: owner.clone(),
            kind: ChromeKind::Sidebar,
            renders: 0,
        });
        let tabs_frame = cx.new_entity(|_| Chrome {
            owner: owner.clone(),
            kind: ChromeKind::Tabs,
            renders: 0,
        });
        let task_panel_frame = cx.new_entity(|_| Chrome {
            owner: owner.clone(),
            kind: ChromeKind::TaskPanel,
            renders: 0,
        });
        let home_frame = cx.new_entity(|_| Chrome {
            owner: owner.clone(),
            kind: ChromeKind::Home,
            renders: 0,
        });
        let project_rail_frame = cx.new_entity(|_| Chrome {
            owner,
            kind: ChromeKind::ProjectRail,
            renders: 0,
        });
        let sidebar_search = cx.new_entity(input::Input::search);
        sidebar_search.update(cx, |input, _| input.set_font_size(12.));
        let sidebar_search_events =
            cx.subscribe(&sidebar_search, |this, search, _: &input::Changed, cx| {
                this.sidebar.query = search.read(cx).content.to_lowercase();
                this.redraw_sidebar(cx);
                cx.notify();
            });
        let resources = cx.new_entity(ResourceMonitor::new);
        let resource_observation = cx.observe(&resources, |_, _, cx| cx.notify());
        let resource_stops = cx.subscribe(&resources, |this, _, request: &StopSession, cx| {
            this.stop_resource_turn(request, cx);
        });
        let resource_opens = cx.subscribe(
            &resources,
            |this, _, target: &crate::notifications::delivery::Target, cx| {
                this.open_notice_target(*target, cx);
            },
        );
        let internal = app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .internal_session_ids()
            .collect();
        let directory = SessionDirectory::new(summaries, sidebar_metadata, &internal);
        let notification_state = notifications::State::new(&workspace, cx);

        // Keep context mutations and the clock sample in their original order.
        let init_focus = cx.focus_handle();
        let init_project_rail_toggle_focus = cx.focus_handle().tab_stop(true);
        let init_sidebar_focus = cx.focus_handle();
        let mut this = Self {
            bots: None,
            quick_open: None,
            image_lightbox: None,
            resources,
            sidebar_frame,
            project_rail_frame,
            home_frame,
            status_mark: cx.new_entity(|_| StatusMark::default()),
            task_panel_frame,
            task_panel: Default::default(),
            sidebar_search,
            tabs_frame,
            store,
            sessions: HashMap::new(),
            directory,
            session_history: SessionHistory::default(),
            session_marks: HashMap::new(),
            tab_marks: HashMap::new(),
            busy_sessions: HashSet::new(),
            notification_state,
            sidebar: Self::initial_sidebar(&workspace, sidebar_metadata),
            deleting: HashSet::new(),
            session_removal_epoch: 0,
            bot_conversations: Default::default(),
            pages: AppPages::default(),
            workspace,
            focus: init_focus,
            project_rail_toggle_focus: init_project_rail_toggle_focus,
            sidebar_focus: init_sidebar_focus,
            window: WindowState {
                fullscreen: false,
                observed: false,
                shortcuts: None,
                active: false,
                visible: true,
                blur: None,
                light: false,
                native_window: None,
                viewport_width: 1200.,
                viewport_height: 800.,
                render_passes: 0,
            },
            menu: None,
            app_core,
            rail: ProjectRailState {
                time_refresh: None,
                drag: None,
                list: vorkui::ListState::new(0, vorkui::ListAlignment::Top, px(96.)),
                list_ids: Default::default(),
                search_open: false,
            },
            history: VisitHistory::default(),
            navigation_revision: 0,
            tabs: TabStripState {
                hover: None,
                file_focus: HashMap::new(),
                pending_project_blanks: HashMap::new(),
                new_tab_task: None,
                drag: None,
                skip_tab_click: false,
                scroll: ScrollHandle::new(),
                switcher_anchor: AnchorSlot::default(),
            },
            error: None,
            explorer: None,
            files: FilePanes {
                mounted: HashMap::new(),
                slide: None,
                focused: false,
                drag: false,
            },
            pending_composer_focus: None,
            panes: PaneState {
                preparing_panes: false,
                split_bounds: HashMap::new(),
                bounds: AnchorSlot::default(),
                viewport: AnchorSlot::default(),
                scroll: ScrollHandle::new(),
                scroll_focus: None,
                drag: None,
                sash: None,
                motion: None,
            },
            resize_settle: None,
            resize_pinned: false,
            observations: vec![
                resource_observation,
                resource_stops,
                resource_opens,
                sidebar_search_events,
            ],
        };
        this.bind_app_core(cx);
        let bots = this.initial_bot_views(cx);
        this.bind_initial_bots(&bots, cx);
        this.bots = Some(bots);
        this.prune_deleted_bot_tabs(cx);
        this.bind_notices(cx);
        this.restore_session_views(cx);
        this.reveal_active_tab(cx);
        this.update_chat_visibility(cx);
        this.apply_preferences(cx);
        this.restore_initial_navigation(cx);
        this.watch_runner(cx);

        this
    }

    /// Sending stays paused until the runner says which turns are live.
    fn watch_runner(&self, cx: &mut Context<Self>) {
        use crate::conversation::turn_driver;
        if turn_driver::startup_error(cx).is_none() {
            return;
        }
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
                if this.upgrade().is_none() {
                    return;
                }
                let store = store.clone();
                let found = cx
                    .background_executor()
                    .spawn(async move {
                        let path = locked(&store)?.database_path().to_owned();
                        let endpoint =
                            vorkspace_runtime::runtime::runner::Endpoint::for_database(&path)?;
                        let active = endpoint.active()?;
                        Ok::<_, String>((endpoint, active))
                    })
                    .await;
                let Ok((endpoint, active)) = found else {
                    continue;
                };
                let _ = this.update(cx, |shell, cx| {
                    turn_driver::recovered(endpoint, active, cx);
                    shell.restore_session_views(cx);
                    if let Some(bots) = shell.bots.clone() {
                        bots.update(cx, |bots, cx| bots.runner_recovered(cx));
                    }
                    cx.notify();
                });
                return;
            }
        })
        .detach();
    }

    fn initial_bot_views(&mut self, cx: &mut Context<Self>) -> Entity<crate::bots::Bots> {
        let this = self;
        let bot_owner: std::rc::Rc<dyn crate::bots::host_api::BotsHost> =
            std::rc::Rc::new(cx.weak_entity());
        let bot_active =
            this.workspace
                .active
                .and_then(|id| match this.workspace.app_panes.get(&id)? {
                    crate::workspace::AppPane::Bot(bot) => Some(bot.clone()),
                    _ => None,
                });
        let roster = this.app_core.read(cx).bot_roster.clone();
        cx.new_entity(|cx| {
            crate::bots::Bots::new(
                roster,
                bot_owner,
                this.workspace.preferences.clone(),
                bot_active,
                this.workspace.main_bot.clone(),
                this.notification_state.region.clone(),
                cx,
            )
        })
    }

    fn bind_initial_bots(&mut self, bots: &Entity<crate::bots::Bots>, cx: &mut Context<Self>) {
        let this = self;
        // Only saved folder choices apply. Drafts and canceled file
        // pickers must leave the shared folder list alone.
        let roster = this.app_core.read(cx).bot_roster.clone();
        this.include_bot_projects(roster.read(cx), cx);
        this.sync_session_assignments(cx);
        this.observations
            .push(cx.observe(&roster, |this, roster, cx| {
                this.sync_session_assignments(cx);
                let roster = roster.read(cx);
                let included = this.include_bot_projects(roster, cx);
                let deleted = roster.deleted_bot();
                let waiting = this.pending_home_count();
                this.process_notification_inputs(cx);
                if included {
                    for view in this.sessions.values() {
                        view.update(cx, |view, cx| view.shared_folders_changed(cx));
                    }
                }
                if this.pending_home_count() != waiting {
                    this.invalidate_chrome(cx);
                    cx.notify();
                } else if waiting > 0 && this.showing_home() {
                    // A replacement can keep the same badge count. Refresh the
                    // row and its click target together on the visible page.
                    cx.notify();
                }
                this.sync_settings_context(cx);
                this.reconcile_main_bot(cx);
                let pruned = deleted && this.prune_deleted_bot_tabs(cx);
                this.refresh_request_history(deleted, cx);
                if included || pruned {
                    this.invalidate_chrome(cx);
                    this.publish_layout(cx);
                    cx.notify();
                }
            }));
        this.observations.push(cx.subscribe(
            &roster,
            |this, roster, _: &crate::bots::ExecutionChanged, cx| {
                if this.pages.analytics.queue_retry == Some(roster.read(cx).work_queue_paused()) {
                    this.pages.analytics.queue_retry = None;
                }
                this.sync_session_assignments(cx);
                cx.notify()
            },
        ));
        this.observations.push(cx.subscribe(
            &roster,
            |this, _, _: &crate::bots::WorkChanged, cx| {
                this.refresh_board(cx);
                this.refresh_dashboard(cx);
            },
        ));
        this.observations.push(cx.subscribe(
            &roster,
            |this, _, _: &crate::bots::BoardChanged, cx| {
                this.refresh_board(cx);
                this.refresh_dashboard(cx);
            },
        ));
        this.observations.push(cx.subscribe(
            &roster,
            |this, _, saved: &crate::bots::DocumentSaved, cx| {
                this.refresh_bot_document(saved, cx);
            },
        ));
        this.observations.push(cx.subscribe(
            &roster,
            |this, _, changed: &crate::bots::DashboardChanged, cx| match changed {
                crate::bots::DashboardChanged::Home => this.refresh_action_items(cx),
                crate::bots::DashboardChanged::Usage => this.refresh_analytics(cx),
            },
        ));
        this.bot_conversations = bots.read(cx).conversation_views.clone();
        this.observations.push(
            cx.subscribe(bots, |this, _, event: &crate::bots::Changed, cx| {
                if let crate::bots::Changed::Conversation(session) = event {
                    this.sync_bot_search(*session, cx);
                }
                this.invalidate_chrome(cx);
                cx.notify();
            }),
        );
        bots.update(cx, |bots, _| {
            bots.restore_folded_teams(&this.workspace.folded_teams)
        });
        this.observations.push(cx.subscribe(
            bots,
            |this, bots, _: &crate::bots::TeamsFolded, cx| {
                this.workspace.folded_teams = bots.read(cx).folded_teams();
                this.save_layout(cx);
                this.redraw_sidebar(cx)
            },
        ));
        this.observations.push(
            cx.subscribe(bots, |this, _, _: &crate::bots::RailTicked, cx| {
                this.redraw_sidebar(cx)
            }),
        );
        this.observations.push(cx.subscribe(
            bots,
            |this, _, opened: &crate::bots::TabOpened, cx| {
                this.bot_opened(opened.0.clone(), cx);
            },
        ));
        this.observations.push(cx.subscribe(
            bots,
            |this, _, request: &crate::bots::OpenWorkspacePane, cx| {
                let request = request.clone();
                this.navigation_revision += 1;
                let revision = this.navigation_revision;
                cx.spawn(async move |this, cx| {
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.navigation_revision == revision {
                            this.open_bot_workspace_pane(request, window, cx);
                        }
                    });
                })
                .detach();
            },
        ));
        this.observations.push(
            cx.subscribe(bots, |this, _, _: &crate::bots::TaskPanelToggled, cx| {
                this.toggle_task_panel(cx)
            }),
        );
        let mut bot_error = bots.read(cx).error.clone();
        let mut bot_working = bots.read(cx).any_working(cx);
        let mut bot_dialog = bots.read(cx).dialog_open();
        this.observations
            .push(cx.observe(bots, move |this, bots, cx| {
                let working = bots.read(cx).any_working(cx);
                if std::mem::replace(&mut bot_working, working) != working {
                    this.redraw_sidebar(cx);
                }
                let dialog = bots.read(cx).dialog_open();
                if std::mem::replace(&mut bot_dialog, dialog) != dialog {
                    cx.notify();
                }
                let error = &bots.read(cx).error;
                if *error != bot_error {
                    bot_error = error.clone();
                    cx.notify();
                }
            }));
    }

    fn restore_initial_navigation(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |this, window, cx| {
                if this.navigation_revision == 0 && this.workspace.active.is_some() {
                    let saved_app = this.workspace.active.filter(|id| {
                        this.workspace
                            .app_panes
                            .get(id)
                            .is_some_and(|pane| this.app_pane_available(pane, cx))
                    });
                    if let Some(id) = saved_app {
                        this.open(id, window, cx);
                    } else if !this.restore_scope_tab(true, window, cx)
                        && let Some(active) = this.workspace.active
                        && this.workspace.app_panes.contains_key(&active)
                    {
                        // An unavailable Bot may return. Keep its tab and any
                        // siblings, but never leave a blank pane in front.
                        if let Some(focus) = this
                            .workspace
                            .active_tab()
                            .and_then(|tab| this.available_tab_focus(tab, cx))
                        {
                            this.open(focus, window, cx);
                        } else {
                            this.show_home(window, cx);
                        }
                    }
                }
                this.publish_layout(cx);
            });
        })
        .detach();
    }

    fn initial_sidebar(
        workspace: &Workspace,
        sidebar_metadata: &vorkspace_core::store::SessionSidebarMetadata,
    ) -> SidebarState {
        SidebarState {
            slide: None,
            fraction: if workspace.sidebar_visible { 1. } else { 0. },
            content_width: workspace.right_panel_width,
            groups: sidebar_metadata
                .groups
                .iter()
                .map(|(project, groups)| {
                    (
                        project.clone(),
                        Arc::new(session_groups::FolderIndex::new(groups.clone())),
                    )
                })
                .collect(),
            renaming: None,
            group_writes: None,
            selected_sessions: HashSet::new(),
            selection_anchor: None,
            context_selection: false,
            target: None,
            hovered_session: None,
            filter_anchor: AnchorSlot::default(),
            query: String::new(),
            project_anchor: AnchorSlot::default(),
            resize: None,
            skip_session_click: false,
        }
    }

    fn update_chat_visibility(&mut self, cx: &mut Context<Self>) {
        if let Some(manager) = self.bots.clone() {
            let context = self.workspace_bot_context();
            manager.update(cx, |manager, cx| {
                manager.set_workspace_context(context.as_deref(), cx);
            });
            if let Some(bot) = context
                .as_deref()
                .and_then(|id| manager.read(cx).roster.get(id))
                && let Some(session) = bot.session_id
            {
                self.clear_seen_bot_result(session, cx);
            }
        }
        self.refresh_pane_visibility(cx);
    }

    fn shown_panes(&self, cx: &App) -> HashSet<i64> {
        self.workspace
            .active_tab()
            .filter(|_| self.pages.settings.is_none())
            .map(|tab| {
                self.workspace
                    .layout(tab)
                    .leaves()
                    .into_iter()
                    .map(|leaf| leaf.id)
                    .filter(|id| {
                        self.workspace
                            .app_panes
                            .get(id)
                            .is_none_or(|pane| self.app_pane_available(pane, cx))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Availability changes can affect what is drawn without taking over navigation.
    fn refresh_pane_visibility(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_panes(cx);
        let mut visible_chats = HashSet::with_capacity(shown.len());
        for &id in &shown {
            if self.ensure_session(id, cx).is_some() {
                visible_chats.insert(id);
            }
        }
        let visible_entities = visible_chats
            .iter()
            .filter(|_| self.window.visible)
            .map(|id| self.sessions[id].entity_id())
            .collect();
        let bot_chats = self.update_app_pane_visibility(&shown, visible_entities, cx);
        self.session_history.update_visibility(
            &self.sessions,
            visible_chats,
            &bot_chats,
            self.window.visible,
            cx,
        );
        self.session_history.trim(&self.sessions, cx);
    }
    fn refresh_session_mark(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(id) = self.workspace.session_for_pane(id) else {
            return;
        };
        let Some(view) = self.sessions.get(&id) else {
            return;
        };
        let session = view.read(cx);
        let busy = session.responding()
            || (session.checking_outcome() && !session.notification_was_cancelled());
        let was_unseen = self.workspace.unread_outcomes.get(&id).copied();
        let focused = !self.bot_active()
            && self.pages.settings.is_none()
            && self.pages.search.is_none()
            && self.workspace.active == Some(id);
        if busy {
            self.busy_sessions.insert(id);
            self.workspace.unread_outcomes.remove(&id);
        } else if session.is_stopping() || session.notification_was_cancelled() {
            // Explicit cancellation is already idle in the UI. The worker is
            // only finishing its save, so it must not announce a completed turn.
            self.busy_sessions.remove(&id);
            self.workspace.unread_outcomes.remove(&id);
        } else if self.busy_sessions.remove(&id)
            && !focused
            && let Some(result) = session.background_completion()
        {
            self.workspace.unread_outcomes.insert(id, result);
        }
        if focused {
            self.workspace.unread_outcomes.remove(&id);
        }
        let state = if busy {
            MarkState::Working
        } else if let Some(result) = self.workspace.unread_outcomes.get(&id) {
            MarkState::Finished(*result)
        } else {
            MarkState::Idle
        };
        // A blocked turn is still busy, but the tab asks for attention first.
        let attention = session.needs_approval();
        let tab_state = if attention {
            MarkState::Attention
        } else {
            state
        };
        let provider = session.summary.provider.clone();
        let unseen_changed = self.workspace.unread_outcomes.get(&id).copied() != was_unseen;
        let cwd = session.summary.cwd.clone();
        // A working session's grid takes its project's colour.
        let color = vorkspace_core::project_appearance::project_color(&cwd);
        self.session_marks[&id].update(cx, |mark, cx| {
            mark.set_color(color, cx);
            mark.set(&provider, state, cx)
        });
        self.tab_marks[&id].update(cx, |mark, cx| {
            mark.set_color(color, cx);
            mark.set(&provider, tab_state, cx)
        });
        if unseen_changed {
            self.save_layout(cx);
        }
    }
    fn transfer_response(&mut self, transfer: Transfer, cx: &mut Context<Self>) {
        use vorkspace_core::{
            agent::{Handoff, Settings},
            response,
        };
        let navigation_revision = self.navigation_revision;
        let store = self.store.clone();
        let mut install = self.session_install(cx);
        let work = cx.background_executor().spawn(async move {
            let shown = &transfer.history[..transfer.end];
            let brief = if transfer.origin == 0 {
                response::handoff(shown)
            } else {
                // The recap names files edited anywhere in the conversation.
                let mut rows = locked(&store)?.load(transfer.session)?.rows;
                rows.truncate(transfer.origin);
                rows.extend_from_slice(shown);
                response::handoff(&rows)
            };
            let settings = Settings {
                revision: response::now_ms() * 1_000_000,
                model: transfer.target.model.clone(),
                effort: transfer.target.effort.clone(),
                long_context: transfer.target.long_context,
                access: transfer
                    .access
                    .for_provider(vorkspace_core::provider::Kind::require(
                        &transfer.target.provider,
                    )?),
                handoff: Some(Handoff {
                    from: transfer.from,
                    brief,
                }),
                ..Settings::default()
            };
            let db = locked(&store)?;
            let summary = db.create_direct_session(
                &transfer.target.provider,
                &transfer.cwd,
                Some(&transfer.title),
                &settings,
            )?;
            install.track(summary.id);
            Ok::<_, String>((summary, settings, install))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((summary, settings, mut install)) => {
                    let id = summary.id;
                    let Some(view) = this.install_prepared(summary, &install, cx) else {
                        this.session_install_failed(cx);
                        return;
                    };
                    view.update(cx, |view, cx| view.install_transfer(settings, cx));
                    this.publish_prepared(&view, Some(&mut install), cx);
                    this.directory.promote(id);
                    if this.navigation_revision == navigation_revision {
                        this.activate_session(id, window, cx);
                    }
                }
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn refresh_rail_times(&self, cx: &mut Context<Self>) {
        if self.window.active
            && self.task_panel_visible()
            && !self.directory.ordered().is_empty()
            && self.pages.settings.is_none()
        {
            self.task_panel_frame.update(cx, |_, cx| cx.notify());
        }
    }
    fn redraw_sidebar(&self, cx: &mut Context<Self>) {
        self.sidebar_frame.update(cx, |_, cx| cx.notify());
        self.project_rail_frame.update(cx, |_, cx| cx.notify());
        self.task_panel_frame.update(cx, |_, cx| cx.notify());
    }
    fn invalidate_chrome(&self, cx: &mut Context<Self>) {
        self.redraw_sidebar(cx);
        self.tabs_frame.update(cx, |_, cx| cx.notify());
    }
    fn reveal_active_tab(&self, cx: &App) {
        if let Some(ix) = self
            .visible_tabs(cx)
            .iter()
            .position(|tab| Some(tab) == self.workspace.active_tab().as_ref())
        {
            self.tabs.scroll.scroll_to_item(ix);
        }
    }
    fn scale_interface(&mut self, delta: i32, window: &mut Window, cx: &mut Context<Self>) {
        let scale = if delta == 0 {
            100
        } else {
            self.workspace
                .preferences
                .ui_scale
                .saturating_add_signed(delta)
                .clamp(
                    vorkspace_ui::preferences::Preferences::MIN_UI_SCALE_PERCENT,
                    vorkspace_ui::preferences::Preferences::MAX_UI_SCALE_PERCENT,
                )
        };
        self.edit_preferences(Some(window), cx, |prefs| prefs.ui_scale = scale);
    }
    /// requestAddToChat(text, "plain"): appended to the tab's draft as its
    /// own paragraph.
    fn add_to_chat(&mut self, id: i64, text: &str, cx: &mut Context<Self>) -> Result<(), String> {
        if self.deleting.contains(&id) {
            return Err("The originating chat is being deleted.".into());
        }
        let view = self
            .ensure_session(id, cx)
            .ok_or("The originating chat is unavailable.")?;
        view.update(cx, |chat, cx| chat.append_file_comment(text, cx))?;
        self.chat_hidden_off(id, cx);
        self.pending_composer_focus = Some(id);
        cx.notify();
        Ok(())
    }
    fn chat_hidden_off(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(file_pane) = self.files.mounted.get(&id) {
            file_pane.update(cx, |r, cx| {
                if r.state.chat_hidden {
                    r.state.chat_hidden = false;
                    cx.emit(crate::file_tools::file_pane::FilePaneEvent::Changed);
                }
            });
        }
    }
    fn refresh_files(&self, cx: &mut Context<Self>) {
        for pane in self.files.mounted.values() {
            pane.update(cx, |pane, cx| pane.refresh(cx));
        }
        if let Some(explorer) = &self.explorer {
            explorer.read(cx).refresh();
        }
    }
    /// Bring marks, visible panes and chrome in line with the selected layout.
    fn refresh_layout(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.workspace.active {
            self.refresh_session_mark(id, cx);
        }
        self.update_chat_visibility(cx);
        self.invalidate_chrome(cx);
    }
    /// Show a changed layout and save it. A change of size alone only saves.
    fn publish_layout(&mut self, cx: &mut Context<Self>) {
        self.refresh_layout(cx);
        self.save_layout(cx);
    }
    fn save_layout(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.save_window_state(cx) {
            self.error = Some(format!("Could not save workspace: {error}"));
            cx.notify();
        }
    }
    /// Make `id` the selected pane, and the one its project returns to.
    fn select_pane(&mut self, id: i64) {
        self.workspace.open(id);
        self.remember_active_title_tab();
    }
    /// Opening something ends here, once its pane is selected. A Bot that opens
    /// itself and a new Search place their own focus and only publish.
    /// Callers decide what they leave: only chats and files join Back and
    /// Forward, and only app panes close Settings.
    fn finish_navigation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_active_tab(cx);
        self.refresh_layout(cx);
        self.focus_active(window, cx);
        self.save_layout(cx);
        cx.notify();
    }
    pub(crate) fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bots) = self.bots.clone()
            && bots.update(cx, |bots, cx| bots.focus_creation(window, cx))
        {
            return;
        }
        // Panes can change behind Settings. The keyboard stays with what shows.
        if let Some(settings) = &self.pages.settings {
            let focus = settings.focus_handle(cx);
            if !focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
            return;
        }
        if let Some(search) = &self.pages.search {
            window.focus(&search.view.focus_handle(cx), cx);
            return;
        }
        if self.workspace.active.is_none() {
            let focus = match self.visible_setup() {
                Some(setup) => setup.focus_handle(cx),
                None => self.home_focus(cx),
            };
            window.focus(&focus, cx);
            return;
        }
        if let Some(crate::workspace::AppPane::Bot(id)) = self
            .workspace
            .active
            .and_then(|id| self.workspace.app_panes.get(&id))
        {
            let id = id.clone();
            if let Some(manager) = self.bots.clone() {
                manager.update(cx, |m, cx| m.focus_bot_pane(&id, window, cx));
            }
            return;
        }
        if let Some(view) = self
            .workspace
            .active
            .and_then(|id| self.pages.bot_document_tabs.get(&id))
        {
            window.focus(&view.focus_handle(cx), cx);
            return;
        }
        if let Some(bots) = self.bots.clone().filter(|_| self.bot_active()) {
            bots.update(cx, |m, cx| m.focus_active(window, cx));
            return;
        }
        if let Some(file_pane) = self
            .active_file_pane(cx)
            .filter(|file_pane| file_pane.read(cx).state.chat_hidden)
        {
            file_pane.update(cx, |r, cx| r.focus_active(window, cx));
            return;
        }
        if let Some(view) = self.workspace.active.and_then(|id| self.sessions.get(&id)) {
            let focus = view.read(cx).input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }
    pub(crate) fn menu_focus(&self) -> vorkui::FocusHandle {
        self.focus.clone()
    }
    pub(crate) fn open(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_title_tab_file_focus();
        if let Some(owner) = self.workspace.session_for_pane(id) {
            if self.deleting.contains(&owner) {
                return;
            }
            let Some(view) = self.ensure_session(owner, cx) else {
                return;
            };
            let project = view.read(cx).summary.cwd.clone();
            if self.workspace.shared_folder(&project) && !self.route_project(&project, cx) {
                return;
            }
        }
        self.prepare_tab_views(id, window, cx);
        if self.workspace.app_panes.contains_key(&id) {
            self.open_app_pane(id, window, cx);
            return;
        }
        if self.workspace.file_owners.contains_key(&id) {
            self.open_file_pane(id, window, cx);
            return;
        }
        if !self.has_session(id, cx) || self.deleting.contains(&id) {
            return;
        }
        self.navigation_revision += 1;
        self.replace_blank_pane(id, cx);
        self.activate_session(id, window, cx);
    }
    /// Opening a conversation that has no tab takes over a blank pane in the
    /// active tab instead of adding a tab.
    fn replace_blank_pane(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.workspace.tab_of(id).is_some()
            || !self.session_metadata(id, cx).summary.has_messages
        {
            return;
        }
        let Some(tab) = self.workspace.active_tab() else {
            return;
        };
        let cwd = &self.session_metadata(id, cx).summary.cwd;
        let blank = |pane: i64| {
            if self.workspace.file_owners.contains_key(&pane)
                || self.directory.assignment(pane).is_some()
                || !self.has_session(pane, cx)
            {
                return false;
            }
            let s = self.session_metadata(pane, cx);
            &s.summary.cwd == cwd
                && !s.summary.has_messages
                && !s.busy
                && !s.has_saved_draft()
                && self
                    .sessions
                    .get(&pane)
                    .is_none_or(|v| v.read(cx).input.read(cx).content.is_empty())
        };
        let focused = self.workspace.tab_focus(tab);
        let Some(pane) = std::iter::once(focused)
            .chain(self.workspace.layout(tab).leaf_ids())
            .find(|pane| blank(*pane))
        else {
            return;
        };
        self.workspace.swap_session(pane, id);
        if let Some(next) = self.workspace.tab_of(id) {
            self.replace_title_tab_key(tab, next);
        }
    }
    fn activate_session(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.ensure_session(id, cx) else {
            return;
        };
        let project = view.read(cx).summary.cwd.clone();
        // Revoking a folder leaves old conversations readable. Never infer a
        // new grant or switch the file browser to that historical directory.
        if self.workspace.shared_folder(&project) {
            if !self.route_project(&project, cx) {
                return;
            }
            self.workspace.project = project;
            self.workspace
                .project_focus
                .insert(self.workspace.project.clone(), id);
        }
        self.leave_app_search(cx);
        self.history.record(id);
        if self.session_history.selected().contains(&id) {
            view.update(cx, |v, cx| v.load(cx));
        }
        self.files.focused = self
            .workspace
            .file_panes
            .get(&id)
            .is_some_and(|file_pane| file_pane.chat_hidden);
        self.select_pane(id);
        self.finish_navigation(window, cx);
    }
    pub(crate) fn close(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        self.close_containing_tab(id, window, cx);
    }
    fn close_containing_tab(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.workspace.tab_of(id) {
            self.close_title_tabs(&[tab], None, window, cx);
        }
    }
    fn visit(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.history.step(step) {
            self.leave_settings(window, cx);
            self.open(id, window, cx);
        }
    }
    fn cycle(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.visible_tabs(cx);
        if tabs.is_empty() {
            return;
        }
        let active = self.workspace.active_tab();
        let current = tabs.iter().position(|tab| Some(tab) == active.as_ref());
        let next = current.map_or(if step < 0 { tabs.len() - 1 } else { 0 }, |index| {
            (index as isize + step).rem_euclid(tabs.len() as isize) as usize
        });
        self.leave_settings(window, cx);
        self.open_title_tab(&tabs[next], window, cx);
    }
    fn focus_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = &self.pages.settings {
            window.focus(&settings.focus_handle(cx), cx);
            return;
        }
        window.focus(&self.focus, cx);
        if self.files.focused
            && let Some(file_pane) = self.active_file_pane(cx)
        {
            file_pane.update(cx, |r, cx| r.focus_active(window, cx));
        } else {
            self.focus_active(window, cx);
        }
    }
    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.sidebar_visible && self.sidebar_focus.contains_focused(window, cx) {
            self.focus_workspace(window, cx);
        }
        self.set_sidebar_visible(!self.workspace.sidebar_visible);
        self.refresh_layout(cx);
        cx.notify();
    }
    fn set_sidebar_visible(&mut self, visible: bool) {
        if visible == self.workspace.sidebar_visible {
            return;
        }
        let to = if visible { 1. } else { 0. };
        self.sidebar.slide = Some(match self.sidebar.slide.take() {
            Some(slide) => slide.retarget(to, vorkspace_ui::clock::Instant::now()),
            None => PaneSlide::new(1. - to, to, self.workspace.right_panel_width),
        });
        self.sidebar.resize = None;
        self.workspace.sidebar_visible = visible;
    }

    pub(crate) fn select_project(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enter_project(path, false, window, cx)
    }
    /// A deliberate click on a project means "show me this project": it
    /// always leaves a visible Bot and lands on a session, even when the
    /// Bot belongs to that project or was the project's last focused tab.
    pub(crate) fn open_project_from_user(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_settings(window, cx);
        self.enter_project(path, true, window, cx)
    }
    fn enter_project(
        &mut self,
        path: String,
        explicit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.route_project(&path, cx) {
            return;
        }
        // Programmatic reselection of the visible Bot's project keeps its
        // live detail editor; a user's click on the project leaves the Bot.
        if !explicit
            && path == self.workspace.project
            && self.pages.settings.is_none()
            && let Some(bot) = self.workspace_bot_context()
            && self
                .bots
                .as_ref()
                .is_some_and(|manager| manager.read(cx).active.as_deref() == Some(bot.as_str()))
            && let Some(tab) = self.workspace.active_tab()
            && self.workspace.scope_focus.get(&self.tab_scope()) == Some(&tab)
            && self.visible_tabs(cx).contains(&tab)
        {
            return;
        }
        self.sidebar.selected_sessions.clear();
        self.sidebar.selection_anchor = None;
        self.sidebar.target = None;
        self.navigation_revision += 1;
        self.quick_open = None;
        self.leave_app_search(cx);
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |m, cx| m.close(cx));
        }
        self.workspace.project = path.clone();
        self.workspace.active = None;
        // Restore the last scoped tab before falling back to a session; an
        // explicit project click never lands back on the Bot it just left.
        if self.restore_scope_tab(!explicit, window, cx) {
            return;
        }
        self.workspace.active = self
            .workspace
            .project_focus
            .get(&path)
            .copied()
            .filter(|id| self.workspace.tab_of(*id).is_some() && self.pane_in_scope(*id, cx))
            // The project's last focus may be the Bot being left.
            .filter(|id| !explicit || !self.is_bot_pane(*id))
            .or_else(|| {
                self.visible_tabs(cx)
                    .iter()
                    .rev()
                    .copied()
                    .filter(|&tab| self.tab_matches_selection(tab, cx))
                    .map(|tab| self.workspace.tab_focus(tab))
                    .find(|&id| self.pane_project(id, cx).is_some())
            });
        if let Some(id) = self.workspace.active {
            self.open(id, window, cx);
        } else {
            self.ensure_project_session(window, cx);
        }
        self.focus_active(window, cx);
        self.publish_layout(cx);
        cx.notify();
    }
    fn ensure_project_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.project.is_empty() || self.workspace.active.is_some() || self.bot_active()
        {
            return;
        }
        if let Some(id) = self.directory.ordered().iter().copied().find(|id| {
            let s = self.session_metadata(*id, cx);
            self.session_available_here(*id, cx)
                && self.directory.assignment(*id).is_none()
                && s.summary.cwd == self.workspace.project
                && !s.summary.has_messages
                && !s.busy
                && !s.has_saved_draft()
                && self
                    .sessions
                    .get(id)
                    .is_none_or(|v| v.read(cx).input.read(cx).content.is_empty())
                && self.workspace.tab_of(*id).is_none()
                && self
                    .workspace
                    .file_panes
                    .get(id)
                    .is_none_or(|r| r.tabs.is_empty())
        }) {
            self.activate_session(id, window, cx);
        } else {
            // A project change may be part of opening a specific tab or split.
            // Let that navigation finish before creating a durable blank.
            let shell = cx.weak_entity();
            let revision = self.navigation_revision;
            cx.defer(move |cx| {
                let _ = shell.update(cx, |shell, cx| {
                    if shell.navigation_revision == revision && shell.workspace.active.is_none() {
                        shell.create_session(shell.default_kind(), true, cx);
                    }
                });
            });
        }
    }
    fn open_project(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_settings(crate::settings::Section::Filesystem, window, cx);
            });
        })
        .detach();
    }

    fn project_label(&self, path: &str) -> String {
        project_name(path)
    }

    /// History and search never grant access to a folder.
    fn route_project(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if path.is_empty() {
            return true;
        }
        if !self.workspace.shared_folder(path) {
            self.error = Some("To use this folder, add it in Settings → Filesystem.".into());
            cx.notify();
            return false;
        }
        true
    }

    fn create(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.workspace.project.is_empty() {
            self.open_project(cx);
        } else {
            self.create_session(kind, false, cx);
        }
    }
    fn new_chat_settings(&self, kind: Kind, cx: &App) -> vorkspace_core::agent::Settings {
        let model = self
            .workspace
            .preferences
            .default_models
            .get(kind.id())
            .cloned();
        let access = crate::conversation::default_access(kind, cx);
        let effort = crate::conversation::preferred_effort(kind.id(), cx);
        vorkspace_core::agent::Settings {
            model,
            access,
            effort,
            ..Default::default()
        }
    }
    fn create_session(&mut self, kind: Kind, only_if_empty: bool, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let cwd = self.workspace.project.clone();
        if cwd.is_empty() {
            return;
        }
        let blank_key = vorkspace_core::files::path_key(&cwd);
        if only_if_empty
            && self
                .tabs
                .pending_project_blanks
                .insert(blank_key.clone(), self.navigation_revision)
                .is_some()
        {
            // Reselecting a project can join its pending creation. An intervening
            // visit to Home must still win over an older request.
            return;
        }
        let settings = self.new_chat_settings(kind, cx);
        let navigation_revision = self.navigation_revision;
        let mut install = self.session_install(cx);
        let work = cx.background_executor().spawn({
            let cwd = cwd.clone();
            async move {
                let store = locked(&store)?;
                let summary = store.create_direct_session(kind.id(), &cwd, None, &settings)?;
                install.track(summary.id);
                Ok::<_, String>((summary, settings, install))
            }
        });
        let previous = self.tabs.new_tab_task.take();
        self.tabs.new_tab_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            if let Some(previous) = previous {
                previous.await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let navigation_revision = if only_if_empty {
                    this.tabs
                        .pending_project_blanks
                        .remove(&blank_key)
                        .unwrap_or(navigation_revision)
                } else {
                    navigation_revision
                };
                match result {
                    Ok((summary, settings, mut install)) => {
                        let id = summary.id;
                        let Some(view) = this.install_prepared(summary, &install, cx) else {
                            this.session_install_failed(cx);
                            return;
                        };
                        view.update(cx, |view, cx| view.seed_new_settings(settings, cx));
                        this.publish_prepared(&view, Some(&mut install), cx);
                        if this.workspace.project != cwd
                            || this.navigation_revision != navigation_revision
                            || (only_if_empty
                                && (this.workspace.active.is_some()
                                    || this.pages.settings.is_some()))
                        {
                            this.invalidate_chrome(cx);
                            cx.notify();
                            return;
                        }
                        this.directory.promote(id);
                        this.leave_settings(window, cx);
                        this.activate_session(id, window, cx);
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }
}
/// Highlight only the existing hairline; its parent keeps the wider, transparent
/// grab area centered on that line. The wash brightens the underlying border.
fn resize_border(vertical: bool, dragging: bool) -> vorkui::Div {
    div()
        .absolute()
        .bg(content(0.3))
        .opacity(if dragging { 1. } else { 0. })
        .group_hover("resize-handle", |s| s.opacity(1.))
        .map(|d| {
            if vertical {
                d.top_0()
                    .h_full()
                    .left(vorkui::relative(0.5))
                    .ml(px(-0.5))
                    .w(px(1.))
            } else {
                d.left_0()
                    .w_full()
                    .top(vorkui::relative(0.5))
                    .mt(px(-0.5))
                    .h(px(1.))
            }
        })
}

/// paneEnterFrom/collapsedRect: a pane on an outer edge slides in from it;
/// one in the middle opens from its centre line.
fn enter_from(leaf: &LayoutLeaf) -> (Edge, Rect) {
    let r = leaf.rect;
    let edge = 0.001;
    if leaf.axis == SplitDir::Right {
        if r.x + r.w >= 1. - edge {
            return (
                Edge::Right,
                Rect {
                    x: r.x + r.w,
                    w: 0.,
                    ..r
                },
            );
        }
        if r.x <= edge {
            return (Edge::Left, Rect { w: 0., ..r });
        }
        (
            Edge::Right,
            Rect {
                x: r.x + r.w / 2.,
                w: 0.,
                ..r
            },
        )
    } else {
        if r.y + r.h >= 1. - edge {
            return (
                Edge::Bottom,
                Rect {
                    y: r.y + r.h,
                    h: 0.,
                    ..r
                },
            );
        }
        if r.y <= edge {
            return (Edge::Top, Rect { h: 0., ..r });
        }
        (
            Edge::Bottom,
            Rect {
                y: r.y + r.h / 2.,
                h: 0.,
                ..r
            },
        )
    }
}
impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prepare_shell_frame(window, cx);
        self.configure_shell_window(window, cx);
        let sidebar_width = self.prepare_shell_sidebar(window, cx);
        self.observe_shell_window(window, cx);
        self.sync_shell_panels(window, cx);
        let covers_html = self.menu.is_some()
            || self.quick_open.is_some()
            || self.notification_state.whats_new.is_some()
            || self.image_lightbox.is_some()
            || self
                .bots
                .as_ref()
                .is_some_and(|bots| bots.read(cx).dialog_open());
        for pane in self.files.mounted.values() {
            pane.update(cx, |pane, cx| pane.cover_html(covers_html, cx));
        }
        for pane in self.pages.bot_document_tabs.values() {
            pane.update(cx, |pane, cx| pane.cover_html(covers_html, cx));
        }
        let workspace = self.shell_workspace_root(cx);
        let workspace = self.shell_file_and_page_actions(workspace, cx);
        let workspace = self.shell_window_and_create_actions(workspace, cx);
        let workspace = self.shell_tab_actions(workspace, cx);
        let workspace = self.shell_session_actions(workspace, cx);
        let workspace = self.shell_dismiss_action(workspace, cx);
        let workspace = self.shell_panel_actions(workspace, cx);
        let workspace = self.shell_pane_actions(workspace, cx);
        let workspace = self.shell_drag_handlers(workspace, cx);
        let workspace = self.shell_workspace_surfaces(workspace, sidebar_width, window, cx);
        self.shell_window_surface(workspace, cx)
    }
}

impl Shell {
    fn prepare_shell_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scale = self.workspace.preferences.interface_scale();
        if window.ui_scale() != scale {
            window.set_ui_scale(scale, cx);
            self.invalidate_chrome(cx);
        }
        self.tick_resize_settle(window);
        self.resume_setup(window, cx);
        if let Some(id) = self.pending_composer_focus.take()
            && self
                .workspace
                .active
                .and_then(|pane| self.workspace.session_for_pane(pane))
                == Some(id)
            && let Some(view) = self.sessions.get(&id)
        {
            self.files.focused = false;
            window.focus(&view.read(cx).input.focus_handle(cx), cx);
        }
        if let Some(m) = &self.bots {
            m.update(cx, |m, _| m.bind_window(window));
        }
        self.window.render_passes += 1;
    }

    fn configure_shell_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Native fullscreen transitions resize the window, which redraws it.
        self.window.fullscreen = window.is_fullscreen();
        let p = &self.workspace.preferences;
        if configure(p) {
            cx.refresh_windows();
        }
        let blur = p.sidebar_blur.min(100);
        if self.window.blur != Some(blur) {
            self.window.blur = Some(blur);
            vorkspace_macos::window_appearance::apply_blur(window, blur);
        }
        let light = self.visible_setup().is_some();
        if std::mem::replace(&mut self.window.light, light) != light {
            window.set_light_titlebar(light);
        }
        self.sync_settings_context(cx);
    }

    fn prepare_shell_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> f32 {
        self.sidebar.fraction = match &self.sidebar.slide {
            Some(slide) => {
                let (fraction, done) = slide.at(vorkspace_ui::clock::Instant::now());
                if done {
                    self.sidebar.slide = None;
                } else {
                    window.request_animation_frame();
                }
                fraction
            }
            None => {
                if self.workspace.sidebar_visible {
                    1.
                } else {
                    0.
                }
            }
        };
        if self.pages.settings.is_some() {
            self.sidebar.fraction = 0.;
        }
        let room = (window.viewport_size().width.as_f32() - self.classic_rail_width()).max(0.);
        let width = self
            .workspace
            .right_panel_width
            .min((room - 252.).max(room * 0.31));
        if self.sidebar.content_width != width {
            self.sidebar.content_width = width;
            self.invalidate_chrome(cx);
        }
        self.docked_sidebar_width()
    }

    // The two notifications can describe one transition. Read both flags
    // together so restoring a background window also picks up external work.
    fn window_state_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = window.is_visible();
        let active = window.is_window_active();
        let visibility_changed = self.window.visible != visible;
        let focus_changed = self.window.active != active;
        if !visibility_changed && !focus_changed {
            return;
        }
        self.window.visible = visible;
        self.window.active = active;
        if visibility_changed {
            self.refresh_pane_visibility(cx);
            self.sync_explorer(window, cx);
        }
        if focus_changed {
            cx.set_reduce_motion(vorkspace_macos::accessibility::reduce_motion());
            if active {
                // Restoring a hidden window already scheduled its visible reads.
                if !visibility_changed {
                    self.refresh_dashboard(cx);
                }
                self.refresh_files(cx);
                for id in self.session_history.selected() {
                    if let Some(view) = self.sessions.get(id) {
                        view.update(cx, |v, cx| v.refresh_if_stale(cx));
                    }
                }
                self.refresh_notification_permission(cx);
                self.refresh_rail_times(cx);
            } else {
                self.rail.time_refresh = None;
            }
        }
        if visible
            && (visibility_changed || active)
            && let Some(bots) = &self.bots
        {
            bots.update(cx, |bots, cx| bots.refresh_external_changes(cx));
        }
        cx.notify();
    }

    fn observe_shell_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.window.observed {
            self.window.observed = true;
            self.window.native_window = window.window_handle().downcast();
            self.window.shortcuts = Some(shortcuts::install(cx.weak_entity(), window, cx));
            self.observations
                .push(cx.on_focus_lost(window, |this, window, cx| {
                    // Cached editors and previews can outlive their rendered pane.
                    // Recover as soon as its focus node leaves the tree, including
                    // close paths without a Window in their original event.
                    let target = window
                        .focus_lost_restore_target(cx)
                        .unwrap_or_else(|| this.focus.clone());
                    window.focus(&target, cx);
                }));
            self.window.active = window.is_window_active();
            self.window.visible = window.is_visible();
            if !self.window.visible {
                self.refresh_pane_visibility(cx);
            }
            self.observations
                .push(cx.observe_window_visibility(window, Self::window_state_changed));
            self.observations
                .push(cx.observe_window_activation(window, Self::window_state_changed));
            self.start_native_notifications(cx);
            // Closing hides the surface. Quit owns shutdown.
            window.on_window_should_close(cx, |window, _| {
                window.hide_window();
                false
            });
            self.observations
                .push(cx.observe_window_bounds(window, |this, window, cx| {
                    let size = window.viewport_size();
                    if let Some(mut bounds) = this.panes.viewport.get() {
                        bounds.size.width = px((bounds.size.width.as_f32() + size.width.as_f32()
                            - this.window.viewport_width)
                            .max(0.));
                        bounds.size.height = px((bounds.size.height.as_f32()
                            + size.height.as_f32()
                            - this.window.viewport_height)
                            .max(0.));
                        this.panes.viewport.set(Some(bounds));
                    }
                    this.window.viewport_width = size.width.as_f32();
                    this.window.viewport_height = size.height.as_f32();
                    cx.notify();
                }));
        }
    }

    fn sync_shell_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.window.viewport_width = window.viewport_size().width.as_f32();
        self.window.viewport_height = window.viewport_size().height.as_f32();
        self.sync_explorer(window, cx);
        self.sync_notices(cx);
    }

    fn shell_workspace_root(&mut self, cx: &Context<Self>) -> vorkui::Div {
        div()
            .id("vorkspace-workspace")
            .role(Role::Application)
            .aria_label("vorkspace Native")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::open_image))
            .on_action(
                cx.listener(|this, open: &crate::diagrams::Open, window, cx| {
                    this.open_image(
                        &crate::image_lightbox::Open {
                            source: crate::image_lightbox::Source::Diagram {
                                kind: open.kind,
                                source: open.source.clone(),
                                natural: open.natural,
                            },
                            alt: open.alt.clone(),
                            draft_session: None,
                        },
                        window,
                        cx,
                    );
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(shell_fill())
            .text_color(content(1.))
            .font_family(vorkspace_ui::fonts::UI)
    }

    fn shell_file_and_page_actions(
        &mut self,
        workspace: vorkui::Div,
        cx: &Context<Self>,
    ) -> vorkui::Div {
        workspace
            .on_action(cx.listener(
                |this, event: &crate::conversation::AskSessionOwner, window, cx| {
                    // Resolve the session itself. A ticket may have moved to a different Bot.
                    if let Some(owner) = this.task_owner(event.0, cx)
                        && let Some(manager) = this.bots.clone()
                    {
                        manager.update(cx, |bots, cx| bots.open(&owner, window, cx));
                    }
                },
            ))
            .on_action(
                cx.listener(|this, event: &crate::task_link::OpenTicket, window, cx| {
                    this.show_work_ticket(event.0.clone(), window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, event: &crate::file_link::OpenPath, window, cx| {
                    this.open_file_link(event, window, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &GoToFile, window, cx| {
                    this.open_quick_open(false, window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_quick_open(true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenAppearance, window, cx| {
                this.open_settings(crate::settings::Section::Appearance, window, cx)
            }))
    }

    fn shell_window_and_create_actions(
        &mut self,
        workspace: vorkui::Div,
        cx: &Context<Self>,
    ) -> vorkui::Div {
        workspace
            .on_action(|_: &MinimizeWindow, window, _| window.minimize_window())
            .on_action(|_: &ZoomWindow, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(crate::settings::Section::General, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &session_groups::RenameSidebarItem, window, cx| {
                    this.rename_sidebar_item(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &NewCodex, _, cx| this.create(this.default_kind(), cx)),
            )
            .on_action(cx.listener(|this, _: &NewClaude, _, cx| this.create(Kind::Claude, cx)))
            .on_action(cx.listener(|this, _: &OpenProject, window, cx| {
                this.open_settings(crate::settings::Section::Filesystem, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ShowBoard, window, cx| this.show_board(None, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowSessions, window, cx| this.show_sessions(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ShowHome, window, cx| this.show_home(window, cx)))
            .on_action(cx.listener(|this, _: &ShowNextWaiting, window, cx| {
                this.show_next_waiting(window, cx)
            }))
    }

    fn shell_tab_actions(&mut self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        workspace
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if this.pages.settings.is_some() {
                    this.close_settings(window, cx);
                    return;
                }
                if this.workspace.active.is_none() && this.pages.search.is_some() {
                    this.close_app_search(window, cx);
                    return;
                }
                // A focused file pane closes its tab first, as a focused file pane does.
                if this.files.focused
                    && let Some(file_pane) = this.active_file_pane(cx)
                {
                    file_pane.update(cx, |r, cx| r.close_active(cx));
                    return;
                }
                if let Some(id) = this.workspace.active {
                    // Close Pane (⌘W) in a split; the whole tab otherwise.
                    this.close_pane(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle(1, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| this.cycle(-1, window, cx)))
            .on_action(cx.listener(|this, _: &VisitBack, window, cx| this.visit(-1, window, cx)))
            .on_action(cx.listener(|this, _: &VisitForward, window, cx| this.visit(1, window, cx)))
            .on_action(cx.listener(|this, _: &CloseAllTabs, window, cx| {
                // An empty strip can still have a new-tab request in flight.
                this.navigation_revision += 1;
                this.close_title_tabs(&this.visible_tabs(cx), None, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &CloseOtherTabs, window, cx| {
                    this.close_other_tabs(window, cx)
                }),
            )
            .on_action(cx.listener(|this, action: &ActivateTab, window, cx| {
                this.activate_tab(action.0, window, cx)
            }))
    }

    fn shell_session_actions(&mut self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        workspace
            .on_action(cx.listener(|this, _: &PreviousSession, window, cx| {
                this.step_session(-1, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextSession, window, cx| {
                this.step_session(1, false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousSessionInTab, window, cx| {
                this.step_session(-1, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &NextSessionInTab, window, cx| {
                this.step_session(1, true, window, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousProject, window, cx| {
                this.step_project(-1, window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextProject, window, cx| this.step_project(1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SwitchModel, window, cx| {
                if let Some(view) = this.workspace.active.and_then(|id| this.sessions.get(&id)) {
                    view.update(cx, |v, cx| v.toggle_recent_models(window, cx));
                }
            }))
    }

    fn shell_dismiss_action(&mut self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        workspace.on_action(cx.listener(
            |this, _: &vorkspace_ui::actions::DismissMenu, window, cx| {
                if this.quick_open.is_some() {
                    this.close_quick_open(window, cx);
                    return;
                }
                if let Some(settings) = this.pages.settings.clone() {
                    if !settings.update(cx, |s, cx| s.dismiss_transient(window, cx)) {
                        this.close_settings(window, cx);
                    }
                    return;
                }
                if this.pages.search.is_some() {
                    this.close_app_search(window, cx);
                    return;
                }
                if let Some(bots) = this.bots.clone()
                    && bots.update(cx, |m, cx| m.dismiss_settings(window, cx))
                {
                    return;
                }
                if this.rail.search_open {
                    this.close_rail_search(window, cx);
                    return;
                }
                if this.menu.is_none()
                    && let Some(setup) = this.visible_setup().cloned()
                {
                    setup.update(cx, |setup, cx| setup.back(cx));
                    return;
                }
                if this.menu.is_none() && this.showing_home() && this.dismiss_home_controls(cx) {
                    return;
                }
                // Returning to a split can focus the composer while Find is open.
                // Give Find the first Escape, and never stop a chat behind a file.
                if this.menu.is_none()
                    && let Some(chat) = this.foreground_chat(cx)
                {
                    if chat.read(cx).finding() {
                        chat.update(cx, |chat, cx| chat.dismiss_find(window, cx));
                        return;
                    }
                    if !this.bot_active() {
                        chat.update(cx, |chat, cx| chat.stop_if_busy(cx));
                    }
                }
                this.close_menu(cx);
                this.tabs.drag = None;
                this.cancel_pane_drag(cx);
                this.panes.sash = None;
                this.invalidate_chrome(cx);
                cx.notify();
            },
        ))
    }

    fn chat_in_pane<'a>(&'a self, pane: i64, cx: &'a App) -> Option<&'a Entity<Conversation>> {
        match self.workspace.app_panes.get(&pane) {
            Some(crate::workspace::AppPane::Bot(id)) => self.bots.as_ref()?.read(cx).pane_chat(id),
            None if !self.workspace.file_owners.contains_key(&pane)
                && !self.file_covers_chat(pane, cx) =>
            {
                self.sessions.get(&pane)
            }
            _ => None,
        }
    }

    /// The chat in front, unless a page or a file covers it.
    fn foreground_chat(&self, cx: &App) -> Option<Entity<Conversation>> {
        if self.pages.settings.is_some() || self.pages.search.is_some() || self.files.focused {
            return None;
        }
        self.chat_in_pane(self.workspace.active?, cx).cloned()
    }

    fn step_chat_search(&mut self, step: isize, cx: &mut Context<Self>) {
        match self
            .foreground_chat(cx)
            .filter(|chat| chat.read(cx).finding())
        {
            Some(chat) => chat.update(cx, |chat, cx| chat.step_find(step, cx)),
            None => cx.propagate(),
        }
    }

    fn shell_panel_actions(&mut self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        workspace
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_project_rail(cx)))
            .on_action(cx.listener(|this, _: &ToggleTaskPanel, _, cx| this.toggle_task_panel(cx)))
            .on_action(
                cx.listener(|this, _: &ToggleRightPanel, window, cx| {
                    this.toggle_sidebar(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SearchFiles, window, cx| {
                this.open_project_file_search(None, window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &FocusSearch, window, cx| this.focus_search(window, cx)),
            )
            // Capture the query in Find even before the first message is sent.
            .on_action(cx.listener(|this, _: &file_viewer::Find, window, cx| {
                match this.foreground_chat(cx) {
                    Some(chat) => chat.update(cx, |chat, cx| chat.open_find(window, cx)),
                    None => cx.propagate(),
                }
            }))
            .on_action(
                cx.listener(|this, _: &file_viewer::FindNext, _, cx| this.step_chat_search(1, cx)),
            )
            .on_action(cx.listener(|this, _: &file_viewer::FindPrevious, _, cx| {
                this.step_chat_search(-1, cx)
            }))
    }

    fn shell_pane_actions(&mut self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        workspace
            .on_action(
                cx.listener(|this, _: &SplitRight, _, cx| this.split_session(SplitDir::Right, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SplitDown, _, cx| this.split_session(SplitDir::Down, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusPaneLeft, window, cx| {
                this.focus_neighbor(Edge::Left, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusPaneRight, window, cx| {
                this.focus_neighbor(Edge::Right, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusPaneUp, window, cx| {
                this.focus_neighbor(Edge::Top, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusPaneDown, window, cx| {
                this.focus_neighbor(Edge::Bottom, window, cx)
            }))
    }

    fn shell_drag_handlers(&mut self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        workspace
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(bots) = &this.bots
                    && bots.read(cx).dragging_rail()
                {
                    bots.update(cx, |m, cx| m.move_rail_drag(event, cx));
                }
                this.move_tab_drag(event, cx);
                this.move_pane_drag(event, cx);
                this.drag_sash(event, cx);
                this.resize_file_pane(event, cx);
                if let Some((start, width)) = this.rail.drag {
                    if event.pressed_button == Some(MouseButton::Left) {
                        let width = width + (event.position.x - start).as_f32();
                        this.drag_resize(ResizeTarget::ProjectRail, width, cx);
                        this.project_rail_frame.update(cx, |_, cx| cx.notify());
                    } else {
                        this.release_resizes(cx);
                    }
                }
                if let Some((start, width)) = this.sidebar.resize {
                    if event.pressed_button == Some(MouseButton::Left) {
                        let delta = (event.position.x - start).as_f32();
                        let width = width + delta;
                        this.drag_resize(ResizeTarget::Sidebar, width, cx);
                    } else {
                        this.release_resizes(cx);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.finish_tab_drag(window, cx);
                    this.finish_pane_drag(window, cx);
                    if let Some(bots) = &this.bots
                        && bots.read(cx).dragging_rail()
                    {
                        bots.update(cx, |m, cx| m.finish_reorder(cx));
                    }
                    this.release_resizes(cx);
                    if std::mem::take(&mut this.files.drag)
                        && let Some(file_pane) = this.active_file_pane(cx)
                    {
                        file_pane.update(cx, |_, cx| {
                            cx.emit(crate::file_tools::file_pane::FilePaneEvent::Changed)
                        });
                    }
                }),
            )
    }

    fn shell_workspace_surfaces(
        &mut self,
        workspace: vorkui::Div,
        sidebar_width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        let body = match self.visible_setup() {
            Some(setup) => setup.clone().into_any_element(),
            None => {
                if let Some(setup) = &self.pages.setup {
                    setup.update(cx, |setup, _| setup.rest());
                }
                self.layout_body(sidebar_width, window, cx)
            }
        };
        let arrival = self.arrival_cover(window, cx);
        workspace
            .relative()
            .child(body)
            .when(arrival.is_some(), |d| {
                d.capture_key_down(cx.listener(|this, _, _, cx| this.cut_arrival(cx)))
                    .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.cut_arrival(cx)))
            })
            .children(arrival)
            .child(self.notices_overlay(cx))
            .children(self.menu.as_ref().map(|open| {
                let point = matches!(open.anchor, Anchor::Point(_));
                let beside = matches!(open.target, MenuTarget::Project(_));
                // Context menus open at the pointer, as ExplorerMenu
                // does; TabGroupMenu hangs its top-left corner there.
                menu_popover(&open.menu, open.anchor.clone(), cx)
                    .when(point, |p| p.gap(0.))
                    .when(beside, |p| p.side(Side::Right))
            }))
            .children(self.drag_ghost(cx))
            .children(
                self.bots
                    .clone()
                    .and_then(|bots| bots.read(cx).creation_surface()),
            )
            .children(
                self.bots
                    .clone()
                    .and_then(|bots| bots.read(cx).team_surface()),
            )
            .children(self.quick_open_modal(window, cx))
            .children(self.notice_modals(window, cx))
            .children(crate::accounts::get(cx))
            .children(
                self.image_lightbox
                    .as_ref()
                    .map(|(view, _)| crate::image_lightbox::overlay(view)),
            )
    }

    fn shell_window_surface(&self, workspace: vorkui::Div, cx: &Context<Self>) -> vorkui::Div {
        div()
            .relative()
            .size_full()
            .on_action(|_: &crate::Quit, _, cx| crate::quit(cx))
            .on_action(|_: &crate::Restart, _, cx| crate::restart(cx))
            .on_action(
                cx.listener(|this, _: &crate::image_lightbox::ZoomIn, window, cx| {
                    this.scale_interface(10, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::image_lightbox::ZoomOut, window, cx| {
                    this.scale_interface(-10, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &crate::image_lightbox::ResetZoom, window, cx| {
                    this.scale_interface(0, window, cx)
                }),
            )
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            .child(workspace)
    }
}

#[cfg(test)]
pub(crate) mod tests;

pub(crate) fn workspace_target(cx: &App) -> Option<vorkui::AnyWindowHandle> {
    cx.windows()
        .into_iter()
        .find(|handle| handle.downcast::<Shell>().is_some())
}

#[cfg(test)]
mod app_menu_tests {
    use crate::{app_menu::build, settings::Preferences};
    use vorkui::MenuItem;
    use vorkui::VisualTestContext;

    #[test]
    fn a_declined_find_command_stops_at_the_workspace() {
        use std::{cell::Cell, rc::Rc};
        use vorkui::timing::{Event, Work};

        let cx = &mut vorkui::TestAppContext::new();
        cx.update(crate::app_menu::init);
        let (window, _, _) = super::tests::window(cx);
        window
            .update(cx, |shell, w, cx| shell.show_home(w, cx))
            .unwrap();
        cx.run_until_parked();

        // Home has no chat to search. Bound the count inside the observer
        // so a regression fails immediately instead of hanging the test.
        let seen = Rc::new(Cell::new(0));
        let actions = seen.clone();
        cx.update(|cx| {
            cx.observe_foreground(move |event| {
                if let Event::Start(Work::Action("file_viewer::Find"), _) = event {
                    actions.set(actions.get() + 1);
                    assert!(actions.get() <= 2, "Find returned to the menu");
                }
            });
            cx.dispatch_action(&super::file_viewer::Find);
        });
        cx.run_until_parked();
        assert_eq!(seen.get(), 2, "one application and one workspace dispatch");
        cx.update(|cx| cx.dispatch_action(&super::FocusSearch));
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| assert!(shell.pages.search.is_some()))
            .unwrap();
    }

    #[test]
    fn menus_restore_native_commands_and_share_live_workspace_owners() {
        let cx = &mut vorkui::TestAppContext::new();
        cx.update(crate::app_menu::init);
        let (window, _, _) = crate::shell::tests::window_with_explorer(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let menus = build(&Preferences::default());
        assert_eq!(
            menus
                .iter()
                .map(|menu| menu.name.as_str())
                .collect::<Vec<_>>(),
            ["vorkspace", "File", "Edit", "View", "Window"]
        );
        let action = |label: &str| {
            menus
                .iter()
                .flat_map(|menu| &menu.items)
                .find_map(|item| match item {
                    MenuItem::Action { name, action, .. } if name == label => {
                        Some(action.boxed_clone())
                    }
                    _ => None,
                })
                .unwrap()
        };
        for label in ["Search", "Appearance…"] {
            let command = action(label);
            window
                .update(visual, |_, native, cx| {
                    let orphan = cx.focus_handle();
                    native.focus(&orphan, cx);
                })
                .unwrap();
            // Native menus enter through App, outside any borrowed window.
            visual.cx.update(|cx| cx.dispatch_action(command.as_ref()));
            visual.run_until_parked();
            // The sidebar is the user's toggle; only Settings covers it.
            assert_eq!(
                visual.debug_bounds("sidebar-resize").is_none(),
                label == "Appearance…",
                "{label}"
            );
            let state = window
                .read_with(visual, |shell, cx| {
                    (
                        shell
                            .pages
                            .settings
                            .as_ref()
                            .map(|view| view.read(cx).section),
                        shell.pages.search.is_some(),
                    )
                })
                .unwrap();
            let header = visual.debug_bounds("settings-page-header");
            let settings = visual.debug_bounds("settings-view");
            let nav = visual.debug_bounds("settings-nav");
            assert!(
                if label == "Appearance…" {
                    header.is_some()
                } else {
                    visual.debug_bounds("sidebar-content").is_some()
                },
                "{label}: state={state:?}, settings={settings:?}, nav={nav:?}, header={header:?}"
            );
        }
        // Menu and keyboard scaling use the same persisted preference owner.
        for label in ["Zoom In", "Zoom Out", "Reset Zoom"] {
            let command = action(label);
            // Native menus enter through App, outside any borrowed window.
            visual.cx.update(|cx| cx.dispatch_action(command.as_ref()));
            visual.run_until_parked();
            window
                .update(visual, |shell, native, _| {
                    let expected = match label {
                        "Zoom In" => 110,
                        _ => 100,
                    };
                    assert_eq!(shell.workspace.preferences.ui_scale, expected);
                    assert!((native.ui_scale() - expected as f32 / 100.).abs() < f32::EPSILON);
                })
                .unwrap();
        }
        window
            .update(visual, |shell, _, _| {
                assert_eq!(shell.workspace.preferences.ui_scale, 100)
            })
            .unwrap();
    }
    #[test]
    fn workspace_menu_targets_one_live_workspace_while_another_window_is_active() {
        let cx = &mut vorkui::TestAppContext::new();
        use vorkui::AppContext;
        cx.update(crate::app_menu::init);
        let (workspace, _, _) = crate::shell::tests::window(cx);
        let secondary = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(crate::input::Input::new)
            })
            .unwrap()
        });
        secondary
            .update(cx, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| cx.dispatch_action(&super::FocusSearch));
        cx.run_until_parked();
        workspace
            .update(cx, |shell, _, _| {
                assert!(shell.pages.search.is_some());
            })
            .unwrap();
        assert!(secondary.read_with(cx, |_, _| ()).is_ok());
    }
}
