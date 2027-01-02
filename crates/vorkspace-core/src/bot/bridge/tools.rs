//! Native app tools for Bot turns. Working sessions have no Operator credentials.
//! Reuse the existing per-turn stdio connection and the CLI's capability.
use super::*;

pub(crate) fn available(environment: &HashMap<String, String>, session: &str) -> bool {
    OPERATOR_ENV
        .iter()
        .all(|key| environment.get(*key).is_some_and(|v| !v.is_empty()))
        && environment[OPERATOR_ENV[2]] == session
}

// Both providers discover the same operations. Only listed ones pass.
fn work_action(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "bots_list" => "bots.list",
        "bots_create" => "bots.create",
        "bots_send" => "bots.send",
        "user_ask" => "user.ask",
        "tasks_create" => "tasks.create",
        "tasks_update" => "tasks.update",
        "tasks_log" => "tasks.log",
        "tasks_list" => "tasks.list",
        "tasks_read" => "tasks.read",
        "epics_create" => "epics.create",
        "epics_update" => "epics.update",
        "epics_list" => "epics.list",
        "sessions_start" => "sessions.start",
        "sessions_list" => "sessions.list",
        "sessions_read" => "sessions.read",
        "sessions_stop" => "sessions.stop",
        "sessions_send" => "sessions.send",
        _ => return None,
    })
}

// Only the public non-work actions belong here. Never infer permission from
// a prefix.
const APP_ACTIONS: &[&str] = &[
    "home.add_item",
    "models.list",
    "workspace.list",
    "workspace.open",
    "workspace.focus",
    "workspace.close",
    "workspace.move",
    "workspace.detach",
    "workspace.reorder",
    "workspace.resize",
    "folders.list",
    "folders.move",
    "artifacts.list",
    "artifacts.read",
    "artifacts.write",
    "soul.read",
    "soul.update",
    "memory.read",
    "memory.search",
    "memory.add",
    "memory.replace",
    "memory.remove",
    "habits.list",
    "habits.add",
    "habits.update",
    "habits.run",
    "habits.remove",
    "chat.card",
];

fn app_actions(read_only: bool) -> impl Iterator<Item = &'static str> {
    APP_ACTIONS
        .iter()
        .copied()
        .filter(move |name| super::super::api::is_read_only(name) == read_only)
}

