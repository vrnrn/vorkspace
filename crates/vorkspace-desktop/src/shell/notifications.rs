//! Delivers window notifications and routes native clicks back to their session.
use super::*;
use crate::notifications::{
    app_update::{self, AppUpdateEvent, InstalledUpdateNotice, WhatsNew, WhatsNewEvent},
    approvals::{self, ApprovalNotices, PendingInput, SessionInputs},
    delivery::{self, Target},
    errors,
    file_error::{FileActionError, FileActionErrorEvent},
    harness_updates::{HarnessUpdates, HarnessUpdatesEvent},
    platform,
};
use std::{collections::BTreeSet, time::Duration};

pub(super) struct State {
    pub region: AnchorSlot,
    pub harness: Entity<HarnessUpdates>,
    pub approvals: Entity<ApprovalNotices>,
    pub installed: Entity<InstalledUpdateNotice>,
    pub file_error: Entity<FileActionError>,
    pub(super) whats_new: Option<(Entity<WhatsNew>, Subscription, FocusHandle)>,
    html_notice_visible: bool,
    announcements: approvals::InputAnnouncements,
    #[cfg(test)]
    pub(super) spoken: Vec<String>,
    responding: HashSet<i64>,
    pub(super) pending_input_sessions: BTreeSet<i64>,
    /// Waiting sessions already stepped through with Next Waiting Session.
    pub(super) stepped: BTreeSet<i64>,
    sequence: u64,
    badge: usize,
    pub(super) waiting: usize,
    sounds_enabled: bool,
    sounds_enabled_at: u64,
}

impl State {
    pub(super) fn new(workspace: &Workspace, cx: &mut Context<Shell>) -> Self {
        Self {
            region: AnchorSlot::default(),
            harness: cx.new_entity(|cx| HarnessUpdates::new(&workspace.preferences, cx)),
            approvals: cx.new_entity(|_| ApprovalNotices::default()),
            installed: cx.new_entity(|_| InstalledUpdateNotice::new(None)),
            file_error: cx.new_entity(|_| FileActionError::new()),
            whats_new: None,
            html_notice_visible: false,
            announcements: Default::default(),
            #[cfg(test)]
            spoken: Vec::new(),
            responding: HashSet::new(),
            pending_input_sessions: BTreeSet::new(),
            stepped: BTreeSet::new(),
            sequence: 0,
            badge: 0,
            waiting: 0,
            sounds_enabled: workspace.preferences.sounds,
            sounds_enabled_at: 0,
        }
    }
}

impl Shell {
    pub(super) fn refresh_notification_permission(&self, cx: &mut Context<Self>) {
        self.app_core
            .update(cx, |core, cx| core.refresh_notification_permission(cx));
    }

    /// Observe completion independently of whether the window paints a frame.
    pub(super) fn notification_session_changed(&mut self, id: i64, cx: &mut Context<Self>) {
        self.notification_input_changed(id, cx);
        let Some(view) = self.sessions.get(&id) else {
            return;
        };
        let chat = view.read(cx);
        if chat.responding() || chat.checking_outcome() {
            self.notification_state.responding.insert(id);
            return;
        }
        if !self.notification_state.responding.remove(&id)
            || self
                .bots
                .as_ref()
                .is_some_and(|bots| bots.read(cx).is_bot_session(id))
        {
            return;
        }
        let summary = chat.summary.clone();
        let Some((result, body)) = chat.completion_notice(cx) else {
            return;
        };
        let verb = match result {
            Completion::Done => "finished",
            Completion::Failed => "failed",
            Completion::Unconfirmed => "has an unconfirmed result",
        };
        self.announce(format!("{} {verb}", summary.title));
        self.deliver_turn_notice(&summary, result, &body, cx);
    }

    fn deliver_turn_notice(
        &mut self,
        summary: &Session,
        result: Completion,
        body: &str,
        cx: &mut Context<Self>,
    ) {
        use crate::sound::Cue;
        let (category, cue) = match result {
            Completion::Done => ("agentFinished", Cue::Finished),
            Completion::Failed => ("agentFailed", Cue::Input),
            Completion::Unconfirmed => ("agentUnconfirmed", Cue::Input),
        };
        self.deliver_session_notice(summary, category, body, Some(cue), cx);
    }

    pub(super) fn release_session_notice(&mut self, id: i64, cx: &mut Context<Self>) {
        self.notification_state.responding.remove(&id);
        self.notification_input_changed(id, cx);
    }

