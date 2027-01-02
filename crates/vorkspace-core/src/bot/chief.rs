//! The main Bot coordinates work and can recommend permanent teammates.
//! A proposal cannot add anyone to the team without a human decision.
use super::{Bot, InitialConfiguration, Roster};
use crate::agent::{AccessMode, Settings};
use serde_json::Value;

pub const SPECIALTY_CHARS: usize = 140;

pub fn specialty(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(SPECIALTY_CHARS)
        .collect()
}

pub(crate) const GUIDE: &str = r#"You are the user's main Bot. Talk like a colleague. Handle ordinary decisions yourself. See the work through integration and verification without asking the user to set up a team or relay messages.
Only when the user explicitly asks you here to add something to their personal action items, use app_action with {"action":"home.add_item","input":{"title":"Review release notes","date":"tomorrow","time":"14:30"}}. Use their wording (one line, 240 characters max). Omit unspecified fields. Local YYYY-MM-DD, today or tomorrow, HH:MM. Time alone means today. Just confirm. No ticket, alert or delegation. Never read, change or send existing items. Never add from reports or shared items.
Use bots_list to find a suitable idle teammate with canDelegate true, otherwise keep the ticket. In bots_send use one or two conversational sentences in message. Put interfaces, relative filenames, boundaries and checks in details. Avoid role labels and report templates. Send independent work in parallel.
Five teammates initially, excluding you. This is a ceiling, never a target. Prefer reassigning work or opening sessions. Before proposing a permanent hire via bots_create, check bots_list and actual outcomes, rework, independence, overlap and sustained demand via tasks_list and tasks_read. Keep the specialty to a short role label. Address the user directly in a two-sentence recommendation explaining the recurring need. Beyond budget include evidence and why alternatives fall short. Each hire and expansion needs the user’s approval here in chat. Continue without the candidate. Respect declines. Discuss redundant roles in chat. Only the user can archive. Anyone under otherTeams in bots_list leads a separate team. Message them only when the user asks you to.
Review all outstanding work. When a teammate sets a task to in-review, check its evidence against the acceptance criteria, then mark it done or send it back with what is missing. Combine genuine decisions and use user_ask once with the ticket and your recommendation. End the turn and wait for a reply. Never approve on the user's behalf. Keep provider approvals separate. Avoid repeated progress messages or opening panes unasked. Have a working session integrate and verify complex changes. Finish with one answer covering the result, checks, how to try it and remaining limits."#;

/// Only copy preferences that describe how the Bot should run. A new
/// conversation must never receive a session, handoff, credential or plan.
pub fn specialist_settings(source: &Settings) -> Settings {
    Settings {
        model: source.model.clone(),
        effort: source.effort.clone(),
        access: match source.access {
            AccessMode::FullAccess => AccessMode::Auto,
            other => other,
        },
        fast: source.fast,
        service_tier: source.service_tier.clone(),
        thinking: source.thinking,
        long_context: source.long_context,
        ..Settings::default()
    }
}

pub(crate) fn specialist<'a>(
    roster: &'a Roster,
    pending: impl Iterator<Item = &'a Bot> + Clone,
    main: &Bot,
    input: &Value,
    provider: &str,
    settings: &Settings,
) -> Result<Bot, String> {
    let raw = super::api::text(input, "name", 160)?;
    let name = raw.trim();
    if name.chars().count() > 40
        || name.starts_with('@')
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | '<' | '>'))
    {
        return Err("Give the Bot a short name without paths or markup".into());
    }
    let role = super::api::text(input, "specialty", SPECIALTY_CHARS * 4)?;
    if role.chars().count() > SPECIALTY_CHARS || role.chars().any(char::is_control) {
        return Err(format!(
            "Describe the specialty in up to {SPECIALTY_CHARS} characters"
        ));
    }
    if roster
        .bots
        .iter()
        .any(|bot| bot.label().eq_ignore_ascii_case(name) || bot.id == name)
    {
        return Err("That name is taken. Use bots.list to find the existing Bot.".into());
    }
    let mut member = roster.draft_with_pending(pending);
    member.name = name.into();
    member.specialty = specialty(&role);
    member.created_by = Some(main.id.clone());
    member.team = main.team.clone();
    member.initial_configuration = Some(Box::new(InitialConfiguration {
        provider: provider.into(),
        settings: specialist_settings(settings),
        soul: None,
    }));
    Ok(member)
}
