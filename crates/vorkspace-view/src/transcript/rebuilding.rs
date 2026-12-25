//! Turning transcript rows into presentation rows, incrementally where possible.
use super::*;

struct Rebuilding {
    now: Instant,
    following: bool,
    offset: ListOffset,
    anchor: Option<(usize, usize)>,
    current_turn: usize,
    layout_changed: bool,
    source_start: usize,
    display_start: usize,
    old_count: usize,
    streaming_prose: bool,
    old_rows: Vec<UiRow>,
    previous: HashMap<usize, Message>,
    activity: phases::Phases,
    cards: cards::Cards,
    turn: usize,
    turn_end: usize,
    final_answer: Option<usize>,
    awaiting_answer: Option<usize>,
    has_work: bool,
    ready: bool,
    receipt_start: Option<usize>,
}

struct RebuildMessage<'a> {
    at: usize,
    end: usize,
    role: String,
    is_prompt: bool,
    text: String,
    peer_origin: Option<vorkspace_core::bot::peers::Origin>,
    display_text: Option<String>,
    attachments: Arc<[attachments::Attachment]>,
    parser: MarkdownParser,
    stable_prose: usize,
    message: usize,
    first: usize,
    phase: Option<&'a phases::Group>,
    grouped: bool,
    phase_open: bool,
    folded: bool,
    reaction: bool,
}

