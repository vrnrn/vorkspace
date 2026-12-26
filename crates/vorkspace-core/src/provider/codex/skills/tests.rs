use super::*;

fn request(cwd: &std::path::Path) -> Request {
    Request {
        kind: Kind::Codex,
        binary: cwd.join("codex-fixture"),
        cwd: cwd.into(),
        prompt: "$review Check the change".into(),
        provider_id: Some("existing-thread".into()),
        model: None,
        settings: Settings::default(),
    }
}

#[test]
fn only_enabled_invocable_skills_from_this_project_are_offered() {
    let result = json!({"data":[
        {"cwd":"/other","skills":[{"name":"elsewhere","enabled":true,"path":"/other/SKILL.md"}]},
        {"cwd":"/work","skills":[
            {"name":"review","path":"/disabled","enabled":false},
            {"name":"review","path":"/enabled","enabled":true,"description":"long",
                "shortDescription":"legacy","interface":{"shortDescription":"Review a change"}},
            {"name":"review","path":"/duplicate","enabled":true},
            {"name":"My_plugin:build-2","path":"skill://plugin/build","enabled":true,"shortDescription":"Build"},
            {"name":"compact","path":"/compact","enabled":true,"description":"Compact images"},
            {"name":"absent","path":"/absent"},
            {"name":"missing-path","enabled":true},
            {"name":"bad name","path":"/bad","enabled":true},
            {"name":"$sigil","path":"/bad","enabled":true},
            {"name":"bad/name","path":"/bad","enabled":true}
        ]}
    ]});
    let commands = skills_for(std::path::Path::new("/work"), &result).unwrap();
    assert_eq!(commands.len(), 3);
    for command in &commands {
        assert_eq!(command.source, Kind::Codex);
        assert_eq!(command.origin.as_deref(), Some("skill"));
        assert_eq!(command.invocation, command.name);
    }
    assert_eq!(commands[0].skill_path.as_deref(), Some("/enabled"));
    assert_eq!(commands[0].description, "Review a change");
    assert_eq!(commands[1].name, "My_plugin:build-2");
    assert_eq!(commands[1].description, "Build");
    assert_eq!(commands[2].invocation, "compact");
    assert_eq!(commands[2].description, "Compact images");
    assert!(skills_for(std::path::Path::new("/missing"), &result).is_err());
}

#[test]
fn discovery_lists_skills_without_starting_or_resuming_a_thread() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let request = request(dir.path());
    std::fs::write(
        &request.binary,
        r#"#!/usr/bin/env python3
import json, os, sys
assert sys.argv[1:] == ["app-server"]
init = json.loads(input())
assert init["method"] == "initialize"
print(json.dumps({"id":init["id"], "result":{}}), flush=True)
assert json.loads(input()) == {"method":"initialized"}
query = json.loads(input())
assert query["method"] == "skills/list"
[cwd] = query["params"]["cwds"]
assert os.path.samefile(cwd, os.getcwd())
print(json.dumps({"id":2,"result":{"thread":{"id":"stray"}}}), flush=True)
print(json.dumps({"method":"currentTime/read","id":query["id"]}), flush=True)
assert "currentTimeAt" in json.loads(input())["result"]
skill = {"name":"review", "enabled":True, "path":cwd+"/SKILL.md"}
print(json.dumps({"id":query["id"],"result":{"data":[{"cwd":cwd,"skills":[skill]}]}}), flush=True)
"#,
    )
    .unwrap();
    std::fs::set_permissions(&request.binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let commands = discover_commands(request, Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "review");
}

#[test]
fn discovery_obeys_cancellation_and_deadline_without_prompting() {
    let dir = tempfile::tempdir().unwrap();
    let request = request(dir.path());
    let error = discover_commands(request.clone(), Arc::new(AtomicBool::new(true))).unwrap_err();
    assert_eq!(error, "Stopped");

    let mut protocol = Protocol::new(request);
    protocol.command_probe = true;
    let mut out = Vec::new();
    protocol
        .frame(json!({"id":1,"result":{}}), &mut out)
        .unwrap();
    out.clear();
    let expired = Instant::now() - Duration::from_secs(11);
    assert_eq!(
        protocol.lifecycle_tick(expired, &mut out).unwrap_err(),
        "Command discovery timed out"
    );
    assert!(!protocol.interrupt(&mut out).unwrap());
    assert!(!protocol.prompted && out.is_empty());
}

#[test]
fn selected_skills_reach_the_opening_turn_and_typed_mentions_stay_text() {
    let mut request = request(std::path::Path::new("/work"));
    request.prompt = "$review $test and $typed".into();
    request.settings.codex_skills = vec![
        ("review".into(), "/one/SKILL.md".into()),
        ("test".into(), "/two/SKILL.md".into()),
    ];
    assert!(serde_json::to_value(&request.settings)
        .unwrap()
        .get("codex_skills")
        .is_none());
    let mut protocol = Protocol::new(request);
    let mut out = Vec::new();
    protocol
        .frame(
            json!({"id":2,"result":{"thread":{"id":"existing-thread"}}}),
            &mut out,
        )
        .unwrap();
    let frame: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(frame["method"], "turn/start");
    assert_eq!(
        frame["params"]["input"],
        json!([
            {"type":"text","text":"$review $test and $typed"},
            {"type":"skill","name":"review","path":"/one/SKILL.md"},
            {"type":"skill","name":"test","path":"/two/SKILL.md"}
        ])
    );
}

#[test]
fn cancelling_pending_discovery_reaps_the_child_without_a_turn_interrupt() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let request = request(dir.path());
    std::fs::write(
        &request.binary,
        r#"#!/bin/sh
IFS= read -r init
echo '{"id":1,"result":{}}'
IFS= read -r initialized
IFS= read -r query
echo $$ > pid
echo "$query" > staging && mv staging query
IFS= read -r unexpected && echo "$unexpected" > unexpected
"#,
    )
    .unwrap();
    std::fs::set_permissions(&request.binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let stopped = cancel.clone();
    let child = thread::spawn(move || discover_commands(request, stopped));
    let query = dir.path().join("query");
    while !query.exists() && !child.is_finished() {
        thread::sleep(Duration::from_millis(5));
    }
    let pid = std::fs::read_to_string(dir.path().join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let stamp = process::identity(pid).expect("waiting for the skill list");
    cancel.store(true, Ordering::Release);
    assert_eq!(child.join().unwrap().unwrap_err(), "Stopped");
    assert_ne!(process::identity(pid), Some(stamp));
    assert!(std::fs::read_to_string(query)
        .unwrap()
        .contains("skills/list"));
    assert!(!dir.path().join("unexpected").exists());
}
