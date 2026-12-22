use super::*;
use crate::settings::ProjectNotifications;
use crate::{project_background::ProjectBackground, project_mark::project_icon};

impl Shell {
    pub(super) fn project_label(&self, path: &str) -> String {
        crate::workspace::project_name(path)
    }
    pub(super) fn project_mark(&self, path: &str, side: f32) -> AnyElement {
        project_icon(path, side)
    }
    pub(super) fn open_project_settings(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        self.close_preview(cx);
        let focus = cx.focus_handle();
        self.navigation_revision += 1;
        window.focus(&focus, cx);
        self.project_settings = Some(ProjectSettingsState { path, focus });
        cx.notify();
    }

    pub(super) fn close_project_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_settings.take().is_some() {
            self.focus_workspace(window, cx);
            cx.notify();
        }
    }

    pub(crate) fn management_modal_focus(&self, _cx: &App) -> Option<FocusHandle> {
        self.project_settings
            .as_ref()
            .map(|dialog| dialog.focus.clone())
    }

    pub(super) fn project_settings_modal(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.project_settings.as_ref()?;
        let size = window.viewport_size();
        let width = 488f32.min(size.width.as_f32() - 24.);
        let height = 250f32.min(size.height.as_f32() - 32.);
        let weak = cx.weak_entity();
        Some(
            div()
                .absolute()
                .size_full()
                .child(
                    gpui::deferred(
                        gpui::anchored()
                            .position(gpui::point(px(0.), px(0.)))
                            .child(
                                div()
                                    .w(size.width)
                                    .h(size.height)
                                    .bg(vorkspace_ui::fluid::scrim(0.4))
                                    .occlude(),
                            ),
                    )
                    .with_priority(59),
                )
                .child(
                    popover(
                        "project-settings-modal",
                        Anchor::Point(gpui::point(
                            px((size.width.as_f32() - width) / 2.),
                            px((size.height.as_f32() - height) / 2.),
                        )),
                    )
                    .modal_surface()
                    .without_animation()
                    .priority(60)
                    .width(width)
                    .height(height)
                    .gap(0.)
                    .on_dismiss(move |window, cx| {
                        let _ = weak.update(cx, |this, cx| this.close_project_settings(window, cx));
                    })
                    .child(
                        div()
                            .id("project-settings-dialog")
                            .debug_selector(|| "project-settings-dialog".into())
                            .role(Role::Dialog)
                            .aria_label("Project settings")
                            .text_color(content(1.))
                            .track_focus(&dialog.focus)
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    if event.keystroke.key == "escape" {
                                        this.close_project_settings(window, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .size_full()
                            .flex()
                            .flex_col()
                            .p_6()
                            .child(self.project_settings_body(&dialog.path, cx)),
                    ),
                )
                .into_any_element(),
        )
    }

    fn project_settings_body(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("project-settings-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mb_1()
                    .child(self.project_mark(path, 18.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.project_label(path)),
                    )
                    .child(
                        crate::controls::icon_button(
                            "close-project-settings",
                            "Close project settings",
                            true,
                        )
                        .text_color(content(0.6))
                        .hover(|row| row.bg(content(0.08)).text_color(content(1.)))
                        .child(icon("close", 14.))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_project_settings(window, cx)
                        })),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .truncate()
                    .text_ellipsis_start()
                    .child(crate::panel_kit::home_relative(std::path::Path::new(path))),
            )
            .child(
                div()
                    .mt_5()
                    .mb_2()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.55))
                    .child("Notifications"),
            )
            .child(self.project_notifications_section(path, cx))
            .into_any_element()
    }

    pub(super) fn project_notifications_section(
        &self,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = vorkspace_core::time::now_ms();
        let prefs = &self.workspace.preferences;
        let until = prefs.known_notification_project_id(path).and_then(|id| {
            let preference = &prefs.project_notifications[id];
            if preference.get("mutedUntil") == Some(&serde_json::Value::Null) {
                Some(None)
            } else {
                preference["mutedUntil"]
                    .as_u64()
                    .filter(|at| *at > now)
                    .map(Some)
            }
        });
        let status = match until {
            None => "Notifications are on for this project.".to_owned(),
            Some(None) => "Muted until you resume them.".to_owned(),
            Some(Some(at)) => {
                let minutes = at.saturating_sub(now).div_ceil(60_000);
                if minutes >= 60 {
                    format!("Muted for about {} more hours.", minutes.div_ceil(60))
                } else {
                    format!("Muted for {minutes} more minutes.")
                }
            }
        };
        let action = |id: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let target = path.to_owned();
            crate::controls::secondary_button(
                SharedString::from(format!("project-notifications-{id}")),
                label,
                false,
                false,
            )
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.run_project_notification_menu(&target, id, window, cx)
            }))
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(content(0.8))
                    .child(status),
            )
            .child(div().flex().flex_wrap().gap_2().map(|row| {
                if until.is_some() {
                    row.child(action("mute:resume", "Resume notifications", cx))
                } else {
                    row.items_center()
                        .child(
                            div()
                                .mr_1()
                                .text_size(px(12.))
                                .text_color(content(0.5))
                                .child("Mute for"),
                        )
                        .child(action("mute:1h", "1 hour", cx))
                        .child(action("mute:4h", "4 hours", cx))
                        .child(action("mute:8h", "8 hours", cx))
                        .child(action("mute:forever", "Until resumed", cx))
                }
            }))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .child(
                        "Which events notify you is set for every project in Settings → General.",
                    ),
            )
            .into_any_element()
    }

    pub(super) fn close_background_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bots) = &self.bots {
            bots.update(cx, |bots, cx| bots.close_background(cx));
        }
        self.focus_workspace(window, cx);
        cx.notify();
    }

    pub(super) fn background_modal(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.bots.as_ref()?.read(cx).background_dialog()?;
        let viewport = window.viewport_size();
        let width = 420f32.min(viewport.width.as_f32() - 24.);
        let height = (view.read(cx).measured_height().unwrap_or(622.) + 2.)
            .min(viewport.height.as_f32() - 32.);
        let popup_region = view.read(cx).popup_region();
        let anchor = Anchor::Point(gpui::point(
            px((viewport.width.as_f32() - width) / 2.),
            px((viewport.height.as_f32() - height) / 2.),
        ));
        let weak = cx.weak_entity();
        Some(
            div()
                .absolute()
                .size_full()
                .bg(vorkspace_ui::fluid::scrim(0.4))
                .child(
                    popover("project-background-modal", anchor)
                        .modal_surface()
                        .width(width)
                        .gap(0.)
                        .max_height(viewport.height.as_f32() - 32.)
                        .ignore(popup_region)
                        .priority(60)
                        .on_dismiss(move |window, cx| {
                            let _ = weak
                                .update(cx, |this, cx| this.close_background_dialog(window, cx));
                        })
                        .child(view),
                )
                .into_any_element(),
        )
    }
    pub(super) fn chat_with_background(
        &mut self,
        id: i64,
        chat: Option<Entity<Conversation>>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(chat) = chat else {
            return div().flex_1().min_h_0();
        };
        let empty = !chat.read(cx).summary.has_messages;
        let settings = self
            .workspace
            .preferences
            .chat_background_settings()
            .filter(|background| background.opacity(empty) > 0.);
        chat.update(cx, |session, cx| session.set_classic_layout(cx));
        if settings.is_none() {
            self.backgrounds.remove(&id);
        }
        let background = settings.map(|settings| {
            let background = self
                .backgrounds
                .entry(id)
                .or_insert_with(|| cx.new(|_| ProjectBackground::default()))
                .clone();
            background.update(cx, |background, cx| {
                background.configure(Some(settings), empty, None, cx)
            });
            background
        });
        div()
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .when_some(background, |d, background| {
                d.child(background.cached(StyleRefinement::default().absolute().size_full()))
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .child(chat.cached(StyleRefinement::default().size_full())),
            )
    }
}

