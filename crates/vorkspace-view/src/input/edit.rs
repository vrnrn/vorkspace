use super::*;

/// AppKit can request a position between the halves of a surrogate. Report
/// the actual text range we used, including any clipping to a scalar boundary.
fn byte_index(text: &str, units: usize) -> usize {
    if units >= text.len() {
        return text.len();
    }
    let mut left = units;
    for (i, c) in text.char_indices() {
        if left < c.len_utf16() {
            return i;
        }
        left -= c.len_utf16();
    }
    text.len()
}
fn byte_range(text: &str, units: Range<usize>) -> Range<usize> {
    let start = byte_index(text, units.start);
    start..start + byte_index(&text[start..], units.len())
}
impl Input {
    pub(super) fn clip_offset(&self, byte: usize) -> usize {
        self.content.floor_char_boundary(byte)
    }
    pub(super) fn clip_range(&self, bytes: Range<usize>) -> Range<usize> {
        self.clip_offset(bytes.start)..self.clip_offset(bytes.end.max(bytes.start))
    }
    pub(super) fn range16(&self, bytes: Range<usize>) -> Range<usize> {
        let range = self.clip_range(bytes);
        let start = self.content[..range.start].encode_utf16().count();
        start..start + self.content[range].encode_utf16().count()
    }
    pub fn selection_utf16(&self) -> Range<usize> {
        self.range16(self.selection.clone())
    }
    pub fn select_utf16(&mut self, units: Range<usize>, cx: &mut Context<Self>) {
        self.select_range(byte_range(&self.content, units), cx);
    }
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let range = self.clip_range(range);
        self.unfold_range(&range);
        self.reversed = false;
        self.selection = range;
        self.moved(cx);
    }
    pub(super) fn moved(&mut self, cx: &mut Context<Self>) {
        self.history.break_typing();
        self.preferred_x = None;
        self.manual_scroll = false;
        self.reveal_code();
        cx.notify();
    }
    pub fn replace_completion(
        &mut self,
        range: Range<usize>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_composing() || self.clip_range(range.clone()) != range {
            return;
        }
        self.replace_text_in_range(Some(self.range16(range)), text, w, cx);
    }
    pub(super) fn apply_replacement(
        &mut self,
        range: &Range<usize>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.read_only {
            return None;
        }
        let cleaned;
        let mut text = if self.single_line && text.contains(['\n', '\r']) {
            cleaned = text.replace("\r\n", " ").replace(['\n', '\r'], " ");
            cleaned.as_str()
        } else {
            text
        };
        if let Some(limit) = self.max_chars {
            let keep = self.content[..range.start].encode_utf16().count()
                + self.content[range.end..].encode_utf16().count();
            text = &text[..byte_index(text, limit.saturating_sub(keep))];
        }
        self.prompt_suggestion = None;
        self.record_edit(range, text, cx);
        let previous = self
            .inline_commands
            .then(|| Command::leading(&self.content))
            .flatten();
        let mut next = String::with_capacity(self.content.len() - range.len() + text.len());
        next.push_str(&self.content[..range.start]);
        next.push_str(text);
        let end = next.len();
        next.push_str(&self.content[range.end..]);
        self.content = next.into();
        self.highlights.clear();
        self.command_removed(previous, cx);
        self.manual_scroll = false;
        self.preferred_x = None;
        Some(end)
    }
    fn replacement(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|r| byte_range(&self.content, r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone())
    }
}
impl EntityInputHandler for Input {
    fn selected_text_range(
        &self,
        ignore_disabled: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<vorkui::Selection> {
        (!self.read_only || ignore_disabled).then(|| vorkui::Selection {
            range: self.selection_utf16(),
            reversed: self.reversed,
        })
    }
    fn marked_text_range(&self) -> Option<Range<usize>> {
        self.marked.clone().map(|range| self.range16(range))
    }
    fn unmark_text(&mut self, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            cx.emit(Changed);
            cx.notify();
        }
    }
    fn text_for_range(&self, range: Range<usize>) -> Option<(String, Range<usize>)> {
        let bytes = byte_range(&self.content, range);
        Some((self.content[bytes.clone()].to_string(), self.range16(bytes)))
    }
    fn bounds_for_range(&self, range: Range<usize>, field: Bounds<Pixels>) -> Bounds<Pixels> {
        self.range_bounds(byte_range(&self.content, range), field)
    }
    fn character_index_for_point(&self, p: Point<Pixels>) -> usize {
        self.content[..self.mouse_index(p)].encode_utf16().count()
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bytes = self.replacement(range);
        if let Some(end) = self.apply_replacement(&bytes, text, cx) {
            self.selection = end..end;
            self.reversed = false;
            self.marked = None;
            cx.emit(Changed);
            cx.notify();
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selection: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bytes = self.replacement(range);
        // All marked replacements, including the final commit, are one edit.
        self.history.break_typing();
        if let Some(end) = self.apply_replacement(&bytes, text, cx) {
            self.history.break_typing();
            let start = bytes.start;
            self.marked = (start < end).then_some(start..end);
            self.selection = selection.map_or(end..end, |r| {
                let relative = byte_range(&self.content[start..end], r);
                start + relative.start..start + relative.end
            });
            self.reversed = false;
            cx.emit(Changed);
            cx.notify();
        }
    }
}
