use super::*;
use std::collections::HashSet;

mod commands;

pub(super) fn missing_resume(result: &Value, resumed_id: &str) -> bool {
    result["type"] == "result"
        && result["is_error"] == true
        && result["num_turns"] == 0
        && result["session_id"] == resumed_id
        && result["parent_tool_use_id"].is_null()
        && result["errors"]
            == json!([format!(
                "No conversation found with session ID: {resumed_id}"
            )])
}

/// Claude Code reports each edit as numbered hunks. A new file has none, and
/// its content is already in the call's arguments.
fn claude_changes(result: &Value) -> Option<Value> {
    let hunks = result["structuredPatch"]
        .as_array()
        .filter(|hunks| !hunks.is_empty())?;
    let mut patch = String::new();
    for hunk in hunks {
        patch += &format!("@@ -{} +{} @@\n", hunk["oldStart"], hunk["newStart"]);
        for line in hunk["lines"].as_array().into_iter().flatten() {
            patch += line.as_str().unwrap_or_default();
            patch.push('\n');
        }
    }
    Some(crate::tool::file_patches([(
        result["filePath"].as_str()?.to_owned(),
        patch,
        false,
    )]))
}

impl attachments::Content<'_> {
    pub(super) fn claude_input(&self, id: &str) -> Result<Value, String> {
        let enhanced;
        let prompt =
            if self.effort == Some("ultrathink") && !is_native_command(Kind::Claude, self.prompt) {
                enhanced = format!("Ultrathink:\n{}", self.prompt.trim_end());
                enhanced.as_str()
            } else {
                self.prompt
            };
        Ok(
            json!({"type":"user","uuid":id,"session_id":"","parent_tool_use_id":null,
            "message":{"role":"user","content":self.claude_content(prompt)?}}),
        )
    }
}

/// A result can answer multiple inputs. A repeated result cannot settle a newer one.
#[derive(Default)]
pub(super) struct Inputs {
    waiting: HashSet<String>,
    pub(super) awaiting_start: HashSet<String>,
    retired: HashSet<String>,
}

impl Inputs {
    pub(super) fn sent(&mut self, id: String) {
        self.waiting.insert(id);
    }

    pub(super) fn pending(&self) -> bool {
        !self.waiting.is_empty()
    }

    pub(super) fn forget(&mut self, id: String) {
        self.waiting.remove(&id);
        self.retired.insert(id);
    }

    fn answered(&mut self, result: &Value) -> Result<Option<Vec<String>>, String> {
        let mut ids: Vec<_> = result["user_message_uuids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .chain(result["user_message_uuid"].as_str())
            .map(str::to_owned)
            .collect();
        if self.waiting.is_empty() {
            return Ok(Some(vec![]));
        }
        if ids.is_empty() && self.waiting.len() == 1 && self.retired.is_empty() {
            ids.extend(self.waiting.iter().cloned());
        }
        if !ids.is_empty() && ids.iter().all(|id| self.retired.contains(id)) {
            return Ok(None);
        }
        ids.retain(|id| self.waiting.remove(id));
        if ids.is_empty() {
            return Err("Claude did not identify the messages it answered. Check the conversation before resending.".into());
        }
        self.retired.extend(ids.iter().cloned());
        Ok(Some(ids))
    }
}

impl Protocol {
    pub(super) fn claude_message_start(&mut self, v: &Value) {
        let starts_message = v["parent_tool_use_id"].is_null()
            && (v["type"] == "assistant"
                || (v["type"] == "stream_event" && v["event"]["type"] == "message_start")
                || (v["type"] == "system" && v["subtype"] == "init"));
        if starts_message && self.claude_result_seen {
            self.claude_result_seen = false;
            self.claude_resume_at = None;
            self.text_key = None;
        }
    }

    pub(super) fn claude_cancel(&mut self, v: &Value) -> Vec<Event> {
        let id = v["request_id"].to_string();
        let mut events = Vec::new();
        if self.approvals.remove(&id).is_some() {
            events.push(Event::ApprovalResolved(id.clone()));
        }
        if self.questions.remove(&id).is_some() {
            if self.visible_question.as_deref() == Some(id.as_str()) {
                self.visible_question = None;
            }
            events.push(Event::QuestionResolved(id));
            events.extend(self.show_next_question());
        }
        events
    }

