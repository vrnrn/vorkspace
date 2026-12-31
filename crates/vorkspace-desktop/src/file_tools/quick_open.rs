//! Cmd+P's project-file search and `>` command palette.
use crate::input;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use vorkspace_core::{composer, files::ProjectFile};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    Context, Entity, EventEmitter, FocusHandle, Focusable, Role, Subscription, Task, Window, div,
    prelude::*, px,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    New,
    Home,
    Tasks,
    Sessions,
    NextWaiting,
    Project,
    Model,
    Settings,
    Sidebar,
    Panel,
    SessionsPanel,
    Restart,
    Plan,
}
const COMMANDS: &[(Command, &str, &str)] = &[
    (Command::New, "New session", "⌘N"),
    (Command::Home, "Home · Needs you", "⇧⌘H"),
    (Command::NextWaiting, "Next waiting session", "⌘J"),
    (Command::Tasks, "Tasks and epics", ""),
    (Command::Sessions, "All sessions", ""),
    (Command::Project, "Manage folders", "⌘O"),
    (Command::Model, "Switch model", "⌘."),
    (Command::Settings, "Open settings", "⌘,"),
    (Command::Sidebar, "Toggle sidebar", "⌘B"),
    (Command::Panel, "Toggle Explorer", "⌘⇧B"),
    (Command::SessionsPanel, "Toggle sessions panel", "⌥⌘B"),
    (Command::Restart, "Restart vorkspace", "⌥⌘R"),
    (Command::Plan, "Toggle Plan mode", ""),
];
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Picked {
    File(String),
    Command(Command),
    Dismiss,
}
#[derive(Clone)]
struct Row {
    label: String,
    detail: String,
    item: Picked,
}
pub(crate) struct QuickOpen {
    pub(crate) search: Entity<input::Input>,
    files: Arc<[ProjectFile]>,
    rows: Vec<Row>,
    active: Option<usize>,
    scroll: vorkui::ScrollHandle,
    loading: bool,
    ranking: Option<Task<()>>,
    rank_revision: u64,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    _changed: Subscription,
}
impl EventEmitter<Picked> for QuickOpen {}
impl Focusable for QuickOpen {
    fn focus_handle(&self, cx: &vorkui::App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}
impl Drop for QuickOpen {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
/// The last listing of the most recently opened roots. Quick Open is built
/// fresh on every open; without this each open showed nothing until a full
/// rescan of the project finished. A cached listing is shown at once and
/// replaced when the rescan lands, so new and deleted files still appear.
const CACHED_ROOTS: usize = 4;
const CACHED_BYTES: usize = 8 * 1024 * 1024;
static LISTINGS: std::sync::Mutex<ListingCache> = std::sync::Mutex::new(ListingCache(Vec::new()));

struct CachedListing {
    root: String,
    files: Arc<[ProjectFile]>,
    bytes: usize,
}

impl CachedListing {
    fn new(root: String, files: Vec<ProjectFile>) -> Self {
        let bytes = root.capacity()
            + files.len() * std::mem::size_of::<ProjectFile>()
            + files
                .iter()
                .map(|file| file.name.capacity() + file.path.capacity() + file.relative.capacity())
                .sum::<usize>();
        Self {
            root,
            files: files.into(),
            bytes,
        }
    }
}

struct ListingCache(Vec<CachedListing>);
impl ListingCache {
    fn get(&mut self, root: &str) -> Option<Arc<[ProjectFile]>> {
        let index = self.0.iter().position(|listing| listing.root == root)?;
        self.0[..=index].rotate_right(1);
        Some(self.0[0].files.clone())
    }

