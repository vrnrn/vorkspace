//! Native search using the shared compact page layout.
use crate::{
    controls::page,
    input::{self, Input},
    transcript::TranscriptView,
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use vorkspace_core::store::{Database, with_reader};
use vorkspace_core::{
    search::{self, Hit, Scope, Target},
    store::Session,
};
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, HighlightStyle,
    ListState, MouseButton, MouseMoveEvent, Pixels, Point, Render, Role, StyledText, Subscription,
    Task, Window, div, list, prelude::*, px, relative,
};

const RESULT_ROW_HEIGHT: f32 = 36.;

pub(crate) enum Event {
    Open {
        target: Target,
        query: String,
        pin: bool,
    },
    Close,
}

#[derive(Clone, Copy, Default)]
struct FileSearchFlags {
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
}

#[derive(Clone, Default)]
pub(crate) struct FileFilters {
    flags: FileSearchFlags,
    include: String,
    exclude: String,
}

#[derive(Default)]
pub(crate) struct Sources {
    pub summaries: Vec<Session>,
    pub live: HashMap<i64, vorkui::WeakEntity<TranscriptView>>,
    pub projects: Vec<String>,
    pub recent: Vec<String>,
}
pub(crate) struct SearchView {
    pub(crate) input: Entity<Input>,
    include: Entity<Input>,
    exclude: Entity<Input>,
    file_flags: FileSearchFlags,
    cwd: String,
    store: Database,
    summaries: Arc<Vec<Session>>,
    live: HashMap<i64, vorkui::WeakEntity<TranscriptView>>,
    projects: Arc<Vec<String>>,
    recent: Arc<Vec<String>>,
    files: Arc<Vec<vorkspace_core::files::ProjectFile>>,
    visible: bool,
    listing_pending: bool,
    scope: Scope,
    query: String,
    hits: Vec<Hit>,
    catalog_hits: Vec<Hit>,
    catalog_task: Option<Task<()>>,
    catalog_revision: u64,
    remote: Vec<Hit>,
    local: Vec<Hit>,
    live_task: Option<Task<()>>,
    live_revision: u64,
    content: Vec<Hit>,
    active: usize,
    selected: Option<String>,
    results: ListState,
    pointer: Option<Point<Pixels>>,
    sessions_loading: bool,
    files_loading: bool,
    truncated: (bool, bool),
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    listing_cancel: Arc<AtomicBool>,
    debounce: Option<Task<()>>,
    _changed: Vec<Subscription>,
}
/// The session directory owns live titles. A saved search also covers
/// sessions that have never been opened in this window.
fn reconcile_title<'a>(hit: &mut Hit, known: impl FnOnce(i64) -> Option<&'a Session>) -> bool {
    match hit.target {
        Target::Conversation(id) => return known(id).is_none(),
        Target::Message { session, .. } => {
            if let Some(summary) = known(session) {
                let title =
                    vorkspace_core::session::display_title(&summary.title, &summary.provider);
                if hit.meta != title {
                    hit.meta = title.to_owned();
                }
            }
        }
        _ => {}
    }
    true
}

