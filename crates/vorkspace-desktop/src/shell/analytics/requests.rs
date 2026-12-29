//! One small page of delegated requests, or one request's runs and replies.
//! SQLite reads are off the UI thread and only run while Execution is visible.
use super::*;
use crate::shell::home::list_row;
use vorkspace_core::bot::{AskState, RequestOrigin, TaskOutcome};
use vorkspace_core::store::{
    BotRequestCursor, BotRequestPage, BotRequestProgress, BotRequestSummary, BotWorkDelivery,
    BotWorkEvidence, BotWorkKind, BotWorkPage, BotWorkRecord, Store,
};
use vorkspace_ui::{fluid, radius};

const PAGE: usize = 6;

#[derive(Default)]
pub(in crate::shell) struct Work {
    pub(in crate::shell) visible: bool,
    pub(in crate::shell) feedback: Option<&'static str>,
    // Keep only navigation coordinates between visits. The page, especially
    // evidence text, is read again on return and never saved to layout.
    before: Vec<BotRequestCursor>,
    request: Option<RequestOrigin>,
    after: Vec<String>,
    preview: Option<String>,
    page: Option<Result<Page, String>>,
    read: Option<vorkui::Task<()>>,
    jump: Option<vorkui::Task<()>>,
    generation: u64,
}

enum Page {
    Requests(BotRequestPage),
    Detail {
        source: Option<BotWorkEvidence>,
        tasks: BotWorkPage,
        result: Option<SharedString>,
    },
}

impl Work {
    fn clear_read(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.read = None;
        self.jump = None;
        self.page = None;
    }

    fn read_page(&self) -> impl FnOnce(&Store) -> Result<Page, String> + Send + 'static {
        let origin = self.request.clone();
        let before = self.before.last().cloned();
        let after = self.after.last().cloned();
        let preview = self.preview.clone();
        move |store| {
            let Some(origin) = origin else {
                return store
                    .bot_request_history(before.as_ref(), PAGE)
                    .map(Page::Requests);
            };
            let tasks = store.bot_request_work(&origin, after.as_deref(), PAGE)?;
            let source = if tasks.work.is_empty() {
                None
            } else {
                store.bot_request_prompt(&origin, 1200)?
            };
            let result =
                if let Some(record) = tasks.work.iter().find(|w| Some(&w.id) == preview.as_ref()) {
                    store.bot_work_result(record, 2000)?.map(|saved| {
                        let mut text = crate::markdown::report_text(&saved.text);
                        if saved.truncated {
                            text.push('…');
                        }
                        text.into()
                    })
                } else {
                    None
                };
            Ok(Page::Detail {
                source,
                tasks,
                result,
            })
        }
    }
}

impl Shell {
    pub(super) fn sync_request_history(&mut self, visible: bool, cx: &mut Context<Self>) {
        let work = &mut self.pages.analytics.work;
        if work.visible != visible {
            work.visible = visible;
            work.feedback = None;
            work.jump = None;
            self.refresh_request_history(true, cx);
        }
    }