fn append_markdown(
    rows: &mut Vec<UiRow>,
    parser: &MarkdownParser,
    at: usize,
    message: usize,
    kept_blocks: usize,
    kept_rows: usize,
) -> usize {
    let mut ordinal = 16 + kept_rows;
    let mut stable = kept_rows;
    for (ix, block) in parser.tree().blocks.iter().enumerate().skip(kept_blocks) {
        for row in markdown::rows(&block.block) {
            rows.push(UiRow {
                key: (at, ordinal),
                body: Body::Markdown(row),
                message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
            ordinal += 1;
        }
        if ix < parser.settled_blocks() {
            stable = ordinal - 16;
        }
    }
    stable
}

impl TranscriptView {
    pub fn patch(&mut self, start: usize, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.patch_with_page(start, rows.into_iter(), None, cx);
    }

    pub(super) fn patch_with_page(
        &mut self,
        start: usize,
        rows: impl ExactSizeIterator<Item = Row>,
        initial_page: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.apply_patch(start, rows, initial_page) {
            self.rebuild(start, cx);
        }
    }

    /// Publish live rows immediately and project their layout once before paint.
    pub fn patch_live(
        &mut self,
        start: usize,
        rows: impl ExactSizeIterator<Item = Row>,
        cx: &mut Context<Self>,
    ) {
        if self.apply_patch(start, rows, None) {
            let pending = self.pending_live_rebuild.get_or_insert(start);
            *pending = (*pending).min(start);
            if self.visible {
                cx.notify();
            }
        }
    }

    pub(super) fn flush_live_rebuild(&mut self) {
        if let Some(start) = self.pending_live_rebuild.take()
            && !self.extend_answer(start)
        {
            self.rebuild_rows(start);
        }
    }

    // An append inside the last visible answer cannot move earlier receipts,
    // tools or prompts. Leave those structural changes to the full rebuild.
    fn extend_answer(&mut self, start: usize) -> bool {
        let Some(last) = self.messages.last_mut() else {
            return false;
        };
        let at = last.start;
        if !self.streaming
            || last.role != "assistant"
            || last.stable_prose == 0
            || start < at
            || !self
                .source
                .get(at)
                .is_some_and(|row| row.first && row.role == "assistant")
            || self.source[(at + 1)..]
                .iter()
                .any(|row| row.first || row.role != "assistant")
        {
            return false;
        }
        let Some(actions) = self.rows.last() else {
            return false;
        };
        if actions.key.0 != at
            || !matches!(
                actions.body,
                Body::Actions {
                    complete: false,
                    ..
                }
            )
        {
            return false;
        }
        let message = actions.message;
        let Some(first) = last
            .display_start
            .and_then(|start| (start..self.rows.len()).find(|&ix| self.rows[ix].key == (at, 16)))
        else {
            return false;
        };
        let from = first + last.stable_prose;
        let old_end = self.rows.len() - 1;
        if from > old_end
            || self.rows[from - 1..old_end].iter().any(|row| {
                row.message != message
                    || !matches!(row.body, Body::Markdown(_))
                    || row.work
                    || self.motions.contains_key(&row.key)
            })
        {
            return false;
        }
        // The earliest changed row comes from all patches received since
        // the last paint. Do not rejoin the entire answer for every chunk.
        let offset = self.source[at..start]
            .iter()
            .map(|row| row.text.len())
            .sum();
        let kept = match &self.source[start..] {
            [row] => last.parser.set_stream_tail(offset, &row.text),
            rows => {
                let tail: String = rows.iter().map(|row| row.text.as_str()).collect();
                last.parser.set_stream_tail(offset, &tail)
            }
        };
        if kept == 0 {
            return false;
        }

        let old_count = self.rows.len();
        let actions = self.rows.pop().unwrap();
        let old = self.rows.split_off(from);
        self.rows[from - 1].last = false;
        last.stable_prose = append_markdown(
            &mut self.rows,
            &last.parser,
            at,
            message,
            kept,
            last.stable_prose,
        );
        self.rows.last_mut().unwrap().last = true;
        if old.is_empty() || self.rows.len() == from {
            self.measurements.invalidate_last(self.rows[from - 1].key);
        }
        self.measurements.rebuild_tail(&old, &self.rows[from..]);
        self.rows.push(actions);
        self.measurements.rebuilt(self.rows.len());
        self.resize_tail(from - 1, old_count);
        true
    }

    fn apply_patch(
        &mut self,
        start: usize,
        rows: impl ExactSizeIterator<Item = Row>,
        initial_page: Option<usize>,
    ) -> bool {
        if rows.len() == 0 {
            return false;
        }
        assert!(
            start <= self.source.len(),
            "transcript patches must be contiguous"
        );
        let source = Arc::make_mut(&mut self.source);
        let known = source.len();
        // A CLI can finish its earlier reply above delivered live inputs.
        // Only a growing patch can displace a previously displayed prompt.
        let mut displaced = Vec::new();
        if self.streaming && start < known && rows.len() > known - start {
            displaced
                .extend((start..known).filter(|&ix| source[ix].first && source[ix].is_prompt()));
        }
        if known == 0 {
            source.reserve(rows.len());
        }
        for (ix, row) in rows.enumerate() {
            let ix = start + ix;
            let bytes = row.text.capacity().saturating_add(row.role.capacity());
            if ix < source.len() {
                let old = &source[ix];
                self.source_bytes = self
                    .source_bytes
                    .saturating_sub(old.text.capacity().saturating_add(old.role.capacity()));
                source[ix] = row;
            } else {
                source.push(row);
            }
            self.source_bytes = self.source_bytes.saturating_add(bytes);
        }
        let fresh = if displaced.is_empty() {
            known
        } else {
            self.relocate_prompts(start, known, displaced)
        };
        self.visuals.retain(|&start, _| {
            self.source
                .get(start)
                .is_some_and(|row| row.role == "visual")
        });
        if known == 0 && !self.streaming {
            self.history_start = initial_page
                .unwrap_or_else(|| history::page_start(&self.source, self.source.len()));
        }
        if self.bot {
            let affected = self.source[..start.min(self.source.len())]
                .iter()
                .rposition(|row| row.first && row.is_prompt())
                .unwrap_or(0);
            self.bot_groups.get_mut().retain(|&turn, _| turn < affected);
        }
        if self.streaming
            && let Some(id) = self.active_provider_turn_id.clone()
            && let Some(turn) = self.active_turn()
        {
            self.turns.entry(turn).or_default().provider_turn_id = Some(id);
        }
        if self.streaming
            && let Some(turn) = self.active_turn()
        {
            let provider = self.provider.clone();
            let model = self.model.clone();
            self.turns
                .entry(turn)
                .or_insert_with(|| vorkspace_core::agent::TurnInfo {
                    provider,
                    model,
                    ..Default::default()
                });
        }
        if self.streaming {
            for prompt in fresh.max(self.live_start)..self.source.len() {
                if self.source[prompt].first && self.source[prompt].is_prompt() {
                    let turn = (prompt + 1..self.source.len())
                        .find(|&at| self.source[at].first)
                        .unwrap_or(self.source.len());
                    let provider = self.provider.clone();
                    let model = self.model.clone();
                    let provider_turn_id = self.active_provider_turn_id.clone();
                    self.turns
                        .entry(turn)
                        .or_insert_with(|| vorkspace_core::agent::TurnInfo {
                            provider,
                            model,
                            provider_turn_id,
                            ..Default::default()
                        });
                }
            }
        }
        // Pin on a change of the last user message, including input accepted during a turn
        // inside the current provider turn. Continuation rows and replayed
        // snapshots must not move the anchor or resume following the tail.
        if self.streaming
            && !self.bot
            && let Some(prompt) = (fresh..self.source.len())
                .rfind(|&ix| self.source[ix].first && self.source[ix].is_prompt())
        {
            self.anchor_turn = self.anchor_prompts.then_some(prompt);
            // The ordinary transcript introduces a sent prompt itself.
            // Start a fresh follow baseline instead of adding a second glide.
            self.follow = Follow::default();
            self.show_jump = false;
            self.list.follow_tail();
        }
        if let Some(prompt) = self.anchor_turn
            && self.source.get(prompt).is_some_and(|r| r.is_prompt())
            && self.introduced_prompt != Some(prompt)
            && self.streaming
            && start <= prompt
        {
            self.introduced_prompt = Some(prompt);
            if self.visible {
                self.prompt_rise = Some((prompt, Instant::now()));
                self.prompt_rise_pending = true;
            }
        }
        // Only a newly sent prompt enters. Replies and tool updates paint immediately.
        if self.bot && self.streaming && self.visible {
            let now = Instant::now();
            for ix in fresh.max(self.live_start)..self.source.len() {
                let row = &self.source[ix];
                if !row.first || row.role != "user" {
                    continue;
                }
                self.entrances.insert(ix, now);
            }
        }
        true
    }

    // Patches preserve send order. Move the old prompt positions from right
    // to left so a shifted receipt never replaces the one following it.
    fn relocate_prompts(&mut self, start: usize, known: usize, old: Vec<usize>) -> usize {
        let moved: Vec<_> = (start..self.source.len())
            .filter(|&ix| self.source[ix].first && self.source[ix].is_prompt())
            .zip(old)
            .collect();
        let mut fresh = known;
        for (to, from) in moved.into_iter().rev() {
            if to <= from {
                continue;
            }
            fresh = fresh.max(to + 1);
            let len = 1 + self.source[to + 1..]
                .iter()
                .take_while(|r| !r.first)
                .count();
            if let Some(info) = self.turns.remove(&(from + len)) {
                self.turns.insert(to + len, info);
            }
            if let Some(born) = self.entrances.remove(&from) {
                self.entrances.insert(to, born);
            }
            for prompt in [
                self.anchor_turn.as_mut(),
                self.introduced_prompt.as_mut(),
                self.prompt_rise.as_mut().map(|(at, _)| at),
            ]
            .into_iter()
            .flatten()
            {
                if *prompt == from {
                    *prompt = to;
                }
            }
        }
        fresh
    }

    pub(super) fn rebuild(&mut self, start: usize, cx: &mut Context<Self>) {
        let start = self
            .pending_live_rebuild
            .take()
            .map_or(start, |from| from.min(start));
        // A thought folds itself once the next step begins.
        let thought = self.live_thought.map(|(at, _)| at);
        self.track_thought();
        let start = thought
            .filter(|_| thought != self.live_thought.map(|(at, _)| at))
            .map_or(start, |at| at.min(start));
        self.rebuild_rows(start);
        self.track_progress(start, cx);
        cx.notify();
    }

    fn rebuild_rows(&mut self, start: usize) {
        let mut building = self.begin_rebuild(start);
        self.rebuild_messages(&mut building);
        self.finish_rebuild(building);
    }

    fn answer_visible(&self, answer: usize) -> bool {
        !self.source[answer].text.trim().is_empty()
            || self.source[answer + 1..]
                .iter()
                .take_while(|row| !row.first)
                .any(|row| !row.text.trim().is_empty())
    }

    fn rebuild_target(&self, start: usize) -> (usize, usize, bool) {
        let current_turn = self.source[..(start + 1).min(self.source.len())]
            .iter()
            .rposition(|r| r.is_prompt())
            .map_or(0, |i| i + 1);
        let current_end = (current_turn..self.source.len())
            .find(|&i| self.source[i].is_prompt())
            .unwrap_or(self.source.len());
        let candidate = (current_turn..current_end).rev().find(|&i| {
            self.source[i].role == "assistant" && self.source[i].first && self.answer_visible(i)
        });
        let target = candidate.filter(|&answer| {
            self.source[current_turn..answer]
                .iter()
                .any(|r| r.role == "tool")
        });
        let layout_changed = self.fold_targets.get(&current_turn).copied().flatten() != target;

        (current_turn, current_end, layout_changed)
    }

    fn rebuild_message_index(
        &self,
        start: usize,
        current_turn: usize,
        current_end: usize,
        layout_changed: bool,
    ) -> usize {
        let known_message = self
            .source
            .get(start)
            .is_some_and(|r| r.role == "assistant")
            && self
                .messages
                .iter()
                .take_while(|m| m.start <= start)
                .any(|m| m.role == "assistant");
        let mut message_ix = self
            .messages
            .partition_point(|m| m.start <= start)
            .saturating_sub(1);
        while message_ix > 0
            && matches!(
                self.messages[message_ix].role.as_str(),
                "tool" | "reasoning"
            )
            && matches!(
                self.messages[message_ix - 1].role.as_str(),
                "tool" | "reasoning"
            )
        {
            message_ix -= 1;
        }
        if (layout_changed
            || !known_message
            || self.source.get(start).is_none_or(|r| r.role != "assistant"))
            && self.source[..start.min(self.source.len())]
                .iter()
                .rev()
                .take_while(|r| !r.is_prompt())
                .any(|r| r.role == "tool")
        {
            while message_ix > 0
                && !matches!(
                    self.messages[message_ix - 1].role.as_str(),
                    "user" | "bot-system"
                )
            {
                message_ix -= 1;
            }
        }
        if self.bot
            || self.source[current_turn..current_end]
                .iter()
                .any(|r| r.role == "bot-card")
        {
            // Resource reconciliation needs the whole affected response; Bot
            // completion runs also share identities with their opening run.
            // A completion run takes over the actions of the turn it
            // continues, so rebuild from the prompt that opens the group.
            let group = if self.bot {
                self.bot_group_start(current_turn)
            } else {
                current_turn
            };
            let prompt = self.prompt_start(group);
            while message_ix > 0
                && self
                    .messages
                    .get(message_ix)
                    .is_some_and(|m| m.start > prompt)
            {
                message_ix -= 1;
            }
        }

        message_ix
    }

    fn begin_rebuild(&mut self, start: usize) -> Rebuilding {
        #[cfg(test)]
        {
            self.rebuild_passes += 1;
        }
        self.phase_layouts.clear();
        let now = Instant::now();
        let following = self.list.is_following_tail();
        let offset = self.list.logical_scroll_top();
        let anchor = self.rows.get(offset.item_ix).map(|r| r.key);

        let (current_turn, current_end, layout_changed) = self.rebuild_target(start);
        let message_ix =
            self.rebuild_message_index(start, current_turn, current_end, layout_changed);
        let source_start = if message_ix == 0 {
            self.history_start
        } else {
            self.messages[message_ix].start
        };
        let display_start = if message_ix == 0 {
            0
        } else {
            // Pinned work can move out of source order. Cut before the
            // earliest displayed row owned by the rebuilt suffix.
            self.messages[message_ix..]
                .iter()
                .filter_map(|message| message.display_start)
                .min()
                .unwrap_or(self.rows.len())
        };
        let old_count = self.rows.len();
        let streaming_prose = self.streaming
            && !self.bot
            && !layout_changed
            && self.messages.last().is_some_and(|last| {
                last.start == source_start
                    && last.role == "assistant"
                    && self
                        .source
                        .get(source_start)
                        .is_some_and(|row| row.role == "assistant")
            })
            && current_end == self.source.len();
        self.invalidate_message_indices(display_start);
        let old_rows = self.rows.split_off(display_start);
        let previous_cards = cards::Previous::new(&old_rows, &self.messages);
        let previous: HashMap<_, _> = self
            .messages
            .split_off(message_ix)
            .into_iter()
            .map(|m| (m.start, m))
            .collect();
        if display_start == 0 && (self.history_start > 0 || self.storage_has_older()) {
            self.rows.push(UiRow {
                key: (self.history_start, 8),
                body: Body::OlderHistory,
                message: 0,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
        let activity = phases::collect(&self.source, source_start);
        let cards = cards::Cards::collect(self, source_start, previous_cards);
        let turn = 0;
        let turn_end = 0;
        let final_answer = None;
        let awaiting_answer = None;
        let has_work = false;
        let ready = false;
        let receipt_start = None;

        Rebuilding {
            now,
            following,
            offset,
            anchor,
            current_turn,
            layout_changed,
            source_start,
            display_start,
            old_count,
            streaming_prose,
            old_rows,
            previous,
            activity,
            cards,
            turn,
            turn_end,
            final_answer,
            awaiting_answer,
            has_work,
            ready,
            receipt_start,
        }
    }

    fn rebuild_messages(&mut self, building: &mut Rebuilding) {
        let mut at = building.source_start;
        while at < self.source.len() {
            at = self.rebuild_message(at, building);
        }
    }

    fn rebuild_message_turn(&mut self, at: usize, is_prompt: bool, building: &mut Rebuilding) {
        if at >= building.turn_end {
            building.turn = if is_prompt {
                (at..self.source.len())
                    .find(|&i| !self.source[i].is_prompt())
                    .unwrap_or(self.source.len())
            } else {
                self.source[..at]
                    .iter()
                    .rposition(|r| r.is_prompt())
                    .map_or(0, |i| i + 1)
            };
            building.turn_end = (building.turn..self.source.len())
                .find(|&i| self.source[i].is_prompt())
                .unwrap_or(self.source.len());
            building.awaiting_answer = (building.turn..building.turn_end)
                .rev()
                .find(|&i| self.source[i].role == "assistant" && self.source[i].first)
                .filter(|&i| !self.answer_visible(i));
            building.final_answer = (building.turn..building.turn_end).rev().find(|&i| {
                self.source[i].role == "assistant" && self.source[i].first && self.answer_visible(i)
            });
            building.has_work = building.final_answer.is_some_and(|answer| {
                self.source[building.turn..answer]
                    .iter()
                    .any(|r| r.role == "tool")
            });
            building.ready = building
                .final_answer
                .is_some_and(|answer| self.answer_visible(answer));
            self.fold_targets.insert(
                building.turn,
                building
                    .final_answer
                    .filter(|_| building.has_work && building.ready),
            );
            building.receipt_start = (building.turn..building.turn_end).find(|&i| {
                let row = &self.source[i];
                row.first
                    && !matches!(
                        row.role.as_str(),
                        "bot-card" | "visual" | vorkspace_core::transcript::attachments::ROLE
                    )
                    && !(self.bot && row.text.trim().starts_with("<reaction>"))
            });
        }
    }

    fn rebuild_work_receipt(&mut self, at: usize, message: usize, building: &Rebuilding) {
        if !self.document && building.receipt_start == Some(at) {
            if self.bot
                && (self.bot_group_start(building.turn) == building.turn
                    || (self.history_start > 0
                        && self.prompt_start(building.turn) == self.history_start))
            {
                self.rows.push(UiRow {
                    key: (0, 0),
                    body: Body::BotHeader {
                        turn: self.bot_group_start(building.turn),
                    },
                    message,
                    first: false,
                    last: false,
                    work: false,
                    work_tail: false,
                    thought_phase: None,
                });
            }
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::WorkLine {
                    turn: building.turn,
                    expandable: building.has_work && building.ready,
                },
                message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }

    fn rebuild_message(&mut self, at: usize, building: &mut Rebuilding) -> usize {
        let mut end = at + 1;
        while end < self.source.len() && !self.source[end].first {
            end += 1;
        }
        let role = self.source[at].role.clone();
        let is_prompt = self.source[at].is_prompt();
        let text: String = self.source[at..end]
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        let peer = (role == "bot-system")
            .then(|| vorkspace_core::bot::peers::presentation(&text))
            .flatten();
        let peer_origin = peer.as_ref().map(|(origin, _)| origin.clone());
        let (display_text, attachments) = if let Some((_, body)) = peer {
            (Some(body.to_owned()), Arc::default())
        } else if role == "user" {
            (None, attachments::message(&self.source, end))
        } else {
            (None, Arc::default())
        };
        let parser = building
            .previous
            .remove(&at)
            .filter(|p| p.role == role)
            .map(|p| p.parser)
            .or_else(|| self.prepared_parsers.remove(&at))
            .unwrap_or_default();
        let message = self.messages.len();
        let first = self.rows.len();

        self.rebuild_message_turn(at, is_prompt, building);
        let folded = !is_prompt
            && building.has_work
            && building.ready
            && building.final_answer.is_some_and(|answer| at < answer)
            && !self
                .work_folds
                .get(&building.turn)
                .copied()
                .unwrap_or(false);

        self.rebuild_work_receipt(at, message, building);
        let phase = building.activity.at(at);
        let grouped = phase.is_some_and(|group| group.steps > 1);
        let active = phase.is_some_and(|group| {
            self.streaming
                && (group.end == self.source.len() || building.awaiting_answer == Some(group.end))
        });
        let phase_open = phase.is_none_or(|group| {
            !grouped || self.phases.get(&group.start).copied().unwrap_or(active)
        });

        if !folded && grouped && phase.is_some_and(|group| group.start == at) {
            let group = phase.unwrap();
            let (title, icon) = if group.calls.is_empty() {
                (
                    if active { "Thinking…" } else { "Thought" }.into(),
                    "thought",
                )
            } else {
                crate::activity::summary(&group.calls, active)
            };
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::Phase {
                    title,
                    group: group.start,
                    icon,
                    active,
                },
                message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }

        let reaction = self.bot && role == "assistant" && text.trim().starts_with("<reaction>");

        let mut message = RebuildMessage {
            at,
            end,
            role,
            is_prompt,
            text,
            peer_origin,
            display_text,
            attachments,
            parser,
            stable_prose: 0,
            message,
            first,
            phase,
            grouped,
            phase_open,
            folded,
            reaction,
        };
        self.rebuild_message_body(&mut message, building);
        self.finish_rebuild_message(message, building)
    }

    fn rebuild_interjection(&mut self, draft: &RebuildMessage<'_>) {
        if let Ok(note) = serde_json::from_str(&draft.text) {
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::Interjection(note),
                message: draft.message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }

    fn rebuild_visual(&mut self, draft: &RebuildMessage<'_>) {
        let document = serde_json::from_str::<vorkspace_core::visual::VisualDocument>(&draft.text)
            .ok()
            .filter(|document| document.validate().is_ok());
        let body = match document {
            Some(document) => Body::Visual(Arc::new(document)),
            None => Body::Plain("This visual could not be loaded.".into()),
        };
        self.rows.push(UiRow {
            key: (0, 0),
            body,
            message: draft.message,
            first: false,
            last: false,
            work: false,
            work_tail: false,
            thought_phase: None,
        });
    }

    fn rebuild_bot_card(&mut self, draft: &RebuildMessage<'_>, building: &Rebuilding) {
        if !building.cards.owns(draft.at)
            && let Ok(value) = serde_json::from_str(&draft.text)
        {
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::BotCard(value),
                message: draft.message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }

    /// One compact line per finished task. The Bot alone reads the full text.
    fn rebuild_task_results(
        &mut self,
        results: &[vorkspace_core::bot::tasks::ResultRow],
        draft: &RebuildMessage<'_>,
    ) {
        for result in results {
            let mut value = serde_json::to_value(result).unwrap_or_default();
            value["type"] = "task-result".into();
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::BotCard(value),
                message: draft.message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }

    fn rebuild_reaction(&mut self, draft: &RebuildMessage<'_>, building: &Rebuilding) {
        // BotReactionBadge: the emoji sits on the message it answers.
        if let Some(emoji) = draft
            .text
            .trim()
            .strip_prefix("<reaction>")
            .and_then(|s| s.strip_suffix("</reaction>"))
            .filter(|e| e.chars().count() <= 16)
            && let Some(prompt) = self.source[..draft.at].iter().rposition(|r| r.is_prompt())
        {
            let prompt = self.source[..=prompt]
                .iter()
                .rposition(|r| r.first)
                .unwrap_or(prompt);
            let live = self.streaming && draft.at >= self.live_start && self.visible;
            match self.reactions.get(&prompt) {
                Some((current, _)) if current == emoji => {}
                _ => {
                    self.reactions
                        .insert(prompt, (emoji.into(), live.then_some(building.now)));
                }
            }
        }
    }

    fn rebuild_markdown(&mut self, draft: &mut RebuildMessage<'_>) {
        if draft.role == "reasoning" {
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::Reasoning,
                message: draft.message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
        if self.streaming && draft.end == self.source.len() {
            draft.parser.set_stream(&draft.text);
        } else {
            draft.parser.set_text(&draft.text);
        }
        if draft.role != "reasoning" || self.thought_open(draft.at) {
            draft.stable_prose =
                append_markdown(&mut self.rows, &draft.parser, draft.at, draft.message, 0, 0);
        }
    }

    fn rebuild_plain(&mut self, draft: &RebuildMessage<'_>) {
        let text_rows = if let Some(text) = &draft.display_text {
            let mut transcript = vorkspace_core::transcript::Transcript::default();
            transcript.begin("user");
            transcript.append(text);
            transcript
                .rows
                .into_iter()
                .map(|row| row.text)
                .collect::<Vec<_>>()
        } else {
            self.source[draft.at..draft.end]
                .iter()
                .filter(|r| r.role != "bot-system")
                .map(|row| row.text.clone())
                .collect()
        };
        // `line-clamp-4`: a collapsed message shows its first lines only.
        let clamped = draft.role == "user"
            && !self.expanded_prompts.contains(&draft.at)
            && text_rows.len() > 1;
        if clamped {
            self.clamped_prompts.insert(draft.at);
        } else {
            self.clamped_prompts.remove(&draft.at);
        }
        let shown = if clamped { 1 } else { text_rows.len() };
        for text in text_rows.into_iter().take(shown) {
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::Plain(text.into()),
                message: draft.message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }

    fn rebuild_message_body(&mut self, draft: &mut RebuildMessage<'_>, building: &Rebuilding) {
        if draft.role == "bot-system"
            && let Some(results) = vorkspace_core::bot::tasks::presentation(&draft.text)
        {
            self.rebuild_task_results(&results, draft);
        } else if draft.role == "interjection" {
            self.rebuild_interjection(draft);
        } else if draft.role == "visual" {
            self.rebuild_visual(draft);
        } else if draft.role == "bot-card" {
            self.rebuild_bot_card(draft, building);
        } else if draft.role == vorkspace_core::transcript::attachments::ROLE {
            // Already included in the user message.
        } else if draft.reaction {
            self.rebuild_reaction(draft, building);
        } else if draft.folded || building.activity.hidden.contains(&draft.at) || !draft.phase_open
        {
            // WorkFoldLine puts earlier commentary and work behind its receipt.
        } else if draft.role == "tool"
            && let Ok(tool) = serde_json::from_str::<ToolCall>(&draft.text)
        {
            self.rows.push(UiRow {
                key: (0, 0),
                body: Body::Tool {
                    call: Box::new(tool),
                    group: draft
                        .phase
                        .filter(|_| draft.grouped)
                        .map(|group| group.start),
                    tail: draft.phase.is_none_or(|group| group.last == draft.at),
                },
                message: draft.message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        } else if matches!(draft.role.as_str(), "assistant" | "reasoning") {
            self.rebuild_markdown(draft);
        } else {
            self.rebuild_plain(draft);
        }
    }

    fn index_rebuild_message(&mut self, draft: &RebuildMessage<'_>, building: &Rebuilding) {
        let mut prose_ordinal = 16;
        for row in &mut self.rows[draft.first..] {
            if draft.role == "reasoning" && matches!(row.body, Body::Reasoning | Body::Markdown(_))
            {
                row.thought_phase = draft
                    .phase
                    .filter(|_| draft.grouped)
                    .map(|group| (group.start, group.last == draft.at));
            }
            let ordinal = match row.body {
                Body::BotHeader { .. } => 0,
                Body::WorkLine { .. } => usize::from(self.bot),
                Body::Phase { .. } => 1 + usize::from(self.bot),
                Body::Tool { .. } => 2 + usize::from(self.bot),
                Body::Reasoning => 4,
                _ => {
                    let key = prose_ordinal;
                    prose_ordinal += 1;
                    key
                }
            };
            row.key = (draft.at, ordinal);
            row.work = building.has_work
                && building.ready
                && !draft.is_prompt
                && draft.role != "visual"
                && building
                    .final_answer
                    .is_some_and(|answer| draft.at < answer)
                && !matches!(
                    row.body,
                    Body::WorkLine { .. } | Body::BotHeader { .. } | Body::BotCard(_)
                );
        }
        if let Some(row) = self.rows.get_mut(draft.first) {
            row.first = true;
        }
        if self.rows.len() > draft.first {
            self.rows.last_mut().unwrap().last = true;
        }
    }

    fn finish_rebuild_message(
        &mut self,
        message: RebuildMessage<'_>,
        building: &Rebuilding,
    ) -> usize {
        self.index_rebuild_message(&message, building);
        let RebuildMessage {
            at,
            end,
            role,
            parser,
            stable_prose,
            message,
            is_prompt,
            reaction,
            attachments,
            peer_origin,
            ..
        } = message;
        self.messages.push(Message {
            start: at,
            display_start: None,
            role,
            parser,
            stable_prose,
            under_line: building.has_work && building.final_answer == Some(at),
            run: building.turn,
            turn: if self.bot {
                self.bot_group_start(building.turn)
            } else {
                building.turn
            },
            attachments,
            peer: peer_origin,
        });
        self.rows.extend(building.cards.rows(at, message));
        if !self.document
            && !is_prompt
            && self.source[at].role != "bot-card"
            && self.source[at].role != vorkspace_core::transcript::attachments::ROLE
            && !reaction
            && end == building.turn_end
            && !(self.bot
                && self
                    .source
                    .get(building.turn_end)
                    .is_some_and(|r| r.role == "bot-system")
                && !self.bot_opens_stretch(building.turn_end))
        {
            self.rows.push(UiRow {
                key: (at, usize::MAX - 1),
                body: Body::Actions {
                    turn: if self.bot {
                        self.bot_group_start(building.turn)
                    } else {
                        building.turn
                    },
                    complete: !self.streaming || end < self.source.len(),
                },
                message,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }

        end
    }

    fn reconcile_rebuilt_rows(&mut self, building: &mut Rebuilding) -> Vec<UiRow> {
        // A phase and its nested steps are one sibling in the outer work tree.
        // Its final outer branch ends at the header, above the inner tool rail.
        let mut next_work_sibling = false;
        for row in self.rows[building.display_start..].iter_mut().rev() {
            row.work_tail = row.work && !next_work_sibling;
            if !row.in_phase() {
                next_work_sibling = row.work;
            }
        }
        let target = self.rows.split_off(building.display_start);
        if building.streaming_prose {
            // A growing answer replaces its presentation rows, but earlier
            // paragraphs can still use the same height at this width.
            self.measurements.rebuild_tail(&building.old_rows, &target);
        } else {
            self.measurements.clear();
        }
        if self.visible {
            let replaced_work = self
                .fold_targets
                .get(&building.current_turn)
                .copied()
                .flatten()
                .filter(|_| {
                    !self
                        .work_folds
                        .get(&building.current_turn)
                        .copied()
                        .unwrap_or(false)
                })
                .filter(|_| building.layout_changed)
                .map(|answer| building.current_turn..answer);
            if replaced_work.is_some() {
                // A replacement establishes a new block's baseline. The old
                // block's removed height is not a scroll animation to replay.
                self.follow.measured = None;
            }
            self.reconcile(
                std::mem::take(&mut building.old_rows),
                target,
                building.now,
                replaced_work,
            )
        } else {
            self.motions.clear();
            target
        }
    }

    fn index_rebuilt_rows(&mut self, display_start: usize, merged: Vec<UiRow>) {
        self.phase_toggle = None;
        self.rows.extend(merged);
        self.measurements.rebuilt(self.rows.len());
        // The preserved prefix cannot acquire a windowed phase from a suffix
        // update unless it already owned a window or scroll state.
        let phase_start = if self.windowed_phases.is_empty() && self.phase_scrolls.is_empty() {
            display_start
        } else {
            0
        };
        self.windowed_phases = self.rows[phase_start..]
            .iter()
            .filter_map(|row| match row.body {
                Body::Phase { group, active, .. }
                    if active
                        || (self.phase_scrolls.contains_key(&group)
                            && !self.phases.get(&group).copied().unwrap_or(active)) =>
                {
                    Some(group)
                }
                _ => None,
            })
            .collect();
        // A closing live phase keeps its bounded window for the exit. Once
        // settled, an explicitly opened group returns to virtualized rows.
        for (&group, scroll) in &mut self.phase_scrolls {
            let enabled = self.visible && self.rows.iter().any(|row| {
                        matches!(row.body, Body::Phase { group: id, active: true, .. } if id == group)
                    }) && self.phases.get(&group).copied().unwrap_or(true);
            scroll.enable(enabled);
        }
        self.index_messages_from(display_start);
    }

    fn resize_tail(&self, start: usize, old_count: usize) {
        // Preserve surviving indices and scroll offsets while the tail reflows.
        let common = old_count.min(self.rows.len());
        if start < common {
            self.list.remeasure_items(start..common);
        }
        if old_count != self.rows.len() {
            self.list
                .splice(common..old_count, self.rows.len() - common);
        }
        self.list
            .remeasure_items(self.footer_ix()..self.footer_ix() + 1);
    }

    fn restore_rebuild_scroll(&mut self, building: &Rebuilding) {
        self.resize_tail(building.display_start, building.old_count);
        let common = building.old_count.min(self.rows.len());
        if self.bot && building.display_start > 0 {
            // A new message can stack the one before it, changing its spacing.
            self.list.remeasure_items(
                building.display_start.saturating_sub(8)..building.display_start.min(common),
            );
        }
        if !self.hover_rows.is_empty() {
            let keys: HashSet<_> = self.rows.iter().map(|r| r.key).collect();
            self.hover_rows.retain(|key, _| keys.contains(key));
        }
        if building.following {
            self.list.follow_tail();
        } else if let Some(key) = building.anchor
            && let Some(item_ix) = (building.offset.item_ix < building.display_start)
                .then_some(building.offset.item_ix)
                .or_else(|| {
                    self.rows[building.display_start..]
                        .iter()
                        .position(|r| r.key == key)
                        .map(|ix| building.display_start + ix)
                })
        {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: building.offset.offset_in_item,
            });
        }
    }

    fn finish_rebuild(&mut self, mut building: Rebuilding) {
        self.prepared_parsers.clear();
        let merged = self.reconcile_rebuilt_rows(&mut building);
        self.index_rebuilt_rows(building.display_start, merged);
        self.restore_rebuild_scroll(&building);
    }
    pub(super) fn invalidate_message_indices(&mut self, start: usize) {
        for row in &self.rows[start..] {
            if let Some(message) = self.messages.get_mut(row.message)
                && message.display_start.is_some_and(|at| at >= start)
            {
                message.display_start = None;
            }
        }
    }

    pub(super) fn index_messages_from(&mut self, start: usize) {
        for (ix, row) in self.rows.iter().enumerate().skip(start) {
            if let Some(message) = self.messages.get_mut(row.message) {
                message.display_start.get_or_insert(ix);
            }
        }
    }
    pub(super) fn reconcile(
        &mut self,
        mut old: Vec<UiRow>,
        target: Vec<UiRow>,
        now: Instant,
        replaced_work: Option<std::ops::Range<usize>>,
    ) -> Vec<UiRow> {
        let phase_toggle = self.phase_toggle.take();
        if old.is_empty() && !self.streaming && self.motions.is_empty() {
            return target;
        }
        old.sort_by_key(|row| row.key);
        let wanted: HashSet<_> = target.iter().map(|r| r.key).collect();
        let previous: HashMap<_, _> = old.iter().enumerate().map(|(ix, r)| (r.key, ix)).collect();
        let mut merged = Vec::new();
        let mut cursor = 0;
        let source = &self.source;
        let windowed = &self.windowed_phases;
        let keep_old = |row: &UiRow, motions: &mut HashMap<_, Motion>| -> bool {
            // "Show less" hides the rest of a message at once.
            if matches!(row.body, Body::Plain(_))
                && wanted.contains(&(row.key.0, 16))
                && source.get(row.key.0).is_some_and(|r| r.role == "user")
            {
                return false;
            }
            if matches!(row.body, Body::Actions { .. }) {
                return false;
            }
            if wanted.contains(&row.key) {
                return false;
            }
            // A resource can acquire a new source anchor after replacement.
            // Retaining its obsolete representation for an exit would briefly
            // show both cards, unlike the atomic replacement of launch rows.
            if row.key.1 >= usize::MAX / 2 && matches!(row.body, Body::BotCard(_)) {
                return false;
            }
            // Replace the live prose/work block when its answer moves
            // on. Keeping both blocks in layout for an exit animation can
            // temporarily overflow an otherwise short anchored turn.
            // Explicit disclosure toggles still animate in place.
            if replaced_work
                .as_ref()
                .is_some_and(|range| range.contains(&row.key.0))
            {
                motions.remove(&row.key);
                return false;
            }
            let motion = motions.entry(row.key).or_insert_with(|| {
                if let Some(group) = row
                    .phase_group()
                    .filter(|g| Some(*g) == phase_toggle || windowed.contains(g))
                {
                    Motion::phase(group, false, now)
                } else {
                    Motion::new(false, now)
                }
            });
            if motion.opening {
                *motion = motion.redirect(false, now);
            }
            !motion.finished(now)
        };
        for row in target {
            // Outgoing work stays above the new final answer during its exit.
            // New rows have no previous index to anchor the old suffix to.
            while cursor < old.len() && old[cursor].key < row.key {
                if keep_old(&old[cursor], &mut self.motions) {
                    merged.push(old[cursor].clone());
                }
                cursor += 1;
            }
            if let Some(&at) = previous.get(&row.key) {
                if at >= cursor {
                    for old in &old[cursor..at] {
                        if keep_old(old, &mut self.motions) {
                            merged.push(old.clone());
                        }
                    }
                    cursor = at + 1;
                }
                if self.motions.get(&row.key).is_some_and(|m| !m.opening) {
                    let motion = self.motions[&row.key].redirect(true, now);
                    self.motions.insert(row.key, motion);
                }
            } else {
                let phase = row.phase_group().filter(|g| Some(*g) == phase_toggle);
                let expanding = self.expanded.contains(&row.key.0);
                if phase.is_some()
                    || expanding
                    || (!self.streaming
                        && (row.work || matches!(row.body, Body::Tool { .. } | Body::Reasoning)))
                {
                    let motion = phase.map_or_else(
                        || Motion::new(true, now),
                        |group| Motion::phase(group, true, now),
                    );
                    self.motions.insert(row.key, motion);
                }
            }
            merged.push(row);
        }
        for row in &old[cursor..] {
            if keep_old(row, &mut self.motions) {
                merged.push(row.clone());
            }
        }
        merged
    }
}
