//! Read-only project tree and project-file search.
use crate::{
    file_tools::project_search::{ProjectSearch, SearchEvent},
    panel_kit::*,
    popover::{Anchor, Menu, MenuAction, MenuEvent, MenuItem, menu_popover},
};
use std::time::Instant;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use vorkspace_core::files::{self, DirEntry};
use vorkspace_ui::radius;
use vorkspace_ui::{file_icons::file_type_icon, theme::*};
use vorkui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyBinding, KeyDownEvent, ListAlignment, ListState, MouseButton, MouseDownEvent,
    Point, Role, SharedString, StyleRefinement, Subscription, Window, actions, div, list,
    prelude::*, px,
};

const MOD: &str = "⌘";
const SHIFT: &str = "⇧";
const REVEAL_LABEL: &str = "Reveal in Finder";
const ROW: f32 = 30.;
const ENTRY_FONT_SIZE: f32 = 13.;

/// A reference to an existing file, distinct from files copied into the tree.
#[derive(Clone)]
pub(crate) struct DraggedFile(pub PathBuf);

impl Render for DraggedFile {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .0
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1p5()
            .rounded(px(radius::CONTROL))
            .border_1()
            .border_color(stroke())
            .bg(pane_fill())
            .text_size(px(12.))
            .text_color(content(1.))
            .child(file_type_icon(&name, false, false, 16.))
            .child(div().max_w(px(240.)).truncate().child(name))
    }
}

actions!(
    explorer,
    [
        Down,
        Up,
        PageDown,
        PageUp,
        First,
        Last,
        Expand,
        Collapse,
        Activate,
        OpenSelected,
        CopyPath,
    ]
);

pub(crate) fn bind(cx: &mut App) {
    let c = Some("Explorer");
    cx.bind_keys([
        KeyBinding::new("down", Down, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("pagedown", PageDown, c),
        KeyBinding::new("pageup", PageUp, c),
        KeyBinding::new("home", First, c),
        KeyBinding::new("end", Last, c),
        KeyBinding::new("right", Expand, c),
        KeyBinding::new("left", Collapse, c),
        KeyBinding::new("enter", Activate, c),
        KeyBinding::new("cmd-down", OpenSelected, c),
        KeyBinding::new("cmd-shift-c", CopyPath, c),
    ]);
}

#[derive(Clone)]
enum Line {
    Note {
        depth: usize,
        text: String,
    },
    Entry {
        entry: DirEntry,
        depth: usize,
        open: bool,
    },
}
struct OpenMenu {
    anchor: Point<vorkui::Pixels>,
    menu: Entity<Menu>,
    _events: Subscription,
}
#[derive(Default, Clone)]
struct Saved {
    expanded: HashSet<String>,
    selected: Option<String>,
}

pub(crate) const WIDTH_MIN: f32 = 220.;
pub(crate) const WIDTH_MAX: f32 = 640.;
pub(crate) const WIDTH_DEFAULT: f32 = 288.;

mod readers;
use readers::Reader;

pub(crate) struct Explorer {
    cwd: String,
    enabled: bool,
    show_excluded: bool,
    expanded: HashSet<String>,
    selected: Option<String>,
    saved: HashMap<String, Saved>,
    dirs: HashMap<String, Result<Vec<DirEntry>, String>>,
    readers: HashMap<String, Reader>,
    active: bool,
    menu: Option<OpenMenu>,
    search: Option<Entity<ProjectSearch>>,
    search_events: Option<Subscription>,
    lines: Vec<Line>,
    list: ListState,
    focus: FocusHandle,
    keyboard: bool,
    typeahead: (String, Option<Instant>),
}

fn parent_of(path: &str) -> String {
    files::parent_path(path)
}
fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) struct OpenFile(pub String);
impl EventEmitter<OpenFile> for Explorer {}
/// The outcome of an external file action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileActionError(pub Option<String>);
impl EventEmitter<FileActionError> for Explorer {}
pub(crate) struct OpenSearchMatch {
    pub cwd: String,
    pub matched: vorkspace_core::search::project::SearchMatch,
    pub pin: bool,
}
impl EventEmitter<OpenSearchMatch> for Explorer {}

