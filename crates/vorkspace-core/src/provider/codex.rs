use super::*;

pub(super) mod context;
mod skills;

const REVIEW_CONFIG_RPC: &str = "native-review-settings";
const PLAN_INSTRUCTIONS: &str = concat!(
    "This is a planning turn. Inspect and propose a plan without changing files. ",
    "If you need a decision, use the synchronous tool named request_user_input and wait for its reply. ",
    "Do not use request_user_input_async for a decision. If you cannot wait, include the full question and choices in your reply. ",
    "A skipped or unanswered question is unresolved."
);
const TEAM_REVIEW_INSTRUCTIONS: &str = concat!(
    "This is a read-only team review in Vorkspace. Follow your assigned role and give a short report in plain Markdown. ",
    "Do not propose an implementation plan, edit files, start other work, send anything externally or contact other Bots. ",
    "When your assigned role calls for collecting a decision, use the synchronous tool named request_user_input and wait for its reply. ",
    "When the lead collects decisions, workers only report options and consequences. ",
    "Do not use request_user_input_async or another asynchronous message for a decision. ",
    "If a question is skipped or unanswered, mark it unresolved. Never substitute an earlier answer or an assumption."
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
        if v.get("method").is_none() && v["id"] == REVIEW_CONFIG_RPC {
            if std::mem::take(&mut self.reading_review_config) {
                // Never forward the configuration, credentials or diagnostic text.
                // Codex merges nested settings. An empty map would leave user
                // servers active, so disable each effective name individually.
                let servers = v["result"]["config"]["mcp_servers"].as_object()
                    .filter(|_| v["error"].is_null())
                    .ok_or("Codex could not verify the tool settings for this team review. No assignment was sent.")?;
                let overrides: serde_json::Map<_, _> = servers
                    .keys()
                    .map(|name| (name.clone(), json!({"enabled":false})))
                    .collect();
                self.codex_open_thread(Some(json!({"mcp_servers":overrides})), stdin)?;
            }
            return Ok(Some(Vec::new().into()));
        }
        // Ignore duplicate replies. Provider-initiated requests can reuse IDs
        // from our requests and carry a method.
        if v.get("method").is_none()
            && v["id"].as_u64().is_some_and(|id| {
                (id == 1 && self.initialized)
                    || (id == CODEX_THREAD_RPC
                        && (self.reading_review_config
                            || self.prompted
                            || self.opening_prompt.is_some()))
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

    fn codex_open_thread(
        &mut self,
        config: Option<Value>,
        stdin: &mut impl Write,
    ) -> Result<(), String> {
        let (policy, sandbox, sandbox_policy, reviewer) = self.codex_access();
        let instructions = if self.request.settings.team_review {
            TEAM_REVIEW_INSTRUCTIONS
        } else if self.request.settings.plan {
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
        if let Some(config) = config {
            params["config"] = config;
        }
        if let Some(roots) = &self.request.settings.filesystem_roots {
            params["runtimeWorkspaceRoots"] = json!(roots);
            if sandbox == "workspace-write" {
                // thread/start and thread/resume read this setting from
                // config. Only turn/start consumes the full sandboxPolicy.
                params["config"]["sandbox_workspace_write"] = json!({
                    "exclude_slash_tmp":true, "writable_roots":roots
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
                if self.request.settings.team_review {
                    self.reading_review_config = true;
                    write_json(
                        stdin,
                        json!({"id":REVIEW_CONFIG_RPC,"method":"config/read",
                        "params":{"includeLayers":false,"excludeOrigins":true,"cwd":self.request.cwd}}),
                    )?;
                } else {
                    self.codex_open_thread(None, stdin)?;
                }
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
        let review = self.request.settings.team_review;
        let plan = self.request.settings.plan || review;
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
                    "developer_instructions":plan.then_some(if review { TEAM_REVIEW_INSTRUCTIONS } else { PLAN_INSTRUCTIONS })
                }
            });
        } else if review {
            return Err(
                "Choose a model for this Codex Bot before starting the team review.".into(),
            );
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
        v: Value,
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
                plan.output = p["plan"].to_string();
                plan.bound_output();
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
                events.push(Event::Reasoning(p["delta"].as_str().unwrap_or("").into()));
                events.push(Event::Status("Thinking…".into()));
            }
            "item/started" | "item/completed" => {
                self.codex_tool(&p["item"], v["method"] == "item/completed", &mut events)
            }
            "thread/compacted" if self.active_compaction.is_some() => {
                self.compaction(None, ToolState::Completed, &mut events);
            }
            "item/commandExecution/outputDelta" => {
                return Ok(self.codex_output(p));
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
        Ok(events.into())
    }

    fn codex_usage(&mut self, p: &Value, events: &mut Vec<Event>) {
        let usage = &p["tokenUsage"];
        events.push(Event::Context {
            used: usage["last"]["totalTokens"].as_u64(),
            window: usage["modelContextWindow"].as_u64().filter(|w| *w > 0),
        });
        let total = usage["total"]["totalTokens"].as_u64().unwrap_or(0);
        if usage["last"].is_object() && (total == 0 || total != self.usage_total) {
            self.usage_total = total;
            let last = &usage["last"];
            self.metrics.input_tokens += last["inputTokens"].as_u64().unwrap_or(0);
            self.metrics.output_tokens += last["outputTokens"].as_u64().unwrap_or(0);
            self.metrics.cache_read_tokens += last["cachedInputTokens"].as_u64().unwrap_or(0);
            self.metrics.cache_write_tokens += last["cacheWriteInputTokens"].as_u64().unwrap_or(0);
            if (last.get("cachedInputTokens").is_some()
                || last.get("cacheWriteInputTokens").is_some())
                && self.metrics.input_tokens > 0
            {
                self.metrics.cache_hit_percent = Some(
                    self.metrics.cache_read_tokens as f64
                        / (self.metrics.input_tokens + self.metrics.cache_write_tokens) as f64
                        * 100.,
                );
            }
            if self.metrics.reported() {
                events.push(Event::Metrics(self.metrics));
            }
        }
    }

    fn codex_output(&mut self, p: &Value) -> DecodedFrame {
        let id = p["itemId"].as_str().unwrap_or("");
        let tool = self
            .tools
            .entry(id.into())
            .or_insert_with(|| ToolCall::new(id, "commandExecution"));
        let delta = p["delta"].as_str().unwrap_or("");
        self.tool_output
            .entry(id.into())
            .or_insert_with(|| output::OutputTail::from_output(std::mem::take(&mut tool.output)))
            .append(delta);
        DecodedFrame::ToolOutput {
            id: id.into(),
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
        if let Some(output) = self.tool_output.remove(id) {
            tool.output = output.snapshot();
        }
        Self::codex_tool_input(tool, item, name);
        if let Some(output) = item["aggregatedOutput"]
            .as_str()
            .or_else(|| item["output"].as_str())
        {
            tool.output = output.to_owned();
        } else if let Some(result) = item.get("result").or_else(|| item.get("agentsStates")) {
            tool.output = serde_json::to_string_pretty(result).unwrap_or_default();
        }
        tool.bound_output();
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
            let patches: Vec<_> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|change| {
                    let kind = change["kind"]["type"].as_str().or(change["kind"].as_str());
                    let diff = change["diff"].as_str()?;
                    let created = kind == Some("add");
                    // A new or deleted file arrives as its plain content.
                    let patch = if diff.contains("@@ ") {
                        diff.to_owned()
                    } else {
                        let sign = if kind == Some("delete") { '-' } else { '+' };
                        diff.lines()
                            .fold("@@ -1 +1 @@\n".to_owned(), |patch, line| {
                                format!("{patch}{sign}{line}\n")
                            })
                    };
                    Some((change["path"].as_str()?.to_owned(), patch, created))
                })
                .collect();
            if !patches.is_empty() {
                tool.display = Some(crate::tool::file_patches(patches));
            }
            let paths: Vec<_> = item["changes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|change| change["path"].as_str())
                .collect();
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
