//! Find within one conversation. Results run from the newest message back,
//! because a reader usually wants something recent. Each result is a message:
//! the transcript marks every occurrence and the current message more strongly.
use super::*;
use crate::file_tools::file_viewer::DismissSearch;
use crate::panel_kit::icon_action;
use std::sync::atomic::{AtomicBool, Ordering};
use vorkspace_core::search::{self, Target};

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
    /// What the results describe. New output or another query makes them stale.
    searched: (SharedString, usize),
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

    fn dismiss_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            cx.propagate();
            return;
        }
        self.transcript
            .update(cx, |view, cx| view.clear_search_match(cx));
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn find_subject(&self, cx: &vorkui::App) -> (SharedString, usize) {
        let view = self.transcript.read(cx);
        let rows = view.storage_origin().unwrap_or(0) + view.source_rows().len();
        let query = self.find.as_ref().map(|find| find.input.read(cx));
        (query.map(|i| i.content.clone()).unwrap_or_default(), rows)
    }

    /// Positive steps go back in time.
    pub(crate) fn step_find(&mut self, step: isize, cx: &mut Context<Self>) {
        let subject = self.find_subject(cx);
        let Some(find) = &mut self.find else {
            return;
        };
        if !matches!(find.results, Results::Ready) || find.searched != subject {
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
        let subject = self.find_subject(cx);
        let Some(find) = &mut self.find else {
            return;
        };
        find.cancel.store(true, Ordering::Release);
        find.cancel = Default::default();
        let Some(pattern) = search::literal(&subject.0) else {
            find.task = None;
            find.hits.clear();
            find.results = Results::Idle;
            self.transcript
                .update(cx, |view, cx| view.clear_search_match(cx));
            cx.notify();
            return;
        };
        find.results = Results::Searching;
        let cancel = find.cancel.clone();
        let stale = cancel.clone();
        let summary = self.summary.clone();
        let store = self.store.clone();
        let view = self.transcript.read(cx);
        let origin = view.storage_origin().unwrap_or(0);
        let shown = view.source_snapshot();
        let pause = cx.background_executor().timer(PAUSE);
        let task = cx.spawn(async move |this, cx| {
            pause.await;
            let work = cx.background_executor().spawn(async move {
                let hits = if origin == 0 {
                    search::messages(&summary, &shown, &pattern, &cancel)
                } else {
                    // The window can be ahead of storage during a turn.
                    let mut rows = vorkspace_core::store::locked(&store)?
                        .load(summary.id)?
                        .rows;
                    rows.truncate(origin);
                    rows.extend_from_slice(&shown);
                    search::messages(&summary, &rows, &pattern, &cancel)
                };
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
                find.searched = subject;
                let Ok(hits) = result else {
                    find.results = Results::Failed;
                    cx.notify();
                    return;
                };
                find.hits = hits
                    .into_iter()
                    .rev()
                    .filter_map(|hit| match hit.target {
                        Target::Message { row, .. } => Some(row),
                        _ => None,
                    })
                    .collect();
                find.results = Results::Ready;
                // Stay on the message a longer query still matches.
                find.index = kept
                    .and_then(|row| find.hits.iter().position(|hit| *hit <= row))
                    .unwrap_or(0);
                if find.hits.is_empty() {
                    this.transcript
                        .update(cx, |view, cx| view.clear_search_match(cx));
                    cx.notify();
                    return;
                }
                if kept.is_some() {
                    find.index =
                        (find.index as isize + step).rem_euclid(find.hits.len() as isize) as usize;
                }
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
                .top(px(8.))
                .left(px(12.))
                .right(px(12.))
                .flex()
                .justify_end()
                .child(
                    div()
                        .occlude()
                        .w_full()
                        .max_w(px(340.))
                        .h(px(36.))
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