impl Shell {
    pub(super) fn project_notification_menu(&self, cwd: &str) -> MenuAction {
        let now = vorkspace_core::time::now_ms();
        let prefs = &self.workspace.preferences;
        let muted = prefs.known_notification_project_id(cwd).is_some_and(|id| {
            let preference = &prefs.project_notifications[id];
            preference.get("mutedUntil") == Some(&serde_json::Value::Null)
                || preference["mutedUntil"].as_u64().is_some_and(|at| at > now)
        });
        if muted {
            MenuAction::new("mute:resume", "Resume notifications").icon("bell")
        } else {
            MenuAction::new("notifications-mute", "Mute notifications")
                .icon("bell-off")
                .submenu(vec![
                    MenuAction::new("mute:1h", "For 1 hour"),
                    MenuAction::new("mute:4h", "For 4 hours"),
                    MenuAction::new("mute:8h", "For 8 hours"),
                    MenuAction::new("mute:forever", "Until resumed"),
                    MenuAction::new("mute:custom", "Custom…"),
                ])
        }
    }

    pub(super) fn run_project_notification_menu(
        &mut self,
        cwd: &str,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == "mute:custom" {
            self.open_settings(crate::settings::Section::General, window, cx);
            return;
        }
        if action == "mute:resume" {
            self.workspace.preferences.resume_notification_project(cwd);
        } else {
            let hours = match action {
                "mute:1h" => Some(1),
                "mute:4h" => Some(4),
                "mute:8h" => Some(8),
                "mute:forever" => None,
                _ => return,
            };
            let until = hours.map(|hours| vorkspace_core::time::now_ms() + hours * 3_600_000);
            self.workspace
                .preferences
                .mute_notification_project(cwd, until);
        }
        self.apply_preferences(cx);
        self.sync_settings(cx);
        self.persist(cx);
        cx.notify();
    }
}
