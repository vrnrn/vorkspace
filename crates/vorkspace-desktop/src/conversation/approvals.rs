//! Approval prompts appear above the message box without moving the input.
use super::*;
use crate::notifications::approvals::InputKind;
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use vorkspace_core::process::TurnToken;
use vorkspace_ui::radius;
use vorkui::{Div, FocusHandle, Pixels};

// A provider may reuse a request ID after a restart or in a new turn.
// A displayed decision must only answer the request the user inspected.
struct Displayed {
    turn: Option<TurnToken>,
    request: Approval,
    epoch: usize,
}

#[derive(Default)]
pub(super) struct State {
    current: RefCell<Option<Rc<Displayed>>>,
    epoch: Cell<usize>,
    preferred: Cell<Option<InputKind>>,
    focus: OnceCell<FocusHandle>,
    slide: RefCell<Option<vorkspace_ui::pane_motion::PaneSlide>>,
}

impl State {
    fn sync(
        &self,
        request: Option<&Approval>,
        turn: Option<TurnToken>,
        animate: bool,
    ) -> Option<Rc<Displayed>> {
        let mut current = self.current.borrow_mut();
        if current.as_ref().map(|shown| (&shown.request, &shown.turn))
            != request.map(|request| (request, &turn))
        {
            self.epoch.set(self.epoch.get().wrapping_add(1));
            *current = request.map(|request| {
                Rc::new(Displayed {
                    request: request.clone(),
                    turn,
                    epoch: self.epoch.get(),
                })
            });
            *self.slide.borrow_mut() = (animate && request.is_some())
                .then(|| vorkspace_ui::pane_motion::PaneSlide::new(0., 1., 40.));
        } else if !animate {
            self.slide.borrow_mut().take();
        }
        current.clone()
    }
    fn card(&self, child: impl IntoElement, width: Pixels, window: &mut Window) -> AnyElement {
        let mut card = self.slide.borrow_mut();
        let Some(slide) = card.as_ref() else {
            return child.into_any_element();
        };
        let (progress, done) = slide.at(vorkspace_ui::clock::Instant::now());
        if done {
            *card = None;
            child.into_any_element()
        } else {
            reveal(child, width, progress, window)
        }
    }

    #[cfg(test)]
    fn elapsed(&self, elapsed: std::time::Duration) {
        if let Some(card) = self.slide.borrow().as_ref() {
            card.elapsed(elapsed);
        }
    }
}

fn reveal(
    child: impl IntoElement,
    width: Pixels,
    progress: f32,
    window: &mut Window,
) -> AnyElement {
    window.request_animation_frame();
    div()
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .child(vorkspace_ui::reveal::Disclosure::new(
            child, width, progress,
        ))
        .into_any_element()
}
fn shelf(id: &'static str) -> Div {
    div()
        .id(id)
        .px_2()
        .text_size(px(12.))
        .text_color(content(0.55))
}

fn card(id: impl Into<vorkui::ElementId>, classic_layout: bool) -> Div {
    let border_alpha = if classic_layout { 0.1 } else { 0.06 };
    div()
        .id(id)
        .rounded_t(px(radius::CONTAINER))
        .border_1()
        .border_b_0()
        .border_color(content(border_alpha))
        .bg(content(0.03))
        .px(px(10.))
        .py(px(2.))
}

impl Conversation {
    #[cfg(test)]
    pub(crate) fn sidebar_test_approval(&mut self, required: bool, cx: &mut Context<Self>) {
        self.approvals.clear();
        if required {
            self.approvals.push_back(Approval {
                id: "sidebar-fixture".into(),
                title: "Approve fixture command".into(),
                detail: String::new(),
                can_remember: false,
            });
        }
        cx.emit(SessionChanged::Attention);
        cx.notify();
    }

    pub(crate) fn prefer_provider_input(&self, kind: InputKind) {
        self.approval_ui.preferred.set(Some(kind));
    }

    pub(crate) fn showing_provider_approval(&self) -> bool {
        !self.approvals.is_empty()
            && (self.questions.is_empty()
                || self.approval_ui.preferred.get() == Some(InputKind::Approval))
    }

    pub(crate) fn focus_pending_approval(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.decision_turn().is_some() && !self.approvals.is_empty() {
            self.prefer_provider_input(InputKind::Approval);
            window.focus(self.approval_ui.focus.get_or_init(|| cx.focus_handle()), cx);
            cx.notify();
        }
    }

    /// Only one live decision card needs room above the composer. Switching
    /// requests moves the original card, retaining choices and typed answers.
    pub(super) fn inline_provider_requests(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let approvals = self.approvals.len();
        let questions = self.questions.len();
        let ui = &self.approval_ui;
        if approvals + questions == 0 || !self.can_answer() {
            ui.sync(None, None, false);
            if approvals + questions == 0 {
                ui.preferred.set(None);
            }
            return div().into_any_element();
        }
        let (kind, card) = if let Some((question, _)) = self
            .questions
            .front()
            .filter(|_| !self.showing_provider_approval())
        {
            ui.sync(None, None, false);
            (InputKind::Question, question.clone().into_any_element())
        } else {
            (InputKind::Approval, self.approval_shelf(window, cx))
        };
        if approvals + questions == 1 {
            return card;
        }
        div()
            .w_full()
            .flex_shrink_0()
            .child(self.request_navigation(kind, cx))
            .child(card)
            .into_any_element()
    }

