//! Compact interaction state survives an inactive transcript cache eviction.
use super::*;

const PAGE_TURNS: usize = 10;

pub(super) struct StorageHistory {
    store: Arc<dyn vorkspace_core::store::HistorySource>,
    session: i64,
    origin: usize,
    cursor: Option<vorkspace_core::store::IndexedHistoryCursor>,
    turns: HashMap<usize, vorkspace_core::agent::TurnInfo>,
    search: Option<(usize, String)>,
    error: Option<String>,
}

/// Keep source row indices intact for persistence, tools and live patches.
/// Only the displayed window needs Markdown and presentation objects.
pub struct PreparedHistory {
    rows: Vec<Row>,
    parsers: HashMap<usize, MarkdownParser>,
    start: usize,
}
impl PreparedHistory {
    /// Run on the history loader, before handing its result to the UI.
    pub fn new(rows: Vec<Row>) -> Self {
        Self::for_restore(rows, None)
    }

    pub fn for_restore(rows: Vec<Row>, anchor: Option<usize>) -> Self {
        let before = anchor.map_or(rows.len(), |row| row.saturating_add(1));
        let start = page_start(&rows, before);
        let parsers = prepare_parsers(&rows[start..], start);
        Self {
            rows,
            parsers,
            start,
        }
    }
}

pub(super) fn page_start(rows: &[Row], before: usize) -> usize {
    rows[..before.min(rows.len())]
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, row)| row.first && row.is_prompt())
        .nth(PAGE_TURNS - 1)
        .map_or(0, |(at, _)| at)
}

fn prepare_parsers(rows: &[Row], offset: usize) -> HashMap<usize, MarkdownParser> {
    let mut parsers = HashMap::new();
    let mut at = 0;
    for message in rows.chunk_by(|_, row| !row.first) {
        if matches!(message[0].role.as_str(), "assistant" | "reasoning") {
            let mut parser = MarkdownParser::new();
            parser.set_text(&vorkspace_core::transcript::message_text(message));
            parsers.insert(offset + at, parser);
        }
        at += message.len();
    }
    parsers
}

/// What the reader opened or folded, by source row. Rows are numbered from the
/// start of the loaded window, or of the whole conversation while suspended.
struct RowState {
    live_start: usize,
    expanded: HashSet<usize>,
    tool_details: HashSet<usize>,
    tool_outputs: HashSet<usize>,
    expanded_prompts: HashSet<usize>,
    clamped_prompts: HashSet<usize>,
    work_folds: HashMap<usize, bool>,
    fold_targets: HashMap<usize, Option<usize>>,
    elapsed: HashMap<usize, std::time::Duration>,
    search_match: Option<SearchMatch>,
}

impl RowState {
    /// State for rows that fall before the new start is dropped with them.
    fn shifted(self, by: isize) -> Self {
        let set = |values: HashSet<usize>| -> HashSet<usize> {
            values
                .into_iter()
                .filter_map(|at| at.checked_add_signed(by))
                .collect()
        };
        fn map<T>(values: HashMap<usize, T>, by: isize) -> HashMap<usize, T> {
            values
                .into_iter()
                .filter_map(|(at, value)| Some((at.checked_add_signed(by)?, value)))
                .collect()
        }
        Self {
            live_start: self.live_start.saturating_add_signed(by),
            expanded: set(self.expanded),
            tool_details: set(self.tool_details),
            tool_outputs: set(self.tool_outputs),
            expanded_prompts: set(self.expanded_prompts),
            clamped_prompts: set(self.clamped_prompts),
            work_folds: map(self.work_folds, by),
            fold_targets: map(self.fold_targets, by)
                .into_iter()
                .map(|(at, target)| (at, target.and_then(|at| at.checked_add_signed(by))))
                .collect(),
            elapsed: map(self.elapsed, by),
            search_match: self.search_match.and_then(|mut hit| {
                hit.start = hit.start.checked_add_signed(by)?;
                Some(hit)
            }),
        }
    }
}

pub(super) struct HistoryPosition {
    key: Option<(usize, usize)>,
    offset: ListOffset,
    following: bool,
}
impl TranscriptView {
    pub fn install_storage_history(
        &mut self,
        page: vorkspace_core::store::IndexedHistoryPage,
        prepared: PreparedHistory,
        store: Arc<dyn vorkspace_core::store::HistorySource>,
        session: i64,
        cx: &mut Context<Self>,
    ) {
        self.replace_prepared_history(prepared, cx);
        self.attach_storage(page, store, session, cx);
    }

