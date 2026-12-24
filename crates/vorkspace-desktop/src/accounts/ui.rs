use super::*;
use crate::controls::secondary_button;
use vorkspace_ui::{radius, theme::*};
use vorkui::{AnyElement, FontWeight, MouseButton, Role, SharedString, div, px};

impl Accounts {
    pub(crate) fn settings_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        accounts::PROVIDERS
            .into_iter()
            .map(|kind| {
                let identity = self.identities.get(&kind).and_then(Option::as_ref);
                let email = identity.and_then(|identity| identity.email.as_deref());
                let detail = if let Some(email) = email {
                    self.identity_label(kind, email.into(), cx)
                } else {
                    let label = identity
                        .and_then(|identity| identity.name.as_deref())
                        .unwrap_or(if self.reads.contains_key(&kind) {
                            "Checking…"
                        } else {
                            "Managed by the CLI"
                        });
                    div().truncate().child(label.to_owned()).into_any_element()
                };
                let busy = self.signin.is_some();
                div()
                    .px_4()
                    .py_3()
                    .flex()
                    .items_center()
                    .gap_3()
                    .border_b_1()
                    .border_color(content(0.05))
                    .child(provider_icon(kind.id(), 20.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(kind.label()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(content(0.58))
                                    .child(detail),
                            ),
                    )
                    .child(
                        secondary_button(
                            SharedString::from(format!("signin-{}", kind.id())),
                            format!("Sign in to {}", kind.label()),
                            false,
                            busy,
                        )
                        .child("Sign in")
                        .when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| this.begin_auth(kind, cx)))
                        }),
                    )
                    .into_any_element()
            })
            .collect()
    }
    fn identity_label(&self, key: Kind, text: String, cx: &mut Context<Self>) -> AnyElement {
        if !self.mask_emails {
            return div().min_w_0().truncate().child(text).into_any_element();
        }
        let masked = !self.revealed.contains(&key);
        div()
            .id(SharedString::from(format!("account-email-{}", key.id())))
            .role(Role::Button)
            .map(tab_reachable)
            .aria_label(if masked { "Reveal email" } else { "Hide email" })
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .child(if masked { "Email hidden".into() } else { text })
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.mask_emails && !this.revealed.remove(&key) {
                    this.revealed.insert(key);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }
}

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
