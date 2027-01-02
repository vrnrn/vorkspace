use super::*;
use crate::agent::usage::Meter;

pub(super) mod context;
mod skills;

/// App-server also writes structured startup logs to stderr. A warning about
/// an optional integration isn't the reason the process exited. Keep actual
/// errors and plain CLI output without copying the trace metadata into chat.
pub(super) fn exit_message(stderr: &str) -> String {
    let mut details = Vec::new();
    for line in stderr.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let text = match serde_json::from_str::<Value>(line) {
            Ok(log) if log["fields"].is_object() && log["level"].is_string() => {
                if !matches!(log["level"].as_str(), Some("ERROR" | "FATAL")) {
                    continue;
                }
                let fields = &log["fields"];
                [fields["message"].as_str(), fields["error"].as_str()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" — ")
            }
            _ => line.to_owned(),
        };
        if !text.is_empty() && details.last() != Some(&text) {
            details.push(text);
        }
    }
    let mut message = String::from("Codex exited before completing the turn.");
    if !details.is_empty() {
        message.push('\n');
        message.push_str(&crate::response::limit(&details.join("\n"), 800));
    }
    message
}

const PLAN_INSTRUCTIONS: &str = concat!(
    "This is a planning turn. Inspect and propose a plan without changing files. ",
    "If you need a decision, use the synchronous tool named request_user_input and wait for its reply. ",
    "Do not use request_user_input_async for a decision. If you cannot wait, include the full question and choices in your reply. ",
    "A skipped or unanswered question is unresolved."
);
impl Protocol {
    pub(super) fn codex_intercept(
        &mut self,
        v: &Value,
        stdin: &mut impl Write,
    ) -> Result<Option<DecodedFrame>, String> {
        // Codex requests its clock before thread/start may have replied.
        if v["method"] == "currentTime/read" && v.get("id").is_some() {
            write_json(
                stdin,
                json!({"id":v["id"],"result":{"currentTimeAt":crate::time::now_ms()/1000}}),
            )?;
            return Ok(Some(Vec::new().into()));
        }
        if self.command_probe {
            return self.codex_skill_frame(v, stdin).map(Some);
        }
        // Ignore duplicate replies. Provider-initiated requests can reuse IDs
        // from our requests and carry a method.
        if v.get("method").is_none()
            && v["id"].as_u64().is_some_and(|id| {
                (id == 1 && self.initialized)
                    || (id == CODEX_THREAD_RPC && (self.prompted || self.opening_prompt.is_some()))
            })
        {
            return Ok(Some(Vec::new().into()));
        }
        if let Some(id) = v["id"].as_str() {
            if let Some((wire, kind, request, question)) = self.async_answers.remove(id) {
                if let Some(error) = v.get("error").filter(|e| !e.is_null()) {
                    let message = codex_error(error, "Could not send your answer to Codex");
                    self.questions
                        .insert(question.id.clone(), (wire, kind, request, question.clone()));
                    self.visible_question = Some(question.id.clone());
                    return Ok(Some(
                        vec![Event::Status(message), Event::Question(question)].into(),
                    ));
                }
                // A submitted answer leaves the actionable set when its
                // steer is written. Only a rejection reopens the question.
                return Ok(Some(Vec::new().into()));
            }
            if id.starts_with("native-answer-") || id.starts_with("native-interrupt-") {
                return Ok(Some(Vec::new().into()));
            }
        }
        let params = &v["params"];
        let thread = params["threadId"]
            .as_str()
            .or_else(|| params["thread_id"].as_str())
            .or_else(|| params["thread"]["id"].as_str());
        // Native work can emit frames for a different thread on this transport.
        // Resolve RPC requests through the usual access checks; only project
        // notifications from the conversation this turn owns.
        if v.get("id").is_none()
            && thread.is_some()
            && thread != self.request.provider_id.as_deref()
        {
            return Ok(Some(Vec::new().into()));
        }
        Ok(None)
    }

