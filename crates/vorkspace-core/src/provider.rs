//! Native provider transports with bounded process and network output.
//! Blocking work belongs to a worker; never call `run` from a render/input handler.
use crate::agent::{
    AccessMode, Approval, ConfigurationPatch, Control, Decision, Settings, TurnMetrics,
};
use crate::tool::{ToolCall, ToolState};
use crate::{process, transcript::snapshot_remainder};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::thread;
use std::time::{Duration, Instant};

mod commands;
pub use commands::{
    compact, discover_commands, is_native_command, native_invocation, native_prompt,
    prepare_prompt, supports_compact, NativeCommand, NativeSubcommand,
};
mod attachments;
mod claude;
mod codex;
mod compaction;
mod frames;
mod lifecycle;
mod limits;
mod omp;
mod output;
mod questions;
mod runner;
mod send;
mod transport;
pub use crate::cli::{resolve, resolve_auto};
pub use crate::kind::Kind;
pub(crate) use runner::catalog_for;
pub use runner::{run, run_session, run_with_controls, SessionStep};
use runner::{run_operation, Operation};

const TICK: Duration = Duration::from_millis(16);
const CODEX_THREAD_RPC: u64 = 2;
const CODEX_TURN_RPC: u64 = 3;

#[derive(Clone, Debug)]
pub struct Request {
    pub kind: Kind,
    pub binary: PathBuf,
    pub cwd: PathBuf,
    pub prompt: String,
    pub provider_id: Option<String>,
    pub model: Option<String>,
    pub settings: Settings,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Ready,
    Commands(Vec<NativeCommand>),
    InputAccepted(crate::agent::LiveInput),
    /// The CLI accepted a new message but is still writing the previous reply.
    InputDuringReply(crate::agent::LiveInput),
    InputStarted,
    InputFailed {
        uncertain: bool,
        id: String,
        error: String,
    },
    SessionId(String),
    TurnId(String),
    Model(String),
    Context {
        used: Option<u64>,
        window: Option<u64>,
        breakdown: Option<Box<crate::context::Breakdown>>,
    },
    Metrics(TurnMetrics),
    RequestUsage(crate::agent::usage::Meter),
    /// Claude reports lifetime counters for the whole session and separate
    /// main-loop counts for just this result. Never sum these two readings.
    ClaudeUsage {
        totals: Option<Vec<crate::agent::usage::Meter>>,
        turn: crate::agent::usage::Meter,
    },
    Approval(Approval),
    ApprovalResolved(String),
    Question(crate::agent::Question),
    QuestionResolved(String),
    BeginAssistant,
    Text(String),
    Reasoning(String),
    Tool(Box<ToolCall>),
    Status(String),
    UsageLimited(crate::limit::Limit),
    Interjection {
        text: String,
        custom_type: String,
        severity: Option<String>,
    },
    ConfigChanged(ConfigurationPatch),
    Done,
}

impl Event {
    pub fn is_receipt(&self) -> bool {
        matches!(
            self,
            Self::InputAccepted(_)
                | Self::InputDuringReply(_)
                | Self::InputFailed { .. }
                | Self::SessionId(_)
                | Self::TurnId(_)
        )
    }
}

pub fn input_uuid(id: &str) -> String {
    use sha2::{Digest, Sha256};
    uuid::Uuid::parse_str(id)
        .unwrap_or_else(|_| {
            let hash = Sha256::digest(id.as_bytes());
            uuid::Uuid::from_bytes(hash[..16].try_into().unwrap())
        })
        .to_string()
}

fn codex_error(error: &Value, fallback: &str) -> String {
    let message = error["message"].as_str().unwrap_or(fallback);
    if error["codexErrorInfo"] == "usageLimitExceeded" {
        format!("Usage limit reached: {message}")
    } else {
        message.into()
    }
}

fn encode_frame(value: &Value) -> Result<Vec<u8>, String> {
    let mut frame = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    frame.push(b'\n');
    Ok(frame)
}
fn write_json(out: &mut impl Write, value: Value) -> Result<(), String> {
    let frame = encode_frame(&value)?;
    drop(value);
    out.write_all(&frame)
        .and_then(|_| out.flush())
        .map_err(|e| e.to_string())
}