    pub(super) fn claude_frame(
        &mut self,
        v: Value,
        mut events: Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<DecodedFrame, String> {
        // Child output cannot settle or replace the main conversation. Native
        // requests still pass through the existing permissions protocol.
        if !v["parent_tool_use_id"].is_null() && v["type"] != "control_request" {
            return Ok(events.into());
        }
        if let Some(id) = v["session_id"].as_str() {
            events.push(Event::SessionId(id.into()));
        }
        if let Some(model) = v["model"].as_str().filter(|_| v["type"] == "system") {
            events.push(Event::Model(model.into()));
        }
        match v["type"].as_str().unwrap_or("") {
            "rate_limit_event" if v["parent_tool_use_id"].is_null() => {
                self.claude_usage_limit =
                    crate::limit::Limit::from_claude_info(&v["rate_limit_info"]);
            }
            "control_response" if v["response"]["request_id"] == "native-init" => {
                self.claude_commands = commands::initialize(&v)?
                    .unwrap_or_default()
                    .into_iter()
                    .map(|command| (command.name.clone(), command))
                    .collect();
                self.claude_prompt()?;
            }
            "system" => self.claude_background_lifecycle(&v, &mut events),
            "stream_event" => {
                self.claude_stream(&v, &mut events);
            }
            "assistant" => {
                if let Some(error) = v["error"].as_str() {
                    return Err(self.claude_error(error, &v));
                }
                if v["parent_tool_use_id"].is_null() {
                    if let Some(used) = crate::context::claude_used(&v["message"]["usage"]) {
                        events.push(Event::Context {
                            used: Some(used),
                            window: None,
                        });
                    }
                }
                for block in v["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "tool_use" {
                        let id = block["id"].as_str().unwrap_or("");
                        let tool = self.tools.entry(id.into()).or_insert_with(|| {
                            ToolCall::new(id, block["name"].as_str().unwrap_or("Tool"))
                        });
                        tool.input =
                            serde_json::to_string_pretty(&block["input"]).unwrap_or_default();

                        events.push(Event::Tool(Box::new(tool.clone())));
                    }
                }
                let text = v["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<String>();
                self.text(&self.claude_message.to_string(), &text, true, &mut events);
            }
            "user" => {
                self.claude_user(&v, &mut events);
            }
            "result" => {
                self.claude_result(&v, &mut events)?;
            }
            "control_request" => {
                let request = &v["request"];
                if request["subtype"] == "can_use_tool" {
                    if request["tool_name"] == "AskUserQuestion" {
                        self.question(
                            v["request_id"].clone(),
                            "claude",
                            request.clone(),
                            &mut events,
                            stdin,
                        )?;
                        return Ok(events.into());
                    }
                    let detail =
                        serde_json::to_string_pretty(&request["input"]).unwrap_or_default();
                    self.approval(
                        v["request_id"].clone(),
                        request.clone(),
                        ApprovalDetails {
                            kind: "claude",
                            detail,
                        },
                        stdin,
                        &mut events,
                    )?;
                } else {
                    write_json(
                        stdin,
                        json!({"type":"control_response","response":{"subtype":"error","request_id":v["request_id"],"error":"Unsupported host request"}}),
                    )?;
                }
            }
            _ => {}
        }

        Ok(events.into())
    }

    fn claude_stream(&mut self, v: &Value, events: &mut Vec<Event>) {
        let e = &v["event"];
        if e["type"] == "message_start" {
            self.claude_message += 1;
            self.claude_tools.clear();
        }
        if e["type"] == "content_block_start" && e["content_block"]["type"] == "tool_use" {
            let block = &e["content_block"];
            let id = block["id"].as_str().unwrap_or("");
            let tool = ToolCall::new(id, block["name"].as_str().unwrap_or("Tool"));

            self.claude_tools
                .insert(e["index"].as_u64().unwrap_or(0), (id.into(), String::new()));
            self.tools.insert(id.into(), tool.clone());
            events.push(Event::Tool(Box::new(tool)));
        }
        if e["type"] == "content_block_delta" && e["delta"]["type"] == "input_json_delta" {
            // Publish only complete argument objects.
            if let Some((id, partial)) =
                self.claude_tools.get_mut(&e["index"].as_u64().unwrap_or(0))
            {
                partial.push_str(e["delta"]["partial_json"].as_str().unwrap_or(""));
                if let (Some(tool), Ok(Value::Object(_))) = (
                    self.tools.get_mut(id.as_str()),
                    serde_json::from_str::<Value>(partial),
                ) {
                    tool.input.clone_from(partial);

                    events.push(Event::Tool(Box::new(tool.clone())));
                }
            }
        }
        if e["type"] == "content_block_delta" && e["delta"]["type"] == "thinking_delta" {
            events.push(Event::Reasoning(
                e["delta"]["thinking"].as_str().unwrap_or("").into(),
            ));
        }
        if e["type"] == "content_block_delta" && e["delta"]["type"] == "text_delta" {
            self.text(
                &self.claude_message.to_string(),
                e["delta"]["text"].as_str().unwrap_or(""),
                false,
                events,
            );
        }
    }

    fn claude_background_lifecycle(&mut self, frame: &Value, events: &mut Vec<Event>) {
        let Some(id) = frame["task_id"].as_str().filter(|id| !id.is_empty()) else {
            return;
        };
        let subtype = frame["subtype"].as_str().unwrap_or_default();
        if frame["ambient"] == true
            || !matches!(
                subtype,
                "task_started" | "task_updated" | "task_notification"
            )
        {
            return;
        }
        let update = if subtype == "task_updated" {
            &frame["patch"]
        } else {
            frame
        };
        if subtype == "task_started" {
            self.claude_pending.insert(id.into());
        }
        if let Some(background) = update["is_backgrounded"].as_bool() {
            if background {
                self.claude_background.insert(id.into());
            } else {
                self.claude_background.remove(id);
            }
        }
        if subtype == "task_notification" {
            if self.claude_background.remove(id) && self.claude_result_seen {
                // The CLI may continue after a background result.
                self.claude_resume_at = Some(Instant::now() + Duration::from_secs(15));
            }
            self.claude_pending.remove(id);
            if let Some(summary) = frame["summary"].as_str() {
                let mut tool = ToolCall::new(&format!("native:{id}"), "Background task");
                tool.output = summary.to_owned();
                tool.bound_output();
                tool.state = match frame["status"].as_str() {
                    Some("failed" | "error") => ToolState::Failed,
                    Some("stopped" | "cancelled" | "canceled") => ToolState::Cancelled,
                    _ => ToolState::Completed,
                };
                events.push(Event::Tool(Box::new(tool)));
            }
        }
    }

    fn claude_user(&mut self, v: &Value, events: &mut Vec<Event>) {
        for block in v["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] == "tool_result" {
                if let Some(tool) = block["tool_use_id"]
                    .as_str()
                    .and_then(|id| self.tools.get_mut(id))
                {
                    tool.output =
                        block["content"]
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                block["content"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|b| b["text"].as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            });
                    tool.bound_output();
                    if let Some(display) = claude_changes(&v["tool_use_result"]) {
                        tool.display = Some(display);
                    }
                    tool.state = if block["is_error"] == true {
                        ToolState::Failed
                    } else {
                        ToolState::Completed
                    };
                    events.push(Event::Tool(Box::new(tool.clone())));
                }
            }
        }
    }

