//! Rendering the composer and its tool row.
use super::*;
use vorkspace_ui::radius;

impl Assignment {
    fn links(&self, session: i64) -> vorkui::Div {
        let ask = format!("Ask {}", self.owner);
        div()
            .flex()
            .items_center()
            .gap_1()
            .pl_3()
            .pr_1p5()
            .pt_1()
            .text_size(px(12.))
            .text_color(content(0.65))
            .child(
                div()
                    .role(Role::Status)
                    .aria_description(self.notice())
                    .child(self.label()),
            )
            .when_some(self.ticket.clone(), |d, ticket| {
                d.child(
                    quiet_control("assignment-ticket", false)
                        .debug_selector(|| "assignment-ticket".into())
                        .map(tab_reachable)
                        .aria_label(format!("Open task {ticket}"))
                        .child(ticket.clone())
                        .child(icon("external-link", 11.))
                        .on_click(move |_, window, cx| {
                            window.dispatch_action(
                                Box::new(crate::task_link::OpenTicket(ticket.to_string())),
                                cx,
                            );
                        }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(content(0.55))
                    .child("Draft only until work finishes"),
            )
            .child(
                quiet_control("ask-session-owner", false)
                    .debug_selector(|| "ask-session-owner".into())
                    .map(tab_reachable)
                    .max_w(px(166.))
                    .aria_label(ask.clone())
                    .aria_description("Open the Bot’s chat. Your draft stays in this session.")
                    .child(div().min_w_0().truncate().child(ask))
                    .child(icon("external-link", 11.))
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(AskSessionOwner(session)), cx);
                    }),
            )
    }
}

impl Conversation {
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
            .children(self.usage_notice(false, cx))
            .children(self.failure_notice(cx))
            .children(self.auth_notice(cx))
            .children(self.handoff_notice(cx))
            .child(self.inline_provider_requests(window, cx))
            .children(self.todo_card(cx))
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
        let assignment = self.assignment.as_ref().map(Assignment::notice);
        let blocked = if assignment.is_some() {
            assignment
        } else if self.submission_review != Review::Ready || self.unconfirmed_draft(cx) {
            Some("Check the chat before sending again.")
        } else if has_value
            && self.turn_in_flight()
            && (!self.composer_draft.submitting() || self.composer_draft.offered())
        {
            self.live_input_available(Kind::from_id(&self.summary.provider), cx)
                .err()
        } else {
            None
        };
        let message = self
            .composer_draft
            .refusal
            .or(blocked.filter(|_| {
                assignment.is_none()
                    && (self.composer_draft.tried_send
                        || self.completion.read(cx).has_selected_skills())
            }))
            .filter(|_| !self.has_recovery_notice());
        let field = self.completion.clone();
        div()
            .id("composer-box")
            .debug_selector(|| "composer-box".into())
            .when(self.context_panel.previewing(), |d| {
                d.capture_key_down(cx.listener(Self::dismiss_context_on_escape))
            })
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
            .child(self.completion.read(cx).composer_probe())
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
            .when_some(self.assignment.as_ref(), |bar, assignment| {
                bar.child(assignment.links(self.summary.id))
            })
            .when_some(message, |bar, text| {
                bar.child(
                    div()
                        .id("send-notice")
                        .debug_selector(|| "send-notice".into())
                        .role(Role::Status)
                        .aria_label(text)
                        .px_3()
                        .pt_2()
                        .text_size(px(12.))
                        .text_color(content(0.65))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(text)
                        .children(self.details_button("send-details", cx))
                        .children(self.details_text(cx)),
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
                    .when(self.loaded && self.assignment.is_none(), |row| {
                        row.child(self.dictation_button(cx))
                    })
                    .child(self.action(has_value, blocked, cx)),
            )
            .children(self.attachment_drop_overlay(radius::CONTAINER))
            .into_any_element()
    }

    fn dictation_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        quiet_control("composer-dictation", false)
            .map(vorkspace_ui::theme::tab_reachable)
            .debug_selector(|| "composer-dictation".into())
            .aria_label("Start Dictation")
            .tooltip(|_, cx| {
                cx.new_entity(|_| crate::controls::Tooltip("Start Dictation".into()))
                    .into()
            })
            .w(px(26.))
            .px_0()
            .justify_center()
            .child(icon("microphone", 16.))
            .on_click(cx.listener(|this, _, window, cx| {
                let editor = this.input.focus_handle(cx);
                window.focus(&editor, cx);
                window.start_dictation(editor);
            }))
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
    /// Read the assignment's own settings. The owner can switch models
    /// while a session is running, and catalog defaults can change too.
    pub(super) fn assignment_model_label(&self) -> SharedString {
        let model = crate::pickers::model_name(
            Kind::from_id(&self.summary.provider),
            self.settings
                .model
                .as_deref()
                .or(self.resolved_model.as_deref()),
        );
        match self.settings.effort.as_deref() {
            Some(level) if !level.is_empty() && level != "default" => {
                format!("{model} · {}", effort_name(level)).into()
            }
            _ => model,
        }
    }

    pub(crate) fn composer_tools(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.assignment.is_some() {
            // The Bot chose the model, so it is a label in the picker's place.
            return div()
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
                        .debug_selector(|| "assignment-model".into())
                        .ml_auto()
                        .pl_2()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .child(provider_icon(&self.summary.provider, 14.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .px_1()
                                .child(self.assignment_model_label()),
                        )
                        .children(self.context_meter(false, cx)),
                )
                .into_any_element();
        }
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
        let trigger_effort = self.trigger_effort_label();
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
                    .when(!bot, |d| d.child(access))
                    .when_some(self.provider_status(cx), |d, message| {
                        d.child(
                            div()
                                .id("provider-status")
                                .debug_selector(|| "provider-status".into())
                                .role(Role::Status)
                                .aria_label(message)
                                .max_w(px(220.))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(content(0.6))
                                .child(message),
                        )
                    })
                    .children(self.context_meter(false, cx)),
            )
            .into_any_element()
    }