impl Request {
    /// Both Claude and omp accept this flag per extra working directory.
    fn add_shared_directories(&self, command: &mut Command) {
        let settings = &self.settings;
        if let Some(folders) = settings.filesystem_roots.as_ref() {
            for folder in folders {
                let path = std::path::Path::new(folder);
                if path.is_absolute() && self.cwd != path {
                    command.args(["--add-dir", folder]);
                }
            }
        }
    }

    fn apply_environment(&self, command: &mut Command, interactive: bool) {
        crate::shell_env::apply_gui_env(command);
        let operator = interactive && self.settings.bot.is_some();
        command.envs(self.settings.environment.iter().filter(|(key, _)| {
            if self.settings.filesystem_roots.is_some()
                && matches!(
                    key.as_str(),
                    "TMP" | "TEMP" | "TMPDIR" | "CLAUDE_CODE_TMPDIR"
                )
            {
                return false;
            }
            operator || !crate::shell_env::OPERATOR_ENV.contains(&key.as_str())
        }));
    }
}

enum DecodedFrame {
    Events(Vec<Event>),
    ToolOutput { id: String, bytes: usize },
}

impl From<Vec<Event>> for DecodedFrame {
    fn from(events: Vec<Event>) -> Self {
        Self::Events(events)
    }
}

struct ApprovalDetails<'a> {
    kind: &'a str,
    detail: String,
}

// Claude may suggest persistent settings or a mode change alongside a
// session rule. "Allow for this chat" must never write those back.
fn claude_session_rules(request: &Value) -> Vec<&Value> {
    if request["suppress_always_allow_rule"] == true || request["suppressAlwaysAllowRule"] == true {
        return Vec::new();
    }
    request["permission_suggestions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|update| {
            update["destination"] == "session"
                && update["type"] == "addRules"
                && update["behavior"] == "allow"
                && update["rules"].as_array().is_some_and(|rules| {
                    !rules.is_empty()
                        && rules.iter().all(|rule| {
                            rule["toolName"].is_string() && rule["toolName"] == request["tool_name"]
                        })
                })
        })
        .collect()
}