    fn request_navigation(&self, kind: InputKind, cx: &mut Context<Self>) -> Div {
        let approvals = self.approvals.len();
        let questions = self.questions.len();
        let count = if kind == InputKind::Approval {
            approvals
        } else {
            questions
        };
        let tabs = [
            (
                InputKind::Question,
                "provider-questions",
                "question",
                questions,
            ),
            (
                InputKind::Approval,
                "provider-approvals",
                "approval",
                approvals,
            ),
        ];
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .px_2()
            .mb_1()
            .gap_1()
            .text_size(px(12.))
            .text_color(content(0.65))
            .children(
                tabs.into_iter()
                    .filter(|(_, _, _, n)| *n != 0)
                    .map(|(tab, id, label, n)| {
                        let label = format!("{n} {label}{}", if n == 1 { "" } else { "s" });
                        crate::controls::button(id, label.clone(), true)
                            .debug_selector(move || id.into())
                            .aria_selected(kind == tab)
                            .rounded(px(radius::CONTROL))
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .when(kind == tab, |d| {
                                d.bg(content(0.075)).text_color(content(0.95))
                            })
                            .hover(|s| s.bg(content(0.1)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.prefer_provider_input(tab);
                                cx.notify();
                            }))
                    }),
            )
            .when(count > 1, |d| {
                let label = match kind {
                    InputKind::Approval => "Next approval",
                    InputKind::Question => "Next question",
                };
                d.child(div().flex_1()).child(
                    crate::controls::button("provider-next", label, true)
                        .debug_selector(|| "provider-next".into())
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_2()
                        .py_1()
                        .rounded(px(radius::CONTROL))
                        .hover(|s| s.bg(content(0.1)))
                        .child("Next")
                        .child(icon("chevron-right", 11.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match kind {
                                InputKind::Approval if this.approvals.len() > 1 => {
                                    this.approvals.rotate_left(1)
                                }
                                InputKind::Question if this.questions.len() > 1 => {
                                    this.questions.rotate_left(1)
                                }
                                _ => return,
                            }
                            this.prefer_provider_input(kind);
                            cx.notify();
                        })),
                )
            })
    }

    fn decide_displayed(
        &mut self,
        shown: &Rc<Displayed>,
        decision: Decision,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .approval_ui
            .current
            .borrow()
            .as_ref()
            .is_some_and(|card| Rc::ptr_eq(card, shown));
        if current
            && shown.turn.is_some()
            && shown.turn == self.decision_turn()
            && self.approvals.front() == Some(&shown.request)
        {
            self.decide_notification_request(&shown.request.id, decision, cx);
        }
    }

    fn approval_shelf(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.composer_anchor.get().map(|bounds| bounds.size.width);
        let Some(approval) = self.approvals.front() else {
            return div().into_any_element();
        };
        let shown = self
            .approval_ui
            .sync(Some(approval), self.decision_turn(), width.is_some())
            .unwrap();
        let ink = vorkspace_ui::fluid::on_ink();
        let deny = shown.clone();
        let remember = shown.clone();
        let card = card(("approval-request", shown.epoch), self.classic_layout)
            .debug_selector(|| "approval-request".into())
            .track_focus(self.approval_ui.focus.get_or_init(|| cx.focus_handle()))
            .tab_stop(false)
            .role(Role::Group)
            .aria_label(approval.title.clone())
            .child(
                div()
                    .min_h(px(32.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon("square-lock", 14.).text_color(vorkspace_ui::theme::warning()))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .py_1()
                            .text_color(content(0.75))
                            .child(approval.title.clone()),
                    ),
            )
            .when(!approval.detail.is_empty(), |card| {
                card.child(
                    div()
                        .id("approval-detail")
                        .role(Role::Label)
                        .aria_label(approval.detail.clone())
                        .border_t_1()
                        .border_color(content(0.05))
                        .py_1()
                        .max_h((window.viewport_size().height * 0.24).clamp(px(50.), px(180.)))
                        .overflow_y_scroll()
                        .font_family(vorkspace_ui::fonts::FIXED_FONT)
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.75))
                        .child(approval.detail.clone()),
                )
            })
            .child(
                div()
                    .py_1()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        approval_button("approval-deny", "Deny")
                            .text_color(content(0.5))
                            .hover(|s| {
                                s.bg(vorkspace_ui::fluid::hover(0.08))
                                    .text_color(content(0.9))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decide_displayed(&deny, Decision::Deny, cx);
                            })),
                    )
                    .when(approval.can_remember, |d| {
                        d.child(
                            approval_button("approval-session", "Allow for this chat")
                                .bg(content(0.06))
                                .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                                .on_click(cx.listener(move |this, event, _, cx| {
                                    if crate::controls::repeated(event) {
                                        return;
                                    }
                                    this.decide_displayed(&remember, Decision::Session, cx);
                                })),
                        )
                    })
                    .child(
                        approval_button("approval-allow", "Allow once")
                            .bg(content(1.))
                            .text_color(ink)
                            .font_weight(vorkui::FontWeight::MEDIUM)
                            .hover(move |s| s.bg(content(0.85)).text_color(ink))
                            .on_click(cx.listener(move |this, event, _, cx| {
                                if crate::controls::repeated(event) {
                                    return;
                                }
                                this.decide_displayed(&shown, Decision::Allow, cx);
                            })),
                    ),
            );
        let card_width = (width.unwrap_or_default() - px(16.)).max(px(0.));
        shelf("approval-shelf")
            .debug_selector(|| "approval-shelf".into())
            .child(self.approval_ui.card(card, card_width, window))
            .into_any_element()
    }
}

fn approval_button(id: &'static str, label: &'static str) -> vorkui::Div {
    crate::controls::button(id, label, true)
        .debug_selector(move || id.into())
        .cursor_pointer()
        .flex_shrink_0()
        .h(px(26.))
        .px(px(10.))
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .text_size(px(12.))
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

#[cfg(test)]
mod tests;
