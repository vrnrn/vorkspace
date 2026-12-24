//! Approval prompts appear above the message box without moving the input.
use super::*;
use std::cell::RefCell;
use vorkspace_ui::radius;
use vorkui::{Div, Pixels};

#[derive(Default)]
pub(super) struct State {
    current: RefCell<Option<String>>,
    slide: RefCell<Option<vorkspace_ui::pane_motion::PaneSlide>>,
}

impl State {
    fn sync(&self, id: Option<&str>, animate: bool) {
        let mut current = self.current.borrow_mut();
        if current.as_deref() != id {
            *current = id.map(str::to_owned);
            *self.slide.borrow_mut() = (animate && id.is_some())
                .then(|| vorkspace_ui::pane_motion::PaneSlide::new(0., 1., 40.));
        } else if !animate {
            self.slide.borrow_mut().take();
        }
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

fn card(id: &'static str, classic_layout: bool) -> Div {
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

    pub(super) fn approval_shelf(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.composer_anchor.get().map(|bounds| bounds.size.width);
        self.approval_ui.sync(
            self.approvals.front().map(|approval| approval.id.as_str()),
            width.is_some(),
        );
        let Some(approval) = self.approvals.front().filter(|_| self.can_answer()) else {
            return div().into_any_element();
        };
        let ink = vorkspace_ui::fluid::on_ink();
        let deny_id = approval.id.clone();
        let session_id = approval.id.clone();
        let allow_id = approval.id.clone();
        let card = card("approval-request", self.classic_layout)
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
                        .max_h(px(180.))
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
                                this.decide_notification_request(&deny_id, Decision::Deny, cx);
                            })),
                    )
                    .when(approval.can_remember, |d| {
                        d.child(
                            approval_button("approval-session", "Allow for this session")
                                .bg(content(0.06))
                                .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.decide_notification_request(
                                        &session_id,
                                        Decision::Session,
                                        cx,
                                    );
                                })),
                        )
                    })
                    .child(
                        approval_button("approval-allow", "Allow once")
                            .bg(content(1.))
                            .text_color(ink)
                            .font_weight(vorkui::FontWeight::MEDIUM)
                            .hover(move |s| s.bg(content(0.85)).text_color(ink))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.decide_notification_request(&allow_id, Decision::Allow, cx);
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
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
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
