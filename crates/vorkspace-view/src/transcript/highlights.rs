//! One parser per visible transcript. Keep the old colors while extending a fence.
use super::*;
use crate::syntax::{HighlightStream, HighlightedDocument, MAX_SOURCE_BYTES};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Highlights {
    colors: HashMap<u64, Option<HighlightedDocument>>,
    order: VecDeque<(u64, usize)>,
    pub(super) bytes: usize,
    queued: VecDeque<Arc<Fence>>,
    active: Option<u64>,
    prefix: Option<Arc<Fence>>,
    cursor: Option<HighlightStream>,
}

impl Highlights {
    pub(super) fn pause(&mut self) {
        self.end_stream();
        self.queued.clear();
    }

    pub(super) fn end_stream(&mut self) {
        self.prefix = None;
        self.cursor = None;
    }

    fn extending(&self, fence: &Fence) -> Option<u64> {
        self.prefix
            .as_ref()
            .filter(|old| fence.extends(old))
            .map(|old| old.key)
    }

    pub(super) fn get(&self, fence: &Fence) -> Option<&HighlightedDocument> {
        self.colors
            .get(&fence.key)
            .or_else(|| self.colors.get(&self.extending(fence)?))
            .and_then(Option::as_ref)
    }

    fn enqueue(&mut self, fence: &Arc<Fence>) -> bool {
        if self.active == Some(fence.key)
            || self.colors.contains_key(&fence.key)
            || self.queued.iter().any(|old| old.key == fence.key)
        {
            return false;
        }
        self.queued.retain(|old| !fence.extends(old));
        if self.queued.len() == 8 {
            return false;
        }
        self.queued.push_back(fence.clone());
        self.active.is_none()
    }

    fn remove(&mut self, index: usize) -> Option<HighlightedDocument> {
        let (key, bytes) = self.order.remove(index)?;
        self.bytes -= bytes;
        if self.prefix.as_ref().is_some_and(|old| old.key == key) {
            self.end_stream();
        }
        self.colors.remove(&key).flatten()
    }

    fn finish(
        &mut self,
        fence: Arc<Fence>,
        previous: Option<(u64, usize)>,
        tail: Option<HighlightedDocument>,
        stream: Option<HighlightStream>,
    ) {
        self.active = None;
        let result = tail.map(|tail| {
            let Some((old, lines)) = previous else {
                return tail;
            };
            // A prefix stays cached through the one parse that can replace it.
            let index = self
                .order
                .iter()
                .position(|(key, _)| *key == old)
                .expect("cached prefix");
            let mut doc = self.remove(index).expect("highlighted prefix");
            doc.replace_tail(lines, tail);
            doc
        });
        let bytes = if result.is_some() {
            fence.highlight_source().len()
        } else {
            0
        };
        while !self.order.is_empty()
            && (self.order.len() >= 100 || self.bytes + bytes > MAX_SOURCE_BYTES)
        {
            self.remove(0);
        }
        self.order.push_back((fence.key, bytes));
        self.bytes += bytes;
        if result.is_some() && stream.is_some() {
            self.prefix = Some(fence.clone());
            self.cursor = stream;
        }
        self.colors.insert(fence.key, result);
    }
}

impl TranscriptView {
    pub(super) fn reset_source_cache(&mut self) {
        // History loads and parsers both refer to the previous source.
        self.source_revision = self.source_revision.wrapping_add(1);
        self.highlights = Highlights::default();
        self.tool_bodies.clear();
    }

    pub(super) fn highlight(&mut self, fence: &Arc<Fence>, cx: &mut Context<Self>) {
        if self.visible && self.highlights.enqueue(fence) {
            self.pump_highlights(cx);
        }
    }

    fn pump_highlights(&mut self, cx: &mut Context<Self>) {
        let cache = &mut self.highlights;
        let Some(fence) = cache.queued.pop_front() else {
            return;
        };
        cache.active = Some(fence.key);
        let revision = self.source_revision;
        let bytes = fence.highlight_source().len();
        let growing = self.streaming && fence.growing;
        let reuse = cache
            .extending(&fence)
            .and_then(|key| cache.cursor.take().map(|cursor| (key, cursor)));
        let previous = reuse.as_ref().map(|(key, cursor)| (*key, cursor.lines));
        cx.spawn(async move |this, cx| {
            let mut stream = reuse.map(|(_, cursor)| cursor).or_else(|| {
                if growing && bytes <= MAX_SOURCE_BYTES {
                    HighlightStream::start(fence.language.clone())
                } else {
                    None
                }
            });
            let tail = if let Some(stream) = &mut stream {
                stream.update(fence.code.clone(), bytes).await
            } else {
                let source = fence.clone();
                cx.background_executor()
                    .spawn(async move {
                        crate::syntax::highlight(source.highlight_source(), &source.language)
                    })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                if this.source_revision != revision {
                    return;
                }
                let stream = stream.filter(|_| growing && this.streaming && this.visible);
                this.highlights.finish(fence, previous, tail, stream);
                if this.visible {
                    this.pump_highlights(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
