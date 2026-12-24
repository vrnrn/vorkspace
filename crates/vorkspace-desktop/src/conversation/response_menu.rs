use super::*;
use crate::popover::MenuOpened;
use std::collections::{HashMap, HashSet};
use vorkspace_core::response::Target;
use vorkui::App;

type Catalogs = Vec<(Kind, Option<Result<ModelRows, String>>)>;

pub(super) struct ResponseMenu {
    pub(super) menu: Entity<Menu>,
    pub(super) anchor: AnchorSlot,
    pub(super) _events: Vec<Subscription>,
    pub(super) regions: Vec<AnchorSlot>,
    models: HashMap<Kind, Entity<Menu>>,
    requested: HashSet<Kind>,
}

impl Conversation {
    pub(super) fn open_response_menu(
        &mut self,
        turn: usize,
        token: Instant,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.make_response_menu(turn, anchor.clone(), None, window, cx);
        let hidden = cx
            .try_global::<vorkspace_ui::preferences::Preferences>()
            .map(|prefs| prefs.hidden_providers.clone())
            .unwrap_or_default();
        let work = cx.background_executor().spawn(async move {
            // Discover executables only. Starting every CLI here made one slow
            // provider delay the entire picker, including cached catalogs.
            Kind::ALL
                .into_iter()
                .filter(|provider| !hidden.iter().any(|id| id == provider.id()))
                .filter(|provider| vorkspace_core::provider::resolve(*provider).is_some())
                .map(|provider| (provider, None))
                .collect::<Catalogs>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.response_request != Some((turn, token)) {
                    return;
                }
                this.make_response_menu(turn, anchor, Some(result), window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn make_response_menu(
        &mut self,
        turn: usize,
        anchor: AnchorSlot,
        catalogs: Option<Catalogs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.response_provider(turn, cx);
        let label = "Hand this session to another agent";
        let mut items = vec![MenuItem::Note(
            "Hand this session to another agent to continue the work.".into(),
        )];
        if catalogs.is_none() {
            items.push(MenuItem::Note("Loading providers…".into()));
        }
        let mut events = Vec::new();
        let mut regions = Vec::new();
        let mut menus = HashMap::new();
        let mut requested = HashSet::new();
        for (provider, initial) in catalogs.into_iter().flatten() {
            if provider.id() == from {
                continue;
            }
            if initial.is_some() {
                requested.insert(provider);
            }
            let cached = initial.or_else(|| catalog::cached_models_for(provider).map(Ok));
            let options = cached
                .map(|result| self.response_model_items(provider, result, cx))
                .unwrap_or_else(|| vec![MenuItem::Note("Loading models…".into())]);
            let models = cx.new_entity(|cx| {
                Menu::embedded(provider.label(), options, cx)
                    .width(240.)
                    .style(MenuStyle::Settings)
            });
            regions.push(models.read(cx).submenu_region());
            let surface = models.read(cx).surface_region();
            let focus = models.focus_handle(cx);
            events.push(cx.subscribe_in(
                &models,
                window,
                move |this, _, event: &MenuEvent, window, cx| match event {
                    MenuEvent::Picked(id, _) => this.finish_response_target(turn, id, cx),
                    MenuEvent::Dismissed => {
                        this.close_response_menu(cx);
                        window.focus(&this.input.focus_handle(cx), cx);
                    }
                },
            ));
            menus.insert(provider, models.clone());
            items.push(
                MenuAction::new(provider.id(), provider.label())
                    .image(provider.id())
                    .flyout(Flyout {
                        view: models.into(),
                        width: 240.,
                        padding: 4.,
                        height: None,
                        max_height: Some(288.),
                        focus: Some(focus),
                        surface: Some(surface),
                    })
                    .into(),
            );
        }
        if items.len() == 1 {
            items.push(MenuItem::Note("No other providers are available.".into()));
        }
        let menu = cx.new_entity(|cx| {
            Menu::new(label, items, window, cx)
                .width(240.)
                .style(MenuStyle::Settings)
        });
        events.push(cx.subscribe_in(
            &menu,
            window,
            move |this, _, event: &MenuEvent, window, cx| match event {
                MenuEvent::Picked(id, _) => this.finish_response_target(turn, id, cx),
                MenuEvent::Dismissed => {
                    this.close_response_menu(cx);
                    window.focus(&this.input.focus_handle(cx), cx);
                }
            },
        ));
        events.push(cx.subscribe(&menu, move |this, _, event: &MenuOpened, cx| {
            if let Some(provider) = Kind::parse(&event.0) {
                this.load_response_models(provider, cx);
            }
        }));
        self.response_menu = Some(ResponseMenu {
            menu,
            anchor,
            _events: events,
            regions,
            models: menus,
            requested,
        });
    }

    fn load_response_models(&mut self, provider: Kind, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.response_menu else {
            return;
        };
        if !menu.requested.insert(provider) {
            return;
        }
        let Some(models) = menu.models.get(&provider).cloned() else {
            return;
        };
        // UI tests drive completion explicitly, without starting real CLIs.
        if cfg!(test) {
            return;
        }
        let request = self.response_request;
        let work = cx
            .background_executor()
            .spawn(async move { catalog::models(provider) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_response_models(request, provider, &models, result, cx);
            });
        })
        .detach();
    }

    fn finish_response_models(
        &mut self,
        request: Option<(usize, Instant)>,
        provider: Kind,
        menu: &Entity<Menu>,
        result: Result<ModelRows, String>,
        cx: &mut Context<Self>,
    ) {
        // A closed/reopened picker must not receive an older request.
        if request.is_none() || self.response_request != request {
            return;
        }
        let items = self.response_model_items(provider, result, cx);
        menu.update(cx, |menu, cx| menu.set_items(items, cx));
        cx.notify();
    }

    pub(super) fn response_provider(&self, turn: usize, cx: &App) -> String {
        let transcript = self.transcript.read(cx);
        turn.checked_sub(transcript.storage_origin().unwrap_or(0))
            .and_then(|row| transcript.turns.get(&row))
            .map(|t| t.provider.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&self.summary.provider)
            .to_owned()
    }

    fn response_model_items(
        &self,
        provider: Kind,
        result: Result<ModelRows, String>,
        cx: &App,
    ) -> Vec<MenuItem> {
        let models = match result {
            Ok(models) => models,
            Err(error) => {
                return vec![MenuItem::Note(
                    format!("Couldn't load models: {error}").into(),
                )];
            }
        };
        let mut options = Vec::new();
        for model in models.iter() {
            if cx
                .try_global::<vorkspace_ui::preferences::Preferences>()
                .is_some_and(|prefs| prefs.model_hidden(provider.id(), &model.id))
            {
                continue;
            }
            let target = |effort: Option<String>| {
                serde_json::to_string(&Target {
                    provider: provider.id().into(),
                    model: Some(model.id.clone()),
                    effort,
                    long_context: model.long_context.then_some(true),
                })
                .unwrap()
            };
            let mut option = MenuAction::new(
                target(None),
                model_display_name(provider, &model.id, &model.name),
            );
            if !model.efforts.is_empty() {
                let mut efforts = vec![MenuAction::new(target(None), "Default")];
                efforts.extend(model.efforts.iter().map(|effort| {
                    MenuAction::new(target(Some(effort.clone())), effort_name(effort))
                }));
                option = option.submenu(efforts);
            }
            options.push(option.into());
        }
        if options.is_empty() {
            options.push(MenuItem::Note("No models are available.".into()));
        }
        options
    }
}

#[cfg(test)]
mod tests;
