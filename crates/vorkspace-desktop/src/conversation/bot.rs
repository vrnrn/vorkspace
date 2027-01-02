use super::*;
use crate::avatar::BotLookConfig;
use std::path::PathBuf;
use vorkspace_core::bot::Bot;
use vorkui::App;
#[cfg(test)]
#[path = "bot_tests.rs"]
mod tests;
/// The user picked a starter that needs a shared folder, and there is none.
pub(crate) struct StartInFolder;
impl EventEmitter<StartInFolder> for Conversation {}

pub(crate) fn folder_starter(folder: &str) -> String {
    format!("Look around {folder} and tell me how it works.")
}

#[derive(Default)]
pub(super) struct ChatState {
    look: Option<BotLookConfig>,
    requests: Option<vorkui::AnyView>,
    retry_folder: bool,
    pub(super) show_header: bool,
    pub(super) header_action: Option<crate::bot_header::Activate>,
    pub(super) peer_delivery: Option<PeerDelivery>,
}
pub(super) struct PeerDelivery {
    pub(super) live_id: Option<String>,
    pub(super) origin: Option<vorkspace_core::bot::peers::Origin>,
    pub(super) receipt: async_channel::Sender<Result<(), String>>,
}

impl Conversation {
    pub(crate) fn set_bot_requests(&mut self, requests: vorkui::AnyView, cx: &mut Context<Self>) {
        self.bot_ui.requests = Some(requests);
        cx.notify();
    }

    pub(crate) fn show_bot_header(
        &mut self,
        action: Option<crate::bot_header::Activate>,
        cx: &mut Context<Self>,
    ) {
        if !self.bot_ui.show_header || self.bot_ui.header_action.is_some() != action.is_some() {
            self.bot_ui.show_header = true;
            cx.notify();
        }
        self.bot_ui.header_action = action;
    }
    pub(crate) fn bot_quote(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.read(cx).is_composing() {
            return;
        }
        self.input.update(cx, |i, cx| {
            i.set_text(
                vorkspace_core::composer::append_selection_quote(&i.content, text),
                cx,
            );
        });
        window.focus(&self.input.focus_handle(cx), cx);
    }
    pub(crate) fn bot_attention(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.inline_provider_requests(window, cx)
    }
    pub(crate) fn set_main_bot(&mut self, selected: Option<&str>) {
        if let Some(launch) = &mut self.settings.bot {
            launch.main_bot = selected == Some(launch.id.as_str());
        }
    }

    pub(crate) fn configure_bot(&mut self, bot: &Bot, root: PathBuf, cx: &mut Context<Self>) {
        let mut launch = bot.launch_context(root, std::env::current_exe().unwrap_or_default());
        self.input
            .update(cx, |input, cx| input.bot_composer(&launch.name, cx));
        self.completion
            .update(cx, |completion, cx| completion.for_bot(&launch, cx));
        let look = BotLookConfig::from_bot(bot);
        let prefs = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .cloned()
            .unwrap_or_default();
        launch.user_name = prefs.profile_name.trim().to_owned();
        self.transcript.update(cx, |t, cx| {
            t.apply_preferences(&prefs, cx);
            t.file_source = Some(crate::file_link::Source::bot(bot, self.summary.cwd.clone()));
            t.bot_mode_with_look(look, &launch.name)
        });
        self.bot_ui.look = Some(look);
        self.settings.bot = Some(launch);
        cx.notify();
    }
    /// The transcript and the composer under it share one width. A Bot hears
    /// about a changed name on its next turn.
    pub(crate) fn apply_preferences(
        &mut self,
        prefs: &vorkspace_ui::preferences::Preferences,
        cx: &mut Context<Self>,
    ) {
        if let Some(launch) = &mut self.settings.bot {
            launch.user_name = prefs.profile_name.trim().to_owned();
        }
        self.transcript
            .update(cx, |view, cx| view.apply_preferences(prefs, cx));
        cx.notify();
    }
    pub(crate) fn bot_history_loading(&self) -> bool {
        self.history_loading()
    }

