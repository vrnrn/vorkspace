//! Pending approval/question cards and request-level announcement bookkeeping.
use std::collections::HashMap;
use vorkspace_core::agent::Decision;
use vorkspace_core::process::TurnToken;
use vorkspace_ui::theme::*;
use vorkui::{Context, EventEmitter, Role, SharedString, div, prelude::*, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum InputKind {
    Approval,
    Question,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingInput {
    /// Provider IDs can be reused on the very next turn. Stored Bot decisions
    /// have their own durable IDs and do not belong to a provider turn.
    pub turn: Option<TurnToken>,
    pub request_id: String,
    pub kind: InputKind,
    pub label: String,
    /// The exact command or path being approved, shown in the fixed font.
    pub detail: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SessionInputs {
    pub session_id: String,
    pub title: String,
    /// Provider key accepted by `theme::provider_icon`.
    pub provider: String,
    pub harness: String,
    /// Approvals in transcript order, followed by the pending question(s).
    pub pending: Vec<PendingInput>,
    /// Active tab, focused pane, and focused composer must all match.
    pub conversation_focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct InputKey {
    pub session_id: String,
    pub kind: InputKind,
    pub request_id: String,
}
pub(crate) type Request = (InputKey, Option<TurnToken>);

impl PendingInput {
    fn request(&self, session_id: &str) -> Request {
        (self.key(session_id), self.turn.clone())
    }

    fn key(&self, session_id: &str) -> InputKey {
        InputKey {
            session_id: session_id.to_owned(),
            kind: self.kind,
            request_id: self.request_id.clone(),
        }
    }
}
impl SessionInputs {
    fn notice(&self) -> Option<&PendingInput> {
        self.pending
            .iter()
            .find(|p| p.kind == InputKind::Question)
            .or_else(|| {
                self.pending
                    .iter()
                    .rev()
                    .find(|p| p.kind == InputKind::Approval)
            })
    }
}

pub(crate) enum Action {
    Hide(Vec<Request>),
    OpenHome,
    OpenSession {
        session_id: String,
    },
    Decide {
        request: Request,
        decision: Box<Decision>,
    },
}

/// Mirrors useInputNotifications: coalesce each update per session, retain
/// unannounced requests, and forget resolved keys. Mark before policy checks.
#[derive(Default)]
pub(crate) struct InputAnnouncements {
    notified: HashMap<InputKey, Option<TurnToken>>,
    hidden_cards: HashMap<InputKey, Option<TurnToken>>,
}
impl InputAnnouncements {
    pub(crate) fn hide_cards(&mut self, requests: &[Request]) {
        self.hidden_cards.extend(requests.iter().cloned());
    }

    /// Only filter the on-screen cards, after counting and announcing all requests.
    pub(crate) fn filter_cards(&self, sessions: &mut [SessionInputs]) {
        if !self.hidden_cards.is_empty() {
            for session in sessions {
                let id = &session.session_id;
                session
                    .pending
                    .retain(|input| self.hidden_cards.get(&input.key(id)) != Some(&input.turn));
            }
        }
    }

    pub(crate) fn reconcile(
        &mut self,
        sessions: &[SessionInputs],
    ) -> Vec<(SessionInputs, PendingInput)> {
        let pending: HashMap<_, _> = sessions
            .iter()
            .flat_map(|s| s.pending.iter().map(|p| p.request(&s.session_id)))
            .collect();
        self.notified
            .retain(|key, turn| pending.get(key) == Some(turn));
        self.hidden_cards
            .retain(|key, turn| pending.get(key) == Some(turn));
        let mut announcements = Vec::new();
        for session in sessions {
            if let Some(input) = session
                .pending
                .iter()
                .find(|p| self.notified.get(&p.key(&session.session_id)) != Some(&p.turn))
            {
                self.notified
                    .insert(input.key(&session.session_id), input.turn.clone());
                announcements.push((session.clone(), input.clone()));
            }
        }
        announcements
    }
}

#[derive(Default, PartialEq, Eq)]
struct QuestionGroup {
    names: Vec<String>,
    requests: Vec<Request>,
}

#[derive(Default)]
pub(crate) struct ApprovalNotices {
    notices: Vec<(SessionInputs, PendingInput)>,
    /// A single provider form may contain several questions. Summarize
    /// by conversation, keeping approvals as individual action notices.
    questions: Option<QuestionGroup>,
}
impl EventEmitter<Action> for ApprovalNotices {}
impl ApprovalNotices {
    pub(crate) fn sync(&mut self, sessions: &[SessionInputs], cx: &mut Context<Self>) {
        let hidden = sessions.iter().filter(|s| !s.conversation_focused);
        let mut group = QuestionGroup::default();
        for session in hidden.clone() {
            let before = group.requests.len();
            group.requests.extend(
                session
                    .pending
                    .iter()
                    .filter(|p| p.kind == InputKind::Question)
                    .map(|p| p.request(&session.session_id)),
            );
            if group.requests.len() != before {
                group.names.push(session.title.clone());
            }
        }
        let questions = (group.names.len() > 1).then_some(group);
        let notices: Vec<_> = hidden
            .filter_map(|session| {
                let input = if questions.is_some() {
                    session
                        .pending
                        .iter()
                        .rev()
                        .find(|item| item.kind == InputKind::Approval)
                } else {
                    session.notice()
                }?;
                Some((session.clone(), input.clone()))
            })
            .collect();
        if self.notices != notices || self.questions != questions {
            self.notices = notices;
            self.questions = questions;
            cx.notify();
        }
    }
    fn hide_button(id: SharedString, requests: Vec<Request>, cx: &Context<Self>) -> vorkui::Div {
        icon_button("hide-request", "Hide notification", "close")
            .id(id.clone())
            .debug_selector(move || id.to_string())
            .absolute()
            .top(px(8.))
            .right(px(8.))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Action::Hide(requests.clone()))))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.notices.is_empty() && self.questions.is_none()
    }
}
impl Render for ApprovalNotices {
    fn render(&mut self, _: &mut vorkui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .children(self.notices.iter().map(|(session, input)| {
                let open_id = session.session_id.clone();
                let allow = input.request(&open_id);
                let deny = allow.clone();
                // Identify the request, not its place in the list. The next
                // request must never inherit a click meant for this one.
                let id = |part: &str| {
                    SharedString::from(format!(
                        "approval-toast-{part}-{}-{}",
                        session.session_id, input.request_id
                    ))
                };
                super::surface::toast_frame()
                    .id(id("card"))
                    .role(Role::Status)
                    .child(
                        div()
                            .id(id("open"))
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .cursor_pointer()
                            .px(px(14.))
                            .py_3()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Action::OpenSession {
                                    session_id: open_id.clone(),
                                })
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pr(px(24.))
                                    .child(provider_icon(&session.provider, 16.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(vorkui::FontWeight::SEMIBOLD)
                                            .child(session.title.clone()),
                                    )
                                    .child(vorkspace_ui::fluid::badge(
                                        if input.kind == InputKind::Question {
                                            "Question"
                                        } else {
                                            "Approval"
                                        },
                                        vorkspace_ui::theme::warning(),
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(19.5))
                                    .line_clamp(3)
                                    .text_color(content(0.7))
                                    .child(input.label.clone()),
                            )
                            .when(!input.detail.is_empty(), |d| {
                                d.child(
                                    div()
                                        .font_family(vorkspace_ui::fonts::FIXED_FONT)
                                        .text_size(px(11.5))
                                        .line_height(px(17.))
                                        .line_clamp(2)
                                        .text_color(content(0.85))
                                        .child(input.detail.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(content(0.4))
                                    .child(session.harness.clone()),
                            ),
                    )
                    .child(Self::hide_button(
                        id("hide"),
                        vec![input.request(&session.session_id)],
                        cx,
                    ))
                    .when(input.kind == InputKind::Approval, |card| {
                        card.child(
                            div()
                                .flex()
                                .gap_2()
                                .border_t_1()
                                .border_color(content(0.1))
                                .px(px(14.))
                                .py(px(10.))
                                // The inline card's order and words: decline
                                // first, the primary action last.
                                .child(
                                    crate::controls::secondary_button(
                                        id("deny"),
                                        "Deny",
                                        false,
                                        false,
                                    )
                                    .flex_1()
                                    .justify_center()
                                    .child("Deny")
                                    .on_click(cx.listener(
                                        move |_, _, _, cx| {
                                            cx.emit(Action::Decide {
                                                request: deny.clone(),
                                                decision: Box::new(Decision::Deny),
                                            })
                                        },
                                    )),
                                )
                                .child(
                                    crate::controls::primary_button(
                                        id("allow"),
                                        "Allow once",
                                        false,
                                    )
                                    .debug_selector({
                                        let session = session.session_id.clone();
                                        move || format!("approval-toast-allow-{session}")
                                    })
                                    .flex_1()
                                    .justify_center()
                                    .child("Allow once")
                                    .on_click(cx.listener(
                                        move |_, event, _, cx| {
                                            if crate::controls::repeated(event) {
                                                return;
                                            }
                                            cx.emit(Action::Decide {
                                                request: allow.clone(),
                                                decision: Box::new(Decision::Allow),
                                            })
                                        },
                                    )),
                                ),
                        )
                    })
            }))
            .when_some(self.questions.as_ref(), |d, group| {
                let title = format!("{} chats need answers · Open Home", group.names.len());
                let names = group.names.join(" · ");
                d.child(
                    super::surface::toast_frame()
                        .child(
                            div()
                                .id("questions-home")
                                .debug_selector(|| "questions-home".into())
                                .role(Role::Button)
                                .aria_label(format!("{title}. {names}."))
                                .map(vorkspace_ui::theme::tab_reachable)
                                .cursor_pointer()
                                .px(px(14.))
                                .py_3()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::OpenHome)))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(icon("message-square", 16.).text_color(warning()))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .flex_1()
                                                .truncate()
                                                .text_size(px(13.))
                                                .font_weight(vorkui::FontWeight::SEMIBOLD)
                                                .child(title),
                                        )
                                        .pr(px(24.)),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(content(0.7))
                                        .child(names),
                                ),
                        )
                        .child(Self::hide_button(
                            "hide-questions".into(),
                            group.requests.clone(),
                            cx,
                        )),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::{cell::Cell, rc::Rc};

    #[test]
    fn hiding_a_notice_does_not_hide_later_requests() {
        let session = |id: &str| SessionInputs {
            session_id: "9".into(),
            title: "Chief".into(),
            provider: "codex".into(),
            harness: "Codex".into(),
            pending: vec![PendingInput {
                turn: None,
                request_id: id.to_owned(),
                kind: InputKind::Question,
                label: "Which branch?".into(),
                detail: String::new(),
            }],
            conversation_focused: false,
        };
        let mut state = InputAnnouncements::default();
        let first = session("a");
        state.reconcile(std::slice::from_ref(&first));
        state.hide_cards(&[first.pending[0].request(&first.session_id)]);
        let mut next = session("b");
        next.pending.extend(first.pending.clone());
        state.filter_cards(std::slice::from_mut(&mut next));
        assert_eq!(next.pending, session("b").pending);
        state.reconcile(&[]);
        let mut reused = session("a");
        state.filter_cards(std::slice::from_mut(&mut reused));
        assert_eq!(reused.pending, first.pending);
    }

    #[test]
    fn questions_group_across_hidden_chats_while_approval_actions_stay_separate() {
        let cx = &mut vorkui::TestAppContext::new();
        let notices = cx.new_entity(|_| ApprovalNotices::default());
        let input = |kind| PendingInput {
            turn: None,
            request_id: "0".into(),
            kind,
            label: "Question".into(),
            detail: String::new(),
        };
        let mut sessions = ["Tempo", "Kit", "Sable"].map(|title| SessionInputs {
            session_id: title.into(),
            title: title.into(),
            provider: "codex".into(),
            harness: "Codex".into(),
            pending: vec![input(InputKind::Question)],
            conversation_focused: false,
        });
        notices.update(cx, |view, cx| {
            view.sync(&sessions, cx);
            assert!(!view.is_empty());
            assert!(view.notices.is_empty());
            assert_eq!(view.questions.as_ref().unwrap().names.len(), 3);
            sessions[0].pending.push(input(InputKind::Question));
            sessions[0].pending.push(input(InputKind::Approval));
            sessions[1].conversation_focused = true;
            view.sync(&sessions, cx);
            assert_eq!(view.questions.as_ref().unwrap().names, ["Tempo", "Sable"]);
            assert_eq!(view.notices.len(), 1);
            assert_eq!(view.notices[0].1.kind, InputKind::Approval);
            sessions[0].conversation_focused = true;
            view.sync(&sessions, cx);
            assert!(view.questions.is_none());
            assert_eq!(view.notices.len(), 1);
            assert_eq!(view.notices[0].0.title, "Sable");
            view.sync(&[], cx);
            assert!(view.is_empty());
        });
    }

    #[test]
    fn sync_notifies_only_when_visible_approval_notices_change() {
        let cx = &mut vorkui::TestAppContext::new();
        let notices = cx.new_entity(|_| ApprovalNotices::default());
        let count = Rc::new(Cell::new(0));
        let _observe = cx.update(|cx| {
            let count = count.clone();
            cx.observe(&notices, move |_, _| count.set(count.get() + 1))
        });
        let sessions = [SessionInputs {
            session_id: "session".into(),
            title: "Session".into(),
            provider: "provider".into(),
            harness: "harness".into(),
            pending: vec![PendingInput {
                turn: None,
                request_id: "request".into(),
                kind: InputKind::Approval,
                label: "Approve".into(),
                detail: String::new(),
            }],
            conversation_focused: false,
        }];
        notices.update(cx, |notices, cx| {
            notices.sync(&sessions, cx);
        });
        cx.run_until_parked();
        assert_eq!(count.get(), 1);
        notices.update(cx, |notices, cx| {
            notices.sync(&sessions, cx);
        });
        cx.run_until_parked();
        assert_eq!(count.get(), 1);
        notices.update(cx, |notices, cx| {
            notices.sync(&[], cx);
            assert!(notices.is_empty());
        });
        cx.run_until_parked();
        assert_eq!(count.get(), 2);
    }

    #[test]
    fn a_double_click_never_approves_the_request_that_takes_its_place() {
        let cx = &mut vorkui::TestAppContext::new();
        let session = |name: &str| SessionInputs {
            session_id: name.into(),
            title: name.into(),
            provider: "codex".into(),
            harness: "Codex".into(),
            pending: vec![PendingInput {
                turn: None,
                request_id: "0".into(),
                kind: InputKind::Approval,
                label: "Run a command".into(),
                detail: "cargo test".into(),
            }],
            conversation_focused: false,
        };
        let window = cx.add_window(|_, cx| {
            let mut notices = ApprovalNotices::default();
            notices.sync(&[session("first"), session("second")], cx);
            notices
        });
        let allowed = Rc::new(std::cell::RefCell::new(Vec::new()));
        let notices = window.root(cx).unwrap();
        let _subscription = cx.update(|cx| {
            let allowed = allowed.clone();
            cx.subscribe(&notices, move |notices, event: &Action, cx| {
                if let Action::Decide {
                    request: (key, _), ..
                } = event
                {
                    allowed.borrow_mut().push(key.session_id.clone());
                    // Deciding removes this card. The next one moves up.
                    notices.update(cx, |notices, cx| notices.sync(&[session("second")], cx));
                }
            })
        });
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let button = visual.debug_bounds("approval-toast-allow-first").unwrap();
        let position = button.center();
        for click_count in [1, 2] {
            visual.simulate_event(vorkui::MouseDownEvent {
                position,
                click_count,
                button: vorkui::MouseButton::Left,
                modifiers: Default::default(),
            });
            visual.simulate_event(vorkui::MouseUpEvent {
                position,
                click_count,
                button: vorkui::MouseButton::Left,
                modifiers: Default::default(),
            });
            visual.run_until_parked();
        }
        assert_eq!(*allowed.borrow(), ["first"]);
        visual.simulate_click(position, Default::default());
        assert_eq!(*allowed.borrow(), ["first", "second"], "a new click works");
    }
}
