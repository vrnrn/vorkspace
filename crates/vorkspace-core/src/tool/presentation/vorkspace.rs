//! Captions for the app's exact authenticated MCP tool names. Other servers
//! and unqualified lookalikes retain the ordinary provider presentation.
use super::{inputs, number, string, ToolCall, ToolPresentation, ToolState, Value};

enum AppTool {
    List,
    Create,
    Send,
    Ask,
    App,
    Work(&'static str, &'static str),
}

fn app_tool(name: &str) -> Option<AppTool> {
    let name = name
        .strip_prefix("vorkspace_visual:")
        .or_else(|| name.strip_prefix("mcp__vorkspace_visual__"))?;
    Some(match name {
        "bots_list" => AppTool::List,
        "bots_create" => AppTool::Create,
        "bots_send" => AppTool::Send,
        "user_ask" => AppTool::Ask,
        "app_read" | "app_action" => AppTool::App,
        "tasks_create" => AppTool::Work("Create task", "Task"),
        "tasks_update" => AppTool::Work("Update task", "Task"),
        "tasks_log" => AppTool::Work("Log work", "Task"),
        "tasks_list" => AppTool::Work("List", "Tasks"),
        "tasks_read" => AppTool::Work("Read task", "Task"),
        "epics_create" => AppTool::Work("Create epic", "Epic"),
        "epics_update" => AppTool::Work("Update epic", "Epic"),
        "epics_list" => AppTool::Work("List", "Epics"),
        "sessions_start" => AppTool::Work("Start session", "Session"),
        "sessions_list" => AppTool::Work("List", "Sessions"),
        "sessions_read" => AppTool::Work("Read session", "Session"),
        "sessions_stop" => AppTool::Work("Stop session", "Session"),
        "sessions_send" => AppTool::Work("Continue session", "Session"),
        _ => return None,
    })
}

// Keep the caption independent of document bodies, memory and instructions.
// The original arguments and reply remain available in the expanded call.
fn app_caption(action: Option<&str>) -> (&'static str, &'static str) {
    match action {
        Some("home.add_item") => ("Add", "Action item"),
        Some("models.list") => ("List", "Models"),
        Some("workspace.list") => ("List", "Open panes"),
        Some("workspace.open") => ("Open", "Pane"),
        Some("workspace.focus") => ("Focus", "Pane"),
        Some("workspace.close") => ("Close", "Pane"),
        Some("workspace.move") => ("Move", "Pane"),
        Some("workspace.detach") => ("Detach", "Pane"),
        Some("workspace.reorder") => ("Reorder", "Tabs"),
        Some("workspace.resize") => ("Resize", "Pane"),
        Some("folders.list") => ("List", "Session folders"),
        Some("folders.move") => ("Move", "Session"),
        Some("artifacts.list") => ("List", "Documents"),
        Some("artifacts.read") => ("Read", "Document"),
        Some("artifacts.write") => ("Save", "Document"),
        Some("soul.read") => ("Read", "Bot instructions"),
        Some("soul.update") => ("Update", "Bot instructions"),
        Some("memory.read") => ("Read", "Memory"),
        Some("memory.search") => ("Search", "Memory"),
        Some("memory.add") => ("Add", "Memory"),
        Some("memory.replace") => ("Update", "Memory"),
        Some("memory.remove") => ("Remove", "Memory"),
        Some("habits.list") => ("List", "Habits"),
        Some("habits.add") => ("Create", "Habit"),
        Some("habits.update") => ("Update", "Habit"),
        Some("habits.run") => ("Run", "Habit"),
        Some("habits.remove") => ("Remove", "Habit"),
        Some("chat.card") => ("Show", "Chat card"),
        _ => ("Vorkspace", "App"),
    }
}

fn caption(text: &str, limit: usize) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return None;
    }
    Some(match line.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    })
}

/// The MCP transport may wrap the app response in text content or expose it
/// directly. Only a successful app result can improve a recipient's caption.
fn result(value: &Value, depth: usize) -> Option<Value> {
    if depth > 3 || value["isError"] == true || value["ok"] == false {
        return None;
    }
    if value["ok"] == true && value["result"].is_object() {
        return Some(value["result"].clone());
    }
    if let Some(found) = value
        .get("structuredContent")
        .and_then(|value| result(value, depth + 1))
    {
        return Some(found);
    }
    value["content"].as_array()?.iter().find_map(|item| {
        if item["type"] != "text" {
            return None;
        }
        let text = item["text"].as_str()?;
        if text.len() > crate::tool::OUTPUT_LIMIT {
            return None;
        }
        let decoded = serde_json::from_str::<Value>(text).ok()?;
        result(&decoded, depth + 1)
    })
}

