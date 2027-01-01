//! GeneralPage and UpdateRow.
use crate::settings::Preferences;

use crate::settings::{SettingsView, widgets::secondary_button};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, FontWeight, div, prelude::*, px};

impl SettingsView {
    pub(super) fn general_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let alerts = self.general_alert_rows(&p, cx);
        let workspace = self.general_workspace_rows(&p, cx);
        let about = self.general_about_rows(cx);
        vec![
            self.group(None, true, "Alerts", None, None, alerts),
            self.group(None, false, "Workspace", None, None, workspace),
            self.group(None, false, "About", None, None, about),
        ]
    }

    fn general_workspace_rows(&self, p: &Preferences, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![
            self.switch_row(
                Some("file-word-wrap"),
                true,
                "Word wrap",
                Some("Wrap long lines in the file viewer.".into()),
                vec![self.toggle(
                    "file-word-wrap",
                    "Word wrap",
                    p.file_word_wrap,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.file_word_wrap = on),
                )],
            ),
            self.switch_row(
                Some("working-agents"),
                false,
                "Working agents",
                Some("Show a shortcut to running sessions in the compact sidebar.".into()),
                vec![self.toggle(
                    "working-agents",
                    "Working agents",
                    p.working_agents,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.working_agents = on),
                )],
            ),
        ];
        if let Some(name) = &self.ctx.main_bot {
            let open = secondary_button("open-setup", "Open setup", false, false)
                .debug_selector(|| "settings-open-setup".into())
                .child("Open setup")
                .on_click(
                    cx.listener(|_, _, _, cx| cx.emit(crate::settings::SettingsEvent::Setup)),
                );
            rows.push(
                self.row(
                    Some("setup"),
                    false,
                    "Setup",
                    Some(
                        format!("Go through your name, CLIs and {name}’s starting choices again.")
                            .into(),
                    ),
                    vec![open.into_any_element()],
                ),
            );
        }
        rows
    }

    fn general_about_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let version = env!("CARGO_PKG_VERSION");
        vec![
            self.row(
                Some("update"),
                true,
                div()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child("Version")
                    .child(
                        div()
                            .font_family(vorkspace_ui::fonts::MONO)
                            .text_size(px(12.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(content(0.45))
                            .child(version),
                    ),
                Some("Vorkspace checks for updates at launch.".into()),
                vec![
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            secondary_button("whats-new", "What's new", false, false)
                                .child("What's new")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(crate::settings::SettingsEvent::WhatsNew)
                                })),
                        )
                        .child(
                            secondary_button(
                                "check-harness-updates",
                                "Check CLI updates",
                                false,
                                false,
                            )
                            .child("Check CLI updates")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(crate::settings::SettingsEvent::CheckHarnessUpdates)
                            })),
                        )
                        .into_any_element(),
                ],
            ),
        ]
    }

    fn general_alert_rows(&self, p: &Preferences, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            self.switch_row(
                Some("sounds"),
                true,
                "Sounds",
                Some("Play sounds for activity, completed turns, and updates.".into()),
                vec![
                    self.toggle("sounds", "Sounds", p.sounds, false, cx, |this, on, cx| {
                        this.update(cx, |p| p.sounds = on)
                    }),
                ],
            ),
            self.switch_row(
                Some("notifications"),
                false,
                "Notifications",
                Some("Alert when agents finish or need input.".into()),
                {
                    let mut controls = self.notification_permission_controls(cx);
                    controls.push(self.toggle(
                        "notifications",
                        "Notifications",
                        p.notifications,
                        false,
                        cx,
                        |this, on, cx| {
                            this.update(cx, |p| p.notifications = on);
                            if on {
                                this.probe_notification_permission(true, cx);
                            }
                        },
                    ));
                    controls
                },
            ),
        ]
    }
}
