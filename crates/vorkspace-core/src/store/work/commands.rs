use super::*;

impl Store {
    /// Commit a Bot edit and its existing app-command receipt together. Work
    /// tools only run from the Bot's own conversation, never a delegated shell.
    pub fn run_work_command(&self, owner: &str, call: &Call) -> Result<Value, String> {
        let action = call.action.as_str();
        let input = &call.input;
        crate::bot::api::validate(action, input)?;
        let read = crate::bot::api::is_read_only(action);
        let tx = if read {
            self.conn
                .unchecked_transaction()
                .map_err(|e| e.to_string())?
        } else {
            self.write_transaction()?
        };
        let roster = Roster::load(self)?;
        let bot = roster
            .of_session(call.session)
            .filter(|bot| bot.id == owner)
            .ok_or("Only the Bot's own conversation can change or inspect tickets.")?;
        let result = match action {
            "tasks.read" => {
                let ticket = self.ticket_header(&field(input, "id", 50, false)?)?;
                if ticket.team.as_deref() != roster.team_id(owner) {
                    return Err("This task belongs to another team.".into());
                }
                let limit = input["logLimit"].as_u64().unwrap_or(50).min(100);
                let offset = input["logOffset"].as_u64().unwrap_or(0);
                let total = ticket.entries;
                let end = total.saturating_sub(offset);
                let mut log = self.ticket_log(&ticket.id, end.saturating_sub(limit), end)?;
                // Keep the usual Bot reading budget. The task page and
                // clipboard have the owner's full report, including its tail.
                for entry in &mut log {
                    if entry.long_report() {
                        entry.text =
                            crate::response::limit(&entry.text, Entry::REPORT_PREVIEW_CHARS);
                    }
                }
                let mut page = json!(ticket);
                page["log"] = json!(log);
                page["logTotal"] = total.into();
                page["logOffset"] = offset.into();
                page
            }
            "tasks.list" | "epics.list" => self.list_work(call, roster.team_id(owner))?,
            _ => {
                let (_, settings) = self
                    .agent_configuration(call.session)?
                    .ok_or("The Bot is unavailable")?;
                if settings.plan || settings.access == crate::agent::AccessMode::ReadOnly {
                    return Err("A read-only conversation cannot edit work.".into());
                }
                self.check_work_request(
                    bot,
                    call.request_origin.as_ref(),
                    call.peer_request.as_deref(),
                )?;
                let id = self.change_work(
                    &roster,
                    Some(owner),
                    call.request_origin.as_ref(),
                    action,
                    input,
                )?;
                let result = if action.starts_with("epics.") {
                    json!({"id":id})
                } else {
                    let t = self.ticket_header(&id)?;
                    json!({"id":t.id,"owner":t.owner,"title":t.title,"status":t.status,"revision":t.revision})
                };
                self.finish_app_command(
                    call.session,
                    &call.request_id,
                    action,
                    input,
                    &Ok(result.clone()),
                )?;
                result
            }
        };
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }

    /// Filter and sort a narrow set of keys in SQLite. The large activity
    /// history and unrelated work never need to be materialized in the app.
    /// The left join preserves the total even for a page past the last item.
    fn list_work(&self, call: &Call, team: Option<&str>) -> Result<Value, String> {
        let tasks = call.action == "tasks.list";
        let input = &call.input;
        let limit = input["limit"].as_u64().unwrap_or(50).min(100);
        let offset = input["offset"].as_u64().unwrap_or(0).min(i64::MAX as u64);
        let mut stmt = self
            .conn
            .prepare(
                "WITH hits AS MATERIALIZED (
               SELECT key, json_extract(value,'$.updated_at') AS stamp
               FROM settings WHERE key GLOB ?1
                 AND (?2 IS NULL OR json_extract(value,'$.owner')=?2)
                 AND (?3 IS NULL OR json_extract(value,'$.epic')=?3)
                 AND (?4 IS NULL OR json_extract(value,'$.status')=?4)
                 AND json_extract(value,'$.team') IS ?7
             ), page AS (
               SELECT key, stamp FROM hits ORDER BY stamp DESC, key LIMIT ?5 OFFSET ?6
             )
             SELECT counts.total, s.value FROM (SELECT COUNT(*) AS total FROM hits) counts
             LEFT JOIN page ON true LEFT JOIN settings s ON s.key=page.key
             ORDER BY page.stamp DESC, page.key",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query(rusqlite::params![
                if tasks {
                    "work/ticket/*"
                } else {
                    "work/epic/*"
                },
                input["owner"].as_str(),
                input["epic"].as_str(),
                input["status"].as_str(),
                limit,
                offset,
                team,
            ])
            .map_err(|e| e.to_string())?;
        let mut total: usize = 0;
        let mut items = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            total = row.get(0).map_err(|e| e.to_string())?;
            let Some(raw) = row
                .get_ref(1)
                .map_err(|e| e.to_string())?
                .as_str_or_null()
                .map_err(|e| e.to_string())?
            else {
                break;
            };
            if tasks {
                let t: TicketSummary = decode(raw)?;
                items.push(json!({"id":t.id,"owner":t.owner,"title":t.title,"status":t.status,
                    "epic":t.epic,"priority":t.priority,"revision":t.revision,"dependencies":t.dependencies,
                    "activeSessions":t.sessions.iter().filter(|s|s.active()).count(),
                    "thisRequest":call.request_origin.is_some() && call.request_origin==t.origin}));
            } else {
                let e: Epic = decode(raw)?;
                items.push(json!({"id":e.id,"title":e.title,"revision":e.revision}));
            }
        }
        Ok(if tasks {
            json!({"tasks":items,"total":total})
        } else {
            json!({"epics":items,"total":total})
        })
    }
}

// Do not allocate a second copy of the history, attached artifacts, or long
// acceptance criteria when the provider only asked for a task list.
#[derive(serde::Deserialize)]
struct TicketSummary {
    id: String,
    owner: String,
    title: String,
    status: Status,
    epic: Option<String>,
    priority: Priority,
    revision: u64,
    dependencies: Vec<String>,
    sessions: Vec<crate::work::WorkSession>,
    origin: Option<RequestOrigin>,
}
