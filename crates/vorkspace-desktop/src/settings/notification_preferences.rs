//! Notification permissions and per-project category preferences.
use super::{Preferences, SettingsView, widgets::secondary_button};

use crate::notifications::{
    delivery::{Permission, ProjectRule},
    platform,
};
use std::collections::HashSet;
use vorkspace_ui::theme::*;
use vorkui::{AnyElement, Context, Role, Task, Window, div, prelude::*, px};

pub(crate) const CATEGORIES: [(&str, &str); 2] = [
    ("agentFinished", "Agent finished"),
    ("agentInput", "Agent approvals and questions"),
];
#[derive(Clone)]
pub(super) struct Project {
    id: String,
    name: String,
    detail: String,
}
/// Notification policy over the saved preference values, which stay plain data.
fn notification_project_id(path: &str) -> Option<String> {
    use vorkspace_core::files::path_key;
    let key = path_key(path);
    if key == "/"
        || key == "~"
        || key.contains(".app/")
        || std::env::var("HOME").is_ok_and(|home| path_key(&home) == key)
    {
        return None;
    }
    Some(key)
}

pub(crate) trait ProjectNotifications {
    fn allows_project_notification(
        &self,
        cwd: &str,
        category: &str,
        occurred_at: Option<u64>,
        now: u64,
    ) -> bool;
    fn notification_category_enabled(&self, id: &str, category: &str) -> bool;
    fn set_category(&mut self, id: &str, category: &str, enabled: bool, now: u64);
}
impl ProjectNotifications for Preferences {
    fn allows_project_notification(
        &self,
        cwd: &str,
        category: &str,
        occurred_at: Option<u64>,
        now: u64,
    ) -> bool {
        notification_project_id(cwd).is_some_and(|id| {
            ProjectRule::from_preferences(self.project_notifications.get(&id), category)
                .allows(occurred_at.unwrap_or(now), now)
        })
    }
    fn notification_category_enabled(&self, id: &str, category: &str) -> bool {
        ProjectRule::from_preferences(self.project_notifications.get(id), category).enabled
    }
    fn set_category(&mut self, id: &str, category: &str, enabled: bool, now: u64) {
        let preference = self.project_notifications.entry(id.into()).or_default();
        if enabled {
            let was_disabled = preference.disabled.iter().any(|id| id == category);
            preference.disabled.retain(|id| id != category);
            if was_disabled {
                preference.enabled_after.insert(category.into(), now);
            }
        } else if !preference.disabled.iter().any(|id| id == category) {
            preference.disabled.push(category.into());
        }
    }
}

