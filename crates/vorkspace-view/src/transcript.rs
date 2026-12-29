#[cfg(test)]
mod assignment_tests;
pub mod attachments;
pub mod bot_cards;
mod bot_rows;
#[cfg(test)]
mod bot_tests;
#[cfg(test)]
mod card_tests;
mod cards;
pub(crate) mod dates;
#[cfg(test)]
mod diagram_tests;
mod follow;
#[cfg(test)]
mod follow_tests;
mod highlights;
mod history;
mod rebuilding;
mod response_bar;
mod row_bodies;
mod row_render;
mod streaming_frames;
pub use history::PreparedHistory;
mod links;
mod measurements;
#[cfg(test)]
mod metrics_tests;
mod peers;
pub use peers::peer_looks;
pub(crate) mod selection;
mod todos;
mod tool_body;
mod tools;
pub use todos::todo_items;
mod visuals;

use crate::markdown::{self, Fence, MarkdownRow, Part};
use crate::popover::{Anchor, AnchorSlot, Side, popover};
use crate::response_actions::{self, Request as ResponseRequest};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use vorkspace_core::tool::{ToolCall, ToolState};
use vorkspace_core::transcript::Row;
use vorkspace_model::markdown_model::MarkdownParser;
use vorkspace_ui::clock::Instant;
use vorkspace_ui::{
    reveal::{Disclosure, Motion},
    theme::*,
};
use vorkui::{
    AvailableSpace, Bounds, ClipboardItem, Context, ListAlignment, ListOffset, ListState, Pixels,
    Role, SharedString, Window, canvas, div, list, prelude::*, px, rgb, size,
};
vorkui::action_type!(transcript, OpenTicket);
#[derive(Clone, Debug, PartialEq)]
pub struct OpenTicket(pub String);

struct Assignment {
    title: String,
    ticket: Option<SharedString>,
}

pub struct QuoteBotResponse {
    pub text: String,
    pub window: vorkui::AnyWindowHandle,
}
impl vorkui::EventEmitter<QuoteBotResponse> for TranscriptView {}
pub struct StorageHistoryStale;
impl vorkui::EventEmitter<StorageHistoryStale> for TranscriptView {}

/// The to-do list or the tool in use changed, for surfaces outside this chat.
pub struct Progressed;
impl vorkui::EventEmitter<Progressed> for TranscriptView {}

fn work_title(model: Option<&str>, elapsed_ms: Option<u64>, live: bool) -> String {
    let model = model.map(str::trim).filter(|model| !model.is_empty());
    let verb = match (live, model.is_some()) {
        (true, true) => "working",
        (true, false) => "Working",
        (false, true) => "worked",
        (false, false) => "Worked",
    };
    let title = model.map_or_else(|| verb.to_owned(), |model| format!("{model} {verb}"));
    let Some(ms) = elapsed_ms else {
        return if live { format!("{title}…") } else { title };
    };
    let seconds = ms.saturating_add(500).saturating_div(1000).max(1);
    let duration = if seconds < 60 {
        format!("{seconds}s")
    } else if seconds % 60 == 0 {
        format!("{}m", seconds / 60)
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    };
    format!("{title} for {duration}")
}

struct Message {
    start: usize,
    display_start: Option<usize>,
    role: String,
    parser: MarkdownParser,
    stable_prose: usize,
    under_line: bool,
    /// The provider run that owns this message's work receipt and phases.
    run: usize,
    /// The turn this message belongs to, as `Body::Actions` numbers it.
    turn: usize,
    attachments: Arc<[attachments::Attachment]>,
    peer: Option<vorkspace_core::bot::peers::Origin>,
    assignment: Option<Assignment>,
    main_report: bool,
    main_request: bool,
}
#[derive(Clone)]
enum Body {
    OlderHistory,
    Markdown(MarkdownRow),
    Visual(Arc<vorkspace_core::visual::VisualDocument>),
    Plain(SharedString),
    Interjection(vorkspace_core::transcript::Interjection),
    BotCard(serde_json::Value),
    Tool(Arc<ToolCall>),
    /// A finished or replaced to-do list, where it last changed.
    Todos(vorkspace_core::tool::Todos),
    WorkLine {
        turn: usize,
        expandable: bool,
    },
    BotHeader {
        turn: usize,
    },
    Actions {
        turn: usize,
        complete: bool,
    },
}
#[derive(Clone, Copy, Default, PartialEq)]
struct Joined {
    above: bool,
    below: bool,
}
#[derive(Clone)]
struct UiRow {
    key: (usize, usize),
    body: Body,
    message: usize,
    first: bool,
    last: bool,
    work: bool,
    /// Where this thought's line joins the thoughts around it.
    joined: Joined,
}
impl UiRow {
    /// The first row of the message's own text, below any receipt.
    fn opens_message(&self) -> bool {
        self.key.1 == 16
    }
}
const TOP_INSET: f32 = 20.;
const BOTTOM_INSET: f32 = 40.;
const TOP_FADE: f32 = 24.;
/// `.turn-actions-hover`'s 120ms opacity transition, in seconds.
const HOVER_FADE: f32 = 0.12;