/// State machine is deliberately testable without spawning a provider.
struct Protocol {
    initialized: bool,
    codex_context: bool,
    prompted: bool,
    compact: bool,
    command_probe: bool,
    compact_confirmed: bool,
    active_turn: Option<String>,
    codex_summary: Option<(String, u64)>,
    interrupt_id: Option<String>,
    claude_prompt_sent: bool,
    claude_result_seen: bool,
    claude_suggestion: Option<String>,
    claude_usage_limit: Option<crate::limit::Limit>,
    claude_resume_at: Option<Instant>,
    input_ready: bool,
    opening_prompt: Option<Value>,
    pending_input: Option<send::PendingInput>,
    claude_inputs: claude::Inputs,
    claude_commands: HashMap<String, NativeCommand>,
    request: Request,
    emitted: HashMap<String, String>,
    claude_message: usize,
    begun: bool,
    done: bool,
    tools: HashMap<String, ToolCall>,
    tool_output: HashMap<String, output::OutputTail>,
    active_compaction: Option<String>,
    claude_background: std::collections::HashSet<String>,
    claude_pending: std::collections::HashSet<String>,
    /// Streaming tool id and its partial input JSON, by content block index.
    claude_tools: HashMap<u64, (String, String)>,
    text_key: Option<String>,
    approvals: HashMap<String, (Value, String, Value)>,
    metrics: TurnMetrics,
    usage_total: u64,
    omp: omp::State,
    probe: bool,
    catalog_result: Option<Value>,
    questions: HashMap<String, (Value, String, Value, crate::agent::Question)>,
    question_order: std::collections::VecDeque<String>,
    visible_question: Option<String>,
    async_question_items: std::collections::HashSet<String>,
    async_answers: HashMap<String, (Value, String, Value, crate::agent::Question)>,
}
impl Protocol {
    fn new(request: Request) -> Self {
        Self {
            request,
            initialized: false,
            codex_context: false,
            prompted: false,
            compact: false,
            command_probe: false,
            compact_confirmed: false,
            active_turn: None,
            codex_summary: None,
            interrupt_id: None,
            claude_prompt_sent: false,
            claude_result_seen: false,
            claude_suggestion: None,
            claude_usage_limit: None,
            claude_resume_at: None,
            input_ready: false,
            opening_prompt: None,
            pending_input: None,
            claude_inputs: Default::default(),
            claude_commands: Default::default(),
            emitted: HashMap::new(),
            claude_message: 0,
            begun: false,
            done: false,
            tools: HashMap::new(),
            tool_output: HashMap::new(),
            active_compaction: None,
            claude_background: Default::default(),
            claude_pending: Default::default(),
            claude_tools: HashMap::new(),
            text_key: None,
            approvals: HashMap::new(),
            metrics: TurnMetrics::default(),
            usage_total: 0,
            omp: Default::default(),
            probe: false,
            catalog_result: None,
            questions: HashMap::new(),
            question_order: Default::default(),
            visible_question: None,
            async_question_items: Default::default(),
            async_answers: HashMap::new(),
        }
    }
    fn text(&mut self, key: &str, text: &str, snapshot: bool, events: &mut Vec<Event>) {
        let already = match self.emitted.get_mut(key) {
            Some(text) => text,
            None => self.emitted.entry(key.to_owned()).or_default(),
        };
        let text = if snapshot {
            snapshot_remainder(already, text)
        } else {
            text
        };
        if text.is_empty() {
            return;
        }
        already.push_str(text);
        let text = text.to_owned();
        if self.text_key.as_deref() != Some(key) {
            events.push(Event::BeginAssistant);
            self.begun = true;
            self.text_key = Some(key.to_owned());
        }
        events.push(Event::Text(text));
    }
    fn decode_frame(&mut self, v: Value, stdin: &mut impl Write) -> Result<DecodedFrame, String> {
        if self.request.kind == Kind::Codex {
            if let Some(frame) = self.codex_intercept(&v, stdin)? {
                return Ok(frame);
            }
        }
        if self.request.kind == Kind::Claude {
            // Neither init variant may open an empty user turn during discovery.
            if self.command_probe {
                return self.claude_command_probe(&v);
            }
            if v["type"] == "control_cancel_request" {
                return Ok(self.claude_cancel(&v).into());
            }
            if v["type"] == "system"
                && matches!(v["subtype"].as_str(), Some("init" | "initialized"))
            {
                self.claude_prompt()?;
            }
            // Some Claude builds send assistant output before exposing
            // command lifecycle events. Initialization alone accepts no input.
            if self.prompted
                && v["parent_tool_use_id"].is_null()
                && matches!(
                    v["type"].as_str(),
                    Some("assistant" | "stream_event" | "control_request")
                )
            {
                self.input_ready = true;
            }
            self.claude_message_start(&v);
        }
        if let Some(events) = self.input_response(&v) {
            return Ok(events.into());
        }
        let mut started_turn = None;
        if self.request.kind == Kind::Codex {
            let start_reply = v["id"] == CODEX_TURN_RPC && v.get("method").is_none();
            if v["method"] == "turn/started" || start_reply {
                let turn = if start_reply {
                    &v["result"]["turn"]
                } else {
                    &v["params"]["turn"]
                };
                if let Some(id) = turn["id"].as_str() {
                    if self.active_turn.as_deref() != Some(id) {
                        started_turn = Some(id.to_owned());
                    }
                    self.active_turn = Some(id.into());
                }
            }
        }
        if self.request.kind == Kind::Omp && v["type"] == "agent_start" {
            self.input_ready = true;
        }
        let mut events = Vec::new();
        if let Some(id) = started_turn {
            events.push(Event::TurnId(id));
        }
        if self.request.kind == Kind::Claude && v["type"] == "system" {
            if v["status"] == "compacting" {
                self.compaction(None, ToolState::Running, &mut events);
            } else if v["subtype"]
                .as_str()
                .is_some_and(|subtype| subtype.starts_with("compact"))
            {
                self.compaction(None, ToolState::Completed, &mut events);
            }
        }
        if let Some(commands) = self.command_updates(&v) {
            events.push(Event::Commands(commands));
        }
        if self.request.kind == Kind::Codex {
            self.codex_async_questions(&v, &mut events, stdin)?;
        }
        if self.compact
            && self.request.kind == Kind::Claude
            && v["type"] == "system"
            && v["subtype"]
                .as_str()
                .is_some_and(|s| s.starts_with("compact"))
        {
            self.compact_confirmed = true;
        }
        match self.request.kind {
            Kind::Codex => {
                return self.codex_frame(v, events, stdin);
            }
            Kind::Claude => {
                return self.claude_frame(v, events, stdin);
            }
            Kind::Omp => events.extend(self.omp_frame(v, stdin)?),
            Kind::Unsupported => return Err("Unknown provider".into()),
        }
        Ok(events.into())
    }
    #[cfg(test)]
    fn frame(&mut self, value: Value, stdin: &mut impl Write) -> Result<Vec<Event>, String> {
        let decoded = self.decode_frame(value, stdin)?;
        if let Some(prompt) = self.opening_prompt.take() {
            self.prompted = true;
            write_json(stdin, prompt)?;
        }
        match decoded {
            DecodedFrame::Events(events) => Ok(events),
            DecodedFrame::ToolOutput { id, .. } => Ok(self
                .tool_snapshot(&id)
                .map(|call| Event::Tool(Box::new(call)))
                .into_iter()
                .collect()),
        }
    }
    fn tool_snapshot(&self, id: &str) -> Option<ToolCall> {
        let mut tool = self.tools.get(id)?.clone();
        if let Some(output) = self.tool_output.get(id) {
            tool.output = output.snapshot();
        }
        Some(tool)
    }

