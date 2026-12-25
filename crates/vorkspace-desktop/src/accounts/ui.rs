use super::*;
use crate::controls::secondary_button;
use vorkspace_ui::{radius, theme::*};
use vorkui::{FontWeight, MouseButton, Role, div, px};

impl Render for Accounts {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(signin) = &self.signin else {
            return div().into_any_element();
        };
        let kind = signin.kind;
        let complete = signin.complete;
        let failed = signin.error.is_some();
        let title = if complete {
            format!("Signed in to {}", kind.label())
        } else if failed {
            "Authentication required".into()
        } else {
            "Waiting for browser…".into()
        };
        let error = signin.error.clone();
        if !self.dialog_presented {
            self.dialog_presented = true;
            self.previous_focus = window.focused(cx);
            window.focus(&self.dialog_focus, cx);
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(vorkui::rgba(0x00000066))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("provider-signin-panel")
                    .role(Role::Dialog)
                    .aria_label("Authentication required")
                    .track_focus(&self.dialog_focus)
                    .on_action(cx.listener(
                        |this, _: &vorkspace_ui::actions::DismissMenu, window, cx| {
                            this.close_auth(window, cx)
                        },
                    ))
                    .w(px(400.))
                    .rounded(px(radius::SURFACE))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(pane_fill())
                    .p_6()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().w_full().flex().justify_end().child(
                        icon_button("close-provider-signin", "Close sign-in", "close").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.close_auth(window, cx);
                            }),
                        ),
                    ))
                    .child(
                        div()
                            .size_16()
                            .rounded(px(radius::MODAL))
                            .bg(content(0.06))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(provider_icon(kind.id(), 36.)),
                    )
                    .child(
                        div()
                            .mt(px(14.))
                            .text_size(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(px(11.))
                            .text_color(content(0.45))
                            .child(if complete {
                                "You can retry your last message now."
                            } else {
                                "The provider CLI opens its browser to complete sign-in."
                            }),
                    )
                    .child(
                        secondary_button(
                            "provider-auth-action",
                            if complete {
                                "Continue"
                            } else if failed {
                                "Retry sign-in"
                            } else {
                                "Waiting for browser"
                            },
                            true,
                            !complete && !failed,
                        )
                        .mt_4()
                        .child(if complete {
                            "Continue"
                        } else if failed {
                            "Retry sign-in"
                        } else {
                            "Waiting for browser…"
                        })
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if complete {
                                    this.close_auth(window, cx);
                                } else if failed {
                                    this.begin_auth(kind, cx);
                                }
                            },
                        )),
                    )
                    .children(error.map(|error| {
                        div()
                            .id("provider-signin-error")
                            .role(Role::Alert)
                            .mt_2()
                            .text_size(px(10.))
                            .text_color(vorkspace_ui::theme::danger())
                            .child(error)
                    })),
            )
            .into_any_element()
    }
}

impl Accounts {
    fn close_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(signin) = self.signin.take() {
            signin.cancel.store(true, Ordering::Relaxed);
        }
        self.dialog_presented = false;
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }
}