    fn notification_input_changed(&mut self, id: i64, cx: &mut Context<Self>) {
        let pending = self
            .notification_chat(id, cx)
            .is_some_and(|view| view.read(cx).needs_approval());
        if pending {
            self.notification_state.pending_input_sessions.insert(id);
        } else if !self.notification_state.pending_input_sessions.remove(&id) {
            return;
        }
        self.process_notification_inputs(cx);
        self.project_rail_frame.update(cx, |_, cx| cx.notify());
        if self.showing_home() {
            cx.notify();
        }
    }

    pub(super) fn bind_notices(&mut self, cx: &mut Context<Self>) {
        self.observations.push(cx.subscribe(
            &self.notification_state.harness,
            |this, _, event, cx| {
                if let HarnessUpdatesEvent::Updated(kind) = event {
                    for view in this.notification_chats(cx) {
                        if Kind::from_id(&view.read(cx).summary.provider) == *kind {
                            view.update(cx, |view, cx| {
                                view.refresh_models_after_harness_update(cx)
                            });
                        }
                    }
                    this.sync_settings(cx);
                }
                cx.notify();
            },
        ));
        self.observations.push(cx.subscribe(
            &self.notification_state.approvals,
            |this, _, event, cx| match event {
                approvals::Action::Hide(requests) => {
                    this.notification_state.announcements.hide_cards(requests);
                    cx.notify();
                }
                approvals::Action::OpenHome => {
                    cx.spawn(async move |this, cx| {
                        let _ = this.update_in(cx, |shell, window, cx| {
                            if shell.pending_home_count() > 0 {
                                shell.show_home(window, cx);
                            }
                        });
                    })
                    .detach();
                }
                approvals::Action::OpenSession { session_id } => {
                    if let Ok(id) = session_id.parse() {
                        this.open_notice_target(Target(id), cx);
                    }
                }
                approvals::Action::Decide {
                    request: (key, turn),
                    decision,
                } => {
                    if let Ok(id) = key.session_id.parse()
                        && let Some(view) = this.notification_chat(id, cx)
                        && view.read(cx).decision_turn().as_ref() == turn.as_ref()
                    {
                        view.update(cx, |view, cx| {
                            view.decide_notification_request(
                                &key.request_id,
                                (**decision).clone(),
                                cx,
                            );
                        });
                    }
                    cx.notify();
                }
            },
        ));
        self.observations.push(cx.subscribe(
            &self.notification_state.installed,
            |this, _, event, cx| match event {
                AppUpdateEvent::Open(version) => this.open_whats_new(version.clone(), cx),
                AppUpdateEvent::Dismiss => {
                    this.notification_state
                        .installed
                        .update(cx, |notice, cx| notice.set_version(None, cx));
                    this.invalidate_chrome(cx);
                    cx.notify();
                }
            },
        ));
        self.observations.push(cx.subscribe(
            &self.notification_state.file_error,
            |this, _, _: &FileActionErrorEvent, cx| {
                this.notification_state
                    .file_error
                    .update(cx, |notice, cx| notice.set_message(None, cx));
                cx.notify();
            },
        ));
        if let Some(bots) = self.bots.clone() {
            self.observations.push(cx.subscribe(
                &bots,
                |this, _, event: &crate::bots::NotificationChanged, cx| {
                    this.notification_input_changed(event.0, cx);
                    this.clear_seen_bot_result(event.0, cx);
                    cx.notify()
                },
            ));
            self.observations.push(cx.subscribe(
                &bots,
                |this, bots, event: &crate::bots::NotificationFinished, cx| {
                    // Primary Bot chats live outside the Sessions directory. Use
                    // the same completion that passed the Bot's quiet-report rules.
                    let id = event.summary.id;
                    if bots.read(cx).roster.of_session(id).is_some()
                        && !this.notice_session_visible(id, cx)
                        && this.workspace.unread_outcomes.insert(id, event.result)
                            != Some(event.result)
                    {
                        this.save_layout(cx);
                        this.invalidate_chrome(cx);
                        cx.notify();
                    }
                    this.deliver_turn_notice(&event.summary, event.result, &event.body, cx);
                },
            ));
        }
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            locked(&store).and_then(|store| app_update::consume_installed_update(&store))
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(version)) = work.await {
                let _ = this.update(cx, |this, cx| {
                    this.notification_state
                        .installed
                        .update(cx, |notice, cx| notice.set_version(Some(version), cx));
                    this.invalidate_chrome(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn start_native_notifications(&mut self, cx: &mut Context<Self>) {
        crate::notifications::platform::set_dock_badge(0);
        self.app_core
            .update(cx, |core, cx| core.start_native_notifications(cx));
        self.notification_state.badge = 0;
        self.notification_state.pending_input_sessions = self
            .notification_chats(cx)
            .iter()
            .map(|view| view.read(cx))
            .filter(|chat| chat.needs_approval())
            .map(|chat| chat.summary.id)
            .collect();
        self.process_notification_inputs(cx);
    }

    pub(super) fn notification_chats(&self, cx: &App) -> Vec<Entity<Conversation>> {
        let mut views: Vec<_> = self.sessions.values().cloned().collect();
        if let Some(bots) = &self.bots {
            views.extend(bots.read(cx).all_notification_chats(cx));
        }
        let mut seen = HashSet::new();
        views.retain(|view| seen.insert(view.read(cx).summary.id));
        views.sort_by_key(|view| view.read(cx).summary.id);
        views
    }

    pub(super) fn notification_chat(&self, id: i64, cx: &App) -> Option<Entity<Conversation>> {
        self.sessions
            .get(&id)
            .cloned()
            .or_else(|| self.bots.as_ref()?.read(cx).notification_entity(id, cx))
    }

    pub(super) fn announce(&mut self, message: String) {
        #[cfg(test)]
        self.notification_state.spoken.push(message.clone());
        vorkspace_macos::accessibility::announce(&message);
    }

    fn announce_input(&mut self, title: &str, label: &str) {
        self.announce(format!("{title} needs your input: {label}"));
    }

    /// Advance banners and the Dock badge while an occluded window skips render.
    pub(super) fn process_notification_inputs(&mut self, cx: &mut Context<Self>) {
        let snapshots = self.input_snapshots(false, cx);
        self.publish_pending_inputs(&snapshots, cx);
    }

    #[cfg(test)]
    pub(super) fn dock_badge(&self) -> usize {
        self.notification_state.badge
    }

    /// Provider requests and Bot decisions, one entry per conversation.
    fn input_snapshots(&self, check_visibility: bool, cx: &App) -> Vec<SessionInputs> {
        let mut decisions = HashMap::<i64, Vec<PendingInput>>::new();
        let shared = self.app_core.read(cx).bot_roster.read(cx);
        for decision in shared.decisions() {
            decisions
                .entry(decision.session)
                .or_default()
                .push(PendingInput {
                    turn: None,
                    request_id: decision.id,
                    kind: approvals::InputKind::Question,
                    label: decision.label,
                    detail: String::new(),
                });
        }
        let mut sessions: Vec<_> = self
            .notification_state
            .pending_input_sessions
            .iter()
            .chain(decisions.keys())
            .copied()
            .collect();
        sessions.sort_unstable();
        sessions.dedup();
        sessions
            .into_iter()
            .filter_map(|id| {
                let view = self.notification_chat(id, cx);
                let chat = view.as_ref().map(|view| view.read(cx));
                let mut pending = chat
                    .map(|chat| chat.pending_notification_inputs(cx))
                    .unwrap_or_default();
                pending.extend(decisions.remove(&id).unwrap_or_default());
                if pending.is_empty() {
                    return None;
                }
                let bot = shared.committed().and_then(|roster| roster.of_session(id));
                let provider = chat.map_or("", |chat| chat.summary.provider.as_str());
                Some(SessionInputs {
                    session_id: id.to_string(),
                    title: chat
                        .map(|chat| chat.display_title().to_owned())
                        .or_else(|| bot.map(|bot| bot.label()))
                        .unwrap_or_default(),
                    provider: provider.to_owned(),
                    harness: Kind::display_label(provider).to_owned(),
                    pending,
                    // An on-screen conversation already shows its request inline.
                    conversation_focused: check_visibility && self.notice_session_visible(id, cx),
                })
            })
            .collect()
    }

    fn publish_pending_inputs(&mut self, snapshots: &[SessionInputs], cx: &mut Context<Self>) {
        self.notification_state.waiting = snapshots.iter().map(|s| s.pending.len()).sum();
        let badge = delivery::dock_badge_count(
            snapshots
                .iter()
                .filter_map(|s| Some((s.session_id.parse().ok()?, !s.pending.is_empty()))),
        );
        if badge != self.notification_state.badge {
            self.notification_state.badge = badge;
            crate::notifications::platform::set_dock_badge(badge);
        }
        for (session, input) in self.notification_state.announcements.reconcile(snapshots) {
            if let Ok(id) = session.session_id.parse()
                && let Some(view) = self.notification_chat(id, cx)
            {
                let summary = view.read(cx).summary.clone();
                self.announce_input(&summary.title, &input.label);
                let body = if input.kind == approvals::InputKind::Approval {
                    format!("Approve: {}", input.label)
                } else {
                    input.label
                };
                self.deliver_session_notice(
                    &summary,
                    "agentInput",
                    &body,
                    Some(crate::sound::Cue::Input),
                    cx,
                );
            }
        }
    }

    pub(super) fn clear_seen_bot_result(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.workspace.unread_outcomes.contains_key(&id)
            && (self.notice_session_visible(id, cx)
                || self
                    .notification_chat(id, cx)
                    .is_some_and(|chat| chat.peek(cx).turn_in_flight()))
        {
            self.workspace.unread_outcomes.remove(&id);
            self.save_layout(cx);
            self.invalidate_chrome(cx);
        }
    }

    pub(super) fn notice_session_visible(&self, id: i64, cx: &App) -> bool {
        if self.pages.settings.is_some() || self.pages.search.is_some() {
            return false;
        }
        self.workspace.active_tab().is_some_and(|tab| {
            let layout = self.workspace.layout(tab);
            let split = layout.is_split();
            layout.leaves().into_iter().any(|leaf| {
                // A split can be scrolled or clipped. Only suppress a
                // toast when the whole pane can show the inline request.
                if split {
                    let Some((canvas, viewport)) =
                        self.panes.bounds.get().zip(self.panes.viewport.get())
                    else {
                        return false;
                    };
                    let rect = leaf.rect;
                    let top_left = viewport.origin
                        + self.panes.scroll.offset()
                        + vorkui::point(canvas.size.width * rect.x, canvas.size.height * rect.y);
                    let bottom_right = top_left
                        + vorkui::point(canvas.size.width * rect.w, canvas.size.height * rect.h);
                    let tolerance = px(0.5);
                    if top_left.x < viewport.left() - tolerance
                        || top_left.y < viewport.top() - tolerance
                        || bottom_right.x > viewport.right() + tolerance
                        || bottom_right.y > viewport.bottom() + tolerance
                    {
                        return false;
                    }
                }
                self.chat_in_pane(leaf.id, cx)
                    .is_some_and(|chat| chat.read(cx).summary.id == id)
            })
        })
    }

    pub(super) fn sync_notices(&mut self, cx: &mut Context<Self>) {
        let now = vorkspace_core::time::now_ms();
        let sounds = self.workspace.preferences.sounds;
        if self.notification_state.sounds_enabled != sounds {
            self.notification_state.sounds_enabled = sounds;
            if sounds {
                self.notification_state.sounds_enabled_at = now;
            }
        }
        let mut snapshots = self.input_snapshots(self.window.active, cx);
        self.publish_pending_inputs(&snapshots, cx);
        self.notification_state
            .announcements
            .filter_cards(&mut snapshots);
        self.notification_state.approvals.update(cx, |notices, cx| {
            // These pages already link to waiting requests in the rail or
            // header. A persistent card would obscure search and page actions.
            let inline = self.showing_home()
                || self.showing_analytics()
                || self.pages.settings.is_some()
                || (self.classic_rail_width() > 0.
                    && (self.pages.search.is_some()
                        || self.on_work_page(crate::workspace::AppPane::Board)
                        || self.on_work_page(crate::workspace::AppPane::Sessions)));
            notices.sync(if inline { &[] } else { &snapshots }, cx);
        });
    }

    pub(super) fn deliver_session_notice(
        &mut self,
        summary: &Session,
        category: &str,
        body: &str,
        cue: Option<crate::sound::Cue>,
        cx: &mut Context<Self>,
    ) {
        let occurred = vorkspace_core::time::now_ms();
        let prefs = &self.workspace.preferences;
        let notify = delivery::should_notify(
            prefs.notifications,
            self.app_core.read(cx).notification_permission,
            self.window.active,
            self.notice_session_visible(summary.id, cx),
        );
        if !notify {
            if prefs.sounds
                && occurred >= self.notification_state.sounds_enabled_at
                && let Some(cue) = cue
            {
                crate::sound::play(cue, self.store.clone());
            }
            return;
        }
        self.notification_state.sequence = self.notification_state.sequence.wrapping_add(1);
        let body = if body.trim().is_empty() && category == "agentFinished" {
            format!("{} finished", Kind::display_label(&summary.provider))
        } else {
            body.to_owned()
        };
        let receiver = platform::show(platform::Notification {
            tag: Target(summary.id).tag(self.notification_state.sequence),
            subtitle: summary.title.clone(),
            body: vorkspace_core::response::clip_body(&body),
            sound: prefs.sounds,
        });
        let work = cx.background_executor().spawn(async move {
            receiver
                .recv_timeout(Duration::from_secs(5))
                .ok()
                .is_some_and(|result| result.is_ok())
        });
        cx.spawn(async move |this, cx| {
            let accepted = work.await;
            let _ = this.update(cx, |this, _| {
                let prefs = &this.workspace.preferences;
                if !accepted
                    && prefs.sounds
                    && occurred >= this.notification_state.sounds_enabled_at
                    && let Some(cue) = cue
                {
                    crate::sound::play(cue, this.store.clone());
                }
            });
        })
        .detach();
    }

    pub(super) fn open_notice_target(&mut self, target: Target, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.show_notice_target(target, window, cx);
            });
        })
        .detach();
    }