/// useBottomChatMotion's follow: the list keeps its real position at the end
/// while the painted chat eases into it, so a sent message or a streamed reply
/// glides up instead of jumping.
#[derive(Default)]
struct Follow {
    offset: f32,
    velocity: f32,
    growth: f32,
    /// Growth since the spring last stepped, the feed-forward's sample.
    grown: f32,
    measured: Option<FollowMeasure>,
    last_frame: Option<Instant>,
    #[cfg(test)]
    frame_elapsed: Option<f32>,
    last_step: Option<Instant>,
    settled_at: Option<Instant>,
    /// Growth keeps easing this long after a reply ends.
    until: Option<Instant>,
}
/// Units are px per 60fps frame.
const SPRING_FRAME: f32 = 1000. / 60.;
/// Bot replies can appear together; keep their glide below 1080px/second.
const CHAT_FOLLOW_MAX_SPEED: f32 = 18.;
/// Steady frames only measure the tail. A large reveal measures its full
/// new distance once before handing over to this bounded window.
const FOLLOW_ROWS: usize = 80;

struct FollowMeasure {
    viewport: vorkui::Size<Pixels>,
    bottom: Pixels,
    window_size: vorkui::Size<Pixels>,
    rows: Vec<((usize, usize), f32)>,
    /// Regular chats only. Negative for spare height, positive for scrollable
    /// height in the measured tail. The first frame uses the list's own offset.
    overflow: f32,
}
impl FollowMeasure {
    fn slack(&self) -> f32 {
        (-self.overflow).max(0.)
    }
    fn resized_from(&self, previous: &Self) -> bool {
        self.viewport.width != previous.viewport.width || self.window_size != previous.window_size
    }
    /// Compare the suffix below a surviving row, which anchors the glide.
    /// The composer's height moves that anchor too. Window resizing and changes
    /// to wrapping start a fresh baseline; internal vertical layout joins the glide.
    fn shift_from(&self, previous: &Self) -> f32 {
        if self.resized_from(previous) {
            return 0.;
        }
        let common = self.rows.iter().enumerate().find_map(|(next, (key, _))| {
            previous
                .rows
                .iter()
                .position(|(old, _)| old == key)
                .map(|old| (next, old))
        });
        let (next, old) = match common {
            Some(indices) => indices,
            None if self.rows.is_empty() || previous.rows.is_empty() => (0, 0),
            None => return 0.,
        };
        // Once the entire chat fits, its scroll position is zero. After a
        // large collapse the only surviving visible row may be the footer,
        // whose movement alone would send the glide in the wrong direction.
        if self.overflow < 0. {
            return -previous.overflow.max(0.);
        }
        self.rows[next..]
            .iter()
            .map(|(_, height)| height)
            .sum::<f32>()
            - previous.rows[old..]
                .iter()
                .map(|(_, height)| height)
                .sum::<f32>()
            - previous.slack()
            - f32::from(self.bottom - previous.bottom)
    }
}
impl Follow {
    /// stepFollowSpring: advance over `frames` and return the distance left.
    fn step(
        &mut self,
        mut offset: f32,
        grew: f32,
        mut frames: f32,
        sample_frames: f32,
        max_speed: f32,
    ) -> f32 {
        if grew < -1. {
            self.growth = 0.;
        } else {
            let observed = max_speed.min(grew.max(0.) / sample_frames.max(0.25));
            self.growth += 0.12 * (observed - self.growth);
        }
        let lead = (self.growth * 9.).min(32.);
        let mut velocity = self.velocity;
        while frames > 0. && offset > 0. {
            let h = frames.min(1.);
            frames -= h;
            let diff = (offset - lead).max(0.);
            velocity += h * ((0.7 * velocity + 0.05 * diff) / 1.25 - velocity);
            velocity = velocity.min(max_speed - self.growth);
            offset = (offset - (velocity + self.growth) * h).max(0.);
        }
        self.velocity = velocity;
        offset
    }
    fn add_shift(&mut self, shift: f32, viewport_height: f32, bot: bool) {
        let limit = (viewport_height * 0.75).max(0.);
        let offset = self.offset + shift;
        self.offset = if bot {
            offset.max(-limit)
        } else {
            offset.clamp(-limit, limit)
        };
        self.grown += shift;
    }
    fn reset(&mut self) {
        let measured = self.measured.take();
        let until = self.until;
        *self = Self::default();
        self.measured = measured;
        self.until = until;
    }
    fn settle(&mut self, now: Instant) {
        let (velocity, growth) = (self.velocity, self.growth);
        self.reset();
        self.velocity = velocity;
        self.growth = growth;
        self.last_frame = Some(now);
        self.last_step = Some(now);
        self.settled_at = Some(now);
    }
}

/// The first row of the prompt block that opens `turn`.
pub(crate) fn prompt_start(source: &[Row], turn: usize) -> usize {
    let mut at = turn.min(source.len());
    while at > 0 && source[at - 1].is_prompt() {
        at -= 1;
    }
    at
}
/// groupBotChatTurns: the turn a completion run at `turn` continues, if any.
pub(crate) fn bot_continues(source: &[Row], turn: usize) -> Option<usize> {
    let last = turn.checked_sub(1)?;
    if !source.get(last).is_some_and(|r| r.is_prompt()) {
        return None;
    }
    let prompt = prompt_start(source, turn);
    if prompt == 0
        || source[prompt..turn].iter().any(|r| r.role != "bot-system")
        || peers::prompt_origin(&source[prompt..turn]).is_some()
        || assignment_origin(&source[prompt..turn]).is_some()
        || source[prompt - 1].is_prompt()
        || dates::bot_opens_stretch(source, prompt)
    {
        return None;
    }
    Some(
        source[..prompt]
            .iter()
            .rposition(|r| r.is_prompt())
            .map_or(0, |i| i + 1),
    )
}

