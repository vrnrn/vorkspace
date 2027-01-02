//! Hiring proposals are non-blocking. Only a human action in the desktop
//! can accept one. The decision, headcount and new identity commit together.
use crate::{
    agent::Settings,
    bot::{bridge::Call, chief, Bot, RequestOrigin, Roster},
    store::Store,
};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const BUDGET_KEY: &str = "team-budget";
const DEFAULT_BUDGET: usize = 5;

/// `None` is the first team.
fn budget_key(team: Option<&str>) -> String {
    team.map_or(BUDGET_KEY.into(), |id| format!("{BUDGET_KEY}/{id}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeamSize {
    pub headcount: usize,
    pub budget: usize,
}
impl TeamSize {
    pub fn expanding(self) -> bool {
        self.headcount >= self.budget
    }
}

/// The exact terms shown to the person approving the hire. Another window
/// filling the last seat must never turn an ordinary hire into an expansion.
pub enum HireDecision {
    Hire(TeamSize),
    Decline,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HireProposal {
    pub id: String,
    pub candidate: Bot,
    pub source: RequestOrigin,
    pub reason: String,
    pub evidence: Option<String>,
    pub created_at: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct TeamChange {
    pub name: String,
    pub action: String,
    pub at: u64,
}

#[derive(Clone, Debug)]
pub struct ArchivedBot {
    pub id: String,
    pub name: String,
    pub at: u64,
    /// The team it left, which may be gone since.
    pub team: Option<String>,
}

#[derive(Debug)]
pub struct Team {
    /// Seats beside the lead: the first team's, then any other team's that
    /// has grown past the default.
    pub budget: usize,
    pub budgets: std::collections::HashMap<String, usize>,
    pub proposals: Vec<HireProposal>,
    pub archived: Vec<ArchivedBot>,
    /// Summaries only. Old decisions, their evidence, and past roster
    /// snapshots stay on disk when opening the app or listing teammates.
    pub history: Vec<TeamChange>,
}

impl Default for Team {
    fn default() -> Self {
        Self {
            budget: DEFAULT_BUDGET,
            budgets: Default::default(),
            proposals: Vec::new(),
            archived: Vec::new(),
            history: Vec::new(),
        }
    }
}

impl Team {
    /// The team this lead runs. Without a lead, the first team.
    pub fn size(&self, roster: &Roster, lead: Option<&str>) -> TeamSize {
        let team = lead.and_then(|lead| roster.team_id(lead));
        TeamSize {
            headcount: roster
                .members(team)
                .filter(|b| Some(b.id.as_str()) != lead)
                .count(),
            budget: match team {
                None => self.budget,
                Some(id) => self.budgets.get(id).copied().unwrap_or(DEFAULT_BUDGET),
            },
        }
    }
}

fn plain_text(value: &Value, field: &str) -> Result<String, String> {
    value[field]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains('\0') && s.chars().count() <= 1200)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {field} in up to 1200 characters"))
}

impl Store {
    pub(in crate::store) fn team_lead(&self) -> Result<Option<String>, String> {
        self.conn.query_row(
            "SELECT (SELECT json_extract(value,'$.main_bot') FROM settings WHERE key='workspace')",
            [], |row| row.get(0),
        ).map_err(|e| e.to_string())
    }

    /// A role change and the retirement of its outstanding recommendations
    /// must commit together, even if another window changes straight back.
    /// Tell the desktop when its cached team needs to be refreshed.
    pub fn save_ui_state_with_hires(&self, state: &str) -> Result<bool, String> {
        let tx = self
            .conn
            .is_autocommit()
            .then(|| self.write_transaction())
            .transpose()?;
        self.save_setting("workspace", state)?;
        let expired = self.expire_hires(None)?;
        if let Some(tx) = tx {
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(expired)
    }

    /// On a settings save, match only proposals from another lead. On a
    /// conversation reset or archive, match only that exact prior session.
    /// The indexed range is empty in the common case, so a layout write
    /// need not decode the layout, roster, history, or archived Bots.
    pub(in crate::store) fn expire_hires(&self, retired_chat: Option<i64>) -> Result<bool, String> {
        let mut query = self.conn.prepare(
            "SELECT key, value FROM settings WHERE key >= 'team-hire/' AND key < 'team-hire0'
              AND CASE WHEN ?1 IS NOT NULL THEN json_extract(value,'$.source.session')=?1
                       ELSE json_extract(value,'$.candidate.createdBy') IS NOT
                            (SELECT json_extract(value,'$.main_bot') FROM settings WHERE key='workspace')
                         AND NOT EXISTS(
                            SELECT 1 FROM settings roster, json_each(roster.value,'$.teams') team
                            WHERE roster.key='bot-roster'
                              AND json_extract(team.value,'$.lead')=json_extract(settings.value,'$.candidate.createdBy'))
                  END"
        ).map_err(|e| e.to_string())?;
        let stale = query
            .query_map([retired_chat], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?;
        for (key, raw) in &stale {
            let proposal: HireProposal = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            self.team_change(&proposal.candidate, "expired", Some(&proposal))?;
            self.conn
                .execute("DELETE FROM settings WHERE key=?1", [key])
                .map_err(|e| e.to_string())?;
        }
        Ok(!stale.is_empty())
    }

    fn team_budget(&self, team: Option<&str>) -> Result<usize, String> {
        self.setting(&budget_key(team))?
            .map(|value| {
                value
                    .parse::<usize>()
                    .map_err(|_| "Cannot read the team budget".to_string())
            })
            .transpose()
            .map(|n| n.unwrap_or(DEFAULT_BUDGET))
    }

    /// Budgets of teams beside the first that have been raised.
    fn team_budgets(&self) -> Result<std::collections::HashMap<String, usize>, String> {
        let mut query = self
            .conn
            .prepare(
                "SELECT substr(key, length('team-budget/') + 1), CAST(value AS INTEGER)
                 FROM settings WHERE key >= 'team-budget/' AND key < 'team-budget0'",
            )
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())
    }

    fn pending_hires(&self) -> Result<Vec<HireProposal>, String> {
        let mut query = self
            .conn
            .prepare(
                "SELECT value FROM settings WHERE key >= 'team-hire/' AND key < 'team-hire0'
             ORDER BY json_extract(value,'$.createdAt'),key",
            )
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.map(|raw| {
            serde_json::from_str(&raw.map_err(|e| e.to_string())?).map_err(|e| e.to_string())
        })
        .collect()
    }

    pub fn team(&self) -> Result<Team, String> {
        let mut team = Team {
            budget: self.team_budget(None)?,
            budgets: self.team_budgets()?,
            proposals: self.pending_hires()?,
            ..Default::default()
        };
        let mut archive = self.conn.prepare(
            "SELECT json_extract(value,'$.bot.id'),json_extract(value,'$.bot.name'),json_extract(value,'$.at'),
                    json_extract(value,'$.bot.team')
             FROM settings WHERE key >= 'team-archive/' AND key < 'team-archive0'
             ORDER BY 3 DESC, key"
        ).map_err(|e| e.to_string())?;
        team.archived = archive
            .query_map([], |row| {
                Ok(ArchivedBot {
                    id: row.get(0)?,
                    team: row.get(3)?,
                    name: row.get(1)?,
                    at: row.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        let mut history = self.conn.prepare(
            "SELECT json_extract(value,'$.name'),json_extract(value,'$.action'),json_extract(value,'$.at')
             FROM settings WHERE key >= 'team-change/' AND key < 'team-change0'
             ORDER BY key DESC LIMIT 8"
        ).map_err(|e| e.to_string())?;
        team.history = history
            .query_map([], |row| {
                Ok(TeamChange {
                    name: row.get(0)?,
                    action: row.get(1)?,
                    at: row.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        Ok(team)
    }

    fn team_change(
        &self,
        bot: &Bot,
        action: &str,
        proposal: Option<&HireProposal>,
    ) -> Result<(), String> {
        let at = crate::time::now_ms();
        self.save_setting(
            &format!("team-change/{at:020}/{}", crate::bot::new_id()),
            &json!({"bot":bot.id, "name":bot.label(), "action":action, "at":at,
                "budget":self.team_budget(bot.team.as_deref())?, "proposal":proposal})
            .to_string(),
        )
    }

    pub(super) fn propose_hire(
        &self,
        roster: &Roster,
        main: &Bot,
        call: &Call,
        origin: &RequestOrigin,
        provider: &str,
        settings: &Settings,
    ) -> Result<Value, String> {
        let pending = self.pending_hires()?;
        let candidate = chief::specialist(
            roster,
            pending.iter().map(|p| &p.candidate),
            main,
            &call.input,
            provider,
            settings,
        )?;
        let reason = plain_text(&call.input, "reason")?;
        let evidence = call
            .input
            .get("evidence")
            .map(|_| plain_text(&call.input, "evidence"))
            .transpose()?;
        let declined: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM settings
             WHERE key >= 'team-change/' AND key < 'team-change0'
             AND json_extract(value,'$.action')='declined'
             AND json_extract(value,'$.proposal.source.session')=?1
             AND json_extract(value,'$.proposal.source.messageId')=?2
             AND (json_extract(value,'$.name')=?3 COLLATE NOCASE
               OR json_extract(value,'$.proposal.candidate.specialty')=?4 COLLATE NOCASE))",
                params![
                    origin.session,
                    origin.message_id,
                    candidate.name,
                    candidate.specialty
                ],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if declined {
            return Err("The user declined this hire for the current request. Continue with the existing team.".into());
        }
        if pending.iter().any(|p| {
            p.candidate.name.eq_ignore_ascii_case(&candidate.name)
                || p.candidate
                    .specialty
                    .eq_ignore_ascii_case(&candidate.specialty)
        }) {
            return Err("This chat already has a proposal for that name or specialty. Continue with the existing team.".into());
        }
        let team = roster.team_id(&main.id);
        let headcount = roster.members(team).count().saturating_sub(1);
        let budget = self.team_budget(team)?;
        let waiting = pending
            .iter()
            .filter(|p| p.candidate.created_by.as_ref() == Some(&main.id))
            .count();
        let expansion = headcount + waiting >= budget;
        if expansion && evidence.is_none() {
            return Err(format!("The team budget is {budget}. Include evidence from task history and explain why redistributing work would not be enough."));
        }
        let proposal = HireProposal {
            id: crate::bot::new_id(),
            candidate,
            source: origin.clone(),
            reason,
            evidence,
            created_at: crate::time::now_ms(),
        };
        self.save_setting(
            &format!("team-hire/{}", proposal.id),
            &serde_json::to_string(&proposal).map_err(|e| e.to_string())?,
        )?;
        Ok(
            json!({"proposalId":proposal.id, "pending":true, "headcount":headcount, "budget":budget,
            "expansion": expansion, "message":"Awaiting approval in this chat. Keep working with the current team."}),
        )
    }

    fn confirm_seat(
        &self,
        roster: &Roster,
        lead: Option<&str>,
        expected: TeamSize,
    ) -> Result<(), String> {
        let current = Team {
            budget: self.team_budget(None)?,
            budgets: self.team_budgets()?,
            ..Team::default()
        }
        .size(roster, lead);
        if current != expected {
            return Err(
                "The team size changed. Review the updated headcount and try again.".into(),
            );
        }
        if current.expanding() {
            let team = lead.and_then(|lead| roster.team_id(lead));
            self.save_setting(&budget_key(team), &(current.headcount + 1).to_string())?;
        }
        Ok(())
    }

    pub(super) fn add_teammate(&self, roster: &mut Roster, bot: Bot) -> Result<(), String> {
        if roster
            .bots
            .iter()
            .any(|b| b.label().eq_ignore_ascii_case(&bot.name) || b.id == bot.name)
        {
            return Err("A Bot with that name is already on your team.".into());
        }
        roster.create(bot)?;
        self.save_setting(
            "bot-roster",
            &serde_json::to_string(roster).map_err(|e| e.to_string())?,
        )
    }

    /// Never exposed to the Bot bridge. The candidate comes exclusively from
    /// the persisted proposal displayed in chat, never an app command payload.
    pub fn review_hire(&self, id: &str, decision: HireDecision) -> Result<Roster, String> {
        let tx = self.write_transaction()?;
        let mut roster = Roster::load(self)?;
        let key = format!("team-hire/{id}");
        let raw = self
            .setting(&key)?
            .ok_or("This proposal has already been resolved.")?;
        let proposal: HireProposal = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if proposal.id != id {
            return Err("This proposal changed. Check the latest recommendation in chat.".into());
        }
        let bot = &proposal.candidate;
        let action = match decision {
            HireDecision::Decline => "declined",
            HireDecision::Hire(size) => {
                let main = self.team_lead()?;
                let lead = bot
                    .created_by
                    .as_deref()
                    .and_then(|by| roster.lead_of(by, main.as_deref()))
                    .or(main.as_deref())
                    .ok_or("Choose a main Bot first.")?
                    .to_owned();
                if bot.created_by.as_ref() != Some(&lead)
                    || roster.get(&lead).and_then(|b| b.session_id) != Some(proposal.source.session)
                    || self.session(proposal.source.session)?.is_none()
                {
                    return Err("The proposing Bot changed. Dismiss the proposal and ask your current main Bot.".into());
                }
                if size.expanding() && proposal.evidence.is_none() {
                    return Err("The team has reached its budget. A new proposal needs a case for adding a seat.".into());
                }
                self.confirm_seat(&roster, Some(&lead), size)?;
                self.add_teammate(&mut roster, bot.clone())?;
                "hired"
            }
        };
        self.team_change(bot, action, Some(&proposal))?;
        self.conn
            .execute("DELETE FROM settings WHERE key=?1", [key])
            .map_err(|e| e.to_string())?;
        let committed = Roster::load(self)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(committed)
    }

    /// The desktop only calls this after the human confirms the named Bot.
    /// Check outstanding work again while holding the writer, including any
    /// submissions from other windows. Archiving keeps saved documents, work
    /// history and file ownership intact, unlike permanent roster deletion.
    pub fn archive_teammate(
        &self,
        id: &str,
        name: &str,
        session: Option<i64>,
    ) -> Result<Roster, String> {
        let tx = self.write_transaction()?;
        self.archive_locked(id, name, session)?;
        let committed = Roster::load(self)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(committed)
    }

    /// The caller holds the write transaction.
    pub(super) fn archive_locked(
        &self,
        id: &str,
        name: &str,
        session: Option<i64>,
    ) -> Result<(), String> {
        let roster = Roster::load(self)?;
        let bot = roster
            .get(id)
            .filter(|bot| bot.name == name && bot.session_id == session)
            .ok_or("This Bot changed while the confirmation was open. Review it and try again.")?;
        if roster.teams.iter().any(|team| team.lead == id) {
            return Err("This Bot leads its team. Remove the team instead.".into());
        }
        if bot
            .tasks
            .iter()
            .any(|t| t.queued_prompt.is_some() || t.result.as_ref().is_none_or(|r| !r.delivered))
        {
            return Err("Finish or stop the Bot’s queued and running sessions and collect their results first.".into());
        }
        if !bot.asks.is_empty()
            || roster
                .bots
                .iter()
                .any(|other| other.asks.iter().any(|a| a.from == id))
        {
            return Err("Wait for outstanding teammate replies before archiving this Bot.".into());
        }
        if let Some(chat) = session {
            if self.bot_question(chat)?.is_some() || self.local_turn_active(chat)? {
                return Err(
                    "Finish the current conversation and any pending questions first.".into(),
                );
            }
        }
        let sessions: Vec<_> = bot
            .habit_sessions
            .iter()
            .copied()
            .chain(bot.assigned_sessions())
            .collect();
        let busy: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM local_submissions
              WHERE session_id IN (SELECT value FROM json_each(?1))
              AND phase IN ('reserved','dispatching','accepted'))",
                [json!(sessions).to_string()],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if busy {
            return Err("Wait for the Bot’s active sessions and habits to finish.".into());
        }
        if let Some(chat) = session {
            self.expire_hires(Some(chat))?;
        }
        let mut next = roster.clone();
        next.bots.retain(|entry| entry.id != id);
        self.sync_work_sessions(&roster, &next)?;
        self.save_setting(
            "bot-roster",
            &serde_json::to_string(&next).map_err(|e| e.to_string())?,
        )?;
        self.save_setting(
            &format!("team-archive/{id}"),
            &json!({"bot":bot,"at":crate::time::now_ms()}).to_string(),
        )?;
        self.team_change(bot, "archived", None)
    }

    /// An explicit human restore reuses the archived identity and saved chat.
    /// Never replay peer requests or working-session reports after retirement.
    pub fn restore_teammate(&self, id: &str, at: u64, size: TeamSize) -> Result<Roster, String> {
        let tx = self.write_transaction()?;
        let key = format!("team-archive/{id}");
        let raw = self
            .setting(&key)?
            .ok_or("This archived Bot is no longer available.")?;
        let saved: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let mut bot: Bot =
            serde_json::from_value(saved["bot"].clone()).map_err(|e| e.to_string())?;
        if bot.id != id || saved["at"].as_u64() != Some(at) {
            return Err("The archive changed. Check Team history on Home and try again.".into());
        }
        let mut roster = Roster::load(self)?;
        // Its old team may be gone. It then returns to the first one.
        if roster.team_of(&bot).is_none() {
            bot.team = None;
        }
        let main = self.team_lead()?;
        let lead = roster.lead(bot.team.as_deref(), main.as_deref());
        self.confirm_seat(&roster, lead, size)?;
        bot.asks.clear();
        bot.tasks.retain_mut(|task| {
            if let Some(result) = &mut task.result {
                result.delivered = true;
                true
            } else {
                false
            }
        });
        if let Some(session) = bot.session_id {
            if self.session(session)?.is_none() {
                bot.session_id = None;
            }
        }
        self.add_teammate(&mut roster, bot.clone())?;
        self.team_change(&bot, "restored", None)?;
        self.conn
            .execute("DELETE FROM settings WHERE key=?1", params![key])
            .map_err(|e| e.to_string())?;
        let committed = Roster::load(self)?;
        tx.commit().map_err(|e| e.to_string())?;
        if let Some(owner) = committed.get(id) {
            if let Some(chat) = owner.session_id {
                if let Ok(Some(summary)) = self.session(chat) {
                    if let Err(error) = crate::bot::home::refresh_session(
                        &crate::store::bot_root(self),
                        owner,
                        &summary,
                    ) {
                        eprintln!("Could not refresh the restored Bot’s session. {error}");
                    }
                }
            }
        }
        Ok(committed)
    }
}
