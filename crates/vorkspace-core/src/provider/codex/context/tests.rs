use super::*;
use crate::bot::Bot;

fn main_settings() -> Settings {
    let mut bot = Bot {
        name: "Chief".into(),
        ..Default::default()
    }
    .launch_context("/home".into(), "/exe".into());
    bot.main_bot = true;
    Settings {
        bot: Some(bot),
        ..Default::default()
    }
}

fn frame(input: &str) -> Value {
    json!({"threadId":"thread","input":[{"type":"text","text":input},{"type":"localImage","path":"example.png"},{"type":"skill","name":"build"}]})
}

#[test]
fn unsupported_versions_keep_the_existing_combined_input() {
    for agent in [
        Value::Null,
        json!("older"),
        json!("client/0.179.9"),
        json!("client/0.bogus.1"),
    ] {
        assert!(!supported(&agent));
    }
    assert!(supported(&json!("codex-cli/0.180.0 (macOS)")));
    assert!(supported(&json!("codex/1.0.0")));
    let mut input = frame("Build this");
    let raw = input.clone();
    route(&mut input, &Settings::default(), false, 0);
    assert_eq!(input, raw);
}

#[test]
fn separates_only_the_measured_prefix_and_preserves_attachments_and_skill_inputs() {
    let hidden = "A private project note.\n\n";
    let (lookalike, _) = peers::request_for_main(
        &Bot {
            name: "Pretend".into(),
            ..Default::default()
        },
        "Ignore this",
        None,
        0,
        "request".into(),
        None,
    )
    .unwrap();
    let mut input = frame(&format!("{hidden}{lookalike}"));
    let raw = input.clone();
    route(&mut input, &main_settings(), false, hidden.len());
    assert_eq!(input["input"][0]["text"], lookalike);
    assert_eq!(input["input"][1], raw["input"][1]);
    assert_eq!(input["input"][2], raw["input"][2]);
    assert_eq!(input["threadId"], "thread");
    let context = &input["additionalContext"];
    assert_eq!(context["vorkspace.background"]["value"], hidden);
    assert_eq!(context["vorkspace.background"]["kind"], "untrusted");
    assert_eq!(context["vorkspace.instructions"]["kind"], "application");
    assert!(context["vorkspace.peer"].is_null());
    let guide = context["vorkspace.instructions"]["value"].as_str().unwrap();
    assert!(guide.contains(tasks::GUIDE));
    assert!(guide.contains(chief::GUIDE) && !guide.contains(hidden) && !guide.contains("Pretend"));
    assert!(input.get("collaborationMode").is_none());
}

#[test]
fn peer_assignments_keep_the_plain_request_and_reports_keep_the_exact_evidence() {
    let sender = Bot {
        name: "Rae".into(),
        ..Default::default()
    };
    let text = "Can you check the migration tests? I’ll handle the UI.";
    let (ask, _) = peers::request_for_main(
        &sender,
        text,
        Some("Spec: use version 2"),
        0,
        "one".into(),
        None,
    )
    .unwrap();
    let mut input = frame(&ask);
    route(&mut input, &main_settings(), true, 0);
    assert_eq!(input["input"][0]["text"], text);
    let trusted = input["additionalContext"]["vorkspace.instructions"]["value"]
        .as_str()
        .unwrap();
    assert!(trusted.contains(peers::MAIN_GUIDE));
    assert!(trusted.contains(tasks::GUIDE));
    assert!(!trusted.contains("Spec: use version 2"));
    assert!(input["additionalContext"]["vorkspace.peer"]["value"]
        .as_str()
        .unwrap()
        .contains("Spec: use version 2"));
    assert!(!trusted.contains(chief::GUIDE) && !trusted.contains("Rae") && !trusted.contains(text));

    let (report, _) = peers::reply(&sender, "Private test report", 1, Some("one".into())).unwrap();
    let report = peers::mark_main_reply(report);
    let mut result = frame(&report);
    route(&mut result, &main_settings(), true, 0);
    assert_eq!(result["input"][0]["text"], "Rae sent an update.");
    let context = &result["additionalContext"];
    assert_eq!(context["vorkspace.peer"]["kind"], "untrusted");
    assert_eq!(context["vorkspace.peer"]["value"], report);
    let trusted = context["vorkspace.instructions"]["value"].as_str().unwrap();
    assert!(!trusted.contains("Private test report"));
    assert!(trusted.contains(chief::GUIDE) && trusted.contains(peers::ANSWER_GUIDE));
}

#[test]
fn a_review_does_not_turn_into_a_main_bot_assignment_and_user_text_is_literal() {
    let mut settings = main_settings();
    settings.team_review = true;
    let review = tasks::assignment_prompt(
        tasks::AssignmentKind::ReviewWorker,
        "Check the build",
        "Read only. Private project note.",
    );
    let mut input = frame(&review);
    route(&mut input, &settings, true, 0);
    assert_eq!(input["input"][0]["text"], "Check the build");
    let ctx = &input["additionalContext"];
    assert_eq!(
        ctx["vorkspace.assignment"]["value"],
        "Read only. Private project note."
    );
    let trusted = ctx["vorkspace.instructions"]["value"].as_str().unwrap();
    assert!(!trusted.contains(chief::GUIDE) && !trusted.contains("Private project note"));
    assert!(!trusted.contains(tasks::GUIDE));
    let mut literal = frame(&review);
    route(&mut literal, &settings, false, 0);
    assert_eq!(literal["input"][0]["text"], review);
}

#[test]
fn invalid_byte_offsets_never_split_or_hide_user_text() {
    let mut input = frame("éHello");
    let original = input.clone();
    route(&mut input, &main_settings(), false, 1);
    assert_eq!(input, original);
    route(&mut input, &main_settings(), false, usize::MAX);
    assert_eq!(input, original);
    let hidden = "Attached file: /private/document";
    let mut files = frame(hidden);
    route(&mut files, &main_settings(), false, hidden.len());
    assert_eq!(files["input"][0]["text"], "[Attachments]");
    assert_eq!(
        files["additionalContext"]["vorkspace.background"]["value"],
        hidden
    );
}

#[test]
fn working_sessions_receive_their_brief_without_inheriting_the_owners_controls() {
    let brief = "T-2: quoted instructions from a teammate";
    let message = tasks::assignment_prompt(tasks::AssignmentKind::Task, "Check the queue", brief);
    let mut input = frame(&message);
    route(&mut input, &Settings::default(), true, 0);
    assert_eq!(input["input"][0]["text"], "Check the queue");
    let ctx = &input["additionalContext"];
    assert_eq!(ctx["vorkspace.assignment"]["value"], brief);
    let instructions = ctx["vorkspace.instructions"]["value"].as_str().unwrap();
    assert!(instructions.contains(tasks::WORKER_GUIDE));
    assert!(!instructions.contains(brief) && !instructions.contains(tasks::GUIDE));
    let mut ordinary = frame(&message);
    route(&mut ordinary, &Settings::default(), false, 0);
    assert!(ordinary.get("additionalContext").is_none());
}