fn assignment_origin(rows: &[Row]) -> Option<vorkspace_core::bot::tasks::AssignmentPresentation> {
    if !rows.first().is_some_and(|row| {
        row.role == "bot-system" && row.text.starts_with("<vorkspace_assignment>\n")
    }) {
        return None;
    }
    let text: String = rows.iter().map(|row| row.text.as_str()).collect();
    vorkspace_core::bot::tasks::assignment_presentation(&text).map(|(presentation, _)| presentation)
}

fn main_request_parts(prompt: &str) -> Option<(&str, Option<&str>)> {
    if !vorkspace_core::bot::peers::from_main(prompt) {
        return None;
    }
    let (origin, body) = vorkspace_core::bot::peers::presentation(prompt)?;
    if origin.answer {
        return None;
    }
    let details = vorkspace_core::bot::peers::assignment_details(prompt);
    Some((body, details))
}

fn main_request_text(body: &str, details: Option<&str>, expanded: bool) -> String {
    match details.filter(|_| expanded) {
        Some(details) => format!("{body}\n\nTechnical details\n{details}"),
        None => body.to_owned(),
    }
}

fn main_request_copy(prompt: &str) -> Option<String> {
    let (body, details) = main_request_parts(prompt)?;
    Some(match details {
        Some(details) => format!("{body}\n\n{details}"),
        None => body.to_owned(),
    })
}

fn main_report_summary(body: &str) -> String {
    let summary = vorkspace_core::bot::tasks::summary(body);
    let line = summary.lines().next().unwrap_or("Report received");
    // Use the same link labels as rendered Markdown. A file's absolute
    // destination can otherwise consume the whole collapsed summary.
    let plain = line
        .contains("](")
        .then(|| {
            use vorkspace_model::markdown_model::{Block, parse_full};
            let tree = parse_full(line);
            let Block::Paragraph { runs } = &tree.blocks.first()?.block else {
                return None;
            };
            Some(runs.iter().map(|r| r.text.as_str()).collect::<String>())
        })
        .flatten();
    let line = plain.as_deref().unwrap_or(line);
    match line.char_indices().nth(180) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.to_owned(),
    }
}
/// isEmojiOnlyMessage: up to three emoji, which read as a reaction.
pub(crate) fn is_emoji_only(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    let mut count = 0;
    for grapheme in text.trim().graphemes(true) {
        if grapheme.trim().is_empty() {
            continue;
        }
        let first = grapheme.chars().next().unwrap_or_default() as u32;
        let picture = matches!(first, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21AA)
            || grapheme.contains('\u{20E3}');
        count += 1;
        if !picture || count > 3 {
            return false;
        }
    }
    count > 0
}