fn app_tool(read_only: bool) -> Value {
    let (name, description) = if read_only {
        ("app_read", "Read Vorkspace state. Use the dotted action from the Bot manual and pass its fields in input. For no fields pass {}.")
    } else {
        ("app_action", "Change Vorkspace state. Use the dotted action from the Bot manual and pass its fields in input. Unavailable in planning and read-only turns.")
    };
    json!({
        "name": name, "description": description,
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": app_actions(read_only).collect::<Vec<_>>()},
                "input": {"type": "object", "description": "Fields for this action as a JSON object."}
            },
            "required": ["action", "input"], "additionalProperties": false
        },
        "annotations": {"readOnlyHint": read_only, "destructiveHint": !read_only, "openWorldHint": !read_only}
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AppInput {
    action: String,
    input: Value,
}

pub(crate) fn definitions() -> Vec<Value> {
    let title = json!({"type":"string","maxLength":200});
    let text = json!({"type":"string"});
    let id = json!({"type":"string","description":"Task ID, for example T-7"});
    let number = json!({"type":"integer","minimum":1});
    let list = json!({"type":"array","items":text,"maxItems":64});
    let priority = json!({"type":"string","enum":crate::work::Priority::ALL.map(|p|p.id())});
    let status = json!({"type":"string","enum":crate::work::Status::ALL.map(|s|s.id())});
    // Only user_ask marks a task as needing input.
    let settable = json!({"type":"string","enum":crate::work::Status::ALL.iter()
        .filter(|s| **s != crate::work::Status::NeedsInput).map(|s| s.id()).collect::<Vec<_>>()});
    let details = json!({"type":"string","description":"Use the exact Bot ID returned by bots_list. Omit for yourself."});
    let tools = [
        ("bots_list", "Find teammates, their specialties, availability, headcount and hiring budget.", json!({}), json!([])),
        ("bots_create", "Propose a permanent teammate for human approval. Main Bot only. Give performance evidence when requesting another seat. Keep working while it is pending.", json!({
            "name":{"type":"string","maxLength":40},
            "specialty":{"type":"string","maxLength":super::super::chief::SPECIALTY_CHARS,"description":"Short role label, e.g. Python packaging and releases."},
            "reason":{"type":"string","maxLength":1200,"description":"Speak directly to the person deciding. Explain the recurring need and the gap on this team in two short sentences."},
            "evidence":{"type":"string","maxLength":1200,"description":"Optional within budget. When asking for another seat, cite specific work and why reassignment or another session cannot cover it."}
        }), json!(["name","specialty","reason"])),
        ("bots_send", "Send the owner a conversational request. Include the assigned ticket for work. The reply returns automatically.", json!({
            "to":text, "message":text,
            "details":{"type":"string","description":"Main Bot only. Put implementation details and checks here."},
            "ticket":id
        }), json!(["to","message"])),
        ("user_ask", "Main Bot only. Ask one blocking question here, then wait for a normal reply in chat.", json!({
            "question":{"type":"string","maxLength":2048},"ticket":id
        }),json!(["question"])),
        ("epics_create","Group related tasks under a larger outcome.",json!({"title":title,"description":text}),json!(["title"])),
        ("epics_update","Revise an epic.",json!({"id":text,"title":title,"description":text,"revision":number}),json!(["id"])),
        ("epics_list","List epics by recent activity.",json!({"offset":{"type":"integer","minimum":0},"limit":number}),json!([])),
        ("tasks_create","Record actionable work and its owner. Use sessions_start to execute or bots_send to notify another owner.",
            json!({"title":title,"description":text,"owner":details,"priority":priority,"epic":text,"criteria":list,"dependencies":list}),json!(["title"])),
        ("tasks_update","Change a ticket, reassign it or record verified completion. Review current work before changing it.",
            json!({"id":id,"revision":number,"status":settable,"owner":details,"note":text,"title":title,"description":text,"priority":priority,"epic":text,"criteria":list,"dependencies":list}),json!(["id"])),
        ("tasks_list","Find tasks, owners, status and outstanding work for the request.",json!({"owner":text,"epic":text,"status":status,"offset":{"type":"integer","minimum":0},"limit":number}),json!([])),
        ("tasks_log","Log an outcome, verification or blocker, optionally linking an artifact.",json!({"id":id,"note":text,"artifact":text}),json!(["id","note"])),
        ("tasks_read","Read a ticket, its sessions and recent work log. Skip logOffset newest entries and return up to logLimit entries (default 50, maximum 100) in chronological order.",json!({"id":id,"logOffset":{"type":"integer","minimum":0},"logLimit":number}),json!(["id"])),
        ("sessions_start","Required for hands-on work on your ticket, including implementation and tests. Use a shared folder as cwd. The worker receives the ticket requirements, has no app controls and reports back automatically.",
            json!({"ticket":id,"title":title,"instructions":text,"cwd":text,"harness":text,
                "model":{"type":"string","description":"An ID from models.list. Omit it to use your own model."}}),json!(["ticket","title","instructions"])),
        ("sessions_list","List your working sessions.",json!({}),json!([])),
        ("sessions_read","Read your session's answer.",json!({"id":number}),json!(["id"])),
        ("sessions_send","Continue a working session with a follow-up.",json!({"id":number,"message":text}),json!(["id","message"])),
        ("sessions_stop","Cancel a queued or running session.",json!({"id":number}),json!(["id"])),
    ];
    tools.into_iter().map(|(name, description, properties, required)| json!({
        "name":name,"description":description,
        "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
        "annotations":{"readOnlyHint":super::super::api::is_read_only(work_action(name).expect("known tool")),"destructiveHint":name=="sessions_stop","openWorldHint":matches!(name,"bots_send"|"sessions_start"|"sessions_send")}
    })).chain([app_tool(true), app_tool(false)]).collect()
}

pub(crate) fn call(
    environment: &HashMap<String, String>,
    tool: &str,
    input: Value,
) -> Result<Value, String> {
    let (action, input) = if matches!(tool, "app_read" | "app_action") {
        let AppInput { action, input } = serde_json::from_value(input)
            .map_err(|_| "Provide only action and input, with input as an object")?;
        let action = app_actions(tool == "app_read")
            .find(|name| *name == action)
            .ok_or("This tool does not support that action")?;
        if input.get("project").is_some() || (action == "workspace.open" && input["kind"] == "task")
        {
            return Err("Use cwd for folders and session for a conversation pane".into());
        }
        (action, input)
    } else {
        let action = work_action(tool).ok_or("Unknown Bot tool")?;
        let input = if tool.ends_with("_list") && input.is_null() {
            json!({})
        } else {
            input
        };
        (action, input)
    };
    super::super::api::validate(action, &input)?;
    let value = dispatch(environment, action.into(), input, crate::bot::new_id())?;
    if value["ok"] != true {
        return Err(value.to_string());
    }
    Ok(value)
}