pub(super) struct State {
    permission: Permission,
    active: bool,
    _permission_probe: Option<Task<()>>,
    expanded: Option<String>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            permission: Permission::Prompt,
            active: false,
            _permission_probe: None,
            expanded: None,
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
    fn notification_projects(&self) -> Vec<Project> {
        let mut projects = Vec::new();
        let mut ids = HashSet::new();
        let current = self.ctx.cwd.as_str();
        let folders = self
            .ctx
            .projects
            .iter()
            .map(|(path, name)| (path.as_str(), name.as_str()))
            .chain(std::iter::once((
                current,
                current
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or(current),
            )));
        for (path, name) in folders {
            if let Some(id) = notification_project_id(path)
                && ids.insert(id.clone())
            {
                projects.push(Project {
                    id,
                    name: name.to_owned(),
                    detail: path.to_owned(),
                });
            }
        }
        projects.sort_by_key(|p| p.name.to_lowercase());
        projects
    }
    pub(super) fn project_notification_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let projects = self.notification_projects();
        let mut rows: Vec<_> = projects
            .iter()
            .enumerate()
            .map(|(ix, project)| self.notification_project_row(ix, project, cx))
            .collect();
        if projects.is_empty() {
            rows.push(
                div()
                    .id("project-notification-accessible-3")
                    .role(Role::Status)
                    .px_4()
                    .py(px(14.))
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("Open a project to configure its notifications.")
                    .into_any_element(),
            );
        }
        self.group(
            Some("project-notifications"),
            false,
            "Project notifications",
            Some("Choose which events send alerts for each project.".into()),
            None,
            rows,
        )
    }

    fn notification_project_row(
        &self,
        ix: usize,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = &project.id;
        let expanded = self.notification_state.expanded.as_ref() == Some(id);
        let enabled_count = CATEGORIES
            .iter()
            .filter(|(category, _)| self.prefs.notification_category_enabled(id, category))
            .count();
        let status = if enabled_count == CATEGORIES.len() {
            "All categories enabled".into()
        } else {
            format!("{enabled_count} of {} enabled", CATEGORIES.len())
        };
        div()
            .id(("notification-project", ix))
            .border_b_1()
            .border_color(content(0.05))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_3()
                    .px_4()
                    .py(px(14.))
                    .child(Self::notification_project_heading(
                        project, expanded, status, cx,
                    )),
            )
            .when(expanded, |d| {
                d.child(
                    div()
                        .border_t_1()
                        .border_color(content(0.05))
                        .px_4()
                        .children(self.notification_category_rows(project, cx)),
                )
            })
            .into_any_element()
    }

    fn notification_project_heading(
        project: &Project,
        expanded: bool,
        status: String,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        let id = project.id.clone();
        div()
            .id(vorkui::SharedString::from(format!(
                "expand-notification-{id}"
            )))
            .role(Role::Button)
            .aria_label(format!(
                "Notification categories for {} ({})",
                project.name, project.detail
            ))
            .cursor_pointer()
            .flex_1()
            .min_w(px(180.))
            .flex()
            .items_center()
            .gap_3()
            .child(icon("folder", 16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(vorkui::FontWeight::MEDIUM)
                            .child(project.name.clone()),
                    )
                    .child(
                        div()
                            .mt_1()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(status),
                    ),
            )
            .child(icon(
                if expanded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                14.,
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.notification_state.expanded = if expanded { None } else { Some(id.clone()) };
                cx.notify();
            }))
    }

    fn notification_category_rows(
        &self,
        project: &Project,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let id = &project.id;
        let mut category_rows = Vec::new();
        for (category, label) in CATEGORIES {
            let project_id = id.clone();
            let enabled = self.prefs.notification_category_enabled(id, category);
            category_rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_3()
                    .text_size(px(12.))
                    .text_color(content(0.7))
                    .child(label)
                    .child(
                        crate::controls::switch(
                            vorkui::SharedString::from(format!(
                                "notification-category-{id}-{category}"
                            )),
                            format!("{label} for {}", project.name),
                            enabled,
                            true,
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update(cx, |p| {
                                p.set_category(
                                    &project_id,
                                    category,
                                    !enabled,
                                    vorkspace_core::time::now_ms(),
                                )
                            })
                        })),
                    )
                    .into_any_element(),
            );
        }

        category_rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_choices_and_reenable_times_apply_only_to_their_project_and_category() {
        let path = "/projects/notification-test";
        let other = "/projects/other-notification-test";
        let id = notification_project_id(path).unwrap();
        let mut prefs = Preferences::default();

        prefs.set_category(&id, "agentInput", false, 10);
        assert!(!prefs.notification_category_enabled(&id, "agentInput"));
        assert!(!prefs.allows_project_notification(path, "agentInput", Some(11), 11));
        assert!(prefs.allows_project_notification(path, "agentFinished", Some(11), 11));
        assert!(prefs.allows_project_notification(other, "agentInput", Some(11), 11));

        prefs.set_category(&id, "agentInput", true, 20);
        let saved = serde_json::to_value(&prefs).unwrap();
        let prefs: Preferences = serde_json::from_value(saved).unwrap();
        assert!(prefs.notification_category_enabled(&id, "agentInput"));
        assert!(!prefs.allows_project_notification(path, "agentInput", Some(20), 21));
        assert!(prefs.allows_project_notification(path, "agentInput", Some(21), 21));
    }
}