pub(super) fn present(call: &ToolCall, input: &Value) -> Option<ToolPresentation> {
    let tool = app_tool(&call.name)?;
    let mut records = Vec::new();
    inputs(input, 0, &mut records);
    let field = |key: &str| records.iter().find_map(|value| string(value, &[key]));
    let completed =
        if call.state == ToolState::Completed && call.output.len() <= crate::tool::OUTPUT_LIMIT {
            serde_json::from_str::<Value>(&call.output)
                .ok()
                .and_then(|value| result(&value, 0))
        } else {
            None
        };
    let (action, target) = match tool {
        AppTool::List => (
            "List",
            completed
                .as_ref()
                .and_then(|value| value["bots"].as_array())
                .map(|bots| format!("Bots · {} found", bots.len()))
                .unwrap_or_else(|| "Bots".into()),
        ),
        AppTool::Create => (
            if completed.as_ref().is_some_and(|result| {
                result["id"].is_string() && !result["pending"].as_bool().unwrap_or(false)
            }) {
                "Create Bot"
            } else {
                "Propose hire"
            },
            completed
                .as_ref()
                .and_then(|value| string(value, &["name"]))
                .or_else(|| field("name"))
                .and_then(|name| caption(&name, 80))
                .unwrap_or_else(|| "…".into()),
        ),
        AppTool::Send => (
            "Message",
            completed
                .as_ref()
                .and_then(|value| string(&value["to"], &["name"]))
                .or_else(|| field("to"))
                .and_then(|name| caption(&name, 80))
                .unwrap_or_else(|| "Bot".into()),
        ),
        AppTool::App => {
            let (action, target) = app_caption(field("action").as_deref());
            (action, target.into())
        }
        AppTool::Work(action, subject) => {
            let target = field("title")
                .or_else(|| field("id"))
                .or_else(|| field("ticket"))
                .and_then(|name| caption(&name, 100))
                .or_else(|| {
                    records
                        .iter()
                        .find_map(|value| number(value, &["id"]))
                        .map(|id| format!("#{id}"))
                })
                .unwrap_or_else(|| subject.to_owned());
            (action, target)
        }
        AppTool::Ask => (
            "Ask you",
            field("question")
                .and_then(|question| caption(&question, 180))
                .unwrap_or_else(|| "…".into()),
        ),
    };
    Some(ToolPresentation {
        action: action.into(),
        target,
        file_path: None,
        start_line: None,
        command: None,
        description: None,
        steps: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tool::ToolDetail;
    use serde_json::json;

    fn call(name: &str, input: Value) -> ToolCall {
        let mut tool = ToolCall::new("native-call", name);
        tool.input = serde_json::to_string_pretty(&input).unwrap();
        tool
    }

    fn mcp_result(value: Value) -> String {
        json!({"_meta":null,"content":[{"type":"text","text":value.to_string()}],"structuredContent":null}).to_string()
    }

    #[test]
    fn codex_native_app_tools_have_friendly_targets_without_changing_expandable_evidence() {
        let mut create = call(
            "vorkspace_visual:bots_create",
            json!({"name":"Patch","reason":"Ongoing reviews","specialty":"Python diff parsing"}),
        );
        create.state = ToolState::Completed;
        create.output = mcp_result(
            json!({"ok":true,"requestId":"create","result":{"proposalId":"opaque","pending":true}}),
        );
        let original = create.clone();
        assert_eq!(create.summary(), ("Propose hire".into(), "Patch".into()));
        assert_eq!(create, original);
        let Some(ToolDetail::Call { input, output }) = create.detail() else {
            panic!("full call details must remain expandable")
        };
        assert_eq!(
            input,
            "name: Patch\nreason: Ongoing reviews\nspecialty: Python diff parsing"
        );
        assert_eq!(output, original.output);
        // Preserve the meaning of already-completed legacy calls.
        create.output = mcp_result(json!({"ok":true,"result":{"id":"existing","name":"Patch"}}));
        assert_eq!(create.summary(), ("Create Bot".into(), "Patch".into()));
        let mut send = call(
            "vorkspace_visual:bots_send",
            json!({"to":"005532437779b0c76a70e1537f500422","message":"The full delegated assignment stays in the details."}),
        );
        assert_eq!(send.summary().1, "005532437779b0c76a70e1537f500422");
        send.state = ToolState::Completed;
        send.output = mcp_result(
            json!({"ok":true,"result":{"accepted":true,"to":{"id":"005532437779b0c76a70e1537f500422","name":"Patch"}}}),
        );
        let original = send.clone();
        assert_eq!(send.summary(), ("Message".into(), "Patch".into()));
        assert_eq!(send, original);
        assert_eq!(
            serde_json::from_str::<ToolCall>(&serde_json::to_string(&send).unwrap())
                .unwrap()
                .summary(),
            send.summary()
        );
    }

    #[test]
    fn provider_tool_summaries_distinguish_ticket_changes_from_session_execution() {
        for prefix in ["mcp__vorkspace_visual__", "vorkspace_visual:"] {
            for (tool, input, action, target) in [
                (
                    "tasks_create",
                    json!({"title":"Implement   saves"}),
                    "Create task",
                    "Implement saves",
                ),
                (
                    "tasks_log",
                    json!({"id":"T-9","note":"Internal details"}),
                    "Log work",
                    "T-9",
                ),
                (
                    "tasks_update",
                    json!({"id":"T-9","status":"done"}),
                    "Update task",
                    "T-9",
                ),
                ("tasks_list", json!({}), "List", "Tasks"),
                ("tasks_read", json!({"id":"T-9"}), "Read task", "T-9"),
                (
                    "epics_create",
                    json!({"title":"Sync engine"}),
                    "Create epic",
                    "Sync engine",
                ),
                ("epics_update", json!({"id":"E-2"}), "Update epic", "E-2"),
                ("epics_list", json!({}), "List", "Epics"),
                (
                    "sessions_start",
                    json!({"title":"Verify rollback", "instructions":"Detailed instructions"}),
                    "Start session",
                    "Verify rollback",
                ),
                ("sessions_list", json!({}), "List", "Sessions"),
                (
                    "sessions_send",
                    json!({"id":42,"message":"Internal message"}),
                    "Continue session",
                    "#42",
                ),
                ("sessions_read", json!({"id":42}), "Read session", "#42"),
                ("sessions_stop", json!({"id":42}), "Stop session", "#42"),
            ] {
                let shown = call(&format!("{prefix}{tool}"), input);
                assert_eq!(shown.summary(), (action.into(), target.into()));
            }
        }
        assert!(app_tool("mcp__other__tasks_read").is_none());
        assert!(app_tool("tasks_read").is_none());
    }

    #[test]
    fn app_captions_describe_every_route_without_echoing_private_contents() {
        for tool in crate::bot::bridge::tools::definitions() {
            let name = tool["name"].as_str().unwrap();
            if !matches!(name, "app_read" | "app_action") {
                continue;
            }
            for action in tool["inputSchema"]["properties"]["action"]["enum"]
                .as_array()
                .unwrap()
            {
                let action = action.as_str().unwrap();
                assert_ne!(app_caption(Some(action)), app_caption(None), "{action}");
            }
        }
        for prefix in ["mcp__vorkspace_visual__", "vorkspace_visual:"] {
            let read = call(
                &format!("{prefix}app_read"),
                json!({"action":"memory.search","input":{"query":"private"}}),
            );
            assert_eq!(read.summary(), ("Search".into(), "Memory".into()));
            let add = call(
                &format!("{prefix}app_action"),
                json!({"params":{"arguments":{"action":"memory.add","input":{"fact":"private"}}}}),
            );
            assert_eq!(add.summary(), ("Add".into(), "Memory".into()));
            let run = call(
                &format!("{prefix}app_action"),
                json!({"action":"habits.run","input":{"id":"private"}}),
            );
            assert_eq!(run.summary(), ("Run".into(), "Habit".into()));
        }
        assert!(app_tool("mcp__other__app_read").is_none());
        assert!(app_tool("app_action").is_none());
    }

    #[test]
    fn claude_names_and_nested_arguments_use_the_same_presentation_owner() {
        let create = call(
            "mcp__vorkspace_visual__bots_create",
            json!({"arguments":"{\"name\":\"Probe\",\"reason\":\"Ongoing reviews\"}"}),
        );
        assert_eq!(create.summary(), ("Propose hire".into(), "Probe".into()));
        let mut send = call(
            "mcp__vorkspace_visual__bots_send",
            json!({"params":{"arguments":{"to":"opaque-id","message":"Check the tests"}}}),
        );
        send.state = ToolState::Completed;
        send.output =
            json!({"ok":true,"result":{"to":{"id":"opaque-id","name":"Probe"}}}).to_string();
        assert_eq!(send.summary(), ("Message".into(), "Probe".into()));
        let mut list = call("mcp__vorkspace_visual__bots_list", json!({}));
        assert_eq!(list.summary(), ("List".into(), "Bots".into()));
        list.state = ToolState::Completed;
        list.output = json!({"structuredContent":{"ok":true,"result":{"bots":[{"name":"Patch"},{"name":"Probe"}]}}}).to_string();
        assert_eq!(list.summary(), ("List".into(), "Bots · 2 found".into()));
        let ask = call(
            "mcp__vorkspace_visual__user_ask",
            json!({"question":"Choose the default\n\nTable or JSON?"}),
        );
        assert_eq!(
            ask.summary(),
            ("Ask you".into(), "Choose the default Table or JSON?".into())
        );
    }

    #[test]
    fn only_exact_app_names_receive_special_captions() {
        for name in [
            "bots_send",
            "other:bots_send",
            "mcp__other__bots_send",
            "vorkspace_visual:bots_send_extra",
            "mcp__vorkspace_visual__bots_send_extra",
        ] {
            let tool = call(name, json!({"to":"Patch"}));
            assert_eq!(tool.presentation().action, name);
        }
        assert_eq!(
            call("vorkspace_visual:unknown", json!({}))
                .presentation()
                .action,
            "vorkspace_visual:unknown"
        );
    }

    #[test]
    fn failed_cancelled_running_and_malformed_results_cannot_claim_a_resolved_recipient() {
        for state in [ToolState::Running, ToolState::Failed, ToolState::Cancelled] {
            let mut send = call("vorkspace_visual:bots_send", json!({"to":"Original"}));
            send.state = state;
            send.output = mcp_result(json!({"ok":true,"result":{"to":{"name":"Different"}}}));
            assert_eq!(send.summary(), ("Message".into(), "Original".into()));
        }
        for output in [
            "{broken".to_owned(),
            mcp_result(json!({"ok":false,"result":{"to":{"name":"Different"}}})),
            json!({"isError":true,"content":[{"type":"text","text":json!({"ok":true,"result":{"to":{"name":"Different"}}}).to_string()}]}).to_string(),
        ] {
            let mut send = call("vorkspace_visual:bots_send", json!({"to":"Original"}));
            send.state = ToolState::Completed;
            send.output = output;
            assert_eq!(send.summary(), ("Message".into(), "Original".into()));
        }
        let mut list = call("vorkspace_visual:bots_list", json!({}));
        list.state = ToolState::Completed;
        list.output = mcp_result(json!({"ok":true,"result":{"bots":[]}}));
        assert_eq!(list.summary(), ("List".into(), "Bots · 0 found".into()));
    }

    #[test]
    fn question_captions_are_bounded_single_lines_and_streaming_json_does_not_show_braces() {
        let question = format!("  Which option?\n\t{}  ", "é".repeat(400));
        let ask = call("vorkspace_visual:user_ask", json!({"question":question}));
        let original = ask.clone();
        let shown = ask.presentation();
        assert_eq!(shown.action, "Ask you");
        assert_eq!(shown.target.lines().count(), 1);
        assert_eq!(shown.target.chars().count(), 181);
        assert!(shown.target.ends_with('…'));
        assert_eq!(ask, original);
        for name in [
            "vorkspace_visual:bots_list",
            "vorkspace_visual:bots_create",
            "vorkspace_visual:bots_send",
            "vorkspace_visual:user_ask",
        ] {
            let mut partial = ToolCall::new("partial", name);
            partial.input = "{\"name\":".into();
            partial.output = "{".into();
            let shown = partial.presentation();
            assert!(!shown.target.is_empty());
            assert!(!shown.action.contains("vorkspace_visual"));
            assert!(!shown.target.contains('{'));
            assert_eq!(shown.file_path, None);
            assert_eq!(shown.command, None);
        }
    }
}
