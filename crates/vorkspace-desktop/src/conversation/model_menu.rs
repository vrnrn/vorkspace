//! Model and effort choices, and the composer's menus that offer them.
use super::*;

pub(super) fn next_settings_revision(current: u64) -> u64 {
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    wall.max(current.saturating_add(1))
}

impl Conversation {
    pub(super) fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let kind = Kind::from_id(&self.summary.provider);
        self.catalog_epoch += 1;
        let epoch = self.catalog_epoch;

        let work = cx
            .background_executor()
            .spawn(async move { catalog::models(kind) });
        cx.spawn(async move |this, cx| {
            if let Ok(models) = work.await {
                let _ = this.update(cx, |this, cx| {
                    if Kind::from_id(&this.summary.provider) == kind
                        && this.catalog_epoch == epoch
                        && !Arc::ptr_eq(&this.catalog, &models)
                    {
                        this.catalog = models;
                        cx.emit(SessionChanged::Configuration);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    pub(super) fn selected_model(&self) -> Option<&str> {
        self.settings
            .model
            .as_deref()
            .or(self.initial_model.as_deref())
    }

    pub(super) fn settings_with_model(&self) -> Settings {
        let mut settings = self.settings.clone();
        if settings.model.is_none() {
            settings.model.clone_from(&self.initial_model);
        }
        settings
    }

    pub(super) fn model_info(&self) -> Option<&Model> {
        match self.selected_model().or(self.resolved_model.as_deref()) {
            Some(id) => self.catalog.iter().find(|m| m.id == id),
            None => self
                .catalog
                .iter()
                .find(|m| m.default)
                .or_else(|| self.catalog.first()),
        }
    }
    /// A new tab shows the model and access it was created with from its
    /// first frame instead of flipping when the stored settings load.
    pub(crate) fn seed_new_settings(&mut self, settings: Settings, cx: &mut Context<Self>) {
        if self.loaded || self.settings.revision != 0 {
            return;
        }
        if settings.model.is_some() {
            self.initial_model = None;
        } else if let Some(model) = self.settings.model.take() {
            self.initial_model = Some(model);
        }
        self.settings = settings;
        cx.notify();
    }
    pub(super) fn outgoing_provider(&self) -> vorkspace_core::agent::ProviderSwitch {
        vorkspace_core::agent::ProviderSwitch {
            from: self.summary.provider.clone(),
            cwd: self.summary.cwd.clone(),
            model: self.selected_model().map(str::to_owned),
            long_context: self.settings.long_context,
            effort: self.settings.effort.clone(),
            fast: self.settings.fast,
            service_tier: self.settings.service_tier.clone(),
            thinking: self.settings.thinking,
            provider_id: self.summary.provider_id.clone(),
        }
    }

    pub(super) fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.persist_settings(false, cx);
    }

    pub(super) fn dismiss_handoff(&mut self, cx: &mut Context<Self>) {
        self.persist_settings(true, cx);
        self.settings.pending_provider_switch = None;
        self.settings.handoff = None;
        cx.notify();
    }

    fn persist_settings(&mut self, dismiss_handoff: bool, cx: &mut Context<Self>) {
        self.settings.revision = next_settings_revision(self.settings.revision);
        let settings = self.settings_with_model();
        let store = self.store.clone();
        let id = self.summary.id;
        let provider = self.summary.provider.clone();
        let revision = settings.revision;
        // Dismissing a handoff advances the revision without saving other fields.
        // Let the preceding settings snapshot commit first.
        let previous = if dismiss_handoff {
            self.settings_write.take()
        } else {
            None
        };
        let (written, pending) = async_channel::bounded(1);
        self.settings_write = Some(pending);
        let work = cx.background_executor().spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.recv().await;
            }
            let result = locked(&store).and_then(|s| {
                if dismiss_handoff {
                    s.dismiss_local_provider_handoff(id, &provider, &settings)
                } else {
                    s.configure_agent(id, &provider, &settings)
                }
            });
            let _ = written.try_send(result.clone());
            result
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if revision != this.settings.revision {
                    return;
                }
                match result {
                    Ok(()) => this.settings_write = None,
                    Err(error) => {
                        this.status = format!("Could not save settings: {error}");
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn menu_choice(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(choice) = id.strip_prefix("recent-model:") {
            if let Ok((provider, model)) = serde_json::from_str::<(String, Option<String>)>(choice)
                && let Some(kind) = Kind::parse(&provider)
            {
                let picked = ModelPicked(kind, model);
                if let Err(error) = self.apply_model_pick(&picked, cx) {
                    self.status = error;
                    cx.notify();
                }
            }
            return;
        }
        if std::env::var_os("VORKSPACE_NATIVE_TRACE").is_some() {
            eprintln!("native settings session={} action={id}", self.summary.id);
        }
        if let Some(mode) = id.strip_prefix("access:") {
            self.settings.access =
                AccessMode::from_id(mode).for_provider(Kind::from_id(&self.summary.provider));
            remember_access(self.settings.access, cx);
        } else if id == "plan" {
            self.toggle_plan(cx);
            return;
        } else if !bot_settings::apply_model_option(&mut self.settings, id) {
            return;
        } else if id.starts_with("effort:") {
            let provider = self.summary.provider.clone();
            crate::preference_writes::remember(cx, |prefs| {
                if let Some(effort) = &self.settings.effort {
                    prefs.provider_efforts.insert(provider, effort.clone());
                } else {
                    prefs.provider_efforts.remove(&provider);
                }
            });
        }
        self.save_settings(cx);
        cx.notify();
    }
    pub(super) fn effort_label(&self) -> SharedString {
        effort_name(
            bot_settings::selected_effort(self.model_info(), &self.settings).unwrap_or("default"),
        )
        .into()
    }
    /// Combined ModelPicker trigger; beside mode renders these as separate pills.
    pub(super) fn trigger_effort_label(&self) -> Option<SharedString> {
        if let Some(model) = self.model_info() {
            return (!model.efforts.is_empty()).then(|| self.effort_label());
        }
        // Keep the saved effort visible while the live catalog is loading.
        self.settings.effort.as_ref().map(|_| self.effort_label())
    }
    /// The pill's label, which drops the catalog names' "Claude " prefix.
    pub(super) fn model_label(&self) -> SharedString {
        let name = self
            .model_info()
            .map(|m| model_display_name(Kind::from_id(&self.summary.provider), &m.id, &m.name))
            .unwrap_or_else(|| {
                model_name(
                    Kind::from_id(&self.summary.provider),
                    self.selected_model().or(self.resolved_model.as_deref()),
                )
            });
        if Kind::from_id(&self.summary.provider) == Kind::Claude {
            name.strip_prefix("Claude ")
                .map_or(name.clone(), |short| short.to_owned().into())
        } else {
            name
        }
    }
    /// A different provider is armed for the next submission. The running
    /// provider retains its controls and immutable turn identity.
    pub(crate) fn apply_model_pick(
        &mut self,
        picked: &ModelPicked,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // Until the runner accepts this handoff, the old thread is still restorable.
        if self.turn_in_flight()
            && self.settings.pending_provider_switch.is_some()
            && !self.turn.ready()
        {
            return Err("Wait until the agent is ready to change providers.".into());
        }
        let provider = picked.0.id();
        let changes_provider = self.summary.provider != provider;
        if !changes_provider && self.selected_model() == picked.1.as_deref() {
            remember_model(picked.0, picked.1.clone(), cx);
            return Ok(());
        }
        if changes_provider && !self.loaded && self.summary.has_messages {
            self.load(cx);
            return Err("Opening the conversation. Choose a provider when it’s ready.".into());
        }
        let mut next = self.settings.clone();
        super::bot_settings::select_model(&mut next, picked, cx);
        next.usage_limit = None;
        if changes_provider {
            let id = self.summary.id;
            let saved = {
                if next.pending_provider_switch.is_none()
                    && (self.responding()
                        || self.summary.provider_id.is_some()
                        || self.summary.has_messages)
                {
                    next.pending_provider_switch = Some(self.outgoing_provider());
                }
                next.handoff = None;
                next.revision = next_settings_revision(next.revision);
                self.store
                    .try_lock()
                    .map_err(|error| match error {
                        std::sync::TryLockError::WouldBlock => {
                            "The chat is saving. Choose the provider again in a moment.".to_owned()
                        }
                        std::sync::TryLockError::Poisoned(_) => {
                            "Native session store unavailable".to_owned()
                        }
                    })
                    .and_then(|store| {
                        store.select_local_provider(id, &self.summary.provider, picked.0, next)
                    })
            };
            let (settings, binding) = saved?;
            next = settings;
            self.summary.provider_id = binding;
            // Usage belongs to the previous provider. The switch already
            // cleared the database, so do not write the old count back.
            self.context = None;
            self.settings_write = None;
            if self.summary.title
                == format!(
                    "New {} session",
                    Kind::from_id(&self.summary.provider).label()
                )
            {
                self.summary.title = format!("New {} session", picked.0.label());
            }
            self.summary.provider = provider.into();
            self.sign_in = None;
            if let Some(completion) = &self.completion {
                completion.update(cx, |completion, cx| completion.set_provider(provider, cx));
            }
            self.catalog = Default::default();
        }
        self.settings = next;
        self.initial_model = None;
        self.resolved_model = None;
        if let Some(context) = &mut self.context {
            context.window = None;
            let context = *context;
            let store = self.store.clone();
            let source = vorkspace_core::store::ProviderSource::new(&self.summary, &self.settings);
            cx.background_executor()
                .spawn(async move {
                    let _ = locked(&store)
                        .and_then(|store| store.save_context_usage_if_owner(&source, &context));
                })
                .detach();
        }
        if !self.turn_in_flight() && self.turn.state != TurnState::Unconfirmed {
            self.status = "Ready".into();
            self.composer_draft.refusal = None;
        }
        self.refresh_catalog(cx);
        if !changes_provider {
            self.save_settings(cx);
        }
        remember_model(picked.0, picked.1.clone(), cx);
        cx.emit(SessionChanged::Configuration);
        Ok(())
    }
    pub(super) fn menu_is(&self, kind: ComposerMenu) -> bool {
        self.menu.as_ref().is_some_and(|open| open.kind == kind)
    }
    pub(super) fn anchor(&self, kind: ComposerMenu) -> &AnchorSlot {
        match kind {
            ComposerMenu::Add => &self.add_anchor,
            ComposerMenu::Model | ComposerMenu::Recent => &self.model_anchor,
            ComposerMenu::Access => &self.access_anchor,
            ComposerMenu::CompactSettings => &self.compact_anchor,
            ComposerMenu::Effort => &self.bot_ui.effort_anchor,
            ComposerMenu::ContextSize => &self.bot_ui.context_anchor,
        }
    }
    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }
    pub(super) fn toggle_menu(
        &mut self,
        kind: ComposerMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind == ComposerMenu::Model
            && cx
                .try_global::<vorkspace_ui::preferences::Preferences>()
                .is_some_and(|p| p.model_controls == "beside")
        {
            self.toggle_bot_models(window, cx);
            return;
        }
        self.bot_ui.models = None;
        if self.menu.as_ref().is_some_and(|open| open.kind == kind) {
            self.close_menu(window, cx);
            return;
        }
        // Another menu gives way at once rather than overlapping this one.
        self.menu = None;
        if let Some(completion) = &self.completion {
            completion.update(cx, |completion, cx| completion.dismiss(cx));
        }
        let mut events = Vec::new();
        let (label, items, width, style) = self.menu_items(kind, &mut events, window, cx);
        // The recent models open on the current one.
        let current = (kind == ComposerMenu::Recent)
            .then(|| {
                items.iter().find_map(|item| match item {
                    MenuItem::Action(action) if action.checked => Some(action.id.clone()),
                    _ => None,
                })
            })
            .flatten();
        let menu = cx.new_entity(|cx| {
            let menu = Menu::new(label, items, window, cx)
                .width(width)
                .style(style);
            match current {
                Some(id) => menu.select_value(&id),
                None => menu,
            }
        });
        if kind == ComposerMenu::Model {
            menu.update(cx, |menu, cx| menu.open_lone_flyout(window, cx));
        }
        events.push(cx.subscribe_in(
            &menu,
            window,
            move |this, menu, event: &MenuEvent, window, cx| {
                if let MenuEvent::Picked(id, _) = event {
                    let toggle = menu.read(cx).toggle_state(id);
                    if id.as_str() == "upload" {
                        this.choose_attachments(cx);
                    } else {
                        this.menu_choice(id, cx);
                    }
                    if let Some(on) = toggle {
                        menu.update(cx, |menu, cx| menu.set_toggle(id, !on, cx));
                        cx.notify();
                        return;
                    }
                }
                this.menu = None;
                if kind == ComposerMenu::CompactSettings {
                    window.focus(&this.input.focus_handle(cx), cx);
                }
                cx.notify();
            },
        ));
        self.menu = Some(OpenMenu {
            kind,
            menu,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn menu_items(
        &self,
        kind: ComposerMenu,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (&'static str, Vec<MenuItem>, f32, MenuStyle) {
        let provider = Kind::from_id(&self.summary.provider);
        match kind {
            ComposerMenu::CompactSettings => self.compact_settings_items(events, window, cx),
            // The composer's plus menu with mode and attachment actions.
            ComposerMenu::Add => {
                let mut items = vec![MenuItem::Header("Add to message".into())];
                items.push(
                    MenuAction::new("upload", "Upload file")
                        .icon("file-add")
                        .description("Attach files or images")
                        .into(),
                );
                if self.settings.bot.is_none() {
                    items.push(
                        MenuAction::new("plan", "Plan mode")
                            .icon("ai-idea")
                            .icon_color(tint(YELLOW_300, 0.8))
                            .description("Review a plan before building")
                            .checked(self.settings.plan)
                            .into(),
                    );
                }
                ("Add to message", items, 250., MenuStyle::Composer)
            }
            // ModelPicker: a "Model" row whose flyout lists the models.
            ComposerMenu::Model => {
                let list = cx.new_entity(|cx| {
                    ModelList::new_for(provider, self.selected_model().map(str::to_owned), cx)
                });
                events.push(cx.subscribe_in(
                    &list,
                    window,
                    |this, list, picked: &ModelPicked, window, cx| {
                        match this.apply_model_pick(picked, cx) {
                            Ok(()) => this.close_menu(window, cx),
                            Err(error) => list.update(cx, |list, cx| list.reject_pick(error, cx)),
                        }
                    },
                ));
                let focus = list.read(cx).search_focus(cx);
                let mut items = if cx
                    .try_global::<vorkspace_ui::preferences::Preferences>()
                    .is_none_or(|p| p.model_controls != "beside")
                {
                    self.bot_model_options()
                } else {
                    Vec::new()
                };
                items.push(
                    MenuAction::new("model", "Model")
                        .value_image(provider.id())
                        .value(self.model_info().map_or_else(
                            || model_name(provider, self.selected_model()),
                            |model| model_display_name(provider, &model.id, &model.name),
                        ))
                        .flyout(Flyout {
                            view: list.into(),
                            width: 310.,
                            padding: 0.,
                            height: Some(442.),
                            max_height: None,
                            focus: Some(focus),
                            surface: None,
                        })
                        .into(),
                );
                ("Model and settings", items, 250., MenuStyle::Settings)
            }
            ComposerMenu::Recent => (
                "Recently used models",
                self.recent_model_items(cx),
                250.,
                MenuStyle::Recent,
            ),
            ComposerMenu::Access => {
                let items = self.bot_access_options();
                ("Access", items, 288., MenuStyle::Access)
            }
            ComposerMenu::Effort => self.bot_effort_menu(),
            ComposerMenu::ContextSize => (
                "Context",
                bot_settings::context_choices(&self.settings)
                    .into_iter()
                    .map(MenuItem::from)
                    .collect(),
                210.,
                MenuStyle::Explorer,
            ),
        }
    }
    fn compact_settings_items(
        &self,
        events: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (&'static str, Vec<MenuItem>, f32, MenuStyle) {
        let bot = self.settings.bot.is_some();
        let mut items = vec![MenuItem::Header(
            if bot {
                "Bot settings"
            } else {
                "Session settings"
            }
            .into(),
        )];
        let (_, model, _, _) = self.menu_items(ComposerMenu::Model, events, window, cx);
        // Combined mode already contains model options; beside mode must expose them here too.
        if cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .is_some_and(|p| p.model_controls == "beside")
        {
            items.extend(self.bot_model_options());
        }
        items.extend(model);
        if !bot {
            let actions = self
                .bot_access_options()
                .into_iter()
                .filter_map(|item| match item {
                    MenuItem::Action(action) => Some(*action),
                    _ => None,
                })
                .collect();
            items.push(
                MenuAction::new("compact:access", "Access")
                    .value(self.settings.access.label())
                    .submenu(actions)
                    .into(),
            );
        }
        if !bot
            && self.status != "Ready"
            && !self.responding()
            && !self.history_loading()
            && self.settings.usage_limit.is_none()
        {
            items.push(MenuItem::Note(self.status.clone().into()));
        }
        ("Session settings", items, 280., MenuStyle::Settings)
    }
    /// The composer's "+" menu, for captures.
    #[cfg(test)]
    pub(crate) fn toggle_add_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_menu(ComposerMenu::Add, window, cx);
    }
    /// The model trigger: the composer's model menu.
    #[cfg(test)]
    pub(crate) fn toggle_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.bot.is_some() {
            self.toggle_bot_models(window, cx);
            return;
        }
        self.toggle_menu(ComposerMenu::Model, window, cx);
    }
    /// `App: Switch Model` (Cmd+.): toggles the recent models, as ModelPicker's
    /// hotkey does.
    pub(crate) fn toggle_recent_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bot_ui.models = None;
        self.toggle_menu(ComposerMenu::Recent, window, cx);
    }
    /// Right-clicking the model trigger opens the recent models over any menu.
    pub(super) fn open_recent_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menu_is(ComposerMenu::Recent) {
            self.toggle_recent_models(window, cx);
        }
    }
    /// recentMenuModels: up to six remembered choices, with the current model
    /// added when it is not among them.
    pub(super) fn recent_model_items(&self, cx: &vorkui::App) -> Vec<MenuItem> {
        let provider = Kind::from_id(&self.summary.provider);
        let current = (provider, self.selected_model().map(str::to_owned));
        let hidden = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .map(|p| p.hidden_providers.clone())
            .unwrap_or_default();
        let mut choices: Vec<(Kind, Option<String>)> = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .into_iter()
            .flat_map(|p| &p.recent_models)
            .filter_map(|choice| {
                let kind = Kind::parse(&choice.provider)?;
                choice.model.as_ref()?;
                let selected = (kind, choice.model.clone()) == current;
                let model_hidden = cx
                    .try_global::<vorkspace_ui::preferences::Preferences>()
                    .is_some_and(|p| p.model_hidden(kind.id(), choice.model.as_deref().unwrap()));
                ((kind == provider || !hidden.iter().any(|id| id == kind.id()))
                    && (selected || !model_hidden))
                    .then(|| (kind, choice.model.clone()))
            })
            .collect();
        choices.dedup();
        if !choices.iter().take(6).any(|choice| choice == &current) {
            choices.truncate(5);
            choices.push(current.clone());
        }
        choices.truncate(6);
        choices
            .into_iter()
            .map(|(kind, model)| {
                let selected = (kind, model.clone()) == current;
                let name = if selected {
                    self.model_label()
                } else {
                    let name = cached_model_name(kind, model.as_deref());
                    match name.strip_prefix("Claude ") {
                        Some(short) if kind == Kind::Claude => short.to_owned().into(),
                        _ => name,
                    }
                };
                let id = serde_json::to_string(&(kind.id(), &model)).unwrap_or_default();
                MenuAction::new(format!("recent-model:{id}"), name)
                    .image(kind.id())
                    .description(kind.label())
                    .checked(selected)
                    .into()
            })
            .collect()
    }
}
