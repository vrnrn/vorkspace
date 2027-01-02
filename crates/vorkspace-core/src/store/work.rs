//! One settings row per ticket, epic and log entry, alongside the request index.
//! All edits read the current row under the database writer transaction. A
//! transcript may be pruned independently of these human-readable records.
use super::{sql, text_column, Store};
use crate::{
    bot::{bridge::Call, RequestOrigin, Roster},
    time::now_ms,
    work::{Board, Entry, Epic, ExecutionLimits, Priority, Status, Ticket},
};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;

mod commands;
mod controls;
mod sessions;
#[cfg(test)]
mod tests;

const LIMITS: &str = "execution-limits";
const QUEUE_PAUSED: &str = "work-queue-paused";
const TICKET: &str = "work/ticket/";
const EPIC: &str = "work/epic/";
const LOG: &str = "work-log/";

fn decode<T: DeserializeOwned>(raw: &str) -> Result<T, String> {
    serde_json::from_str(raw).map_err(|e| format!("Cannot read saved work: {e}"))
}
/// Zero-padded so that key order is history order.
fn log_key(ticket: &str, number: u64) -> String {
    format!("{LOG}{ticket}/{number:012}")
}
fn encode(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn field(input: &Value, key: &str, max: usize, blank: bool) -> Result<String, String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| (blank || !s.is_empty()) && s.len() <= max && !s.contains('\0'))
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)"))
}
fn items(input: &Value, key: &str, max: usize) -> Result<Vec<String>, String> {
    let values = input[key]
        .as_array()
        .filter(|v| v.len() <= 64)
        .ok_or_else(|| format!("Provide up to 64 entries in {key}"))?;
    let mut out = Vec::new();
    for v in values {
        let item = v
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= max && !s.contains('\0'))
            .ok_or_else(|| format!("Invalid {key} entry"))?;
        if !out.iter().any(|v| v == item) {
            out.push(item.to_string());
        }
    }
    Ok(out)
}
fn check_revision(input: &Value, revision: u64) -> Result<(), String> {
    if input
        .get("revision")
        .is_some_and(|v| v.as_u64() != Some(revision))
    {
        return Err("This item changed. Review its latest activity before saving.".into());
    }
    Ok(())
}

impl Store {
    pub fn execution_limits(&self) -> Result<ExecutionLimits, String> {
        match self.setting(LIMITS)? {
            None => Ok(ExecutionLimits::default()),
            Some(s) => decode::<ExecutionLimits>(&s)?.validate(),
        }
    }

    pub fn set_execution_limits(&self, limits: ExecutionLimits) -> Result<(), String> {
        self.save_setting(LIMITS, &encode(&limits.validate()?)?)
    }

    /// Pausing changes admission, independently of the user's concurrency limits.
    pub fn work_queue_paused(&self) -> Result<bool, String> {
        self.setting(QUEUE_PAUSED)?
            .map_or(Ok(false), |value| decode(&value))
    }

    pub fn set_work_queue_paused(&self, paused: bool) -> Result<(), String> {
        self.save_setting(QUEUE_PAUSED, &encode(&paused)?)
    }

    fn read_work<T: DeserializeOwned>(&self, prefix: &str, id: &str) -> Result<T, String> {
        let raw = self
            .setting(&format!("{prefix}{id}"))?
            .ok_or_else(|| format!("{id} was not found"))?;
        decode(&raw)
    }

    fn next_work_id(&self, prefix: &str) -> Result<String, String> {
        let key = format!("work/number/{prefix}");
        let n = self
            .setting(&key)?
            .as_deref()
            .map(decode::<u64>)
            .transpose()?
            .unwrap_or(0)
            .checked_add(1)
            .ok_or("No more work IDs available")?;
        let id = format!("{prefix}-{n}");
        let table = if prefix == "T" { TICKET } else { EPIC };
        if self.setting(&format!("{table}{id}"))?.is_some() {
            return Err("The saved work counter is stale".into());
        }
        self.save_setting(&key, &n.to_string())?;
        Ok(id)
    }