    pub(crate) fn bot_effective_access(&self) -> AccessMode {
        self.turn.access.unwrap_or(if self.settings.plan {
            AccessMode::ReadOnly
        } else {
            self.settings.access
        })
    }

    pub(crate) fn peer_configuration_status(&self) -> Option<Result<(), String>> {
        // An unread conversation can still be loading older messages after
        // the first page has set `loaded`. Wait until it can accept a send.
        if !self.turn_in_flight() && self.history_loading() {
            None
        } else if self.turn_in_flight() || self.loaded {
            Some(Ok(()))
        } else {
            Some(Err(self.status.clone()))
        }
    }

    /// A provider may accept the assignment just before it signals that
    /// live input is ready. Wait on that signal only for this exact turn.
    pub(crate) fn peer_delivery_status(&self, followup: Option<u64>) -> Option<Result<(), String>> {
        let Some(generation) = followup else {
            return self.peer_configuration_status();
        };
        if self.submission_generation != generation || self.turn.state != TurnState::Running {
            return Some(Err(
                "The assignment ended before the follow-up could be sent".into(),
            ));
        }
        self.turn.ready().then_some(Ok(()))
    }

    pub(super) fn apply_peer_receipt(
        &mut self,
        turn_ready: bool,
        input: Option<&(String, Result<(), String>)>,
    ) {
        let Some(delivery) = self.bot_ui.peer_delivery.as_ref() else {
            return;
        };
        let result = match delivery.live_id.as_ref() {
            None if turn_ready => Some(Ok(())),
            Some(expected) => input.filter(|(id, _)| id == expected).map(|(_, result)| {
                result
                    .as_ref()
                    .copied()
                    .map_err(|error| Self::peer_failure(error).to_owned())
            }),
            _ => None,
        };
        if let Some(result) = result
            && let Some(delivery) = self.bot_ui.peer_delivery.take()
        {
            if result.is_ok() && delivery.origin.is_some() {
                self.turn.peer = delivery.origin;
            }
            let _ = delivery.receipt.try_send(result);
        }
    }

    pub(crate) fn operator_allows(&self, action: &str) -> bool {
        self.loaded
            && self.responding()
            && self.turn.access.is_some_and(|running| {
                let access = self.settings.access;
                vorkspace_core::bot::api::is_read_only(action)
                    || (access != AccessMode::ReadOnly && running.permits(access))
            })
    }

    /// The turn stays connected when the user sends a correction. After a
    /// queued write, check that the caller still speaks for the same request.
    pub(crate) fn owns_work_request(
        &self,
        origin: Option<&vorkspace_core::bot::RequestOrigin>,
        cx: &App,
    ) -> bool {
        let Some(origin) = origin else { return false };
        let direct = self.summary.id == origin.session;
        if self
            .composer_draft
            .pending_origin()
            .is_some_and(|id| !direct || id != &origin.message_id)
        {
            return false;
        }
        if direct && self.accepted_bot_message() == Some(origin.message_id.as_str()) {
            return true;
        }
        // A teammate's assignment or a returned report has its own message
        // ID. Only a trusted internal prompt can carry an earlier origin.
        let Some(prompt) = self
            .bot_rows(cx)
            .iter()
            .rev()
            .find(|row| row.first && row.is_prompt())
        else {
            return false;
        };
        prompt.role == "bot-system"
            && vorkspace_core::bot::peers::origin(&prompt.text)
                .and_then(|peer| peer.request_origin)
                .or_else(|| vorkspace_core::bot::tasks::request_origin(&prompt.text))
                .as_ref()
                == Some(origin)
    }

