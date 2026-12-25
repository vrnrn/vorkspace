//! Notification permission.
use super::{SettingsView, widgets::secondary_button};

use crate::notifications::{delivery::Permission, platform};
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Task, Window, div, prelude::*, px};

pub(super) struct State {
    permission: Permission,
    active: bool,
    _permission_probe: Option<Task<()>>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            permission: Permission::Prompt,
            active: false,
            _permission_probe: None,
        }
    }
}
impl SettingsView {
    pub(super) fn notification_window_state(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = window.is_window_active();
        if active && !self.notification_state.active && self.prefs.notifications {
            self.probe_notification_permission(false, cx);
        }
        self.notification_state.active = active;
    }

    pub(super) fn probe_notification_permission(&mut self, request: bool, cx: &mut Context<Self>) {
        let result = if request {
            platform::request_permission()
        } else {
            platform::permission()
        };
        self.notification_state._permission_probe = Some(cx.spawn(async move |this, cx| {
            if let Ok(permission) = result.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.notification_state.permission = permission;
                    cx.emit(super::SettingsEvent::NotificationPermission(permission));
                    cx.notify();
                });
            }
        }));
    }

    pub(super) fn notification_permission_controls(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if !self.prefs.notifications {
            return Vec::new();
        }
        match self.notification_state.permission {
            Permission::Denied => vec![
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("Permission needed")
                    .child(
                        secondary_button(
                            "notifications-system-settings",
                            "Open System Settings",
                            false,
                            false,
                        )
                        .child("Open System Settings")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let _ = platform::open_settings();
                            this.probe_notification_permission(false, cx);
                        })),
                    )
                    .into_any_element(),
            ],
            Permission::Unsupported => vec![
                div()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("Not available on this platform")
                    .into_any_element(),
            ],
            _ => Vec::new(),
        }
    }
}
