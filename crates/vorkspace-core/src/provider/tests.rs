use super::*;
#[test]
fn invalid_provider_never_resolves_or_starts_a_cli() {
    let id = "unknown";
    let kind = Kind::from_id(id);
    assert!(resolve(kind).is_none());
    assert!(resolve_auto(kind).is_none());
    let error = run(
        Request {
            kind,
            binary: "must-not-run".into(),
            cwd: "/missing-project".into(),
            prompt: "Continue".into(),
            provider_id: Some("preserved-thread".into()),
            model: Some("preserved-model".into()),
            settings: Default::default(),
        },
        Arc::new(AtomicBool::new(false)),
        |_| panic!("invalid provider must fail before publishing provider events"),
    )
    .unwrap_err();
    assert!(error.contains("Unknown provider"), "{error}");
}

#[test]
fn codex_continues_the_native_thread_in_a_new_reaped_process() {
    use std::os::unix::fs::PermissionsExt;

    let project = tempfile::tempdir().unwrap();
    let binary = project.path().join("codex-fixture");
    std::fs::write(
        &binary,
        r#"#!/usr/bin/env python3
import json, signal, sys

signal.alarm(8)
def reply(value):
    print(json.dumps(value), flush=True)

method = None
for line in sys.stdin:
    request = json.loads(line)
    message = request.get('method')
    if message == 'initialize':
        reply({'id': request['id'], 'result': {}})
    elif message in ('thread/start', 'thread/resume'):
        assert method is None
        method = message
        if method == 'thread/resume':
            assert request['params']['threadId'] == 'durable-thread'
            assert request['params']['excludeTurns'] is True
        with open('provider-starts', 'a') as trace:
            trace.write(method + '\n')
        reply({'id': request['id'], 'result': {'thread': {'id': 'durable-thread'}}})
    elif message == 'turn/start':
        assert request['params']['threadId'] == 'durable-thread'
        expected = 'First turn' if method == 'thread/start' else 'Next turn'
        assert request['params']['input'][0]['text'] == expected
        reply({'id': request['id'], 'result': {'turn': {'id': 'turn'}}})
        reply({'method': 'item/agentMessage/delta', 'params': {'turnId': 'turn', 'itemId': 'reply', 'delta': expected}})
        reply({'method': 'turn/completed', 'params': {'turn': {'id': 'turn', 'status': 'completed'}}})
    else:
        assert message == 'initialized', message
"#,
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();

    let mut provider_id = None;
    for expected in ["First turn", "Next turn"] {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut agent = None;
        let mut output = String::new();
        process::owned_turn(42, &cancel, || {
            run(
                Request {
                    kind: Kind::Codex,
                    binary: binary.clone(),
                    cwd: project.path().to_owned(),
                    prompt: expected.into(),
                    provider_id: provider_id.take(),
                    model: None,
                    settings: Settings::default(),
                },
                cancel.clone(),
                |events| {
                    if agent.is_none() {
                        agent = process::agents()
                            .into_iter()
                            .find(|agent| agent.turn.matches(&cancel));
                    }
                    for event in events {
                        match event {
                            Event::SessionId(id) => provider_id = Some(id),
                            Event::Text(text) => output.push_str(&text),
                            _ => (),
                        }
                    }
                    Ok(())
                },
            )
        })
        .unwrap();
        assert_eq!(provider_id.as_deref(), Some("durable-thread"));
        assert_eq!(output, expected);
        let agent = agent.expect("active provider during event delivery");
        let stamp = agent.identity.expect("provider birth stamp");
        assert_ne!(
            process::identity(agent.pid).as_deref(),
            Some(stamp.as_str())
        );
        assert!(process::agents()
            .iter()
            .all(|agent| !agent.turn.matches(&cancel)));
    }
    assert_eq!(
        std::fs::read_to_string(project.path().join("provider-starts")).unwrap(),
        "thread/start\nthread/resume\n",
    );
}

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
fn only_interactive_bots_receive_operator_credentials() {
    let mut p = protocol(Kind::Codex);
    for key in crate::shell_env::OPERATOR_ENV {
        p.request
            .settings
            .environment
            .insert(key.into(), "scoped".into());
    }
    let verify = |p: &Protocol, interactive, expected| {
        let mut command = Command::new("unused");
        command.env("VORKSPACE_APP_TOKEN", "ambient");
        p.request.apply_environment(&mut command, interactive);
        for key in crate::shell_env::OPERATOR_ENV {
            let (_, value) = command.get_envs().find(|(k, _)| *k == key).unwrap();
            assert_eq!(value.and_then(|s| s.to_str()), expected);
        }
    };
    verify(&p, true, None);
    p.request.settings.bot =
        Some(crate::bot::Bot::default().launch_context("/bot".into(), "/vorkspace".into()));
    verify(&p, false, None);
    verify(&p, true, Some("scoped"));
}
#[test]
fn codex_compaction_rejects_missing_or_different_threads_before_provider_input() {
    for reply in [
        json!({"id":2,"error":{"message":"Thread not found"}}),
        json!({"id":2,"result":{"thread":{"id":"replacement"}}}),
    ] {
        let mut codex = protocol(Kind::Codex);
        codex.compact = true;
        codex.request.provider_id = Some("saved".into());
        let mut wire = Vec::new();
        assert!(codex.frame(reply, &mut wire).is_err());
        assert!(wire.is_empty());
        assert_eq!(codex.request.provider_id.as_deref(), Some("saved"));
    }
}
#[test]
fn context_reports_use_the_latest_request_and_include_cached_tokens() {
    let mut codex = protocol(Kind::Codex);
    let events = codex.frame(json!({"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"last":{"totalTokens":4200},"total":{"totalTokens":99000},"modelContextWindow":272000}}}),&mut Vec::new()).unwrap();
    assert_eq!(
        events,
        vec![Event::Context {
            breakdown: None,
            used: Some(4200),
            window: Some(272000)
        }]
    );
    let mut claude = protocol(Kind::Claude);
    let events = claude.frame(json!({"type":"assistant","message":{"content":[],"usage":{"input_tokens":100,"cache_read_input_tokens":9000,"cache_creation_input_tokens":500,"output_tokens":25}}}),&mut Vec::new()).unwrap();
    let [Event::Context {
        used: Some(9625),
        window: None,
        breakdown: Some(reading),
    }] = events.as_slice()
    else {
        panic!("expected a last-message breakdown: {events:?}");
    };
    assert_eq!(reading.used(), 9625);
    assert_eq!(reading.categories.len(), 4);
    assert!(claude.frame(json!({"type":"assistant","parent_tool_use_id":"subagent","message":{"content":[],"usage":{"input_tokens":999999}}}),&mut Vec::new()).unwrap().is_empty());
    let events = claude.frame(json!({"type":"result","usage":{"input_tokens":90000,"iterations":[{"input_tokens":1000},{"input_tokens":2000,"output_tokens":50}]},"modelUsage":{"model":{"contextWindow":200000}}}),&mut Vec::new()).unwrap();
    assert!(events.iter().any(|event| matches!(event, Event::Context {
        used: Some(2050), window: Some(200000), breakdown: Some(reading)
    } if reading.used()==2050)));
}
#[test]
fn codex_context_keeps_cache_and_reasoning_inside_the_latest_total() {
    let mut codex = protocol(Kind::Codex);
    for (last, expected) in [
        (
            json!({"inputTokens":900,"cachedInputTokens":700,"outputTokens":100,
            "reasoningOutputTokens":40,"totalTokens":1000}),
            vec![
                ("Cached input", 700),
                ("Uncached input", 200),
                ("Output", 60),
                ("Reasoning", 40),
            ],
        ),
        (
            json!({"inputTokens":900,"outputTokens":100,"cacheWriteInputTokens":10,"totalTokens":1010}),
            vec![("Input", 900), ("Output", 100), ("Cache writes", 10)],
        ),
        (
            json!({"inputTokens":900,"cachedInputTokens":1200,"outputTokens":100,"totalTokens":1000}),
            vec![],
        ),
    ] {
        let events = codex
            .frame(
                json!({"method":"thread/tokenUsage/updated","params":{"tokenUsage":{
            "last":last, "total":{"totalTokens":996000}, "modelContextWindow":475000}}}),
                &mut Vec::new(),
            )
            .unwrap();
        let Event::Context {
            used: Some(total),
            window: Some(475000),
            breakdown,
        } = &events[0]
        else {
            panic!()
        };
        let actual: Vec<_> = breakdown
            .iter()
            .flat_map(|b| {
                assert_eq!(b.used(), *total);
                b.categories
                    .iter()
                    .map(|row| (row.name.as_str(), row.tokens))
            })
            .collect();
        assert_eq!(actual, expected);
    }
}

#[test]
fn codex_cache_writes_count_once_across_context_billing_and_turn_metrics() {
    let mut codex = protocol(Kind::Codex);
    codex
        .frame(
            json!({"method":"turn/started","params":{"turn":{"id":"current"}}}),
            &mut Vec::new(),
        )
        .unwrap();
    // One request includes writes in input, the next reports them separately.
    let frame = |input, running| {
        json!({
            "method":"thread/tokenUsage/updated","params":{"turnId":"current","tokenUsage":{
                "last":{"inputTokens":input,"cachedInputTokens":40,"cacheWriteInputTokens":25,
                        "outputTokens":10,"totalTokens":210},
                "total":{"totalTokens":running}
            }}
        })
    };
    for (input, n) in [(200, 1), (175, 2)] {
        let usage = frame(input, 210 * n);
        let events = codex.frame(usage.clone(), &mut Vec::new()).unwrap();
        let [Event::Context {
            breakdown: Some(context),
            ..
        }, Event::RequestUsage(meter), Event::Metrics(metrics)] = events.as_slice()
        else {
            panic!("Expected context, billing and turn totals, got {events:?}");
        };
        assert_eq!(context.used(), 210);
        assert!(context
            .categories
            .iter()
            .any(|c| c.name == "Cache writes" && c.tokens == 25));
        assert_eq!(meter.tokens, [135, 40, 25, 10]);
        assert_eq!(metrics.input_tokens, 175 * n);
        assert_eq!(metrics.cache_write_tokens, 25 * n);
        assert_eq!(metrics.cache_hit_percent, Some(20.));
        let replay = codex.frame(usage, &mut Vec::new()).unwrap();
        assert!(matches!(replay.as_slice(), [Event::Context { .. }]));
    }
}

#[test]
fn codex_resume_restores_context_without_charging_the_last_request_again() {
    let mut codex = protocol(Kind::Codex);
    codex.request.provider_id = Some("saved".into());
    let mut send = |frame| codex.frame(frame, &mut Vec::new()).unwrap();
    send(json!({"id":1,"result":{}}));
    send(json!({"id":2,"result":{"thread":{"id":"saved"}}}));
    let usage = |turn: &str, input: u64, running: u64| {
        json!({
            "method":"thread/tokenUsage/updated","params":{
                "threadId":"saved","turnId":turn,
                "tokenUsage":{"last":{"inputTokens":input,"outputTokens":13,"totalTokens":input+13},
                              "total":{"totalTokens":running},"modelContextWindow":258400}
            }
        })
    };
    let replay = usage("old", 200, 213);
    assert!(matches!(
        send(replay.clone()).as_slice(),
        [Event::Context {
            used: Some(213),
            ..
        }]
    ));
    send(json!({"id":3,"result":{"turn":{"id":"new"}}}));
    let events = send(usage("new", 400, 626));
    let [Event::Context {
        used: Some(413), ..
    }, Event::RequestUsage(part), Event::Metrics(total)] = events.as_slice()
    else {
        panic!("Expected only the new request, got {events:?}");
    };
    assert_eq!(part.tokens, [400, 0, 0, 13]);
    assert_eq!((total.input_tokens, total.output_tokens), (400, 13));
    assert!(send(replay).is_empty());
    let more = send(usage("new", 600, 1239));
    assert!(
        matches!(more.last(),Some(Event::Metrics(total)) if total.input_tokens==1000 && total.output_tokens==26)
    );
}

#[test]
fn codex_handshake_stream_snapshot_and_resume() {
    let mut p = protocol(Kind::Codex);
    p.request.provider_id = Some("saved".into());
    let mut out = Vec::new();
    p.frame(json!({"id":1,"result":{}}), &mut out).unwrap();
    assert!(String::from_utf8_lossy(&out).contains("thread/resume"));
    let resumed: Value = String::from_utf8_lossy(&out)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|message| message["method"] == "thread/resume")
        .unwrap();
    assert_eq!(resumed["params"]["threadId"], "saved");
    assert_eq!(resumed["params"]["excludeTurns"], true);
    p.frame(json!({"id":2,"result":{"thread":{"id":"saved"}}}), &mut out)
        .unwrap();
    let e = p
        .frame(
            json!({"method":"item/agentMessage/delta","params":{"itemId":"a","delta":"Hi\n"}}),
            &mut out,
        )
        .unwrap();
    assert_eq!(e, vec![Event::BeginAssistant, Event::Text("Hi\n".into())]);
    assert_eq!(p.frame(json!({"method":"item/completed","params":{"item":{"type":"agentMessage","id":"a","text":"Hi\n\n"}}}), &mut out).unwrap(),vec![Event::Text("\n".into())]);
    assert_eq!(
        p.frame(
            json!({"method":"turn/completed","params":{"turn":{"status":"completed"}}}),
            &mut out
        )
        .unwrap(),
        vec![Event::Done]
    );
}
#[test]
fn codex_summary_sections_keep_their_headings_and_streamed_words_intact() {
    let mut p = protocol(Kind::Codex);
    let mut text = String::new();
    for (item, index, parts) in [
        ("first", 0, ["**Read", " files**"]),
        ("first", 1, ["**Run", " tests**"]),
        ("second", 0, ["**Fix", " build**"]),
        ("empty", 0, ["", ""]),
        ("third", 0, ["**Check", " output**"]),
    ] {
        let mut params = json!({"itemId":item,"summaryIndex":index});
        let mut frame = |method, params| {
            let events = p
                .frame(json!({"method":method,"params":params}), &mut Vec::new())
                .unwrap();
            for event in events {
                if let Event::Reasoning(part) = event {
                    text.push_str(&part);
                }
            }
        };
        frame("item/reasoning/summaryPartAdded", params.clone());
        for part in parts {
            params["delta"] = part.into();
            frame("item/reasoning/summaryTextDelta", params.clone());
        }
    }
    assert_eq!(
        text,
        "**Read files**\n\n**Run tests**\n\n**Fix build**\n\n**Check output**"
    );
    p.frame(
        json!({"method":"item/agentMessage/delta","params":{"itemId":"answer","delta":"Ready."}}),
        &mut Vec::new(),
    )
    .unwrap();
    let next = json!({
        "method":"item/reasoning/summaryTextDelta",
        "params":{"itemId":"later","summaryIndex":0,"delta":"New paragraph"}
    });
    let events = p.frame(next, &mut Vec::new()).unwrap();
    assert!(matches!(events.first(), Some(Event::Reasoning(s)) if s == "New paragraph"));
}

#[test]
fn codex_review_stays_inline_and_emits_a_single_report_without_live_input() {
    for (prompt, target) in [
        ("/review  ", json!({"type":"uncommittedChanges"})),
        (
            " /review  Check @src/a.rs\nfor races",
            json!({"type":"custom","instructions":"Check @src/a.rs\nfor races"}),
        ),
    ] {
        let mut p = protocol(Kind::Codex);
        p.request.prompt = prompt.into();
        p.request.settings.codex_review = true;
        let mut out = Vec::new();
        p.frame(json!({"id":2,"result":{"thread":{"id":"t"}}}), &mut out)
            .unwrap();
        let frame: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(frame["method"], "review/start");
        assert_eq!(
            frame["params"],
            json!({"threadId":"t","target":target,"delivery":"inline"})
        );
        p.frame(json!({"id":3,"result":{"turn":{"id":"r"}}}), &mut out)
            .unwrap();
        assert!(p.ready() && !p.live_input_ready());
        let item = |kind: &str, key: &str| {
            json!({"method":"item/completed","params":{"threadId":"t",
            "item":{"id":kind,"type":kind,key:"Looks good"}}})
        };
        assert_eq!(
            p.frame(item("exitedReviewMode", "review"), &mut out)
                .unwrap(),
            vec![Event::BeginAssistant, Event::Text("Looks good".into())]
        );
        assert!(p
            .frame(item("agentMessage", "text"), &mut out)
            .unwrap()
            .is_empty());
        p.frame(
            json!({"method":"turn/completed","params":{"turn":{"id":"r","status":"completed"}}}),
            &mut out,
        )
        .unwrap();
        assert!(p.done);
    }
}

#[test]
fn review_is_opt_in_and_cannot_drop_attachments() {
    let mut p = protocol(Kind::Codex);
    p.request.prompt = "/review".into();
    let mut out = Vec::new();
    let open = json!({"id":2,"result":{"thread":{"id":"t"}}});
    p.frame(open.clone(), &mut out).unwrap();
    let frame: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(frame["method"], "turn/start");
    assert_eq!(frame["params"]["input"][0]["text"], "/review");
    let mut p = protocol(Kind::Codex);
    p.request.prompt = "/review".into();
    p.request.settings.codex_review = true;
    p.request.settings.attachments.push("/file".into());
    out.clear();
    assert!(p.frame(open, &mut out).unwrap_err().contains("attachments"));
    assert!(out.is_empty());
}

#[test]
fn claude_stream_and_completed_snapshot_do_not_duplicate() {
    let mut p = protocol(Kind::Claude);
    let mut out = Vec::new();
    p.frame(
        json!({"type":"stream_event","event":{"type":"message_start"}}),
        &mut out,
    )
    .unwrap();
    p.frame(json!({"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello 🙂"}}}), &mut out).unwrap();
    assert!(p
        .frame(
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"Hello 🙂"}]}}),
            &mut out
        )
        .unwrap()
        .is_empty());
    assert!(p
        .frame(
            json!({"type":"result","is_error":true,"result":"Login required"}),
            &mut out
        )
        .unwrap_err()
        .contains("Login"));
}
#[test]
fn unknown_server_requests_are_resolved_and_errors_surface() {
    let mut p = protocol(Kind::Codex);
    let mut out = Vec::new();
    p.frame(
        json!({"id":"req-1","method":"unsupported/request","params":{}}),
        &mut out,
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&out).contains("req-1"));
    assert!(p
        .frame(
            json!({"id":2,"error":{"message":"Resume failed"}}),
            &mut out
        )
        .unwrap_err()
        .contains("Resume failed"));
}
#[test]
fn approvals_wait_for_a_decision_and_keep_the_requested_input() {
    let mut codex = protocol(Kind::Codex);
    let mut out = Vec::new();
    let events = codex.frame(json!({"id":"permission-1","method":"item/commandExecution/requestApproval","params":{"command":"cargo build","itemId":"c1"}}), &mut out).unwrap();
    let Event::Approval(approval) = &events[0] else {
        panic!("expected an approval")
    };
    assert!(
        out.is_empty(),
        "never answer an approval before a native decision"
    );
    let resolved = codex
        .respond(
            Control {
                id: approval.id.clone(),
                decision: Decision::Deny,
            },
            &mut out,
        )
        .unwrap();
    assert_eq!(resolved, Some(Event::ApprovalResolved(approval.id.clone())));
    let response: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(response["id"], "permission-1");
    assert_eq!(response["result"]["decision"], "decline");
    let mut claude = protocol(Kind::Claude);
    out.clear();
    let input = json!({"file_path":"/work/example.rs","content":"approved"});
    let events = claude.frame(json!({"type":"control_request","request_id":"permission-2","request":{"subtype":"can_use_tool","tool_name":"Write","input":input}}), &mut out).unwrap();
    let Event::Approval(approval) = &events[0] else {
        panic!("expected an approval")
    };
    assert!(out.is_empty());
    let resolved = claude
        .respond(
            Control {
                id: approval.id.clone(),
                decision: Decision::Allow,
            },
            &mut out,
        )
        .unwrap();
    assert_eq!(resolved, Some(Event::ApprovalResolved(approval.id.clone())));
    let response: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(response["response"]["request_id"], "permission-2");
    assert_eq!(response["response"]["response"]["behavior"], "allow");
    assert_eq!(response["response"]["response"]["updatedInput"], input);
}
#[test]
fn codex_launches_and_resumes_from_the_owned_folder_with_the_same_project_grant() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("bots");
    let project = tmp.path().join("Work with spaces");
    std::fs::create_dir(&project).unwrap();
    let project = project.canonicalize().unwrap();
    let bot = crate::bot::Bot {
        name: "Chief".into(),
        ..crate::bot::Roster::default().draft()
    };
    let alias = crate::bot::home::ensure(&root, &bot).unwrap();
    let owner = root.join(&bot.id).canonicalize().unwrap();
    let binary = tmp.path().join("codex-fixture");
    std::fs::write(&binary, r#"#!/usr/bin/env python3
import json, os, signal, sys
signal.alarm(8)
def send(msg):
    print(json.dumps(msg), flush=True)
for raw in sys.stdin:
    rpc = json.loads(raw)
    method, args = rpc.get('method'), rpc.get('params', {})
    if method == 'initialize':
        send({'id':rpc['id'], 'result':{}})
    elif method in ('thread/start','thread/resume','turn/start'):
        with open('launches.jsonl', 'a') as f:
            print(json.dumps([method, os.getcwd(), args.get('cwd'), args.get('sandboxPolicy'), args.get('threadId')]), file=f)
        if method == 'turn/start':
            send({'id':rpc['id'], 'result':{'turn':{'id':'turn'}}})
            send({'method':'turn/completed', 'params':{'turn':{'id':'turn','status':'completed'}}})
        else:
            send({'id':rpc['id'], 'result':{'thread':{'id':'thread'}}})
"#).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    for provider_id in [None, Some("thread".to_owned())] {
        run(
            Request {
                kind: Kind::Codex,
                binary: binary.clone(),
                cwd: alias.clone(),
                provider_id,
                prompt: "Check the build".into(),
                model: None,
                settings: Settings {
                    access: AccessMode::Auto,
                    bot: Some(bot.launch_context(root.clone(), binary.clone())),
                    filesystem_roots: Some(vec![project.to_str().unwrap().into()]),
                    ..Default::default()
                },
            },
            Arc::new(AtomicBool::new(false)),
            |_| Ok(()),
        )
        .unwrap();
    }
    let lines = std::fs::read_to_string(owner.join("launches.jsonl")).unwrap();
    let frames = lines
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(frames.len(), 4);
    for (frame, method) in
        frames
            .iter()
            .zip(["thread/start", "turn/start", "thread/resume", "turn/start"])
    {
        assert_eq!(frame[0], method);
        assert_eq!(frame[1], json!(owner));
        if method != "turn/start" {
            assert_eq!(frame[2], json!(owner));
        }
        assert_eq!(frame[3]["type"], "workspaceWrite");
        assert_eq!(frame[3]["writableRoots"], json!([owner, project]));
        if method != "thread/start" {
            assert_eq!(frame[4], "thread");
        }
    }
    assert!(alias.is_symlink());
}