    /// Bring a newer recent page into the window without moving the reader or
    /// dropping the older pages they opened. False when the page doesn't
    /// continue what is loaded, so the caller installs it as new.
    pub fn refresh_storage_history(
        &mut self,
        page: &mut vorkspace_core::store::IndexedHistoryPage,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.storage_history.as_mut() else {
            return false;
        };
        let Some(at) = page.global_start.checked_sub(state.origin) else {
            return false;
        };
        let loaded = self.source.get(at..).unwrap_or_default();
        let same = loaded
            .iter()
            .zip(&page.rows)
            .take_while(|(old, new)| old == new)
            .count();
        // Turns only add to the end. Anything else rewrote the conversation.
        if same == 0 || page.rows.len() < loaded.len() {
            return false;
        }
        state.turns.retain(|&turn, _| turn < page.global_start);
        state.turns.extend(std::mem::take(&mut page.turns));
        let origin = state.origin;
        self.turns = state
            .turns
            .iter()
            .filter_map(|(&turn, info)| Some((turn.checked_sub(origin)?, info.clone())))
            .collect();
        // Start at a whole message, which may have grown.
        let first = page.rows[..same].iter().rposition(|row| row.first);
        let first = first.unwrap_or(0);
        if same < page.rows.len() {
            self.patch(at + first, page.rows.split_off(first), cx);
        } else {
            self.rebuild(at, cx);
        }
        true
    }

    /// Bring back the recent page of a view that was suspended at its tail.
    pub fn restore_storage_history(
        &mut self,
        page: vorkspace_core::store::IndexedHistoryPage,
        prepared: PreparedHistory,
        store: Arc<dyn vorkspace_core::store::HistorySource>,
        session: i64,
        cx: &mut Context<Self>,
    ) {
        let state = self.take_row_state();
        self.restore_prepared_history(prepared, cx);
        self.put_row_state(state.shifted(-(page.global_start as isize)));
        self.attach_storage(page, store, session, cx);
        self.list.follow_tail();
    }

    fn attach_storage(
        &mut self,
        page: vorkspace_core::store::IndexedHistoryPage,
        store: Arc<dyn vorkspace_core::store::HistorySource>,
        session: i64,
        cx: &mut Context<Self>,
    ) {
        let origin = page.global_start;
        let turns = page.turns;
        self.turns = turns
            .iter()
            .filter_map(|(&at, info)| at.checked_sub(origin).map(|at| (at, info.clone())))
            .collect();
        self.storage_history = Some(StorageHistory {
            store,
            session,
            origin,
            cursor: page.before,
            turns,
            search: None,
            error: None,
        });
        self.rebuild(0, cx);
    }

    fn take_row_state(&mut self) -> RowState {
        RowState {
            live_start: self.live_start,
            expanded: std::mem::take(&mut self.expanded),
            tool_details: std::mem::take(&mut self.tool_details),
            tool_outputs: std::mem::take(&mut self.tool_outputs),
            expanded_prompts: std::mem::take(&mut self.expanded_prompts),
            clamped_prompts: std::mem::take(&mut self.clamped_prompts),
            work_folds: std::mem::take(&mut self.work_folds),
            fold_targets: std::mem::take(&mut self.fold_targets),
            elapsed: std::mem::take(&mut self.elapsed),
            search_match: self.search_match.take(),
        }
    }

    fn put_row_state(&mut self, state: RowState) {
        self.live_start = state.live_start;
        self.expanded = state.expanded;
        self.tool_details = state.tool_details;
        self.tool_outputs = state.tool_outputs;
        self.expanded_prompts = state.expanded_prompts;
        self.clamped_prompts = state.clamped_prompts;
        self.work_folds = state.work_folds;
        self.fold_targets = state.fold_targets;
        self.elapsed = state.elapsed;
        self.search_match = state.search_match;
    }

    pub fn storage_origin(&self) -> Option<usize> {
        self.storage_history.as_ref().map(|state| state.origin)
    }

    pub fn storage_cursor(&self) -> Option<&vorkspace_core::store::IndexedHistoryCursor> {
        self.storage_history.as_ref()?.cursor.as_ref()
    }

    pub fn take_storage_search(&mut self) -> Option<(usize, String)> {
        self.storage_history
            .as_mut()
            .and_then(|state| state.search.take())
    }

    pub(super) fn storage_has_older(&self) -> bool {
        self.storage_history
            .as_ref()
            .is_some_and(|state| state.cursor.is_some())
    }

