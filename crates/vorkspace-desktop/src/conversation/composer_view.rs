//! Rendering the composer and its tool row.
use super::*;
use vorkspace_ui::radius;

impl Conversation {
    pub(crate) fn owns_running_turn(&self, token: &vorkspace_core::process::TurnToken) -> bool {
        self.responding() && token.matches(&self.cancel)
    }

    pub(crate) fn stop_running_turn(
        &mut self,
        token: &vorkspace_core::process::TurnToken,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.owns_running_turn(token) {
            return false;
        }
        self.stop(cx);
        true
    }

    /// `Session: Stop` on Escape: cancels a running turn.
    pub(crate) fn stop_if_busy(&mut self, cx: &mut Context<Self>) {
        if self.responding() {
            self.stop(cx);
        }
    }
    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.responding() {
            return;
        }
        self.turn_state = TurnState::Stopping;
        self.notification_cancelled = true;
        self.cancel.store(true, Ordering::Release);
        if !turn_driver::stop_remote(&self.store, self.summary.id, &(&self.cancel).into(), cx) {
            self.input_ready = false;
            self.approvals.clear();
            self.questions.clear();
            self.controls = None;
            self.transcript
                .update(cx, |view, cx| view.stop_streaming(cx));
        }
        self.status = "Stopping…".into();
        cx.emit(SessionChanged::Turn);
        cx.notify();
    }
    // The composer in the inset layout: a frosted, rounded box holding the
    // field and its toolbar, with the workspace bar sitting under it.
    pub(super) fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let command = self.settings.plan.then_some(input::Command::Plan);
        self.input
            .update(cx, |input, cx| input.selected_command(command, cx));
        let menu: Vec<_> = self
            .menu
            .as_ref()
            .map(|open| {
                menu_popover(&open.menu, Anchor::Slot(self.anchor(open.kind).clone()), cx)
                    .side(Side::Top)
            })
            .into_iter()
            .collect();
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(self.composer_anchor.probe())
            .children(menu)
            .children(self.model_list_popover(cx))
            .children(self.usage_notice(false, cx))
            .children(self.auth_notice(cx))
            .children(self.handoff_notice(cx))
            .child(self.approval_shelf(window, cx))
            .child(self.composer_box(window, cx))
            .child(self.composer_tools(cx))
            .into_any_element()
    }

    pub(super) fn handoff_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let from = self
            .settings
            .pending_provider_switch
            .as_ref()
            .map(|switch| &switch.from)
            .or_else(|| self.settings.handoff.as_ref().map(|handoff| &handoff.from))?;
        Some(
            div()
                .mb(px(6.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(radius::CONTAINER))
                .bg(content(0.05))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(content(0.7))
                .child(icon("response-handoff", 14.))
                .child(div().min_w_0().flex_1().child(format!(
                    "Next message includes a recap from {}",
                    Kind::display_label(from)
                )))
                .when(!self.turn_in_flight(), |d| {
                    d.child(
                        tool_pill("dismiss-handoff", "Omit recap")
                            .child(icon("close", 12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.turn_in_flight() {
                                    return;
                                }
                                this.dismiss_handoff(cx);
                            })),
                    )
                })
                .into_any_element(),
        )
    }
    /// The composer box shared by sessions and Bots: its field, with send
    /// beside it, on the frosted composer surface.
    pub(crate) fn composer_box(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let blur = composer_blur();
        let fill = composer_fill();
        let input = self.input.read(cx);
        let has_value = input.has_message_text() || !self.attachments.is_empty();
        let blocked = if has_value && self.turn_in_flight() && !self.composer_draft.submitting() {
            self.live_input_available(Kind::from_id(&self.summary.provider), cx)
                .err()
        } else {
            None
        };
        let failure = self.composer_draft.refusal.as_deref();
        let failed = failure.is_some();
        let message = failure
            .or(blocked.filter(|_| self.composer_draft.tried_send))
            .map(|text| vorkspace_core::response::limit(text, 240));
        let field = match &self.completion {
            Some(completion) => completion.clone().into_any_element(),
            None => self.input.clone().into_any_element(),
        };
        div()
            .id("composer-box")
            .debug_selector(|| "composer-box".into())
            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                if this.paste_attachments(cx) {
                    cx.stop_propagation();
                }
            }))
            .relative()
            .rounded(px(radius::CONTAINER))
            .border_1()
            .border_color(composer_border(
                self.input.focus_handle(cx).contains_focused(window, cx),
            ))
            .when(self.file_drag, |d| {
                d.border_color(accent_color().opacity(0.6))
            })
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| window.focus(&this.input.focus_handle(cx), cx)),
            )
            .when_some(self.completion.as_ref(), |d, completion| {
                d.child(completion.read(cx).composer_probe())
            })
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let surface =
                            vorkui::fill(bounds, fill).corner_radii(px(radius::CONTAINER - 1.));
                        let surface = if blur > 0. {
                            surface
                                .effect(vorkui::render::backdrop_blur(blur * window.scale_factor()))
                        } else {
                            surface
                        };
                        window.paint_quad(surface);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(self.local_submission_banner(cx))
            .when_some(message, |bar, text| {
                bar.child(
                    div()
                        .id("send-notice")
                        .debug_selector(|| "send-notice".into())
                        .role(Role::Status)
                        .aria_label(text.clone())
                        .px_3()
                        .pt_2()
                        .text_size(px(12.))
                        .text_color(if failed {
                            status(StatusColor::Warning, 0.95)
                        } else {
                            content(0.65)
                        })
                        .child(text),
                )
            })
            .children(self.attachment_chips(cx))
            .child(
                // Even padding centres send beside one line and keeps it at
                // the bottom as the text grows.
                div()
                    .flex()
                    .items_end()
                    .gap_1p5()
                    .p(px(5.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .self_center()
                            .px_1p5()
                            .py_1()
                            .child(field),
                    )
                    // Bots can start work while the user types. Reserve Stop
                    // there so an incoming task cannot reflow an unsent draft.
                    .when(
                        self.turn_in_flight() || (has_value && self.settings.bot.is_some()),
                        |d| {
                            let stop = quiet_control("composer-stop", false)
                                .child(div().size(px(9.)).rounded(px(2.)).bg(content(0.85)))
                                .child(if self.is_stopping() {
                                    "Stopping…"
                                } else {
                                    "Stop"
                                });
                            d.child(if self.responding() {
                                stop.debug_selector(|| "composer-stop".into())
                                    .aria_label("Stop")
                                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                            } else if self.is_stopping() {
                                stop.opacity(0.55)
                            } else {
                                stop.invisible()
                            })
                        },
                    )
                    .child(self.action(has_value, blocked, cx)),
            )
            .children(self.attachment_drop_overlay(radius::CONTAINER))
            .into_any_element()
    }

    fn add_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.menu_is(ComposerMenu::Add);
        quiet_control("composer-add", open)
            .debug_selector(|| "composer-add".into())
            .group("composer-add")
            .w(px(26.))
            .px_0()
            .justify_center()
            .aria_label("Add files or choose a chat setting")
            .aria_expanded(open)
            .child(self.add_anchor.probe())
            .child(
                icon("plus", 14.)
                    .text_color(content(if open { 1. } else { 0.55 }))
                    .group_hover("composer-add", |s| s.text_color(content(1.))),
            )
            .on_click(
                cx.listener(|this, _, window, cx| this.toggle_menu(ComposerMenu::Add, window, cx)),
            )
    }
    pub(crate) fn composer_tools(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let wide = self.composer_tools_variant(cx, false);
        let compact = self.composer_tools_variant(cx, true);
        responsive_toolbar::ResponsiveToolbar::new(wide, compact).into_any_element()
    }
    pub(super) fn composer_tools_variant(
        &mut self,
        cx: &mut Context<Self>,
        compact: bool,
    ) -> AnyElement {
        let bot = self.settings.bot.is_some();
        if compact {
            return self.compact_toolbar(bot, cx);
        }
        let kind = Kind::from_id(&self.summary.provider);
        let beside = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .is_some_and(|p| p.model_controls == "beside");
        let trigger_effort = (!beside).then(|| self.trigger_effort_label()).flatten();
        let controls = if beside {
            self.model_controls(cx)
        } else {
            Vec::new()
        };
        let model = self.model_control(kind, trigger_effort, cx);
        let access_open = self.menu_is(ComposerMenu::Access);
        let access = quiet_control("composer-access", access_open)
            .debug_selector(|| "composer-access".into())
            .aria_label(format!("Access, {}", self.settings.access.label()))
            .aria_expanded(access_open)
            .child(self.access_anchor.probe())
            .on_click(
                cx.listener(|this, _, window, cx| {
                    this.toggle_menu(ComposerMenu::Access, window, cx)
                }),
            )
            .child(
                icon(
                    match self.settings.access {
                        AccessMode::FullAccess => "shield-alert",
                        AccessMode::AutoAcceptEdits => "pencil-edit",
                        AccessMode::Auto => "sparkles",
                        _ => "square-lock",
                    },
                    14.,
                )
                .text_color(if self.settings.access == AccessMode::FullAccess {
                    status(StatusColor::Warning, 1.)
                } else {
                    content(if access_open { 1. } else { 0.55 })
                }),
            )
            .child(div().truncate().child(self.settings.access.label()));
        div()
            .debug_selector(|| "composer-toolbar".into())
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .pt_1()
            .pl_1()
            .pr_1p5()
            .child(self.add_button(cx))
            .child(
                div()
                    .ml_auto()
                    .pl_2()
                    .min_w_0()
                    .max_w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(model)
                    .children(controls)
                    .when(!bot, |d| d.child(access))
                    .when(
                        self.status != "Ready"
                            && self.composer_draft.refusal.is_none()
                            && !self.responding()
                            && !self.history_loading()
                            && self.settings.usage_limit.is_none(),
                        |d| {
                            d.child(
                                div()
                                    .id("provider-status")
                                    .debug_selector(|| "provider-status".into())
                                    .role(Role::Status)
                                    .aria_label(self.status.clone())
                                    .max_w(px(220.))
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(content(0.45))
                                    .child(self.status.clone()),
                            )
                        },
                    )
                    .children(self.context_meter(false, cx)),
            )
            .into_any_element()
    }

    fn compact_toolbar(&self, bot: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self
            .menu
            .as_ref()
            .is_some_and(|open| open.kind != ComposerMenu::Add)
            || self.bot_ui.models.is_some();
        div()
            .debug_selector(|| "composer-toolbar".into())
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .pt_1()
            .pl_1()
            .pr_1p5()
            .child(self.add_button(cx))
            .child(
                div()
                    .ml_auto()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        quiet_control("composer-session-settings", open)
                            .debug_selector(|| "composer-session-settings".into())
                            .flex_shrink(1.)
                            .aria_label(if bot {
                                "Bot settings"
                            } else {
                                "Session settings"
                            })
                            .aria_expanded(open)
                            .track_focus(&self.compact_focus)
                            .tab_index(0)
                            .child(self.compact_anchor.probe())
                            // Existing open menus follow the same visible anchor through a resize.
                            .child(self.model_anchor.probe())
                            .child(self.access_anchor.probe())
                            .child(self.bot_ui.effort_anchor.probe())
                            .child(self.bot_ui.context_anchor.probe())
                            .child(icon("settings", 14.))
                            .child(div().min_w_0().truncate().child(if bot {
                                "Bot settings"
                            } else {
                                "Session settings"
                            }))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_menu(ComposerMenu::CompactSettings, window, cx)
                            }))
                            .on_key_down(cx.listener(
                                |this, event: &vorkui::KeyDownEvent, window, cx| {
                                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                        this.toggle_menu(ComposerMenu::CompactSettings, window, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            )),
                    )
                    .children(self.context_meter(true, cx)),
            )
            .into_any_element()
    }

    fn model_control(
        &self,
        kind: Kind,
        trigger_effort: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        let model_open = self.menu_is(ComposerMenu::Model)
            || self.menu_is(ComposerMenu::CompactSettings)
            || self.menu_is(ComposerMenu::Recent)
            || self.bot_ui.models.is_some();
        quiet_control("composer-model", model_open)
            .debug_selector(|| "composer-model".into())
            .min_w_0()
            .max_w(px(220.))
            .flex_shrink(1.)
            .aria_label(format!(
                "{}, {}{}",
                kind.label(),
                self.model_label(),
                trigger_effort
                    .as_ref()
                    .map(|effort| format!(", effort {effort}"))
                    .unwrap_or_default()
            ))
            .child(self.model_anchor.probe())
            .child(self.compact_anchor.probe())
            .track_focus(&self.compact_focus)
            .tab_index(0)
            .on_key_down(
                cx.listener(|this, event: &vorkui::KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        if this.menu_is(ComposerMenu::CompactSettings) {
                            this.close_menu(window, cx);
                        } else {
                            this.toggle_menu(ComposerMenu::Model, window, cx);
                        }
                        cx.stop_propagation();
                    }
                }),
            )
            .aria_expanded(model_open)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.menu_is(ComposerMenu::CompactSettings) {
                    this.close_menu(window, cx);
                } else {
                    this.toggle_menu(ComposerMenu::Model, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_recent_models(window, cx)
                }),
            )
            .child(provider_icon(&self.summary.provider, 14.))
            .child(
                div()
                    .debug_selector(|| "composer-model-label".into())
                    .min_w_0()
                    .truncate()
                    .child(self.model_label()),
            )
            .when_some(trigger_effort, |d, effort| {
                d.child(
                    div()
                        .debug_selector(|| "composer-model-effort".into())
                        .min_w_0()
                        .flex_shrink(1.)
                        .truncate()
                        .text_color(content(0.5))
                        .child(effort),
                )
            })
    }

    pub(super) fn context_meter(&self, force: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bot = self.settings.bot.is_some();
        let draft = !self.summary.has_messages;
        let ratio = self.context.and_then(|usage| usage.ratio());
        let show_context = force || bot || ratio.is_some() || draft;
        let headline = ratio
            .map(|r| format!("{:.0}% context used", r * 100.))
            .unwrap_or_else(|| {
                if draft && self.context.is_none() {
                    "No context used yet"
                } else {
                    "Context usage unavailable"
                }
                .into()
            });
        let detail = self.context.map(|usage| {
            let used = vorkspace_core::context::format_tokens(usage.used);
            match usage.window.filter(|window| *window > 0) {
                Some(window) => format!(
                    "{used} / {} tokens",
                    vorkspace_core::context::format_tokens(window)
                ),
                None => format!("{used} tokens used; context window unknown"),
            }
        });
        show_context.then(|| {
            div()
                .id("context-meter")
                .debug_selector(|| "context-meter".into())
                .role(Role::Image)
                .aria_label(format!(
                    "{headline}{}",
                    detail
                        .as_ref()
                        .map(|s| format!(", {s}"))
                        .unwrap_or_default()
                ))
                .child(self.context_anchor.probe())
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    this.context_hovered = *hovered;
                    cx.notify();
                }))
                .child(vorkspace_ui::context_meter::ring(ratio.unwrap_or(0.)))
                .when(self.context_hovered, |d| {
                    d.child(
                        popover("context-tooltip", Anchor::Slot(self.context_anchor.clone()))
                            .side(Side::Top)
                            .align(Align::End)
                            .tip()
                            .max_width(240.)
                            .padding(10.)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(vorkspace_ui::fluid::tip_text(1.))
                                    .child(headline)
                                    .when_some(detail, |d, detail| {
                                        d.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(vorkspace_ui::fluid::tip_text(0.6))
                                                .child(detail),
                                        )
                                    }),
                            ),
                    )
                })
                .into_any_element()
        })
    }

    fn action(
        &self,
        has_value: bool,
        blocked: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sending = self.composer_draft.submitting();
        let enabled = has_value
            && blocked.is_none()
            && self.loaded
            && !sending
            && !self.attaching
            && !self.is_stopping();
        vorkspace_ui::theme::keyboard_reachable(div().id("composer-send"), enabled)
            .debug_selector(|| "composer-send".into())
            .when_some(blocked, |button, reason| {
                button.tooltip(move |_, cx| {
                    cx.new_entity(|_| crate::controls::Tooltip(reason.into()))
                        .into()
                })
            })
            .role(Role::Button)
            .aria_label(blocked.unwrap_or(if sending { "Sending" } else { "Send" }))
            .cursor(CursorStyle::Arrow)
            .flex_shrink_0()
            .size(px(26.))
            .rounded(px(radius::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .bg(content(if enabled { 1. } else { 0.1 }))
            .when(enabled, |d| d.hover(|s| s.bg(content(0.85))))
            .child(icon("send", 14.).text_color(if enabled {
                vorkspace_ui::fluid::on_ink()
            } else {
                content(0.35)
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !enabled {
                    return;
                }
                this.send(cx);
            }))
    }
    // An empty session: the composer centred under its question, or resting
    // where it will dock once a neighbouring pane squeezes it narrower than
    // the column. A narrow window alone keeps it centred.
    pub(super) fn empty(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let narrow = self.narrow;
        let short = self.short;
        let docked = narrow && self.beside_pane;
        self.attachment_drop_target("empty-session", cx)
            .relative()
            .size_full()
            .flex()
            .justify_center()
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let now = bounds.size.width < px(COMPOSER_COLUMN);
                        let now_short = bounds.size.height < px(SHORT_EMPTY_HEIGHT);
                        if now != narrow || now_short != short {
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |this, cx| {
                                    this.narrow = now;
                                    this.short = now_short;
                                    cx.notify();
                                });
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(COMPOSER_COLUMN))
                    .flex()
                    .flex_col()
                    .px(px(10.))
                    .pt(px(24.))
                    .pb(px(6.))
                    .child(div().flex_grow(1.).flex_basis(px(0.)))
                    .when(!docked && !short, |d| {
                        // A still, printed field above the prompt: the page is
                        // empty, not blank.
                        d.child(
                            div()
                                .flex_shrink_0()
                                .h(px(132.))
                                .mx(px(10.))
                                .mb_6()
                                .child(vorkspace_ui::fluid::field("empty-session-field")),
                        )
                    })
                    // Docked beside a pane the field gives way, but the pane
                    // still says what it is for rather than standing blank.
                    .child(
                        div()
                            .id("empty-session-title")
                            .role(Role::Heading)
                            .flex_shrink_0()
                            .mb_4()
                            .px(px(10.))
                            .text_size(px(18.))
                            .line_height(px(28.))
                            .text_color(content(1.))
                            // A narrow pane wraps the question onto a second
                            // line rather than cutting off the project name.
                            .line_clamp(2)
                            .child(if self.summary.cwd.is_empty() {
                                "What should we work on?".to_owned()
                            } else {
                                format!(
                                    "What should we work on in {}?",
                                    crate::workspace::project_name(&self.summary.cwd)
                                )
                            }),
                    )
                    .child(self.composer(window, cx))
                    .when(!narrow && !short && !self.summary.cwd.is_empty(), |d| {
                        d.child(div().mt_4().flex().justify_center().child(self.starters(
                            "session-starter",
                            vec![
                                "Explain how this project is organized".into(),
                                "Find and fix a failing test".into(),
                                "Find a performance bottleneck".into(),
                            ],
                            cx,
                        )))
                    })
                    .when(!docked, |d| {
                        d.child(div().flex_grow(1.).flex_shrink(1.).flex_basis(px(18.)))
                    }),
            )
            .into_any()
    }
}