#[test]
fn bot_home_keeps_assigned_projects_inside_the_selected_codex_policy() {
    for access in [
        AccessMode::Auto,
        AccessMode::AutoAcceptEdits,
        AccessMode::ReadOnly,
        AccessMode::Supervised,
    ] {
        let mut p = protocol(Kind::Codex);
        p.request.cwd = "/bot-home".into();
        p.request.settings.access = access;
        p.request.settings.filesystem_roots = Some(vec![
            "/project-a".into(),
            "/project-b".into(),
            "relative".into(),
        ]);
        p.request.settings.bot = Some(
            crate::bot::Bot::default().launch_context("/bot-data".into(), "/vorkspace".into()),
        );
        let mut out = Vec::new();
        p.frame(json!({"id":1,"result":{}}), &mut out).unwrap();
        p.frame(
            json!({"id":2,"result":{"thread":{"id":"bot-thread"}}}),
            &mut out,
        )
        .unwrap();
        for frame in String::from_utf8_lossy(&out)
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|frame| {
                matches!(
                    frame["method"].as_str(),
                    Some("thread/start" | "turn/start")
                )
            })
        {
            let policy = &frame["params"]["sandboxPolicy"];
            if matches!(access, AccessMode::Auto | AccessMode::AutoAcceptEdits) {
                assert_eq!(
                    policy["writableRoots"],
                    json!(["/bot-home", "/project-a", "/project-b"])
                );
            } else {
                assert_eq!(policy["type"], "readOnly");
                assert!(policy.get("writableRoots").is_none());
            }
        }
    }
}