    pub fn reveal_storage_search(&mut self, row: usize, query: &str, cx: &mut Context<Self>) {
        let Some(state) = self.storage_history.as_mut() else {
            return;
        };
        if let Some(local) = row.checked_sub(state.origin) {
            if local < self.source.len() {
                self.reveal_search(local, query, cx);
            } else {
                state.search = Some((row, query.to_owned()));
                cx.emit(StorageHistoryStale);
            }
        } else if state.cursor.is_some() {
            state.search = Some((row, query.to_owned()));
            self.load_older_history(cx);
        }
    }

    pub fn complete_storage_history(
        &mut self,
        mut history: PreparedHistory,
        cx: &mut Context<Self>,
    ) {
        let origin = self.storage_history.take().map_or(0, |state| state.origin);
        history.start = history.start.min(origin);
        let offset = self.list.logical_scroll_top();
        let position = HistoryPosition {
            key: self
                .rows
                .get(offset.item_ix)
                .map(|row| (row.key.0.saturating_add(origin), row.key.1)),
            offset,
            following: self.list.is_following_tail(),
        };
        self.replace_rebased_history(history, origin, cx);
        self.restore_reading_position(position);
    }

    pub(super) fn replace_rebased_history(
        &mut self,
        history: PreparedHistory,
        shift: usize,
        cx: &mut Context<Self>,
    ) {
        let selection = std::mem::take(&mut self.selection);
        selection.shift_source(shift);
        let state = self.take_row_state().shifted(shift as isize);
        let turn_id = self.active_provider_turn_id.take();
        self.replace_prepared_history(history, cx);
        self.active_provider_turn_id = turn_id;
        self.selection = selection;
        self.put_row_state(state);
        self.target_action = None;
        self.rebuild(0, cx);
    }

    pub fn install_prepared_history(&mut self, history: PreparedHistory, cx: &mut Context<Self>) {
        if history.rows.len() < self.source.len() {
            let offset = self.list.logical_scroll_top();
            let position = HistoryPosition {
                key: self.rows.get(offset.item_ix).map(|row| row.key),
                offset,
                following: self.list.is_following_tail(),
            };
            let common = self
                .source
                .iter()
                .zip(&history.rows)
                .take_while(|(before, after)| before == after)
                .count();
            // A continuation belongs to its entire message: truncating one
            // chunk invalidates selections within that message as well.
            let stable = if self.source.get(common).is_some_and(|row| !row.first) {
                self.source[..common]
                    .iter()
                    .rposition(|row| row.first)
                    .unwrap_or(0)
            } else {
                common
            };
            self.install_shorter_history(history, stable, position, cx);
            return;
        }
        self.prepared_parsers = history.parsers;
        if history.rows.is_empty() {
            self.rebuild(0, cx);
        } else {
            self.patch_with_page(0, history.rows.into_iter(), Some(history.start), cx);
        }
    }

    fn install_shorter_history(
        &mut self,
        mut history: PreparedHistory,
        stable: usize,
        position: HistoryPosition,
        cx: &mut Context<Self>,
    ) {
        // Preserve an explicitly opened older page. Its existing parsers
        // can follow the replacement without reparsing that page on the
        // interactive thread or collapsing it back to the recent tail.
        history.start = history.start.min(self.history_start);
        for message in &mut self.messages {
            if (history.start..history.rows.len()).contains(&message.start) {
                history.parsers.entry(message.start).or_insert_with(|| {
                    std::mem::replace(&mut message.parser, MarkdownParser::new())
                });
            }
        }
        let selection = std::mem::take(&mut self.selection);
        self.replace_prepared_history(history, cx);
        selection.retain_source_prefix(stable);
        self.selection = selection;
        self.restore_reading_position(position);
    }

    pub(super) fn older_history_row(&self, cx: &mut Context<Self>) -> vorkui::AnyElement {
        div()
            .id("older-history")
            .debug_selector(|| "older-history".into())
            .role(Role::Button)
            .map(vorkspace_ui::theme::tab_reachable)
            .aria_label("Load earlier messages")
            .w_full()
            .py_3()
            .flex()
            .justify_center()
            .text_size(px(12.))
            .text_color(content(0.5))
            .cursor_pointer()
            .hover(|s| s.text_color(content(0.8)))
            .child(if self.history_loading {
                "Loading earlier messages…"
            } else if self
                .storage_history
                .as_ref()
                .is_some_and(|state| state.error.is_some())
            {
                "Could not load earlier messages. Click to retry."
            } else {
                "Load earlier messages"
            })
            .on_click(cx.listener(|this, _, _, cx| this.load_older_history(cx)))
            .into_any_element()
    }

