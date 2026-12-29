use serde_json::Value;
pub fn text(v: &Value, key: &str, max: usize) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)"))
}
/// Reject misspelled fields and ambiguous types before any app mutation.
pub fn validate(action: &str, input: &Value) -> Result<(), String> {
    let fields = match action {
        "models.list" | "soul.read" | "habits.list" | "bots.list" | "sessions.list" => "",
        "epics.list" => "limit offset",
        "tasks.list" => "owner epic status limit offset",
        "tasks.create" => "title description owner epic priority criteria dependencies",
        "tasks.update" => {
            "id revision title description owner epic status priority criteria dependencies note"
        }
        "tasks.log" => "id note artifact revision",
        "epics.create" => "title description",
        "epics.update" => "id revision title description",
        "sessions.start" => "ticket title instructions cwd harness model",
        "sessions.read" | "sessions.stop" => "id",
        "sessions.send" => "id message",
        "tasks.read" => "id logLimit logOffset",
        "bots.create" => "name specialty reason evidence",
        "bots.send" => "to message details ticket",
        "user.ask" => "question ticket",
        "home.add_item" => "title date time",
        "folders.list" => "cwd project",
        "workspace.list" => "cwd project",
        "workspace.open" => "cwd project kind id bot document path placement targetPaneId",
        "workspace.focus" => "cwd project paneId",
        "workspace.close" => "cwd project paneId",
        "workspace.move" => "cwd project paneId tabId targetPaneId edge",
        "workspace.detach" => "cwd project paneId index",
        "workspace.reorder" => "cwd project tabId index",
        "workspace.resize" => "cwd project tabId sashPath index ratio",
        "folders.move" => "sessionId folderId newFolderName cwd project",
        "artifacts.list" => "kind limit offset",
        "artifacts.read" => "id",
        "artifacts.write" => "id kind title body summary",
        "soul.update" => "text expectedHash",
        "memory.read" => "topic",
        "memory.search" => "query since",
        "memory.add" => "fact topic until",
        "memory.replace" => "find fact topic until",
        "memory.remove" => "find topic",
        "habits.add" => "name instructions schedule",
        "habits.update" => "id name instructions schedule enabled",
        "habits.run" | "habits.remove" => "id",
        "chat.card" => "type options name instructions schedule",
        _ => return Err("Unknown app action. Run app help".into()),
    };
    for (key, value) in input.as_object().ok_or("Input must be an object")? {
        if !fields.split_whitespace().any(|f| f == key) {
            return Err(format!("{action} does not take {key}"));
        }
        match key.as_str() {
            "enabled" if !value.is_boolean() => return Err("enabled must be true or false".into()),
            "sessionId" => {
                if crate::session::id(value).is_none() {
                    return Err(format!("{key} must be a positive session number"));
                }
            }
            "criteria" | "dependencies" => {
                if value
                    .as_array()
                    .is_none_or(|items| items.len() > 64 || items.iter().any(|s| !s.is_string()))
                {
                    return Err(format!("{key} must be a list of up to 64 strings"));
                }
            }
            "limit" | "offset" | "logLimit" | "logOffset" | "index" | "revision" => {
                if value.as_u64().is_none() {
                    return Err(format!("{key} must be a non-negative integer"));
                }
            }
            "id" | "paneId" | "tabId" | "targetPaneId" | "sashPath" | "ratio" | "schedule"
            | "options" | "enabled" => (),
            _ if !value.is_string() => return Err(format!("{key} must be text")),
            _ => (),
        }
    }
    if input
        .get("placement")
        .is_some_and(|value| !matches!(value.as_str(), Some("tab" | "right" | "down")))
    {
        return Err("placement must be tab, right or down".into());
    }
    if action == "home.add_item" {
        text(input, "title", 240 * 4)?;
        for key in ["date", "time"] {
            if input.get(key).is_some() {
                text(input, key, 32)?;
            }
        }
    }
    if action == "sessions.start" {
        text(input, "ticket", 50)?;
        text(input, "title", 200)?;
        text(input, "instructions", 64 * 1024)?;
    }
    if action.starts_with("workspace.") {
        validate_workspace(action, input)?;
    }
    Ok(())
}