#[test]
fn selected_model_effort_and_access_reach_the_codex_turn() {
    let mut p = protocol(Kind::Codex);
    p.request.model = Some("selected-model".into());
    p.request.settings.effort = Some("high".into());
    p.request.settings.access = AccessMode::AutoAcceptEdits;
    let mut out = Vec::new();
    p.frame(json!({"id":1,"result":{}}), &mut out).unwrap();
    let rows: Vec<Value> = String::from_utf8_lossy(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows[1]["params"]["sandbox"], "workspace-write");
    out.clear();
    p.frame(
        json!({"id":2,"result":{"thread":{"id":"thread"},"model":"selected-model"}}),
        &mut out,
    )
    .unwrap();
    let row: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(row["params"]["model"], "selected-model");
    assert_eq!(row["params"]["effort"], "high");
    assert_eq!(row["params"]["sandboxPolicy"]["type"], "workspaceWrite");
    assert_eq!(row["params"]["approvalsReviewer"], "user");
}
#[test]
fn codex_tool_deltas_settle_to_one_completed_snapshot() {
    let mut p = protocol(Kind::Codex);
    let mut out = Vec::new();
    let started = p.frame(json!({"method":"item/started","params":{"item":{"id":"cmd-1","type":"commandExecution","command":"cargo check","status":"inProgress"}}}), &mut out).unwrap();
    assert!(
        matches!(&started[0], Event::Tool(t) if t.state == ToolState::Running && t.summary() == ("Run".into(), "cargo check".into()))
    );
    p.frame(json!({"method":"item/commandExecution/outputDelta","params":{"itemId":"cmd-1","delta":"Checking 🙂"}}), &mut out).unwrap();
    let completed = p.frame(json!({"method":"item/completed","params":{"item":{"id":"cmd-1","type":"commandExecution","command":"cargo check","status":"completed","aggregatedOutput":"Checking 🙂\nFinished"}}}), &mut out).unwrap();
    assert!(
        matches!(&completed[0], Event::Tool(t) if t.id == "cmd-1" && t.state == ToolState::Completed && t.output == "Checking 🙂\nFinished")
    );
    assert_eq!(p.tools.len(), 1);
}
#[test]
fn codex_file_changes_preserve_raw_content_and_number_unified_edits() {
    use crate::tool::{LineKind, ToolDetail};

    let mut events = Vec::new();
    protocol(Kind::Codex).codex_tool(
        &json!({"id":"edit","type":"fileChange","changes":[
            {"kind":{"type":"add"},"path":"new.diff","diff":"@@ -1 +2 @@\n++ value\n"},
            {"kind":"delete","path":"old.diff","diff":"-- value\n"},
            {"kind":"update","path":"src/lib.rs","diff":"--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -4 +7 @@\n-old\n+new"},
            {"path":"empty"}
        ]}),
        true,
        &mut events,
    );
    let [Event::Tool(call)] = events.as_slice() else {
        panic!("missing tool")
    };
    let Some(ToolDetail::Changes(files)) = call.detail(&call.presentation()) else {
        panic!("missing changes")
    };
    assert_eq!(files.len(), 3);
    assert!(files[0].created);
    assert_eq!(files[0].added, 2);
    assert_eq!(files[0].lines[0].text, "@@ -1 +2 @@");
    assert_eq!(files[0].lines[1].text, "++ value");
    assert_eq!(files[1].removed, 1);
    assert_eq!(files[1].lines[0].text, "-- value");
    assert_eq!((files[2].added, files[2].removed), (1, 1));
    assert_eq!(files[2].lines[1].kind, LineKind::Removed);
    assert_eq!(files[2].lines[1].number, Some(4));
    assert_eq!(files[2].lines[2].number, Some(7));
    assert_eq!(
        serde_json::from_str::<Value>(&call.input).unwrap()["paths"][3],
        "empty"
    );
}

