//! omp's NDJSON RPC. A prompt result describes one input; session settlement
//! tells us when the CLI has finished all work it admitted.
use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct State {
    message: usize,
    window: Option<u64>,
    pub(super) finishing: bool,
    opening_reported: bool,
    settled: bool,
    live_prompts: HashSet<String>,
    auto_compaction: Option<String>,
    manual_compaction: Option<String>,
    error: Option<String>,
    deadlines: HashMap<&'static str, Instant>,
    cancelling: bool,
    generation: u64,
    pending: HashMap<String, &'static str>,
    pub(super) prompt_id: String,
}

pub(super) fn configure(command: &mut Command, request: &Request, probe: bool) {
    let restricted = request.settings.plan || request.settings.access == AccessMode::ReadOnly;
    let approval = if request.settings.access == AccessMode::FullAccess && !restricted {
        "yolo"
    } else {
        "always-ask"
    };
    command.args(["--mode", "rpc", "--approval-mode", approval]);
    request.add_shared_directories(command);
    if probe {
        command.arg("--no-session");
    }
    if restricted {
        // In omp, --tools alone only selects built-in tools. Pair it with
        // --no-tools to restrict extensions, MCP, and other dynamic tools.
        command.args(["--no-tools", "--tools", "read,grep,glob"]);
    }
    if let Some(id) = &request.provider_id {
        command.args(["--resume", id]);
    }
    if let Some(model) = request.model.as_ref().filter(|model| {
        model
            .split_once('/')
            .is_some_and(|(provider, id)| !provider.is_empty() && !id.is_empty())
    }) {
        command.args(["--model", model]);
    }
}
/// omp numbers each diff line itself: `-38|old`, `+38|new` and ` 39|same`,
/// with a blank line where it left some out.
fn omp_display(details: &Value) -> Option<Value> {
    if let Some(diff) = details["diff"].as_str().filter(|diff| !diff.is_empty()) {
        let mut patches = crate::tool::FilePatches::default();
        patches.add(details["path"].as_str()?, false, |out| {
            let (mut old, mut new) = (0u32, 0u32);
            for line in diff.lines() {
                let Some((sign, rest)) = line.split_at_checked(1) else {
                    continue;
                };
                let Some((number, text)) = rest.split_once('|') else {
                    continue;
                };
                let Ok(number) = number.trim().parse::<u32>() else {
                    continue;
                };
                let expected = if sign == "-" { old } else { new };
                if number != expected {
                    // Both sides move together across lines left out.
                    let shift = i64::from(number) - i64::from(expected);
                    let moved =
                        |at: u32| (i64::from(at) + shift).clamp(1, i64::from(u32::MAX)) as u32;
                    (old, new) = if old == 0 {
                        (number, number)
                    } else {
                        (moved(old), moved(new))
                    };
                    writeln!(out, "@@ -{old} +{new} @@")?;
                }
                writeln!(out, "{sign}{text}")?;
                old = old.saturating_add(u32::from(sign != "+"));
                new = new.saturating_add(u32::from(sign != "-"));
            }
            Ok(())
        });
        return patches.finish();
    }
    details["wallTimeMs"]
        .is_number()
        .then(|| json!({"exitCode": details["exitCode"], "durationMs": details["wallTimeMs"]}))
}