    fn approval(
        &mut self,
        wire: Value,
        request: Value,
        details: ApprovalDetails<'_>,
        stdin: &mut impl Write,
        events: &mut Vec<Event>,
    ) -> Result<(), String> {
        let ApprovalDetails { kind, detail } = details;
        let id = wire.to_string();
        let title = if kind == "claude" {
            format!("Allow {}?", request["tool_name"].as_str().unwrap_or("tool"))
        } else if kind.contains("fileChange") || kind == "applyPatchApproval" {
            "Allow file changes?".into()
        } else if kind.contains("permissions") {
            "Allow additional permissions for this turn?".into()
        } else {
            "Allow this command?".into()
        };
        let tool = request["itemId"].as_str().and_then(|id| self.tools.get(id));
        let mut detail = if detail.is_empty() {
            tool.map(|tool| tool.summary().1).unwrap_or_default()
        } else {
            detail
        };
        if self.request.kind == Kind::Codex {
            codex::approval_scope(&request, &mut detail);
        }
        if detail.is_empty() {
            detail = request
                .get("permissions")
                .and_then(|p| serde_json::to_string_pretty(p).ok())
                .unwrap_or_else(|| "The agent is requesting permission to continue.".into());
        }
        if let Some(tool) = tool {
            let streamed = self
                .tool_output
                .get(&tool.id)
                .map(output::OutputTail::snapshot);
            let output = streamed.as_deref().unwrap_or(&tool.output);
            if !output.is_empty() {
                detail.push_str("\n\n");
                detail.push_str(output);
            }
        }
        let mut can_remember = false;
        if kind == "claude" {
            for update in claude_session_rules(&request) {
                for rule in update["rules"].as_array().into_iter().flatten() {
                    let tool = &rule["toolName"];
                    let scope = match rule["ruleContent"].as_str().filter(|v| !v.is_empty()) {
                        Some(pattern) => format!("{tool} matching {pattern}"),
                        None => format!("all calls to {tool}"),
                    };
                    detail.push_str(&format!("\nAllow for this chat covers {scope}."));
                    can_remember = true;
                }
            }
        }
        self.approvals
            .insert(id.clone(), (wire, kind.into(), request));
        if self.request.settings.plan || self.request.settings.access == AccessMode::ReadOnly {
            self.respond(
                Control {
                    id,
                    decision: Decision::Deny,
                },
                stdin,
            )?;
            return Ok(());
        }
        let file_change = kind.contains("fileChange") || kind == "applyPatchApproval";
        let permissions = kind.contains("permissions");
        // A scoped Codex workspace already allows ordinary edits inside
        // the selected folders. An explicit expansion needs a decision.
        let unscoped_codex =
            self.request.kind == Kind::Codex && self.request.settings.filesystem_roots.is_none();
        if self.request.settings.access == AccessMode::FullAccess
            || (unscoped_codex
                && self.request.settings.access == AccessMode::AutoAcceptEdits
                && file_change)
            || (unscoped_codex
                && permissions
                && matches!(
                    self.request.settings.access,
                    AccessMode::Auto | AccessMode::AutoAcceptEdits
                ))
        {
            self.respond(
                Control {
                    id,
                    decision: Decision::Allow,
                },
                stdin,
            )?;
            return Ok(());
        }
        events.push(Event::Approval(Approval {
            id,
            title,
            detail,
            can_remember,
        }));
        Ok(())
    }
    fn respond(
        &mut self,
        control: Control,
        stdin: &mut impl Write,
    ) -> Result<Option<Event>, String> {
        // Publish the provider's current request state after processing the
        // control. Reattachment cannot rely on what the old view hid locally.
        if matches!(control.decision, Decision::KeepOpen) {
            return Ok(self
                .questions
                .get_mut(&control.id)
                .and_then(|(_, _, _, question)| {
                    question.auto_resolve_at.take()?;
                    Some(Event::Question(question.clone()))
                }));
        }
        if let Some((wire, kind, request, mut question)) = self.questions.remove(&control.id) {
            if self.visible_question.as_deref() == Some(control.id.as_str()) {
                self.visible_question = None;
            }
            if kind == "codex-async" {
                if let Decision::Answer(answers) = &control.decision {
                    let text = question
                        .items
                        .iter()
                        .zip(answers)
                        .filter(|(_, a)| !a.is_empty())
                        .map(|(q, a)| format!("{}\n{}", q.prompt, a.join("\n")))
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if !text.is_empty() && request["turnId"].as_str() == self.active_turn.as_deref()
                    {
                        question.auto_resolve_at = None;
                        let id = format!("native-answer-{}", crate::session::new_id());
                        write_json(
                            stdin,
                            json!({"id":id,"method":"turn/steer","params":{"threadId":request["threadId"],"expectedTurnId":request["turnId"],"input":[{"type":"text","text":text}]}}),
                        )?;
                        self.async_answers
                            .insert(id, (wire, kind, request, question));
                    }
                }
            } else {
                questions::respond(stdin, wire, &kind, &request, &question, control.decision)?;
            }
            return Ok(Some(Event::QuestionResolved(control.id)));
        }
        let Some((wire, kind, request)) = self.approvals.remove(&control.id) else {
            return Ok(None);
        };
        let allow = matches!(control.decision, Decision::Allow | Decision::Session);
        let session = matches!(control.decision, Decision::Session);
        if kind == "codex-mcp" {
            write_json(
                stdin,
                json!({"id":wire,"result":{"action":if allow {"accept"} else {"decline"},"content":if allow {request["nativeContent"].clone()} else {Value::Null},"_meta":null}}),
            )?;
        } else if kind == "omp" {
            write_json(
                stdin,
                if request["method"] == "select" {
                    json!({"type":"extension_ui_response","id":wire,"value":if allow {"Approve"} else {"Deny"}})
                } else {
                    json!({"type":"extension_ui_response","id":wire,"confirmed":allow,"cancelled":!allow})
                },
            )?;
        } else if kind == "claude" {
            let mut response = if allow {
                json!({"behavior":"allow","updatedInput":request["input"]})
            } else {
                json!({"behavior":"deny","message":"Denied by the user"})
            };
            if session && allow {
                let suggestions = claude_session_rules(&request);
                if !suggestions.is_empty() {
                    response["updatedPermissions"] = json!(suggestions);
                }
            }
            write_json(
                stdin,
                json!({"type":"control_response","response":{"subtype":"success","request_id":wire,"response":response}}),
            )?;
        } else {
            let result = if kind.contains("permissions") {
                json!({"permissions": if allow { request["permissions"].clone() } else { json!({}) }, "scope":if self.request.settings.access == AccessMode::FullAccess { "session" } else { "turn" }})
            } else if kind == "execCommandApproval" || kind == "applyPatchApproval" {
                json!({"decision":if !allow { "denied" } else if session { "approved_for_session" } else { "approved" }})
            } else {
                json!({"decision":if !allow { "decline" } else { "accept" }})
            };
            write_json(stdin, json!({"id":wire,"result":result}))?;
        }
        Ok(Some(Event::ApprovalResolved(control.id)))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod process_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn fixture(script: &str) -> (tempfile::TempDir, Request) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("provider");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let request = Request {
            kind: Kind::Codex,
            binary: path,
            cwd: tmp.path().into(),
            prompt: "hello".into(),
            provider_id: None,
            model: None,
            settings: Default::default(),
        };
        (tmp, request)
    }
    #[test]
    fn cancellation_reaps_child_and_descendant_promptly() {
        for kind in Kind::ALL {
            let (_tmp, mut request) =
                fixture("#!/bin/sh\nsleep 30 &\nprintf ready > ready\nwait\n");
            request.kind = kind;
            request.settings.access = AccessMode::ReadOnly;
            let ready = request.cwd.join("ready");
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let timer = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !ready.exists() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                let started = ready.exists();
                let stopped_at = Instant::now();
                stop.store(true, Ordering::Relaxed);
                (started, stopped_at)
            });
            assert_eq!(run(request, cancel, |_| Ok(())).unwrap_err(), "Stopped");
            let (started, stopped_at) = timer.join().unwrap();
            assert!(started, "{} fixture did not start", kind.label());
            assert!(
                stopped_at.elapsed() < Duration::from_secs(2),
                "{} cancellation must not wait on provider output",
                kind.label()
            );
        }
    }
    #[test]
    fn crash_preserves_coalesced_partial_text() {
        let (_tmp, request) = fixture(
            "#!/bin/sh\nIFS= read -r init\nprintf '%s\\n' '{\"method\":\"item/agentMessage/delta\",\"params\":{\"itemId\":\"a\",\"delta\":\"partial\"}}'\n",
        );
        let mut text = String::new();
        let result = run(request, Arc::new(AtomicBool::new(false)), |events| {
            for event in events {
                if let Event::Text(t) = event {
                    text.push_str(&t);
                }
            }
            Ok(())
        });
        assert!(result.unwrap_err().contains("exited"));
        assert_eq!(text, "partial");
    }

    #[test]
    fn explicit_controls_publish_resolutions_during_provider_progress() {
        let (_tmp, request) = fixture(
            r#"#!/usr/bin/env python3
import json, os, signal, sys, time
signal.alarm(10)
def send(value):
    print(json.dumps(value), flush=True)
def wait_for_observer(name):
    while not os.path.exists(name):
        time.sleep(0.005)
for line in sys.stdin:
    value = json.loads(line)
    if value.get('id') == 1:
        send({'id': 1, 'result': {}})
    elif value.get('id') == 2:
        send({'id': 2, 'result': {'thread': {'id': 'thread'}}})
    elif value.get('id') == 3:
        send({'method': 'turn/started', 'params': {'turn': {'id': 'turn'}}})
        send({'id': 'approval', 'method': 'item/commandExecution/requestApproval',
              'params': {'command': 'fixture command'}})
    elif value.get('id') == 'approval':
        assert value['result']['decision'] == 'accept'
        wait_for_observer('approval-resolved')
        send({'id': 'question', 'method': 'item/tool/requestUserInput',
              'params': {'questions': [{'id': 'name', 'question': 'Name?'}]}})
    elif value.get('id') == 'question':
        assert value['result']['answers']['name']['answers'] == ['Native']
        wait_for_observer('question-resolved')
        send({'method': 'turn/completed', 'params': {'turn': {'id': 'turn', 'status': 'completed'}}})
"#,
        );
        let directory = request.cwd.clone();
        let (controls, rx) = mpsc::channel();
        let mut observed = Vec::new();
        run_with_controls(
            request,
            Arc::new(AtomicBool::new(false)),
            Some(rx),
            |events| {
                for event in events {
                    match event {
                        Event::Approval(approval) => {
                            observed.push("approval");
                            controls
                                .send(Control {
                                    id: approval.id,
                                    decision: Decision::Allow,
                                })
                                .unwrap();
                        }
                        Event::ApprovalResolved(id) => {
                            assert_eq!(id, "\"approval\"");
                            observed.push("approval resolved");
                            std::fs::write(directory.join("approval-resolved"), b"").unwrap();
                        }
                        Event::Question(question) => {
                            observed.push("question");
                            controls
                                .send(Control {
                                    id: question.id,
                                    decision: Decision::Answer(vec![vec!["Native".into()]]),
                                })
                                .unwrap();
                        }
                        Event::QuestionResolved(id) => {
                            assert_eq!(id, "\"question\"");
                            observed.push("question resolved");
                            std::fs::write(directory.join("question-resolved"), b"").unwrap();
                        }
                        Event::Done => observed.push("done"),
                        _ => {}
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            observed,
            [
                "approval",
                "approval resolved",
                "question",
                "question resolved",
                "done"
            ]
        );
    }

    #[test]
    fn large_history_and_tool_frames_complete_the_turn() {
        let (_tmp, mut request) = fixture(
            r#"#!/usr/bin/env python3
import json, sys
payload = 'x' * (3 * 1024 * 1024) + 'end'
def send(value):
    print(json.dumps(value), flush=True)
for line in sys.stdin:
    value = json.loads(line)
    if value.get('id') == 1:
        send({'id': 1, 'result': {}})
    elif value.get('id') == 2:
        assert value['method'] == 'thread/resume'
        send({'id': 2, 'result': {'thread': {'id': 'large-thread', 'turns': [
            {'items': [{'id': 'history', 'type': 'agentMessage', 'text': payload}]}
        ]}}})
    elif value.get('id') == 3:
        send({'method': 'item/started', 'params': {'item': {
            'id': 'large-tool', 'type': 'commandExecution', 'command': 'large output', 'status': 'inProgress'
        }}})
        send({'method': 'item/completed', 'params': {'item': {
            'id': 'large-tool', 'type': 'commandExecution', 'status': 'completed', 'aggregatedOutput': payload
        }}})
        send({'method': 'item/agentMessage/delta', 'params': {'itemId': 'answer', 'delta': 'Complete'}})
        send({'method': 'turn/completed', 'params': {'turn': {'status': 'completed'}}})
"#,
        );
        request.provider_id = Some("large-thread".into());
        let mut text = String::new();
        let mut output = String::new();
        let mut done = false;
        run(request, Arc::new(AtomicBool::new(false)), |events| {
            for event in events {
                match event {
                    Event::Text(delta) => text.push_str(&delta),
                    Event::Tool(tool)
                        if tool.id == "large-tool" && tool.state == ToolState::Completed =>
                    {
                        output = tool.output;
                    }
                    Event::Done => done = true,
                    _ => {}
                }
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(text, "Complete");
        assert!(output.ends_with("end"));
        assert!(done);
    }

    #[test]
    fn malformed_provider_json_fails() {
        let (_tmp, request) = fixture("#!/bin/sh\nIFS= read -r init\nprintf '{invalid json\\n'\n");
        let error = run(request, Arc::new(AtomicBool::new(false)), |_| Ok(())).unwrap_err();
        assert!(error.starts_with("Invalid provider JSON:"), "{error}");
    }
}
