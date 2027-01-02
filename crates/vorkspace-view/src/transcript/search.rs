//! Jump to a message without rebuilding already visible history. Keep one
//! compiled pattern for all the rows and code lines drawn while Find is open.
use super::*;

impl TranscriptView {
    fn searchable_rows(&self, start: usize) -> impl Iterator<Item = (usize, &UiRow)> {
        self.rows.iter().enumerate().filter(move |(_, row)| {
            row.key.0 == start
                && !matches!(row.body, Body::WorkLine { .. } | Body::BotHeader { .. })
        })
    }

    pub fn reveal_search(&mut self, row: usize, query: &str, cx: &mut Context<Self>) {
        self.pending_search = None;
        self.take_storage_search();
        if row < self.history_start {
            self.pending_search = Some((row, query.into()));
            self.load_older_history(cx);
            return;
        }
        let pattern = vorkspace_core::search::message_pattern(query);
        self.flush_live_rebuild();
        let end = self.messages.partition_point(|m| m.start <= row);
        let (start, turn, has_updates) = self.messages[..end]
            .last()
            .map_or((row, 0, false), |m| (m.start, m.run, m.earlier_updates > 0));
        self.list.pause_following_tail();
        self.remove_search_highlight();
        self.expanded.insert(start);
        let expanded = self.expanded_prompts.insert(start);
        if self.searchable_rows(start).next().is_none() {
            // Jump straight to the final heights. Otherwise the first layout
            // anchors the list above the hit as a long fold grows into view.
            let turn_end = self.messages[end..]
                .iter()
                .find(|message| message.run != turn)
                .map_or(self.source.len(), |message| message.start);
            self.work_folds.insert(turn, true);
            self.rebuild(turn.min(start), cx);
            self.motions
                .retain(|(at, _), motion| !motion.opening || !(turn..turn_end).contains(at));
        } else if expanded && (has_updates || self.source.get(start).is_some_and(Row::is_prompt)) {
            self.rebuild(start, cx);
            if has_updates {
                self.motions
                    .retain(|(at, _), motion| *at != start || !motion.opening);
            }
        }

        let matching = pattern.as_ref().and_then(|pattern| {
            self.searchable_rows(start).find(|(_, r)| match &r.body {
                Body::Markdown(md) => pattern.is_match(&markdown::row_text(md)),
                Body::Plain(text) => pattern.is_match(text),
                Body::Interjection(note) => pattern.is_match(&note.text),
                Body::Tool(_) => true,
                _ => false,
            })
        });
        let target = matching.or_else(|| self.searchable_rows(start).next());
        let mut tool_preview = None;
        if let Some((item_ix, row)) = target {
            if let Body::Tool(call) = &row.body
                && let Some(pattern) = &pattern
            {
                tool_preview = vorkspace_core::search::tool_excerpt(call, pattern).map(Into::into);
                self.list.remeasure_items(item_ix..item_ix + 1);
            }
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
            // Bot chats already clear the taller floating identity.
            if !self.bot {
                self.list.scroll_by(px(-56.));
            }
        }
        self.search_match = Some(SearchMatch {
            start,
            pattern,
            tool_preview,
        });
        cx.notify();
    }

    fn remove_search_highlight(&mut self) {
        if let Some(hit) = self.search_match.take()
            && hit.tool_preview.is_some()
            && let Some((ix, _)) = self.searchable_rows(hit.start).next()
        {
            self.list.remeasure_items(ix..ix + 1);
        }
    }

    pub(super) fn search_highlight(&self, start: usize) -> Option<(&regex::Regex, bool)> {
        let hit = self.search_match.as_ref()?;
        Some((hit.pattern.as_ref()?, hit.start == start))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn search_match_row(&self) -> Option<usize> {
        self.search_match.as_ref().map(|hit| hit.start)
    }

    pub fn clear_search_match(&mut self, cx: &mut Context<Self>) {
        self.pending_search = None;
        self.take_storage_search();
        if self.search_match.is_some() {
            self.remove_search_highlight();
            cx.notify();
        }
    }
}
