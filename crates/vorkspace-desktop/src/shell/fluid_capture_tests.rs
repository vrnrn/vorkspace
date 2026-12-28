//! Opt-in captures of app surfaces: the shell with several projects and
//! sessions, the tool-heavy chat fixture, and pointer hovers that show their
//! hover states. Each scene gets disposable fixture data.
use super::*;
use vorkspace_core::store::Store;

/// What each capture shows: a name, the session index to open (`None` opens
/// Settings → Appearance), and a hover point in logical points for 1400×900.
const SHOTS: &[(&str, Option<usize>, (f32, f32))] = &[
    ("rest", Some(0), (1390., 890.)),
    ("home", Some(0), (1390., 890.)),
    ("home-work", Some(0), (1390., 890.)),
    ("home-work-narrow", Some(0), (850., 610.)),
    ("home-compact", Some(0), (1390., 890.)),
    ("home-compact-narrow", Some(0), (850., 610.)),
    ("home-skill", Some(0), (1390., 890.)),
    ("home-skill-narrow", Some(0), (850., 610.)),
    ("first-run-narrow", None, (850., 610.)),
    ("home-team", Some(0), (1390., 890.)),
    ("home-team-narrow", Some(0), (850., 610.)),
    ("home-team-new", Some(0), (1390., 890.)),
    ("home-team-new-narrow", Some(0), (850., 610.)),
    ("home-team-review", Some(0), (1390., 890.)),
    ("home-team-review-narrow", Some(0), (850., 610.)),
    ("home-evidence", Some(0), (1390., 890.)),
    ("home-evidence-narrow", Some(0), (850., 610.)),
    ("home-review", Some(0), (1390., 890.)),
    ("home-review-narrow", Some(0), (850., 610.)),
    ("home-answer", Some(0), (1390., 890.)),
    ("home-clear", Some(0), (1390., 890.)),
    ("home-clear-narrow", Some(0), (850., 610.)),
    ("home-narrow", Some(0), (850., 610.)),
    ("home-answer-narrow", Some(0), (850., 610.)),
    ("hover-session", Some(0), (420., 165.)),
    ("hover-nav", Some(0), (90., 192.)),
    ("hover-tab", Some(0), (720., 20.)),
    ("visuals", Some(5), (1390., 890.)),
    ("mermaid", Some(6), (1390., 890.)),
    ("empty-session", Some(7), (1390., 890.)),
    ("settings", None, (1390., 890.)),
    ("notice", Some(4), (1390., 890.)),
    ("live", Some(2), (1390., 890.)),
    ("menu", Some(0), (1390., 890.)),
    ("tasks", Some(3), (1390., 890.)),
    ("work", Some(0), (1390., 890.)),
    ("approval-inline", Some(0), (1390., 890.)),
    ("model-menu", Some(0), (1390., 890.)),
    ("add-menu", Some(0), (1390., 890.)),
    ("split", Some(0), (1390., 890.)),
    ("split-down", Some(0), (1390., 890.)),
    ("shared-spot", Some(0), (1390., 890.)),
    ("tooltip", Some(0), (551., 271.)),
    ("explorer", Some(0), (1390., 890.)),
    ("first-run", None, (1390., 890.)),
    ("first-run-explorer", None, (1390., 890.)),
    ("first-run-search", None, (1390., 890.)),
    ("quick-open", Some(0), (1390., 890.)),
    ("palette", Some(0), (1390., 890.)),
    ("settings-general", None, (1390., 890.)),
    ("settings-keybindings", None, (1390., 890.)),
    ("settings-providers", None, (1390., 890.)),
    ("settings-chat", None, (1390., 890.)),
    ("file", Some(0), (1390., 890.)),
    ("search", Some(0), (1390., 890.)),
    ("typed", Some(0), (1390., 890.)),
    ("commands", Some(0), (1390., 890.)),
    ("codex-skills-narrow", Some(0), (850., 610.)),
    ("claude-skills", Some(0), (1390., 890.)),
    ("project-menu", Some(0), (1390., 890.)),
    ("session-filter", Some(0), (1390., 890.)),
    ("compact-rail", Some(0), (1390., 890.)),
    ("project-picker", Some(0), (1390., 890.)),
    ("session-menu", Some(0), (1390., 890.)),
    ("rest-narrow", Some(0), (850., 610.)),
    ("settings-narrow", None, (850., 610.)),
    ("project-appearance-narrow", Some(0), (850., 610.)),
    ("palette-narrow", Some(0), (850., 610.)),
    ("project-notifications", Some(0), (1390., 890.)),
    // Bots persist in the shared store, so their scenes run last.
    ("bot", Some(0), (1390., 890.)),
    ("bot-peers", Some(0), (1390., 890.)),
    ("bot-skills", Some(0), (1390., 890.)),
    ("bot-new", Some(0), (1390., 890.)),
    ("bot-look", Some(0), (1390., 890.)),
    ("bot-look-narrow", Some(0), (1390., 890.)),
    ("bot-soul", Some(0), (1390., 890.)),
    ("bot-memory", Some(0), (1390., 890.)),
    ("bot-habits", Some(0), (1390., 890.)),
    ("bot-habit-condition", Some(0), (1390., 890.)),
    ("bot-habit-condition-narrow", Some(0), (850., 610.)),
    ("bot-narrow", Some(0), (850., 610.)),
    ("bot-soul-narrow", Some(0), (850., 610.)),
];

