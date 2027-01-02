//! Bounded in-memory text undo. A new draft or file starts a new history.
use super::*;
use std::time::{Duration, Instant};

struct Snapshot {
    text: SharedString,
    selection: Range<usize>,
    reversed: bool,
}

#[derive(Default)]
pub(super) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    typing: Option<(usize, Instant)>,
}

impl History {
    pub(super) fn break_typing(&mut self) {
        self.typing = None;
    }
}

impl Input {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            text: self.content.clone(),
            selection: self.selection.clone(),
            reversed: self.reversed,
        }
    }

    pub(super) fn record_edit(&mut self, range: &Range<usize>, text: &str, cx: &App) {
        if self.marked.is_some() || &self.content[range.clone()] == text {
            return;
        }
        let now = cx.background_executor().now();
        let typing = self.selection == *range
            && text.chars().take(2).count() == 1
            && !text.starts_with(char::is_control);
        let previous = self.history.typing.take();
        if typing {
            self.history.typing = Some((range.start + text.len(), now));
            if range.is_empty()
                && previous.is_some_and(|(end, time)| {
                    end == range.start && now.duration_since(time) < Duration::from_millis(750)
                })
            {
                return;
            }
        }
        let old = self.snapshot();
        let h = &mut self.history;
        h.redo.clear();
        h.undo.push(old);
        // Large files retain at least their most recent edit. A draft keeps a
        // smaller budget since several conversations can be open at once.
        let max_bytes = if self.code.is_some() {
            8 << 20
        } else {
            512 << 10
        };
        let mut bytes = 0;
        let keep = h
            .undo
            .iter()
            .rev()
            .take(100)
            .take_while(|snapshot| {
                bytes += snapshot.text.len();
                bytes <= max_bytes
            })
            .count()
            .max(1);
        h.undo.drain(..h.undo.len() - keep);
    }

    pub(super) fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.restore(false, cx);
    }

    pub(super) fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.restore(true, cx);
    }

    fn restore(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.read_only || self.is_composing() {
            return;
        }
        let current = self.snapshot();
        let h = &mut self.history;
        h.break_typing();
        let (source, target) = if redo {
            (&mut h.redo, &mut h.undo)
        } else {
            (&mut h.undo, &mut h.redo)
        };
        let Some(saved) = source.pop() else {
            return;
        };
        let previous = self
            .inline_commands
            .then(|| Command::leading(&self.content))
            .flatten();
        target.push(current);
        self.prompt_suggestion = None;
        self.content = saved.text;
        self.selection = saved.selection;
        self.reversed = saved.reversed;
        self.highlights.clear();
        self.command_removed(previous, cx);
        self.moved(cx);
        cx.emit(Changed);
    }
}
