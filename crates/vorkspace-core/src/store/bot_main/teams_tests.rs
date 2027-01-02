use super::super::tests::{command, create, setup, submit, team_size};
use super::*;
use crate::{
    bot::{bridge::Call, RequestOrigin},
    store::{HireDecision, TeamSize},
};
use serde_json::{json, Value};

/// A second team with its own folder, whose lead has a chat and a request.
fn video(db: &Store, folder: &std::path::Path) -> (String, String, i64) {
    let mut lead = Roster::load(db).unwrap().draft();
    lead.name = "Mika".into();
    let (mut roster, team) = db
        .create_team(NewTeam {
            name: " Video ".into(),
            lead,
            folders: vec![folder.to_owned()],
            provider: "codex".into(),
            settings: Settings::default(),
        })
        .unwrap();
    let mika = roster.team(&team).unwrap().lead.clone();
    let cwd = folder.to_str().unwrap();
    let settings = Settings {
        access: crate::agent::AccessMode::Auto,
        ..Settings::default()
    };
    let chat = db
        .create_configured("codex", cwd, Some("Mika"), &settings)
        .unwrap()
        .id;
    roster.get_mut(&mika).unwrap().session_id = Some(chat);
    roster.save(db).unwrap();
    submit(db, chat, "film", false, true);
    (team, mika, chat)
}

fn film(db: &Store, chat: i64, id: &str, action: &str, input: Value) -> Call {
    Call {
        request_origin: Some(RequestOrigin {
            session: chat,
            message_id: "film".into(),
        }),
        ..command(db, chat, id, action, input)
    }
}

fn place() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap().join("film");
    std::fs::create_dir(&folder).unwrap();
    (dir, folder)
}

#[test]
fn a_new_team_keeps_the_first_one_exactly_as_it_was() {
    let (_dir, folder) = place();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (_, chief) = setup(&db);
    let before = Roster::load(&db).unwrap();
    let (team, mika, _) = video(&db, &folder);
    let roster = Roster::load(&db).unwrap();
    let path = folder.to_str().unwrap().to_owned();

    assert_eq!(roster.filesystem, before.filesystem);
    assert_eq!(roster.get(&chief).unwrap().projects, before.filesystem);
    assert_eq!(
        roster.get(&mika).unwrap().projects,
        std::slice::from_ref(&path)
    );
    assert_eq!(roster.get(&mika).unwrap().specialty, "Leads Video");
    assert_eq!(db.filesystem_roots().unwrap(), ["/repo".to_owned(), path]);
    assert_eq!(
        team_size(&db).headcount,
        0,
        "another team takes no seats here"
    );

    let rename = |team: Option<&str>, name: &str| {
        let edit = TeamEdit {
            name: name.into(),
            ..TeamEdit::default()
        };
        db.edit_team(team, edit)
    };
    // A name identifies one team, including the first team's default.
    assert!(rename(None, "video").is_err());
    assert!(rename(Some(&team), "Team 1").is_err());
    assert!(rename(Some(&team), "  ").is_err());
    let roster = rename(None, "Software").unwrap();
    assert_eq!(roster.team_label(None), "Software");
    assert_eq!(roster.team_label(Some(&team)), "Video");

    let mut stale = before.draft();
    stale.name = "Mika".into();
    let again = NewTeam {
        name: "Another".into(),
        lead: stale,
        folders: vec![],
        provider: "codex".into(),
        settings: Settings::default(),
    };
    assert!(db.create_team(again).is_err());
    assert_eq!(Roster::load(&db).unwrap().teams.len(), 1, "all or nothing");
}

#[test]
fn a_bot_is_only_given_its_own_teams_folders() {
    let (dir, folder) = place();
    let code = dir.path().canonicalize().unwrap().join("code");
    std::fs::create_dir(&code).unwrap();
    let db = Store::test(&dir.path().join("teams.sqlite")).unwrap();
    db.initialize_main_bot(None).unwrap();
    db.update_filesystem(vec![code.clone()], None).unwrap();
    let (team, mika, chat) = video(&db, &folder);
    let (code, film) = (code.to_str().unwrap(), folder.to_str().unwrap());
    let roster = Roster::load(&db).unwrap();
    let granted = |id: i64, bot: Option<&str>| {
        let mut settings = Settings {
            bot: bot.map(|id| {
                let bot = roster.get(id).unwrap();
                bot.launch_context(crate::store::bot_root(&db), "/app".into())
            }),
            ..Settings::default()
        };
        let session = db.session(id).unwrap().unwrap();
        db.bind_filesystem_for_test(&session, &mut settings)
            .map(|()| settings.filesystem_roots.unwrap())
    };
    assert_eq!(granted(chat, Some(&mika)).unwrap(), [film]);

    // The user's own sessions follow the folder they are in.
    let mine = |cwd: &str| {
        db.create_direct_session("codex", cwd, None, &Settings::default())
            .unwrap()
            .id
    };
    assert_eq!(granted(mine(code), None).unwrap(), [code]);
    assert_eq!(granted(mine(film), None).unwrap(), [film]);

    let bot = roster.get(&mika).unwrap();
    assert_eq!(db.bot_directory(bot, None).unwrap(), film);
    assert!(db.bot_directory(bot, Some(code)).is_err());
    assert!(db.bot_directory(bot, Some("code")).is_err());

    db.update_team_folders(Some(&team), vec![code.into()], Some(film.into()))
        .unwrap_err();
    db.settle_local_submission("film", "completed", None)
        .unwrap();
    let roster = db
        .update_team_folders(Some(&team), vec![code.into()], Some(film.into()))
        .unwrap();
    assert_eq!(roster.get(&mika).unwrap().projects, [code]);
    assert_eq!(roster.filesystem, [code]);
}

