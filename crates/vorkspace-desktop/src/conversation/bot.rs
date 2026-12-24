use super::*;
use crate::avatar::BotLookConfig;
use std::path::PathBuf;
use vorkspace_core::bot::Bot;
use vorkui::App;
#[cfg(test)]
#[path = "bot_tests.rs"]
mod tests;
#[derive(Default)]
pub(super) struct ChatState {
    look: Option<BotLookConfig>,
    pub(super) show_header: bool,
    pub(super) header_action: Option<crate::bot_header::Activate>,
    pub(super) peer_delivery: Option<PeerDelivery>,
    pub(super) card_versions: std::collections::HashMap<String, u64>,
    /// ModelPicker with `hideSettings`: the model list opens on its own.
    pub(super) models: Option<(Entity<ModelList>, Vec<Subscription>)>,
    pub(super) effort_anchor: AnchorSlot,
    pub(super) context_anchor: AnchorSlot,
}
pub(super) struct PeerDelivery {
    pub(super) live_id: Option<String>,
    pub(super) receipt: async_channel::Sender<Result<(), String>>,
}

fn card_at(
    rows: &[vorkspace_core::transcript::Row],
    hint: usize,
    id: &str,
) -> Option<(usize, serde_json::Value)> {
    let parse = |row: &vorkspace_core::transcript::Row| {
        (row.role == "bot-card")
            .then(|| serde_json::from_str::<serde_json::Value>(&row.text).ok())
            .flatten()
            .filter(|card| card["id"].as_str() == Some(id))
    };
    if let Some(card) = rows.get(hint).and_then(parse) {
        return Some((hint, card));
    }
    rows.iter()
        .enumerate()
        .find_map(|(index, row)| parse(row).map(|card| (index, card)))
}