fn validate_workspace(action: &str, input: &Value) -> Result<(), String> {
    for key in ["paneId", "tabId", "targetPaneId"] {
        if input.get(key).is_some_and(|value| value.as_i64().is_none()) {
            return Err(format!("{key} must be an integer pane ID"));
        }
    }
    if input.get("sashPath").is_some_and(|value| {
        value
            .as_array()
            .is_none_or(|path| path.len() > 32 || path.iter().any(|part| part.as_u64().is_none()))
    }) {
        return Err("sashPath must be an array of non-negative child indices".into());
    }
    if input.get("ratio").is_some_and(|value| {
        value
            .as_f64()
            .is_none_or(|ratio| !ratio.is_finite() || !(0.0..=1.0).contains(&ratio))
    }) {
        return Err("ratio must be a number between 0 and 1".into());
    }
    match action {
        "workspace.open" => {
            let kind = input
                .get("kind")
                .and_then(Value::as_str)
                .ok_or("Provide kind")?;
            let required = match kind {
                "session" => Some("id"),
                "bot" | "botDocument" => Some("bot"),
                "file" => Some("path"),
                "tasks" | "sessions" | "search" => None,
                _ => return Err("Unknown workspace pane kind".into()),
            };
            if let Some(key) = required {
                if input.get(key).is_none() {
                    return Err(format!("Provide {key}"));
                }
            }
            if input
                .get("id")
                .is_some_and(|id| crate::session::id(id).is_none())
            {
                return Err(
                    "id must be a session number from sessions.start or sessions.list".into(),
                );
            }
            if kind == "botDocument" && input.get("document").is_none() {
                return Err("Provide document".into());
            }
            let placement = input
                .get("placement")
                .and_then(Value::as_str)
                .unwrap_or("tab");
            if (placement == "tab") != input.get("targetPaneId").is_none() {
                return Err("targetPaneId requires placement right or down, and split placement requires targetPaneId".into());
            }
            let allowed: &[&str] = match kind {
                "session" => &["id"],
                "bot" => &["bot"],
                "botDocument" => &["bot", "document"],
                "file" => &["path"],
                _ => &[],
            };
            if let Some(extra) = input.as_object().unwrap().keys().find(|key| {
                !["cwd", "project", "kind", "placement", "targetPaneId"].contains(&key.as_str())
                    && !allowed.contains(&key.as_str())
            }) {
                return Err(format!("{kind} panes do not take {extra}"));
            }
        }
        "workspace.focus" | "workspace.close" | "workspace.detach" => {
            if input.get("paneId").is_none() {
                return Err("Provide paneId".into());
            }
        }
        "workspace.move" => {
            if input.get("paneId").is_some() == input.get("tabId").is_some() {
                return Err("Provide exactly one of paneId or tabId".into());
            }
            if input.get("targetPaneId").is_none() {
                return Err("Provide targetPaneId".into());
            }
            if !matches!(
                input.get("edge").and_then(Value::as_str),
                Some("left" | "right" | "top" | "bottom" | "tab")
            ) {
                return Err("edge must be left, right, top, bottom or tab".into());
            }
        }
        "workspace.reorder" => {
            if input.get("tabId").is_none() || input.get("index").is_none() {
                return Err("Provide tabId and index".into());
            }
        }
        "workspace.resize"
            if ["tabId", "sashPath", "index", "ratio"]
                .iter()
                .any(|key| input.get(*key).is_none()) =>
        {
            return Err("Provide tabId, sashPath, index and ratio".into());
        }
        _ => (),
    }
    Ok(())
}
/// Read queries do not reserve durable effects or turn a frequent listing into
/// a database write. Every other validated action requires durable admission.
pub fn is_read_only(action: &str) -> bool {
    matches!(
        action,
        "models.list"
            | "bots.list"
            | "sessions.list"
            | "sessions.read"
            | "epics.list"
            | "tasks.list"
            | "tasks.read"
            | "workspace.list"
            | "folders.list"
            | "artifacts.list"
            | "artifacts.read"
            | "soul.read"
            | "memory.read"
            | "memory.search"
            | "habits.list"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn peer_sends_validate_their_fields_before_admission() {
        assert!(validate("bots.send", &json!({"to":"Beta","message":"Review"})).is_ok());
        assert!(validate("bots.send", &json!({"to":["Beta"],"message":"Review"})).is_err());
        assert!(is_read_only("bots.list"));
        assert!(!is_read_only("bots.send"));
    }

    #[test]
    fn workspace_actions_validate_typed_panes_and_layout_coordinates() {
        assert!(validate("workspace.list", &json!({"project":"/p"})).is_ok());
        assert!(is_read_only("workspace.list"));
        assert!(!is_read_only("workspace.open"));
        assert!(validate(
            "workspace.open",
            &json!({"kind":"file","path":"x","placement":"right","targetPaneId":-4})
        )
        .is_ok());
        assert!(validate(
            "workspace.open",
            &json!({"kind":"botDocument","bot":"bot-id","document":"doc-id"})
        )
        .is_ok());
        for (input, valid) in [
            (json!({"kind":"session","id":3}), true),
            (
                json!({"kind":"session","id":3,"placement":"right","targetPaneId":-4}),
                true,
            ),
            (json!({"kind":"session"}), false),
            (json!({"kind":"session","id":"3"}), false),
            (json!({"kind":"search","id":3}), false),
        ] {
            assert_eq!(validate("workspace.open", &input).is_ok(), valid, "{input}");
        }
        assert!(validate(
            "workspace.open",
            &json!({"kind":"file","path":"key","bot":"other"})
        )
        .is_err());
        assert!(validate(
            "workspace.open",
            &json!({"kind":"file","path":"n","placement":"down"})
        )
        .is_err());
        assert!(validate(
            "workspace.open",
            &json!({"kind":"session","sessionId":1,"targetPaneId":-2})
        )
        .is_err());
        assert!(validate(
            "workspace.move",
            &json!({"paneId":-2,"targetPaneId":1,"edge":"left"})
        )
        .is_ok());
        assert!(validate(
            "workspace.move",
            &json!({"tabId":-2,"targetPaneId":1,"edge":"bottom"})
        )
        .is_ok());
        assert!(validate(
            "workspace.move",
            &json!({"paneId":-2,"tabId":-2,"targetPaneId":1,"edge":"left"})
        )
        .is_err());
        assert!(validate("workspace.move", &json!({"targetPaneId":1,"edge":"left"})).is_err());
        assert!(validate(
            "workspace.move",
            &json!({"paneId":-2,"targetPaneId":1,"edge":"diagonal"})
        )
        .is_err());
        assert!(validate("workspace.detach", &json!({"paneId":-2,"index":0})).is_ok());
        assert!(validate("workspace.reorder", &json!({"tabId":-2,"index":0})).is_ok());
        assert!(validate("workspace.reorder", &json!({"tabId":-2})).is_err());
        assert!(validate(
            "workspace.resize",
            &json!({"tabId":1,"sashPath":[0,1],"index":0,"ratio":0.4})
        )
        .is_ok());
        assert!(validate(
            "workspace.resize",
            &json!({"tabId":1,"sashPath":[-1],"index":0,"ratio":0.4})
        )
        .is_err());
        assert!(validate(
            "workspace.resize",
            &json!({"tabId":1,"sashPath":[],"index":0,"ratio":1.2})
        )
        .is_err());
    }
}
