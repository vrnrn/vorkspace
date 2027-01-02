use super::*;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

actions!(
    input,
    [
        SelectLineStart,
        SelectLineEnd,
        Copy,
        Cut,
        Paste,
        SelectAll,
        Undo,
        Redo,
        Submit,
        Newline,
        Up,
        Down,
        Right,
        Left,
        Backspace,
        Delete,
        FoldCode,
        UnfoldCode,
        FoldAll,
        UnfoldAll,
    ]
);

pub fn bind(cx: &mut App) {
    let input = Some("Input");
    cx.bind_keys([
        KeyBinding::new("cmd-c", Copy, input),
        KeyBinding::new("cmd-x", Cut, input),
        KeyBinding::new("cmd-v", Paste, input),
        KeyBinding::new("cmd-a", SelectAll, input),
        KeyBinding::new("cmd-z", Undo, input),
        KeyBinding::new("cmd-shift-z", Redo, input),
        KeyBinding::new("enter", Submit, input),
        KeyBinding::new("shift-enter", Newline, input),
        KeyBinding::new("alt-enter", Newline, input),
        KeyBinding::new("cmd-shift-left", SelectLineStart, input),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, input),
        KeyBinding::new("left", Left, input),
        KeyBinding::new("right", Right, input),
        KeyBinding::new("up", Up, input),
        KeyBinding::new("down", Down, input),
        KeyBinding::new("backspace", Backspace, input),
        KeyBinding::new("delete", Delete, input),
        KeyBinding::new("cmd-alt-[", FoldCode, input),
        KeyBinding::new("cmd-alt-]", UnfoldCode, input),
        KeyBinding::new("cmd-alt-shift-[", FoldAll, input),
        KeyBinding::new("cmd-alt-shift-]", UnfoldAll, input),
    ]);
}
impl Input {
    pub(super) fn events(&self, cx: &mut Context<Self>) -> vorkui::Div {
        div()
            .key_context("Input")
            .track_focus(&self.focus)
            .when(self.prompt_suggestion.is_some(), |d| {
                d.capture_key_down(cx.listener(Self::prompt_suggestion_key))
            })
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .when(self.code.is_none(), |d| {
                d.on_action(cx.listener(Self::cut))
                    .on_action(cx.listener(Self::paste))
                    .on_action(cx.listener(Self::undo))
                    .on_action(cx.listener(Self::redo))
                    .on_action(cx.listener(Self::backspace))
                    .on_action(cx.listener(Self::delete))
                    .on_action(cx.listener(|i, _: &Newline, w, cx| i.newline(w, cx)))
                    .on_action(cx.listener(Self::submit))
            })
            .on_action(cx.listener(|i, _: &SelectLineStart, _, cx| i.select_to_edge(false, cx)))
            .on_action(cx.listener(|i, _: &SelectLineEnd, _, cx| i.select_to_edge(true, cx)))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(|i, _: &Left, _, cx| i.horizontal(false, cx)))
            .on_action(cx.listener(|i, _: &Up, _, cx| i.vertical(false, false, cx)))
            .on_action(cx.listener(|i, _: &Down, _, cx| i.vertical(true, false, cx)))
            .on_action(cx.listener(Self::fold))
            .on_action(cx.listener(Self::unfold))
            .on_action(cx.listener(Self::fold_all))
            .on_action(cx.listener(Self::unfold_all))
            .on_key_down(cx.listener(Self::modified_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_scroll_wheel(cx.listener(Self::scroll))
    }
    fn prompt_suggestion_key(
        &mut self,
        event: &vorkui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.keystroke.modifiers.none() || self.is_composing() || !self.content.is_empty() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if matches!(key, "tab" | "right" | "escape")
            && let Some(text) = self.prompt_suggestion.take()
        {
            if key == "escape" {
                cx.notify();
            } else {
                self.replace_completion(0..0, &text, w, cx);
            }
            cx.stop_propagation();
        }
    }

    fn press(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        if self.code_scrollbar_down(event, cx) || self.code_fold_down(event, cx) {
            return;
        }
        let at = self.mouse_index(event.position);
        self.dragging = true;
        match event.click_count {
            2 => {
                let word = self
                    .content
                    .split_word_bound_indices()
                    .find(|(start, s)| at < start + s.len());
                if let Some((start, text)) = word {
                    self.select_range(start..start + text.len(), cx);
                }
            }
            3.. => {
                let start = self.content[..at].rfind('\n').map_or(0, |p| p + 1);
                let end = self.content[at..]
                    .find('\n')
                    .map_or(self.content.len(), |p| at + p + 1);
                self.select_range(start..end, cx);
            }
            _ => self.navigate(at, event.modifiers.shift, cx),
        }
    }
    fn drag(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.code_scrollbar_move(e, cx) {
            return;
        }
        if self.dragging && e.dragging() {
            self.navigate(self.mouse_index(e.position), true, cx);
        }
    }
    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            self.dragging = false;
            cx.notify();
        }
        self.code_scrollbar_up();
    }
    fn scroll(&mut self, event: &vorkui::ScrollWheelEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.code.is_some() {
            self.code_scroll(event, w, cx);
            return;
        }
        let Some(bounds) = self.bounds else {
            return;
        };
        let height = self
            .lines
            .iter()
            .fold(px(0.), |h, l| h + l.size(self.line_height()).height);
        let y = (self.scroll_y - event.delta.pixel_delta(self.line_height()).y)
            .clamp(px(0.), (height - bounds.size.height).max(px(0.)));
        if self.scroll_y != y {
            self.scroll_y = y;
            self.manual_scroll = true;
            cx.stop_propagation();
            cx.notify();
        }
    }
    fn submit(&mut self, _: &Submit, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_composing() {
            cx.propagate();
            return;
        }
        if self.read_only {
            return;
        }
        if self.secondary_submit {
            self.newline(w, cx);
        } else {
            cx.emit(Submitted);
        }
    }
    fn newline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.single_line || self.is_composing() {
            cx.propagate();
            return;
        }
        self.replace_text_in_range(
            None, "
", w, cx,
        );
    }
    pub(super) fn paste(&mut self, _: &Paste, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &value, w, cx);
        }
    }
    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            cx.propagate();
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.content[self.selection.clone()].to_owned(),
        ));
    }
    fn cut(&mut self, _: &Cut, w: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, w, cx);
        if !self.selection.is_empty() {
            self.replace_text_in_range(None, "", w, cx);
        }
    }
    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_range(0..self.content.len(), cx);
    }
    pub(super) fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.navigate(at, false, cx);
    }
    fn navigate(&mut self, at: usize, extend: bool, cx: &mut Context<Self>) {
        let at = self.clip_offset(at);
        let origin = if !extend {
            at
        } else if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.selection = origin.min(at)..origin.max(at);
        self.reversed = at < origin;
        self.moved(cx);
    }
    pub(super) fn next(&self, at: usize) -> usize {
        self.folded_boundary(at, false)
            .or_else(|| {
                GraphemeCursor::new(at, self.content.len(), true)
                    .next_boundary(&self.content, 0)
                    .ok()
                    .flatten()
            })
            .unwrap_or(self.content.len())
    }
    fn previous(&self, at: usize) -> usize {
        self.folded_boundary(at, true)
            .or_else(|| {
                GraphemeCursor::new(at, self.content.len(), true)
                    .prev_boundary(&self.content, 0)
                    .ok()
                    .flatten()
            })
            .unwrap_or(0)
    }
    fn adjacent(&self, forward: bool) -> usize {
        if forward {
            self.next(self.cursor())
        } else {
            self.previous(self.cursor())
        }
    }
    fn horizontal(&mut self, forward: bool, cx: &mut Context<Self>) {
        let dest = if self.selection.is_empty() {
            self.adjacent(forward)
        } else if forward {
            self.selection.end
        } else {
            self.selection.start
        };
        self.move_to(dest, cx);
    }
    pub(super) fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        self.horizontal(true, cx);
    }
    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        if self.single_line {
            cx.propagate();
            return;
        }
        let p = self.position(self.cursor());
        let x = self.preferred_x.unwrap_or(p.x);
        let dest = if self.code.is_some() {
            self.code_vertical(down)
        } else if !down && p.y == px(0.) {
            0
        } else {
            self.index(point(
                x,
                if down {
                    p.y + self.line_height()
                } else {
                    p.y - self.line_height()
                },
            ))
        };
        self.navigate(dest, extend, cx);
        self.preferred_x = Some(x);
    }
    fn remove(&mut self, dest: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if self.is_composing() {
            cx.propagate();
            return;
        }
        if self.selection.is_empty() {
            let at = self.cursor();
            if at == dest {
                return;
            }
            self.selection = at.min(dest)..at.max(dest);
        }
        self.replace_text_in_range(None, "", w, cx);
    }
    pub(super) fn backspace(&mut self, _: &Backspace, w: &mut Window, cx: &mut Context<Self>) {
        if self.inline_commands
            && self.selection == (0..0)
            && self.selected_command.is_some()
            && Command::leading(&self.content).is_none()
        {
            cx.emit(CommandRemoved);
            return;
        }
        self.remove(self.adjacent(false), w, cx);
    }
    pub(super) fn delete(&mut self, _: &Delete, w: &mut Window, cx: &mut Context<Self>) {
        self.remove(self.adjacent(true), w, cx);
    }
    fn word_boundary(&self, forward: bool) -> usize {
        let at = self.cursor();
        if forward {
            self.content[at..]
                .unicode_word_indices()
                .next()
                .map_or(self.content.len(), |(p, s)| at + p + s.len())
        } else {
            self.content[..at]
                .unicode_word_indices()
                .next_back()
                .map_or(0, |(p, _)| p)
        }
    }
    fn line_edge(&self, forward: bool) -> usize {
        let y = self.position(self.cursor()).y;
        self.index(point(if forward { px(f32::MAX) } else { px(0.) }, y))
    }
    fn select_to_edge(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.content.is_empty() {
            cx.propagate();
            return;
        }
        self.navigate(self.line_edge(forward), true, cx);
    }
    fn modified_key(
        &mut self,
        event: &vorkui::KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_composing() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        match key {
            "left" | "right" | "backspace" | "delete" | "home" | "end" => {
                let forward = matches!(key, "right" | "delete" | "end");
                let at = if m.platform || matches!(key, "home" | "end") {
                    self.line_edge(forward)
                } else if m.alt {
                    self.word_boundary(forward)
                } else {
                    self.adjacent(forward)
                };
                if matches!(key, "backspace" | "delete") {
                    self.remove(at, w, cx);
                } else {
                    self.navigate(at, m.shift, cx);
                }
            }
            "up" | "down" => {
                let down = key == "down";
                if m.platform {
                    self.navigate(if down { self.content.len() } else { 0 }, m.shift, cx);
                } else {
                    self.vertical(down, m.shift, cx);
                }
            }
            "enter"
                if m.platform
                    && self.secondary_submit
                    && self.code.is_none()
                    && !self.read_only =>
            {
                cx.emit(Submitted)
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}