impl Conversation {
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
        div()
            .child(self.approval_shelf(window, cx))
            .when_some(
                self.questions.front().filter(|_| self.can_answer()),
                |d, (card, _)| d.child(card.clone()),
            )
            .into_any_element()
    }
    pub(crate) fn configure_bot(&mut self, bot: &Bot, root: PathBuf, cx: &mut Context<Self>) {
        let launch = bot.launch_context(root, std::env::current_exe().unwrap_or_default());
        self.input
            .update(cx, |input, cx| input.bot_composer(&launch.name, cx));
        // A Bot renders the plain field. Drop the unused completion observer
        // so an @ or / in Bot text cannot walk folders or launch a CLI probe.
        self.completion = None;
        let look = BotLookConfig::from_bot(bot);
        self.transcript.update(cx, |t, _| {
            t.file_source = Some(crate::file_link::Source::bot(bot, self.summary.cwd.clone()));
            t.bot_mode_with_look(look, &launch.name)
        });
        self.bot_ui.look = Some(look);
        self.settings.bot = Some(launch);
        cx.notify();
    }
    pub(crate) fn bot_history_loading(&self) -> bool {
        self.history_loading()
    }

    pub(crate) fn bot_effective_access(&self) -> AccessMode {
        self.turn_access.unwrap_or(if self.settings.plan {
            AccessMode::ReadOnly
        } else {
            self.settings.access
        })
    }

    pub(crate) fn peer_configuration_status(&self) -> Option<Result<(), String>> {
        if self.turn_in_flight() || self.loaded {
            Some(Ok(()))
        } else if !self.history_loading() {
            Some(Err(self.status.clone()))
        } else {
            None
        }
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
            Some(expected) => input
                .filter(|(id, _)| id == expected)
                .map(|(_, result)| result.clone()),
            _ => None,
        };
        if let Some(result) = result
            && let Some(delivery) = self.bot_ui.peer_delivery.take()
        {
            let _ = delivery.receipt.try_send(result);
        }
    }

    pub(crate) fn operator_allows(&self, action: &str) -> bool {
        self.loaded
            && self.responding()
            && self.turn_access.is_some_and(|running| {
                let access = self.settings.access;
                vorkspace_core::bot::api::is_read_only(action)
                    || (access != AccessMode::ReadOnly && running.permits(access))
            })
    }
    pub(crate) fn bot_settled(&self) -> bool {
        !self.turn_in_flight()
    }
    /// Model selection belongs to the conversation, while Settings also holds
    /// the last loaded model. Derived execution lanes need the live selection.
    pub(crate) fn bot_execution_settings(&self) -> Settings {
        let mut settings = self.settings.clone();
        settings.model = self.model.clone();
        settings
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
            self.status = "Finish your current message before choosing a reply.".into();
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
    pub(crate) fn bot_patch_card(
        &mut self,
        index: usize,
        id: &str,
        generation: u64,
        expected: serde_json::Value,
        value: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.submission_generation != generation {
            return Ok(());
        }
        if !self.history_ready() || self.is_stopping() {
            return Err("Conversation history is loading; retry the update when ready".into());
        }
        // The running turn owns the saved rows; the store would skip this
        // refresh anyway. The next scheduler tick after it settles applies it.
        if self.turn_in_flight() {
            return Ok(());
        }
        if value == expected && !self.bot_ui.card_versions.contains_key(id) {
            return Ok(());
        }
        // Row offsets are merely hints. Card IDs and the captured value own
        // refresh identity when a newer edit arrives.
        let current = card_at(self.transcript.read(cx).source_rows(), index, id);
        if current.as_ref().map(|(_, card)| card) != Some(&expected)
            || value["id"].as_str() != Some(id)
        {
            return Ok(());
        }
        let session = self.summary.id;
        let Some(saved) = crate::card_saves::writer(cx)?.admit(
            self.store.clone(),
            session,
            expected.clone(),
            value,
        )?
        else {
            return Ok(());
        };
        let version = saved.version;
        self.bot_ui.card_versions.insert(id.to_owned(), version);
        let id = id.to_owned();
        // Only the weak UI observer is detached. The application owns the save
        // worker and drains accepted writes at quit, independently of this view.
        cx.spawn(async move |this, cx| {
            let Ok(result) = saved.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.bot_ui.card_versions.get(&id) != Some(&version) {
                    return;
                }
                this.bot_ui.card_versions.remove(&id);
                // Generation fences fetched metadata before admission. Once
                // committed, the row belongs to the session across new turns;
                // version and expected-value checks still protect newer cards.
                if this.summary.id != session {
                    return;
                }
                match result {
                    Ok(Some(row)) if this.history_ready() => {
                        if let Some((index, _)) =
                            card_at(this.transcript.read(cx).source_rows(), index, &id)
                                .filter(|(_, current)| *current == expected)
                        {
                            this.transcript
                                .update(cx, |t, cx| t.patch(index, vec![row], cx));
                            cx.notify();
                        }
                    }
                    Err(_) => {
                        // Refreshes are repeatable. Leave the old durable/UI
                        // value and release admission so the next tick can retry.
                        // Never log payloads or provider error strings.
                        eprintln!("Bot card refresh could not be saved");
                    }
                    _ => {}
                }
            });
        })
        .detach();
        Ok(())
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
        self.model.clone()
    }
    pub(crate) fn bot_model_label(&self) -> SharedString {
        self.model_label()
    }
    pub(crate) fn bot_stop(&mut self, cx: &mut Context<Self>) {
        self.stop_if_busy(cx);
    }
    pub(crate) fn bot_history_writable(&self, cx: &App) -> bool {
        self.history_ready()
            && !self.turn_in_flight()
            && turn_driver::available(&self.store, self.summary.id, cx)
    }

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
        let input = self.input.read(cx);
        input.content.is_empty() && !input.is_composing()
    }

    /// First messages for an empty conversation: a click fills the composer
    /// for editing rather than sending.
    pub(super) fn starters(
        &self,
        id: &'static str,
        starters: Vec<String>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        let can_fill = self.can_fill_starter(cx);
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.can_fill_starter(cx) {
                            return;
                        }
                        this.input
                            .update(cx, |input, cx| input.set_text(fill.clone(), cx));
                        window.focus(&this.input.focus_handle(cx), cx);
                        cx.notify();
                    }))
            }))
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
            let line = match bot.projects.len() {
                0 => "Add a folder in my Bot settings, or just ask me something.".to_owned(),
                1 => format!("I can work in {project}. What would you like to do?"),
                count => format!(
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
                    "Summarize the sessions still running".into(),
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
                .child(self.starters("bot-starter", starters, cx).mt_5());
            div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .items_center()
                .justify_center()
                .child(greeting)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .child(
                    self.transcript
                        .clone()
                        .cached(vorkui::StyleRefinement::default().size_full()),
                )
                .into_any_element()
        };
        target
            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                if this.paste_attachments(cx) {
                    cx.stop_propagation();
                }
            }))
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
            .children(self.model_list_popover(cx))
            .child({
                // Conversation owns the transcript/composer boundary. Keep the
                // floating identity inside that viewport, including when a
                // draft or attention control makes the composer grow.
                crate::bot_header::chat_surface(
                    body,
                    &bot.name,
                    self.bot_ui.look.unwrap(),
                    self.bot_status(),
                    self.bot_ui.show_header,
                    self.bot_ui.header_action.clone(),
                )
            })
            .child(
                composer_column()
                    .when_some(
                        self.questions.front().filter(|_| self.can_answer()),
                        |d, (card, _)| d.child(card.clone()),
                    )
                    .children(self.usage_notice(true, cx))
                    .children(self.auth_notice(cx))
                    .children(self.handoff_notice(cx))
                    .child(self.approval_shelf(window, cx))
                    .child(self.composer_box(window, cx))
                    .child(self.composer_tools(cx)),
            )
            .into_any_element()
    }

    /// Whether the model list and a composer menu are open.
    #[cfg(test)]
    pub(crate) fn bot_menus_open(&self) -> (bool, bool) {
        (self.bot_ui.models.is_some(), self.menu.is_some())
    }
    /// `ModelPicker` with `hideSettings`: its trigger opens the model list.
    pub(super) fn toggle_bot_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bot_ui.models.is_some() {
            self.close_bot_models(window, cx);
            return;
        }
        self.menu = None;
        let provider = Kind::from_id(&self.summary.provider);
        let list = cx.new_entity(|cx| ModelList::new_for(provider, self.model.clone(), cx));
        let events = vec![cx.subscribe_in(
            &list,
            window,
            |this, list, picked: &ModelPicked, window, cx| match this.apply_model_pick(picked, cx) {
                Ok(()) => this.close_bot_models(window, cx),
                Err(error) => list.update(cx, |list, cx| list.reject_pick(error, cx)),
            },
        )];
        window.focus(&list.read(cx).search_focus(cx), cx);
        self.bot_ui.models = Some((list, events));
        cx.notify();
    }
    pub(super) fn model_list_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (list, _) = self.bot_ui.models.as_ref()?;
        let this = cx.entity().downgrade();
        Some(
            popover("composer-models", Anchor::Slot(self.model_anchor.clone()))
                .side(Side::Top)
                .align(Align::End)
                .width(310.)
                .height(442.)
                .on_dismiss(move |window, cx| {
                    let _ = this.update(cx, |this, cx| this.close_bot_models(window, cx));
                })
                .child(list.clone())
                .into_any_element(),
        )
    }
    fn close_bot_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bot_ui.models = None;
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
    pub(super) fn bot_effort_menu(&self) -> (&'static str, Vec<MenuItem>, f32, MenuStyle) {
        let Some(model) = self.model_info() else {
            return ("Model setting", Vec::new(), 210., MenuStyle::Explorer);
        };
        let mut items = Vec::new();
        let group = |items: &mut Vec<MenuItem>, label: &str, rows: Vec<MenuAction>| {
            if !items.is_empty() {
                items.push(MenuItem::Separator);
            }
            items.push(MenuItem::Header(label.to_owned().into()));
            items.extend(rows.into_iter().map(MenuItem::from));
        };
        if !model.efforts.is_empty() {
            group(
                &mut items,
                bot_settings::effort_label(Kind::from_id(&self.summary.provider)),
                bot_settings::effort_choices(model, &self.settings),
            );
        }
        if model.fast {
            group(
                &mut items,
                "Fast",
                vec![
                    MenuAction::new("fast:on", "On").checked(self.settings.fast),
                    MenuAction::new("fast:off", "Off").checked(!self.settings.fast),
                ],
            );
        }
        if !model.tiers.is_empty() {
            group(
                &mut items,
                "Service tier",
                bot_settings::tier_choices(model, &self.settings),
            );
        }
        if items
            .iter()
            .filter(|i| matches!(i, MenuItem::Header(_)))
            .count()
            == 1
        {
            items.retain(|i| !matches!(i, MenuItem::Header(_)));
        }
        ("Effort", items, 210., MenuStyle::Explorer)
    }
    pub(super) fn model_controls(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut pills: Vec<AnyElement> = Vec::new();
        if let Some(model) = self.model_info() {
            let grouped = !model.efforts.is_empty() || !model.tiers.is_empty();
            if grouped {
                let open = self.menu_is(ComposerMenu::Effort);
                let (glyph, label, value) = if model.efforts.is_empty() {
                    (
                        "zap",
                        "Service tier",
                        bot_settings::tier_label(model, &self.settings).to_owned(),
                    )
                } else {
                    (
                        "gauge",
                        bot_settings::effort_label(Kind::from_id(&self.summary.provider)),
                        self.effort_label().to_string(),
                    )
                };
                pills.push(
                    quiet_control("model-effort", open)
                        .debug_selector(|| "model-effort".into())
                        .max_w(px(112.))
                        .aria_label(format!("{label}: {value}"))
                        .aria_expanded(open)
                        .child(self.bot_ui.effort_anchor.probe())
                        .child(icon(glyph, 14.).text_color(content(if open { 1. } else { 0.55 })))
                        .child(div().min_w_0().truncate().child(value))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_menu(ComposerMenu::Effort, window, cx)
                        }))
                        .into_any_element(),
                );
            }
            if model.fast && !grouped {
                let on = self.settings.fast;
                pills.push(
                    quiet_control("model-fast", false)
                        .aria_label(format!("Fast mode: {}", if on { "On" } else { "Off" }))
                        .child(div().when(!on, |d| d.opacity(0.5)).child("Fast"))
                        .on_click(cx.listener(|this, _, _, cx| this.menu_choice("fast", cx)))
                        .into_any_element(),
                );
            }
            if model.thinking {
                let on = self.settings.thinking.unwrap_or(false);
                pills.push(
                    quiet_control("model-thinking", false)
                        .aria_label(format!("Thinking: {}", if on { "On" } else { "Off" }))
                        .child(div().when(!on, |d| d.opacity(0.5)).child("Thinking"))
                        .on_click(cx.listener(|this, _, _, cx| this.menu_choice("thinking", cx)))
                        .into_any_element(),
                );
            }
            if model.long_context {
                let open = self.menu_is(ComposerMenu::ContextSize);
                let value = bot_settings::context_label(&self.settings);
                pills.push(
                    quiet_control("model-context", open)
                        .aria_label(format!("Context: {value}"))
                        .aria_expanded(open)
                        .child(self.bot_ui.context_anchor.probe())
                        .child(value)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_menu(ComposerMenu::ContextSize, window, cx)
                        }))
                        .into_any_element(),
                );
            }
        }
        pills
    }
}