    /// Roster publication is the event that changes the index. No polling,
    /// and streaming conversation updates do not restart a history query.
    pub(in crate::shell) fn refresh_request_history(
        &mut self,
        clear: bool,
        cx: &mut Context<Self>,
    ) {
        let work = &mut self.pages.analytics.work;
        if clear {
            work.clear_read();
        }
        if !work.visible {
            return;
        }
        let query = work.read_page();
        work.generation = work.generation.wrapping_add(1);
        let generation = work.generation;
        let store = self.store.clone();
        let read = cx
            .background_executor()
            .spawn(async move { with_reader(&store, query) });
        work.read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |shell, cx| {
                let work = &mut shell.pages.analytics.work;
                if work.generation != generation
                    || !work.visible
                    || shell.workspace.active.is_some()
                {
                    return;
                }
                work.page = Some(result);
                work.read = None;
                cx.notify();
            });
        }));
        if clear {
            cx.notify();
        }
    }

    #[cfg(test)]
    pub(in crate::shell) fn inspect_home_work_fixture(
        &mut self,
        detail: bool,
        cx: &mut Context<Self>,
    ) {
        match self
            .pages
            .analytics
            .work
            .page
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
        {
            Page::Requests(page) if !detail => {
                self.select_work(Some(page.requests[0].origin.clone()), cx)
            }
            Page::Detail { tasks, .. } if detail => {
                self.pages.analytics.work.preview = Some(tasks.work[0].id.clone());
                self.refresh_request_history(true, cx);
            }
            _ => panic!("missing request fixture"),
        }
    }

    fn select_work(&mut self, request: Option<RequestOrigin>, cx: &mut Context<Self>) {
        self.pages.analytics.work.request = request;
        self.pages.analytics.work.after.clear();
        self.pages.analytics.work.preview = None;
        self.refresh_request_history(true, cx);
    }

    pub(super) fn work_section(&self, compact: bool, cx: &mut Context<Self>) -> Option<Div> {
        let work = &self.pages.analytics.work;
        let mut panel = card()
            .gap_1()
            .child(title("Bot requests"))
            .debug_selector(|| "home-requests".into())
            .when_some(work.feedback, |d, msg| {
                d.child(quiet(msg).text_color(warning()))
            });
        if work.request.is_some() {
            panel = panel.child(
                div().flex().items_center().gap_2().mb_1().child(
                    secondary_button("home-all-requests", "Back to requests", false, false)
                        .debug_selector(|| "home-all-requests".into())
                        .child(icon("chevron-left", 12.))
                        .child("Requests")
                        .on_click(cx.listener(|this, _, _, cx| this.select_work(None, cx))),
                ),
            );
        }
        match work.page.as_ref() {
            None if work.request.is_none() && work.before.is_empty() => None,
            None => Some(panel.child(quiet("Loading…"))),
            Some(Err(error)) => Some(
                panel
                    .child(
                        quiet(format!("Couldn’t read Bot requests. {error}")).text_color(warning()),
                    )
                    .child(
                        div().flex().child(
                            secondary_button("home-retry", "Try again", false, false)
                                .child("Try again")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.refresh_request_history(true, cx)
                                })),
                        ),
                    ),
            ),
            Some(Ok(Page::Requests(page))) => {
                if page.requests.is_empty() && work.before.is_empty() {
                    return None;
                }
                Some(
                    panel
                        .children(
                            page.requests
                                .iter()
                                .map(|request| self.request_row(request, compact, cx)),
                        )
                        .when(page.requests.is_empty(), |d| {
                            d.child(quiet("No older requests."))
                        })
                        .children(self.work_pages(page.has_more, cx)),
                )
            }
            Some(Ok(Page::Detail {
                source,
                tasks,
                result,
            })) => {
                if tasks.work.is_empty() {
                    return Some(
                        panel
                            .child(quiet(if work.after.is_empty() {
                                "This request is no longer available."
                            } else {
                                "No more runs or replies for this request."
                            }))
                            .children(self.work_pages(false, cx)),
                    );
                }
                let origin = work.request.clone()?;
                let session = origin.session;
                let linked = source.is_some();
                let title = source
                    .as_ref()
                    .map(excerpt)
                    .unwrap_or_else(|| "Open the requesting Bot’s chat".to_owned());
                Some(
                    panel
                        .child(
                            button(
                                "home-original",
                                if linked {
                                    "Open the original request"
                                } else {
                                    "Open the requesting Bot’s chat"
                                },
                                true,
                            )
                            .map(list_row)
                            .debug_selector(|| "home-original".into())
                            .child(div().flex_1().min_w_0().child(title))
                            .child(icon("chevron-right", 14.))
                            .on_click(cx.listener(
                                move |this, _, w, cx| {
                                    if linked {
                                        let origin = origin.clone();
                                        this.resolve_home_link(
                                            session,
                                            move |store| {
                                                locked(store)?.bot_request_prompt(&origin, 1)
                                            },
                                            cx,
                                        );
                                    } else {
                                        this.open_work_source(session, None, w, cx);
                                    }
                                },
                            )),
                        )
                        .children(
                            tasks
                                .work
                                .iter()
                                .map(|record| self.work_record(record, result.as_ref(), cx)),
                        )
                        .children(self.work_pages(tasks.has_more, cx)),
                )
            }
        }
    }

    /// Editing older messages can shift or replace an on-screen row.
    /// Resolve the exact source again at activation.
    pub(in crate::shell) fn resolve_home_link(
        &mut self,
        session: i64,
        read: impl FnOnce(&Database) -> Result<Option<BotWorkEvidence>, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if !self.pages.analytics.work.visible
            || self.workspace.active.is_some()
            || self.pages.settings.is_some()
        {
            return;
        }
        self.navigation_revision += 1;
        let revision = self.navigation_revision;
        let store = self.store.clone();
        let db = store.clone();
        let lookup = cx.background_executor().spawn(async move { read(&db) });
        self.pages.analytics.work.feedback = None;
        self.pages.analytics.work.jump = Some(cx.spawn(async move |this, cx| {
            let answer = lookup.await;
            let _ = this.update_in(cx, |shell, w, cx| {
                if !shell.pages.analytics.work.visible
                    || !Arc::ptr_eq(&store, &shell.store)
                    || shell.navigation_revision != revision
                {
                    return;
                }
                shell.pages.analytics.work.jump = None;
                if let Ok(Some(evidence)) = answer
                    && evidence.session == session
                    && shell.can_open_session(session, None, cx)
                {
                    shell.open_work_source(session, Some(evidence.start_row), w, cx);
                } else {
                    shell.pages.analytics.work.feedback =
                        Some("This saved message changed or is no longer available.");
                    shell.refresh_request_history(false, cx);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn open_work_source(
        &mut self,
        session: i64,
        row: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.active.is_some()
            || self.pages.settings.is_some()
            || !self.can_open_session(session, None, cx)
        {
            return;
        }
        // Search already owns lazy loading, hidden Bot conversations and
        // registering a storage-row jump before older history is loaded.
        self.open_search_session(session, row.map(|r| (r, String::new())), window, cx);
    }

    fn request_row(
        &self,
        request: &BotRequestSummary,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let bot = self
            .app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()
            .and_then(|roster| roster.get(&request.bot_id));
        let lead = bot.map_or_else(|| "Bot".to_owned(), |bot| bot.label());
        let title = if request.title.is_empty() {
            "Earlier request"
        } else {
            &request.title
        };
        let subtitle = request_progress(request.progress);
        let has_issue = request.progress.is_some_and(|p| {
            p.failed_tasks > 0 || p.failed_deliveries > 0 || p.unconfirmed_deliveries > 0
        });
        let origin = request.origin.clone();
        let key = format!("home-request-{}-{}", origin.session, origin.message_id);
        let age =
            vorkspace_core::time::relative(request.updated_at, vorkspace_core::time::now_ms());
        button(
            SharedString::from(key.clone()),
            format!("{title}. {lead}. {subtitle}"),
            true,
        )
        .map(list_row)
        .debug_selector(move || key.clone())
        .child(
            bot.map(|bot| crate::avatar::bot_avatar(bot, "idle", 20.))
                .unwrap_or_else(|| icon("bot", 20.).into_any_element()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.to_owned()),
                )
                .child(
                    quiet(format!("{lead} · {subtitle}"))
                        .when(has_issue, |d| d.text_color(warning())),
                ),
        )
        .when(!compact, |d| d.child(quiet(age)))
        .child(icon("chevron-right", 12.))
        .on_click(cx.listener(move |this, _, _, cx| this.select_work(Some(origin.clone()), cx)))
    }

    fn work_record(
        &self,
        record: &BotWorkRecord,
        result: Option<&SharedString>,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = record.id.clone();
        let session = record.session;
        let selected = self.pages.analytics.work.preview.as_ref() == Some(&id);
        let (status, summary, delivery) = record_progress(record);
        let key = format!("home-work-{id}");
        let linked = selected && result.is_some();
        let loading = selected
            && record.evidence.is_some()
            && result.is_none()
            && self.pages.analytics.work.read.is_some();
        let needs_input = self
            .notification_state
            .pending_input_sessions
            .contains(&session)
            && !record.superseded
            && self
                .notification_chat(session, cx)
                .is_some_and(|view| view.read(cx).waiting_on_work(&record.kind));
        let failed = matches!(&record.kind, BotWorkKind::Task { task }
            if task.result.as_ref().is_some_and(|result| result.outcome == TaskOutcome::Failed));
        let tone = if failed
            || matches!(
                record.delivery,
                BotWorkDelivery::Unconfirmed | BotWorkDelivery::Failed
            ) {
            warning()
        } else {
            content(0.6)
        };
        let header = button(
            SharedString::from(key.clone()),
            format!("{}. {status}. {delivery}", record.title),
            true,
        )
        .map(list_row)
        .debug_selector(move || key.clone())
        .aria_expanded(selected)
        .child(icon(
            if matches!(record.kind, BotWorkKind::Peer { .. }) {
                "message-square"
            } else {
                "message-multiple"
            },
            16.,
        ))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(record.title.clone()),
                )
                .child(
                    quiet(format!("{status} · {delivery}"))
                        .text_color(tone)
                        .truncate(),
                ),
        )
        .when(needs_input, |d| {
            d.child(fluid::badge("Needs you", warning()))
        })
        .child(icon(
            if selected {
                "chevron-up"
            } else {
                "chevron-down"
            },
            12.,
        ))
        .on_click(cx.listener(move |this, _, _, cx| {
            let work = &mut this.pages.analytics.work;
            work.jump = None;
            work.preview = (!selected).then(|| id.clone());
            // Keep the list stable while the selected result loads.
            if let Some(Ok(Page::Detail { result, .. })) = &mut work.page {
                *result = None
            }
            this.refresh_request_history(false, cx);
            cx.notify();
        }));
        div()
            .w_full()
            .border_1()
            .border_color(content(0.08))
            .rounded(px(radius::CONTAINER))
            .child(header)
            .when(selected, |d| {
                let label = if linked {
                    "Open result"
                } else if matches!(record.kind, BotWorkKind::Task { .. }) {
                    "Open session"
                } else {
                    "Open chat"
                };
                let saved = record.clone();
                let actions = div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        secondary_button("home-open-evidence", label, false, false)
                            .debug_selector(|| "home-open-evidence".into())
                            .child(label)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if linked {
                                    let saved = saved.clone();
                                    this.resolve_home_link(
                                        session,
                                        move |store| locked(store)?.bot_work_result(&saved, 1),
                                        cx,
                                    );
                                } else {
                                    this.open_work_source(session, None, w, cx);
                                }
                            })),
                    );
                d.child(
                    div()
                        .p_3()
                        .pt_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(actions)
                        .when_some(result, |d, text| {
                            d.child(div().text_size(px(13.)).line_height(px(20.)).child(text.clone()))
                        })
                        .when(loading, |d| d.child(quiet("Opening the saved result…")))
                        .when(!loading && !linked && record.evidence.is_some(), |d| {
                            d.child(quiet("The saved result changed or is unavailable. Open the conversation to review it.")
                                .debug_selector(|| "home-evidence-unavailable".into()))
                        })
                        .when(record.evidence.is_none() && !summary.is_empty(), |d| {
                            d.child(quiet(format!("Saved summary · {summary}")))
                        }),
                )
            })
    }

    fn work_pages(&self, more: bool, cx: &mut Context<Self>) -> Option<Div> {
        let work = &self.pages.analytics.work;
        let tasks = work.request.is_some();
        let back = if tasks {
            !work.after.is_empty()
        } else {
            !work.before.is_empty()
        };
        let (prev, next) = if tasks {
            ("Previous", "Next")
        } else {
            ("Newer", "Older")
        };
        history_controls(
            back.then_some(("work-back", prev)),
            more.then_some(("work-next", next)),
            Self::step_work,
            cx,
        )
    }

    fn step_work(&mut self, next: bool, cx: &mut Context<Self>) {
        let work = &mut self.pages.analytics.work;
        match work.page.as_ref() {
            Some(Ok(Page::Requests(page))) if next => {
                let Some(cursor) = page.before.clone() else {
                    return;
                };
                work.before.push(cursor);
            }
            Some(Ok(Page::Requests(_))) => {
                work.before.pop();
            }
            Some(Ok(Page::Detail { tasks, .. })) if next => {
                let Some(cursor) = tasks.after.clone() else {
                    return;
                };
                work.after.push(cursor);
            }
            Some(Ok(Page::Detail { .. })) => {
                work.after.pop();
            }
            _ => return,
        }
        work.preview = None;
        self.refresh_request_history(true, cx);
    }
}

