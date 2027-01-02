//! The provider update notice. The parent positions this
//! entity in the shared top-right notification stack.
use std::collections::HashMap;
use vorkspace_core::{
    harness_updates::{self, Update},
    provider::Kind,
};
use vorkspace_ui::theme::*;
use vorkspace_ui::{preferences::Preferences, radius};
use vorkui::{Context, EventEmitter, Render, Role, Window, div, prelude::*, px};

pub(crate) enum HarnessUpdatesEvent {
    Changed,
    Updated(Kind),
}
#[derive(Clone)]
enum RowState {
    Updating,
    Updated(String),
    Failed,
}
pub(crate) struct HarnessUpdates {
    updates: Vec<Update>,
    unavailable: Vec<String>,
    rows: HashMap<Kind, RowState>,
    manual: bool,
    checking: bool,
    generation: u64,
}
impl EventEmitter<HarnessUpdatesEvent> for HarnessUpdates {}
impl HarnessUpdates {
    pub(crate) fn new(prefs: &Preferences, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            updates: Vec::new(),
            unavailable: Vec::new(),
            rows: HashMap::new(),
            manual: false,
            checking: false,
            generation: 0,
        };
        if !cx.is_test() && harness_updates::claim_launch_check() {
            this.check(prefs.hidden_providers.clone(), prefs.auto_update_clis, cx);
        }
        this
    }
    pub(crate) fn is_visible(&self) -> bool {
        self.manual || !self.updates.is_empty()
    }
    fn busy(&self) -> bool {
        self.rows.values().any(|s| matches!(s, RowState::Updating))
    }
    /// Explicit refresh is permitted after the launch claim or a dismissal.
    pub(crate) fn check_now(&mut self, hidden: Vec<String>, auto: bool, cx: &mut Context<Self>) {
        self.manual = true;
        self.check(hidden, auto, cx);
    }
    fn check(&mut self, hidden: Vec<String>, auto: bool, cx: &mut Context<Self>) {
        if self.checking || self.busy() {
            cx.emit(HarnessUpdatesEvent::Changed);
            cx.notify();
            return;
        }
        self.checking = true;
        cx.emit(HarnessUpdatesEvent::Changed);
        cx.notify();
        self.generation += 1;
        let generation = self.generation;
        let work = cx
            .background_executor()
            .spawn(async move { harness_updates::find_updates(&hidden) });
        cx.spawn(async move |this, cx| {
            let check = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.checking = false;
                this.rows.clear();
                this.updates.clear();
                this.unavailable = check.unavailable;
                if auto
                    && !this.manual
                    && !check.updates.is_empty()
                    && cx
                        .try_global::<Preferences>()
                        .is_some_and(|prefs| prefs.auto_update_clis)
                {
                    this.start(check.updates, true, cx);
                    return;
                }
                this.updates = check.updates;
                cx.emit(HarnessUpdatesEvent::Changed);
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.generation += 1;
        self.checking = false;
        self.manual = false;
        self.updates.clear();
        self.unavailable.clear();
        self.rows.clear();
        cx.emit(HarnessUpdatesEvent::Changed);
        cx.notify();
    }
    fn start(&mut self, targets: Vec<Update>, auto: bool, cx: &mut Context<Self>) {
        if self.checking || self.busy() {
            return;
        }
        for update in &targets {
            self.rows.insert(update.harness, RowState::Updating);
        }
        // Several providers can share a package manager. Run one install at a time.
        cx.spawn(async move |this, cx| {
            for update in targets {
                let kind = update.harness;
                let allowed = this
                    .update(cx, |this, cx| {
                        let prefs = cx.try_global::<Preferences>();
                        let hidden = prefs.is_some_and(|prefs| {
                            prefs.hidden_providers.iter().any(|id| id == kind.id())
                        });
                        if hidden {
                            this.updates.retain(|candidate| candidate.harness != kind);
                        } else if auto && !prefs.is_some_and(|prefs| prefs.auto_update_clis) {
                            this.updates.push(update.clone());
                        } else {
                            return true;
                        }
                        {
                            this.rows.remove(&kind);
                            cx.emit(HarnessUpdatesEvent::Changed);
                            cx.notify();
                        }
                        false
                    })
                    .unwrap_or(false);
                if !allowed {
                    continue;
                }
                let (update, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let result = harness_updates::run_update(&update);
                        (update, result)
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        match result {
                            Ok(version) => {
                                if auto {
                                    this.updates.push(update);
                                }
                                this.rows.insert(kind, RowState::Updated(version));
                                cx.emit(HarnessUpdatesEvent::Updated(kind));
                            }
                            Err(_) if auto => {
                                this.rows.remove(&kind);
                            }
                            Err(_) => {
                                this.rows.insert(kind, RowState::Failed);
                            }
                        }
                        cx.emit(HarnessUpdatesEvent::Changed);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }
}
impl Render for HarnessUpdates {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_visible() {
            return div().into_any_element();
        }
        let busy = self.busy() || self.checking;
        let pending = self
            .updates
            .iter()
            .filter(|u| {
                !matches!(
                    self.rows.get(&u.harness),
                    Some(RowState::Updating | RowState::Updated(_))
                )
            })
            .cloned()
            .collect::<Vec<_>>();
        let updated = self
            .rows
            .values()
            .any(|s| matches!(s, RowState::Updated(_)));
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(content(0.1))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.))
                    .font_weight(vorkui::FontWeight::SEMIBOLD)
                    .child(if self.checking {
                        "Checking CLI updates…"
                    } else if self.updates.is_empty() {
                        if self.unavailable.is_empty() {
                            "No CLI updates found"
                        } else {
                            "CLI update check"
                        }
                    } else if pending.is_empty() && updated {
                        if self.updates.len() == 1 {
                            "CLI updated"
                        } else {
                            "CLIs updated"
                        }
                    } else if self.updates.len() == 1 {
                        "CLI update available"
                    } else {
                        "CLI updates available"
                    }),
            );
        if pending.len() > 1 && !busy {
            header = header.child(
                div()
                    .id("update-all-harnesses")
                    .role(Role::Button)
                    .map(vorkspace_ui::theme::tab_reachable)
                    .aria_label("Update all")
                    .cursor_pointer()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(radius::CONTROL))
                    .text_size(px(11.))
                    .text_color(content(0.7))
                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.start(pending.clone(), false, cx)),
                    )
                    .child("Update all"),
            );
        }
        header = header.child(
            div()
                .id("dismiss-harness-updates")
                .role(Role::Button)
                .map(|button| keyboard_reachable(button, !busy))
                .aria_label("Dismiss CLI updates")
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::CONTROL))
                .text_color(content(if busy { 0.16 } else { 0.4 }))
                .when(!busy, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                })
                .child(icon("x", 12.)),
        );
        let mut panel = div().relative().child(header);
        for update in &self.updates {
            let state = self.rows.get(&update.harness);
            let mut line = div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(provider_icon(update.harness.id(), 16.))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .font_weight(vorkui::FontWeight::MEDIUM)
                        .child(update.harness.label()),
                );
            if let Some(RowState::Updated(version)) = state {
                line = line.child(
                    div()
                        .text_size(px(11.))
                        .text_color(vorkspace_ui::theme::success())
                        .child(format!("✓ Updated to {version}")),
                );
            } else {
                let updating = matches!(state, Some(RowState::Updating));
                let target = update.clone();
                line = line
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_family("monospace")
                            .text_color(content(0.5))
                            .child(format!("{} → {}", update.installed, update.latest)),
                    )
                    .child(
                        div()
                            .id(vorkui::SharedString::from(format!(
                                "update-harness-{}",
                                update.harness.id()
                            )))
                            .role(Role::Button)
                            .aria_label(format!("Update {}", update.harness.label()))
                            .map(|button| keyboard_reachable(button, !busy))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(radius::CONTROL))
                            .bg(content(0.1))
                            .text_size(px(11.))
                            .opacity(if busy { 0.6 } else { 1. })
                            .when(!busy, |el| {
                                el.cursor_pointer()
                                    .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.15)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start(vec![target.clone()], false, cx)
                                    }))
                            })
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .when(updating, |el| {
                                el.child(crate::panel_kit::spinner("harness-update-spinner", 12.))
                            })
                            .child(if updating {
                                "Updating"
                            } else if matches!(state, Some(RowState::Failed)) {
                                "Retry"
                            } else {
                                "Update"
                            }),
                    );
            }
            let row = div()
                .px(px(12.))
                .py(px(10.))
                .border_b_1()
                .border_color(content(0.1))
                .child(line)
                .when(matches!(state, Some(RowState::Failed)), |d| {
                    d.child(
                        div()
                            .mt(px(6.))
                            .text_size(px(11.))
                            .text_color(content(0.65))
                            .child("Couldn’t update. Try again, or update it from Terminal."),
                    )
                });
            panel = panel.child(row);
        }
        super::surface::glass_frame()
            .id("harness-update-notice")
            .role(Role::Status)
            .aria_label("CLI updates")
            .child(panel.when(self.manual && !self.checking, |panel| {
                panel.children(self.unavailable.iter().map(|reason| {
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(11.))
                        .text_color(content(0.6))
                        .child(reason.clone())
                }))
            }))
            .into_any_element()
    }
}