    fn compact_toolbar(&self, bot: bool, cx: &mut Context<Self>) -> AnyElement {
        let open = self
            .menu
            .as_ref()
            .is_some_and(|open| open.kind != ComposerMenu::Add);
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
                            .aria_label(if bot { "Bot settings" } else { "Chat settings" })
                            .aria_expanded(open)
                            .track_focus(&self.compact_focus)
                            .tab_index(0)
                            .child(self.compact_anchor.probe())
                            // Existing open menus follow the same visible anchor through a resize.
                            .child(self.model_anchor.probe())
                            .child(self.access_anchor.probe())
                            .child(icon("settings", 14.))
                            .child(div().min_w_0().truncate().child(if bot {
                                "Bot settings"
                            } else {
                                "Chat settings"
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
            || self.menu_is(ComposerMenu::Recent);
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
                    .when(!full_width_chat(cx), |d| d.max_w(px(COMPOSER_COLUMN)))
                    .flex()
                    .flex_col()
                    .px(px(10.))
                    .pt(px(24.))
                    .pb(px(6.))
                    .child(div().flex_grow(1.).flex_basis(px(0.)))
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
                            .child(if self.assignment.is_some() {
                                self.summary.title.clone()
                            } else if self.summary.cwd.is_empty() {
                                "What should we work on?".to_owned()
                            } else {
                                format!(
                                    "What should we work on in {}?",
                                    crate::workspace::project_name(&self.summary.cwd)
                                )
                            }),
                    )
                    .child(self.composer(window, cx))
                    .when(
                        self.assignment.is_none()
                            && !narrow
                            && !short
                            && !self.summary.cwd.is_empty(),
                        |d| {
                            d.child(div().mt_4().flex().justify_center().child(self.starters(
                                "session-starter",
                                vec![
                                    "Explain how this folder is organized".into(),
                                    "Find and fix a failing test".into(),
                                    "Find a performance bottleneck".into(),
                                ],
                                cx,
                            )))
                        },
                    )
                    .when(!docked, |d| {
                        d.child(div().flex_grow(1.).flex_shrink(1.).flex_basis(px(18.)))
                    }),
            )
            .children(self.find_bar(cx))
            .into_any()
    }
}