impl EventEmitter<Event> for SearchView {}
impl Focusable for SearchView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}
impl Drop for SearchView {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.listing_cancel.store(true, Ordering::Release);
    }
}
impl SearchView {
    pub(crate) fn new(
        cwd: String,
        store: Database,
        sources: Sources,
        scope: Scope,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new_entity(|cx| {
            Input::field("Search", "Search everything…", page::secondary_ink(), cx)
        });
        let filter = |label: &'static str, cx: &mut Context<Self>| {
            cx.new_entity(|cx| Input::field(label, label, page::secondary_ink(), cx))
        };
        let include = filter("Files to include", cx);
        let exclude = filter("Files to exclude", cx);
        let changed = vec![
            cx.subscribe(&input, |this, _, _: &input::Changed, cx| {
                let query = this.input.read(cx).content.trim().to_owned();
                if this.query != query {
                    this.query = query;
                    this.restart_query(cx);
                }
            }),
            cx.subscribe(&include, |this, _, _: &input::Changed, cx| {
                if this.scope == Scope::FileContents {
                    this.restart_query(cx);
                }
            }),
            cx.subscribe(&exclude, |this, _, _: &input::Changed, cx| {
                if this.scope == Scope::FileContents {
                    this.restart_query(cx);
                }
            }),
        ];
        let mut this = Self {
            input,
            include,
            exclude,
            file_flags: FileSearchFlags::default(),
            cwd,
            store,
            summaries: Arc::new(sources.summaries),
            live: sources.live,
            projects: Arc::new(sources.projects),
            recent: Arc::new(sources.recent),
            files: Arc::default(),
            visible: true,
            listing_pending: false,
            scope,
            query: String::new(),
            hits: vec![],
            catalog_hits: vec![],
            catalog_task: None,
            catalog_revision: 0,
            remote: vec![],
            local: vec![],
            live_task: None,
            live_revision: 0,
            content: vec![],
            active: 0,
            selected: None,
            results: ListState::uniform(0, px(RESULT_ROW_HEIGHT)),
            pointer: None,
            sessions_loading: false,
            files_loading: false,
            truncated: (false, false),
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            listing_cancel: Arc::new(AtomicBool::new(false)),
            debounce: None,
            _changed: changed,
        };
        this.reload_files(cx);
        this.request_catalog(cx);
        this
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    /// A revealed pane receives one current snapshot from the Shell.
    pub(crate) fn set_active(&mut self, sources: Option<Sources>, cx: &mut Context<Self>) {
        self.visible = sources.is_some();
        if let Some(sources) = sources {
            self.summaries = Arc::new(sources.summaries);
            self.live = sources.live;
            self.projects = Arc::new(sources.projects);
            self.recent = Arc::new(sources.recent);
            self.live_revision += 1;
            self.reload_files(cx);
            self.refresh(cx);
        } else {
            self.listing_cancel.store(true, Ordering::Release);
            self.listing_pending = false;
            self.catalog_task = None;
            self.summaries = Arc::default();
            self.live = HashMap::new();
            self.projects = Arc::default();
            self.recent = Arc::default();
            self.cancel_query();
            if self.selected.is_none() {
                self.selected = self.hits.get(self.active).map(|hit| hit.id.clone());
            }
            self.clear_results();
        }
    }

