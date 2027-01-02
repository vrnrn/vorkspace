//! Durable questions and hiring recommendations belong to the Bot chat
//! that raised them. Keep their controls with the composer even after restart.
use super::*;
use crate::controls::{button, primary_button, secondary_button};
use vorkspace_core::store::{HireDecision, HireProposal, TeamSize};
use vorkui::{Div, FontWeight};

#[derive(Clone, PartialEq, Eq)]
enum Request {
    Hire(String),
    Question(String),
    Report(ReportRetry),
}

impl Request {
    /// Keep a refused report in view across attempts. Sending it still
    /// requires the exact attempt that was displayed when the user clicked.
    fn same_selection(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Report(a), Self::Report(b)) => {
                a.session == b.session && a.bot == b.bot && a.id == b.id
            }
            _ => self == other,
        }
    }
}

#[derive(Default, PartialEq, Eq)]
struct Pending {
    requests: Vec<Request>,
    seats: Option<TeamSize>,
}

pub(super) struct Requests {
    bot: String,
    session: i64,
    chat: WeakEntity<Conversation>,
    manager: WeakEntity<Bots>,
    roster: Entity<SharedRoster>,
    pending: Pending,
    selected: usize,
    evidence: bool,
    submitting: bool,
    error: Option<String>,
}

impl Requests {
    pub(super) fn attach(
        id: &str,
        view: &Entity<Conversation>,
        roster: Entity<SharedRoster>,
        cx: &mut Context<Bots>,
    ) -> Entity<Self> {
        let session = view.read(cx).summary.id;
        let manager = cx.weak_entity();
        cx.new_entity(|cx| {
            cx.observe(&roster, |this: &mut Self, _, cx| this.refresh(cx))
                .detach();
            let mut requests = Self {
                bot: id.to_owned(),
                session,
                chat: view.downgrade(),
                manager,
                roster,
                pending: Pending::default(),
                selected: 0,
                evidence: false,
                submitting: false,
                error: None,
            };
            requests.refresh(cx);
            requests
        })
    }

    fn pending(&self, cx: &App) -> Pending {
        let shared = self.roster.read(cx);
        let Some(roster) = shared.committed() else {
            return Pending::default();
        };
        if roster.get(&self.bot).and_then(|bot| bot.session_id) != Some(self.session) {
            return Pending::default();
        }
        let mut requests: Vec<_> = shared
            .team()
            .proposals
            .iter()
            .filter(|p| {
                p.source.session == self.session
                    && p.candidate.created_by.as_ref() == Some(&self.bot)
            })
            .map(|p| Request::Hire(p.id.clone()))
            .collect();
        let seats = (!requests.is_empty()).then(|| shared.team().size(roster, Some(&self.bot)));
        if let Some(question) = shared.questions().get(&self.session) {
            requests.push(Request::Question(question.clone()));
        }
        requests.extend(
            shared
                .report_retries()
                .iter()
                .filter(|r| r.session == self.session && r.bot == self.bot)
                .cloned()
                .map(Request::Report),
        );
        Pending { requests, seats }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let pending = self.pending(cx);
        if self.pending == pending {
            return;
        }
        // A different proposal arriving or expiring must never change the
        // meaning of a visible Hire button or expose the previous evidence.
        let selected = self
            .pending
            .requests
            .get(self.selected)
            .and_then(|current| {
                pending
                    .requests
                    .iter()
                    .position(|r| current.same_selection(r))
            });
        if selected.is_none() {
            self.evidence = false;
            self.error = None;
        }
        self.selected = selected.unwrap_or_default();
        self.pending = pending;
        cx.notify();
    }

    fn decide(&mut self, id: &str, decision: HireDecision, cx: &mut Context<Self>) {
        self.refresh(cx);
        if self.submitting
            || !matches!(self.pending.requests.get(self.selected), Some(Request::Hire(current)) if current == id)
            || matches!(decision, HireDecision::Hire(size) if self.pending.seats != Some(size))
        {
            return;
        }
        self.submitting = true;
        self.error = None;
        let id = id.to_owned();
        let saved = self.roster.update(cx, |shared, cx| {
            shared.review_hire(id.clone(), decision, cx)
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = saved.recv().await.unwrap_or_else(|_| {
                Err("Couldn’t confirm the team change. Check your team before retrying.".into())
            });
            let _ = this.update(cx, |this, cx| {
                this.submitting = false;
                this.refresh(cx);
                if matches!(this.pending.requests.get(this.selected), Some(Request::Hire(current)) if current == &id) {
                    this.error = result.err();
                }
                cx.notify();
            });
        }).detach();
    }