impl Explorer {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            cwd: String::new(),
            enabled: false,
            show_excluded: false,
            expanded: HashSet::new(),
            selected: None,
            saved: HashMap::new(),
            dirs: HashMap::new(),
            readers: HashMap::new(),
            active: false,
            menu: None,
            search: None,
            search_events: None,
            lines: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            focus: cx.focus_handle(),
            keyboard: false,
            typeahead: (String::new(), None),
        }
    }
    pub(crate) fn show(
        &mut self,
        project: &str,
        enabled: bool,
        active: bool,
        show_excluded: bool,
        cx: &mut Context<Self>,
    ) {
        let changed = project != self.cwd;
        if enabled == self.enabled
            && active == self.active
            && show_excluded == self.show_excluded
            && !changed
        {
            return;
        }
        if !enabled || active != self.active || changed {
            self.readers.clear();
        }
        self.active = active;
        self.enabled = enabled;
        self.show_excluded = show_excluded;
        if changed {
            self.set_project(project.to_owned(), cx);
        }
        if let Some(search) = &self.search {
            search.update(cx, |search, cx| search.set_active(enabled, cx));
        }
        if enabled {
            self.rebuild(cx);
        }
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(search) = &self.search {
            search.update(cx, |search, cx| search.focus(window, cx));
            return;
        }
        let search = cx.new_entity(|cx| ProjectSearch::new(self.cwd.clone(), self.enabled, cx));
        self.search_events = Some(cx.subscribe_in(
            &search,
            window,
            |this, _, event: &SearchEvent, window, cx| match event {
                SearchEvent::Close => {
                    this.close_search(window, cx);
                }
                SearchEvent::Open { cwd, matched, pin } => cx.emit(OpenSearchMatch {
                    cwd: cwd.clone(),
                    matched: matched.clone(),
                    pin: *pin,
                }),
            },
        ));
        search.update(cx, |search, cx| search.focus(window, cx));
        self.readers.clear();
        self.search = Some(search);
        cx.notify();
    }
    /// Escape also reaches this from the editor after opening a search result.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        if search.read(cx).is_composing(cx) {
            return true;
        }
        self.search = None;
        self.search_events = None;
        window.focus(&self.focus, cx);
        self.rebuild(cx);
        true
    }
    fn set_project(&mut self, root: String, cx: &mut Context<Self>) {
        if !self.cwd.is_empty() {
            self.saved.insert(
                self.cwd.clone(),
                Saved {
                    expanded: std::mem::take(&mut self.expanded),
                    selected: self.selected.take(),
                },
            );
        }
        self.cwd = root.clone();
        if let Some(search) = &self.search {
            search.update(cx, |search, cx| search.set_root(root.clone(), cx));
        }
        let saved = self.saved.remove(&root).unwrap_or_else(|| Saved {
            expanded: HashSet::from([root.clone()]),
            selected: None,
        });
        self.expanded = saved.expanded;
        self.selected = saved.selected;
        self.menu = None;
        cx.emit(FileActionError(None));
        self.list.scroll_to(vorkui::ListOffset::default());
        self.dirs.clear();
    }
    fn available(&self) -> bool {
        !self.cwd.is_empty() && self.cwd != "~"
    }
    fn is_dir_at(&self, path: &str) -> bool {
        if path == self.cwd {
            return true;
        }
        match self.dirs.get(&parent_of(path)) {
            Some(Ok(entries)) => entries
                .iter()
                .find(|e| e.path == path)
                .map(|e| e.is_dir)
                .unwrap_or_else(|| self.dirs.contains_key(path)),
            _ => self.dirs.contains_key(path),
        }
    }
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let mut lines = Vec::new();
        if self.available() && self.expanded.contains(&self.cwd) {
            self.push_children(&self.cwd, 0, &mut lines);
        }
        let old = self.lines.len();
        self.lines = lines;
        self.sync_readers(cx);
        self.list.splice(0..old, self.lines.len());
        cx.notify();
    }
    fn push_children(&self, parent: &str, depth: usize, rows: &mut Vec<Line>) {
        let entries = match self.dirs.get(parent) {
            Some(Ok(entries)) => entries,
            listing => {
                let text = listing
                    .map(|result| result.as_ref().unwrap_err().clone())
                    .unwrap_or_else(|| "…".into());
                rows.push(Line::Note { depth, text });
                return;
            }
        };
        for entry in entries
            .iter()
            .filter(|entry| self.show_excluded || !entry.ignored)
        {
            let open = entry.is_dir && self.expanded.contains(&entry.path);
            rows.push(Line::Entry {
                entry: entry.clone(),
                depth,
                open,
            });
            if open {
                self.push_children(&entry.path, depth + 1, rows);
            }
        }
    }

    fn select(&mut self, path: String, cx: &mut Context<Self>) {
        self.selected = Some(path);
        cx.notify();
    }
    fn toggle(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
        self.rebuild(cx);
    }
    fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.expanded = HashSet::from([self.cwd.clone()]);
        self.rebuild(cx);
    }

    fn open_menu(
        &mut self,
        path: String,
        at: Point<vorkui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected = Some(path.clone());
        let items = vec![
            MenuAction::new("open-default", "Open in Default App").into(),
            MenuAction::new("reveal", REVEAL_LABEL).into(),
            MenuItem::Separator,
            MenuAction::new("copy-path", "Copy Path")
                .shortcut(format!("{MOD}{SHIFT}C"))
                .into(),
            MenuAction::new("copy-relative-path", "Copy Relative Path").into(),
        ];
        self.menu = None;
        let menu = cx.new_entity(|cx| Menu::new("File actions", items, window, cx));
        let events = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, _, cx| {
            if this.menu.take().is_some()
                && let MenuEvent::Picked(id, _) = event
            {
                this.run_action(id, &path, cx);
            }
            cx.notify();
        });
        self.menu = Some(OpenMenu {
            anchor: at,
            menu,
            _events: events,
        });
        cx.notify();
    }
    fn run_action(&self, action: &str, path: &str, cx: &mut Context<Self>) {
        match action {
            "copy-path" => cx.write_to_clipboard(ClipboardItem::new_string(path.to_owned())),
            "copy-relative-path" => cx.write_to_clipboard(ClipboardItem::new_string(
                files::display_path(path, Some(&self.cwd)),
            )),
            "reveal" | "open-default" => {
                let reveal = action == "reveal";
                let path = PathBuf::from(path);
                let project = self.cwd.clone();
                let work = cx.background_executor().spawn(async move {
                    if reveal {
                        files::reveal_path(&path)
                    } else {
                        files::open_path_with_default_app(&path)
                    }
                });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |this, cx| {
                        if this.cwd == project {
                            cx.emit(FileActionError(result.err()));
                        }
                    });
                })
                .detach();
            }
            _ => {}
        }
    }

    /// The rows keyboard navigation walks: the root, then each entry shown.
    fn nav_rows(&self) -> Vec<(String, bool)> {
        let mut rows = vec![(self.cwd.clone(), true)];
        rows.extend(self.lines.iter().filter_map(|l| match l {
            Line::Entry { entry, .. } => Some((entry.path.clone(), entry.is_dir)),
            _ => None,
        }));
        rows
    }
    fn focus_row(&mut self, path: String, cx: &mut Context<Self>) {
        self.keyboard = true;
        if let Some(ix) = self
            .lines
            .iter()
            .position(|l| matches!(l, Line::Entry { entry, .. } if entry.path == path))
        {
            self.list.scroll_to_reveal_item(ix);
        }
        self.select(path, cx);
    }
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = self.nav_rows();
        let current = self.selected.clone().unwrap_or_else(|| self.cwd.clone());
        let ix = rows.iter().position(|(p, _)| *p == current);
        let next = match ix {
            None if delta > 0 => 0,
            None => rows.len() - 1,
            Some(ix) => (ix as isize + delta).clamp(0, rows.len() as isize - 1) as usize,
        };
        if let Some((path, _)) = rows.get(next).cloned() {
            self.focus_row(path, cx);
        }
    }
    fn page(&self) -> isize {
        let height = self.list.viewport_bounds().size.height.as_f32();
        ((height / ROW).floor() as isize - 1).max(1)
    }
    fn current(&self) -> (String, bool) {
        let path = self.selected.clone().unwrap_or_else(|| self.cwd.clone());
        let is_dir = self.is_dir_at(&path);
        (path, is_dir)
    }
    fn activate(&mut self, cx: &mut Context<Self>) {
        let (path, is_dir) = self.current();
        if is_dir {
            self.toggle(&path, cx);
        } else {
            cx.emit(OpenFile(path));
        }
    }
    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let m = &keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        if keystroke.key == "space" {
            self.activate(cx);
            cx.stop_propagation();
            return;
        }
        // Type a name prefix to jump to the next matching row; repeating one
        // letter cycles through its matches.
        let Some(ch) = keystroke
            .key_char
            .as_ref()
            .filter(|c| c.chars().count() == 1)
        else {
            return;
        };
        let now = Instant::now();
        let fresh = self
            .typeahead
            .1
            .is_none_or(|at| now.duration_since(at).as_millis() > 700);
        if fresh {
            self.typeahead.0 = ch.clone();
        } else {
            self.typeahead.0.push_str(ch);
        }
        self.typeahead.1 = Some(now);
        let lower = self.typeahead.0.to_lowercase();
        let first = lower.chars().next().unwrap_or_default();
        let cycling = lower.chars().all(|c| c == first);
        let needle = if cycling { first.to_string() } else { lower };
        let rows = self.nav_rows();
        let current = self.selected.clone().unwrap_or_else(|| self.cwd.clone());
        let ix = rows.iter().position(|(p, _)| *p == current);
        let start = if cycling {
            ix.map_or(0, |i| i + 1)
        } else {
            ix.unwrap_or(0)
        };
        let ordered = rows[start.min(rows.len())..]
            .iter()
            .chain(&rows[..start.min(rows.len())]);
        if let Some((path, _)) = ordered
            .filter(|(p, _)| *p != self.cwd)
            .find(|(p, _)| basename(p).to_lowercase().starts_with(&needle))
            .cloned()
        {
            self.focus_row(path, cx);
        }
        cx.stop_propagation();
    }

    fn header_icon(id: &'static str, label: SharedString, path: &'static str) -> vorkui::Div {
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .group(id)
            // A square button: a quarter-width strip read as a tab.
            .size(px(24.))
            .flex_shrink_0()
            .self_center()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::CONTROL))
            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
            .child(
                icon(path, 14.)
                    .text_color(content(0.5))
                    .group_hover(id, |s| s.text_color(content(1.))),
            )
    }

    fn line(&self, ix: usize, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let pad = |depth: usize| px(28. + depth as f32 * 12.);
        match self.lines[ix].clone() {
            Line::Note { depth, text } => div()
                .pl(pad(depth))
                .pr_2()
                .truncate()
                .text_size(px(12.))
                .text_color(content(0.5))
                .child(text)
                .into_any_element(),
            Line::Entry { entry, depth, open } => {
                let selected = self.selected.as_deref() == Some(entry.path.as_str());
                let path = entry.path.clone();
                let menu_path = entry.path.clone();
                let is_dir = entry.is_dir;
                div()
                    .id(("explorer-row", ix))
                    .role(Role::TreeItem)
                    .aria_label(SharedString::from(entry.path.clone()))
                    .when(is_dir, |d| d.aria_expanded(open))
                    .aria_selected(selected)
                    .h(px(ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl(px(8. + depth as f32 * 12.))
                    .pr_2()
                    .text_size(px(ENTRY_FONT_SIZE))
                    .line_height(px(ENTRY_FONT_SIZE))
                    .text_color(content(1.))
                    .when(selected, |d| d.bg(selection()))
                    .when(!selected, |d| {
                        d.hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
                    })
                    .when(selected && focused && self.keyboard, |d| {
                        d.border_1().border_color(accent_color().opacity(0.4))
                    })
                    .when(!is_dir, |d| {
                        d.on_drag(DraggedFile(PathBuf::from(&entry.path)), |file, _, _, cx| {
                            cx.new_entity(|_| file.clone())
                        })
                    })
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.keyboard = false;
                        window.focus(&this.focus, cx);
                        this.select(path.clone(), cx);
                        if is_dir {
                            this.toggle(&path, cx);
                        } else {
                            cx.emit(OpenFile(path.clone()));
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_menu(menu_path.clone(), event.position, window, cx);
                        }),
                    )
                    .child(
                        div()
                            .size_4()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_dir, |d| {
                                d.child(
                                    icon(
                                        if open {
                                            "chevron-down"
                                        } else {
                                            "chevron-right"
                                        },
                                        14.,
                                    )
                                    .text_color(content(0.5)),
                                )
                            }),
                    )
                    .child(file_type_icon(&entry.name, is_dir, open, 16.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .line_height(px(ENTRY_FONT_SIZE * 1.4))
                            .when(entry.ignored, |d| d.italic().text_color(content(0.5)))
                            .child(entry.name.clone()),
                    )
                    .into_any_element()
            }
        }
    }
}