impl Protocol {
    fn omp_send(
        &mut self,
        id: &'static str,
        mut request: Value,
        seconds: u64,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        let wire = if self.omp.generation <= 1 {
            id.into()
        } else {
            format!("{id}:{}", self.omp.generation)
        };
        request["id"] = wire.clone().into();
        self.omp.pending.retain(|_, pending| *pending != id);
        self.omp.pending.insert(wire.clone(), id);
        if matches!(id, "native-prompt" | "native-compact") {
            self.omp.prompt_id = wire;
        }
        self.omp
            .deadlines
            .insert(id, Instant::now() + Duration::from_secs(seconds));
        if matches!(id, "native-prompt" | "native-compact") {
            self.opening_prompt = Some(request);
            Ok(())
        } else {
            write_json(stdin, request)
        }
    }
    pub(super) fn omp_cancel(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        self.omp.cancelling = true;
        self.omp.deadlines.clear();
        self.omp.pending.clear();
        for id in self
            .approvals
            .keys()
            .chain(self.questions.keys())
            .cloned()
            .collect::<Vec<_>>()
        {
            self.respond(
                Control {
                    id,
                    decision: Decision::Deny,
                },
                stdin,
            )?;
        }
        self.omp_send(
            "native-abort",
            json!({"type":"abort_and_restore_queue"}),
            5,
            stdin,
        )
    }
    pub(super) fn omp_tick(&mut self, stdin: &mut impl Write) -> Result<Vec<Event>, String> {
        let expired: Vec<_> = self
            .omp
            .deadlines
            .iter()
            .filter(|(_, deadline)| Instant::now() >= **deadline)
            .map(|(id, _)| *id)
            .collect();
        let mut events = Vec::new();
        for id in expired {
            self.omp.deadlines.remove(id);
            self.omp.pending.retain(|_, pending| *pending != id);
            if self.done {
                break;
            }
            events.extend(self.omp_response_failure(id, "RPC request timed out", stdin)?);
        }
        self.omp_maybe_settle(stdin)?;
        Ok(events)
    }
    fn omp_finish(&mut self) -> Result<Vec<Event>, String> {
        self.omp.deadlines.clear();
        self.omp.pending.clear();
        if !self.omp.cancelling {
            if let Some(error) = self.omp.error.take() {
                return Err(error);
            }
        }
        self.done = true;
        Ok(vec![Event::Done])
    }
    fn omp_response_failure(
        &mut self,
        id: &str,
        error: &str,
        stdin: &mut impl Write,
    ) -> Result<Vec<Event>, String> {
        match id {
            "native-commands" if !self.command_probe => Ok(Vec::new()),
            "native-thinking" => {
                self.omp_fast(stdin)?;
                Ok(Vec::new())
            }
            "native-fast" => {
                self.omp_prompt(stdin)?;
                Ok(if self.request.settings.fast {
                    vec![Event::Status(error.into())]
                } else {
                    Vec::new()
                })
            }
            // Stats improve the context meter, but cannot fail a completed turn.
            "native-stats" | "native-abort" => self.omp_finish(),
            _ => Err(format!("{}: {error}", self.request.kind.label())),
        }
    }
    pub(super) fn omp_start(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        let generation = self.omp.generation + 1;
        self.omp = State {
            generation,
            ..State::default()
        };
        if self.command_probe {
            self.omp_send(
                "native-commands",
                json!({"type":"get_available_commands"}),
                15,
                stdin,
            )
        } else if self.probe {
            self.omp_send(
                "native-models",
                json!({"type":"get_available_models"}),
                45,
                stdin,
            )
        } else {
            self.omp_send("native-state", json!({"type":"get_state"}), 45, stdin)
        }
    }
    fn omp_prompt(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        if self.compact {
            return self.omp_send("native-compact", json!({"type":"compact"}), 30 * 60, stdin);
        }
        self.omp_send(
            "native-prompt", json!({"type":"prompt","message":self.request.prompt,"images":self.request.content().omp_images()?}),
            30 * 60, stdin,
        )
    }
    fn omp_fast(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        self.omp_send(
            "native-fast",
            json!({"type":"set_fast_mode","enabled":self.request.settings.fast}),
            15,
            stdin,
        )
    }
    fn omp_thinking(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        if let Some(level) = self
            .request
            .settings
            .effort
            .as_deref()
            .filter(|level| is_thinking_level(level))
        {
            self.omp_send(
                "native-thinking",
                json!({"type":"set_thinking_level","level":level}),
                15,
                stdin,
            )
        } else {
            self.omp_fast(stdin)
        }
    }
    fn omp_settle(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        self.omp.finishing = true;
        self.omp_send(
            "native-stats",
            json!({"type":"get_session_stats"}),
            4,
            stdin,
        )
    }

    pub(super) fn omp_live_sent(&mut self, wire: &str) {
        self.omp.live_prompts.insert(wire.into());
    }

    pub(super) fn omp_live_response(&mut self, wire: &str, value: &Value) {
        // Local commands answer only with the RPC response. Refused commands
        // likewise owe no prompt_result.
        if value["success"] != true || value["data"]["agentInvoked"] == false {
            self.omp.live_prompts.remove(wire);
        }
    }

    fn omp_maybe_settle(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        if self.omp.opening_reported
            && self.omp.settled
            && self.omp.live_prompts.is_empty()
            && !self.omp.finishing
            && !self.omp.cancelling
            && !self.done
        {
            self.omp_settle(stdin)?;
        }
        Ok(())
    }

