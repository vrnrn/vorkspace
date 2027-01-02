//! Adding, renaming and removing teams. Only the person at the app does this,
//! so none of it is exposed to the Bot bridge.
use crate::{
    agent::Settings,
    bot::{teams::team_name, Bot, InitialConfiguration, Roster, TeamDefaults, WorkTeam},
    store::Store,
};

/// What Team settings saves. Folders are given as changes, so a stale window
/// never restores one removed elsewhere.
#[derive(Default)]
pub struct TeamEdit {
    pub name: String,
    pub defaults: TeamDefaults,
    pub add: Vec<std::path::PathBuf>,
    pub remove: Vec<String>,
}

/// What the New team window collects.
pub struct NewTeam {
    pub name: String,
    pub lead: Bot,
    pub folders: Vec<std::path::PathBuf>,
    pub provider: String,
    pub settings: Settings,
}

impl Store {
    /// The team, its folders and its lead appear together or not at all.
    pub fn create_team(&self, team: NewTeam) -> Result<(Roster, String), String> {
        let name = team_name(&team.name)?;
        let folders = crate::store::bot_state::filesystem::canonical_folders(team.folders)?;
        let tx = self.write_transaction()?;
        let mut roster = Roster::load(self)?;
        check_name(&roster, None, &name)?;
        let id = crate::bot::new_id();
        let mut lead = team.lead;
        lead.team = Some(id.clone());
        lead.created_by = None;
        if lead.specialty.trim().is_empty() {
            lead.specialty = format!("Leads {name}");
        }
        lead.initial_configuration = Some(Box::new(InitialConfiguration {
            provider: team.provider,
            settings: team.settings,
            soul: None,
        }));
        roster.teams.push(WorkTeam {
            id: id.clone(),
            name,
            lead: lead.id.clone(),
            folders,
            defaults: TeamDefaults::default(),
        });
        self.add_teammate(&mut roster, lead)?;
        let committed = Roster::load(self)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((committed, id))
    }

    /// `None` is the first team, which only needs a name once there are others.
    pub fn edit_team(&self, team: Option<&str>, change: TeamEdit) -> Result<Roster, String> {
        let name = team_name(&change.name)?;
        change.defaults.validate()?;
        self.edit_team_with(team, change.add, change.remove, |roster| {
            check_name(roster, team, &name)?;
            match team {
                None => {
                    roster.team_name = name;
                    roster.team_defaults = change.defaults;
                }
                Some(id) => {
                    let team = roster.teams.iter_mut().find(|team| team.id == id);
                    let team = team.ok_or("This team was removed.")?;
                    team.name = name;
                    team.defaults = change.defaults;
                }
            }
            Ok(())
        })
    }

    /// Archives the lead with its team. Its chat, memory and finished work
    /// stay, and Team history can restore it into the first team.
    pub fn remove_team(&self, id: &str) -> Result<Roster, String> {
        let tx = self.write_transaction()?;
        let mut roster = Roster::load(self)?;
        let team = roster.team(id).ok_or("This team was removed.")?.clone();
        if roster.members(Some(id)).any(|bot| bot.id != team.lead) {
            return Err("Archive this team’s other Bots first.".into());
        }
        if self
            .work_board()?
            .tickets
            .iter()
            .any(|t| t.team.as_deref() == Some(id) && !t.status.closed())
        {
            return Err("Finish, cancel or reassign this team’s open tasks first.".into());
        }
        roster.teams.retain(|team| team.id != id);
        self.save_roster(&roster)?;
        if let Some(lead) = roster.get(&team.lead) {
            let (lead, name, session) = (lead.id.clone(), lead.name.clone(), lead.session_id);
            self.archive_locked(&lead, &name, session)?;
        }
        self.conn
            .execute(
                "DELETE FROM settings WHERE key=?1",
                [format!("team-budget/{id}")],
            )
            .map_err(|e| e.to_string())?;
        let committed = Roster::load(self)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(committed)
    }

    fn save_roster(&self, roster: &Roster) -> Result<(), String> {
        self.save_setting(
            "bot-roster",
            &serde_json::to_string(roster).map_err(|e| e.to_string())?,
        )
    }
}

fn check_name(roster: &Roster, team: Option<&str>, name: &str) -> Result<(), String> {
    let others = std::iter::once(None)
        .chain(roster.teams.iter().map(|team| Some(team.id.as_str())))
        .filter(|other| *other != team);
    for other in others {
        if roster.team_label(other).eq_ignore_ascii_case(name) {
            return Err("Another team already has that name.".into());
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "teams_tests.rs"]
mod tests;