#[test]
fn codex_edits_keep_all_paths_when_the_first_preview_is_too_large() {
    use crate::tool::{LineKind, ToolDetail};
    let mut events = Vec::new();
    let mut edits: Vec<_> = (0..5)
        .map(|i| json!({"kind":"add","path":format!("f{i}.rs"),"diff":"later"}))
        .collect();
    edits[0]["diff"] = json!("x".repeat(128 * 1024));
    protocol(Kind::Codex).codex_tool(
        &json!({"id":"edit","type":"fileChange","changes":edits}),
        true,
        &mut events,
    );
    let [Event::Tool(call)] = events.as_slice() else {
        panic!("missing edit")
    };
    let Some(ToolDetail::Changes(files)) = call.detail(&call.presentation()) else {
        panic!("missing changes")
    };
    assert_eq!(files.len(), 5);
    for (i, file) in files.iter().enumerate() {
        assert_eq!(file.path, format!("f{i}.rs"));
        assert!(file.created);
        assert_eq!((file.added, file.removed), (0, 0));
        assert_eq!(file.lines.len(), 1);
        assert_eq!(file.lines[0].kind, LineKind::Gap);
    }
}

#[test]
fn codex_live_tool_preserves_argv_and_semantic_rollout_metadata() {
    let mut protocol = protocol(Kind::Codex);
    let mut out = Vec::new();
    let command = json!(["/bin/zsh", "-lc", "sed -n '8,20p' 'src/my file.rs'"]);
    let events = protocol.frame(json!({"method":"item/started","params":{"item":{"id":"read","type":"commandExecution","command":command,"parsed_cmd":[{"type":"read","path":"/repo/src/my file.rs"}],"cwd":"/repo","status":"inProgress"}}}), &mut out).unwrap();
    let Event::Tool(call) = &events[0] else {
        panic!()
    };
    assert_eq!(call.summary(), ("Read".into(), "src/my file.rs".into()));
    assert_eq!(
        call.presentation().command.as_deref(),
        Some("sed -n '8,20p' 'src/my file.rs'")
    );
    assert_eq!(
        serde_json::from_str::<Value>(&call.input).unwrap()["command"],
        command
    );
    let events = protocol.frame(json!({"method":"item/completed","params":{"item":{"id":"read","type":"commandExecution","status":"failed","aggregatedOutput":"permission denied","exitCode":1}}}), &mut out).unwrap();
    let Event::Tool(call) = &events[0] else {
        panic!()
    };
    assert_eq!(call.summary().0, "Read");
    assert_eq!(call.output, "permission denied");
    assert_eq!(call.state, ToolState::Failed);
    assert_eq!(
        serde_json::from_str::<Value>(&call.input).unwrap()["command"],
        command
    );
}
#[test]
fn claude_tool_input_and_result_keep_identity_and_failure() {
    let mut p = protocol(Kind::Claude);
    let mut out = Vec::new();
    p.frame(json!({"type":"stream_event","event":{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"read-1","name":"Read"}}}), &mut out).unwrap();
    p.frame(json!({"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\":\"src/main.rs\"}"}}}), &mut out).unwrap();
    let input = p.tools["read-1"].summary();
    assert_eq!(input, ("Read".into(), "src/main.rs".into()));
    p.frame(json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"read-1","name":"Read","input":{"file_path":"src/main.rs"}}]}}), &mut out).unwrap();
    let events = p.frame(json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"read-1","is_error":true,"content":[{"type":"text","text":"File missing"}]}]}}), &mut out).unwrap();
    assert!(
        matches!(&events[0], Event::Tool(t) if t.id == "read-1" && t.state == ToolState::Failed && t.output == "File missing")
    );
    assert_eq!(p.tools.len(), 1);
}
#[test]
fn claude_streaming_arguments_are_consumed_once_and_released_at_block_end() {
    let mut p = protocol(Kind::Claude);
    let mut stream = |event| {
        p.frame(
            json!({"type":"stream_event","event":event}),
            &mut Vec::new(),
        )
        .unwrap()
    };
    for index in [2, 3] {
        stream(json!({"type":"content_block_start","index":index,
            "content_block":{"type":"tool_use","id":format!("write-{index}"),"name":"Write"}}));
    }
    let delta = |index, part| {
        json!({"type":"content_block_delta","index":index,
        "delta":{"type":"input_json_delta","partial_json":part}})
    };
    assert!(stream(delta(2, r#"{"file":{"path":"foo.rs"}"#)).is_empty());
    assert!(stream(delta(3, r#"{"invalid":}"#)).is_empty());
    assert!(stream(delta(2, r#","text":"a }"#)).is_empty());
    let events = stream(delta(2, "b\"} \n"));
    assert!(
        matches!(&events[..], [Event::Tool(tool)] if tool.id=="write-2" && serde_json::from_str::<Value>(&tool.input).unwrap()["text"]=="a }b")
    );
    assert!(stream(delta(2, "  ")).is_empty());
    stream(json!({"type":"content_block_stop","index":2}));
    stream(json!({"type":"content_block_stop","index":3}));
    assert!(p.claude_tools.is_empty());
    assert!(p.tools["write-3"].input.is_empty());
}

#[test]
fn claude_partial_tool_input_waits_until_it_parses() {
    let mut p = protocol(Kind::Claude);
    let mut out = Vec::new();
    p.frame(json!({"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"sh","name":"Bash"}}}), &mut out).unwrap();
    let events = p.frame(json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\": \"git status"}}}), &mut out).unwrap();
    assert!(events.is_empty());
    assert_eq!(p.tools["sh"].input, "");
    let events = p.frame(json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":" --short\"}"}}}), &mut out).unwrap();
    let Event::Tool(call) = &events[0] else {
        panic!()
    };
    assert_eq!(call.input, r#"{"command": "git status --short"}"#);
}

#[test]
fn codex_plan_turns_request_blocking_decisions_without_changing_the_bot_setting() {
    for (plan, expected) in [(false, "default"), (true, "plan")] {
        let mut p = protocol(Kind::Codex);
        p.request.settings.plan = plan;
        p.request.settings.access = AccessMode::ReadOnly;
        p.request.provider_id = Some("saved".into());
        let mut out = Vec::new();
        p.frame(
            json!({"id":2,"result":{"thread":{"id":"saved"},"model":"review-model"}}),
            &mut out,
        )
        .unwrap();
        let request: Value = serde_json::from_slice(&out).unwrap();
        let params = &request["params"];
        assert_eq!(request["method"], "turn/start");
        assert_eq!(params["collaborationMode"]["mode"], expected);
        let settings = &params["collaborationMode"]["settings"];
        assert_eq!(settings["model"], "review-model");
        assert_eq!(p.request.settings.plan, plan);
        if plan {
            assert!(settings["developer_instructions"]
                .as_str()
                .unwrap()
                .contains("synchronous tool named request_user_input"));
            assert_eq!(params["sandboxPolicy"]["type"], "readOnly");
            assert_eq!(params["approvalPolicy"], "never");
            let events = p.frame(json!({"id":7,"method":"item/tool/requestUserInput","params":{
                "threadId":"saved", "isBlocking":true,"autoResolutionMs":null,
                "questions":[{"id":"closing","question":"Keep the full set?", "options":[{"label":"Yes"},{"label":"No"}]}]
            }}),&mut out).unwrap();
            assert!(matches!(&events[..],[Event::Question(q)] if q.auto_resolve_at.is_none()));
        } else {
            assert!(settings["developer_instructions"].is_null());
        }
    }
}

#[test]
fn codex_emits_a_completed_plan_once_even_when_the_preview_differs() {
    let item = json!({"id":"answer","type":"plan","text":"Keep relative times."});
    for (completed, interrupted) in [(true, false), (false, false), (false, true)] {
        let mut p = protocol(Kind::Codex);
        p.request.settings.plan = true;
        let mut out = Vec::new();
        let mut events = p
            .frame(
                json!({"method":"item/plan/delta","params":{
                    "itemId":"answer","delta":"Keep exact dates."
                }}),
                &mut out,
            )
            .unwrap();
        assert!(events.is_empty());
        if completed {
            events.extend(
                p.frame(
                    json!({"method":"item/completed","params":{"item":item}}),
                    &mut out,
                )
                .unwrap(),
            );
        }
        let status = if interrupted {
            "interrupted"
        } else {
            "completed"
        };
        events.extend(
            p.frame(
                json!({"method":"turn/completed","params":{
                    "turn":{"status":status,"items":[item]}
                }}),
                &mut out,
            )
            .unwrap(),
        );
        if interrupted {
            assert_eq!(events, vec![Event::Done]);
        } else {
            assert_eq!(
                events,
                vec![
                    Event::BeginAssistant,
                    Event::Text("Keep relative times.".into()),
                    Event::Done
                ]
            );
        }
    }
}

#[test]
fn read_only_and_plan_turns_decline_mcp_confirmations_while_supervised_turns_still_ask() {
    let form = json!({"id":101,"method":"mcpServer/elicitation/request","params":{
        "mode":"form","message":"Confirm this action?","requestedSchema":{
            "type":"object","properties":{"yes":{"type":"boolean"}},"required":["yes"]
        }
    }});
    for (mode, plan) in [
        (AccessMode::ReadOnly, false),
        (AccessMode::FullAccess, true),
    ] {
        let mut p = protocol(Kind::Codex);
        p.request.settings.access = mode;
        p.request.settings.plan = plan;
        let mut out = Vec::new();
        assert!(p.frame(form.clone(), &mut out).unwrap().is_empty());
        let reply: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(reply["result"]["action"], "decline");
        assert!(reply["result"]["content"].is_null());
        assert!(p.approvals.is_empty());
        out.clear();
        assert!(p
            .respond(
                Control {
                    id: "101".into(),
                    decision: Decision::Allow
                },
                &mut out
            )
            .unwrap()
            .is_none());
        assert!(out.is_empty());
    }
    let mut p = protocol(Kind::Codex);
    let mut out = Vec::new();
    assert!(matches!(
        p.frame(form, &mut out).unwrap().as_slice(),
        [Event::Approval(_)]
    ));
    assert!(out.is_empty());
}

#[test]
fn managed_codex_start_and_resume_rebuild_shared_roots_for_every_turn() {
    for resume in [false, true] {
        for (access, plan, expected) in [
            (AccessMode::Auto, false, "workspaceWrite"),
            (AccessMode::AutoAcceptEdits, false, "workspaceWrite"),
            (AccessMode::Supervised, false, "readOnly"),
            (AccessMode::ReadOnly, false, "readOnly"),
            (AccessMode::FullAccess, true, "readOnly"),
        ] {
            let mut p = protocol(Kind::Codex);
            p.request.provider_id = resume.then(|| "thread".into());
            p.request.cwd = "/first/subfolder".into();
            p.request.settings.access = access;
            p.request.settings.plan = plan;
            p.request.settings.filesystem_roots = Some(vec!["/first".into(), "/second".into()]);
            let mut out = Vec::new();
            p.frame(json!({"id":1,"result":{}}), &mut out).unwrap();
            p.frame(
                json!({"id":2,"result":{"thread":{"id":"thread"}}}),
                &mut out,
            )
            .unwrap();
            let frames = String::from_utf8_lossy(&out)
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .filter(|f| f["method"] != "initialized")
                .collect::<Vec<_>>();
            assert_eq!(frames.len(), 2);
            assert_eq!(
                frames[0]["method"],
                if resume {
                    "thread/resume"
                } else {
                    "thread/start"
                }
            );
            assert_eq!(frames[1]["method"], "turn/start");
            for frame in &frames {
                let params = &frame["params"];
                assert_eq!(
                    params["runtimeWorkspaceRoots"],
                    json!(["/first", "/second"])
                );
                assert_eq!(params["sandboxPolicy"]["type"], expected);
                if expected == "workspaceWrite" {
                    assert_eq!(
                        params["sandboxPolicy"]["writableRoots"],
                        json!(["/first/subfolder", "/first", "/second"])
                    );
                } else {
                    assert!(params["sandboxPolicy"].get("writableRoots").is_none());
                }
                if access == AccessMode::Auto {
                    assert_eq!(params["approvalsReviewer"], "auto_review");
                    // Committing, installing and other work outside the
                    // sandbox can be requested. The reviewer decides.
                    assert_eq!(params["approvalPolicy"], "on-request");
                }
            }
        }
    }
}

#[test]
fn claude_remember_only_returns_matching_rules_for_this_chat() {
    let suggestion = |destination: &str, tool: &str| {
        json!({
            "destination":destination, "type":"addRules","behavior":"allow",
            "rules":[{"toolName":tool,"ruleContent":"cargo test:*"}]
        })
    };
    let session = suggestion("session", "Bash");
    let durable = suggestion("localSettings", "Bash");
    let other = suggestion("session", "Write");
    let mode = json!({"type":"setMode","mode":"acceptEdits","destination":"session"});
    for (suggestions, suppressed, decision, visible, remember) in [
        (json!([]), false, Decision::Session, false, false),
        (
            json!([durable, other, mode]),
            false,
            Decision::Session,
            false,
            false,
        ),
        (json!([session]), true, Decision::Session, false, false),
        (json!([session]), false, Decision::Allow, true, false),
        (json!([session]), false, Decision::Deny, true, false),
        (
            json!([session, durable, other, mode]),
            false,
            Decision::Session,
            true,
            true,
        ),
    ] {
        let mut claude = protocol(Kind::Claude);
        let mut out = Vec::new();
        let events = claude.frame(json!({
            "type":"control_request","request_id":"q1","request":{
                "subtype":"can_use_tool","tool_name":"Bash","input":{"command":"cargo test"},
                "permission_suggestions":suggestions,"suppress_always_allow_rule":suppressed
            }
        }), &mut out).unwrap();
        let [Event::Approval(approval)] = events.as_slice() else {
            panic!("Expected one approval")
        };
        assert!(out.is_empty());
        assert_eq!(approval.can_remember, visible);
        assert_eq!(approval.detail.contains("cargo test:*"), visible);
        let deny = matches!(decision, Decision::Deny);
        claude
            .respond(
                Control {
                    id: approval.id.clone(),
                    decision,
                },
                &mut out,
            )
            .unwrap();
        let response: Value = serde_json::from_slice(&out).unwrap();
        let answer = &response["response"]["response"];
        assert_eq!(answer["behavior"], if deny { "deny" } else { "allow" });
        assert_eq!(
            answer["updatedPermissions"],
            if remember {
                json!([session])
            } else {
                Value::Null
            }
        );
    }
}

#[test]
fn codex_approvals_show_every_scope_alongside_the_reason_and_resolve_once() {
    let scopes = json!({
        "fileSystem":{"read":["/build/data","/build/schema"],"write":["/build/out"]},
        "network":{"enabled":true},
        "other":{"allow":"additional scope"}
    });
    for decision in [Decision::Allow, Decision::Deny] {
        let approved = matches!(decision, Decision::Allow);
        let mut codex = protocol(Kind::Codex);
        codex.request.settings.filesystem_roots = Some(vec!["/work".into()]);
        let mut out = Vec::new();
        let events = codex
            .frame(
                json!({
                    "id":42,"method":"item/permissions/requestApproval",
                    "params":{"reason":"Run release checks","permissions":scopes}
                }),
                &mut out,
            )
            .unwrap();
        let [Event::Approval(request)] = events.as_slice() else {
            panic!("Expected one approval")
        };
        assert!(out.is_empty());
        assert!(!request.can_remember);
        for text in [
            "Run release checks",
            "Read",
            "/build/data",
            "/build/schema",
            "Write",
            "/build/out",
            "Network access",
            "additional scope",
        ] {
            assert!(
                request.detail.contains(text),
                "Missing {text} in {}",
                request.detail
            );
        }
        let control = || Control {
            id: request.id.clone(),
            decision: decision.clone(),
        };
        assert_eq!(
            codex.respond(control(), &mut out).unwrap(),
            Some(Event::ApprovalResolved(request.id.clone()))
        );
        let response: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(response["id"], 42);
        assert_eq!(response["result"]["scope"], "turn");
        assert_eq!(
            response["result"]["permissions"],
            if approved { scopes.clone() } else { json!({}) }
        );
        out.clear();
        assert_eq!(codex.respond(control(), &mut out).unwrap(), None);
        assert!(out.is_empty());
    }
}

#[test]
fn codex_file_and_network_prompts_show_the_target_before_deciding() {
    let mut codex = protocol(Kind::Codex);
    codex.request.settings.filesystem_roots = Some(vec!["/work".into()]);
    for (id, method, params, expected) in [
        (
            1,
            "item/fileChange/requestApproval",
            json!({"reason":"Update docs","grantRoot":"/docs/guide"}),
            vec!["Update docs", "/docs/guide"],
        ),
        (
            2,
            "item/commandExecution/requestApproval",
            json!({
                "reason":"Run tests","command":"cargo test","networkApprovalContext":{"host":"index.crates.io","protocol":"https"},
                "additionalPermissions":{"fileSystem":{"read":["/fixtures"]}}
            }),
            vec![
                "Run tests",
                "cargo test",
                "index.crates.io",
                "https",
                "/fixtures",
            ],
        ),
    ] {
        let mut out = Vec::new();
        let events = codex
            .frame(json!({"id":id,"method":method,"params":params}), &mut out)
            .unwrap();
        let [Event::Approval(request)] = events.as_slice() else {
            panic!("Expected one approval")
        };
        assert!(out.is_empty());
        for text in expected {
            assert!(
                request.detail.contains(text),
                "Missing {text} in {}",
                request.detail
            );
        }
        assert!(!request.can_remember);
    }
}

#[test]
fn managed_codex_never_auto_approves_an_edit_or_extra_folder_outside_the_grant() {
    for access in [AccessMode::Auto, AccessMode::AutoAcceptEdits] {
        for method in [
            "item/fileChange/requestApproval",
            "item/permissions/requestApproval",
        ] {
            let mut p = protocol(Kind::Codex);
            p.request.settings.access = access;
            p.request.settings.filesystem_roots = Some(vec!["/allowed".into()]);
            let mut out = Vec::new();
            let events = p.frame(json!({
                "id":"request","method":method,
                "params":{"itemId":"change","permissions":{"fileSystem":{"write":["/private"]}}}
            }), &mut out).unwrap();
            assert!(out.is_empty());
            assert!(matches!(events.as_slice(), [Event::Approval(_)]));
        }
    }
}