    fn reload_files(&mut self, cx: &mut Context<Self>) {
        self.listing_cancel.store(true, Ordering::Release);
        if !self.scope.files() {
            self.listing_pending = false;
            return;
        }
        self.listing_cancel = Arc::new(AtomicBool::new(false));
        // A view searches one root for its whole life, so the previous listing
        // stays usable while the refreshed one loads; clearing it would empty
        // recents and file results for the length of a large repository scan.
        self.listing_pending = true;
        let flag = self.listing_cancel.clone();
        let check = flag.clone();
        let root = self.cwd.clone();
        let work = cx
            .background_executor()
            .spawn(async move { vorkspace_core::files::list_project_files(&root, &flag) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if check.load(Ordering::Acquire) {
                    return;
                }
                this.listing_pending = false;
                if let Ok(files) = result {
                    this.files = Arc::new(files);
                    this.request_catalog(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn draft(&self, cx: &App) -> (String, Scope) {
        (self.input.read(cx).content.to_string(), self.scope)
    }
    #[cfg(test)]
    pub(crate) fn hits(&self) -> &[Hit] {
        &self.hits
    }
    pub(crate) fn restore_draft(&mut self, draft: (String, Scope), cx: &mut Context<Self>) {
        let files_changed = self.scope.files() != draft.1.files();
        let query = draft.0.trim().to_owned();
        if self.query != query || self.scope != draft.1 {
            self.selected = None;
        }
        self.scope = draft.1;
        self.query = query;
        self.input
            .update(cx, |input, cx| input.set_text(draft.0, cx));
        if files_changed && self.visible {
            self.reload_files(cx);
        }
        self.refresh(cx);
    }
    pub(crate) fn file_filters(&self, cx: &App) -> FileFilters {
        FileFilters {
            flags: self.file_flags,
            include: self.include.read(cx).content.trim().to_owned(),
            exclude: self.exclude.read(cx).content.trim().to_owned(),
        }
    }
    pub(crate) fn restore_file_filters(&mut self, filters: FileFilters, cx: &mut Context<Self>) {
        self.file_flags = filters.flags;
        self.include
            .update(cx, |input, cx| input.set_text(filters.include, cx));
        self.exclude
            .update(cx, |input, cx| input.set_text(filters.exclude, cx));
    }
    pub(crate) fn select_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.scope == scope {
            return;
        }
        let files_changed = self.scope.files() != scope.files();
        self.scope = scope;
        if files_changed && self.visible {
            self.reload_files(cx);
        }
        self.restart_query(cx);
    }
    pub(crate) fn update_session(
        &mut self,
        summary: Session,
        transcript: Option<vorkui::WeakEntity<TranscriptView>>,
        cx: &mut Context<Self>,
    ) {
        if !self.visible {
            return;
        }
        let id = summary.id;
        let previous = self.summaries.iter().position(|s| s.id == id);
        let changed = previous.is_none_or(|ix| self.summaries[ix] != summary);
        let renamed = changed
            && previous.is_none_or(|ix| {
                let old = &self.summaries[ix];
                old.title != summary.title || old.provider != summary.provider
            });
        if let Some(transcript) = transcript {
            self.live.insert(id, transcript);
        } else {
            self.live.remove(&id);
        }
        if self.scope.sessions() && renamed {
            let known = |session| (id == session).then_some(&summary);
            for hits in [&mut self.remote, &mut self.local, &mut self.catalog_hits] {
                hits.retain_mut(|hit| reconcile_title(hit, known));
            }
        }
        if changed {
            let summaries = Arc::make_mut(&mut self.summaries);
            if let Some(ix) = previous {
                summaries[ix] = summary;
            } else {
                summaries.push(summary);
            }
        }
        if !self.scope.sessions() {
            return;
        }
        self.live_revision += 1;
        if changed {
            self.request_catalog(cx);
        }
        let before = self.local.len();
        if !self.live.contains_key(&id) {
            self.local.retain(
                |hit| !matches!(hit.target, Target::Message { session, .. } if session == id),
            );
        } else {
            self.refresh_live(cx);
        }
        if renamed || self.local.len() != before {
            self.rank(cx);
        }
    }

    pub(crate) fn forget_session(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        Arc::make_mut(&mut self.summaries).retain(|session| session.id != id);
        self.live.remove(&id);
        self.live_revision += 1;
        if self.scope.sessions() {
            // The saved-history query may have opened its SQLite snapshot
            // before deletion. Retire that query as well as the live rows.
            self.refresh(cx);
        }
    }
    // Resolve only for a debounced search. A parked view and an empty query
    // must never pin whole transcripts or force copies during streaming.
    fn live_results(&self, cx: &App) -> Task<Vec<Hit>> {
        let inputs: Vec<_> = self
            .summaries
            .iter()
            .filter_map(|session| {
                let view = self.live.get(&session.id)?.upgrade()?;
                let transcript = view.read(cx);
                // A paged Bot does not have global row indices. Its saved
                // history is searched separately in the database.
                if transcript.storage_origin().is_some() || transcript.source_rows().is_empty() {
                    return None;
                }
                Some((session.clone(), transcript.source_snapshot()))
            })
            .collect();
        let query = self.query.clone();
        let flag = self.cancel.clone();
        cx.background_executor().spawn(async move {
            let mut results = Vec::new();
            let Some(pattern) = search::message_pattern(&query) else {
                return results;
            };
            for (session, rows) in inputs {
                if flag.load(Ordering::Acquire) {
                    break;
                }
                results.extend(search::messages(&session, &rows, &pattern, &flag));
            }
            results
        })
    }
    fn refresh_live(&mut self, cx: &mut Context<Self>) {
        if !self.visible
            || self.query.is_empty()
            || !self.scope.sessions()
            || self.live_task.is_some()
        {
            return;
        }
        let check = self.cancel.clone();
        self.live_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let Ok(Some((work, revision))) = this.update(cx, |this, cx| {
                if check.load(Ordering::Acquire) {
                    return None;
                }
                Some((this.live_results(cx), this.live_revision))
            }) else {
                return;
            };
            let hits = work.await;
            let _ = this.update(cx, |this, cx| {
                if check.load(Ordering::Acquire) {
                    return;
                }
                this.live_task = None;
                if this.live_revision == revision {
                    this.local = hits;
                    this.rank(cx);
                } else {
                    this.refresh_live(cx);
                }
            });
        }));
    }
    fn request_catalog(&mut self, cx: &mut Context<Self>) {
        self.catalog_revision += 1;
        self.start_catalog(cx);
    }

    fn start_catalog(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.scope == Scope::FileContents || self.catalog_task.is_some() {
            return;
        }
        let revision = self.catalog_revision;
        let (query, scope) = (self.query.clone(), self.scope);
        let summaries = self.summaries.clone();
        let files = self.files.clone();
        let projects = self.projects.clone();
        let recent = self.recent.clone();
        let work = cx.background_executor().spawn(async move {
            if query.is_empty() {
                return search::recents(&summaries, &files, &recent, &projects, scope);
            }
            let titles = scope.sessions().then(|| search::titles(&summaries, &query));
            let names = scope
                .files()
                .then(|| search::filenames(&files, &query, &recent));
            let projects = matches!(scope, Scope::All | Scope::Projects)
                .then(|| search::projects(&projects, &query));
            search::grouped(
                titles.iter().chain(&names).chain(&projects).flatten(),
                scope,
            )
        });
        self.catalog_task = Some(cx.spawn(async move |this, cx| {
            let hits = work.await;
            let _ = this.update(cx, |this, cx| {
                this.catalog_task = None;
                if !this.visible {
                    return;
                }
                if revision == this.catalog_revision {
                    this.catalog_hits = hits;
                    this.rank(cx);
                } else {
                    this.start_catalog(cx);
                }
            });
        }));
    }

    fn rank(&mut self, cx: &mut Context<Self>) {
        let hits = search::grouped(
            self.catalog_hits
                .iter()
                .chain(&self.local)
                .chain(&self.remote)
                .chain(&self.content),
            self.scope,
        );
        let selected = self
            .selected
            .as_ref()
            .or_else(|| self.hits.get(self.active).map(|hit| &hit.id))
            .and_then(|id| hits.iter().position(|hit| &hit.id == id));
        let previous = self.active;
        self.hits = hits;
        self.active = selected.unwrap_or(0);
        if self.selected.is_some() && selected.is_some() && previous != self.active {
            self.sync_result_count();
            self.results.scroll_to_reveal_item(self.active);
        }
        self.pointer = None;
        cx.notify();
    }
    fn cancel_query(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.debounce = None;
        self.live_task = None;
    }
    fn clear_results(&mut self) {
        self.hits = Vec::new();
        self.local = Vec::new();
        self.remote = Vec::new();
        self.content = Vec::new();
        self.catalog_hits = Vec::new();
        self.active = 0;
        self.pointer = None;
        self.results
            .reset_with_uniform_height(0, px(RESULT_ROW_HEIGHT));
    }
    fn restart_query(&mut self, cx: &mut Context<Self>) {
        self.selected = None;
        self.refresh(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.cancel_query();
        self.cancel = Arc::new(AtomicBool::new(false));
        self.clear_results();
        self.error = None;
        self.truncated = (false, false);
        self.sessions_loading = !self.query.is_empty() && self.scope.sessions();
        self.files_loading = !self.query.is_empty() && self.has_content_scope();
        self.request_catalog(cx);
        cx.notify();
        if !self.visible || self.query.is_empty() {
            return;
        }
        let check = self.cancel.clone();
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if !check.load(Ordering::Acquire) {
                    this.start(cx);
                }
            });
        }));
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.scope.sessions() {
            let store = self.store.clone();
            let query = self.query.clone();
            let flag = self.cancel.clone();
            let check = flag.clone();
            let live = self.live_results(cx);
            let revision = self.live_revision;
            let work = cx
                .background_executor()
                .spawn(async move { with_reader(&store, |db| db.search_sessions(&query, flag)) });
            cx.spawn(async move |this, cx| {
                let local = live.await;
                let saved = work.await;
                let _ = this.update(cx, |this, cx| {
                    if check.load(Ordering::Acquire) {
                        return;
                    }
                    this.sessions_loading = false;
                    match saved {
                        Ok((mut hits, truncated)) => {
                            let known: HashMap<_, _> =
                                this.summaries.iter().map(|s| (s.id, s)).collect();
                            hits.retain_mut(|hit| {
                                reconcile_title(hit, |id| known.get(&id).copied())
                            });
                            this.remote = hits;
                            this.truncated.0 = truncated;
                        }
                        Err(e) => this.error = Some(e),
                    }
                    if this.live_revision == revision {
                        this.local = local;
                    } else {
                        this.refresh_live(cx);
                    }
                    this.rank(cx);
                });
            })
            .detach();
        }
        if self.has_content_scope() {
            let cwd = self.cwd.clone();
            let options = self.content_options(cx);
            let flag = self.cancel.clone();
            let check = flag.clone();
            let work = cx.background_executor().spawn(async move {
                search::project::search_project(&std::path::PathBuf::from(&cwd), &options, &flag)
                    .map(|r| (search::content(r.matches), r.truncated))
            });
            cx.spawn(async move |this, cx| {
                let result = work.await;
                let _ = this.update(cx, |this, cx| {
                    if check.load(Ordering::Acquire) {
                        return;
                    }
                    this.files_loading = false;
                    match result {
                        Ok((hits, truncated)) => {
                            this.content = hits;
                            this.truncated.1 = truncated;
                        }
                        Err(e) => this.error = Some(e),
                    }
                    this.rank(cx);
                });
            })
            .detach();
        }
    }

    fn has_content_scope(&self) -> bool {
        self.scope.file_contents()
            && (self.scope != Scope::FileContents || (!self.cwd.is_empty() && self.cwd != "~"))
    }

    fn content_options(&self, cx: &App) -> search::project::SearchOptions {
        let filters = if self.scope == Scope::FileContents {
            self.file_filters(cx)
        } else {
            FileFilters::default()
        };
        search::project::SearchOptions {
            query: self.query.clone(),
            case_sensitive: filters.flags.case_sensitive,
            whole_word: filters.flags.whole_word,
            regex: filters.flags.regex,
            include: (!filters.include.is_empty()).then_some(filters.include),
            exclude: (!filters.exclude.is_empty()).then_some(filters.exclude),
        }
    }
    fn sync_result_count(&self) {
        let before = self.results.item_count();
        let after = self.hits.len();
        if before == 0 && after != 0 {
            self.results
                .reset_with_uniform_height(after, px(RESULT_ROW_HEIGHT));
        } else if before != after {
            let shared = before.min(after);
            self.results.splice(shared..before, after - shared);
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.input.read(cx).is_composing() || self.hits.is_empty() {
            return;
        }
        let ix = (self.active as isize + delta).rem_euclid(self.hits.len() as isize) as usize;
        self.select_hit(ix);
        self.pointer = None;
        self.sync_result_count();
        self.results.scroll_to_reveal_item(self.active);
        cx.notify();
    }
    fn select_hit(&mut self, ix: usize) {
        self.active = ix;
        self.selected = Some(self.hits[ix].id.clone());
    }
    fn pick(&mut self, ix: usize, pin: bool, cx: &mut Context<Self>) {
        if self.is_composing(cx) {
            return;
        }
        if ix < self.hits.len() {
            self.select_hit(ix);
            cx.notify();
            cx.emit(Event::Open {
                target: self.hits[ix].target.clone(),
                query: self.query.clone(),
                pin: self.scope != Scope::FileContents || pin,
            });
        }
    }

    fn pick_hit(&mut self, id: &str, pin: bool, cx: &mut Context<Self>) {
        if let Some(ix) = self.hits.iter().position(|hit| hit.id == id) {
            self.pick(ix, pin, cx);
        }
    }

    fn is_composing(&self, cx: &App) -> bool {
        [&self.input, &self.include, &self.exclude]
            .into_iter()
            .any(|input| input.read(cx).is_composing())
    }

    fn filter_focused(&self, window: &Window, cx: &App) -> bool {
        [&self.include, &self.exclude]
            .into_iter()
            .any(|input| input.focus_handle(cx).is_focused(window))
    }

    fn result_row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(hit) = self.hits.get(ix) else {
            return div().into_any_element();
        };
        let content_only = self.scope == Scope::FileContents;
        let id = hit.id.clone();
        let hover_id = id.clone();
        let pin_id = id.clone();
        let mark = match &hit.target {
            Target::Conversation(_) => provider_icon(&hit.provider, 14.).into_any_element(),
            Target::Message { .. } => icon("message-square", 14.)
                .text_color(content(0.55))
                .into_any_element(),
            Target::File { path, .. } => vorkspace_ui::file_icons::file_type_icon(
                &search::project_name(path),
                false,
                false,
                16.,
            ),
            Target::Project(path) => crate::project_mark::project_icon(path, 14.),
        };
        let text = StyledText::new(hit.title.clone()).with_highlights(
            hit.highlights.iter().cloned().map(|range| {
                (
                    range,
                    HighlightStyle {
                        font_weight: None,
                        color: Some(accent_color()),
                        ..Default::default()
                    },
                )
            }),
        );
        page::row(
            ("app-search-row", ix),
            format!("{} {}", hit.title, hit.meta),
            self.active == ix,
        )
        .debug_selector(move || format!("app-search-row-{ix}"))
        .role(Role::ListItem)
        .aria_selected(self.active == ix)
        .h(px(RESULT_ROW_HEIGHT))
        .py_0()
        .w_full()
        .flex_shrink_0()
        .flex()
        .gap_2()
        .items_center()
        .text_size(px(page::LABEL_SIZE))
        .line_height(px(page::LABEL_LINE))
        .child(
            div()
                .size(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(mark),
        )
        .child(div().min_w_0().flex_1().truncate().child(text))
        .child(
            div()
                .min_w_0()
                .max_w(relative(0.45))
                .truncate()
                .text_size(px(page::META_SIZE))
                .text_color(page::secondary_ink())
                .child(hit.meta.clone()),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            if this.pointer.is_some_and(|old| old != event.position)
                && let Some(current) = this.hits.iter().position(|hit| hit.id == hover_id)
                && this.active != current
            {
                this.select_hit(current);
                cx.notify();
            }
            this.pointer = Some(event.position);
        }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(content_only && self.active == ix, |d| {
            d.child(
                page::icon_action("pin-search-match", "Open pinned file", true)
                    .child(icon("pin", page::ICON_SIZE))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_hit(&pin_id, true, cx);
                        cx.stop_propagation();
                    })),
            )
        })
        .on_click(cx.listener(move |this, event: &vorkui::ClickEvent, _, cx| {
            this.pick_hit(
                &id,
                event.click_count() >= 2 || event.modifiers().platform,
                cx,
            );
        }))
        .into_any_element()
    }

    fn file_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let toggle = |id: &'static str, label: &'static str, glyph: &'static str, enabled: bool| {
            page::icon_action(id, label, true)
                .debug_selector(move || id.into())
                .aria_selected(enabled)
                .when(enabled, |d| d.bg(content(0.12)).text_color(content(1.)))
                .child(icon(glyph, page::ICON_SIZE))
        };
        let field = |id: &'static str, input: &Entity<Input>| {
            page::field_frame()
                .id(id)
                .debug_selector(move || id.into())
                .flex_1()
                .child(input.clone())
        };
        let include = field("search-file-include", &self.include);
        let exclude = field("search-file-exclude", &self.exclude);
        div()
            .id("search-file-controls")
            .debug_selector(|| "search-file-controls".into())
            .flex_shrink_0()
            .child(
                page::toolbar()
                    .child(
                        page::meta()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(self.cwd.clone()),
                    )
                    .child(
                        toggle(
                            "search-match-case",
                            "Match case",
                            "case-sensitive",
                            self.file_flags.case_sensitive,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.file_flags.case_sensitive = !this.file_flags.case_sensitive;
                            this.restart_query(cx);
                        })),
                    )
                    .child(
                        toggle(
                            "search-whole-word",
                            "Match whole word",
                            "whole-word",
                            self.file_flags.whole_word,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.file_flags.whole_word = !this.file_flags.whole_word;
                            this.restart_query(cx);
                        })),
                    )
                    .child(
                        toggle(
                            "search-regex",
                            "Use regular expression",
                            "regex",
                            self.file_flags.regex,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.file_flags.regex = !this.file_flags.regex;
                            this.restart_query(cx);
                        })),
                    ),
            )
            .child(page::toolbar().child(include).child(exclude))
    }
}
fn empty_state() -> AnyElement {
    page::empty(
        icon("search", 24.),
        "Search your workspace",
        "Find files, conversations, messages, and folders.",
    )
    .flex_1()
    .min_h_0()
    .into_any_element()
}
impl Render for SearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content_only = self.scope == Scope::FileContents;
        self.sync_result_count();
        let loading = self.sessions_loading
            || self.files_loading
            || (!content_only && self.catalog_task.is_some())
            || (self.listing_pending && self.scope.files() && !self.query.is_empty());
        div()
            .id("app-search")
            .key_context("Workspace")
            .debug_selector(|| "app-search".into())
            .aria_label("Search")
            .size_full()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .capture_action(cx.listener(|this, _: &input::Down, window, cx| {
                if this.filter_focused(window, cx) {
                    cx.propagate();
                } else {
                    this.step(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Up, window, cx| {
                if this.filter_focused(window, cx) {
                    cx.propagate();
                } else {
                    this.step(-1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &input::Submit, window, cx| {
                if this.filter_focused(window, cx) {
                    cx.propagate();
                } else {
                    this.pick(this.active, false, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(
                cx.listener(|this, _: &vorkspace_ui::actions::DismissMenu, _, cx| {
                    if !this.is_composing(cx) {
                        cx.emit(Event::Close);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                page::toolbar()
                    .id("app-search-header")
                    .debug_selector(|| "app-search-header".into())
                    .child(
                        page::search_frame(&self.input.focus_handle(cx))
                            .flex_1()
                            .child(icon("search", page::ICON_SIZE))
                            .child(div().flex_1().min_w_0().child(self.input.clone())),
                    )
                    .when(loading, |d| {
                        d.child(crate::panel_kit::spinner("app-search-loading", 14.))
                    }),
            )
            .child(
                page::toolbar()
                    .id("app-search-scopes")
                    .debug_selector(|| "app-search-scopes".into())
                    .role(Role::TabList)
                    .aria_label("Search scopes")
                    .children(
                        Scope::ALL
                            .into_iter()
                            .enumerate()
                            .map(|(ix, (scope, label))| {
                                page::tab(("app-search-scope", ix), label, self.scope == scope)
                                    .debug_selector(move || format!("app-search-scope-{ix}"))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_scope(scope, cx);
                                        window.focus(&this.input.focus_handle(cx), cx);
                                    }))
                            }),
                    ),
            )
            .when(content_only && self.has_content_scope(), |d| {
                d.child(self.file_controls(cx))
            })
            .child(if content_only && !self.has_content_scope() {
                page::empty(icon("search", 24.), "No folder selected", "").into_any_element()
            } else if content_only && self.query.is_empty() {
                page::empty(icon("search", 24.), "Search within files", "").into_any_element()
            } else if self.query.is_empty() && self.hits.is_empty() {
                empty_state()
            } else {
                div()
                    .id("app-search-results")
                    .role(Role::ListBox)
                    .aria_label("Search results")
                    .flex_1()
                    .min_h_0()
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .when(self.query.is_empty(), |d| {
                        d.child(
                            div()
                                .px_2p5()
                                .pt_1()
                                .pb_1p5()
                                .text_size(px(page::META_SIZE))
                                .font_weight(vorkui::FontWeight::MEDIUM)
                                .text_color(page::secondary_ink())
                                .child("Recent"),
                        )
                    })
                    .when(self.truncated.0 || self.truncated.1, |d| {
                        d.child(
                            div()
                                .px_2p5()
                                .py_1()
                                .text_size(px(page::META_SIZE))
                                .text_color(page::secondary_ink())
                                .child("Results limited to the first matches"),
                        )
                    })
                    .when(!self.hits.is_empty(), |d| {
                        d.child(
                            list(
                                self.results.clone(),
                                cx.processor(|this, ix, _, cx| this.result_row(ix, cx)),
                            )
                            .flex_1()
                            .min_h_0()
                            .w_full(),
                        )
                    })
                    .when(self.hits.is_empty() && !loading, |d| {
                        d.child(
                            div()
                                .p(px(12.))
                                .text_size(px(12.))
                                .line_height(px(page::META_LINE))
                                .text_color(page::secondary_ink())
                                .child(self.error.clone().unwrap_or_else(|| "No results".into())),
                        )
                    })
                    .into_any_element()
            })
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod screenshots;