pub struct TranscriptView {
    selection: selection::Selection,
    selection_focus: Option<vorkui::FocusHandle>,
    links: links::State,
    source: Arc<Vec<Row>>,
    source_bytes: usize,
    attachment_images: HashMap<String, vorkui::Entity<attachments::Photo>>,
    visuals: HashMap<usize, visuals::CachedVisual>,
    history_position: Option<history::HistoryPosition>,
    history_start: usize,
    history_loading: bool,
    history_requested: bool,
    pending_search: Option<(usize, String)>,
    storage_history: Option<history::StorageHistory>,
    prepared_parsers: HashMap<usize, MarkdownParser>,
    bot: bool,
    pub card_labels: bot_cards::Labels,
    bot_groups: std::cell::RefCell<HashMap<usize, usize>>,
    /// The Bot's look configuration and name, which sign its turns.
    bot_look: Option<(crate::avatar::BotLookConfig, SharedString)>,
    /// Roster looks by unique Bot name, for avatars on peer-message senders.
    peer_looks: HashMap<String, crate::avatar::BotLookConfig>,
    /// The turn whose actions show, and since when, as `.turn-actions-hover`.
    hovered_turn: Option<(usize, Instant)>,
    /// The prompt message whose copy action shows.
    hovered_prompt: Option<usize>,
    /// The prompt whose action strip the pointer is on. The strip hangs
    /// below the row's hitbox, so leaving the row must not hide it.
    hovered_prompt_actions: Option<usize>,
    /// Every hovered row and its turn. Entering the next row can arrive
    /// before leaving the last, so the turn is hovered while any row is.
    hover_rows: HashMap<(usize, usize), usize>,
    /// Messages entering the chat, by source start, as useBottomChatMotion.
    entrances: HashMap<usize, Instant>,
    /// The emoji a Bot answered a prompt with, by the prompt's start.
    reactions: HashMap<usize, (String, Option<Instant>)>,
    follow: Follow,
    /// A clock for the cards' spinners.
    /// One clock per frame for row motion. The list measures rows and the
    /// footer re-measures them; mixed times leave the spacer a few pixels
    /// short of a fast disclosure, so an anchored prompt bounces.
    frame_now: Instant,
    #[cfg(test)]
    fixed_animation_time: Option<Instant>,
    measurements: measurements::Measurements,
    messages: Vec<Message>,
    rows: Vec<UiRow>,
    streaming: bool,
    streaming_clock: Option<vorkui::Task<()>>,
    full_width: bool,
    /// Whether finished work stays open until the reader folds it.
    expand_work: bool,
    search_match: Option<(usize, String)>,
    highlights: highlights::Highlights,
    source_revision: u64,
    copied: Option<u64>,
    copied_response: Option<(usize, Instant)>,
    action_anchors: HashMap<(usize, &'static str), AnchorSlot>,
    hovered_action: Option<(usize, &'static str)>,
    pub target_action: Option<usize>,
    document: bool,
    /// Display name of the Bot that started this working session.
    pub assignment_owner: Option<SharedString>,
    pub file_source: crate::file_link::Origin,
    expanded: HashSet<usize>,
    todo_lists: Vec<vorkspace_core::tool::Todos>,
    pinned_todos: Option<usize>,
    tool_bodies: HashMap<usize, tools::CachedBody>,
    latest_tool: Option<usize>,
    tool_details: HashSet<usize>,
    /// Opened steps whose output is open too.
    tool_outputs: HashSet<usize>,
    /// Expanded prompts, reports and assignments by message start.
    expanded_prompts: HashSet<usize>,
    /// Collapsed user messages whose later chunks are hidden, by start.
    clamped_prompts: HashSet<usize>,
    work_folds: HashMap<usize, bool>,
    pending_live_rebuild: Option<usize>,
    live_start: usize,
    motions: HashMap<(usize, usize), Motion>,
    reflow: vorkspace_ui::reflow_motion::ReflowMotion,
    frame_scheduled: bool,
    visible: bool,
    viewport: Bounds<Pixels>,
    show_jump: bool,
    jump_anchor: crate::popover::AnchorSlot,
    scroll_bound: bool,
    fold_targets: HashMap<usize, Option<usize>>,
    pub turns: HashMap<usize, vorkspace_core::agent::TurnInfo>,
    #[cfg(test)]
    tooltip_text: std::cell::RefCell<Vec<vorkui::TextLayout>>,
    provider: String,
    model: String,
    active_provider_turn_id: Option<String>,
    started: Option<vorkspace_ui::clock::Instant>,
    elapsed: HashMap<usize, std::time::Duration>,
    pub list: ListState,
    pub rendered: usize,
    pub render_passes: usize,
    #[cfg(test)]
    rebuild_passes: usize,
}
impl Default for TranscriptView {
    fn default() -> Self {
        Self::new()
    }
}
impl TranscriptView {
    fn file_link_base(&self) -> Option<&str> {
        self.file_source.as_ref().map(|source| source.base.as_str())
    }
    /// Work folds once its turn is over, never while it is still changing.
    fn turn_is_live(&self, turn: usize) -> bool {
        self.streaming && turn >= self.live_start
    }
    pub(super) fn work_open(&self, turn: usize, expandable: bool) -> bool {
        expandable
            && self
                .work_folds
                .get(&turn)
                .copied()
                .unwrap_or(self.expand_work || self.turn_is_live(turn))
    }
    /// Opens a finished turn's work, as clicking its receipt does. For tests
    /// in other modules, which cannot reach the fold state.
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_work(&mut self, turn: usize, cx: &mut Context<Self>) {
        self.work_folds.insert(turn, true);
        self.rebuild(turn, cx);
    }
    /// Drive ordinary callbacks for projection-only tests with no window.
    /// VorkUI advancement also runs queued work, so it must be outside App borrows.
    #[cfg(test)]
    fn settle_animation_frames(view: &vorkui::Entity<Self>, cx: &mut vorkui::TestAppContext) {
        for _ in 0..3 {
            cx.executor()
                .advance_clock(std::time::Duration::from_secs(1));
            view.update(cx, |view, cx| view.animate_frame(cx));
        }
    }

    fn animation_now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = self.fixed_animation_time {
            return now;
        }
        Instant::now()
    }
    #[cfg(test)]
    pub(crate) fn bot_mode(&mut self, shape: &str, color: u32, name: &str) {
        self.bot_mode_with_look(
            crate::avatar::BotLookConfig::from_bot(&vorkspace_core::bot::Bot {
                shape: shape.into(),
                color,
                ..Default::default()
            }),
            name,
        );
    }
    pub fn bot_mode_with_look(&mut self, look: crate::avatar::BotLookConfig, name: &str) {
        self.bot_look = Some((look, name.to_owned().into()));
        if self.bot {
            return;
        }
        self.bot = true;
        // A short chat rests on the composer, like `justify-end`.
        self.list = ListState::new(self.rows.len() + 1, ListAlignment::Bottom, px(320.));
        self.list.follow_tail();
        self.scroll_bound = false;
    }
    pub fn reveal_search(&mut self, row: usize, query: &str, cx: &mut Context<Self>) {
        self.pending_search = None;
        if row < self.history_start {
            self.pending_search = Some((row, query.into()));
            self.load_older_history(cx);
            return;
        }
        let end = self.messages.partition_point(|m| m.start <= row);
        let (start, turn) = self.messages[..end]
            .last()
            .map_or((row, 0), |m| (m.start, m.run));
        self.search_match = Some((start, query.to_owned()));
        self.expanded.insert(start);
        self.expanded_prompts.insert(start);
        self.work_folds.insert(turn, true);
        self.list.pause_following_tail();
        self.rebuild(0, cx);
        let candidates = || {
            self.rows.iter().enumerate().filter(|(_, r)| {
                r.key.0 == start
                    && !matches!(r.body, Body::WorkLine { .. } | Body::BotHeader { .. })
            })
        };
        let matching = candidates()
            .find(|(_, r)| {
                let text = match &r.body {
                    Body::Markdown(md) => markdown::row_text(md),
                    Body::Plain(text) => text.to_string(),
                    Body::Interjection(note) => note.text.clone(),
                    Body::Tool { .. } => query.to_owned(),
                    _ => String::new(),
                };
                !vorkspace_core::search::literal_ranges(&text, query).is_empty()
            })
            .map(|(ix, _)| ix);
        if let Some(item_ix) = matching.or_else(|| candidates().next().map(|(ix, _)| ix)) {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            // Clear the Find bar, and show a little of what came before.
            self.list.scroll_by(px(-56.));
        }
        cx.notify();
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn search_match_row(&self) -> Option<usize> {
        self.search_match.as_ref().map(|(row, _)| *row)
    }
    pub fn clear_search_match(&mut self, cx: &mut Context<Self>) {
        self.pending_search = None;
        if self.search_match.take().is_some() {
            cx.notify();
        }
    }
    /// Reuse the parsed tool rows. Inspecting the context meter must not
    /// deserialize the transcript or cause a read of earlier history.
    pub fn last_compaction(&self) -> Option<u64> {
        self.rows.iter().rev().find_map(|row| {
            let Body::Tool(tool) = &row.body else {
                return None;
            };
            if !tool.is_compaction() || tool.state != vorkspace_core::tool::ToolState::Completed {
                return None;
            }
            self.source
                .get(self.messages.get(row.message)?.start)?
                .sent_at
        })
    }

    pub fn source_rows(&self) -> &[Row] {
        &self.source
    }
    /// A background reader only needs to share immutable rows while it runs.
    pub fn source_snapshot(&self) -> Arc<Vec<Row>> {
        self.source.clone()
    }
    pub fn document(text: String, cx: &mut Context<Self>) -> Self {
        let mut view = Self::new();
        view.document = true;
        view.set_document_text(text, cx);
        view
    }

    pub fn set_document_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.patch(
            0,
            vec![Row {
                role: "assistant".into(),
                text,
                first: true,
                sent_at: None,
            }],
            cx,
        );
    }

    pub fn active_turn(&self) -> Option<usize> {
        let start = self.live_start.min(self.source.len());
        let prompt = self.source[start..]
            .iter()
            .position(|row| row.first && row.is_prompt())?
            + start;
        Some(
            (prompt + 1..self.source.len())
                .find(|&at| self.source[at].first)
                .unwrap_or(self.source.len()),
        )
    }
    pub fn metrics(&mut self, metrics: vorkspace_core::agent::TurnMetrics) {
        let Some(turn) = self.active_turn() else {
            return;
        };
        self.turns.entry(turn).or_default().metrics = Some(metrics);
    }
    pub fn record_provider_turn(&mut self, id: String) {
        self.active_provider_turn_id = Some(id.clone());
        let Some(turn) = self.active_turn() else {
            return;
        };
        self.turns.entry(turn).or_default().provider_turn_id = Some(id);
    }

    // Rendering needs only a borrowed response. Own history only when an
    // explicit transfer leaves this view, never for each action-strip repaint.
    pub fn response_slices(&self, turn: usize) -> (&[Row], &[Row]) {
        let end = (turn..self.source.len())
            .find(|&i| self.source[i].is_prompt())
            .unwrap_or(self.source.len());
        let mut start = self.source[..turn.min(self.source.len())]
            .iter()
            .rposition(|r| r.is_prompt())
            .unwrap_or(turn);
        while start > 0 && !self.source[start].first {
            start -= 1;
        }
        (&self.source[start..end], &self.source[..end])
    }
    fn footer_ix(&self) -> usize {
        self.rows.len()
    }
    fn message_display_start(&self, index: usize) -> usize {
        self.messages[index..]
            .iter()
            .find_map(|message| message.display_start)
            .unwrap_or(self.rows.len())
    }
    /// The first row of the prompt block that opens `turn`.
    fn prompt_start(&self, turn: usize) -> usize {
        prompt_start(&self.source, turn)
    }
    fn chat_animating(&self) -> bool {
        !self.entrances.is_empty()
            || self.follow.offset.abs() >= 0.25
            || self.reactions.values().any(|(_, born)| born.is_some())
            || self
                .hovered_turn
                .is_some_and(|(_, since)| since.elapsed().as_secs_f32() < HOVER_FADE)
    }
    pub fn new() -> Self {
        Self {
            selection: Default::default(),
            selection_focus: None,
            links: Default::default(),
            source: Arc::default(),
            source_bytes: 0,
            attachment_images: HashMap::new(),
            visuals: HashMap::new(),
            history_position: None,
            history_start: 0,
            history_loading: false,
            history_requested: false,
            pending_search: None,
            storage_history: None,
            prepared_parsers: HashMap::new(),
            bot: false,
            card_labels: Default::default(),
            bot_groups: Default::default(),
            bot_look: None,
            peer_looks: HashMap::new(),
            hovered_turn: None,
            hovered_prompt: None,
            hovered_prompt_actions: None,
            hover_rows: HashMap::new(),
            entrances: HashMap::new(),
            reactions: HashMap::new(),
            follow: Follow::default(),
            frame_now: Instant::now(),
            #[cfg(test)]
            fixed_animation_time: None,
            measurements: Default::default(),
            messages: Vec::new(),
            rows: Vec::new(),
            streaming: false,
            streaming_clock: None,
            full_width: false,
            expand_work: false,
            search_match: None,
            highlights: highlights::Highlights::default(),
            source_revision: 0,
            copied: None,
            copied_response: None,
            action_anchors: HashMap::new(),
            hovered_action: None,
            target_action: None,
            document: false,
            assignment_owner: None,
            file_source: None,
            expanded: HashSet::new(),
            todo_lists: Vec::new(),
            pinned_todos: None,
            tool_bodies: HashMap::new(),
            latest_tool: None,
            tool_details: HashSet::new(),
            tool_outputs: HashSet::new(),
            expanded_prompts: HashSet::new(),
            clamped_prompts: HashSet::new(),
            work_folds: HashMap::new(),
            pending_live_rebuild: None,
            live_start: 0,
            motions: HashMap::new(),
            reflow: Default::default(),
            frame_scheduled: false,
            visible: true,
            viewport: Bounds::default(),
            show_jump: false,
            jump_anchor: Default::default(),
            scroll_bound: false,
            fold_targets: HashMap::new(),
            turns: HashMap::new(),
            #[cfg(test)]
            tooltip_text: Default::default(),
            provider: "codex".into(),
            model: "Codex".into(),
            active_provider_turn_id: None,
            started: None,
            elapsed: HashMap::new(),
            list: {
                // The trailing item holds the viewport's bottom padding and,
                // after a send, the unused part of the current turn's min-height.
                let list = ListState::new(1, ListAlignment::Top, px(320.));
                list.follow_tail();
                list
            },
            rendered: 0,
            render_passes: 0,
            #[cfg(test)]
            rebuild_passes: 0,
        }
    }
    pub fn apply_preferences(
        &mut self,
        p: &vorkspace_ui::preferences::Preferences,
        cx: &mut Context<Self>,
    ) {
        let full_width = p.full_width_chat();
        if self.full_width == full_width && self.expand_work == p.expand_work {
            return;
        }
        self.full_width = full_width;
        self.expand_work = p.expand_work;
        if self.visible {
            self.rebuild(0, cx);
        } else {
            // Keep source policy current, and refresh the retained rows once
            // when needed. A live answer cannot reuse its old layout prefix.
            self.pending_live_rebuild = Some(0);
            if let Some(last) = self.messages.last_mut() {
                last.stable_prose = 0;
            }
        }
    }
    pub fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.selection.hide();
        // Settled tabs retain their parsed rows, measured heights and scroll anchor.
        // A closing disclosure may have rows that must be dropped when it is hidden.
        let rebuild_from = self
            .motions
            .iter()
            .filter(|(_, motion)| !motion.opening)
            .map(|(key, _)| key.0)
            .min();
        if !self.motions.is_empty() {
            for (ix, row) in self.rows.iter().enumerate() {
                if self.motions.contains_key(&row.key) {
                    self.list.remeasure_items(ix..ix + 1);
                }
            }
        }
        self.entrances.clear();
        self.follow = Follow::default();
        self.visible = false;
        self.motions.clear();
        if let Some(start) = rebuild_from.filter(|_| !self.source.is_empty()) {
            self.rebuild(start.min(self.source.len() - 1), cx);
        }
        self.visible = visible;
        if !visible {
            self.tool_bodies.clear();
            self.highlights.pause();
        }
        self.sync_streaming_clock(cx);
        if visible {
            cx.notify();
        }
    }
    pub fn identity(&mut self, provider: &str, model: &str) {
        self.provider = provider.into();
        self.model = model.into();
        if self.streaming
            && let Some(turn) = self.active_turn()
        {
            let info = self.turns.entry(turn).or_default();
            info.provider = provider.into();
            info.model = model.into();
        }
    }
    /// Latest assistant message, including its virtualized continuation rows.
    pub fn notification_reply_body(&self) -> String {
        let Some(end) = self
            .source
            .iter()
            .rposition(|row| row.role == "assistant" && !row.text.trim().is_empty())
        else {
            return String::new();
        };
        let mut start = end;
        while start > 0 && !self.source[start].first && self.source[start - 1].role == "assistant" {
            start -= 1;
        }
        let mut text = String::new();
        for row in &self.source[start..=end] {
            text.push_str(&row.text);
            // A notification needs only the first paragraph and 240 code units.
            // Retain enough extra text to distinguish a 240-unit body from one
            // requiring the ellipsis, without cloning a giant reply.
            if text.encode_utf16().count() > 480 {
                break;
            }
        }
        vorkspace_core::response::clip_body(&text)
    }

