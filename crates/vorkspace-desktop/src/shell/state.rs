//! Screen state owned by Shell. Member order preserves resource release order.
use super::*;

pub(super) struct SidebarState {
    pub(super) slide: Option<PaneSlide>,
    pub(super) fraction: f32,
    pub(super) content_width: f32,
    pub(super) groups: HashMap<String, Arc<session_groups::FolderIndex>>,
    pub(super) renaming: Option<session_groups::Renaming>,
    pub(super) group_writes: Option<vorkui::Task<()>>,
    pub(super) selected_sessions: HashSet<i64>,
    pub(super) selection_anchor: Option<i64>,
    pub(super) context_selection: bool,
    pub(super) target: Option<session_groups::RenameTarget>,
    pub(super) hovered_session: Option<i64>,
    pub(super) filter_anchor: AnchorSlot,
    pub(super) query: String,
    /// Each project's working grid in the rail, by project path.
    pub(super) project_anchor: AnchorSlot,
    pub(super) resize: Option<(Pixels, f32)>,
    pub(super) skip_session_click: bool,
}

#[derive(Default)]
pub(super) struct AppPages {
    pub(super) home: home::Home,
    pub(super) analytics: analytics::Analytics,
    pub(super) board: board::WorkPages,
    pub(super) bot_document_tabs: HashMap<i64, Entity<crate::bots::BotDocumentPane>>,
    pub(super) bot_pane_views: HashMap<i64, Entity<app_panes::BotPaneView>>,
    pub(super) settings: Option<Entity<crate::settings::SettingsView>>,
    pub(super) settings_events: Option<Subscription>,
    /// Covers Home while it is open.
    pub(super) setup: Option<Entity<crate::setup::SetupView>>,
    pub(super) setup_events: Option<Subscription>,
    /// The face closing over Chief's chat as setup ends.
    pub(super) arrival: Option<crate::setup::Arrival>,
    pub(super) search: Option<search::Open>,
    pub(super) parked_search: Option<search::Open>,
    pub(super) saved_search: Option<(String, vorkspace_core::search::Scope)>,
    pub(super) saved_file_filters: crate::search::FileFilters,
}

pub(crate) struct WindowState {
    /// useTrafficLightsVisible: fullscreen hides the native buttons, so the
    /// title bar takes their room back.
    pub(super) fullscreen: bool,
    pub(super) observed: bool,
    pub(super) shortcuts: Option<shortcuts::Shortcuts>,
    pub(super) active: bool,
    pub(super) visible: bool,
    pub(super) blur: Option<u32>,
    /// Chief's off-white is under the window buttons.
    pub(super) light: bool,
    pub(super) native_window: Option<vorkui::WindowHandle<Shell>>,
    /// The sidebar collapsed itself to make room; it returns with the room.
    pub(super) viewport_width: f32,
    pub(super) viewport_height: f32,
    pub(crate) render_passes: usize,
}

pub(super) struct ProjectRailState {
    pub(super) time_refresh: Option<(u64, vorkui::Task<()>)>,
    pub(super) drag: Option<(Pixels, f32)>,
    pub(super) list: vorkui::ListState,
    pub(super) list_ids: std::rc::Rc<Vec<i64>>,
    /// The rail's title search field is showing.
    pub(super) search_open: bool,
}

pub(super) struct TabStripState {
    pub(super) hover: Option<i64>,
    pub(super) file_focus: HashMap<i64, i64>,
    pub(super) pending_project_blanks: HashMap<String, u64>,
    pub(super) new_tab_task: Option<vorkui::Task<()>>,
    pub(super) drag: Option<TabDrag>,
    pub(super) skip_tab_click: bool,
    pub(super) scroll: ScrollHandle,
    pub(super) switcher_anchor: AnchorSlot,
}

pub(super) struct FilePanes {
    pub(super) mounted: HashMap<i64, Entity<crate::file_tools::file_pane::FilePane>>,
    /// A file pane sliding in or out: its session and pane.
    pub(super) slide: Option<(
        i64,
        PaneSlide,
        Entity<crate::file_tools::file_pane::FilePane>,
    )>,
    pub(super) focused: bool,
    pub(super) drag: bool,
}

pub(super) struct PaneState {
    pub(super) preparing_panes: bool,
    pub(super) split_bounds: HashMap<i64, AnchorSlot>,
    pub(super) bounds: AnchorSlot,
    pub(super) viewport: AnchorSlot,
    pub(super) scroll: ScrollHandle,
    pub(super) scroll_focus: Option<(i64, i64, u32, u32)>,
    pub(super) drag: Option<PaneDrag>,
    pub(super) sash: Option<SashDrag>,
    pub(super) motion: Option<PaneMotion>,
}