    pub(super) fn show_notice_target(
        &mut self,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Target(id) = target;
        self.close_settings(window, cx);
        self.leave_app_search(cx);
        if let Some(bots) = self.bots.clone()
            && bots.update(cx, |m, cx| m.open_notification_session(id, window, cx))
        {
            window.activate_window();
            return true;
        }
        // Habit runs share their live Conversation with the Bot
        // manager. Adopt that entity so controls answer the running
        // provider, rather than constructing a disconnected history.
        if !self.sessions.contains_key(&id)
            && let Some(view) = self.notification_chat(id, cx)
        {
            let summary = view.read(cx).summary.clone();
            self.session_marks.insert(
                id,
                cx.new_entity(|_| SessionMark::new(summary.provider.clone())),
            );
            self.tab_marks.insert(
                id,
                cx.new_entity(|_| SessionMark::tab(summary.provider.clone())),
            );
            self.observations.push(cx.subscribe(
                &view,
                move |this, _, change: &SessionChanged, cx| {
                    this.refresh_session_mark(id, cx);
                    if change.affects_attention() {
                        this.notification_session_changed(id, cx);
                    }
                    this.invalidate_chrome(cx);
                    cx.notify();
                },
            ));
            self.sessions.insert(id, view);
            self.directory.track(id);
        }
        if !self.has_session(id, cx) {
            return false;
        }
        let revision = self.navigation_revision;
        self.open(id, window, cx);
        if self.navigation_revision == revision || self.workspace.active != Some(id) {
            return false;
        }
        // An attached file can be the sole visible pane of a conversation.
        // A message target needs its chat even when the last visit hid it.
        if self.files.focused {
            self.chat_hidden_off(id, cx);
            self.files.focused = false;
            self.focus_active(window, cx);
        }
        window.activate_window();
        true
    }