#[test]
fn each_lead_runs_its_own_tasks_and_cannot_reach_the_other_teams() {
    let (_dir, folder) = place();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, chief) = setup(&db);
    let (team, mika, chat) = video(&db, &folder);
    let number = std::cell::Cell::new(0);
    let by = |owner: &str, action: &str, input: Value| {
        number.set(number.get() + 1);
        let id = format!("call-{}", number.get());
        let call = if owner == mika {
            film(&db, chat, &id, action, input)
        } else {
            command(&db, session, &id, action, input)
        };
        db.run_work_command(owner, &call)
    };
    by(&chief, "epics.create", json!({"title":"Release"})).unwrap();
    by(
        &chief,
        "tasks.create",
        json!({"title":"Fix the export","epic":"E-1"}),
    )
    .unwrap();
    by(&mika, "epics.create", json!({"title":"Launch film"})).unwrap();
    by(
        &mika,
        "tasks.create",
        json!({"title":"Cut the intro","epic":"E-2"}),
    )
    .unwrap();
    assert_eq!(
        db.ticket("T-2").unwrap().team.as_deref(),
        Some(team.as_str())
    );

    for (owner, mine, theirs) in [(&chief, "T-1", "T-2"), (&mika, "T-2", "T-1")] {
        let tasks = by(owner, "tasks.list", json!({})).unwrap();
        assert_eq!(tasks["total"], 1);
        assert_eq!(tasks["tasks"][0]["id"], mine);
        assert_eq!(by(owner, "epics.list", json!({})).unwrap()["total"], 1);
        assert!(by(owner, "tasks.read", json!({"id":theirs})).is_err());
        assert!(by(owner, "tasks.log", json!({"id":theirs,"note":"Hi"})).is_err());
        assert!(by(owner, "tasks.update", json!({"id":theirs,"status":"done"})).is_err());
        assert!(by(
            owner,
            "tasks.update",
            json!({"id":mine,"dependencies":[theirs]})
        )
        .is_err());
        by(owner, "tasks.update", json!({"id":mine,"status":"done"})).unwrap();
    }
    assert!(by(&mika, "epics.update", json!({"id":"E-1","title":"Mine"})).is_err());
    assert!(by(&mika, "tasks.create", json!({"title":"Help","owner":chief})).is_err());
    assert!(by(&mika, "tasks.create", json!({"title":"Help","epic":"E-1"})).is_err());

    // The user can hand a task to another team. Its epic stays behind.
    db.edit_work("tasks.update", &json!({"id":"T-1","status":"todo"}))
        .unwrap();
    db.edit_work("tasks.update", &json!({"id":"T-1","owner":mika}))
        .unwrap();
    let moved = db.ticket("T-1").unwrap();
    assert_eq!((moved.team, moved.epic), (Some(team), None));
}

#[test]
fn hires_and_questions_belong_to_the_lead_who_asked() {
    let (_dir, folder) = place();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, chief) = setup(&db);
    let (team, mika, chat) = video(&db, &folder);
    db.publish_main_action(&chief, &create(&db, session, "first"))
        .unwrap();
    let hire = json!({"name":"Cut","specialty":"Editing","reason":"We keep needing edits."});
    db.publish_main_action(&mika, &film(&db, chat, "second", "bots.create", hire))
        .unwrap();
    let ask = json!({"question":"Which song?"});
    db.publish_main_action(&mika, &film(&db, chat, "ask", "user.ask", ask))
        .unwrap();
    assert!(db.bot_question(session).unwrap().is_none());

    // Saving the layout must not retire another team's proposal.
    let state = db.ui_state().unwrap().unwrap();
    assert!(!db.save_ui_state_with_hires(&state).unwrap());
    let proposals = db.team().unwrap().proposals;
    assert_eq!(proposals.len(), 2);
    let cut = proposals
        .iter()
        .find(|p| p.candidate.name == "Cut")
        .unwrap();
    let roster = Roster::load(&db).unwrap();
    let size = db.team().unwrap().size(&roster, Some(&mika));
    assert_eq!(
        size,
        TeamSize {
            headcount: 0,
            budget: 5
        }
    );
    let roster = db.review_hire(&cut.id, HireDecision::Hire(size)).unwrap();
    let hired = roster.bots.iter().find(|bot| bot.name == "Cut").unwrap();
    assert_eq!(hired.team.as_deref(), Some(team.as_str()));
    assert_eq!(hired.projects, [folder.to_str().unwrap()]);
    assert_eq!(team_size(&db).headcount, 0);
    assert!(db.archive_teammate(&mika, "Mika", Some(chat)).is_err());
}