fn history_controls(
    previous: Option<(&'static str, &'static str)>,
    next: Option<(&'static str, &'static str)>,
    step: fn(&mut Shell, bool, &mut Context<Shell>),
    cx: &Context<Shell>,
) -> Option<Div> {
    (previous.is_some() || next.is_some()).then(|| {
        let controls = [(false, previous), (true, next)];
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .pt_1()
            .children(controls.into_iter().filter_map(|(forward, control)| {
                let (id, label) = control?;
                Some(
                    secondary_button(id, label, false, false)
                        .debug_selector(move || id.into())
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| step(this, forward, cx))),
                )
            }))
    })
}

fn counted_progress(done: usize, total: usize, label: &str) -> String {
    if done == total {
        format!("{total} {label}")
    } else {
        format!("{done} of {total} {label}")
    }
}

fn request_progress(progress: Option<BotRequestProgress>) -> String {
    let Some(p) = progress else {
        return format!("Over {} work items", BotRequestProgress::LIMIT);
    };
    // When every available peer answer has arrived, one count conveys
    // both states. Keep the distinction when a reply still needs delivery.
    if p.task_count == 0
        && p.peer_count > 0
        && p.answered_peers == p.delivered_peers
        && p.failed_deliveries + p.unconfirmed_deliveries + p.no_report_needed == 0
    {
        return match (p.delivered_peers, p.peer_count) {
            (0, 1) => "Awaiting reply".into(),
            (1, 1) => "Reply received".into(),
            (0, total) => format!("Waiting for {total} replies"),
            (n, total) if n == total => format!("All {total} replies received"),
            (n, total) => format!("{n} of {total} replies received"),
        };
    }
    let mut labels: Vec<String> = Vec::new();
    // Each run produces its own result. Continuing a session after an
    // earlier result must never suggest a second conversation was opened.
    let continued = p.session_count < p.task_count;
    if continued {
        let sessions = match p.session_count {
            1 => "1 session".into(),
            n => format!("{n} sessions"),
        };
        if p.failed_tasks + p.stopped_tasks > 0 {
            labels.push(format!("{} runs in {sessions}", p.task_count));
        } else {
            labels.push(sessions);
        }
    }
    if p.task_count == 1 {
        labels.push(
            if p.failed_tasks == 1 {
                "Session failed"
            } else if p.stopped_tasks == 1 {
                "Session stopped"
            } else if p.finished_tasks == 1 {
                "Session finished"
            } else {
                "Session in progress"
            }
            .into(),
        );
    } else if p.failed_tasks + p.stopped_tasks > 0 {
        for (count, label) in [
            (p.finished_tasks - p.failed_tasks - p.stopped_tasks, "done"),
            (p.failed_tasks, "failed"),
            (p.stopped_tasks, "stopped"),
            (p.task_count - p.finished_tasks, "in progress"),
        ] {
            if count > 0 {
                labels.push(format!("{count} {label}"));
            }
        }
    } else if p.task_count > 1 {
        labels.push(counted_progress(
            p.finished_tasks,
            p.task_count,
            if continued {
                "runs finished"
            } else {
                "sessions finished"
            },
        ));
    }

    if p.peer_count == 1 {
        labels.push(
            if p.answered_peers == 1 {
                "Reply ready"
            } else {
                "Awaiting reply"
            }
            .into(),
        );
    } else if p.peer_count > 1 {
        labels.push(counted_progress(
            p.answered_peers,
            p.peer_count,
            "replies ready",
        ));
    }

    // Only count reports once a result exists. The source Bot can accept a
    // failure report, and a successful result can still fail to reach it.
    let ready = p.finished_tasks + p.answered_peers - p.no_report_needed;
    let received = p.delivered_tasks + p.delivered_peers;
    if ready == 0 && p.no_report_needed == 1 && p.task_count + p.peer_count == 1 {
        labels.push(delivery_label(BotWorkDelivery::NotNeeded).into());
    } else if ready == 1 {
        let delivery = if p.failed_deliveries == 1 {
            BotWorkDelivery::Failed
        } else if p.unconfirmed_deliveries == 1 {
            BotWorkDelivery::Unconfirmed
        } else if received == 1 {
            BotWorkDelivery::Accepted
        } else {
            BotWorkDelivery::Pending
        };
        labels.push(delivery_label(delivery).into());
    } else if ready > 1 {
        if p.failed_deliveries > 0 {
            labels.push(if p.failed_deliveries == 1 {
                "1 delivery failed".into()
            } else {
                format!("{} deliveries failed", p.failed_deliveries)
            });
        }
        if p.unconfirmed_deliveries > 0 {
            labels.push(if p.unconfirmed_deliveries == 1 {
                "1 delivery unconfirmed".into()
            } else {
                format!("{} deliveries unconfirmed", p.unconfirmed_deliveries)
            });
        }
        if received == 0 && p.failed_deliveries + p.unconfirmed_deliveries == 0 {
            labels.push("Awaiting delivery".into());
        } else {
            labels.push(counted_progress(received, ready, "reports received"));
        }
    }
    if labels.is_empty() {
        return "Previous attempts".into();
    }
    labels.join(" · ")
}