    /// The list to pin: the current request's, until it is finished and answered.
    pub fn todos(&self) -> Option<&vorkspace_core::tool::Todos> {
        self.todo_lists
            .last()
            .filter(|list| list.is_current(&self.source) && (self.streaming || !list.finished()))
    }

    /// Every other list stays in the chat, at the row that last changed it.
    fn settled_todos(&self, at: usize) -> Option<&vorkspace_core::tool::Todos> {
        let pinned = self.todos().map(|list| list.changed_at);
        self.todo_lists
            .iter()
            .find(|list| list.changed_at == at && pinned != Some(at) && !list.items.is_empty())
    }

    /// The latest tool in the current turn, captioned like its row.
    pub fn activity(&self) -> Option<String> {
        let row = self.source.get(self.latest_tool?)?;
        let call: ToolCall = serde_json::from_str(&row.text).ok()?;
        if call.is_todo_list() {
            return None;
        }
        let (action, target) = call.summary();
        let target = target.rsplit('/').next().unwrap_or_default();
        Some(format!("{action} {target}").trim().to_owned())
    }

    /// Recompute only what the changed rows can affect. A list that leaves the
    /// pin joins the chat, so its row needs rebuilding too.
    fn track_progress(&mut self, start: usize, cx: &mut Context<Self>) -> usize {
        use vorkspace_core::tool::{Todos, is_todo_row};
        let changed = &self.source[start.min(self.source.len())..];
        let prompt = changed.iter().any(|row| row.first && row.is_prompt());
        let listed = changed.iter().any(is_todo_row);
        let tool = self
            .source
            .iter()
            .rposition(|row| row.is_prompt() || row.role == "tool")
            .filter(|&at| self.source[at].role == "tool");
        let moved = tool != self.latest_tool;
        self.latest_tool = tool;
        if listed || start == 0 {
            self.todo_lists = Todos::read(&self.source);
        }
        let pinned = self.todos().map(|list| list.changed_at);
        let unpinned = std::mem::replace(&mut self.pinned_todos, pinned);
        if moved || prompt || listed || unpinned != pinned {
            cx.emit(Progressed);
        }
        [Some(start), unpinned.filter(|_| unpinned != pinned)]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(start)
    }