    pub(super) fn load_older_history(&mut self, cx: &mut Context<Self>) {
        if self.storage_history.is_some() {
            self.load_older_storage(cx);
            return;
        }
        if self.history_start == 0 || self.history_loading {
            return;
        }
        self.history_loading = true;
        self.list.pause_following_tail();
        let previous = self.history_start;
        let before = self
            .pending_search
            .as_ref()
            .map_or(previous, |(row, _)| row.saturating_add(1).min(previous));
        let start = page_start(&self.source, before);
        // Snapshot only this page. A render/scroll callback must never copy
        // the long-lived conversation or parse its Markdown synchronously.
        let rows = self.source[start..previous].to_vec();
        let epoch = self.source_revision;
        let work = cx
            .background_executor()
            .spawn(async move { prepare_parsers(&rows, start) });
        cx.spawn(async move |this, cx| {
            let parsers = work.await;
            let _ = this.update(cx, |this, cx| {
                if epoch != this.source_revision || this.history_start != previous {
                    return;
                }
                this.history_loading = false;
                this.history_start = start;
                this.prepared_parsers.extend(parsers);
                this.rebuild(start, cx);
                if let Some((row, query)) = this.pending_search.take() {
                    this.reveal_search(row, &query, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn load_older_storage(&mut self, cx: &mut Context<Self>) {
        if self.history_loading {
            return;
        }
        let Some(state) = self.storage_history.as_mut() else {
            return;
        };
        let Some(cursor) = state.cursor.clone() else {
            return;
        };
        state.error = None;
        let origin = state.origin;
        let store = state.store.clone();
        let session = state.session;
        let epoch = self.source_revision;
        self.history_loading = true;
        self.list.pause_following_tail();
        let work = cx.background_executor().spawn(async move {
            let page = store.history_page(session, Some(&cursor), PAGE_TURNS)?;
            let parsers = prepare_parsers(&page.rows, 0);
            Ok::<_, String>((page, parsers))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.source_revision != epoch || this.storage_origin() != Some(origin) {
                    return;
                }
                this.history_loading = false;
                let (page, mut parsers) = match result {
                    Ok(page) => page,
                    Err(error) => {
                        let stale =
                            error.contains("changed") || error.contains("no longer available");
                        if let Some(state) = this.storage_history.as_mut() {
                            state.error = Some(error);
                        }
                        if stale {
                            cx.emit(StorageHistoryStale);
                        }
                        cx.notify();
                        return;
                    }
                };
                if page.global_start.checked_add(page.rows.len()) != Some(origin) {
                    if let Some(state) = this.storage_history.as_mut() {
                        state.error = Some("History changed; reload before retrying".into());
                    }
                    cx.emit(StorageHistoryStale);
                    cx.notify();
                    return;
                }
                let added = page.rows.len();
                let offset = this.list.logical_scroll_top();
                let position = HistoryPosition {
                    key: this
                        .rows
                        .get(offset.item_ix)
                        .map(|row| (row.key.0.saturating_add(added), row.key.1)),
                    offset,
                    following: false,
                };
                let mut state = this.storage_history.take().unwrap();
                state.origin = page.global_start;
                state.cursor = page.before;
                state.turns.extend(
                    this.turns
                        .iter()
                        .map(|(&at, turn)| (origin + at, turn.clone())),
                );
                state.turns.extend(page.turns);
                let mut rows = page.rows;
                rows.extend(Arc::unwrap_or_clone(std::mem::take(&mut this.source)));
                for message in &mut this.messages {
                    parsers
                        .entry(message.start.saturating_add(added))
                        .or_insert_with(|| {
                            std::mem::replace(&mut message.parser, MarkdownParser::new())
                        });
                }
                this.replace_rebased_history(
                    PreparedHistory {
                        rows,
                        parsers,
                        start: 0,
                    },
                    added,
                    cx,
                );
                this.turns = state
                    .turns
                    .iter()
                    .filter_map(|(&at, info)| {
                        at.checked_sub(state.origin).map(|at| (at, info.clone()))
                    })
                    .collect();
                let search = state.search.take();
                this.storage_history = Some(state);
                this.rebuild(0, cx);
                this.restore_reading_position(position);
                if let Some((row, query)) = search {
                    this.reveal_storage_search(row, &query, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn install_rows(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.install_prepared_history(PreparedHistory::new(rows), cx);
    }

    fn replace_prepared_history(&mut self, history: PreparedHistory, cx: &mut Context<Self>) {
        let len = history.rows.len();
        self.selection.clear();
        self.history_position = None;
        self.history_loading = false;
        self.history_requested = false;
        self.pending_search = None;
        self.prepared_parsers.clear();
        self.bot_groups.get_mut().clear();
        self.active_provider_turn_id = None;
        self.search_match = None;
        self.turns.retain(|&start, _| start < len);
        self.elapsed.retain(|&start, _| start < len);
        self.expanded.retain(|&start| start < len);
        self.attachment_images.clear();
        self.visuals.clear();
        self.motions.clear();
        self.entrances.clear();
        self.hover_rows.clear();
        self.hovered_turn = None;
        self.hovered_prompt = None;
        self.hovered_prompt_actions = None;
        self.reflow = Default::default();
        self.follow = Default::default();
        self.reset_source_cache();
        self.restore_prepared_history(history, cx);
    }
    /// A conservative payload estimate, including the source, parsed markdown
    /// and presentation copies. The inactive cache also has a session count cap.
    pub fn history_weight(&self) -> usize {
        self.source_bytes
            .saturating_mul(4)
            .saturating_add(
                self.source
                    .capacity()
                    .saturating_mul(std::mem::size_of::<Row>()),
            )
            .saturating_add(self.highlights.bytes)
            // Charge each retained interpreter's cap to the inactive cache.
            .saturating_add(
                self.visuals
                    .len()
                    .saturating_mul(vorkspace_core::visual::MEMORY_LIMIT_BYTES),
            )
    }
    /// Preserve the reading anchor when an inactive tab evicts its parsed rows.
    pub fn suspended_anchor(&self) -> Option<usize> {
        let position = self.history_position.as_ref().filter(|p| !p.following)?;
        Some(position.key?.0)
    }

    pub fn can_suspend_history(&self) -> bool {
        !self.visible
            && !self.streaming
            && self.history_position.is_none()
            && self.target_action.is_none()
    }

    pub fn suspend_history(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_suspend_history() {
            return false;
        }
        let offset = self.list.logical_scroll_top();
        self.selection.clear();
        // Another window, or the whole conversation, can replace this one.
        let origin = self.storage_history.take().map_or(0, |state| state.origin);
        self.history_position = Some(HistoryPosition {
            key: self
                .rows
                .get(offset.item_ix)
                .map(|row| (row.key.0 + origin, row.key.1)),
            offset,
            following: self.list.is_following_tail(),
        });
        let state = self.take_row_state();
        self.put_row_state(state.shifted(origin as isize));
        self.source = Arc::default();
        self.source_bytes = 0;
        self.history_start = 0;
        self.history_loading = false;
        self.history_requested = false;
        self.pending_search = None;
        self.prepared_parsers = HashMap::new();
        self.bot_groups = Default::default();
        self.attachment_images = HashMap::new();
        self.visuals = HashMap::new();
        self.messages = Vec::new();
        self.rows = Vec::new();
        self.pending_live_rebuild = None;
        self.motions = HashMap::new();
        self.entrances = HashMap::new();
        self.tool_details.clear();
        self.tool_outputs.clear();
        self.hover_rows = HashMap::new();
        self.hovered_turn = None;
        self.hovered_prompt = None;
        self.hovered_prompt_actions = None;
        self.action_anchors = HashMap::new();
        self.reflow = Default::default();
        self.follow = Default::default();
        self.reset_source_cache();
        self.list.reset(1);
        cx.notify();
        true
    }
    #[cfg(test)]
    pub(crate) fn restore_history(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.restore_prepared_history(
            PreparedHistory::for_restore(rows, self.suspended_anchor()),
            cx,
        );
    }
    pub fn restore_prepared_history(&mut self, history: PreparedHistory, cx: &mut Context<Self>) {
        let position = self.history_position.take();
        self.source = Arc::default();
        self.source_bytes = 0;
        self.messages = Vec::new();
        self.rows = Vec::new();
        self.history_start = 0;
        self.history_loading = false;
        self.history_requested = false;
        self.bot_groups.get_mut().clear();
        self.list.reset(1);
        self.install_prepared_history(history, cx);
        if let Some(position) = position {
            self.restore_reading_position(position);
        }
        cx.notify();
    }

    fn restore_reading_position(&mut self, position: HistoryPosition) {
        if position.following {
            self.list.follow_tail();
        } else {
            self.list.pause_following_tail();
            let item_ix = position
                .key
                .and_then(|key| self.rows.iter().position(|row| row.key == key))
                .unwrap_or(position.offset.item_ix.min(self.rows.len()));
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: position.offset.offset_in_item,
            });
        }
    }
}

#[cfg(test)]
mod tests;