fn delivery_label(delivery: BotWorkDelivery) -> &'static str {
    match delivery {
        BotWorkDelivery::NotNeeded => "No report needed",
        BotWorkDelivery::Pending => "Awaiting delivery",
        BotWorkDelivery::Accepted => "Report received",
        BotWorkDelivery::Unconfirmed => "Delivery unconfirmed",
        BotWorkDelivery::Failed => "Delivery failed",
    }
}

fn record_progress(record: &BotWorkRecord) -> (&'static str, &str, &'static str) {
    if record.superseded {
        return ("Replaced", "", "Instructions changed");
    }
    let (state, summary) = match &record.kind {
        BotWorkKind::Task { task } => match &task.result {
            None => return ("In progress", "", "Waiting for result"),
            Some(result) => (
                match result.outcome {
                    TaskOutcome::Done => "Finished",
                    TaskOutcome::Failed => "Failed",
                    TaskOutcome::Stopped => "Stopped",
                },
                result.summary.as_str(),
            ),
        },
        BotWorkKind::Peer { state, summary, .. } => match state {
            AskState::New => return ("Asked", summary, "Waiting for reply"),
            AskState::Delegated => return ("Delegated", summary, "Waiting for final reply"),
            AskState::Finished => ("Answered", summary.as_str()),
        },
    };
    (state, summary, delivery_label(record.delivery))
}