    fn toggle(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.expanded.remove(&start) {
            self.expanded.insert(start);
        }
        self.list.pause_following_tail();
        self.rebuild(start, cx);
    }
    /// "Show more" opens a message in place, without a transition.
    fn toggle_prompt(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.expanded_prompts.remove(&start) {
            self.expanded_prompts.insert(start);
        }
        self.list.pause_following_tail();
        self.rebuild(start, cx);
    }
    /// Wrapped lines of a user message's text at the bubble's text width.
    fn prompt_lines(&self, text: &str, window: &Window) -> usize {
        let column = if self.full_width {
            self.viewport.size.width
        } else {
            self.viewport.size.width.min(px(COLUMN))
        };
        // Row padding (`pl-14 pr-4`), the bubble's 36rem cap and its `px-3`.
        let bubble = (column - px(72.)).min(px(576.));
        let text = SharedString::from(text.trim_end().to_owned());
        let run = vorkui::TextRun {
            len: text.len(),
            font: window.text_style().font(),
            color: Default::default(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        window
            .text_system()
            .shape_text(text, px(14.), &[run], Some(bubble - px(24.)), None)
            .map_or(0, |lines| {
                lines
                    .iter()
                    .map(|line| line.wrap_boundaries.len() + 1)
                    .sum()
            })
    }
}
impl vorkui::EventEmitter<ResponseRequest> for TranscriptView {}
impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_live_rebuild();
        if std::mem::take(&mut self.history_requested)
            && !self.list.is_following_tail()
            && self.list.logical_scroll_top().item_ix <= 2
        {
            self.load_older_history(cx);
        }
        if self.selection_focus.is_none() {
            self.selection_focus = Some(cx.focus_handle());
        }
        self.selection.begin_frame();
        self.frame_now = self.animation_now();
        self.begin_measurements(window);
        if !self.scroll_bound {
            self.scroll_bound = true;
            self.list
                // Read the final scroll geometry in our trailing layout probe.
                .set_scroll_handler(cx.listener(|this, _, _, cx| {
                    this.selection.clear();
                    this.history_requested = this.history_start > 0 || this.storage_has_older();
                    cx.notify()
                }));
        }
        self.update_follow(window, cx);
        self.rendered = 0;
        self.retain_visible_tools();
        self.render_passes += 1;
        let view = cx.entity().downgrade();
        let after = cx.entity().downgrade();
        div()
            .id("transcript")
            .key_context("TranscriptSelection")
            .track_focus(self.selection_focus.as_ref().unwrap())
            .on_action(cx.listener(Self::copy_selection))
            .on_action(cx.listener(Self::open_link_menu))
            .capture_any_mouse_down(cx.listener(
                |this, event: &vorkui::MouseDownEvent, window, cx| {
                    if event.button == vorkui::MouseButton::Right && this.links.open.is_none() {
                        window.focus(this.selection_focus.as_ref().unwrap(), cx);
                    }
                },
            ))
            .on_mouse_down(
                vorkui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.selection.clear_if_not_dragging();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event: &vorkui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.selection.active() {
                    this.selection.clear();
                    cx.notify();
                    cx.stop_propagation()
                }
            }))
            .on_mouse_move(cx.listener(Self::move_selection))
            .on_mouse_up(
                vorkui::MouseButton::Left,
                cx.listener(Self::finish_selection),
            )
            .on_mouse_up_out(
                vorkui::MouseButton::Left,
                cx.listener(Self::finish_selection),
            )
            .role(Role::Log)
            .aria_label(if self.document {
                "Document body"
            } else {
                "Conversation transcript"
            })
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if this.viewport != bounds {
                                let reflow = this.viewport.size.width != bounds.size.width;
                                // Byte anchors remain valid when the same text rewraps;
                                // only the floating menu and drag geometry are stale.
                                this.selection.hide_menu();
                                this.viewport = bounds;
                                if reflow {
                                    this.restore_reading_glyph(window, cx);
                                }
                                this.list
                                    .remeasure_items(this.footer_ix()..this.footer_ix() + 1);
                            }
                            let resized = this.update_follow_viewport(bounds, window);
                            // Refresh the row-height baseline after a real resize even
                            // when the chat is idle, ready for the next send.
                            this.schedule_frame(resized, window, cx);
                        });
                    },
                    |bounds, _, window, _| paint_edge_fade(bounds, true, window),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix: usize, window, cx| {
                        if ix == this.footer_ix() {
                            div().h(px(BOTTOM_INSET)).w_full().into_any_element()
                        } else {
                            let row = this.row(ix, window, cx);
                            this.reflow.wrap(this.rows[ix].key, row, this.follow.offset)
                        }
                    }),
                )
                .pt(px(TOP_INSET))
                .size_full(),
            )
            .child(
                canvas(
                    move |_, window, cx| {
                        let _ = after.update(cx, |this, cx| {
                            this.record_initial_tail(window);
                            this.selection.remember_reader(this.viewport, &this.list);
                            this.update_jump(cx);
                        });
                    },
                    |bounds, _, window, _| paint_edge_fade(bounds, false, window),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(self.selection_menu(cx))
            .child(self.link_overlays(cx))
            .when(self.show_jump, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(8.))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id("jump-to-bottom")
                                .child(self.jump_anchor.probe())
                                .role(Role::Button)
                                .aria_label("Scroll to bottom")
                                .relative()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .h(px(30.))
                                .px(px(10.))
                                .rounded_full()
                                .border_1()
                                .border_color(content(0.1))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(content(0.8))
                                .hover(|s| {
                                    s.text_color(content(1.))
                                        .bg(vorkspace_ui::fluid::hover(0.04))
                                })
                                .child(
                                    canvas(
                                        |_, _, _| {},
                                        |bounds, _, window, _| {
                                            window.paint_quad(
                                                vorkui::fill(bounds, content(0.04))
                                                    .corner_radii(bounds.size.height / 2.)
                                                    .effect(vorkui::render::backdrop_blur(
                                                        12. * window.scale_factor(),
                                                    )),
                                            );
                                        },
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full(),
                                )
                                .child(icon("arrow-down", 14.).text_color(content(0.5)))
                                .child("Scroll to bottom")
                                .on_mouse_down(vorkui::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation()
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.jump_to_bottom(cx))),
                        ),
                )
            })
    }
}