    pub(super) fn open_whats_new(&mut self, version: String, cx: &mut Context<Self>) {
        let view = cx.new_entity(|cx| WhatsNew::new(version, cx));
        let events = cx.subscribe(&view, |this, _, _: &WhatsNewEvent, cx| {
            this.notification_state.whats_new = None;
            cx.notify();
        });
        self.notification_state.whats_new = Some((view, events, cx.focus_handle()));
        cx.notify();
    }

    fn visible_find_bar(&self, cx: &App) -> bool {
        if self.pages.settings.is_some() || self.pages.search.is_some() {
            return false;
        }
        let finding = |pane| {
            self.chat_in_pane(pane, cx)
                .is_some_and(|chat| chat.read(cx).finding())
        };
        self.workspace
            .active_tab()
            .is_some_and(|tab| match self.workspace.layouts.get(&tab) {
                Some(layout) if layout.is_split() => {
                    layout.leaves().iter().any(|leaf| finding(leaf.id))
                }
                _ => self.workspace.active.is_some_and(finding),
            })
    }

    pub(super) fn notices_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let floating = self.task_panel_floating();
        let state = &self.notification_state;
        let bot_error = self.bots.as_ref().and_then(|bots| {
            bots.read(cx)
                .error
                .clone()
                .map(|message| (bots.clone(), message))
        });
        let file_error = state.file_error.read(cx).is_visible();
        let cli_update = state.harness.read(cx).is_visible();
        let approvals = !state.approvals.read(cx).is_empty() && !floating;
        let retry_save = self.app_core.read(cx).settings_need_retry;
        let visible = retry_save
            || self.error.is_some()
            || bot_error.is_some()
            || file_error
            || cli_update
            || approvals;
        // An unanswered request can stay here while the user searches a different chat.
        let inset = if visible && self.visible_find_bar(cx) {
            Conversation::FIND_BAR_BOTTOM
        } else {
            0.
        };
        let state = &mut self.notification_state;
        let was_visible = std::mem::replace(&mut state.html_notice_visible, visible);
        let stack = div()
            .id("notification-stack")
            .debug_selector(|| "notification-stack".into())
            .absolute()
            .top(px(TITLE_BAR_HEIGHT + 12. + inset))
            // Keep the Sessions and Teammates panel clickable.
            .right(px(12. + self.task_panel.painted))
            .w(px(360.))
            .max_w(px((self.window.viewport_width
                - self.task_panel.painted
                - 24.)
                .max(0.)))
            .flex()
            .flex_col()
            .items_end()
            .gap(px(8.))
            .child(state.region.probe())
            .when(visible || was_visible, |stack| {
                stack.child(
                    vorkui::canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            crate::native_view::html::cover_notifications(
                                window,
                                if visible { bounds } else { Bounds::default() },
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .when(retry_save, |stack| {
                stack.child(
                    crate::notifications::surface::toast_frame()
                        .role(vorkui::Role::Status)
                        .p_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(13.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child("Workspace changes aren’t saved yet."),
                        )
                        .child(
                            crate::controls::secondary_button(
                                "retry-workspace-save",
                                "Retry saving workspace",
                                false,
                                false,
                            )
                            .debug_selector(|| "retry-workspace-save".into())
                            .child("Retry save")
                            .on_click(cx.listener(
                                |shell, _, _, cx| {
                                    shell.app_core.update(cx, AppCore::retry_settings);
                                    cx.notify();
                                },
                            )),
                        ),
                )
            })
            .when_some(self.error.clone(), |stack, message| {
                stack.child(errors::card(
                    "app-error",
                    message,
                    icon_button("dismiss-error", "Dismiss error", "close")
                        .debug_selector(|| "dismiss-error".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        })),
                ))
            })
            .when_some(bot_error, |stack, (bots, message)| {
                stack.child(errors::card(
                    "bot-error",
                    message,
                    icon_button("bot-error-close", "Dismiss Bot error", "close")
                        .debug_selector(|| "bot-error-close".into())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            bots.update(cx, |bots, cx| bots.dismiss_error(cx));
                        })),
                ))
            })
            .when(file_error, |stack| stack.child(state.file_error.clone()))
            .when(cli_update, |d| {
                d.child(div().w(px(340.)).max_w_full().child(state.harness.clone()))
            })
            .when(approvals, |d| {
                d.child(
                    div()
                        .w(px(360.))
                        .max_w_full()
                        .child(state.approvals.clone()),
                )
            });
        // Toasts remain actionable above dialogs, including Bot settings.
        vorkui::deferred(stack)
            .with_priority(110)
            .into_any_element()
    }

    pub(super) fn notice_modals(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut elements = Vec::new();
        if let Some((view, _, focus)) = &self.notification_state.whats_new {
            let view = view.clone();
            let focus = focus.clone();
            if !focus.contains_focused(window, cx) {
                window.focus(&focus, cx);
            }
            elements.push(
                div()
                    .id("whats-new-overlay")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(vorkui::rgba(0x00000066))
                    .track_focus(&focus)
                    .on_action(cx.listener(
                        |this, _: &vorkspace_ui::actions::DismissMenu, _, cx| {
                            this.notification_state.whats_new = None;
                            cx.notify();
                        },
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.notification_state.whats_new = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(view),
                    )
                    .into_any_element(),
            );
        }
        elements
    }
}

#[cfg(test)]
mod announcement_tests;
#[cfg(test)]
mod error_tests;
