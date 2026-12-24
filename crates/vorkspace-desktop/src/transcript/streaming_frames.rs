//! Streaming state and transcript animations.
use super::*;

impl TranscriptView {
    /// Stop visible work immediately, while the provider drains and saves.
    pub(crate) fn stop_streaming(&mut self, cx: &mut Context<Self>) {
        let start = self
            .source
            .iter()
            .rposition(Row::is_prompt)
            .map_or(0, |at| at + 1);
        for at in start..self.source.len() {
            let row = &self.source[at];
            if row.role == "tool"
                && let Ok(mut tool) = serde_json::from_str::<ToolCall>(&row.text)
                && tool.state == ToolState::Running
            {
                tool.state = ToolState::Cancelled;
                if tool.output.is_empty() {
                    tool.output = "Cancelled".into();
                }
                let Ok(text) = serde_json::to_string(&tool) else {
                    continue;
                };
                let row = &mut Arc::make_mut(&mut self.source)[at];
                let previous_bytes = row.text.capacity();
                row.text = text;
                self.source_bytes = self
                    .source_bytes
                    .saturating_sub(previous_bytes)
                    .saturating_add(row.text.capacity());
            }
        }
        self.set_streaming_state(false, cx);
        self.rebuild(start, cx);
    }

    pub(super) fn sync_streaming_clock(&mut self, cx: &mut Context<Self>) {
        if !self.streaming || !self.visible {
            self.streaming_clock = None;
        } else if self.streaming_clock.is_none() {
            // A turn and its visible surface own one elapsed-time wakeup.
            // Dropping the task on stop/hide prevents a previous turn's
            // sleeping loop from joining a replacement turn.
            self.streaming_clock = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(1))
                        .await;
                    if !this
                        .update(cx, |this, cx| {
                            let active = this.streaming && this.visible;
                            if active {
                                cx.notify();
                            }
                            active
                        })
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            }));
        }
    }

    // A reconnect snapshot starts at the original prompt, even after more
    // input. The stored page may already include everything received so far.
    pub(crate) fn resume_at(&mut self, local: usize) {
        self.live_start = local;
    }

    pub(crate) fn resume_clock(&mut self, started_at: u64) {
        let elapsed = vorkspace_core::time::now_ms().saturating_sub(started_at);
        self.started = Instant::now().checked_sub(std::time::Duration::from_millis(elapsed));
    }

    pub(crate) fn streaming(&mut self, streaming: bool, cx: &mut Context<Self>) {
        if !self.set_streaming_state(streaming, cx) {
            return;
        }
        // Starting a normal turn must not re-open the previous turn's work or
        // rebuild it as live while the new prompt is still in transit.
        if (!streaming || self.bot) && !self.messages.is_empty() {
            let start = self
                .source
                .iter()
                .rposition(|r| r.is_prompt())
                .map_or(0, |i| i + 1);
            self.rebuild(start, cx);
        } else {
            cx.notify();
        }
    }

    fn set_streaming_state(&mut self, streaming: bool, cx: &mut Context<Self>) -> bool {
        if self.streaming == streaming {
            return false;
        }
        self.streaming = streaming;
        if !streaming {
            self.highlight_prefix = None;
            self.highlight_cursor = None;
        }
        self.sync_streaming_clock(cx);
        if streaming {
            self.active_provider_turn_id = None;
            self.live_start = self.source.len();
            // The provider starts before its prompt arrives. Keep an ordinary
            // chat's existing spacer and scroll position until patch accepts
            // that prompt: pin on the last user message, not on busy.
            // Otherwise the old spacer collapses for a frame before the new
            // prompt gets its own anchor and entrance.
            if self.bot {
                self.show_jump = false;
                self.list.follow_tail();
            }
            self.started = Some(vorkspace_ui::clock::Instant::now());
        } else {
            self.follow.until = Some(Instant::now() + std::time::Duration::from_millis(1200));
            if let Some(started) = self.started.take()
                && let Some(turn) = self.active_turn()
            {
                self.elapsed.insert(turn, started.elapsed());
                let completed_at = vorkspace_core::time::now_ms();
                let started_at =
                    Some(completed_at.saturating_sub(started.elapsed().as_millis() as u64));
                let info = self.turns.entry(turn).or_default();
                info.provider = self.provider.clone();
                info.model = self.model.clone();
                info.started_at = started_at;
                let elapsed = started.elapsed().as_millis() as u64;
                info.duration_ms = Some(elapsed);
                info.completed_at = started_at.and_then(|at| at.checked_add(elapsed));
            }
        }
        true
    }
    pub(super) fn schedule_frame(
        &mut self,
        resized: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = self.frame_now;
        if self.visible
            && (resized
                || !self.motions.is_empty()
                || self.prompt_rise.is_some_and(|(_, born)| {
                    now.saturating_duration_since(born).as_secs_f32() < 0.56
                })
                || self.chat_animating())
            && !self.frame_scheduled
        {
            self.frame_scheduled = true;
            let view = cx.entity().downgrade();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |this, cx| this.animate_frame(cx));
            });
        }
    }
    pub(super) fn animate_frame(&mut self, cx: &mut Context<Self>) {
        self.frame_scheduled = false;
        // A frame queued before switching tabs must not invalidate the hidden
        // transcript's retained layout or advance its presentation animations.
        if !self.visible {
            return;
        }
        let mut changed_phases = HashSet::new();
        let heights_changed = !self.motions.is_empty();
        let now = self.animation_now();
        let mut removed = Vec::new();
        if !self.motions.is_empty() {
            for (ix, row) in self.rows.iter().enumerate() {
                if let Some(motion) = self.motions.get(&row.key) {
                    changed_phases.extend(row.phase_group());
                    if motion.finished(now) && !motion.opening {
                        removed.push(ix);
                    } else {
                        self.list.remeasure_items(ix..ix + 1);
                    }
                }
            }
        }
        if !changed_phases.is_empty() {
            for (ix, row) in self.rows.iter().enumerate() {
                if matches!(row.body, Body::Phase { group, .. } if changed_phases.contains(&group) && self.windowed_phase(group))
                {
                    self.list.remeasure_items(ix..ix + 1);
                }
            }
        }
        if let Some(&start) = removed.first() {
            let offset = self.list.logical_scroll_top();
            let anchor = (!self.list.is_following_tail())
                .then(|| self.rows.get(offset.item_ix).map(|r| r.key))
                .flatten();
            self.invalidate_message_indices(start);
            for ix in removed.into_iter().rev() {
                self.rows.remove(ix);
                self.list.splice(ix..ix + 1, 0);
            }
            if let Some(key) = anchor
                && let Some(item_ix) = self.rows.iter().position(|r| r.key == key)
                && item_ix != offset.item_ix
            {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: offset.offset_in_item,
                });
            }
            self.index_messages_from(start);
        }
        self.motions.retain(|_, motion| !motion.finished(now));
        self.entrances
            .retain(|_, born| now.duration_since(*born).as_secs_f32() < 0.4);
        for (_, born) in self.reactions.values_mut() {
            if born.is_some_and(|b| now.duration_since(b).as_secs_f32() >= 0.4) {
                *born = None;
            }
        }
        if heights_changed {
            self.list
                .remeasure_items(self.footer_ix()..self.footer_ix() + 1);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_rebuilds_the_cancelled_tools_and_pending_reply_once() {
        let cx = &mut vorkui::TestAppContext::new();
        let transcript = cx.new_entity(|_| TranscriptView::new());
        transcript.update(cx, |view, cx| {
            let row = |role: &str, text: String| Row {
                role: role.into(),
                text,
                first: true,
                sent_at: None,
            };
            view.streaming(true, cx);
            view.patch(
                0,
                vec![
                    row("user", "Read the file".into()),
                    row("tool", serde_json::to_string(&ToolCall::new("read", "Read")).unwrap()),
                ],
                cx,
            );
            view.list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(3.) });
            let anchor = view.list.logical_scroll_top();
            let rebuilds = view.rebuild_passes;

            view.patch_live(2, [row("assistant", "Partial reply".into())].into_iter(), cx);
            view.stop_streaming(cx);

            assert_eq!(view.rebuild_passes, rebuilds + 1);
            assert!(!view.streaming);
            assert!(view.pending_live_rebuild.is_none());
            assert_eq!(view.list.logical_scroll_top(), anchor);
            let tool: ToolCall = serde_json::from_str(&view.source_rows()[1].text).unwrap();
            assert_eq!(tool.state, ToolState::Cancelled);
            assert_eq!(tool.output, "Cancelled");
            assert!(view.rows.iter().any(|row| matches!(
                &row.body,
                Body::Markdown(markdown) if crate::markdown::selection_text(markdown) == "Partial reply"
            )));
        });
    }
}