fn paint_edge_fade(bounds: Bounds<Pixels>, begin: bool, window: &mut Window) {
    crate::controls::paint_vertical_fade(bounds, begin, TOP_FADE, BOTTOM_INSET, window);
}

#[cfg(test)]
mod scroll_tests;

#[cfg(test)]
mod response_render_tests {
    use super::*;
    fn row(role: &str, text: &str, first: bool) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first,
            sent_at: None,
        }
    }

    #[test]
    fn response_slices_follow_mutations_and_continuations() {
        let mut view = TranscriptView::new();
        view.source = Arc::new(vec![
            row("user", "prompt", true),
            row("user", "prompt fragment", false),
            row("assistant", "answer", true),
            row("tool", "result", true),
            row("bot-system", "continue", true),
            row("assistant", "continued", true),
            row("user", "next", true),
            row("assistant", "latest", true),
        ]);
        for replacement in ["latest", "streamed replacement", ""] {
            Arc::make_mut(&mut view.source)[7].text = replacement.into();
            for (turn, start, end) in [(2, 0, 4), (5, 4, 6), (7, 6, 8)] {
                let (rows, through) = view.response_slices(turn);
                assert_eq!(rows, &view.source[start..end]);
                assert_eq!(through, &view.source[..end]);
                assert!(std::ptr::eq(rows.as_ptr(), view.source[start..].as_ptr()));
            }
        }
    }

    #[test]
    #[ignore = "explicit response construction CPU benchmark"]
    fn response_render_benchmark() {
        use std::{hint::black_box, time::Instant};
        let mut view = TranscriptView::new();
        view.source = Arc::new(
            (0..256)
                .map(|_| row("tool", &"x".repeat(128 * 1024), true))
                .chain([
                    row("user", "prompt", true),
                    row("assistant", "answer", true),
                ])
                .collect(),
        );
        for _ in 0..5 {
            let start = Instant::now();
            for _ in 0..30 {
                let (rows, history) = view.response_slices(257);
                let owned = (rows.to_vec(), history.to_vec());
                black_box(vorkspace_core::response::prose(&owned.0));
            }
            let baseline = start.elapsed();
            let start = Instant::now();
            for _ in 0..30 {
                let (rows, _) = view.response_slices(257);
                black_box(vorkspace_core::response::prose(rows));
            }
            eprintln!(
                "response history_bytes={} samples=30 baseline_us={} borrowed_us={}",
                256 * 128 * 1024,
                baseline.as_micros(),
                start.elapsed().as_micros()
            );
        }
    }
}
