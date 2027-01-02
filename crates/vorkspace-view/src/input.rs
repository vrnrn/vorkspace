//! The compose box, small fields and source viewer share one selection and an
//! AppKit text client. Offsets in the buffer are always UTF-8 byte positions.
mod code;
mod command;
mod edit;
mod history;
#[cfg(test)]
mod native_input_tests;
mod navigation;
mod surface;

pub use command::{Command, CommandRemoved};
pub use navigation::*;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
use vorkspace_ui::theme::content;
use vorkui::Size;
use vorkui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, Hsla, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, SharedString, Style,
    TextAlign, TextRun, Window, WrappedLine, actions, div, fill, point, prelude::*, px, relative,
    rgb, size,
};

pub(crate) const ANNOTATION_LINE_HEIGHT: f32 = 1.3;
pub struct Changed;
pub struct Submitted;
impl EventEmitter<Changed> for Input {}
impl EventEmitter<Submitted> for Input {}

pub struct Input {
    pub content: SharedString,
    focus: FocusHandle,
    label: SharedString,
    placeholder: SharedString,
    prompt_suggestion: Option<SharedString>,
    hint_color: Hsla,
    ink: Option<Hsla>,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    dragging: bool,
    preferred_x: Option<Pixels>,
    single_line: bool,
    centered: bool,
    secondary_submit: bool,
    read_only: bool,
    max_chars: Option<usize>,
    min_height: f32,
    max_height: f32,
    height: f32,
    line_height: f32,
    font_size: f32,
    bounds: Option<Bounds<Pixels>>,
    lines: std::rc::Rc<Vec<WrappedLine>>,
    scroll_x: Pixels,
    scroll_y: Pixels,
    manual_scroll: bool,
    history: history::History,
    code: Option<code::Code>,
    inline_commands: bool,
    selected_command: Option<Command>,
    highlights: Vec<Range<usize>>,
}
impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl Input {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            content: SharedString::default(),
            label: "Message".into(),
            placeholder: "Ask or build...".into(),
            prompt_suggestion: None,
            hint_color: content(0.4),
            ink: None,
            selection: 0..0,
            reversed: false,
            marked: None,
            dragging: false,
            preferred_x: None,
            single_line: false,
            centered: false,
            secondary_submit: false,
            read_only: false,
            max_chars: None,
            min_height: 44.,
            max_height: 180.,
            height: 44.,
            line_height: 22.,
            font_size: 14.,
            bounds: None,
            lines: Default::default(),
            scroll_x: px(0.),
            scroll_y: px(0.),
            manual_scroll: false,
            history: Default::default(),
            code: None,
            inline_commands: false,
            selected_command: None,
            highlights: vec![],
        }
    }
    pub fn field(
        label: impl AsRef<str>,
        hint: impl AsRef<str>,
        hint_color: Hsla,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            label: label.as_ref().into(),
            placeholder: hint.as_ref().into(),
            hint_color,
            single_line: true,
            font_size: 13.,
            height: 20.,
            min_height: 20.,
            max_height: 20.,
            line_height: 20.,
            ..Self::new(cx)
        }
    }
    pub fn composer(cx: &mut Context<Self>) -> Self {
        let mut field = Self {
            min_height: 18.,
            height: 18.,
            line_height: 18.,
            font_size: 13.,
            ..Self::new(cx)
        };
        field.enable_inline_commands(cx);
        field
    }
    pub fn completion_token(&self) -> Option<vorkspace_core::composer::Token> {
        if self.is_composing() || !self.selection.is_empty() {
            return None;
        }
        vorkspace_core::composer::token_at(&self.content, self.cursor())
    }
    pub fn set_line_height(&mut self, height: f32) {
        self.line_height = height;
        if self.single_line {
            self.min_height = height;
            self.max_height = height;
            self.height = height;
        }
    }
    pub fn set_centered(&mut self) {
        self.centered = true;
    }
    pub fn set_placeholder(&mut self, text: impl AsRef<str>, cx: &mut Context<Self>) {
        if self.placeholder != text.as_ref() {
            self.placeholder = text.as_ref().into();
            cx.notify();
        }
    }
    pub fn suggest_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.content.is_empty()
            && !self.is_composing()
            && !self.read_only
            && !text.trim().is_empty()
        {
            self.prompt_suggestion = Some(text.into());
            cx.notify();
        }
    }
    pub fn dismiss_prompt_suggestion(&mut self, cx: &mut Context<Self>) {
        if self.prompt_suggestion.take().is_some() {
            cx.notify();
        }
    }
    pub fn search(cx: &mut Context<Self>) -> Self {
        Self::field("Search", "Search", content(0.4), cx)
    }
    pub fn multiline_field(label: &str, hint: &str, cx: &mut Context<Self>) -> Self {
        Self {
            label: label.into(),
            placeholder: hint.into(),
            secondary_submit: true,
            font_size: 13.,
            line_height: 20.,
            min_height: 80.,
            height: 80.,
            max_height: 180.,
            ..Self::new(cx)
        }
    }
    pub fn habit_instructions(cx: &mut Context<Self>) -> Self {
        Self {
            max_height: 300.,
            ..Self::multiline_field("Instructions", "What should this Bot do?", cx)
        }
    }
    pub fn markdown_editor(label: &str, cx: &mut Context<Self>) -> Self {
        Self {
            min_height: 160.,
            height: 160.,
            max_height: 400.,
            ..Self::multiline_field(label, label, cx)
        }
    }
    pub fn memory_fact(label: &str, cx: &mut Context<Self>) -> Self {
        Self {
            min_height: 40.,
            height: 40.,
            max_height: 100.,
            secondary_submit: false,
            ..Self::multiline_field(label, label, cx)
        }
    }
    pub fn bot_composer(&mut self, name: &str, cx: &mut Context<Self>) {
        self.label = format!("Message {name}").into();
        self.placeholder = self.label.clone();
        cx.notify();
    }
    pub fn set_font_size(&mut self, points: f32) {
        self.font_size = points;
    }
    pub(crate) fn set_annotation_metrics(&mut self, points: f32) {
        self.font_size = points;
        self.line_height = points * ANNOTATION_LINE_HEIGHT;
        self.min_height = self.line_height;
        self.max_height = self.line_height;
        self.height = self.line_height;
    }
    /// The caret and hint on a surface where the theme's ink would not show.
    pub fn set_ink(&mut self, ink: Hsla) {
        self.ink = Some(ink);
    }
    pub fn set_max_chars(&mut self, limit: usize) {
        self.max_chars = Some(limit);
    }
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }
    pub fn highlight_composer_tokens(&mut self, ranges: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if ranges != self.highlights {
            self.highlights = ranges;
            cx.notify();
        }
    }
    pub fn is_composing(&self) -> bool {
        self.marked.is_some()
    }
    pub(crate) fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }
    pub fn selection_dragging(&self) -> bool {
        self.dragging
    }
    fn line_height(&self) -> Pixels {
        px(self.line_height)
    }
    fn text_color(&self, hint: bool, ink: Hsla) -> Hsla {
        if hint {
            self.ink.map_or_else(
                || content(self.hint_color.a),
                |ink| ink.opacity(self.hint_color.a),
            )
        } else {
            ink
        }
    }
    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.prompt_suggestion = None;
        let changed = self.content != text.as_str();
        self.history = Default::default();
        self.content = text.into();
        let end = self.content.len();
        self.selection = end..end;
        self.reversed = false;
        self.marked = None;
        self.manual_scroll = false;
        self.preferred_x = None;
        self.scroll_x = px(0.);
        self.scroll_y = px(0.);
        self.lines = Default::default();
        self.highlights.clear();
        self.code_changed();
        if changed {
            cx.emit(Changed);
        }
        cx.notify();
    }
    pub fn take(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if self.is_composing() || self.read_only {
            return None;
        }
        let text = self.content.to_string();
        self.set_text(String::new(), cx);
        Some(text)
    }
}
