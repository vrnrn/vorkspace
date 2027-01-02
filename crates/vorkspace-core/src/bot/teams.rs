//! Teams beside the first. The first team is the workspace's own: its folders
//! are `Roster::filesystem` and its lead is the selected main Bot. A Bot with
//! no team belongs to it, so one team needs no record at all.
use super::{Bot, Roster};
use serde::{Deserialize, Serialize};

pub const NAME_CHARS: usize = 40;
const FIRST_NAME: &str = "Team 1";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkTeam {
    pub id: String,
    pub name: String,
    /// Talks to the user for this team. Every other rule about a main Bot
    /// applies to it within the team.
    pub lead: String,
    /// The only folders its Bots and their sessions are given.
    pub folders: Vec<String>,
    #[serde(default, skip_serializing_if = "TeamDefaults::is_empty")]
    pub defaults: TeamDefaults,
}

/// What a team sets for itself. Anything absent follows the app’s settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TeamDefaults {
    /// Its share of the overall limit on working sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_limit: Option<usize>,
    /// What Bots the user adds to it start with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl TeamDefaults {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self
            .session_limit
            .is_some_and(|limit| !(1..=64).contains(&limit))
        {
            return Err("Choose between 1 and 64 working sessions.".into());
        }
        Ok(())
    }
}

/// A team's name as the user typed it, or why it can't be used.
pub fn team_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("Give the team a name.".into());
    }
    if name.chars().count() > NAME_CHARS || name.chars().any(char::is_control) {
        return Err(format!(
            "Use up to {NAME_CHARS} characters for the team’s name."
        ));
    }
    Ok(name.into())
}

impl Roster {
    /// `None` is the first team.
    pub fn team(&self, id: &str) -> Option<&WorkTeam> {
        self.teams.iter().find(|team| team.id == id)
    }
    /// The team a Bot works in. A Bot whose team was removed falls back to
    /// the first one, which is also the only one most workspaces have.
    pub fn team_of(&self, bot: &Bot) -> Option<&WorkTeam> {
        self.team(bot.team.as_deref()?)
    }
    pub fn team_id(&self, bot: &str) -> Option<&str> {
        Some(self.team_of(self.get(bot)?)?.id.as_str())
    }
    pub fn same_team(&self, a: &str, b: &str) -> bool {
        self.get(a).is_some() && self.get(b).is_some() && self.team_id(a) == self.team_id(b)
    }
    pub fn members<'a>(&'a self, team: Option<&'a str>) -> impl Iterator<Item = &'a Bot> + 'a {
        self.bots
            .iter()
            .filter(move |bot| self.team_of(bot).map(|t| t.id.as_str()) == team)
    }
    pub fn team_label(&self, team: Option<&str>) -> &str {
        match team.and_then(|id| self.team(id)) {
            Some(team) => &team.name,
            None if self.team_name.is_empty() => FIRST_NAME,
            None => &self.team_name,
        }
    }
    pub fn folders(&self, team: Option<&str>) -> &[String] {
        team.and_then(|id| self.team(id))
            .map_or(&self.filesystem, |team| &team.folders)
    }
    pub fn defaults(&self, team: Option<&str>) -> &TeamDefaults {
        team.and_then(|id| self.team(id))
            .map_or(&self.team_defaults, |team| &team.defaults)
    }
    /// Every folder any team has, in the order the teams list them.
    pub fn all_folders(&self) -> Vec<String> {
        let mut all = self.filesystem.clone();
        for folder in self.teams.iter().flat_map(|team| &team.folders) {
            if !all.contains(folder) {
                all.push(folder.clone());
            }
        }
        all
    }
    /// A team's lead. `main` is the workspace's selected main Bot.
    pub fn lead<'a>(&'a self, team: Option<&str>, main: Option<&'a str>) -> Option<&'a str> {
        match team.and_then(|id| self.team(id)) {
            Some(team) => Some(&team.lead),
            None => main,
        }
    }
    /// The lead of the team this Bot works in, which can be the Bot itself.
    pub fn lead_of<'a>(&'a self, bot: &str, main: Option<&'a str>) -> Option<&'a str> {
        self.lead(self.team_id(bot), main)
    }
    pub fn leads(&self, bot: &str, main: Option<&str>) -> bool {
        self.lead_of(bot, main) == Some(bot)
    }
    /// The team whose folder this path is in, for a session no Bot owns. The
    /// closest folder wins, then the first team to list it.
    pub fn team_for_path(&self, path: &std::path::Path) -> Option<Option<&str>> {
        let first = self.filesystem.iter().map(|folder| (None, folder));
        let rest = self
            .teams
            .iter()
            .flat_map(|team| team.folders.iter().map(|f| (Some(team.id.as_str()), f)));
        let mut best: Option<(usize, Option<&str>)> = None;
        for (team, folder) in first.chain(rest) {
            if path.starts_with(folder) && best.is_none_or(|(length, _)| folder.len() > length) {
                best = Some((folder.len(), team));
            }
        }
        best.map(|(_, team)| team)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bot_follows_its_team_and_the_first_team_needs_no_record() {
        let mut roster = Roster {
            filesystem: vec!["/code".into()],
            ..Roster::default()
        };
        let add = |roster: &mut Roster, name: &str, team: Option<&str>| {
            let mut bot = roster.draft();
            bot.name = name.into();
            bot.team = team.map(str::to_owned);
            roster.create(bot).unwrap().id.clone()
        };
        let chief = add(&mut roster, "Chief", None);
        let rowan = add(&mut roster, "Rowan", None);
        roster.teams.push(WorkTeam {
            id: "video".into(),
            name: "Video".into(),
            folders: vec!["/film".into(), "/code/trailer".into()],
            ..WorkTeam::default()
        });
        let mika = add(&mut roster, "Mika", Some("video"));
        roster.teams[0].lead = mika.clone();
        let main = Some(chief.as_str());

        assert!(roster.leads(&chief, main) && roster.leads(&mika, main));
        assert!(!roster.leads(&rowan, main));
        assert_eq!(roster.lead_of(&rowan, main), main);
        assert!(roster.same_team(&chief, &rowan) && !roster.same_team(&chief, &mika));
        assert_eq!(
            roster.get(&mika).unwrap().projects,
            ["/film", "/code/trailer"]
        );
        assert_eq!(roster.get(&rowan).unwrap().projects, ["/code"]);
        assert_eq!(roster.all_folders(), ["/code", "/film", "/code/trailer"]);
        assert_eq!(roster.members(Some("video")).count(), 1);
        let team = |path: &str| roster.team_for_path(std::path::Path::new(path));
        assert_eq!(team("/code/src"), Some(None));
        assert_eq!(team("/code/trailer/cut"), Some(Some("video")));
        assert_eq!(team("/taxes"), None);

        // Losing a team record never strands a Bot or widens its folders.
        roster.teams.clear();
        roster.sync_filesystem();
        assert_eq!(roster.get(&mika).unwrap().projects, ["/code"]);
        assert!(!roster.leads(&mika, main));
    }
}