fn seed_project(root: &std::path::Path) {
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"glide\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write("src/main.rs", "fn main() {\n    println!(\"glide\");\n}\n");
    write(
        "src/spring.rs",
        "pub struct Spring {\n    pub position: f64,\n    pub velocity: f64,\n    pub target: f64,\n}\n\nimpl Spring {\n    pub fn landed(&self) -> bool {\n        (self.position - self.target).abs() < 0.01\n    }\n}\n",
    );
    write("src/glide.rs", "pub fn glide() {}\n");
    write("README.md", "# Glide\n");
}

fn rows(pairs: &[(&str, &str)]) -> Vec<vorkspace_core::transcript::Row> {
    pairs
        .iter()
        .map(|(role, text)| vorkspace_core::transcript::Row {
            role: (*role).into(),
            text: (*text).into(),
            first: true,
            sent_at: None,
        })
        .collect()
}

#[test]
#[ignore = "Requires Metal and VORKSPACE_FLUID_CAPTURE_DIR"]
fn fluid_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_FLUID_CAPTURE_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let scratch = tempfile::tempdir().unwrap();
    let project_path = scratch.path().canonicalize().unwrap().join("glide");
    seed_project(&project_path);
    let project = project_path.to_str().unwrap();
    let fixture_db = scratch.path().join("fixtures.sqlite");
    let store = Arc::new(Mutex::new(Store::test(&fixture_db).unwrap()));
    let sessions: Vec<_> = {
        let mut store = locked(&store).unwrap();
        let titles = [
            "Review regression tests",
            "Tune hover states",
            "Spring the sidebar thumb",
            "Obel Mono in code blocks",
            "Fix scroll anchor on resize",
            "Chart the frame budget",
            "Diagram the glide",
            "New session",
        ];
        titles
            .iter()
            .enumerate()
            .map(|(index, title)| {
                let mut session = store.create("codex", project).unwrap();
                let rows = if index == 0 {
                    let mut rows = crate::fixtures::chat().rows;
                    rows.push(vorkspace_core::transcript::Row {
                        role: "user".into(),
                        text: "Show the spring step.".into(),
                        first: true,
                        sent_at: None,
                    });
                    rows.push(vorkspace_core::transcript::Row {
                        role: "assistant".into(),
                        text: "`Spring::step` advances by the exact solution, so the path ignores frame rate:\n\n```rust\npub fn step(&mut self, dt: f64) -> bool {\n    let (position, velocity) = step_spring(&self.config, self.position, self.velocity, self.target, dt);\n    self.position = position;\n    self.velocity = velocity;\n    self.landed()\n}\n```\n\n- Retargeting keeps velocity\n- `GLIDE` lands in 0.18 s".into(),
                        first: true,
                        sent_at: None,
                    });
                    rows
                } else if index == 5 {
                    // Only the charted dashboard, so its chart is in view.
                    let mut transcript = vorkspace_core::transcript::Transcript::default();
                    transcript.begin("user");
                    transcript.append("Chart frame time per build.");
                    transcript.begin("visual");
                    transcript.append(
                        &serde_json::to_string(&vorkspace_core::visual::VisualDocument {
                            id: "example-dashboard".into(),
                            title: "Throughput explorer".into(),
                            source: include_str!("../../fixtures/visuals/visual-dashboard.js")
                                .into(),
                        })
                        .unwrap(),
                    );
                    transcript.rows
                } else if index == 6 {
                    rows(&[
                        ("user", "Diagram how the thumb glides."),
                        (
                            "assistant",
                            "```mermaid\nflowchart LR\n  A[Click a tab] --> B{Measured?}\n  B -- yes --> C([Spring to target])\n  B -- no --> D[Item paints its own fill]\n  C --> E[Land and stop frames]\n```",
                        ),
                    ])
                } else if index == 3 {
                    let mut transcript = vorkspace_core::transcript::Transcript::default();
                    transcript.begin("user");
                    transcript.append("Plan the Obel Mono switch.");
                    transcript.begin("tool");
                    transcript.rows.last_mut().unwrap().text =
                        serde_json::to_string(&vorkspace_core::tool::ToolCall {
                            id: "plan".into(),
                            name: "TodoWrite".into(),
                            input: r#"{"todos":[{"content":"Load Obel Mono at startup","status":"completed"},{"content":"Switch code blocks and readouts","status":"completed"},{"content":"Use a fixed font in the source viewer","status":"in_progress"},{"content":"Drop the Menlo fallback","status":"cancelled"},{"content":"Capture the source viewer","status":"pending"}]}"#.into(),
                            output: String::new(),
                            state: vorkspace_core::tool::ToolState::Completed,
                            display: None,
                        })
                        .unwrap();
                    transcript.begin("assistant");
                    transcript.append("Two of four tasks are done. The source viewer will use Obel Mono.");
                    transcript.rows
                } else if index == 7 {
                    Vec::new()
                } else {
                    vec![
                        vorkspace_core::transcript::Row {
                            role: "user".into(),
                            text: (*title).into(),
                            first: true,
                            sent_at: None,
                        },
                        vorkspace_core::transcript::Row {
                            role: "assistant".into(),
                            text: "Done. `cargo nextest` passes.\n\n---\n\nThe anchor now holds through a resize.".into(),
                            first: true,
                            sent_at: None,
                        },
                    ]
                };
                if !rows.is_empty() {
                    store.write_rows(session.id, 0, &rows).unwrap();
                    store.title(session.id, title).unwrap();
                    session.title = (*title).into();
                    session.has_messages = true;
                }
                session
            })
            .collect()
    };
    // Close SQLite before cloning the fixture so its WAL is checkpointed.
    drop(store);
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    // A comma-separated subset of shot names, to iterate on one surface.
    let only = std::env::var("VORKSPACE_FLUID_CAPTURE_ONLY").ok();
    let zoom = std::env::var("VORKSPACE_FLUID_CAPTURE_ZOOM").ok().map(|s| {
        let percent = s.parse::<u32>().expect("UI zoom percentage");
        use vorkspace_ui::preferences::Preferences;
        assert!(
            (Preferences::MIN_UI_SCALE_PERCENT..=Preferences::MAX_UI_SCALE_PERCENT)
                .contains(&percent)
        );
        percent
    });
    // Screens that keep asking for frames once settled: an idle app should
    // draw nothing until something changes.
    let mut busy: Vec<String> = Vec::new();
    for (name, open, at) in SHOTS {
        if only
            .as_deref()
            .is_some_and(|only| !only.split(',').any(|o| o == *name))
        {
            continue;
        }
        // A "-narrow" shot is its base scene in a small window.
        let file = *name;
        let narrow = file.ends_with("-narrow");
        let base = file.trim_end_matches("-narrow");
        let name = &base;
        let mut state = Workspace::default();
        if let Some(percent) = zoom {
            state.preferences.ui_scale = percent;
        }
        // A first launch: no project, no session, nothing open.
        let first_run = name.starts_with("first-run");
        if *name == "home-compact" {
            state.project_rail_open = false;
        }
        if !first_run {
            state.add_project(project);
            state.project = project.into();
            state.open(sessions[open.unwrap_or(0)].id);
        }
        let saved = serde_json::to_string(&state).unwrap();
        let scene_dir = scratch.path().join(format!("dark-{file}"));
        std::fs::create_dir(&scene_dir).unwrap();
        let scene_db = scene_dir.join("scene.sqlite");
        if !first_run {
            std::fs::copy(&fixture_db, &scene_db).unwrap();
        }
        let store = Arc::new(Mutex::new(Store::test(&scene_db).unwrap()));
        if name.starts_with("home") && *name != "home-clear" {
            home::fixtures::seed_capture(&mut locked(&store).unwrap(), project);
        }
        let summaries = if first_run {
            Vec::new()
        } else {
            sessions.clone()
        };
        let cwd: String = if first_run {
            String::new()
        } else {
            project.into()
        };
        let window = cx
            .open_window(
                if narrow {
                    vorkui::size(px(860.), px(620.))
                } else {
                    vorkui::size(px(1400.), px(900.))
                },
                |_, cx| cx.new_entity(|cx| Shell::new(store, summaries, cwd, Some(saved), cx)),
            )
            .unwrap();
        cx.run_until_parked();
        if let Some(percent) = zoom {
            // Apply the preference before positioning popovers and simulating input.
            cx.update_window(window.into(), |_, w, cx| {
                w.simulate_next_frame(cx);
                w.draw(cx);
                assert!((w.ui_scale() - percent as f32 / 100.).abs() < f32::EPSILON);
            })
            .unwrap();
            cx.run_until_parked();
        }
        if first_run {
            window
                .update(&mut cx, |shell, _, _| {
                    assert!(shell.workspace.project.is_empty());
                    assert!(shell.workspace.active.is_none());
                })
                .unwrap();
        }
        let _home = if name.starts_with("home") {
            let fixture = window
                .update(&mut cx, |shell, window, cx| {
                    let id = sessions[0].id;
                    let answers = (!matches!(*name, "home-clear" | "home-skill")
                        && !name.starts_with("home-team"))
                    .then(|| shell.sessions[&id].update(cx, |v, cx| v.inbox_fixture(cx)));
                    shell.close_title_tabs(&shell.visible_tabs(cx), None, window, cx);
                    answers
                })
                .unwrap();
            cx.run_until_parked();
            if matches!(*name, "home-work" | "home-evidence" | "home-skill") {
                super::home::tests::click(
                    &mut vorkui::VisualTestContext::from_window(window.into(), &mut cx),
                    "home-activity",
                );
                window
                    .update(&mut cx, |shell, _, cx| {
                        shell.inspect_home_work_fixture(false, cx)
                    })
                    .unwrap();
                cx.run_until_parked();
                if matches!(*name, "home-evidence" | "home-skill") {
                    window
                        .update(&mut cx, |shell, _, cx| {
                            shell.inspect_home_work_fixture(true, cx)
                        })
                        .unwrap();
                    cx.run_until_parked();
                }
            }
            if *name == "home-skill" {
                window
                    .update(&mut cx, |shell, w, cx| {
                        shell.inspect_skill_fixture(false, w, cx)
                    })
                    .unwrap();
                cx.run_until_parked();
                window
                    .update(&mut cx, |shell, w, cx| {
                        shell.inspect_skill_fixture(true, w, cx)
                    })
                    .unwrap();
                cx.run_until_parked();
            }
            if name.starts_with("home-team") {
                window
                    .update(&mut cx, |shell, w, cx| {
                        shell.inspect_goal_fixture(name, w, cx)
                    })
                    .unwrap();
                cx.run_until_parked();
                if *name != "home-team-new" {
                    window
                        .update(&mut cx, |shell, window, cx| {
                            shell.inspect_goal_report(*name == "home-team-review", window, cx)
                        })
                        .unwrap();
                    cx.run_until_parked();
                }
            }
            if matches!(*name, "home-answer" | "home-review") {
                window
                    .update(&mut cx, |shell, window, cx| {
                        let id = sessions[0].id;
                        let row = shell.attention(id, cx).unwrap();
                        shell.open_attention(&row, window, cx);
                        if *name == "home-review" {
                            shell.sessions[&id]
                                .update(cx, |chat, cx| chat.focus_pending_approval(window, cx));
                        }
                    })
                    .unwrap();
                cx.run_until_parked();
            }
            fixture
        } else {
            None
        };
        if *name == "live" {
            let id = sessions[2].id;
            window
                .update(&mut cx, |shell, _, cx| {
                    let transcript = shell.sessions[&id].read(cx).transcript.clone();
                    transcript.update(cx, |view, cx| {
                        view.streaming(true, cx);
                        view.patch(
                            2,
                            rows(&[("user", "Keep the thumb under the tab"), ("assistant", "")]),
                            cx,
                        );
                    });
                })
                .unwrap();
            cx.run_until_parked();
        }
        if *name == "tasks" {
            let id = sessions[3].id;
            window
                .update(&mut cx, |shell, _, cx| {
                    let transcript = shell.sessions[&id].read(cx).transcript.clone();
                    transcript.update(cx, |view, cx| {
                        // Open the finished turn's work, where the plan sits.
                        view.open_work(1, cx);
                    });
                })
                .unwrap();
            cx.run_until_parked();
        }
        if *name == "menu" {
            let id = sessions[0].id;
            window
                .update(&mut cx, |shell, w, cx| {
                    shell.open_menu(
                        MenuTarget::Session(id),
                        crate::popover::Anchor::Point(vorkui::point(px(470.), px(200.))),
                        w,
                        cx,
                    )
                })
                .unwrap();
            cx.run_until_parked();
        }
        if *name == "notice" {
            window
                .update(&mut cx, |shell, _, cx| {
                    shell.error = Some("Codex exited with status 1: rate limited.".into());
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
        }
        if open.is_none() && !name.starts_with("first-run") {
            use crate::settings::Section;
            let section = match *name {
                "settings-general" => Section::General,
                "settings-keybindings" => Section::Keybindings,
                "settings-providers" => Section::Providers,
                "settings-chat" => Section::Chat,

                _ => Section::Appearance,
            };
            window
                .update(&mut cx, |shell, window, cx| {
                    shell.open_settings(section, window, cx)
                })
                .unwrap();
            cx.run_until_parked();
        }
        window
            .update(&mut cx, |shell, window, cx| match *name {
                "explorer" | "first-run-explorer" => shell.show_explorer(window, cx),
                "first-run-search" => shell.open_app_search(window, cx),
                "quick-open" => shell.open_quick_open(false, window, cx),
                "palette" => shell.open_quick_open(true, window, cx),
                "file" => shell.open_file(
                    crate::file_tools::file_pane::FileTab {
                        cwd: project.into(),
                        path: format!("{project}/src/spring.rs"),
                    },
                    window,
                    cx,
                ),
                "search" => shell.open_app_search(window, cx),
                "add-menu" => {
                    let view = shell.sessions[&sessions[0].id].clone();
                    view.update(cx, |view, cx| view.toggle_add_menu(window, cx));
                }
                "model-menu" => {
                    let view = shell.sessions[&sessions[0].id].clone();
                    view.update(cx, |view, cx| view.toggle_model_menu(window, cx));
                }
                "split" => shell.split_session(vorkspace_model::pane_layout::SplitDir::Right, cx),
                "split-down" => {
                    shell.split_session(vorkspace_model::pane_layout::SplitDir::Down, cx)
                }
                "shared-spot" => {
                    let [chat, two, three, four] = [0, 1, 2, 3].map(|at| sessions[at].id);
                    shell.workspace.place(two, chat, Edge::Right);
                    shell.workspace.place(three, two, Edge::Bottom);
                    shell.workspace.join(&[four], four, two);
                    shell.open(chat, window, cx);
                }
                "approval-inline" => {
                    let view = shell.sessions[&sessions[0].id].clone();
                    view.update(cx, |view, cx| {
                        view.request_approval_for_test(
                            "capture",
                            "Run cargo nextest run -p vorkspace-desktop",
                        );
                        cx.notify();
                    });
                }
                "project-notifications" => {
                    shell.open_settings(crate::settings::Section::General, window, cx)
                }
                "commands" | "codex-skills" | "claude-skills" => {
                    use vorkspace_core::provider::Kind;
                    let (kind, draft) = match *name {
                        "claude-skills" => (Kind::Claude, "/review"),
                        "codex-skills" => (Kind::Codex, "Check the latest change with $rev"),
                        _ => (Kind::Codex, "/"),
                    };
                    shell.sessions[&sessions[0].id]
                        .clone()
                        .update(cx, |view, cx| {
                            view.sample_commands(kind, cx);
                            view.input
                                .update(cx, |input, cx| input.set_text(draft.into(), cx));
                            window.focus(&view.input.focus_handle(cx), cx);
                        });
                }
                "typed" => {
                    let view = shell.sessions[&sessions[0].id].clone();
                    view.update(cx, |view, cx| {
                        view.input.update(cx, |input, cx| {
                            input.set_text("Spring the composer's submit too".into(), cx)
                        })
                    });
                }
                "compact-rail" => shell.toggle_project_rail(cx),
                "session-filter" => shell.open_menu(
                    MenuTarget::SessionFilter,
                    Anchor::Slot(shell.sidebar.filter_anchor.clone()),
                    window,
                    cx,
                ),
                "project-picker" => shell.open_menu(
                    MenuTarget::Header,
                    Anchor::Slot(shell.sidebar.project_anchor.clone()),
                    window,
                    cx,
                ),
                "session-menu" => shell.open_menu(
                    MenuTarget::Session(sessions[0].id),
                    crate::popover::Anchor::Point(vorkui::point(px(150.), px(640.))),
                    window,
                    cx,
                ),
                "project-menu" => shell.open_menu(
                    MenuTarget::Project(project.into()),
                    crate::popover::Anchor::Point(vorkui::point(px(150.), px(600.))),
                    window,
                    cx,
                ),
                _ => {}
            })
            .unwrap();
        cx.run_until_parked();
        if name.starts_with("bot") {
            let new = *name == "bot-new";
            window
                .update(&mut cx, |shell, w, cx| {
                    let manager = shell.bot_manager();
                    manager.update(cx, |manager, cx| {
                        if new {
                            manager.create(vec![project.into()], w, cx)
                        } else {
                            manager.create_named(vec![project.into()], w, cx);
                            match name.strip_prefix("bot-") {
                                // The bot's own pane, not its settings.
                                None | Some("peers" | "skills") => {
                                    manager.dismiss_settings(w, cx);
                                }
                                Some("look") => manager.open_look_for_capture(w, cx),
                                Some("habit-condition") => {
                                    manager.show_habit_condition_for_capture(cx)
                                }
                                Some(section) => manager.show_settings_section(section, cx),
                            }
                        }
                    });
                    cx.notify();
                })
                .unwrap();
            cx.run_until_parked();
            if *name == "bot-skills" {
                window
                    .update(&mut cx, |shell, window, cx| {
                        let chat = shell.bot_manager().read(cx).chat().unwrap();
                        chat.update(cx, |chat, cx| {
                            chat.sample_commands(vorkspace_core::provider::Kind::Claude, cx);
                            chat.input
                                .update(cx, |input, cx| input.set_text("/".into(), cx));
                            window.focus(&chat.input.focus_handle(cx), cx);
                        });
                    })
                    .unwrap();
                cx.run_until_parked();
            }
            if *name == "bot-peers" {
                window
                    .update(&mut cx, |shell, w, cx| {
                        let manager = shell.bot_manager();
                        // A second Bot, so the first can write to it.
                        manager.update(cx, |manager, cx| {
                            manager.create_named(vec![project.into()], w, cx);
                            manager.dismiss_settings(w, cx);
                        });
                    })
                    .unwrap();
                cx.run_until_parked();
                window
                    .update(&mut cx, |shell, _, cx| {
                        use vorkspace_core::bot::peers;
                        let manager = shell.bot_manager();
                        let sender = manager.read(cx).roster.bots[0].clone();
                        let asked = peers::prompt(&sender, "Draw a coffee mug.", 0).unwrap().0;
                        let answered = peers::answer(&sender, "The mug is done.", 1).unwrap().0;
                        let chat = manager.read(cx).chat().unwrap();
                        chat.update(cx, |chat, cx| {
                            chat.bot_post_reports(
                                &[
                                    ("bot-system", &asked),
                                    ("assistant", "Here it is."),
                                    ("bot-system", &answered),
                                    ("assistant", "The other Bot finished the mug."),
                                ],
                                cx,
                            )
                            .unwrap()
                        });
                    })
                    .unwrap();
                cx.run_until_parked();
            }
        }
        // Diagrams rasterize off the main thread.
        std::thread::sleep(std::time::Duration::from_millis(300));
        cx.run_until_parked();
        // Through the window, not the Shell, so dispatch can update the Shell.
        cx.update_window(window.into(), |_, window, cx| {
            window.simulate_mouse_move(vorkui::point(px(at.0), px(at.1)), cx)
        })
        .unwrap();
        cx.run_until_parked();
        vorkspace_ui::clock::settle_animations(window, &mut cx);
        if !matches!(*name, "live") {
            // The first second may finish a last transition; after that
            // nothing should keep asking.
            let mut frames = 0;
            for step in 0..8 {
                cx.advance_clock(std::time::Duration::from_millis(500));
                let ran = cx
                    .update_window(window.into(), |_, window, cx| {
                        let ran = window.simulate_next_frame(cx);
                        window.draw(cx);
                        ran
                    })
                    .unwrap();
                if step >= 2 {
                    frames += ran;
                }
                cx.run_until_parked();
            }
            if frames > 0 {
                busy.push(format!(
                    "dark-{file}: {frames} frame callbacks in 3 s, idle"
                ));
            }
        }
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("dark-{file}.png")))
            .unwrap();
        if *name == "typed" {
            // Drafts persist per session; later shots start clean.
            window
                .update(&mut cx, |shell, _, cx| {
                    let view = shell.sessions[&sessions[0].id].clone();
                    view.update(cx, |view, cx| {
                        view.input
                            .update(cx, |input, cx| input.set_text(String::new(), cx))
                    });
                })
                .unwrap();
            cx.run_until_parked();
        }
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
        if *name == "notice" {
            // The shell syncs approvals from live sessions, so the toast
            // is drawn on its own, in the theme just painted.
            use crate::notifications::approvals::{
                ApprovalNotices, InputKind, PendingInput, SessionInputs,
            };
            let toast = cx
                .open_window(vorkui::size(px(400.), px(220.)), |_, cx| {
                    let notices = cx.new_entity(|_| ApprovalNotices::default());
                    let sessions = [SessionInputs {
                        session_id: "capture".into(),
                        title: "Fix scroll anchor on resize".into(),
                        provider: "codex".into(),
                        harness: "Codex".into(),
                        pending: vec![PendingInput {
                            request_id: "capture".into(),
                            kind: InputKind::Approval,
                            label: "Run a command".into(),
                            detail: "cargo nextest run -p vorkspace-desktop".into(),
                        }],
                        conversation_focused: false,
                    }];
                    notices.update(cx, |notices, cx| notices.sync(&sessions, cx));
                    notices
                })
                .unwrap();
            cx.run_until_parked();
            vorkspace_ui::clock::settle_animations(toast, &mut cx);
            cx.capture_screenshot(toast.into())
                .unwrap()
                .save(output.join("dark-approval.png"))
                .unwrap();
            cx.update_window(toast.into(), |_, window, _| window.remove_window())
                .unwrap();
        }
    }
    std::fs::write(output.join("idle-frames.txt"), busy.join("\n")).unwrap();
    eprintln!("IDLE-FRAMES {}", busy.len());
    for line in &busy {
        eprintln!("IDLE-FRAMES {line}");
    }
}
