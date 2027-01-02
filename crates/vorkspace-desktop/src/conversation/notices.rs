use super::*;
use vorkspace_core::limit::Limit;
use vorkspace_ui::radius;

const DETAILS_LINE: f32 = 17.;

impl Conversation {
    pub(crate) fn refresh_models_after_harness_update(&mut self, cx: &mut Context<Self>) {
        self.refresh_catalog(cx);
        cx.notify();
    }

    pub(super) fn clear_sign_in(&mut self) {
        self.sign_in = None;
        self.sign_in_event = None;
    }

    fn needs_sign_in(status: &str) -> bool {
        let status = status.to_ascii_lowercase();
        [
            "not signed in",
            "not logged in",
            "not authenticated",
            "authentication required",
            "login required",
            "please sign in",
            "please log in",
            "please login",
            "no longer signed in",
        ]
        .iter()
        .any(|s| status.contains(s))
    }

    /// The receiving CLI's diagnostics must not become the sending Bot's
    /// reply, tool output or stored handoff. Only pass on a useful next step.
    pub(crate) fn peer_failure(status: &str) -> &'static str {
        if Self::needs_sign_in(status) {
            "The recipient’s provider is not signed in."
        } else if Limit::from_error(status).is_some() {
            "The recipient has reached its usage limit."
        } else if status.contains("no active turn to steer") {
            "The recipient has no active turn to steer."
        } else {
            "Check the recipient’s chat before trying again."
        }
    }

    pub(super) fn detect_sign_in(&mut self, cx: &mut Context<Self>) {
        let kind = Kind::from_id(&self.summary.provider);
        if vorkspace_core::accounts::login_arguments(kind).is_some()
            && Self::needs_sign_in(&self.status)
        {
            self.sign_in = Some(kind);
            self.sign_in_event = crate::accounts::get(cx).map(|accounts| {
                cx.subscribe(
                    &accounts,
                    |this, _, signed_in: &crate::accounts::SignedIn, cx| {
                        if this.sign_in == Some(signed_in.0) {
                            this.clear_sign_in();
                            this.refresh_catalog(cx);
                            cx.notify();
                        }
                    },
                )
            });
        }
    }

    /// Only one place should ask the user for the next step. `status` can
    /// contain arbitrary CLI output, including paths and entire tracebacks.
    pub(super) fn has_recovery_notice(&self) -> bool {
        self.unconfirmed_submission.is_some()
            || self.settings.usage_limit.is_some()
            || self.sign_in.is_some()
    }

    pub(super) fn provider_status(&self, cx: &vorkui::App) -> Option<&'static str> {
        if self.history_loading()
            || self.has_recovery_notice()
            || self.composer_draft.refusal.is_some()
        {
            return None;
        }
        if self.history_read == history::ReadState::Failed {
            return Some("Reopen this chat to load its history.");
        }
        if self.turn.state == TurnState::Unconfirmed {
            return Some(self.failure_text());
        }
        if self.turn_in_flight() {
            return None;
        }
        match self.status.as_str() {
            turn_driver::RECONNECTING if turn_driver::startup_error(cx).is_some() => {
                Some(turn_driver::RECONNECTING)
            }
            turn_driver::SETTLING if !turn_driver::available(&self.store, self.summary.id, cx) => {
                Some(turn_driver::SETTLING)
            }
            _ => None,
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
            .as_ref()
            .and_then(|limit| limit.resets_at)
            .map(|at| {
                cx.spawn(async move |this, cx| {
                    // Use the same calendar deadline as scheduled work. A Mac can
                    // sleep through the reset without the chat polling every five minutes.
                    crate::wait_until(at.max(0) as u64, cx).await;
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .settings
                            .usage_limit
                            .as_ref()
                            .is_some_and(|limit| limit.resets_at == Some(at))
                        {
                            this.clear_usage_limit(cx);
                        }
                    });
                })
            });
    }

    fn clear_usage_limit(&mut self, cx: &mut Context<Self>) {
        self.limit_reset = None;
        self.settings.usage_limit = None;
        self.save_settings(cx);
        cx.emit(SessionChanged::Available);
        cx.notify();
    }

    // A refused Send is still editable. Only offer to continue when there
    // is a native thread and no unsent prompt to confuse with a retry.
    fn can_continue(&self, cx: &vorkui::App) -> bool {
        self.summary.provider_id.is_some()
            && self.unconfirmed_submission.is_none()
            && self.turn.state != TurnState::Unconfirmed
            && (!self.turn_failed() || self.transcript.read(cx).active_turn().is_some())
            && self.composer_vacant(cx)
    }

    /// Nothing is running and there is no unsent prompt to overwrite.
    pub(super) fn composer_vacant(&self, cx: &vorkui::App) -> bool {
        let input = self.input.read(cx);
        self.assignment.is_none()
            && !self.turn_in_flight()
            && !self.attaching
            && self.pending_attachments.is_empty()
            && self.composer_draft.ready_for_replacement()
            && input.content.is_empty()
            && !input.is_composing()
            && self.attachments.is_empty()
    }

    fn continue_turn(&mut self, cx: &mut Context<Self>) {
        if !self.can_continue(cx) {
            return;
        }
        self.launch_prompt("Continue from where you left off.".into(), cx);
    }

    /// Don't offer an earlier user message if a background report failed.
    fn failed_prompt(&self, cx: &vorkui::App) -> Option<usize> {
        let view = self.transcript.read(cx);
        // A transport failure can leave the last *successful* prompt at
        // the end of history. Never recall it as part of this failed send.
        view.active_turn()?;
        let rows = view.source_rows();
        let turn = rows
            .iter()
            .rposition(|row| row.first && row.ends_response())?;
        (rows[turn].role == "user").then_some(turn)
    }

    /// Only an explicit Details click should format or display provider output.
    pub(super) fn failure_reason(&self) -> Option<&str> {
        let reason = if self.composer_draft.refusal == Some(composer_draft::KEPT) {
            self.composer_draft.reason.as_deref()?
        } else if self.composer_draft.refusal.is_none() && self.turn_failed() {
            &self.status
        } else {
            return None;
        };
        let reason = reason.trim();
        (!matches!(reason, "" | "Ready" | "Stopped")).then_some(reason)
    }

    pub(super) fn details_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<vorkui::Div> {
        self.failure_reason()?;
        let open = self.turn.details_scroll.is_some();
        let label = if open { "Hide details" } else { "Details" };
        Some(
            usage_button(id, label)
                .map(vorkspace_ui::theme::tab_reachable)
                .aria_expanded(open)
                .child(label)
                .on_key_down(cx.listener(Self::scroll_details))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.turn.details_scroll = this
                        .turn
                        .details_scroll
                        .is_none()
                        .then(vorkui::ScrollHandle::new);
                    cx.notify();
                })),
        )
    }

    pub(super) fn details_text(&self, cx: &mut Context<Self>) -> Option<vorkui::Div> {
        let scroll = self.turn.details_scroll.as_ref()?;
        let text = vorkspace_core::response::limit(self.failure_reason()?, 600);
        Some(
            div()
                .id("failure-details")
                .debug_selector(|| "failure-details".into())
                .role(Role::Status)
                .aria_label(text.clone())
                .aria_description("Use Up and Down to scroll.")
                .map(vorkspace_ui::theme::tab_reachable)
                .on_key_down(cx.listener(Self::scroll_details))
                .track_scroll(scroll)
                .w_full()
                .max_h(px(120.))
                .overflow_y_scroll()
                .text_size(px(12.))
                .line_height(px(DETAILS_LINE))
                .text_color(content(0.65))
                .child(text),
        )
    }

    fn scroll_details(
        &mut self,
        event: &vorkui::KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scroll) = &self.turn.details_scroll else {
            return;
        };
        if !event.keystroke.modifiers.none() || scroll.max_offset().y == px(0.) {
            return;
        }
        let line = px(DETAILS_LINE);
        let page = (scroll.bounds().size.height - line).max(line);
        let offset = scroll.offset();
        let end = -scroll.max_offset().y;
        let y = match event.keystroke.key.as_str() {
            "up" => offset.y + line,
            "down" => offset.y - line,
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => end,
            _ => return,
        }
        .clamp(end, px(0.));
        cx.stop_propagation();
        if offset.y != y {
            scroll.set_offset(vorkui::point(offset.x, y));
            cx.notify();
        }
    }

    /// A refused send keeps its draft. Only offer recovery for accepted work.
    pub(super) fn failure_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let restored = self.turn.state == TurnState::Idle
            && self.turn.interrupted_revision.is_some()
            && self.turn.interrupted_revision == self.loaded_history_revision
            && self.settings.pending_provider_switch.is_none()
            && self
                .transcript
                .read(cx)
                .source_rows()
                .last()
                .is_some_and(|row| row.role == "error");
        if !(self.turn_failed() || restored)
            || self.history_unloaded
            || self.history_loading()
            || self.has_recovery_notice()
            || self.composer_draft.refusal.is_some()
            || !self.composer_vacant(cx)
        {
            return None;
        }
        let prompt = self.failed_prompt(cx).is_some();
        let resume = self.can_continue(cx);
        if !prompt && !resume {
            return None;
        }
        let details = self.details_button("failed-turn-details", cx);
        let row = div()
            .id("failed-turn-notice")
            .debug_selector(|| "failed-turn-notice".into())
            .role(Role::Status)
            .aria_label("Pick up where you left off")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(6.))
            .pb(px(4.))
            .text_size(px(12.))
            .line_height(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(content(0.85))
                    .child("Pick up where you left off"),
            )
            // Part of the turn may already have run, so the prompt goes back
            // to the composer to be checked instead of being sent again.
            .when(prompt, |d| {
                d.child(
                    usage_button(
                        "edit-failed-prompt",
                        "Put the last prompt back in the composer",
                    )
                    .child("Edit prompt")
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(turn) = this.failed_prompt(cx) {
                            this.recall_prompt(turn, window, cx);
                        }
                    })),
                )
            })
            .when(resume, |d| {
                d.child(
                    usage_button("continue-failed-turn", "Continue from where it stopped")
                        .child("Continue")
                        .on_click(cx.listener(|this, _, _, cx| this.continue_turn(cx))),
                )
            })
            .children(details);
        Some(
            div()
                .flex()
                .flex_col()
                .child(row)
                .children(self.details_text(cx).map(|d| d.px(px(6.)).pb(px(6.))))
                .into_any_element(),
        )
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
            .when(self.can_continue(cx), |d| {
                d.child(
                    usage_button("resume-usage-limit", "Continue now")
                        .child("Retry now")
                        .on_click(cx.listener(|this, _, _, cx| this.continue_turn(cx))),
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