#[test]
fn removing_a_team_waits_for_its_work_and_its_lead_can_come_back() {
    let (_dir, folder) = place();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (_, chief) = setup(&db);
    let (team, mika, chat) = video(&db, &folder);
    db.edit_work("tasks.create", &json!({"title":"Cut","owner":mika}))
        .unwrap();
    assert!(db.remove_team(&team).unwrap_err().contains("open tasks"));
    db.edit_work("tasks.update", &json!({"id":"T-1","status":"cancelled"}))
        .unwrap();
    assert!(db.remove_team(&team).is_err(), "its chat is still replying");
    assert_eq!(Roster::load(&db).unwrap().teams.len(), 1, "all or nothing");
    db.settle_local_submission("film", "completed", None)
        .unwrap();
    let roster = db.remove_team(&team).unwrap();
    assert!(roster.teams.is_empty() && roster.get(&mika).is_none());
    assert_eq!(db.filesystem_roots().unwrap(), ["/repo"]);

    let archived = db.team().unwrap().archived.remove(0);
    let size = TeamSize {
        headcount: 0,
        budget: 5,
    };
    let roster = db.restore_teammate(&mika, archived.at, size).unwrap();
    let back = roster.get(&mika).unwrap();
    assert_eq!((back.team.as_ref(), back.session_id), (None, Some(chat)));
    assert!(roster.same_team(&mika, &chief));
}

#[test]
fn a_busy_team_leaves_room_for_the_others() {
    let (_dir, folder) = place();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    setup(&db);
    let (team, mika, _) = video(&db, &folder);
    let mut roster = Roster::load(&db).unwrap();
    let mut cut = roster.draft();
    (cut.name, cut.team) = ("Cut".into(), Some(team.clone()));
    let cut = roster.create(cut).unwrap().id.clone();
    let chief = roster.bots[0].id.clone();
    let mut queue = |bot: &str| {
        let session = db
            .create_configured("codex", "/repo", None, &Settings::default())
            .unwrap()
            .id;
        let tasks = &mut roster.get_mut(bot).unwrap().tasks;
        tasks.push(crate::bot::BotTask {
            ticket: None,
            session,
            title: "Work".into(),
            started_at: session as u64,
            request_origin: None,
            queued_prompt: Some("Go".into()),
            message_id: None,
            peer_request: None,
            peer_hop: 0,
            result: None,
        });
    };
    // The film team asked first, and for more than its share.
    for bot in [&mika, &mika, &cut, &cut, &chief] {
        queue(bot);
    }
    roster.save(&db).unwrap();
    let limit = |session_limit| {
        let edit = TeamEdit {
            name: "Video".into(),
            defaults: TeamDefaults {
                session_limit,
                ..TeamDefaults::default()
            },
            ..TeamEdit::default()
        };
        db.edit_team(Some(&team), edit)
    };
    assert!(limit(Some(0)).is_err());
    limit(Some(2)).unwrap();
    let started = || {
        let (_, ready) = db.take_waiting_sessions().unwrap();
        ready.into_iter().map(|(bot, _, _)| bot).collect::<Vec<_>>()
    };
    assert_eq!(started(), [mika.clone(), mika, chief]);
    assert!(started().is_empty(), "its running sessions still count");
    limit(None).unwrap();
    assert_eq!(started(), [cut.clone(), cut]);
}

#[test]
fn only_the_user_can_put_an_epic_in_another_team() {
    let (_dir, folder) = place();
    let db = Store::test(std::path::Path::new(":memory:")).unwrap();
    let (session, chief) = setup(&db);
    let (team, ..) = video(&db, &folder);
    let epic = json!({"title":"Launch film","team":team});
    db.edit_work("epics.create", &epic).unwrap();
    let board = db
        .edit_work("epics.create", &json!({"title":"Release"}))
        .unwrap();
    let teams: Vec<_> = board.epics.iter().map(|epic| epic.team.clone()).collect();
    assert!(teams.contains(&Some(team)) && teams.contains(&None));
    assert!(db
        .edit_work("epics.create", &json!({"title":"Lost","team":"gone"}))
        .is_err());
    let call = command(&db, session, "epic", "epics.create", epic);
    assert!(db.run_work_command(&chief, &call).is_err());
}
