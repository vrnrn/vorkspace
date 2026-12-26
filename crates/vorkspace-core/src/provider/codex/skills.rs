//! Codex advertises skills by directory. Its terminal slash menu is local to the TUI.
use super::*;

impl Protocol {
    /// Keep discovery out of the thread and turn state machine, even on stray replies.
    pub(super) fn codex_skill_frame(
        &mut self,
        frame: &Value,
        stdin: &mut impl Write,
    ) -> Result<DecodedFrame, String> {
        const LIST: &str = "native-skills";
        if frame.get("method").is_some() {
            if let Some(id) = frame.get("id") {
                write_json(
                    stdin,
                    json!({"id":id,"error":{"code":-32601,"message":"Unsupported method"}}),
                )?;
            }
        } else if (!self.initialized && frame["id"] == 1)
            || (self.initialized && frame["id"] == LIST)
        {
            if let Some(error) = frame.get("error").filter(|e| !e.is_null()) {
                return Err(codex_error(error, "Codex skill discovery failed"));
            }
            if !frame["result"].is_object() {
                return Err("Invalid Codex skill discovery response".into());
            }
            if self.initialized {
                let skills = skills_for(&self.request.cwd, &frame["result"])?;
                self.done = true;
                return Ok(vec![Event::Commands(skills)].into());
            }
            write_json(stdin, json!({"method":"initialized"}))?;
            self.initialized = true;
            write_json(
                stdin,
                json!({"id":LIST,"method":"skills/list","params":{"cwds":[self.request.cwd]}}),
            )?;
        }
        Ok(Vec::new().into())
    }
}

fn skills_for(cwd: &std::path::Path, result: &Value) -> Result<Vec<NativeCommand>, String> {
    let rows = result["data"]
        .as_array()
        .and_then(|data| {
            data.iter()
                .find(|entry| entry["cwd"].as_str().map(std::path::Path::new) == Some(cwd))
        })
        .and_then(|entry| entry["skills"].as_array())
        .ok_or("Codex returned no skill list for this project")?;
    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .iter()
        .filter_map(|row| {
            let name = row["name"].as_str()?;
            let path = row["path"].as_str()?;
            // Match the token alphabet accepted by Codex's $name mention parser.
            if row["enabled"] != true
                || name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
                || path.trim().is_empty()
                || path.contains(char::is_control)
                || !seen.insert(name)
            {
                return None;
            }
            let description = [
                &row["interface"]["shortDescription"],
                &row["shortDescription"],
                &row["description"],
            ]
            .into_iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|text| !text.is_empty())
            .unwrap_or_default();
            Some(NativeCommand {
                name: name.into(),
                description: description.into(),
                invocation: name.into(),
                source: Kind::Codex,
                origin: Some("skill".into()),
                skill_path: Some(path.into()),
                aliases: Vec::new(),
                input_hint: None,
                subcommands: Vec::new(),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests;
