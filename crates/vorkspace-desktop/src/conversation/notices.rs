use super::*;
use vorkspace_core::limit::Limit;
use vorkspace_ui::radius;

impl Conversation {
    pub(crate) fn refresh_models_after_harness_update(&mut self, cx: &mut Context<Self>) {
        self.refresh_catalog(cx);
        cx.notify();
    }

    pub(super) fn detect_sign_in(&mut self, provider: &str) {
        let kind = Kind::from_id(provider);
        if vorkspace_core::accounts::login_arguments(kind).is_none() {
            return;
        }
        let status = self.status.to_ascii_lowercase();
        if [
            "not signed in",
            "not authenticated",
            "authentication required",
            "please log in",
            "please login",
            "no longer signed in",
        ]
        .iter()
        .any(|s| status.contains(s))
        {
            self.sign_in = Some(kind);
        }
    }

    pub(super) fn auth_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let kind = self
            .sign_in
            .filter(|kind| kind.id() == self.summary.provider && !self.turn_in_flight())?;
        Some(
            div()
                .mx_2()
                .mb_2()
                .p_3()
                .rounded(px(radius::CONTAINER))
                .bg(content(0.04))
                .flex()
                .items_center()
                .gap_2()
                .child(provider_icon(kind.id(), 20.))
                .child(
                    div()
                        .flex_1()
                        .child(format!("Sign in to {} to continue", kind.label())),
                )
                .child(
                    crate::controls::secondary_button(
                        "conversation-sign-in",
                        "Sign in",
                        true,
                        false,
                    )
                    .child("Sign in")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if let Some(center) = crate::accounts::get(cx) {
                            center.update(cx, |center, cx| center.begin_auth(kind, cx));
                        }
                    })),
                )
                .into_any_element(),
        )
    }
    pub(super) fn detect_usage_limit(&mut self, cx: &mut Context<Self>) {
        if let Some(limit) = self
            .settings
            .usage_limit
            .clone()
            .or_else(|| Limit::from_error(&self.status))
        {
            self.settings.usage_limit = Some(limit);
            self.save_settings(cx);
            self.arm_limit_reset(cx);
            cx.notify();
        }
    }

    /// Reports wait while a provider is limited. Without this, work that
    /// finished overnight would wait for someone to open the chat.
    pub(super) fn arm_limit_reset(&mut self, cx: &mut Context<Self>) {
        self.limit_reset = self
            .settings
            .usage_limit
            .clone()
            .filter(|limit| limit.resets_at.is_some())
            .map(|limit| {
                cx.spawn(async move |this, cx| {
                    loop {
                        let left = limit.resets_at.unwrap_or_default()
                            - chrono::Utc::now().timestamp_millis();
                        if left <= 0 {
                            break;
                        }
                        // Timers stop while the Mac sleeps. Check the clock
                        // again instead of trusting one long wait.
                        let wait = left.clamp(1, 5 * 60 * 1000).unsigned_abs();
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(wait))
                            .await;
                    }
                    let _ = this.update(cx, |this, cx| {
                        if this.settings.usage_limit.as_ref() == Some(&limit) {
                            this.clear_usage_limit(cx);
                        }
                    });
                })
            });
    }

    fn clear_usage_limit(&mut self, cx: &mut Context<Self>) {
        self.settings.usage_limit = None;
        self.save_settings(cx);
        cx.emit(SessionChanged::Available);
        cx.notify();
    }

    // A refused Send is still editable. Only offer to continue when there
    // is a native thread and no unsent prompt to confuse with a retry.
    fn can_continue_after_limit(&self, cx: &vorkui::App) -> bool {
        self.assignment.is_none()
            && self.settings.usage_limit.is_some()
            && self.summary.provider_id.is_some()
            && !self.turn_in_flight()
            && !self.attaching
            && self.composer_draft.ready_for_replacement()
            && self.input.read(cx).content.is_empty()
            && self.attachments.is_empty()
    }

    fn retry_after_limit(&mut self, cx: &mut Context<Self>) {
        if !self.can_continue_after_limit(cx) {
            return;
        }
        self.launch_prompt("Continue from where you left off.".into(), cx);
    }

    pub(super) fn usage_notice(&self, bot: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let limit = self.settings.usage_limit.as_ref()?;
        let now = chrono::Utc::now().timestamp_millis();
        let kind = Kind::from_id(&self.summary.provider);
        let reset = limit.resets_at.map(|at| {
            if at <= now {
                return "Reset time has passed".to_owned();
            }
            let when = chrono::DateTime::from_timestamp_millis(at)
                .map(|d| {
                    let local = d.with_timezone(&chrono::Local);
                    let today = chrono::Local::now().date_naive() == local.date_naive();
                    local
                        .format(if today {
                            "%-I:%M %p"
                        } else {
                            "%b %-d, %-I:%M %p"
                        })
                        .to_string()
                })
                .unwrap_or_default();
            format!("Resets {when}")
        });

        let controls = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .when(bot, |d| {
                d.flex_wrap().child(
                    usage_button("usage-model-picker", "Choose another model")
                        .child("Change model")
                        .child(icon("chevron-down", 11.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_menu(ComposerMenu::Model, window, cx)
                        })),
                )
            })
            .when(self.can_continue_after_limit(cx), |d| {
                d.child(
                    usage_button("resume-usage-limit", "Continue now")
                        .child("Retry now")
                        .on_click(cx.listener(|this, _, _, cx| this.retry_after_limit(cx))),
                )
            })
            .child(
                usage_button("dismiss-usage-limit", "Dismiss usage limit notice")
                    .child(icon("close", 14.))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_usage_limit(cx);
                    })),
            );
        let heading = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.))
            .whitespace_nowrap()
            .child(icon("gauge", 14.).text_color(status(StatusColor::Warning, 1.)))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.85))
                    .child(if bot {
                        format!("{} usage limit reached", kind.label())
                    } else {
                        "Usage limit reached".into()
                    }),
            );
        let notice = div()
            .id("usage-limit-notice")
            .debug_selector(|| "usage-limit-notice".into())
            .role(Role::Status)
            .aria_label("Usage limit reached")
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(content(if bot { 0.6 } else { 0.55 }));
        Some(if bot {
            notice
                .mx(px(6.))
                .mb(px(8.))
                .rounded(px(radius::CONTAINER))
                .border_1()
                .border_color(status(StatusColor::Warning, 0.2))
                .bg(status(StatusColor::Warning, 0.06))
                .px(px(12.))
                .py(px(10.))
                .child(heading)
                .child(
                    div()
                        .pl(px(22.))
                        .child(
                            div()
                                .mt(px(4.))
                                .text_size(px(12.))
                                .line_height(px(19.5))
                                .text_color(content(0.6))
                                .child("Choose another model or retry when your limit resets."),
                        )
                        .children(
                            reset.map(|label| {
                                div().mt(px(4.)).text_color(content(0.45)).child(label)
                            }),
                        )
                        .child(controls.mt(px(8.))),
                )
                .into_any_element()
        } else {
            notice
                .px(px(8.))
                .child(
                    div()
                        .id("usage-limit-banner")
                        .debug_selector(|| "usage-limit-banner".into())
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded_t(px(radius::CONTAINER))
                        .border_1()
                        .border_b_0()
                        .border_color(status(StatusColor::Warning, 0.25))
                        .bg(status(StatusColor::Warning, 0.1))
                        .px(px(8.))
                        .child(heading)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .child(reset.unwrap_or_default()),
                        )
                        .child(controls),
                )
                .into_any_element()
        })
    }
}

fn usage_button(id: &'static str, label: &'static str) -> vorkui::Div {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .group(id)
        .role(Role::Button)
        .aria_label(label)
        .h(px(24.))
        .px(px(6.))
        .rounded(px(radius::CONTROL))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .whitespace_nowrap()
        .text_color(content(0.72))
        .cursor_pointer()
        .hover(|s| {
            s.bg(vorkspace_ui::fluid::hover(0.15))
                .text_color(content(1.))
        })
}
