//! Find within one conversation. Results run from the newest message back,
//! because a reader usually wants something recent. Each result is a message:
//! the transcript marks every occurrence and the current message more strongly.
use super::*;
use crate::file_tools::file_viewer::DismissSearch;
use crate::panel_kit::icon_action;
use std::sync::Weak;
use std::sync::atomic::{AtomicBool, Ordering};
use vorkspace_core::{search, transcript::Row};

/// Let a word finish before reading a long history.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(150);

#[derive(Default)]
enum Results {
    #[default]
    Idle,
    Searching,
    Ready,
    Failed,
}

pub(super) struct Find {
    input: Entity<input::Input>,
    results: Results,
    /// First rows of matching messages in the whole conversation, newest first.
    hits: Vec<usize>,
    index: usize,
    /// A streamed reply can change without adding rows. Remember the exact
    /// source without keeping it alive or forcing a copy on the next patch.
    searched: (SharedString, Weak<Vec<Row>>),
    cancel: Arc<AtomicBool>,
    task: Option<vorkui::Task<()>>,
    _events: [Subscription; 2],
}

impl Drop for Find {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

impl Conversation {
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let find = self.find.get_or_insert_with(|| {
            let input = cx.new_entity(input::Input::search);
            let events = [
                cx.subscribe(&input, |this, _, _: &input::Changed, cx| {
                    this.find_matches(0, cx)
                }),
                cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
                    this.step_find(1, cx)
                }),
            ];
            Find {
                input,
                results: Results::Idle,
                hits: Vec::new(),
                index: 0,
                searched: Default::default(),
                cancel: Default::default(),
                task: None,
                _events: events,
            }
        });
        window.focus(&find.input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn finding(&self) -> bool {
        self.find.is_some()
    }

    pub(crate) fn dismiss_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            cx.propagate();
            return;
        }
        self.pending_search = None;
        self.transcript
            .update(cx, |view, cx| view.clear_search_match(cx));
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Positive steps go back in time.
    pub(crate) fn step_find(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        let source = self.transcript.read(cx).source_snapshot();
        if !matches!(find.results, Results::Ready)
            || find.searched.0 != find.input.read(cx).content
            || !find.searched.1.ptr_eq(&Arc::downgrade(&source))
        {
            self.find_matches(step, cx);
            return;
        }
        if find.hits.is_empty() {
            return;
        }
        find.index = (find.index as isize + step).rem_euclid(find.hits.len() as isize) as usize;
        self.show_find_match(cx);
    }

    fn find_matches(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else {
            return;
        };
        find.cancel.store(true, Ordering::Release);
        find.cancel = Default::default();
        let query = find.input.read(cx).content.clone();
        // Dismiss any previous jump, even if it is waiting on a history read.
        self.pending_search = None;
        self.transcript
            .update(cx, |view, cx| view.clear_search_match(cx));
        let Some(pattern) = search::message_pattern(&query) else {
            find.task = None;
            find.hits.clear();
            find.results = Results::Idle;
            cx.notify();
            return;
        };
        find.results = Results::Searching;
        let cancel = find.cancel.clone();
        let stale = cancel.clone();
        let id = self.summary.id;
        let store = self.store.clone();
        let pause = cx.background_executor().timer(PAUSE);
        let task = cx.spawn(async move |this, cx| {
            pause.await;
            // Take the snapshot after typing has settled, and release it before I/O.
            let Ok((shown, origin, cursor)) = this.update(cx, |this, cx| {
                let view = this.transcript.read(cx);
                (
                    view.source_snapshot(),
                    view.storage_origin().unwrap_or(0),
                    view.storage_cursor().cloned(),
                )
            }) else {
                return;
            };
            let source = Arc::downgrade(&shown);
            let work = cx.background_executor().spawn(async move {
                let mut hits = search::matching_rows(&shown, &pattern, &cancel);
                drop(shown);
                for row in &mut hits {
                    *row += origin;
                }
                hits.reverse();
                if let Some(cursor) = cursor
                    && !cancel.load(Ordering::Acquire)
                {
                    hits.extend(vorkspace_core::store::with_reader(&store, |db| {
                        db.find_before(id, &cursor, &pattern, &cancel)
                    })?);
                }
                Ok::<_, String>(hits)
            });
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if stale.load(Ordering::Acquire) {
                    return;
                }
                let Some(find) = &mut this.find else {
                    return;
                };
                let kept = find.hits.get(find.index).copied();
                find.searched = (query, source);
                let Ok(hits) = result else {
                    find.results = Results::Failed;
                    cx.notify();
                    return;
                };
                find.hits = hits;
                find.results = Results::Ready;
                if find.hits.is_empty() {
                    cx.notify();
                    return;
                }
                // A longer query keeps the current message if it still matches.
                // When streaming replaced that message, step from its old row
                // instead of skipping over the next surviving result.
                find.index = kept.map_or(0, |row| {
                    let at = find.hits.partition_point(|hit| *hit > row);
                    let next = match step {
                        1 if find.hits.get(at) == Some(&row) => at + 1,
                        -1 => at.checked_sub(1).unwrap_or(find.hits.len() - 1),
                        _ => at,
                    };
                    next % find.hits.len()
                });
                this.show_find_match(cx);
            });
        });
        find.task = Some(task);
        cx.notify();
    }

    fn show_find_match(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = &self.find
            && let Some(row) = find.hits.get(find.index).copied()
        {
            self.reveal_search(row, find.searched.0.to_string(), cx);
        }
        cx.notify();
    }

    const FIND_TOP: f32 = 8.;
    const FIND_HEIGHT: f32 = 36.;
    pub(crate) const FIND_BAR_BOTTOM: f32 = Self::FIND_TOP + Self::FIND_HEIGHT;

    pub(super) fn searchable_transcript(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                self.transcript
                    .clone()
                    .cached(StyleRefinement::default().size_full()),
            )
            .children(self.find_bar(cx))
            .into_any_element()
    }

    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let find = self.find.as_ref()?;
        let (status, bad) = match find.results {
            Results::Idle => (String::new(), false),
            Results::Searching => ("Searching…".into(), false),
            Results::Ready if find.hits.is_empty() => ("No results".into(), true),
            Results::Ready => (format!("{} of {}", find.index + 1, find.hits.len()), false),
            Results::Failed => ("Search couldn’t finish".into(), true),
        };
        let some = matches!(find.results, Results::Ready) && !find.hits.is_empty();
        Some(
            div()
                .id("chat-find")
                .debug_selector(|| "chat-find".into())
                .key_context("ChatFind")
                .on_action(
                    cx.listener(|this, _: &DismissSearch, window, cx| {
                        this.dismiss_find(window, cx)
                    }),
                )
                .absolute()
                .top(px(Self::FIND_TOP))
                .left(px(12.))
                .right(px(12.))
                .flex()
                .justify_end()
                .child(
                    div()
                        .occlude()
                        .w_full()
                        .max_w(px(340.))
                        .h(px(Self::FIND_HEIGHT))
                        .pl_3()
                        .pr_1()
                        .flex()
                        .items_center()
                        .gap_1()
                        .rounded(px(radius::CONTROL))
                        .border_1()
                        .border_color(content(0.1))
                        .bg(floating_fill())
                        .child(div().flex_1().min_w_0().child(find.input.clone()))
                        .child(
                            div()
                                .id("chat-find-status")
                                .debug_selector(|| "chat-find-status".into())
                                .when(!status.is_empty(), |d| {
                                    d.role(Role::Status).aria_label(status.clone())
                                })
                                .flex_shrink_0()
                                .px_1()
                                .text_size(px(11.))
                                .text_color(if bad { danger() } else { content(0.45) })
                                .child(status),
                        )
                        .child(
                            icon_action("chat-find-older", "Older match", "chevron-up", some)
                                .on_click(cx.listener(|this, _, _, cx| this.step_find(1, cx))),
                        )
                        .child(
                            icon_action("chat-find-newer", "Newer match", "chevron-down", some)
                                .on_click(cx.listener(|this, _, _, cx| this.step_find(-1, cx))),
                        )
                        .child(icon_action("chat-find-close", "Close", "x", true).on_click(
                            cx.listener(|this, _, window, cx| this.dismiss_find(window, cx)),
                        )),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests;
