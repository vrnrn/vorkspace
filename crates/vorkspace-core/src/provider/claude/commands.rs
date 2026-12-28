//! Claude returns detailed command rows on initialize, then the commands and
//! skills actually available to the session as names on system/init.
use super::*;
use crate::provider::commands::parse_commands;

pub(super) fn initialize(frame: &Value) -> Result<Option<Vec<NativeCommand>>, String> {
    let reply = &frame["response"];
    if reply["subtype"] == "error" || !reply["error"].is_null() {
        return Err(reply["error"]
            .as_str()
            .unwrap_or("Claude refused initialization.")
            .into());
    }
    Ok(inventory(&reply["response"], "commands", &HashMap::new()))
}

fn inventory(
    data: &Value,
    key: &str,
    details: &HashMap<String, NativeCommand>,
) -> Option<Vec<NativeCommand>> {
    if !data[key].is_array() && !data["skills"].is_array() {
        return None;
    }
    let mut hidden: HashSet<_> = data["terminal_slash_commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|name| name.trim_start_matches('/'))
        .collect();
    for row in [&data[key], &data["skills"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
    {
        if row["userInvocable"] == false
            || row["user-invocable"] == false
            || row["user_invocable"] == false
            || row["terminalOnly"] == true
        {
            hidden.extend(
                row["name"]
                    .as_str()
                    .map(|name| name.trim_start_matches('/')),
            );
        }
    }
    let skills = parse_commands(Kind::Claude, &data["skills"]);
    let skill_names: HashSet<_> = skills.iter().map(|skill| skill.name.as_str()).collect();
    let mut seen = HashSet::new();
    let rows = parse_commands(Kind::Claude, &data[key]);
    let mut commands = Vec::new();
    for row in rows.iter().chain(&skills) {
        let name = row.name.as_str();
        if hidden.contains(name) || !seen.insert(name) || name.starts_with("__") {
            continue;
        }
        let mut command = details.get(name).unwrap_or(row).clone();
        if skill_names.contains(name) {
            command.origin = Some("skill".into());
        }
        // The handshake can include terminal controls, removed commands and
        // server-only workflow entry points. Preserve user-defined replacements.
        if matches!(command.origin.as_deref(), None | Some("builtin"))
            && matches!(
                name,
                "exit"
                    | "quit"
                    | "theme"
                    | "terminal-setup"
                    | "workflow-launch-exec"
                    | "color"
                    | "doctor"
                    | "reload-plugins"
                    | "focus"
                    | "agents"
            )
        {
            continue;
        }
        commands.push(command);
    }
    Some(commands)
}

impl Protocol {
    pub(in crate::provider) fn claude_session_commands(
        &self,
        frame: &Value,
    ) -> Option<Vec<NativeCommand>> {
        if frame["type"] != "system"
            || frame["subtype"] != "init"
            || !frame["parent_tool_use_id"].is_null()
        {
            return None;
        }
        inventory(frame, "slash_commands", &self.claude_commands)
    }

    pub(in crate::provider) fn claude_command_probe(
        &mut self,
        frame: &Value,
    ) -> Result<DecodedFrame, String> {
        let commands = if frame["type"] == "control_response"
            && frame["response"]["request_id"] == "native-init"
        {
            initialize(frame)?.ok_or("Claude returned no command catalog.")?
        } else if let Some(commands) = self.claude_session_commands(frame) {
            commands
        } else {
            return Ok(Vec::new().into());
        };
        self.done = true;
        Ok(vec![Event::Commands(commands)].into())
    }
}

#[cfg(test)]
mod tests;
