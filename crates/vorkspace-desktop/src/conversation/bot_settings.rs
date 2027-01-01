//! Stateless Bot configuration controls, shared by setup drafts and live chats.
use super::*;

pub(super) fn selected_effort<'a>(
    model: Option<&'a Model>,
    settings: &'a Settings,
) -> Option<&'a str> {
    settings
        .effort
        .as_deref()
        .or_else(|| model.and_then(|model| model.default_effort.as_deref()))
        .or_else(|| model.and_then(|model| model.efforts.first().map(String::as_str)))
}

pub(super) fn effort_label(provider: Kind) -> &'static str {
    if provider == Kind::Codex {
        "Reasoning"
    } else {
        "Effort"
    }
}

pub(super) fn effort_choices(model: &Model, settings: &Settings) -> Vec<MenuAction> {
    let selected = selected_effort(Some(model), settings);
    model
        .efforts
        .iter()
        .map(|effort| {
            MenuAction::new(format!("effort:{effort}"), effort_name(effort))
                .checked(selected == Some(effort.as_str()))
        })
        .collect()
}

fn selected_tier(settings: &Settings) -> Option<&str> {
    settings
        .service_tier
        .as_deref()
        .filter(|value| !value.is_empty() && *value != "default")
}

pub(super) fn tier_label<'a>(model: &'a Model, settings: &'a Settings) -> &'a str {
    let Some(tier) = selected_tier(settings) else {
        return "Standard";
    };
    model
        .tiers
        .iter()
        .find(|(id, _)| id == tier)
        .map_or(tier, |(_, name)| name.as_str())
}

pub(super) fn tier_choices(model: &Model, settings: &Settings) -> Vec<MenuAction> {
    let selected = selected_tier(settings);
    let mut items = vec![MenuAction::new("tier:", "Standard").checked(selected.is_none())];
    items.extend(model.tiers.iter().map(|(id, name)| {
        MenuAction::new(format!("tier:{id}"), name.clone()).checked(selected == Some(id.as_str()))
    }));
    items
}

pub(super) fn context_label(settings: &Settings) -> &'static str {
    if settings.long_context.unwrap_or(true) {
        "1M"
    } else {
        "200k"
    }
}

pub(super) fn context_choices(settings: &Settings) -> Vec<MenuAction> {
    let extended = settings.long_context.unwrap_or(true);
    vec![
        MenuAction::new("context:200k", "200k").checked(!extended),
        MenuAction::new("context:1m", "1M").checked(extended),
    ]
}

pub(crate) fn model_options(
    provider: Kind,
    model: Option<&Model>,
    settings: &Settings,
) -> Vec<MenuItem> {
    let Some(model) = model else {
        return vec![];
    };
    let mut items = Vec::new();
    if model.fast {
        items.push(MenuAction::new("fast", "Fast").toggle(settings.fast));
    }
    if !model.efforts.is_empty() {
        items.push(
            MenuAction::new("reasoning", effort_label(provider))
                .value(effort_name(
                    selected_effort(Some(model), settings).unwrap_or("default"),
                ))
                .submenu(effort_choices(model, settings)),
        );
    }
    if !model.tiers.is_empty() {
        items.push(
            MenuAction::new("service-tier", "Service tier")
                .value(tier_label(model, settings).to_owned())
                .submenu(tier_choices(model, settings)),
        );
    }
    if model.thinking {
        items.push(
            MenuAction::new("thinking", "Thinking").toggle(settings.thinking.unwrap_or(false)),
        );
    }
    if model.long_context {
        items.push(
            MenuAction::new("context", "Context")
                .value(context_label(settings))
                .submenu(context_choices(settings)),
        );
    }
    items.into_iter().map(MenuItem::from).collect()
}
pub(crate) fn select_model(settings: &mut Settings, picked: &ModelPicked, cx: &vorkui::App) {
    settings.model = picked.1.clone();
    settings.access = settings.access.for_provider(picked.0);
    settings.effort = preferred_effort(picked.0.id(), cx);
    settings.fast = false;
    settings.thinking = None;
    settings.service_tier = None;
    settings.long_context = None;
}

fn access_hint(provider: Kind, id: &str, hint: &'static str) -> &'static str {
    match (provider, id) {
        (Kind::Omp, "supervised") => "Ask before writes and commands.",
        (Kind::Omp, "full-access") => "Automatically approve tools, subject to omp’s own rules.",
        _ => hint,
    }
}

/// The modes a new Bot can start in: id, label and what each one does.
/// A Bot never starts with Full access.
pub(crate) fn starting_access(
    provider: Kind,
) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    ACCESS_MODES
        .iter()
        .filter(move |(id, ..)| {
            let mode = AccessMode::from_id(id);
            mode != AccessMode::FullAccess && mode.for_provider(provider) == mode
        })
        .map(move |(id, label, hint, _)| (*id, *label, access_hint(provider, id, hint)))
}

pub(crate) fn access_options(provider: Kind, access: AccessMode, busy: bool) -> Vec<MenuItem> {
    let mut items = vec![
        MenuAction::new("access:read-only", "Read-only")
            .icon("square-lock")
            .description("Inspect without changing files.")
            .checked(access == AccessMode::ReadOnly)
            .into(),
    ];
    items.extend(ACCESS_MODES.iter().filter_map(|(id, label, hint, glyph)| {
        let mode = AccessMode::from_id(id);
        if mode.for_provider(provider) != mode {
            return None;
        }
        let hint = access_hint(provider, id, hint);
        let action = MenuAction::new(format!("access:{id}"), *label)
            .icon(glyph)
            .description(hint)
            .checked(access.id() == *id);
        Some(MenuItem::from(if *id == "full-access" {
            action.icon_color(status(StatusColor::Warning, 1.))
        } else {
            action
        }))
    }));
    if busy {
        items.push(MenuItem::Note("Changes apply to the next turn.".into()));
    }
    items
}
pub(crate) fn apply_model_option(settings: &mut Settings, id: &str) -> bool {
    if let Some(effort) = id.strip_prefix("effort:") {
        settings.effort = (!effort.is_empty()).then(|| effort.to_owned());
    } else if let Some(tier) = id.strip_prefix("tier:") {
        settings.service_tier = (!tier.is_empty()).then(|| tier.to_owned());
    } else {
        match id {
            "context:1m" => settings.long_context = Some(true),
            "context:200k" => settings.long_context = Some(false),
            "fast" => settings.fast = !settings.fast,
            "fast:on" => settings.fast = true,
            "fast:off" => settings.fast = false,
            "thinking" => settings.thinking = Some(!settings.thinking.unwrap_or(false)),
            _ => return false,
        }
    }
    true
}