    fn remember(&mut self, listing: CachedListing) {
        self.0.retain(|old| old.root != listing.root);
        // Keep oversized listings in the open picker only. They should not
        // displace the other projects' warm results.
        if listing.bytes > CACHED_BYTES {
            return;
        }
        self.0.insert(0, listing);
        self.0.truncate(CACHED_ROOTS);
        while self.0.iter().map(|listing| listing.bytes).sum::<usize>() > CACHED_BYTES {
            let _ = self.0.pop();
        }
    }
}

impl QuickOpen {
    pub(crate) fn new(cwd: String, palette: bool, cx: &mut Context<Self>) -> Self {
        let cached = LISTINGS
            .lock()
            .ok()
            .and_then(|mut listings| listings.get(&cwd));
        let root = cwd.clone();
        let search = cx.new_entity(|cx| {
            input::Input::field(
                "Go to file or run a command",
                "Search files by name…",
                content(0.35),
                cx,
            )
        });
        if palette {
            search.update(cx, |input, cx| input.set_text(">".into(), cx));
        }
        let changed = cx.subscribe(&search, |this, _, _: &input::Changed, cx| {
            this.rank(false, cx);
            cx.notify();
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let work = cx.background_executor().spawn(async move {
            vorkspace_core::files::list_project_files(&cwd, &flag).map(|files| {
                let listing = CachedListing::new(root, files);
                let files = listing.files.clone();
                // A dropped picker can interrupt the walk, leaving a
                // partial result that must not become the next warm hit.
                if !flag.load(Ordering::Relaxed)
                    && let Ok(mut listings) = LISTINGS.lock()
                {
                    listings.remember(listing);
                }
                files
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                match result {
                    Ok(files) => this.files = files,
                    Err(e) => this.error = Some(e),
                };
                this.rank(true, cx);
                cx.notify();
            });
        })
        .detach();
        let loading = cached.is_none();
        let mut this = Self {
            search,
            files: cached.unwrap_or_default(),
            rows: Vec::new(),
            active: None,
            scroll: vorkui::ScrollHandle::new(),
            loading,
            ranking: None,
            rank_revision: 0,
            error: None,
            cancel,
            _changed: changed,
        };
        this.rank(false, cx);
        this
    }
    fn rank(&mut self, preserve_selection: bool, cx: &mut Context<Self>) {
        self.rank_revision += 1;
        if !preserve_selection {
            self.rows.clear();
            self.active = None;
        }
        let input = self.search.read(cx).content.clone();
        let query = input.trim();
        if let Some(query) = query.strip_prefix('>') {
            let mut commands: Vec<_> = COMMANDS
                .iter()
                .filter_map(|(command, label, hint)| {
                    composer::score(query.trim(), label).map(|score| {
                        (
                            score,
                            Row {
                                label: (*label).into(),
                                detail: (*hint).into(),
                                item: Picked::Command(*command),
                            },
                        )
                    })
                })
                .collect();
            commands.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            self.publish_rows(commands.into_iter().map(|(_, row)| row).collect());
        } else if self.files.len() <= INLINE_FILE_COUNT {
            self.publish_rows(file_rows(&self.files, query));
        } else {
            self.start_ranking(cx);
        }
    }

    fn start_ranking(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).content.trim().to_owned();
        if self.ranking.is_some() || self.files.len() <= INLINE_FILE_COUNT || query.starts_with('>')
        {
            return;
        }
        let revision = self.rank_revision;
        let files = self.files.clone();
        let work = cx
            .background_executor()
            .spawn(async move { file_rows(&files, &query) });
        self.ranking = Some(cx.spawn(async move |this, cx| {
            let rows = work.await;
            let _ = this.update(cx, |this, cx| {
                this.ranking = None;
                if revision == this.rank_revision {
                    this.publish_rows(rows);
                } else {
                    this.start_ranking(cx);
                }
                cx.notify();
            });
        }));
    }

    fn publish_rows(&mut self, rows: Vec<Row>) {
        let selected = self
            .active
            .and_then(|ix| self.rows.get(ix))
            .map(|row| &row.item);
        self.active = match selected {
            Some(item) => rows.iter().position(|row| &row.item == item),
            None => (!rows.is_empty()).then_some(0),
        };
        self.rows = rows;
        if let Some(active) = self.active {
            self.scroll.scroll_to_item(active);
        }
    }
    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            let len = self.rows.len();
            let active = self.active.map_or_else(
                || if delta < 0 { len - 1 } else { 0 },
                |ix| (ix as isize + delta).rem_euclid(len as isize) as usize,
            );
            self.active = Some(active);
            self.scroll.scroll_to_item(active);
            cx.notify();
        }
    }
    fn pick(&self, item: &Picked, cx: &mut Context<Self>) {
        if !self.search.read(cx).is_composing() && self.rows.iter().any(|row| &row.item == item) {
            cx.emit(item.clone());
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if let Some(row) = self.active.and_then(|ix| self.rows.get(ix)) {
            self.pick(&row.item, cx);
        } else if !self.search.read(cx).is_composing() {
            // A rescan removed the selected file. Let the user see the new
            // selection before another keypress can open it.
            self.step(1, cx);
        }
    }
}

// Preserve immediate opening for small cached lists while bounding UI-thread
// work independently of the project index size.
const INLINE_FILE_COUNT: usize = 256;

fn file_rows(files: &[ProjectFile], query: &str) -> Vec<Row> {
    composer::rank_files(files, query, 80)
        .into_iter()
        .map(|file| Row {
            label: file.name.clone(),
            detail: file.relative.clone(),
            item: Picked::File(file.path.clone()),
        })
        .collect()
}

impl Render for QuickOpen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).content.trim().to_owned();
        // Point at the other mode, not the one already open. Backspace only
        // returns to files while the prefix is all there is to delete.
        let mode_hint = if !query.starts_with('>') {
            Some((">", "commands"))
        } else if query == ">" {
            Some(("⌫", "files"))
        } else {
            None
        };
        let enter = if self.active.is_none() && !self.rows.is_empty() {
            "select"
        } else {
            "open"
        };
        let mut hints = vec![("↑↓", "navigate"), ("↵", enter), ("esc", "close")];
        hints.extend(mode_hint);
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let item = row.item.clone();
                let command = matches!(item, Picked::Command(_));
                div()
                    .id(("quick-open-row", ix))
                    .role(Role::ListItem)
                    .aria_label(if command {
                        format!("{} {}", row.label, row.detail)
                    } else {
                        row.detail.to_string()
                    })
                    .px_3()
                    // One line: a command's name and its keys as chips, a
                    // file's name and the folder it sits in.
                    .py(px(7.))
                    .rounded(px(radius::CONTROL))
                    .flex()
                    .gap_2p5()
                    .items_center()
                    .bg(if self.active == Some(ix) {
                        content(0.1)
                    } else {
                        content(0.)
                    })
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.07)))
                    .when(!command, |d| {
                        d.child(vorkspace_ui::file_icons::file_type_icon(
                            &row.label, false, false, 16.,
                        ))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .text_size(px(13.))
                            .text_color(content(if self.active == Some(ix) { 1. } else { 0.85 }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .max_w_full()
                                    .truncate()
                                    .child(row.label.clone()),
                            )
                            .when(!command, |d| {
                                let folder = std::path::Path::new(&row.detail)
                                    .parent()
                                    .map(|p| p.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                d.when(!folder.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .min_w_0()
                                            .text_size(px(12.))
                                            .text_color(content(0.4))
                                            .truncate()
                                            .child(folder),
                                    )
                                })
                            }),
                    )
                    .when(command && !row.detail.is_empty(), |d| {
                        d.child(vorkspace_ui::fluid::kbd(row.detail.clone()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(&item, cx)))
                    .into_any_element()
            })
            .collect();
        div()
            .id("quick-open")
            .role(Role::Dialog)
            .aria_label("Go to file or run a command")
            .w_full()
            .flex()
            .flex_col()
            .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                this.step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                this.step(1, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|this, event: &vorkui::KeyDownEvent, _, cx| {
                if event.is_held
                    && event.keystroke.key == "enter"
                    && event.keystroke.modifiers.none()
                    && !this.search.read(cx).is_composing()
                {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Submit, _, cx| {
                this.submit(cx);
                cx.stop_propagation();
            }))
            .on_action(
                cx.listener(|_, _: &vorkspace_ui::actions::DismissMenu, _, cx| {
                    cx.emit(Picked::Dismiss);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(content(0.08))
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(icon("search", 16.).text_color(content(0.5)))
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(
                div()
                    .id("quick-open-results")
                    .role(Role::ListBox)
                    .aria_label("Results")
                    .p_1p5()
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows)
                    .when(self.rows.is_empty(), |d| {
                        d.child(
                            div()
                                .px_3()
                                .py_6()
                                .text_size(px(13.))
                                .text_color(content(0.45))
                                .child(if self.loading {
                                    "Loading files…".to_owned()
                                } else if self.ranking.is_some() && !query.starts_with('>') {
                                    "Searching files…".to_owned()
                                } else {
                                    self.error.clone().unwrap_or_else(|| "No results".into())
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .px_4()
                    .py_2()
                    .border_t_1()
                    .border_color(content(0.07))
                    .child(vorkspace_ui::fluid::key_hints(&hints)),
            )
    }
}

#[cfg(test)]
mod listing_tests {
    use super::*;

    #[test]
    fn listing_budget_keeps_recent_roots_and_skips_an_oversized_refresh() {
        let listing = |root: &str, path_capacity| {
            CachedListing::new(
                root.into(),
                vec![ProjectFile {
                    name: "file.rs".into(),
                    path: String::with_capacity(path_capacity),
                    relative: "file.rs".into(),
                }],
            )
        };
        let mut cache = ListingCache(Vec::new());
        cache.remember(listing("first", CACHED_BYTES / 3));
        cache.remember(listing("second", CACHED_BYTES / 3));
        assert_eq!(cache.get("first").unwrap()[0].name, "file.rs");

        cache.remember(listing("third", CACHED_BYTES / 3));
        assert!(cache.get("second").is_none());
        assert!(cache.get("first").is_some());
        assert!(cache.get("third").is_some());

        cache.remember(listing("third", CACHED_BYTES));
        assert!(cache.get("third").is_none());
        assert!(cache.get("first").is_some());
    }

    #[test]
    fn enter_selects_a_replacement_for_a_removed_cached_file_before_opening() {
        let cx = &mut vorkui::TestAppContext::new();
        let project = tempfile::tempdir().unwrap();
        let old = project.path().join("old.rs");
        let new = project.path().join("new.rs");
        std::fs::write(&old, "").unwrap();
        let cwd = project.path().to_string_lossy().into_owned();
        let _warm = cx.update(|cx| cx.new_entity(|cx| QuickOpen::new(cwd.clone(), false, cx)));
        cx.run_until_parked();
        std::fs::remove_file(&old).unwrap();
        std::fs::write(&new, "").unwrap();
        let picker = cx.update(|cx| cx.new_entity(|cx| QuickOpen::new(cwd, false, cx)));
        assert_eq!(
            picker.read_with(cx, |picker, _| picker.rows[0].label.clone()),
            "old.rs"
        );
        cx.run_until_parked();

        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let observed = opened.clone();
        let _events = cx.update(|cx| {
            cx.subscribe(&picker, move |_, event: &Picked, _| {
                observed.borrow_mut().push(event.clone());
            })
        });
        picker.update(cx, |picker, cx| {
            assert!(picker.active.is_none());
            picker.submit(cx);
            assert_eq!(picker.active, Some(0));
        });
        assert!(opened.borrow().is_empty());
        picker.update(cx, |picker, cx| picker.submit(cx));
        assert!(opened.borrow().as_slice() == [Picked::File(new.to_string_lossy().into_owned())]);
    }

    #[test]
    fn a_superseded_large_project_query_cannot_publish_its_file_rows() {
        let cx = &mut vorkui::TestAppContext::new();
        let directory = tempfile::tempdir().unwrap();
        let cwd = directory.path().to_string_lossy().into_owned();
        for index in 0..=INLINE_FILE_COUNT {
            std::fs::write(directory.path().join(format!("item-{index}.rs")), "").unwrap();
        }
        for file in ["old-choice.rs", "new-choice.rs"] {
            std::fs::write(directory.path().join(file), "").unwrap();
        }
        let picker = cx.update(|cx| cx.new_entity(|cx| QuickOpen::new(cwd, false, cx)));
        cx.run_until_parked();
        picker.update(cx, |picker, cx| {
            picker
                .search
                .update(cx, |field, cx| field.set_text("old-choice".into(), cx));
        });
        picker.update(cx, |picker, cx| {
            assert!(picker.ranking.is_some());
            picker
                .search
                .update(cx, |field, cx| field.set_text("new-choice".into(), cx));
        });
        cx.run_until_parked();
        picker.read_with(cx, |picker, _| {
            assert_eq!(picker.rows.len(), 1);
            assert_eq!(picker.rows[0].label, "new-choice.rs");
            assert_eq!(picker.active, Some(0));
        });
    }

    #[test]
    fn reopening_shows_the_last_listing_at_once_and_refreshes_it() {
        let cx = &mut vorkui::TestAppContext::new();
        let temporary = tempfile::tempdir().unwrap();
        let dir = temporary.path();
        std::fs::write(dir.join("later.rs"), "").unwrap();
        let cwd = dir.to_string_lossy().into_owned();
        cx.update(input::bind);
        let first = cx.update(|cx| cx.new_entity(|cx| QuickOpen::new(cwd.clone(), false, cx)));
        cx.run_until_parked();
        assert_eq!(first.read_with(cx, |q, _| q.files.len()), 1);
        std::fs::write(dir.join("earlier.rs"), "").unwrap();
        let second = cx.update(|cx| cx.new_entity(|cx| QuickOpen::new(cwd.clone(), false, cx)));
        // Before the rescan runs, the previous listing is already there.
        second.read_with(cx, |q, _| {
            assert_eq!(q.files.len(), 1);
            assert!(!q.loading);
            assert!(!q.rows.is_empty());
        });
        cx.run_until_parked();
        second.read_with(cx, |q, _| {
            assert_eq!(q.files.len(), 2);
            assert_eq!(q.active, Some(1));
            assert_eq!(q.rows[q.active.unwrap()].label, "later.rs");
        });
    }
}