    fn claude_result(&mut self, v: &Value, events: &mut Vec<Event>) -> Result<(), String> {
        if self.compact && !self.compact_confirmed && v["is_error"] != true {
            return Err("Claude Code did not confirm context compaction".into());
        }
        if v["is_error"] != true {
            let Some(answered) = self.claude_inputs.answered(v)? else {
                return Ok(());
            };
            for id in answered {
                events.extend(self.confirm_claude_input(&id));
            }
        }
        let usage = &v["usage"];
        let input = usage["input_tokens"].as_u64().unwrap_or(0);
        let output = usage["output_tokens"].as_u64().unwrap_or(0);
        let read = usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
        let write = usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        let metrics = TurnMetrics {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: read,
            cache_write_tokens: write,
            cache_hit_percent: ((usage.get("cache_read_input_tokens").is_some()
                || usage.get("cache_creation_input_tokens").is_some())
                && input + read + write > 0)
                .then(|| read as f64 / (input + read + write) as f64 * 100.),
        };
        if metrics.reported() {
            events.push(Event::Metrics(metrics));
        }
        let last = v["usage"]["iterations"]
            .as_array()
            .and_then(|iterations| iterations.last())
            .unwrap_or(&v["usage"]);
        let used = crate::context::claude_used(last);
        let window = v["modelUsage"]
            .as_object()
            .into_iter()
            .flat_map(|models| models.values())
            .filter_map(|model| model["contextWindow"].as_u64())
            .filter(|w| *w > 0)
            .max();
        if used.is_some() || window.is_some() {
            events.push(Event::Context { used, window });
        }
        if v["is_error"] == true {
            let error = v["result"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| v["errors"].to_string());
            return Err(self.claude_error(&error, v));
        }
        // Some versions omit partial/assistant frames in simple turns.
        if !self.begun {
            self.text(
                &self.claude_message.to_string(),
                v["result"].as_str().unwrap_or(""),
                true,
                events,
            );
        }
        self.claude_result_seen = true;
        if self.claude_inputs.pending() {
            return Ok(());
        }
        if self.claude_background.is_empty()
            && self.claude_pending.is_empty()
            && self.claude_resume_at.is_none()
        {
            events.push(Event::Done);
            self.done = true;
        } else {
            events.push(Event::Status("Waiting for background tasks…".into()));
        }

        Ok(())
    }
}