    fn omp_prompt_result(&mut self, value: &Value) {
        let Some(id) = value["id"].as_str() else {
            return;
        };
        if id == self.omp.prompt_id && !self.omp.opening_reported {
            self.omp.opening_reported = true;
        } else if !self.omp.live_prompts.remove(id) {
            return;
        }
        self.omp.settled = value["sessionSettled"] == true;
        match value["status"].as_str() {
            Some("completed") => {}
            Some("aborted") => {
                self.omp
                    .error
                    .get_or_insert_with(|| "omp aborted the prompt.".into());
            }
            Some("error") => {
                self.omp.error.get_or_insert_with(|| {
                    value["error"]["message"]
                        .as_str()
                        .unwrap_or("omp could not complete the prompt.")
                        .into()
                });
            }
            _ => {
                self.omp
                    .error
                    .get_or_insert_with(|| "omp returned an unknown prompt outcome.".into());
            }
        }
    }
    pub(super) fn omp_frame(
        &mut self,
        v: Value,
        stdin: &mut impl Write,
    ) -> Result<Vec<Event>, String> {
        let kind = v["type"].as_str().unwrap_or("");
        if kind == "response" {
            return self.omp_response(&v, stdin);
        }
        let mut events = Vec::new();
        if self.probe {
            return Ok(events);
        }
        match kind {
            "message_start" | "message_end" if v["message"]["role"] == "custom" => {
                self.omp_custom_message(&v, kind, &mut events)
            }
            "message_start"
                if v["message"]["role"] == "user" && v["message"]["steering"] == true =>
            {
                events.push(Event::InputStarted);
            }
            "message_start" if v["message"]["role"] == "assistant" => self.omp.message += 1,
            "message_update" => self.omp_message_delta(&v, &mut events),
            "message_end" if v["message"]["role"] == "assistant" => {
                self.omp_assistant_end(&v, &mut events)
            }
            "tool_execution_start" | "tool_execution_update" | "tool_execution_end" => {
                self.omp_tool_frame(&v, kind, &mut events)
            }
            "extension_ui_request" => self.omp_extension(&v, &mut events, stdin)?,
            "auto_retry_start" => {
                events.push(Event::Status("Retrying…".into()));
            }
            "auto_compaction_start"
            | "manual_compaction_start"
            | "auto_compaction_end"
            | "manual_compaction_end" => self.omp_compaction(kind, &v, &mut events),
            "prompt_result" if self.prompted && !self.compact => self.omp_prompt_result(&v),
            "session_settled" if self.omp.opening_reported => self.omp.settled = true,
            "extension_error" => events.push(Event::Status(
                v["error"].as_str().unwrap_or("Extension error").into(),
            )),
            "session_info_update" if self.prompted => {
                if let Some(id) = v["sessionId"].as_str().filter(|id| !id.is_empty()) {
                    events.push(Event::SessionId(id.into()));
                }
            }
            "config_update" => self.omp_configuration(&v, &mut events),
            "available_commands_update" => {
                if v["commands"].is_array() {
                    events.push(Event::Commands(super::commands::parse_commands(
                        self.request.kind,
                        &v["commands"],
                    )));
                }
            }
            "command_output" => {
                if let Some(text) = v["text"].as_str().filter(|text| !text.is_empty()) {
                    events.push(Event::Status(text.into()));
                }
            }
            "advisor_yielded" => events.push(Event::Status("Advisor reviewed this turn".into())),
            _ => {}
        }
        self.omp_maybe_settle(stdin)?;
        Ok(events)
    }

    fn omp_response(&mut self, v: &Value, stdin: &mut impl Write) -> Result<Vec<Event>, String> {
        let mut events = Vec::new();
        let wire = v["id"].as_str().unwrap_or("");
        if v["command"] == "prompt" && wire == self.omp.prompt_id && v["success"] == false {
            return Err(v["error"].as_str().unwrap_or("OMP command failed").into());
        }
        let id = match self.omp.pending.remove(wire) {
            Some(id) => id,
            None if self.omp.generation == 0 => wire,
            None => return Ok(events),
        };
        // A timed-out optional control can answer after the prompt began.
        // Ignore that stale response rather than submit the prompt twice.
        let tracked = self.omp.deadlines.remove(id).is_some();
        if !tracked && matches!(id, "native-thinking" | "native-fast") {
            return Ok(events);
        }
        if v["success"] == false {
            return self.omp_response_failure(
                id,
                v["error"].as_str().unwrap_or("RPC request failed"),
                stdin,
            );
        }
        match id {
            "native-models" => {
                self.catalog_result = Some(v["data"].clone());
                self.done = true;
            }
            "native-commands" => {
                if self.command_probe {
                    if !v["data"]["commands"].is_array() {
                        return Err("Provider command catalog returned no commands array".into());
                    }
                    self.done = true;
                }
                events.push(Event::Commands(super::commands::parse_commands(
                    self.request.kind,
                    &v["data"]["commands"],
                )));
            }
            "native-compact" => {
                self.omp_settle(stdin)?;
            }
            "native-state" => self.omp_state_response(v, &mut events, stdin)?,
            "native-thinking" => self.omp_fast(stdin)?,
            "native-fast" => self.omp_prompt(stdin)?,
            "native-stats" => {
                let usage = &v["data"]["contextUsage"];
                events.push(Event::Context {
                    breakdown: None,
                    used: usage["tokens"].as_u64(),
                    window: usage["contextWindow"].as_u64().or(self.omp.window),
                });
                events.extend(self.omp_finish()?);
            }
            "native-abort" => events.extend(self.omp_finish()?),
            "native-prompt" if v["data"]["agentInvoked"] == false => {
                self.omp.opening_reported = true;
                self.omp.settled = true;
                self.omp_maybe_settle(stdin)?;
            }
            _ => {}
        }
        Ok(events)
    }