    pub fn work_board(&self) -> Result<Board, String> {
        let mut board = Board::default();
        let mut query = sql(self.conn.prepare(
            "SELECT key, value FROM settings WHERE key GLOB 'work/ticket/*' OR key GLOB 'work/epic/*'"
        ))?;
        let mut rows = sql(query.query([]))?;
        while let Some(row) = sql(rows.next())? {
            let value = text_column(row, 1)?;
            if text_column(row, 0)?.starts_with(TICKET) {
                board.tickets.push(decode(value)?);
            } else {
                board.epics.push(decode(value)?);
            }
        }
        board
            .tickets
            .sort_by_key(|t| std::cmp::Reverse(t.updated_at));
        board.epics.sort_by_key(|e| std::cmp::Reverse(e.updated_at));
        Ok(board)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn edit_work(&self, action: &str, input: &Value) -> Result<Board, String> {
        self.edit_work_item(action, input).map(|(board, _)| board)
    }

    /// The human board is a separate entry point. A tool cannot supply an actor.
    pub fn edit_work_item(&self, action: &str, input: &Value) -> Result<(Board, String), String> {
        // Bots create epics in their own team, so only the user names one.
        let mut input = input.clone();
        let team = match action {
            "epics.create" => input.as_object_mut().and_then(|input| input.remove("team")),
            _ => None,
        };
        let team = team
            .as_ref()
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty());
        crate::bot::api::validate(action, &input)?;
        let tx = self.write_transaction()?;
        let roster = Roster::load(self)?;
        let id = if let Some(team) = team {
            roster.team(team).ok_or("This team was removed.")?;
            self.change_epic(Some(Some(team)), None, action, &input)?
        } else {
            self.change_work(&roster, None, None, action, &input)?
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok((self.work_board()?, id))
    }

    /// A ticket with its complete history.
    pub fn ticket(&self, id: &str) -> Result<Ticket, String> {
        let mut ticket = self.ticket_header(id)?;
        ticket.log = self.ticket_log(id, 0, ticket.entries)?;
        Ok(ticket)
    }

    /// Everything about a ticket except its history.
    pub(super) fn ticket_header(&self, id: &str) -> Result<Ticket, String> {
        self.read_work(TICKET, id)
    }

    /// Entries numbered `from` up to but not including `to`, oldest first.
    pub fn ticket_log(&self, id: &str, from: u64, to: u64) -> Result<Vec<Entry>, String> {
        let mut query = sql(self
            .conn
            .prepare("SELECT value FROM settings WHERE key>=?1 AND key<?2 ORDER BY key"))?;
        let mut rows = sql(query.query([log_key(id, from), log_key(id, to)]))?;
        let mut entries = Vec::new();
        while let Some(row) = sql(rows.next())? {
            entries.push(decode(text_column(row, 0)?)?);
        }
        Ok(entries)
    }

    pub(super) fn put_ticket(&self, ticket: &Ticket) -> Result<(), String> {
        let added = &ticket.log[ticket.log.len() - ticket.unsaved..];
        let first = ticket.entries - added.len() as u64;
        for (number, entry) in (first..).zip(added) {
            self.save_setting(&log_key(&ticket.id, number), &encode(entry)?)?;
        }
        self.save_setting(&format!("{TICKET}{}", ticket.id), &encode(ticket)?)
    }

    /// Check the human action against the saved owner and the exact work the
    /// person saw. Queued sessions don't necessarily change a ticket's revision.
    /// The owner will check the ticket again when its working session starts.
    pub fn check_task_start(
        &self,
        id: &str,
        revision: u64,
        owner: &str,
        session: i64,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let ticket = self.ticket_header(id)?;
        if ticket.id != id || ticket.revision != revision || ticket.owner != owner {
            return Err("This task changed. Review it before starting.".into());
        }
        if !ticket.can_start() {
            return Err("This task is no longer waiting to start.".into());
        }
        self.dependencies_ready(&ticket)?;
        let roster = Roster::load(self)?;
        let bot = roster
            .of_session(session)
            .filter(|b| b.id == owner)
            .ok_or("The owner’s chat changed. Reopen this task and try again.")?;
        if self.bot_question(session)?.is_some() {
            return Err(format!(
                "Answer {}’s open question before starting another task.",
                bot.label()
            ));
        }
        if bot.asks.iter().any(|ask| {
            ask.ticket.as_deref() == Some(id) && ask.state != crate::bot::AskState::Finished
        }) || bot.tasks.iter().any(|s| {
            s.ticket.as_deref() == Some(id) && s.result.as_ref().is_none_or(|r| !r.delivered)
        }) {
            return Err(format!(
                "{} is already handling {id}. Check their chat for progress.",
                bot.label()
            ));
        }
        tx.commit().map_err(|e| e.to_string())
    }

    /// The person's way out of a session that is still waiting to start.
    pub fn cancel_queued_session(&self, session: i64) -> Result<Roster, String> {
        let tx = self.write_transaction()?;
        let saved = self
            .cancel_queued(&Roster::load(self)?, false, |task| task.session == session)?
            .ok_or("This session has already started or ended.")?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(saved)
    }

    fn cancel_queued(
        &self,
        before: &Roster,
        delivered: bool,
        matches: impl Fn(&crate::bot::BotTask) -> bool,
    ) -> Result<Option<Roster>, String> {
        let mut next = before.clone();
        let mut changed = false;
        for task in next.bots.iter_mut().flat_map(|bot| &mut bot.tasks) {
            if task.result.is_none() && task.queued_prompt.is_some() && matches(task) {
                task.queued_prompt = None;
                task.result = Some(crate::bot::TaskResult {
                    outcome: crate::bot::TaskOutcome::Stopped,
                    finished_at: now_ms(),
                    summary: "Cancelled before it started".into(),
                    end_row: None,
                    history_revision: None,
                    batch: None,
                    delivered,
                });
                changed = true;
            }
        }
        changed
            .then(|| self.write_session_roster(before, next))
            .transpose()
    }

    fn change_epic(
        &self,
        team: Option<Option<&str>>,
        origin: Option<&RequestOrigin>,
        action: &str,
        input: &Value,
    ) -> Result<String, String> {
        let mut epic = if action == "epics.create" {
            Epic {
                id: self.next_work_id("E")?,
                title: field(input, "title", 200, false)?,
                description: String::new(),
                created_at: now_ms(),
                updated_at: 0,
                revision: 0,
                origin: origin.cloned(),
                team: team.flatten().map(str::to_owned),
            }
        } else {
            self.read_work(EPIC, &field(input, "id", 50, false)?)?
        };
        if team.is_some_and(|team| team != epic.team.as_deref()) {
            return Err("This epic belongs to another team.".into());
        }
        check_revision(input, epic.revision)?;
        if input.get("title").is_some() {
            epic.title = field(input, "title", 200, false)?;
        }
        if input.get("description").is_some() {
            epic.description = field(input, "description", 32768, true)?;
        }
        epic.updated_at = now_ms().max(epic.updated_at.saturating_add(1));
        epic.revision += 1;
        self.save_setting(&format!("{EPIC}{}", epic.id), &encode(&epic)?)?;
        Ok(epic.id)
    }

    pub(super) fn dependencies_ready(&self, ticket: &Ticket) -> Result<(), String> {
        for id in &ticket.dependencies {
            if self.ticket_header(id)?.status != Status::Done {
                return Err(format!(
                    "Finish {id} before starting or closing {}",
                    ticket.id
                ));
            }
        }
        Ok(())
    }

    fn validate_dependencies(&self, ticket: &Ticket) -> Result<(), String> {
        let mut pending = ticket.dependencies.clone();
        let mut checked = HashSet::new();
        while let Some(id) = pending.pop() {
            if id == ticket.id {
                return Err("A task cannot depend on itself, even indirectly.".into());
            }
            if checked.insert(id.clone()) {
                pending.extend(self.ticket_header(&id)?.dependencies);
            }
        }
        Ok(())
    }

    fn change_work(
        &self,
        roster: &Roster,
        actor: Option<&str>,
        origin: Option<&RequestOrigin>,
        action: &str,
        input: &Value,
    ) -> Result<String, String> {
        let chief = self.team_lead()?;
        // The user works across teams. A Bot only ever acts within its own.
        let team = actor.map(|bot| roster.team_id(bot));
        let manager = actor.is_none_or(|bot| roster.leads(bot, chief.as_deref()));
        if matches!(action, "epics.create" | "epics.update") {
            if !manager {
                return Err("Only you or your main Bot can manage epics.".into());
            }
            return self.change_epic(team, origin, action, input);
        }
        let created = action == "tasks.create";
        let actor_id = actor.unwrap_or("user");
        let mut ticket = match action {
            "tasks.create" => {
                let owner = actor.or(chief.as_deref()).unwrap_or_default().to_string();
                Ticket {
                    id: self.next_work_id("T")?,
                    team: None,
                    owner,
                    title: field(input, "title", 200, false)?,
                    description: String::new(),
                    epic: None,
                    status: Status::Todo,
                    priority: Priority::Normal,
                    criteria: vec![],
                    dependencies: vec![],
                    artifacts: vec![],
                    log: vec![],
                    entries: 0,
                    unsaved: 0,
                    sessions: vec![],
                    created_at: now_ms(),
                    updated_at: 0,
                    revision: 0,
                    origin: origin.cloned(),
                    asked_from: None,
                }
            }
            "tasks.log" | "tasks.update" => self.ticket_header(&field(input, "id", 50, false)?)?,
            _ => return Err("Unknown work action".into()),
        };
        if !created && team.is_some_and(|team| team != ticket.team.as_deref()) {
            return Err("This task belongs to another team.".into());
        }
        if action != "tasks.log" {
            check_revision(input, ticket.revision)?;
        }
        if !manager && actor != Some(ticket.owner.as_str()) {
            return Err("Only the owner or the main Bot can change this task.".into());
        }
        let mut changes = Vec::new();
        if let Some(owner) = input.get("owner") {
            let owner = owner.as_str().ok_or("Provide a Bot ID")?;
            if owner != ticket.owner && !manager {
                return Err("Ask the main Bot to reassign this task.".into());
            }
            if owner != ticket.owner && ticket.sessions.iter().any(|s| s.active()) {
                return Err("Stop or cancel this task’s sessions before handing it off.".into());
            }
            if owner != ticket.owner && !created {
                if self.has_open_ticket_question(&ticket.id)? {
                    return Err(
                        "Reply to the open question in the requesting Bot’s chat before reassigning this task.".into(),
                    );
                }
                if roster.get(&ticket.owner).is_some_and(|bot| {
                    bot.asks.iter().any(|ask| {
                        ask.ticket.as_deref() == Some(ticket.id.as_str())
                            && ask.state != crate::bot::AskState::Finished
                    })
                }) {
                    return Err("Wait for the current teammate to finish responding before reassigning this task.".into());
                }
                let before = roster
                    .get(&ticket.owner)
                    .map(|b| b.label())
                    .unwrap_or_else(|| ticket.owner.clone());
                let after = roster
                    .get(owner)
                    .ok_or("Select a current teammate.")?
                    .label();
                changes.push(format!("Reassigned from {before} to {after}"));
            }
            ticket.owner = owner.to_string();
        }
        if created || input.get("owner").is_some() {
            let bot = roster
                .get(&ticket.owner)
                .ok_or("Select a current Bot to own the task.")?;
            let owner_team = roster.team_id(&bot.id);
            if team.is_some_and(|team| team != owner_team) {
                return Err("Choose an owner on your own team.".into());
            }
            if ticket.team.as_deref() != owner_team {
                ticket.team = owner_team.map(str::to_owned);
                // An epic belongs to one team, so it stays behind.
                if input.get("epic").is_none() {
                    ticket.epic = None;
                }
            }
            if created {
                changes.push(format!("Created and assigned to {}", bot.label()));
            }
        }
        if !created && input.get("title").is_some() {
            let title = field(input, "title", 200, false)?;
            if ticket.title != title {
                ticket.title = title;
                changes.push("Updated title".into());
            }
        }
        if input.get("description").is_some() {
            let description = field(input, "description", 32768, true)?;
            if !created && ticket.description != description {
                changes.push("Updated description".into());
            }
            ticket.description = description;
        }
        if input.get("epic").is_some() {
            let id = field(input, "epic", 50, true)?;
            let epic = if id.is_empty() {
                None
            } else {
                if self.read_work::<Epic>(EPIC, &id)?.team != ticket.team {
                    return Err("Choose an epic from the same team.".into());
                }
                Some(id)
            };
            if !created && ticket.epic != epic {
                changes.push(
                    epic.as_ref()
                        .map(|id| format!("Moved to {id}"))
                        .unwrap_or("Removed from epic".into()),
                );
            }
            ticket.epic = epic;
        }
        if input.get("criteria").is_some() {
            let criteria = items(input, "criteria", 2048)?;
            if !created && ticket.criteria != criteria {
                changes.push("Updated acceptance criteria".into());
            }
            ticket.criteria = criteria;
        }
        if input.get("dependencies").is_some() {
            let dependencies = items(input, "dependencies", 50)?;
            if ticket.dependencies != dependencies {
                ticket.dependencies = dependencies;
                self.validate_dependencies(&ticket)?;
                if let Some(team) = team {
                    for id in &ticket.dependencies {
                        if self.ticket_header(id)?.team.as_deref() != team {
                            return Err("Depend on tasks from your own team.".into());
                        }
                    }
                }
                if !created {
                    changes.push("Updated dependencies".into());
                }
            }
        }
        if let Some(p) = input.get("priority") {
            let priority: Priority = serde_json::from_value(p.clone())
                .map_err(|_| "Choose low, normal, high or urgent")?;
            if !created && ticket.priority != priority {
                changes.push(format!("Priority set to {}", priority.label()));
            }
            ticket.priority = priority;
        }
        if let Some(status) = input.get("status") {
            let next: Status =
                serde_json::from_value(status.clone()).map_err(|_| "Invalid task status")?;
            if next.closed() && ticket.sessions.iter().any(|s| s.state == "Running") {
                return Err("Finish or stop all sessions before closing this task.".into());
            }
            if next == Status::Done && next != ticket.status && !manager {
                return Err(
                    "Only the user or the main Bot marks a task done. Set it to in-review and report what you checked."
                        .into(),
                );
            }
            if next == Status::NeedsInput && next != ticket.status {
                return Err(
                    "Only an open question marks a task as needing input. The main Bot asks it with user_ask. Use blocked instead."
                        .into(),
                );
            }
            if next != ticket.status {
                if ticket.status == Status::NeedsInput
                    && self.has_open_ticket_question(&ticket.id)?
                {
                    return Err(
                        "Reply to the open question in the requesting Bot’s chat before changing this task’s status."
                            .into(),
                    );
                }
                changes.push(format!("{} → {}", ticket.status.label(), next.label()));
                ticket.status = next;
            }
        }
        if (input.get("status").is_some() || input.get("dependencies").is_some())
            && matches!(
                ticket.status,
                Status::Done | Status::InProgress | Status::InReview
            )
        {
            self.dependencies_ready(&ticket)?;
        }
        if !changes.is_empty() {
            ticket.revision += 1;
        }
        if let Some(artifact) = input.get("artifact") {
            let value = field(input, "artifact", 1024, false)?;
            if !ticket.artifacts.contains(&value) {
                changes.push(format!(
                    "Attached {}",
                    artifact.as_str().unwrap_or_default()
                ));
                ticket.artifacts.push(value);
            }
        }
        if action == "tasks.log" || input.get("note").is_some() {
            changes.push(field(input, "note", 8192, false)?);
        }
        if changes.is_empty() {
            if action == "tasks.update"
                && input
                    .as_object()
                    .is_some_and(|obj| obj.keys().any(|k| !matches!(k.as_str(), "revision" | "id")))
            {
                return Ok(ticket.id);
            }
            return Err("Include a change or a work note.".into());
        }
        ticket.append(actor_id, changes.join(" · "), None);
        self.put_ticket(&ticket)?;
        if ticket.status.closed() && ticket.sessions.iter().any(|s| s.active()) {
            // Closing the task withdraws work that never started. A Bot that
            // closed its own task knows. Otherwise it is told once.
            let known = actor == Some(ticket.owner.as_str());
            self.cancel_queued(roster, known, |task| {
                task.ticket.as_deref() == Some(ticket.id.as_str())
            })?;
        }
        Ok(ticket.id)
    }
}
