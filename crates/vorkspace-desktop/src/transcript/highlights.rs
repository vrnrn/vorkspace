//! Visible code fences share one in-flight parse per transcript.
use super::*;

impl TranscriptView {
    pub(super) fn pause_highlights(&mut self) {
        self.highlight_cursor = None;
        self.highlight_prefix = None;
        for queued in self.highlight_queue.drain(..) {
            self.highlighting.remove(&queued.key);
        }
    }

    pub(super) fn reset_highlights(&mut self) {
        // In-flight syntax work and history loads refer to the previous source.
        self.highlight_epoch = self.highlight_epoch.wrapping_add(1);
        self.pause_highlights();
        self.highlights = HashMap::new();
        self.highlighting = HashSet::new();
        self.highlight_order = VecDeque::new();
        self.highlight_active = false;
        self.highlight_bytes = 0;
    }

    pub(super) fn highlight(&mut self, fence: &Arc<Fence>, cx: &mut Context<Self>) {
        if !self.visible
            || self.highlights.contains_key(&fence.key)
            || self.highlighting.contains(&fence.key)
        {
            return;
        }
        // Replace an obsolete queued version of a growing fence before it starts.
        self.highlight_queue.retain(|queued| {
            let obsolete = fence.extends(queued);
            if obsolete {
                self.highlighting.remove(&queued.key);
            }
            !obsolete
        });
        if self.highlight_queue.len() >= 8 {
            return;
        }
        self.highlighting.insert(fence.key);
        self.highlight_queue.push_back(fence.clone());
        self.pump_highlights(cx);
    }
    fn pump_highlights(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.highlight_active {
            return;
        }
        let Some(fence) = self.highlight_queue.pop_front() else {
            return;
        };
        self.highlight_active = true;
        let epoch = self.highlight_epoch;
        let key = fence.key;
        let bytes = fence.highlight_source().len();
        let growing = self.streaming && fence.growing;
        let prefix = self
            .highlight_prefix
            .as_ref()
            .filter(|old| fence.extends(old));
        let reuse =
            prefix.and_then(|old| self.highlight_cursor.take().map(|cursor| (old.key, cursor)));
        let previous = reuse.as_ref().map(|(key, cursor)| (*key, cursor.lines));
        cx.spawn(async move |this, cx| {
            let mut stream = reuse.map(|(_, cursor)| cursor).or_else(|| {
                if growing && bytes <= MAX_SOURCE_BYTES {
                    crate::syntax::HighlightStream::start(fence.language.clone())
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
                if this.highlight_epoch != epoch {
                    return;
                }
                this.highlighting.remove(&key);
                this.highlight_active = false;
                let result = tail.map(|tail| {
                    let doc = if let Some((old, lines)) = previous {
                        // There is only one active highlight task. Keep the previous
                        // colors on screen until its replacement is ready.
                        let mut doc = this.highlights.remove(&old).flatten().unwrap();
                        if let Some(index) =
                            this.highlight_order.iter().position(|(k, _)| *k == old)
                        {
                            let (_, bytes) = this.highlight_order.remove(index).unwrap();
                            this.highlight_bytes -= bytes;
                        }
                        doc.replace_tail(lines, tail);
                        doc
                    } else {
                        tail
                    };
                    if growing && this.streaming && this.visible && stream.is_some() {
                        this.highlight_cursor = stream;
                        this.highlight_prefix = Some(fence);
                    } else if previous.is_some() {
                        this.highlight_prefix = None;
                        this.highlight_cursor = None;
                    }
                    doc
                });
                let bytes = if result.is_some() { bytes } else { 0 };
                while this.highlight_order.len() >= 100
                    || this.highlight_bytes + bytes > MAX_SOURCE_BYTES
                {
                    let Some((key, bytes)) = this.highlight_order.pop_front() else {
                        break;
                    };
                    this.highlights.remove(&key);
                    if this
                        .highlight_prefix
                        .as_ref()
                        .is_some_and(|old| old.key == key)
                    {
                        this.highlight_prefix = None;
                        this.highlight_cursor = None;
                    }
                    this.highlight_bytes -= bytes;
                }
                this.highlight_order.push_back((key, bytes));
                this.highlight_bytes += bytes;
                this.highlights.insert(key, result);
                if this.visible {
                    this.pump_highlights(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