impl Focusable for Explorer {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search
            .as_ref()
            .map_or_else(|| self.focus.clone(), |search| search.focus_handle(cx))
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(search) = &self.search {
            return search
                .clone()
                .cached(StyleRefinement::default().size_full().min_h_0())
                .into_any_element();
        }
        if !self.available() {
            return div()
                .px_3()
                .py_2()
                .text_size(px(12.))
                .text_color(content(0.5))
                .child("No project folder")
                .into_any_element();
        }
        let root_open = self.expanded.contains(&self.cwd);
        let name: SharedString = basename(&self.cwd).into();
        let root_selected = self.selected.as_deref() == Some(self.cwd.as_str());
        let focused = self.focus.contains_focused(window, cx);
        let entity = cx.entity();
        let cwd = self.cwd.clone();
        let menu = self
            .menu
            .as_ref()
            .map(|open| menu_popover(&open.menu, Anchor::Point(open.anchor), cx).gap(0.));
        div()
            .id("explorer")
            .role(Role::TabPanel)
            .aria_label("Explorer")
            .key_context("Explorer")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::on_key))
            .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
            .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| {
                let n = this.page();
                this.step(n, cx)
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| {
                let n = this.page();
                this.step(-n, cx)
            }))
            .on_action(cx.listener(|this, _: &First, _, cx| this.step(-isize::MAX / 2, cx)))
            .on_action(cx.listener(|this, _: &Last, _, cx| this.step(isize::MAX / 2, cx)))
            .on_action(cx.listener(|this, _: &Expand, _, cx| {
                let (path, is_dir) = this.current();
                if !is_dir {
                    return;
                }
                if !this.expanded.contains(&path) {
                    this.toggle(&path, cx);
                } else {
                    let rows = this.nav_rows();
                    if let Some(ix) = rows.iter().position(|(p, _)| *p == path)
                        && let Some((next, _)) = rows.get(ix + 1).cloned()
                        && parent_of(&next) == path
                    {
                        this.focus_row(next, cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| {
                let (path, is_dir) = this.current();
                if is_dir && this.expanded.contains(&path) {
                    this.toggle(&path, cx);
                } else if path != this.cwd {
                    this.focus_row(parent_of(&path), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Activate, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &OpenSelected, _, cx| this.activate(cx)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| {
                let (path, _) = this.current();
                cx.write_to_clipboard(ClipboardItem::new_string(path));
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(this.cwd.clone(), event.position, window, cx);
                }),
            )
            .child(
                pane_header("explorer-header", "Explorer")
                    .justify_end()
                    .gap_1()
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        Self::header_icon(
                            "explorer-collapse",
                            "Collapse All".into(),
                            "fold-vertical",
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.collapse_all(cx))),
                    )
                    .child(
                        Self::header_icon(
                            "explorer-search",
                            format!("Search in files ({MOD}Shift+F)").into(),
                            "search",
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx))),
                    ),
            )
            .child(
                div()
                    .h(px(32.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("explorer-root")
                            .role(Role::TreeItem)
                            .aria_label(SharedString::from(cwd.clone()))
                            .aria_expanded(root_open)
                            .h_full()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl_2()
                            .when(root_selected, |d| d.bg(selection()))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.focus, cx);
                                let cwd = this.cwd.clone();
                                this.select(cwd.clone(), cx);
                                this.toggle(&cwd, cx);
                            }))
                            .child(
                                div()
                                    .size_4()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        icon(
                                            if root_open {
                                                "chevron-down"
                                            } else {
                                                "chevron-right"
                                            },
                                            14.,
                                        )
                                        .text_color(content(0.5)),
                                    ),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.5))
                                    .child(name),
                            ),
                    ),
            )
            .child(
                div()
                    .id("explorer-tree")
                    .role(Role::Tree)
                    .flex_1()
                    .min_h_0()
                    .when(root_open, |d| {
                        d.child(
                            list(self.list.clone(), move |ix, _, cx| {
                                entity.update(cx, |this, cx| this.line(ix, focused, cx))
                            })
                            .size_full(),
                        )
                    }),
            )
            .children(menu)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use vorkui::TestAppContext;

    #[test]
    fn the_visible_tree_follows_a_missing_project_root_when_it_reappears() {
        let cx = &mut TestAppContext::new();
        let location = tempfile::tempdir().unwrap();
        let folder = location.path().join("project");
        let root = folder.to_string_lossy().into_owned();
        let explorer = cx.update(|cx| {
            cx.new_entity(|cx| {
                let mut explorer = Explorer::new(cx);
                explorer.show(&root, true, true, false, cx);
                explorer
            })
        });
        cx.run_until_parked();
        assert!(explorer.read_with(cx, |explorer, _| explorer.dirs[&root].is_err()));

        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("restored.txt"), "").unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        let marker = location.path().join(".event");
        loop {
            cx.advance_clock(Duration::from_millis(80));
            cx.run_until_parked();
            if explorer.read_with(cx, |explorer, _| {
                explorer.dirs[&root]
                    .as_ref()
                    .is_ok_and(|entries| entries.iter().any(|entry| entry.name == "restored.txt"))
            }) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the missing root did not reappear"
            );
            // Dispatch registration is asynchronous. Change the watched parent
            // again until its native event is received.
            std::fs::write(&marker, "").unwrap();
            std::fs::remove_file(&marker).unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn only_reachable_expansions_have_readers_while_the_tree_is_open() {
        let cx = &mut TestAppContext::new();
        let project = tempfile::tempdir().unwrap();
        let child = project.path().join("nested");
        let grandchild = child.join("assets");
        std::fs::create_dir_all(&grandchild).unwrap();
        let root = project.path().to_string_lossy().into_owned();
        let child = child.to_string_lossy().into_owned();
        let grandchild = grandchild.to_string_lossy().into_owned();
        let explorer = cx.update(|cx| {
            cx.new_entity(|cx| {
                let mut explorer = Explorer::new(cx);
                explorer.show(&root, true, true, false, cx);
                explorer
            })
        });
        cx.run_until_parked();
        explorer.update(cx, |explorer, cx| {
            assert_eq!(explorer.readers.len(), 1);
            explorer.toggle(&child, cx);
        });
        cx.run_until_parked();
        explorer.update(cx, |explorer, cx| {
            assert_eq!(explorer.readers.len(), 2);
            explorer.toggle(&grandchild, cx);
            assert_eq!(explorer.readers.len(), 3);
            explorer.toggle(&child, cx);
            assert_eq!(explorer.readers.len(), 1);
            explorer.toggle(&child, cx);
            explorer.show(&root, false, true, false, cx);
            assert!(explorer.readers.is_empty());
        });
        cx.run_until_parked();
        explorer.update(cx, |explorer, cx| {
            assert!(explorer.readers.is_empty());
            explorer.show(&root, true, true, false, cx);
        });
        cx.run_until_parked();
        explorer.update(cx, |explorer, cx| {
            assert_eq!(explorer.readers.len(), 3);
            explorer.show(&root, true, false, false, cx);
            assert!(explorer.readers.is_empty());
        });
    }
}