pub(super) fn excerpt(value: &BotWorkEvidence) -> String {
    if value.truncated {
        format!("{}…", value.text)
    } else {
        value.text.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_and_its_report_can_have_different_outcomes() {
        let task = BotRequestProgress {
            session_count: 1,
            task_count: 1,
            finished_tasks: 1,
            ..Default::default()
        };
        assert_eq!(
            request_progress(Some(task)),
            "Session finished · Awaiting delivery"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                failed_tasks: 1,
                delivered_tasks: 1,
                ..task
            })),
            "Session failed · Report received"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                failed_deliveries: 1,
                ..task
            })),
            "Session finished · Delivery failed"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                stopped_tasks: 1,
                unconfirmed_deliveries: 1,
                ..task
            })),
            "Session stopped · Delivery unconfirmed"
        );
    }

    #[test]
    fn continued_sessions_count_each_run_and_keep_failures_visible() {
        let complete = BotRequestProgress {
            session_count: 5,
            task_count: 6,
            finished_tasks: 6,
            delivered_tasks: 6,
            peer_count: 3,
            answered_peers: 3,
            delivered_peers: 3,
            ..Default::default()
        };
        assert_eq!(
            request_progress(Some(complete)),
            "5 sessions · 6 runs finished · 3 replies ready · 9 reports received"
        );
        let continued = BotRequestProgress {
            session_count: 1,
            task_count: 2,
            finished_tasks: 1,
            delivered_tasks: 1,
            ..Default::default()
        };
        assert_eq!(
            request_progress(Some(continued)),
            "1 session · 1 of 2 runs finished · Report received"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                finished_tasks: 2,
                delivered_tasks: 2,
                failed_tasks: 1,
                ..continued
            })),
            "2 runs in 1 session · 1 done · 1 failed · 2 reports received"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                session_count: 2,
                ..continued
            })),
            "1 of 2 sessions finished · Report received"
        );
    }

    #[test]
    fn main_bot_request_shows_one_count_unless_an_answer_is_undelivered() {
        let progress = |answered, delivered| {
            request_progress(Some(BotRequestProgress {
                peer_count: 3,
                answered_peers: answered,
                delivered_peers: delivered,
                ..Default::default()
            }))
        };
        assert_eq!(progress(0, 0), "Waiting for 3 replies");
        assert_eq!(progress(1, 1), "1 of 3 replies received");
        assert_eq!(progress(3, 3), "All 3 replies received");
        assert_eq!(progress(3, 2), "3 replies ready · 2 of 3 reports received");
    }

    #[test]
    fn mixed_work_counts_only_ready_reports_and_marks_delivery_problems() {
        let peer = BotRequestProgress {
            peer_count: 1,
            ..Default::default()
        };
        assert_eq!(request_progress(Some(peer)), "Awaiting reply");
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                answered_peers: 1,
                delivered_peers: 1,
                ..peer
            })),
            "Reply received"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                answered_peers: 1,
                ..peer
            })),
            "Reply ready · Awaiting delivery"
        );
        let mixed = BotRequestProgress {
            session_count: 3,
            task_count: 3,
            finished_tasks: 2,
            failed_tasks: 1,
            stopped_tasks: 1,
            delivered_tasks: 1,
            failed_deliveries: 1,
            ..peer
        };
        assert_eq!(
            request_progress(Some(mixed)),
            "1 failed · 1 stopped · 1 in progress · Awaiting reply · 1 delivery failed · 1 of 2 reports received"
        );
        assert_eq!(request_progress(None), "Over 50 work items");
        let stopped = BotRequestProgress {
            session_count: 1,
            task_count: 1,
            finished_tasks: 1,
            stopped_tasks: 1,
            no_report_needed: 1,
            ..Default::default()
        };
        assert_eq!(
            request_progress(Some(stopped)),
            "Session stopped · No report needed"
        );
        assert_eq!(
            request_progress(Some(BotRequestProgress {
                session_count: 2,
                task_count: 2,
                finished_tasks: 2,
                delivered_tasks: 1,
                ..stopped
            })),
            "1 done · 1 stopped · Report received"
        );
    }
}