    fn codex_open_thread(&mut self, stdin: &mut impl Write) -> Result<(), String> {
        let (policy, sandbox, sandbox_policy, reviewer) = self.codex_access();
        let instructions = if self.request.settings.plan {
            PLAN_INSTRUCTIONS
        } else {
            concat!(
                "You are the coding agent in Vorkspace. Use the available tools to inspect and work in the supplied cwd. ",
                "Inspect available files and command output yourself. Respect the selected access policy and request approval when required. ",
                "The request_user_input_async form expires when you finish. Only use it for optional feedback."
            )
        };
        let mut params = json!({"cwd":self.request.cwd,"approvalPolicy":policy,"sandbox":sandbox,"sandboxPolicy":sandbox_policy,"approvalsReviewer":reviewer,
                            "developerInstructions":instructions});
        if let Some(roots) = &self.request.settings.filesystem_roots {
            params["runtimeWorkspaceRoots"] = json!(roots);
            if sandbox == "workspace-write" {
                // thread/start and thread/resume read this setting from
                // config. Only turn/start consumes the full sandboxPolicy.
                params["config"]["sandbox_workspace_write"] = json!({
                    "writable_roots":roots
                });
            }
        }
        if let Some(model) = &self.request.model {
            params["model"] = model.clone().into();
        }
        if let Some(tier) = self
            .request
            .settings
            .service_tier
            .as_deref()
            .filter(|tier| *tier != "default")
        {
            params["serviceTier"] = tier.into();
        }
        let method = if let Some(id) = &self.request.provider_id {
            params["threadId"] = id.clone().into();
            // The app already owns its transcript. Resume the
            // provider context without serializing its history.
            params["excludeTurns"] = true.into();
            "thread/resume"
        } else {
            "thread/start"
        };
        write_json(
            stdin,
            json!({"id":CODEX_THREAD_RPC,"method":method,"params":params}),
        )
    }