    fn omp_state_response(
        &mut self,
        v: &Value,
        events: &mut Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        let id = v["data"]["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("omp did not report its current session.")?;
        if self
            .request
            .provider_id
            .as_deref()
            .is_some_and(|saved| saved != id)
        {
            return Err("omp opened a different session. The saved session was kept.".into());
        }
        events.push(Event::SessionId(id.into()));
        if !self.compact {
            self.omp_send(
                "native-commands",
                json!({"type":"get_available_commands"}),
                15,
                stdin,
            )?;
        }
        let model = &v["data"]["model"];
        self.omp.window = model["contextWindow"].as_u64();
        if let (Some(provider), Some(id)) = (model["provider"].as_str(), model["id"].as_str()) {
            events.push(Event::Model(format!("{provider}/{id}")));
        }
        self.omp_thinking(stdin)
    }

    fn omp_custom_message(&mut self, v: &Value, kind: &str, events: &mut Vec<Event>) {
        if kind == "message_start" && v["message"]["display"] == true {
            let message = &v["message"];
            let custom_type = message["customType"]
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .unwrap_or("custom");
            let mut text = custom_message_text(&message["content"]);
            let mut severity = None;
            if custom_type == "advisor" {
                let mut notes = Vec::new();
                for note in message["details"]["notes"].as_array().into_iter().flatten() {
                    let Some(body) = note["note"].as_str().filter(|body| !body.trim().is_empty())
                    else {
                        continue;
                    };
                    notes.push(body);
                    match note["severity"].as_str() {
                        Some("blocker") => severity = Some("blocker".into()),
                        Some("concern") if severity.as_deref() != Some("blocker") => {
                            severity = Some("concern".into())
                        }
                        Some("nit") if severity.is_none() => severity = Some("nit".into()),
                        _ => {}
                    }
                }
                if !notes.is_empty() {
                    text = notes.join("\n\n");
                }
            }
            events.push(Event::Interjection {
                text,
                custom_type: custom_type.into(),
                severity,
            });
            self.text_key = None;
        }
    }

    fn omp_message_delta(&mut self, v: &Value, events: &mut Vec<Event>) {
        let event = &v["assistantMessageEvent"];
        let delta = event["delta"]
            .as_str()
            .or_else(|| event["delta"]["text"].as_str())
            .unwrap_or("");
        match event["type"].as_str() {
            Some("text_delta") => {
                self.text(&format!("omp-{}", self.omp.message), delta, false, events)
            }
            Some("thinking_delta") => events.push(Event::Reasoning(delta.into())),
            _ => {}
        }
    }

    fn omp_assistant_end(&mut self, v: &Value, events: &mut Vec<Event>) {
        let text = v["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["type"] == "text")
            .filter_map(|c| c["text"].as_str())
            .collect::<String>();
        self.text(&format!("omp-{}", self.omp.message), &text, true, events);
        let usage = &v["message"]["usage"];
        let input = usage["input"].as_u64().unwrap_or(0);
        let output = usage["output"].as_u64().unwrap_or(0);
        let read = usage["cacheRead"].as_u64().unwrap_or(0);
        let write = usage["cacheWrite"].as_u64().unwrap_or(0);
        self.metrics.input_tokens += input;
        self.metrics.output_tokens += output;
        self.metrics.cache_read_tokens += read;
        self.metrics.cache_write_tokens += write;
        let total = self.metrics.input_tokens
            + self.metrics.cache_read_tokens
            + self.metrics.cache_write_tokens;
        if total > 0 && (usage.get("cacheRead").is_some() || usage.get("cacheWrite").is_some()) {
            self.metrics.cache_hit_percent =
                Some(self.metrics.cache_read_tokens as f64 / total as f64 * 100.);
        }
        if self.metrics.reported() {
            events.push(Event::Metrics(self.metrics));
        }
        events.push(Event::Context {
            breakdown: None,
            used: Some(input + output + read + write),
            window: self.omp.window,
        });
    }

    fn omp_tool_frame(&mut self, v: &Value, kind: &str, events: &mut Vec<Event>) {
        let Some(id) = v["toolCallId"].as_str() else {
            return;
        };
        let tool = self
            .tools
            .entry(id.into())
            .or_insert_with(|| ToolCall::new(id, v["toolName"].as_str().unwrap_or("Tool")));
        // OMP can emit an update after a terminal tool event.
        if kind == "tool_execution_update" && tool.state != ToolState::Running {
            return;
        }
        if let Some(input) = v.get("args").or_else(|| v.get("arguments")) {
            let input = input
                .as_str()
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or_else(|| input.clone());
            let mut previous: Value =
                serde_json::from_str(&tool.input).unwrap_or_else(|_| json!({}));
            if let (Some(previous), Some(next)) = (previous.as_object_mut(), input.as_object()) {
                previous.extend(next.clone());
            }
            tool.input = serde_json::to_string_pretty(&previous).unwrap_or_default();
        }
        let content = &v[if kind == "tool_execution_end" {
            "result"
        } else {
            "partialResult"
        }]["content"];
        if let Some(text) = content.as_str() {
            if !text.is_empty() {
                tool.set_output(text);
            }
        } else {
            let output = output::join_lines(text_parts(content));
            if !output.is_empty() {
                tool.output = output;
            }
        }
        if let Some(display) = omp_display(&v["result"]["details"]) {
            tool.display = Some(display);
        }
        if kind == "tool_execution_end" {
            tool.state = if v["isCancelled"] == true || v["isCanceled"] == true {
                ToolState::Cancelled
            } else if v["isError"] == true {
                ToolState::Failed
            } else {
                ToolState::Completed
            };
        }
        events.push(Event::Tool(Box::new(tool.clone())));
    }

    fn omp_extension(
        &mut self,
        v: &Value,
        events: &mut Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        let method = v["method"].as_str().unwrap_or("");
        if method == "cancel" {
            let Some(target) = v.get("targetId") else {
                return Ok(());
            };
            let id = target.to_string();
            if self.approvals.remove(&id).is_some() {
                events.push(Event::ApprovalResolved(id.clone()));
            }
            if self.questions.remove(&id).is_some() {
                self.question_order.retain(|queued| queued != &id);
                events.push(Event::QuestionResolved(id));
                events.extend(self.show_next_question());
            }
            return Ok(());
        }

        let id = v["id"].to_string();
        // Other native approval menus may have different choices (for example
        // folder grants). Keep those as explicit provider choices.
        let approval_select = method == "select"
            && v["approval"] == true
            && v["options"].as_array().is_some_and(|options| {
                options.iter().any(|option| option == "Approve")
                    && options.iter().any(|option| option == "Deny")
            });
        if method == "confirm" || approval_select {
            self.approvals
                .insert(id.clone(), (v["id"].clone(), "omp".into(), v.clone()));
            if self.omp.cancelling {
                self.respond(
                    Control {
                        id,
                        decision: Decision::Deny,
                    },
                    stdin,
                )?;
                return Ok(());
            }
            let title = v["title"].as_str().unwrap_or("Provider confirmation");
            let (title, detail) = if approval_select {
                title.split_once('\n').unwrap_or((title, ""))
            } else {
                (title, v["message"].as_str().unwrap_or(""))
            };
            events.push(Event::Approval(Approval {
                id,
                title: title.into(),
                detail: detail.into(),
                can_remember: false,
            }));
        } else if matches!(method, "select" | "input" | "editor") {
            self.question(v["id"].clone(), "omp", v.clone(), events, stdin)?;
            if self.omp.cancelling {
                self.respond(
                    Control {
                        id,
                        decision: Decision::Deny,
                    },
                    stdin,
                )?;
                events.clear();
            }
        } else if let Some(text) = v["message"].as_str().or_else(|| v["title"].as_str()) {
            events.push(Event::Status(text.into()));
        }

        Ok(())
    }

    fn omp_compaction(&mut self, kind: &str, v: &Value, events: &mut Vec<Event>) {
        let active = if kind.starts_with("auto_") {
            &mut self.omp.auto_compaction
        } else {
            &mut self.omp.manual_compaction
        };
        if kind.ends_with("_start") {
            let id = active.get_or_insert_with(crate::session::new_id).clone();
            self.compaction(Some(&id), ToolState::Running, events);
            return;
        }
        let id = active.take().unwrap_or_else(crate::session::new_id);
        let state = if v["aborted"] == true || v["skipped"] == true {
            ToolState::Cancelled
        } else if v["result"].is_object() {
            ToolState::Completed
        } else {
            ToolState::Failed
        };
        self.compaction(Some(&id), state, events);
    }

    fn omp_configuration(&mut self, v: &Value, events: &mut Vec<Event>) {
        let model = &v["model"];
        self.omp.window = model["contextWindow"].as_u64().or(self.omp.window);
        let patch = ConfigurationPatch {
            model: model["provider"]
                .as_str()
                .zip(model["id"].as_str())
                .map(|(provider, id)| format!("{provider}/{id}")),
            effort: v["thinkingLevel"]
                .as_str()
                .filter(|level| is_thinking_level(level))
                .map(str::to_owned),
            fast: v["fastModeEnabled"].as_bool(),
        };
        if patch != ConfigurationPatch::default() {
            events.push(Event::ConfigChanged(patch));
        }
    }
}

fn is_thinking_level(level: &str) -> bool {
    matches!(
        level,
        "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
    )
}

fn text_parts(content: &Value) -> impl Iterator<Item = &str> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["type"].is_null() || part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
}

fn custom_message_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.into();
    }
    text_parts(content).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn protocol(kind: Kind) -> Protocol {
        Protocol::new(Request {
            kind,
            binary: "unused".into(),
            cwd: "/tmp".into(),
            prompt: "Hello".into(),
            provider_id: None,
            model: None,
            settings: Default::default(),
        })
    }

    #[test]
    fn omp_reports_effort_and_speed_as_partial_configuration() {
        let mut p = protocol(Kind::Omp);
        let mut wire = Vec::new();
        let mut patch = ConfigurationPatch::default();
        for update in [
            json!({"type":"config_update", "model":{"provider":"fixture","id":"model"}, "thinkingLevel":"off"}),
            json!({"type":"config_update", "fastModeEnabled":false}),
        ] {
            let events = p.frame(update, &mut wire).unwrap();
            let [Event::ConfigChanged(next)] = events.as_slice() else {
                panic!("Expected a configuration patch, got {events:?}");
            };
            patch.merge(next.clone());
        }
        assert_eq!(patch.model.as_deref(), Some("fixture/model"));
        p.request.settings.fast = true;
        patch.apply(&mut p.request.settings);
        assert_eq!(p.request.settings.effort.as_deref(), Some("off"));
        assert!(!p.request.settings.fast);

        p.request.settings.effort = Some("high".into());
        p.omp_thinking(&mut wire).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&wire).unwrap(),
            json!({"type":"set_thinking_level","id":"native-thinking","level":"high"})
        );
    }

    #[test]
    fn omp_applies_approval_modes_and_restricts_read_only_tools() {
        for (access, plan, mode, restricted) in [
            (AccessMode::ReadOnly, false, "always-ask", true),
            (AccessMode::FullAccess, true, "always-ask", true),
            (AccessMode::Supervised, false, "always-ask", false),
            (AccessMode::Auto, false, "always-ask", false),
            (AccessMode::AutoAcceptEdits, false, "always-ask", false),
            (AccessMode::FullAccess, false, "yolo", false),
        ] {
            let mut request = protocol(Kind::Omp).request;
            request.settings.access = access;
            request.settings.plan = plan;
            let mut command = Command::new("omp");
            configure(&mut command, &request, false);
            let mut expected = vec!["--mode", "rpc", "--approval-mode", mode];
            if restricted {
                expected.extend(["--no-tools", "--tools", "read,grep,glob"]);
            }
            assert_eq!(
                command
                    .get_args()
                    .map(|argument| argument.to_str().unwrap())
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn omp_approval_selects_use_the_dialog_id_and_never_make_session_grants() {
        let mut p = protocol(Kind::Omp);
        p.request.settings.access = AccessMode::FullAccess;
        let approval = json!({"type":"extension_ui_request","id":"approval","method":"select",
            "approval": true, "toolCallId":"write-tool", "title":"Allow tool: write\nPath: fixture.txt",
            "options":["Approve","Approve write for this session","Deny"]});
        let mut out = Vec::new();
        let id = approval["id"].to_string();
        for (decision, value) in [(Decision::Session, "Approve"), (Decision::Deny, "Deny")] {
            let events = p.frame(approval.clone(), &mut out).unwrap();
            assert!(matches!(events.as_slice(), [Event::Approval(request)]
                if request.id == id && request.title == "Allow tool: write"
                    && request.detail == "Path: fixture.txt" && !request.can_remember));
            assert!(
                out.is_empty(),
                "an approval must wait for an explicit decision"
            );
            assert_eq!(
                p.respond(
                    Control {
                        id: id.clone(),
                        decision
                    },
                    &mut out
                )
                .unwrap(),
                Some(Event::ApprovalResolved(id.clone()))
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&out).unwrap(),
                json!({"type":"extension_ui_response","id":"approval","value":value})
            );
            out.clear();
        }

        p.frame(approval, &mut out).unwrap();
        assert_eq!(p.frame(json!({"type":"extension_ui_request","id":"cancel","method":"cancel","targetId":"approval"}), &mut out).unwrap(),
            vec![Event::ApprovalResolved(id.clone())]);
        assert!(p
            .respond(
                Control {
                    id,
                    decision: Decision::Allow
                },
                &mut out
            )
            .unwrap()
            .is_none());

        let choose = json!({"type":"extension_ui_request","id":"ordinary","method":"select","title":"Choose","options":["Approve","Deny"]});
        assert!(matches!(
            p.frame(choose.clone(), &mut out).unwrap().as_slice(),
            [Event::Question(_)]
        ));
        let mut variant = choose;
        variant["id"] = "queued".into();
        variant["approval"] = true.into();
        variant["options"] = json!(["Approve Once", "Deny"]);
        assert!(p.frame(variant, &mut out).unwrap().is_empty());
        assert!(p.questions.contains_key("\"queued\""));
        assert_eq!(p.frame(json!({"type":"extension_ui_request","id":"cancel-2","method":"cancel","targetId":"queued"}), &mut out).unwrap(),
            vec![Event::QuestionResolved("\"queued\"".into())]);
        assert!(!p.questions.contains_key("\"queued\""));
        assert!(
            out.is_empty(),
            "a provider cancellation must not send an answer"
        );
    }
    fn start(out: &mut Vec<u8>) -> Protocol {
        let mut p = protocol(Kind::Omp);
        p.omp_start(out).unwrap();
        assert!(p.frame(json!({"type":"response","id":"native-state","success":true,"data":{"sessionId":"saved","model":{"provider":"openai","id":"model","contextWindow":200000}}}),out).unwrap().contains(&Event::SessionId("saved".into())));
        p.frame(
            json!({"type":"response","id":"native-fast","success":true}),
            out,
        )
        .unwrap();
        assert!(p.prompted);
        p.frame(
            json!({"type":"response","command":"prompt","id":"native-prompt","success":true}),
            out,
        )
        .unwrap();
        assert!(!p.omp.finishing && !p.done);
        p
    }

    #[test]
    fn waits_for_the_live_prompt_and_native_session_settlement() {
        let mut out = Vec::new();
        let mut p = start(&mut out);
        p.frame(json!({"type":"agent_start"}), &mut out).unwrap();
        let input = crate::agent::LiveInput {
            id: "steer".into(),
            text: "Check the result".into(),
            ..Default::default()
        };
        out.clear();
        p.send_input(input.clone(), &mut out, &AtomicBool::new(false), |_| Ok(()))
            .unwrap();
        let wire: Value = serde_json::from_slice(&out).unwrap();
        let accepted = p
            .frame(
                json!({"type":"response","command":"prompt","id":wire["id"],"success":true}),
                &mut out,
            )
            .unwrap();
        assert_eq!(accepted, vec![Event::InputDuringReply(input)]);

        p.frame(json!({"type":"agent_end","isTerminal":true}), &mut out)
            .unwrap();
        p.frame(json!({"type":"prompt_result","id":"native-prompt","agentInvoked":true,"status":"completed","sessionSettled":true}), &mut out).unwrap();
        p.frame(json!({"type":"session_settled"}), &mut out)
            .unwrap();
        assert!(
            !p.omp.finishing,
            "the in-flight steer can outlive this settlement"
        );

        p.frame(json!({"type":"prompt_result","id":wire["id"],"agentInvoked":true,"status":"completed","sessionSettled":false}), &mut out).unwrap();
        assert!(
            !p.omp.finishing,
            "a prompt result can precede session settlement"
        );
        p.frame(json!({"type":"session_settled"}), &mut out)
            .unwrap();
        assert!(p.omp.finishing && !p.done);
        let events = p.frame(json!({"type":"response","id":"native-stats","success":true,"data":{"contextUsage":{"tokens":50,"contextWindow":200000}}}),&mut out).unwrap();
        assert!(events.contains(&Event::Done));
        assert!(events.contains(&Event::Context {
            breakdown: None,
            used: Some(50),
            window: Some(200000)
        }));
    }

    #[test]
    fn a_structured_prompt_error_cannot_become_success_after_stats() {
        let mut out = Vec::new();
        let mut p = start(&mut out);
        p.frame(json!({"type":"agent_end","isTerminal":true}), &mut out)
            .unwrap();
        assert!(!p.omp.finishing);
        p.frame(json!({"type":"prompt_result","id":"native-prompt","agentInvoked":true,"status":"error","error":{"message":"Session cost cap reached","retryable":false,"code":"cost_cap"},"sessionSettled":true}), &mut out).unwrap();
        assert_eq!(
            p.frame(
                json!({"type":"response","id":"native-stats","success":true,"data":{}}),
                &mut out
            )
            .unwrap_err(),
            "Session cost cap reached"
        );
    }

    #[test]
    fn native_compaction_reports_the_outcome_of_each_operation() {
        let mut p = protocol(Kind::Omp);
        let mut out = Vec::new();
        p.frame(
            json!({"type":"auto_compaction_start","reason":"threshold"}),
            &mut out,
        )
        .unwrap();
        p.frame(json!({"type":"manual_compaction_start"}), &mut out)
            .unwrap();
        let automatic = p.omp.auto_compaction.clone().unwrap();
        let manual = p.omp.manual_compaction.clone().unwrap();
        p.frame(
            json!({"type":"auto_compaction_end","aborted":true,"willRetry":false}),
            &mut out,
        )
        .unwrap();
        p.frame(json!({"type":"manual_compaction_end","aborted":false,"result":{"summary":"Brief","firstKeptEntryId":"item","tokensBefore":400}}), &mut out).unwrap();
        assert_eq!(p.tools[&automatic].state, ToolState::Cancelled);
        assert_eq!(p.tools[&manual].state, ToolState::Completed);
    }

    #[test]
    fn a_different_resumed_session_is_refused_before_input() {
        let mut p = protocol(Kind::Omp);
        p.request.provider_id = Some("original".into());
        let mut out = Vec::new();
        p.omp_start(&mut out).unwrap();
        out.clear();
        assert!(p.frame(json!({"type":"response","id":"native-state","success":true,"data":{"sessionId":"another"}}), &mut out).unwrap_err().contains("saved session was kept"));
        assert!(out.is_empty());
    }

    #[test]
    fn stop_withdraws_queued_input_even_before_agent_start() {
        let mut out = Vec::new();
        let mut p = start(&mut out);
        assert!(!p.input_ready);
        out.clear();
        assert!(p.interrupt(&mut out).unwrap());
        let command: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(command["type"], "abort_and_restore_queue");
        let events = p.frame(json!({"type":"response","command":"abort_and_restore_queue","id":command["id"],"success":true}), &mut out).unwrap();
        assert_eq!(events, vec![Event::Done]);
    }
    #[test]
    fn streamed_text_and_completed_snapshots_do_not_duplicate_or_count_usage_twice() {
        let mut p = protocol(Kind::Omp);
        let mut out = Vec::new();
        p.frame(
            json!({"type":"message_start","message":{"role":"assistant"}}),
            &mut out,
        )
        .unwrap();
        p.frame(json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"Hello"}}),&mut out).unwrap();
        let events = p.frame(json!({"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Hello!"}],"usage":{"input":100,"output":20,"cacheRead":900}}}),&mut out).unwrap();
        assert!(events.contains(&Event::Text("!".into())));
        assert_eq!(p.metrics.input_tokens, 100);
        p.frame(json!({"type":"turn_end","message":{"usage":{"input":100,"output":20,"cacheRead":900}}}),&mut out).unwrap();
        assert_eq!(p.metrics.input_tokens, 100);
    }
    #[test]
    fn tool_events_merge_input_and_keep_terminal_errors() {
        let mut p = protocol(Kind::Omp);
        let mut out = Vec::new();
        p.frame(json!({"type":"tool_execution_start","toolCallId":"t","toolName":"read","args":{"path":"file"}}),&mut out).unwrap();
        p.frame(json!({"type":"tool_execution_update","toolCallId":"t","args":{"offset":2},"partialResult":{"content":[{"text":"partial"}]}}),&mut out).unwrap();
        p.frame(json!({"type":"tool_execution_end","toolCallId":"t","isError":true,"result":{"content":[{"text":"failed"}]}}),&mut out).unwrap();
        let tool = &p.tools["t"];
        assert!(tool.input.contains("file") && tool.input.contains("offset"));
        assert_eq!(tool.output, "failed");
        assert_eq!(tool.state, ToolState::Failed);
    }
}
