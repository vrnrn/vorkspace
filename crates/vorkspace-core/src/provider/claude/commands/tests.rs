use super::*;
use std::os::unix::fs::PermissionsExt;

fn request() -> Request {
    Request {
        kind: Kind::Claude,
        binary: "unused".into(),
        cwd: "/tmp".into(),
        prompt: "not for the command probe".into(),
        provider_id: Some("original-session".into()),
        model: None,
        settings: Settings::default(),
    }
}

fn fixture(script: &str) -> (tempfile::TempDir, Request) {
    let temp = tempfile::tempdir().unwrap();
    let mut request = request();
    request.cwd = temp.path().into();
    request.binary = request.cwd.join("claude-fixture");
    std::fs::write(&request.binary, format!("#!/bin/sh\nset -eu\n{script}")).unwrap();
    std::fs::set_permissions(&request.binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    (temp, request)
}

fn initialized() -> Value {
    json!({"type":"control_response","response":{"request_id":"native-init","subtype":"success",
    "response":{"commands":[
        {"name":"my-command","source":"user","description":"Personal command"},
        {"name":"project-check","source":"project","description":"Test local changes","argumentHint":"[path]"},
        {"name":"plugin:review","description":"Full review","menuDescription":"Review","aliases":["review"]},
        {"name":"compact","builtin":true},
        {"name":"__internal","builtin":true},
        {"name":"theme","builtin":true},
        {"name":"color","builtin":true},
        {"name":"doctor","builtin":true},
        {"name":"reload-plugins","builtin":true},
        {"name":"hidden","userInvocable":false},
        {"name":"bad/row"},
        "project-check"
    ]}}})
}

#[test]
fn initialize_and_system_metadata_keep_only_available_user_commands() {
    let mut protocol = Protocol::new(request());
    let mut output = Vec::new();
    assert!(protocol
        .frame(initialized(), &mut output)
        .unwrap()
        .is_empty());
    assert_eq!(protocol.claude_commands.len(), 4);
    assert_eq!(
        protocol.claude_commands["my-command"].origin.as_deref(),
        Some("user")
    );
    assert_eq!(
        protocol.claude_commands["compact"].invocation,
        "claude:compact"
    );
    assert_eq!(
        protocol.claude_commands["plugin:review"].aliases,
        ["review"]
    );
    let events = protocol.frame(json!({"type":"system","subtype":"init",
        "slash_commands":["plugin:review","project-check","terminal-control","mcp:local:check", "exit"],
        "terminal_slash_commands":["terminal-control"],
        "skills":["project-check","plugin:review","other",{"name":"private","userInvocable":false}]
    }), &mut output).unwrap();
    let [Event::Commands(commands)] = events.as_slice() else {
        panic!("{events:?}");
    };
    assert_eq!(
        commands
            .iter()
            .map(|c| c.invocation.as_str())
            .collect::<Vec<_>>(),
        ["plugin:review", "project-check", "mcp:local:check", "other"]
    );
    assert_eq!(commands[0].description, "Review");
    assert_eq!(commands[0].origin.as_deref(), Some("skill"));
    assert_eq!(commands[1].description, "Test local changes");
    assert_eq!(commands[1].input_hint.as_deref(), Some("[path]"));
    assert_eq!(commands[3].origin.as_deref(), Some("skill"));
    assert!(protocol
        .frame(
            json!({"type":"system","subtype":"init","parent_tool_use_id":"child",
        "slash_commands":["wrong"]}),
            &mut output
        )
        .unwrap()
        .is_empty());
}

#[test]
fn discovery_never_opens_an_input_for_either_init_variant_or_a_refusal() {
    for (frame, success) in [
        (initialized(), true),
        (
            json!({"type":"system","subtype":"init","skills":["example"]}),
            true,
        ),
        (
            json!({"type":"control_response","response":{"request_id":"native-init","subtype":"error","error":"refused"}}),
            false,
        ),
        (
            json!({"type":"control_response","response":{"request_id":"native-init","subtype":"success","response":{}}}),
            false,
        ),
    ] {
        let mut protocol = Protocol::new(request());
        protocol.command_probe = true;
        let mut output = Vec::new();
        let result = protocol.frame(frame, &mut output);
        assert_eq!(result.is_ok(), success);
        if let Ok(events) = result {
            assert!(
                matches!(events.as_slice(), [Event::Commands(commands)] if !commands.is_empty())
            );
            assert!(protocol.done);
        }
        assert!(!protocol.prompted && !protocol.claude_prompt_sent);
        assert!(output.is_empty());
    }
}

#[test]
fn cancelling_a_probe_reaps_the_waiting_provider_without_sending_a_user_frame() {
    let (temp, req) = fixture(
        r#"
IFS= read -r request
printf '%s' "$request" > ready
while IFS= read -r next; do
    printf '%s\n' "$next" >> later
done
"#,
    );
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let probe = thread::spawn(move || discover_commands(req, flag));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !temp.path().join("ready").exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    cancel.store(true, Ordering::Release);
    assert_eq!(probe.join().unwrap().unwrap_err(), "Stopped");
    assert!(temp.path().join("ready").exists());
    let later = std::fs::read_to_string(temp.path().join("later")).unwrap_or_default();
    assert!(!later.contains(r#""type":"user""#));
}

#[test]
fn probe_is_an_isolated_nonpersistent_initialize_request() {
    let (temp, mut req) = fixture(
        r#"
printf '%s\n' "$@" > args
IFS= read -r request
printf '%s\n' "$request" > request
printf '%s\n' '{"type":"control_response","response":{"request_id":"native-init","subtype":"success","response":{"commands":[{"name":"fixture","source":"project","description":"Check"}]}}}'
"#,
    );
    req.settings.claude_command_context = Some("private".into());
    let mut bot = crate::bot::Bot::default().launch_context("/bot".into(), "/unused".into());
    bot.projects = vec!["/assigned project".into(), "relative".into()];
    req.settings.bot = Some(bot);
    let cancelled = Arc::new(AtomicBool::new(true));
    assert_eq!(
        discover_commands(req.clone(), cancelled).unwrap_err(),
        "Stopped"
    );
    assert!(!temp.path().join("args").exists());
    let commands = discover_commands(req, Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].invocation, "fixture");
    let args = std::fs::read_to_string(temp.path().join("args")).unwrap();
    for expected in [
        "--no-session-persistence",
        "--strict-mcp-config",
        "--add-dir\n/assigned project\n",
        r#""disableAllHooks":true"#,
        "stream-json",
    ] {
        assert!(args.contains(expected), "{args}");
    }
    for excluded in [
        "--session-id",
        "--resume",
        "--append-system-prompt",
        "private",
        "original-session",
        "relative",
    ] {
        assert!(!args.contains(excluded), "{args}");
    }
    let init: Value =
        serde_json::from_slice(&std::fs::read(temp.path().join("request")).unwrap()).unwrap();
    assert_eq!(init["request"]["subtype"], "initialize");
    assert_eq!(init["type"], "control_request");
}

#[test]
fn slash_dispatch_keeps_arguments_and_bot_context_separate_on_resume() {
    let (temp, mut req) = fixture(
        r#"
printf '%s\n' "$@" > args
while [ "$#" -gt 0 ]; do
    if [ "$1" = "--append-system-prompt-file" ]; then
        printf '%s' "$2" > path
        cat "$2" > context
    fi
    shift
done
IFS= read -r request
printf '%s\n' '{"type":"control_response","response":{"request_id":"native-init","subtype":"success"}}'
IFS= read -r prompt
printf '%s' "$prompt" > prompt
printf '%s\n' '{"type":"result","is_error":true,"errors":["end fixture"]}'
"#,
    );
    req.settings.claude_command_context = Some("Trusted Bot context".into());
    req.settings.effort = Some("ultrathink".into());
    req.prompt = prepare_prompt(
        Kind::Claude,
        "  /plugin:check  @missing-file --x\narg  ",
        "/missing",
        &[],
    )
    .unwrap();
    assert_eq!(req.prompt, "/plugin:check  @missing-file --x\narg  ");
    assert!(!serde_json::to_string(&req.settings)
        .unwrap()
        .contains("Trusted Bot context"));
    let expected = req.prompt.clone();
    let result = run(req, Arc::new(AtomicBool::new(false)), |_| Ok(()));
    assert!(result.unwrap_err().contains("end fixture"));
    let read = |file| std::fs::read_to_string(temp.path().join(file)).unwrap();
    let args = read("args");
    assert!(!args.contains("Trusted Bot context"));
    assert!(args.contains("--resume\noriginal-session\n"));
    assert!(args.contains("--system-prompt-snapshot\noff\n"));
    assert_eq!(read("context"), "Trusted Bot context");
    assert!(!std::path::Path::new(&read("path")).exists());
    let sent: Value = serde_json::from_str(&read("prompt")).unwrap();
    assert_eq!(sent["message"]["content"], expected);
}