    pub(super) fn codex_frame(
        &mut self,
        v: Value,
        events: Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<DecodedFrame, String> {
        if let Some(error) = v.get("error").filter(|e| !e.is_null()) {
            return Err(codex_error(error, "RPC request failed"));
        }
        match v["id"].as_u64() {
            Some(1) if v.get("result").is_some() => {
                if !self.initialized {
                    self.codex_context = context::supported(&v["result"]["userAgent"]);
                    write_json(stdin, json!({"method":"initialized"}))?;
                    self.initialized = true;
                }
                self.codex_open_thread(stdin)?;
            }
            Some(CODEX_THREAD_RPC) if v.get("result").is_some() => {
                return self.codex_start_turn(v, events, stdin);
            }
            _ => {}
        }
        self.codex_message(v, events, stdin)
    }

    fn codex_start_turn(
        &mut self,
        v: Value,
        mut events: Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<DecodedFrame, String> {
        let id = v["result"]["thread"]["id"]
            .as_str()
            .ok_or("Codex returned no thread id")?;
        if self
            .request
            .provider_id
            .as_deref()
            .is_some_and(|saved| saved != id)
        {
            return Err("Codex returned a different thread. The saved session was kept.".into());
        }
        self.request.provider_id = Some(id.into());
        events.push(Event::SessionId(id.into()));
        if let Some(model) = v["result"]["model"].as_str() {
            events.push(Event::Model(model.into()));
        }
        if self.compact {
            self.opening_prompt = Some(
                json!({"id":CODEX_TURN_RPC,"method":"thread/compact/start","params":{"threadId":id}}),
            );
            return Ok(events.into());
        }
        if self.request.settings.codex_review {
            let settings = &self.request.settings;
            if settings.bot.is_some()
                || settings.plan
                || settings.internal_message
                || !settings.attachments.is_empty()
                || !settings.codex_skills.is_empty()
            {
                return Err(
                    "Start a review in a session without Plan, attachments or skills.".into(),
                );
            }
            let instructions = crate::composer::consume_command(&self.request.prompt, "review")
                .ok_or("Missing Codex review command")?;
            let target = if instructions.is_empty() {
                json!({"type":"uncommittedChanges"})
            } else {
                json!({"type":"custom","instructions":instructions})
            };
            self.opening_prompt = Some(json!({
                "id":CODEX_TURN_RPC,"method":"review/start",
                "params":{"threadId":id,"delivery":"inline","target":target}
            }));
            return Ok(events.into());
        }
        let (policy, _, sandbox, reviewer) = self.codex_access();
        let mut input = self.request.content().codex_input();
        input.extend(
            self.request
                .settings
                .codex_skills
                .iter()
                .map(|(name, path)| json!({"type":"skill","name":name,"path":path})),
        );
        let mut params = json!({"threadId":id,"input":input,
                            "approvalPolicy":policy,"sandboxPolicy":sandbox,"approvalsReviewer":reviewer});
        if let Some(roots) = &self.request.settings.filesystem_roots {
            params["runtimeWorkspaceRoots"] = json!(roots);
        }
        if self.codex_context {
            let settings = &self.request.settings;
            context::route(
                &mut params,
                settings,
                settings.internal_message,
                settings.codex_context_bytes,
            );
        }
        if let Some(effort) = &self.request.settings.effort {
            params["effort"] = effort.clone().into();
        }
        if self.request.settings.fast {
            params["serviceTier"] = "fast".into();
        }
        if let Some(tier) = self
            .request
            .settings
            .service_tier
            .as_deref()
            .filter(|tier| *tier != "default")
        {
            params["serviceTier"] = tier.into();
        }
        // In Codex, Plan collaboration marks native user questions as
        // blocking. Override the mode on this turn only. The user’s Plan
        // preference and ordinary Bot turns keep their existing behavior.
        let plan = self.request.settings.plan;
        if plan {
            params["sandboxPolicy"] = json!({"type":"readOnly"});
            params["approvalPolicy"] = "never".into();
        }
        if let Some(model) = self
            .request
            .model
            .as_deref()
            .filter(|model| !model.trim().is_empty())
            .or_else(|| {
                v["result"]["model"]
                    .as_str()
                    .filter(|model| !model.trim().is_empty())
            })
        {
            params["collaborationMode"] = json!({
                "mode": if plan { "plan" } else { "default" },
                "settings":{
                    "model":model,
                    "reasoning_effort":self.request.settings.effort,
                    "developer_instructions":plan.then_some(PLAN_INSTRUCTIONS)
                }
            });
        }
        if let Some(model) = &self.request.model {
            params["model"] = model.clone().into();
        }
        self.opening_prompt =
            Some(json!({"id":CODEX_TURN_RPC,"method":"turn/start","params":params}));

        self.codex_message(v, events, stdin)
    }

    fn codex_message(
        &mut self,
        mut v: Value,
        mut events: Vec<Event>,
        stdin: &mut impl Write,
    ) -> Result<DecodedFrame, String> {
        let p = &v["params"];
        match v["method"].as_str().unwrap_or("") {
            "turn/plan/updated" => {
                let turn = p["turnId"]
                    .as_str()
                    .or(self.active_turn.as_deref())
                    .unwrap_or("turn");
                let mut plan = ToolCall::new(&format!("plan:{turn}"), "update_plan");
                plan.state = ToolState::Completed;
                plan.set_output(p["plan"].to_string());
                events.push(Event::Tool(Box::new(plan)));
            }
            "thread/tokenUsage/updated" => {
                self.codex_usage(p, &mut events);
            }
            "item/completed" if p["item"]["type"] == "enteredReviewMode" => {
                events.push(Event::Status("Reviewing changes…".into()));
            }
            "item/completed" if p["item"]["type"] == "exitedReviewMode" => {
                // Codex can also repeat this report as a separate agentMessage.
                // Earlier versions only send the completed review item.
                let review = p["item"]["review"].as_str().unwrap_or("");
                self.text("codex-review", review, true, &mut events);
            }
            "item/completed" if p["item"]["type"] == "plan" => {
                self.codex_plan(&p["item"], &mut events);
            }
            "item/agentMessage/delta" => {
                self.text(
                    p["itemId"].as_str().unwrap_or("assistant"),
                    p["delta"].as_str().unwrap_or(""),
                    false,
                    &mut events,
                );
            }
            "item/completed" if p["item"]["type"] == "agentMessage" => {
                let text = p["item"]["text"].as_str().unwrap_or("");
                if !self
                    .emitted
                    .get("codex-review")
                    .is_some_and(|review| review == text)
                {
                    self.text(
                        p["item"]["id"].as_str().unwrap_or("assistant"),
                        text,
                        true,
                        &mut events,
                    );
                }
            }
            "item/started" if p["item"]["type"] == "agentMessage" => {}
            "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                self.codex_summary_delta(p, &mut events);
                events.push(Event::Status("Thinking…".into()));
            }
            "item/started" | "item/completed" => {
                self.codex_tool(&p["item"], v["method"] == "item/completed", &mut events)
            }
            "thread/compacted" if self.active_compaction.is_some() => {
                self.compaction(None, ToolState::Completed, &mut events);
            }
            "item/commandExecution/outputDelta" => {
                return Ok(self.codex_output(&mut v["params"]));
            }
            "turn/completed" | "turn/aborted" => {
                self.codex_completed(&v, p, &mut events)?;
            }
            "error" if p["willRetry"] != true => {
                return Err(codex_error(&p["error"], "Codex stream error"));
            }
            "error" => {
                events.push(Event::Status(codex_error(
                    &p["error"],
                    "Codex is reconnecting…",
                )));
            }
            "mcpServer/elicitation/request" => {
                self.codex_elicitation(v["id"].clone(), p.clone(), &mut events, stdin)?
            }
            "item/tool/requestUserInput" => {
                self.question(v["id"].clone(), "codex", p.clone(), &mut events, stdin)?
            }
            method
                if v.get("id").is_some()
                    && (method.ends_with("/requestApproval")
                        || matches!(method, "execCommandApproval" | "applyPatchApproval")) =>
            {
                let detail = p["command"].as_str().unwrap_or_default().to_owned();
                self.approval(
                    v["id"].clone(),
                    p.clone(),
                    ApprovalDetails {
                        kind: method,
                        detail,
                    },
                    stdin,
                    &mut events,
                )?;
            }
            method if v.get("id").is_some() && !method.is_empty() => {
                // No approval UX in this gate: resolve every server request promptly.
                write_json(
                    stdin,
                    json!({"id":v["id"],"error":{"code":-32601,"message":format!("Unsupported method: {method}")}}),
                )?;
                events.push(Event::Status(format!(
                    "Unsupported Codex request: {method}"
                )));
            }
            _ => {}
        }
        if self.codex_summary.is_some()
            && events
                .iter()
                .any(|event| matches!(event, Event::Text(_) | Event::Tool(_)))
        {
            self.codex_summary = None;
        }
        Ok(events.into())
    }

    fn codex_summary_delta(&mut self, p: &Value, events: &mut Vec<Event>) {
        let Some(delta) = p["delta"].as_str().filter(|text| !text.is_empty()) else {
            return;
        };
        // Summary indexes restart for each item. Separate adjacent headings
        // on their first text so empty parts add no blank rows.
        if let (Some(item), Some(index)) = (p["itemId"].as_str(), p["summaryIndex"].as_u64()) {
            let last = self.codex_summary.as_ref().map(|(id, i)| (id.as_str(), *i));
            if last != Some((item, index)) {
                if last.is_some() {
                    events.push(Event::Reasoning("\n\n".into()));
                }
                self.codex_summary = Some((item.to_owned(), index));
            }
        }
        events.push(Event::Reasoning(delta.into()));
    }

    fn codex_breakdown(last: &Value, meter: &Meter) -> Option<Box<crate::context::Breakdown>> {
        let total = last["totalTokens"].as_u64()?;
        // A partial update can supply the context total without the details.
        last["inputTokens"].as_u64()?;
        last["outputTokens"].as_u64()?;
        let reasoning = last["reasoningOutputTokens"].as_u64().unwrap_or(0);
        let [fresh, cached, written, output] = meter.tokens;
        crate::context::Breakdown::from_counts(
            total,
            &[
                (
                    if cached > 0 {
                        "Uncached input"
                    } else {
                        "Input"
                    },
                    fresh,
                ),
                ("Cached input", cached),
                ("Cache writes", written),
                ("Output", output.checked_sub(reasoning)?),
                ("Reasoning", reasoning),
            ],
        )
    }

    fn codex_usage(&mut self, p: &Value, events: &mut Vec<Event>) {
        // Resuming a thread replays its previous turn's last request. Until
        // the new turn starts this restores context only. A late replay
        // must not overwrite the new reading or add to the bill.
        if self
            .active_turn
            .as_deref()
            .is_some_and(|turn| p["turnId"] != turn)
        {
            return;
        }
        let usage = &p["tokenUsage"];
        let last = &usage["last"];
        let meter = Meter::codex(last);
        events.push(Event::Context {
            breakdown: meter.as_ref().and_then(|m| Self::codex_breakdown(last, m)),
            used: last["totalTokens"].as_u64(),
            window: usage["modelContextWindow"].as_u64().filter(|w| *w > 0),
        });
        let (Some(_), Some(meter)) = (&self.active_turn, meter) else {
            return;
        };
        let total = usage["total"]["totalTokens"].as_u64().unwrap_or(0);
        if total != 0 && total == self.usage_total {
            return;
        }
        self.usage_total = total;

        // Codex includes reads in its input metric. Use the same disjoint
        // buckets as pricing so writes count once in the cache hit rate.
        let [fresh, read, write, output] = meter.tokens;
        let metrics = &mut self.metrics;
        metrics.input_tokens = metrics.input_tokens.saturating_add(fresh + read);
        metrics.output_tokens = metrics.output_tokens.saturating_add(output);
        metrics.cache_read_tokens = metrics.cache_read_tokens.saturating_add(read);
        metrics.cache_write_tokens = metrics.cache_write_tokens.saturating_add(write);
        let prompt = metrics.input_tokens as f64 + metrics.cache_write_tokens as f64;
        if prompt > 0.
            && (metrics.cache_hit_percent.is_some()
                || last.get("cachedInputTokens").is_some()
                || last.get("cacheWriteInputTokens").is_some())
        {
            metrics.cache_hit_percent = Some(metrics.cache_read_tokens as f64 / prompt * 100.);
        }
        events.push(Event::RequestUsage(meter));
        events.push(Event::Metrics(*metrics));
    }

    fn codex_output(&mut self, p: &mut Value) -> DecodedFrame {
        let id = match p.get_mut("itemId") {
            Some(Value::String(id)) => std::mem::take(id),
            _ => String::new(),
        };
        let delta = p["delta"].as_str().unwrap_or("");
        if let Some(tail) = self.tool_output.get_mut(&id) {
            tail.append(delta);
        } else {
            let tool = self
                .tools
                .entry(id.clone())
                .or_insert_with(|| ToolCall::new(&id, "commandExecution"));
            let mut tail = output::OutputTail::from_output(std::mem::take(&mut tool.output));
            tail.append(delta);
            self.tool_output.insert(id.clone(), tail);
        }
        DecodedFrame::ToolOutput {
            id,
            bytes: delta.len(),
        }
    }

    // In Plan mode the final answer can arrive as a plan, separate from
    // both agent messages and the progress checklist. Codex can revise the
    // text while streaming, so only the completed item is authoritative.
    fn codex_plan(&mut self, item: &Value, events: &mut Vec<Event>) {
        let Some(text) = item["text"].as_str().filter(|s| !s.trim().is_empty()) else {
            return;
        };
        let id = item["id"].as_str().unwrap_or("codex-plan");
        if !self.emitted.contains_key(id) {
            self.text(id, text, true, events);
        }
    }

    fn codex_completed(
        &mut self,
        v: &Value,
        p: &Value,
        events: &mut Vec<Event>,
    ) -> Result<(), String> {
        let status = p["turn"]["status"].as_str().unwrap_or("completed");
        if status == "failed" {
            return Err(codex_error(&p["turn"]["error"], "Codex turn failed"));
        }
        let interrupted = matches!(status, "interrupted" | "cancelled" | "canceled")
            || v["method"] == "turn/aborted";
        for item in p["turn"]["items"].as_array().into_iter().flatten() {
            if interrupted && item["type"] == "contextCompaction" {
                // An aborted turn can include its unfinished
                // compaction item in the final snapshot.
                continue;
            }
            if !interrupted && item["type"] == "plan" {
                self.codex_plan(item, events);
            } else {
                self.codex_tool(item, true, events);
            }
        }
        if interrupted {
            for (id, output) in self.tool_output.drain() {
                if let Some(tool) = self.tools.get_mut(&id) {
                    tool.output = output.snapshot();
                }
            }
            for tool in self
                .tools
                .values_mut()
                .filter(|tool| tool.state == ToolState::Running)
            {
                tool.state = ToolState::Cancelled;
                events.push(Event::Tool(Box::new(tool.clone())));
            }
        }
        if !interrupted {
            self.retain_open_codex_questions(events);
        }
        events.push(Event::Done);
        self.done = true;

        Ok(())
    }

    pub(super) fn codex_tool(&mut self, item: &Value, completed: bool, events: &mut Vec<Event>) {
        let name = item["type"].as_str().unwrap_or("");
        if name == "contextCompaction" {
            self.compaction(
                item["id"].as_str(),
                if completed {
                    ToolState::Completed
                } else {
                    ToolState::Running
                },
                events,
            );
            return;
        }
        if !matches!(
            name,
            "commandExecution"
                | "fileChange"
                | "mcpToolCall"
                | "webSearch"
                | "dynamicToolCall"
                | "collabAgentToolCall"
                | "subAgentActivity"
        ) {
            return;
        }
        let Some(id) = item["id"].as_str() else {
            return;
        };
        let tool = self
            .tools
            .entry(id.into())
            .or_insert_with(|| ToolCall::new(id, name));
        tool.name = item["tool"].as_str().unwrap_or(name).to_owned();
        if name == "mcpToolCall" {
            tool.name = format!("{}:{}", item["server"].as_str().unwrap_or("mcp"), tool.name);
        }
        let streamed = self.tool_output.remove(id);
        Self::codex_tool_input(tool, item, name);
        if let Some(output) = item["aggregatedOutput"]
            .as_str()
            .or_else(|| item["output"].as_str())
        {
            tool.set_output(output);
        } else if let Some(result) = item.get("result").or_else(|| item.get("agentsStates")) {
            tool.set_output(serde_json::to_string_pretty(result).unwrap_or_default());
        } else if let Some(output) = streamed {
            tool.output = output.snapshot();
        }
        tool.state = match item["status"].as_str().unwrap_or(if completed {
            "completed"
        } else {
            "inProgress"
        }) {
            "completed" => ToolState::Completed,
            "failed" | "declined" => ToolState::Failed,
            "cancelled" | "canceled" | "interrupted" | "aborted" => ToolState::Cancelled,
            _ => ToolState::Running,
        };
        if item["exitCode"].as_i64().is_some_and(|code| code != 0) {
            tool.state = ToolState::Failed;
        }
        events.push(Event::Tool(Box::new(tool.clone())));
    }

    fn codex_tool_input(tool: &mut ToolCall, item: &Value, name: &str) {
        if name == "commandExecution" {
            // Keep argv and parsed provider metadata intact. Presentation unwraps
            // recognized launchers without changing the recorded execution.
            let previous = serde_json::from_str::<Value>(&tool.input).ok();
            let mut input = previous
                .filter(Value::is_object)
                .unwrap_or_else(|| json!({}));
            for field in [
                "command",
                "commandActions",
                "parsed_cmd",
                "parsedCmd",
                "cwd",
                "exitCode",
                "durationMs",
            ] {
                if let Some(value) = item.get(field) {
                    input[field] = value.clone();
                }
            }
            tool.input = input.to_string();
        } else if name == "fileChange" {
            // The arguments keep only the affected paths. Their patches are
            // bounded, unlike the provider's copy of every edited file.
            let mut patches = crate::tool::FilePatches::default();
            let mut paths = Vec::new();
            for change in item["changes"].as_array().into_iter().flatten() {
                let Some(path) = change["path"].as_str() else {
                    continue;
                };
                paths.push(path);
                let Some(diff) = change["diff"].as_str() else {
                    continue;
                };
                let kind = change["kind"]["type"].as_str().or(change["kind"].as_str());
                patches.add(path, kind == Some("add"), |out| {
                    // Added and deleted files carry plain content, which can
                    // itself be a patch or contain a hunk marker.
                    if !matches!(kind, Some("add" | "delete")) && diff.contains("@@ ") {
                        return out.write_str(diff);
                    }
                    let sign = if kind == Some("delete") { '-' } else { '+' };
                    out.write_str("@@ -1 +1 @@\n")?;
                    for line in diff.lines() {
                        writeln!(out, "{sign}{line}")?;
                    }
                    Ok(())
                });
            }
            if let Some(display) = patches.finish() {
                tool.display = Some(display);
            }
            let mut input = json!({"path": paths.first().copied().unwrap_or("Files")});
            if paths.len() > 1 {
                input["paths"] = json!(paths);
            }
            tool.input = input.to_string();
        } else if matches!(name, "collabAgentToolCall" | "subAgentActivity") {
            tool.input = item["description"]
                .as_str()
                .or_else(|| item["prompt"].as_str())
                .unwrap_or_default()
                .to_owned();
        } else {
            tool.input = item["command"]
                .as_str()
                .or_else(|| item["query"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    serde_json::to_string_pretty(&item["arguments"]).unwrap_or_default()
                });
        }
    }
}

/// Display the requested scope even when the provider also supplied a
/// justification or a command. Leave the wire request unchanged for respond.
pub(super) fn approval_scope(params: &Value, detail: &mut String) {
    let mut add = |line: String| {
        if !detail.is_empty() {
            detail.push('\n');
        }
        detail.push_str(&line);
    };
    if let Some(reason) = params["reason"]
        .as_str()
        .filter(|s| !s.is_empty() && params["command"].as_str() != Some(*s))
    {
        add(reason.to_owned());
    }
    if let Some(path) = params["grantRoot"].as_str().filter(|path| !path.is_empty()) {
        add(format!("Allow changes under {path}"));
    }
    for (key, label) in [
        ("networkApprovalContext", "Network access"),
        ("permissions", "Requested permissions"),
        ("additionalPermissions", "Additional permissions"),
    ] {
        let value = &params[key];
        if value.is_null() {
            continue;
        }
        // Keep unfamiliar capabilities visible too. A partial description
        // would hide what the provider receives.
        let mut rest = value.clone();
        if let Some(object) = rest.as_object_mut() {
            if let Some(paths) = object.get_mut("fileSystem").and_then(Value::as_object_mut) {
                for (field, label) in [("read", "Read"), ("write", "Write")] {
                    if let Some(grants) = paths
                        .get(field)
                        .and_then(Value::as_array)
                        .filter(|grants| grants.iter().all(Value::is_string))
                    {
                        for path in grants {
                            add(format!("{label}   {path}"));
                        }
                        paths.remove(field);
                    }
                }
                if paths.is_empty() {
                    object.remove("fileSystem");
                }
            }
            if let Some(network) = object
                .get_mut("network")
                .and_then(Value::as_object_mut)
                .filter(|network| network.get("enabled").and_then(Value::as_bool) == Some(true))
            {
                add("Network access".to_owned());
                network.remove("enabled");
                if network.is_empty() {
                    object.remove("network");
                }
            }
            if key == "networkApprovalContext" && object.get("host").is_some_and(Value::is_string) {
                let host = object.remove("host").unwrap();
                let protocol = object.remove("protocol").filter(|v| !v.is_null());
                add(match protocol {
                    Some(protocol) => format!("Connect to {host} over {protocol}"),
                    None => format!("Connect to {host}"),
                });
            }
            if object.is_empty() {
                continue;
            }
        }
        add(format!("{label}   {rest}"));
    }
}
