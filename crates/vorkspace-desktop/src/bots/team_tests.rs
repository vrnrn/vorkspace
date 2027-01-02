use super::*;
use vorkspace_core::bot::bridge::Call;

fn visual(s: &Setup, cx: &mut TestAppContext) -> vorkui::VisualTestContext {
    let mut visual = vorkui::VisualTestContext::from_window(s.window.into(), cx);
    visual.simulate_resize(vorkui::size(px(1200.), px(900.)));
    visual.run_until_parked();
    visual
}

fn seen(v: &mut vorkui::VisualTestContext, id: &str) -> bool {
    v.run_until_parked();
    v.debug_bounds(&id.to_owned().leak()[..]).is_some()
}

fn click(v: &mut vorkui::VisualTestContext, id: &str) {
    v.run_until_parked();
    let bounds = v
        .debug_bounds(&id.to_owned().leak()[..])
        .unwrap_or_else(|| panic!("missing {id}"));
    let center = v.update(|window, _| window.logical_to_platform_bounds(bounds).center());
    v.simulate_click(center, Default::default());
    v.run_until_parked();
}

/// Adds a team through its window and returns the team and its lead.
fn add_video(s: &Setup, folder: &Path, cx: &mut TestAppContext) -> (String, String) {
    s.manager.update(cx, |m, cx| {
        m.settings = None;
        m.changed(cx);
    });
    let v = &mut visual(s, cx);
    click(v, "new-team");
    v.simulate_input("Video");
    // Without a lead there is nothing to create.
    click(v, "team-save");
    assert!(seen(v, "team-window"));
    assert!(
        s.manager.read_with(v, |m, _| m.dialog_open()),
        "above web previews"
    );
    click(v, "team-lead");
    v.simulate_input("Mika");
    let view = s.manager.read_with(v, |m, _| m.team_surface().unwrap());
    view.update(v, |view, cx| {
        view.add_folders(vec![folder.into()]);
        cx.notify();
    });
    assert!(seen(v, "team-folder-remove-0"));
    click(v, "team-save");
    assert!(!seen(v, "team-window"));
    s.manager.read_with(v, |m, _| {
        let team = &m.roster.teams[0];
        assert_eq!(team.name, "Video");
        (team.id.clone(), team.lead.clone())
    })
}

#[test]
fn a_second_team_gets_its_own_group_lead_and_folders() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let film = Path::new(&s.project).join("film");
    std::fs::create_dir(&film).unwrap();
    {
        let v = &mut visual(&s, cx);
        assert!(
            seen(v, "sidebar-bot-button") && !seen(v, "team-"),
            "one team looks as before"
        );
    }
    let (team, lead) = add_video(&s, &film, cx);
    s.manager.read_with(cx, |m, _| {
        assert_eq!(m.active.as_deref(), Some(lead.as_str()));
        let bot = m.roster.get(&lead).unwrap();
        assert_eq!(bot.projects, [film.to_str().unwrap()]);
        assert_ne!(bot.color, bot::COLOR_CHIEF);
        assert!(m.roster.get(&s.id).unwrap().team.is_none());
    });
    let chat = s.manager.read_with(cx, |m, _| m.chats[&lead].clone());
    chat.read_with(cx, |chat, _| {
        assert!(
            chat.settings.bot.as_ref().unwrap().main_bot,
            "it leads from the start"
        )
    });

    let row = format!("bot-rail-{lead}");
    let v = &mut visual(&s, cx);
    assert!(!seen(v, "sidebar-bot-button") && seen(v, "team-") && seen(v, &row));
    click(v, &format!("team-{team}"));
    assert!(!seen(v, &row) && seen(v, &format!("bot-rail-{}", s.id)));
    let folded = |v: &mut vorkui::VisualTestContext| {
        s.window
            .update(v, |shell, _, _| shell.workspace.folded_teams.clone())
            .unwrap()
    };
    assert_eq!(folded(v), std::slice::from_ref(&team));
    click(v, &format!("team-{team}"));
    assert!(seen(v, &row) && folded(v).is_empty());

    // The plus beside a team adds to that team.
    click(v, &format!("team-new-bot-{team}"));
    s.manager.read_with(v, |m, _| {
        let draft = &m.creation.as_ref().unwrap().bot;
        assert_eq!(draft.team.as_ref(), Some(&team));
        assert_eq!(draft.projects, [film.to_str().unwrap()]);
    });
    let any: vorkui::AnyWindowHandle = s.window.into();
    any.update(v, |_, w, cx| {
        s.manager.update(cx, |m, cx| {
            m.cancel_creation(w, cx);
            m.open_team_options(None, None, w, cx);
            assert!(m.menu.take().is_some());
            // Bots stay in their own team when dragged.
            assert!(!m.roster.move_onto(&lead, &s.id));
        })
    })
    .unwrap();
}

#[test]
fn bots_see_their_own_team_and_leads_see_each_other() {
    let cx = &mut TestAppContext::new();
    let s = setup(cx);
    let film = Path::new(&s.project).join("film");
    std::fs::create_dir(&film).unwrap();
    let (_, mika) = add_video(&s, &film, cx);
    s.manager.update(cx, |m, cx| {
        m.set_main_bot(Some(s.id.clone()), cx);
        for (name, team) in [
            ("Rowan", None),
            ("Cut", m.roster.teams[0].id.clone().into()),
        ] {
            let mut bot = m.roster.draft();
            (bot.name, bot.team) = (name.into(), team);
            m.roster.create(bot).unwrap();
        }
        m.save(cx);
    });
    cx.run_until_parked();
    s.manager.read_with(cx, |m, cx| {
        let id = |name: &str| {
            let bot = m.roster.bots.iter().find(|bot| bot.name == name).unwrap();
            bot.id.clone()
        };
        let names = |caller: &str, list: &str| {
            let found = m.list_peers(caller, AccessMode::Auto, &HashMap::new(), cx);
            let bots = found[list].as_array().cloned().unwrap_or_default();
            bots.iter()
                .map(|bot| bot["name"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&s.id, "bots"), ["Rowan"]);
        assert_eq!(names(&s.id, "otherTeams"), ["Mika"]);
        assert_eq!(names(&mika, "bots"), ["Cut"]);
        assert_eq!(names(&id("Cut"), "bots"), ["Mika"]);
        assert!(names(&id("Cut"), "otherTeams").is_empty());

        // Only a lead's own request from the user crosses over, to a lead.
        let call = |asked: bool| Call {
            session: s.session,
            request_id: "send".into(),
            action: "bots.send".into(),
            input: json!({}),
            request_origin: asked.then(|| bot::RequestOrigin {
                session: s.session,
                message_id: "asked".into(),
            }),
            run_id: None,
            peer_request: None,
            peer_hop: 0,
            reply: mpsc::channel().0,
        };
        let send = |from: &str, to: &str, asked: bool| {
            let bot = |id: &str| m.roster.get(id).unwrap();
            m.main_assignment(bot(from), bot(to), &call(asked), cx)
        };
        assert_eq!(send(&s.id, &mika, true), Ok(false));
        assert!(send(&s.id, &mika, false).is_err());
        assert!(send(&s.id, &id("Cut"), true).is_err());
        assert!(send(&id("Rowan"), &mika, true).is_err());
    });
}