    pub(crate) fn answering_peer(&self) -> bool {
        self.turn.peer.is_some() || self.turn.reporting
    }
    pub(crate) fn bot_settled(&self) -> bool {
        !self.turn_in_flight()
    }
    pub(crate) fn bot_execution_settings(&self) -> Settings {
        self.settings_with_model()
    }
    pub(crate) fn send_card_choice(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        if !self.composer_draft.ready_for_replacement()
            || self.attaching
            || !self.pending_attachments.is_empty()
            || !self.attachments.is_empty()
            || self.input.read(cx).is_composing()
            || !self.input.read(cx).content.is_empty()
        {
            self.composer_draft.refusal =
                Some("Finish your current message before choosing a reply.");
            cx.notify();
            return;
        }
        self.input
            .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
        self.send(cx);
    }
    pub(crate) fn bot_rows<'a>(&self, cx: &'a App) -> &'a [vorkspace_core::transcript::Row] {
        self.transcript.read(cx).source_rows()
    }
    pub(crate) fn bot_row_origin(&self, cx: &App) -> usize {
        self.transcript.read(cx).storage_origin().unwrap_or(0)
    }
    pub(crate) fn bot_row_count(&self, cx: &App) -> usize {
        self.bot_row_origin(cx)
            .saturating_add(self.bot_rows(cx).len())
    }
    pub(crate) fn bot_status(&self) -> &'static str {
        if self.needs_approval() || self.settings.usage_limit.is_some() {
            "needs-you"
        } else if self.turn_in_flight() {
            "working"
        } else {
            "idle"
        }
    }
    /// A compact description of the conversation owner's current lifecycle.
    pub(crate) fn bot_status_label(&self) -> &'static str {
        if self.needs_approval() {
            "Needs your input"
        } else if self.settings.usage_limit.is_some() {
            "Usage limit reached"
        } else if self.is_stopping() {
            "Stopping"
        } else if self.responding() {
            if self.status == "Thinking…" {
                "Thinking"
            } else {
                "Working"
            }
        } else if self.history_loading() {
            "Loading"
        } else if self.status != "Ready" {
            "Needs attention"
        } else if self.summary.has_messages {
            "Done"
        } else {
            "Ready"
        }
    }
    pub(crate) fn bot_model(&self) -> Option<String> {
        self.selected_model().map(str::to_owned)
    }
    pub(crate) fn bot_model_label(&self) -> SharedString {
        self.model_label()
    }
    pub(crate) fn bot_stop(&mut self, cx: &mut Context<Self>) {
        self.stop_if_busy(cx);
    }
    #[cfg(test)]
    pub(crate) fn bot_history_writable(&self, cx: &App) -> bool {
        self.history_ready()
            && !self.turn_in_flight()
            && turn_driver::available(&self.store, self.summary.id, cx)
    }

    pub(crate) fn loaded_bot_history(&self) -> Option<(i64, i64)> {
        Some((self.summary.id, self.loaded_history_revision?))
    }

    pub(crate) fn can_receive_cards(&self, cx: &App) -> bool {
        self.loaded
            && !self.history_loading()
            && !self.turn_in_flight()
            && turn_driver::available(&self.store, self.summary.id, cx)
    }

    pub(crate) fn apply_cards(
        &mut self,
        appended: vorkspace_core::store::AppendedCards,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.loaded_history_revision != Some(appended.from)
            || self.bot_row_count(cx) != appended.start
            || !self.can_receive_cards(cx)
        {
            return false;
        }
        let Ok(store) = self.store.try_lock() else {
            return false;
        };
        store.observe_turn_tail(self.summary.id, appended.from, appended.to);
        drop(store);
        self.loaded_history_revision = Some(appended.to);
        self.transcript.update(cx, |view, cx| {
            view.patch(view.source_rows().len(), appended.rows, cx);
        });
        self.summary.has_messages = true;
        cx.emit(SessionChanged::History);
        cx.notify();
        true
    }

    #[cfg(test)]
    pub(crate) fn bot_post_reports(
        &mut self,
        reports: &[(&str, &str)],
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.bot_history_writable(cx) {
            return Err("Wait for the current turn before posting a report".into());
        }
        let now = vorkspace_core::time::now_ms();
        let rows = reports
            .iter()
            .map(|(role, text)| vorkspace_core::transcript::Row {
                role: (*role).into(),
                text: (*text).into(),
                first: true,
                sent_at: Some(now),
            })
            .collect::<Vec<_>>();
        let at = self.transcript.read(cx).source_rows().len();
        locked(&self.store)?.write_rows(self.summary.id, at, &rows)?;
        self.transcript.update(cx, |t, cx| t.patch(at, rows, cx));
        self.summary.has_messages = true;
        cx.emit(SessionChanged::History);
        cx.notify();
        Ok(())
    }
    pub(crate) fn bot_access_options(&self) -> Vec<MenuItem> {
        super::bot_settings::access_options(
            Kind::from_id(&self.summary.provider),
            self.settings.access,
            self.responding(),
        )
    }
    pub(crate) fn bot_access(
        &mut self,
        mode: vorkspace_core::agent::AccessMode,
        cx: &mut Context<Self>,
    ) {
        self.settings.access = mode.for_provider(Kind::from_id(&self.summary.provider));
        super::remember_access(self.settings.access, cx);
        self.save_settings(cx);
        cx.notify();
    }
    pub(crate) fn bot_model_options(&self) -> Vec<MenuItem> {
        super::bot_settings::model_options(
            Kind::from_id(&self.summary.provider),
            self.model_info(),
            &self.settings,
        )
    }
    pub(crate) fn bot_pick_model_option(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.turn_in_flight() {
            return Err("Wait for the current reply before changing model settings".into());
        }
        self.menu_choice(id, cx);
        cx.emit(SessionChanged::Configuration);
        Ok(())
    }

    fn can_fill_starter(&self, cx: &App) -> bool {
        !self.summary.has_messages && self.composer_vacant(cx)
    }

    pub(crate) fn finish_folder_starter(&mut self, prompt: Option<String>, cx: &mut Context<Self>) {
        self.bot_ui.retry_folder = prompt.is_none();
        if let Some(text) = prompt {
            self.fill_starter(text, cx);
        } else {
            cx.notify();
        }
    }

    /// Put a first message in the box, never over something already typed.
    pub(crate) fn fill_starter(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        if !self.can_fill_starter(cx) {
            return false;
        }
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        cx.notify();
        true
    }

    /// First messages for an empty conversation: a click fills the composer
    /// for editing rather than sending.
    pub(super) fn starters(
        &self,
        id: &'static str,
        starters: Vec<String>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .max_w(px(520.))
            .children(starters.into_iter().enumerate().map(|(ix, text)| {
                let fill = text.clone();
                self.starter(id, ix, text, cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.fill_starter(fill.clone(), cx) {
                            window.focus(&this.input.focus_handle(cx), cx);
                        }
                    }))
            }))
    }

    fn starter(&self, id: &'static str, ix: usize, text: String, cx: &App) -> vorkui::Div {
        let can_fill = self.can_fill_starter(cx);
        vorkspace_ui::theme::keyboard_reachable(div().id((id, ix)), can_fill)
            .debug_selector(move || format!("{id}-{ix}"))
            .role(vorkui::Role::Button)
            .aria_label(text.clone())
            .max_w_full()
            .min_w_0()
            .text_center()
            .px_3()
            .py(px(6.))
            .rounded_full()
            .border_1()
            .border_color(content(0.12))
            .text_size(px(12.))
            .text_color(content(0.75))
            .when(can_fill, |d| {
                d.cursor_pointer().hover(|s| {
                    s.bg(vorkspace_ui::fluid::hover(0.06))
                        .text_color(content(1.))
                })
            })
            .when(!can_fill, |d| d.opacity(0.45))
            .child(text)
    }

    /// What people ask Chief first. The last one is about a folder, so without
    /// one it asks for that before filling the box.
    fn chief_starters(&self, project: &str, cx: &mut Context<Self>) -> vorkui::Div {
        let mut starters = vec![
            "Help me plan what to build next.".into(),
            "Every morning, tell me what needs my attention.".into(),
        ];
        if !project.is_empty() {
            starters.push(folder_starter(project));
            return self.starters("bot-starter", starters, cx);
        }
        let retry = self.bot_ui.retry_folder;
        let label = if retry {
            "Choose a folder again".into()
        } else {
            folder_starter("a folder")
        };
        let folder = self
            .starter("bot-starter", starters.len(), label, cx)
            .when(retry, |d| {
                d.debug_selector(|| "retry-starter-folder".into())
            })
            .on_click(cx.listener(|this, event: &vorkui::ClickEvent, window, cx| {
                // A double click must not open the folder picker twice.
                if this.can_fill_starter(cx) && !crate::controls::repeated(event) {
                    // The folder save may finish after the user moves elsewhere.
                    window.focus(&this.input.focus_handle(cx), cx);
                    cx.emit(StartInFolder);
                }
            }));
        self.starters("bot-starter", starters, cx).child(folder)
    }

    pub(super) fn render_bot(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let command = self.settings.plan.then_some(input::Command::Plan);
        self.input
            .update(cx, |input, cx| input.selected_command(command, cx));
        let target = self.attachment_drop_target("bot-chat", cx);
        let bot = self.settings.bot.as_ref().unwrap();
        // The fixed Bot header owns identity; the empty state only offers help.
        let body = if !self.summary.has_messages {
            let project = bot
                .projects
                .first()
                .map(|p| {
                    std::path::Path::new(p)
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                })
                .unwrap_or_default();
            let line = match (bot.main_bot, bot.projects.len()) {
                (true, 0) => {
                    "What would you like to do? To work on files, add a folder in Settings → Filesystem.".to_owned()
                }
                (true, 1) => format!(
                    "What should we build in {project}? I’ll bring in help when we need it."
                ),
                (true, count) => format!(
                    "I can work across {count} folders. I’ll start in {project} and bring in help as needed."
                ),
                (false, 0) => {
                    "Ask me anything, or share a folder in Settings → Filesystem.".to_owned()
                }
                (false, 1) => format!("I can work in {project}. What would you like to do?"),
                (false, count) => format!(
                    "I can work across {count} folders. I’ll start in {project} unless you choose another."
                ),
            };
            // A first message is the hardest; offer three that show what a
            // Bot is for. A click fills the composer, so it can be edited.
            let starters: Vec<String> = if project.is_empty() {
                vec![
                    "What can you help me with?".into(),
                    "Set up a morning digest habit".into(),
                ]
            } else {
                vec![
                    format!("What changed in {project} today?"),
                    "What are my tasks doing?".into(),
                    "Plan my next task".into(),
                ]
            };
            let greeting = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px_6()
                .py_12()
                .child(
                    div()
                        .mt_3()
                        .w_full()
                        .max_w(px(384.))
                        .line_clamp(3)
                        .text_center()
                        .text_size(px(13.))
                        .line_height(px(21.))
                        .text_color(content(0.5))
                        .child(line),
                )
                .child(
                    if bot.main_bot {
                        self.chief_starters(&project, cx)
                    } else {
                        self.starters("bot-starter", starters, cx)
                    }
                    .mt_5(),
                );
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .relative()
                .child(greeting)
                .children(self.find_bar(cx))
                .into_any_element()
        } else {
            self.searchable_transcript(cx)
        };
        target
            .size_full()
            .min_w_0()
            .flex()
            .flex_col()
            .when_some(self.menu.as_ref(), |d, menu| {
                d.child(
                    menu_popover(&menu.menu, Anchor::Slot(self.anchor(menu.kind).clone()), cx)
                        .side(Side::Top),
                )
            })
            .child({
                use crate::bot_header::Identity;
                let identity = if !self.bot_ui.show_header || self.finding() {
                    Identity::Hidden
                } else if self.summary.has_messages {
                    Identity::Chat
                } else {
                    Identity::Welcome
                };
                crate::bot_header::chat_surface(
                    body,
                    &bot.name,
                    self.bot_ui.look.unwrap(),
                    self.bot_status(),
                    identity,
                    self.bot_ui.header_action.clone(),
                )
            })
            .child(
                composer_column(cx)
                    .when(
                        self.needs_approval() || self.bot_ui.requests.is_some(),
                        request_scroll,
                    )
                    .children(self.usage_notice(true, cx))
                    .children(self.failure_notice(cx))
                    .children(self.auth_notice(cx))
                    .children(self.handoff_notice(cx))
                    .children(self.bot_ui.requests.clone())
                    .child(self.inline_provider_requests(window, cx))
                    .children(self.todo_card(cx))
                    .child(self.composer_box(window, cx))
                    .child(self.composer_tools(cx)),
            )
            .into_any_element()
    }
}