    fn next_request(&self, cx: &Context<Self>) -> Option<Div> {
        let count = self.pending.requests.len();
        (count > 1).then(|| {
            secondary_button("bot-request-next", "Next request", false, self.submitting)
                .debug_selector(|| "bot-request-next".into())
                .child(format!("{} of {count}", self.selected + 1))
                .child(icon("chevron-right", 12.))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.submitting && this.pending.requests.len() > 1 {
                        this.selected = (this.selected + 1) % this.pending.requests.len();
                        this.evidence = false;
                        this.error = None;
                        cx.notify();
                    }
                }))
        })
    }

    fn report(&self, retry: &ReportRetry, cx: &Context<Self>) -> Div {
        let waiting = self.roster.read(cx).questions().contains_key(&self.session);
        let busy = self
            .chat
            .upgrade()
            .is_none_or(|chat| !chat.read(cx).can_receive_cards(cx));
        let explanation = if waiting {
            "Answer the open question before retrying this report."
        } else if busy {
            "Wait for this chat to finish before retrying the report."
        } else {
            &retry.reason
        };
        let title = format!("Report waiting · {}", retry.title);
        let unconfirmed = retry.unconfirmed;
        let retry = retry.clone();
        let received = retry.clone();
        request_panel("bot-report-request", &title)
            .child(div().flex().items_center().gap_2()
                .child(icon("message-square", 15.).text_color(warning()))
                .child(heading(title))
                .children(self.next_request(cx)))
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().min_w(px(140.)).flex_1().child(explanation.to_owned()))
                .when(unconfirmed, |d| d.child(
                    secondary_button("bot-report-received", "Mark this report as received", false, false)
                        .debug_selector(|| "bot-report-received".into())
                        .child("Mark received")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.refresh(cx);
                            if matches!(this.pending.requests.get(this.selected), Some(Request::Report(current)) if current == &received)
                                && let Some(manager) = this.manager.upgrade()
                            {
                                manager.update(cx, |bots, cx| bots.resolve_report(&received, true, cx));
                            }
                        })),
                ))
                .child(
                    secondary_button("bot-report-retry", if unconfirmed { "Send this report again" } else { "Retry report delivery" }, false, waiting || busy)
                        .debug_selector(|| "bot-report-retry".into())
                        .child(if unconfirmed { "Send again" } else { "Retry delivery" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.refresh(cx);
                            if matches!(this.pending.requests.get(this.selected), Some(Request::Report(current)) if current == &retry)
                                && let Some(manager) = this.manager.upgrade()
                            {
                                manager.update(cx, |bots, cx| {
                                    if retry.unconfirmed {
                                        bots.resolve_report(&retry, false, cx);
                                    } else {
                                        bots.retry_report(&retry, cx);
                                    }
                                });
                            }
                        })),
                ))
    }

    fn question(&self, text: &str, cx: &Context<Self>) -> Div {
        request_panel("bot-question-request", "Question for you")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("message-square", 15.).text_color(warning()))
                    .child(heading("Your input is needed"))
                    .children(self.next_request(cx))
                    .child(
                        secondary_button("bot-question-reply", "Reply in chat", false, false)
                            .debug_selector(|| "bot-question-reply".into())
                            .child("Reply")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(chat) = this.chat.upgrade() {
                                    window.focus(&chat.read(cx).input.focus_handle(cx), cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .id("bot-question-text")
                    .max_h(px(104.))
                    .overflow_y_scroll()
                    .child(text.to_owned()),
            )
    }

    fn hire(
        &self,
        proposal: &HireProposal,
        size: TeamSize,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let candidate = &proposal.candidate;
        let title = format!("Hire {}?", candidate.label());
        let preview = vorkspace_core::response::clip_body(&proposal.reason);
        let expandable =
            !size.expanding() && (proposal.evidence.is_some() || preview != proposal.reason);
        let expanded = self.evidence || size.expanding();
        let reason = if expanded {
            proposal.reason.clone()
        } else {
            preview
        };
        let details = div()
            .id(SharedString::from(format!(
                "hire-details-{}-{expanded}",
                proposal.id
            )))
            .max_h((window.viewport_size().height * 0.32).clamp(px(84.), px(320.)))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex_shrink_0().child(reason))
            .when_some(
                proposal.evidence.as_ref().filter(|_| expanded),
                |d, evidence| {
                    d.child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(
                        if size.expanding() {
                            "Why the team needs another seat"
                        } else {
                            "Supporting details"
                        },
                    ))
                    .child(
                        div()
                            .debug_selector(|| "hire-evidence".into())
                            .flex_shrink_0()
                            .text_color(content(0.8))
                            .child(evidence.clone()),
                    )
                },
            );
        // Keep the disclosure and both choices outside the scrolling text.
        let disclosure = expandable.then(|| {
            let label = if expanded {
                "Hide supporting details"
            } else {
                "Show supporting details"
            };
            button("hire-toggle-evidence", label, true)
                .debug_selector(|| "hire-toggle-evidence".into())
                .aria_expanded(expanded)
                .flex()
                .items_center()
                .gap_1()
                .text_color(content(0.78))
                .child(icon(
                    if expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    12.,
                ))
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.evidence = !this.evidence;
                    cx.notify();
                }))
        });
        let mut detail = candidate.specialty.clone();
        if let Some(config) = &candidate.initial_configuration {
            let effort = config.settings.effort.as_deref().unwrap_or("default");
            detail = format!(
                "{} · {} · {} · {} effort · {}",
                detail,
                Kind::display_label(&config.provider),
                config.settings.model.as_deref().unwrap_or("Default model"),
                crate::conversation::effort_name(effort),
                config.settings.access.label(),
            );
        }
        let blocked = size.expanding() && proposal.evidence.is_none();
        let seats = if blocked {
            "The team is full. Ask for a new proposal explaining the extra seat.".to_owned()
        } else if size.expanding() {
            format!(
                "Raise the team budget from {} to {}.",
                size.budget,
                size.headcount + 1
            )
        } else {
            format!(
                "{} of {} seats after hiring",
                size.headcount + 1,
                size.budget
            )
        };
        let approve = if size.expanding() {
            "Add a seat and hire"
        } else {
            "Hire"
        };
        let id = proposal.id.clone();
        let decline = id.clone();
        request_panel("bot-hire-request", &title)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(avatar::bot_avatar(candidate, "idle", 26.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(heading(title))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(content(0.7))
                                    .child(detail),
                            ),
                    )
                    .children(self.next_request(cx)),
            )
            .child(details)
            .children(disclosure)
            .when_some(self.error.clone(), |d, msg| {
                d.child(div().text_color(warning()).child(msg))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .min_w(px(125.))
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(if size.expanding() {
                                warning()
                            } else {
                                content(0.7)
                            })
                            .child(seats),
                    )
                    .child(
                        secondary_button(
                            "hire-decline",
                            "Keep current team",
                            false,
                            self.submitting,
                        )
                        .debug_selector(|| "hire-decline".into())
                        .child("Keep current team")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.decide(&decline, HireDecision::Decline, cx);
                        })),
                    )
                    .when(!blocked, |d| {
                        d.child(
                            primary_button(
                                SharedString::from(format!("hire-approve-{}", proposal.id)),
                                approve,
                                self.submitting,
                            )
                            .debug_selector(|| "hire-approve".into())
                            .child(approve)
                            .on_click(cx.listener(
                                move |this, event, _, cx| {
                                    if crate::controls::repeated(event) {
                                        return;
                                    }
                                    this.decide(&id, HireDecision::Hire(size), cx);
                                },
                            )),
                        )
                    }),
            )
    }
}

fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

fn request_panel(id: &'static str, title: &str) -> Div {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Group)
        .aria_label(title)
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .rounded_t(px(radius::CONTAINER))
        .border_1()
        .border_b_0()
        .border_color(content(0.1))
        .bg(content(0.03))
        .text_size(px(13.))
        .line_height(px(19.))
        .px(px(12.))
        .py(px(10.))
}

impl Render for Requests {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.pending.requests.get(self.selected) {
            Some(Request::Question(text)) => self.question(text, cx),
            Some(Request::Report(retry)) => self.report(retry, cx),
            Some(Request::Hire(id)) => {
                let shared = self.roster.read(cx);
                let proposal = shared.team().proposals.iter().find(|p| p.id == *id);
                match (proposal, self.pending.seats) {
                    (Some(proposal), Some(size)) => self.hire(proposal, size, window, cx),
                    _ => div(),
                }
            }
            None => div(),
        }
    }
}
