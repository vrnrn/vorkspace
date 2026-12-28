//! Exercise Home on both sides of an actual runner socket with an isolated
//! CLI fixture. The fake provider rejects writes, bridges and extra material.
use super::*;
use vorkspace_core::store::{BotGoal, BotGoalState};
use vorkui::VisualTestContext;

impl Fixture<'_> {
    fn goal_click(&mut self, selector: &str) {
        let visual = &mut VisualTestContext::from_window(self.window.into(), &mut self.cx);
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing {selector}"));
        let point = visual.update(|w, _| w.logical_to_platform_bounds(bounds).center());
        visual.simulate_click(point, Default::default());
        self.cx.run_until_parked();
    }

    fn goal_round(&mut self, participants: &[String], text: &str) -> BotGoal {
        self.start_review(participants, text, false)
    }

    fn start_review(&mut self, participants: &[String], text: &str, through_lead: bool) -> BotGoal {
        self.window
            .update(&mut self.cx, |shell, w, cx| {
                w.resize(vorkui::size(px(1350.), px(1900.)));
                shell.test_goal_home(w, cx);
            })
            .unwrap();
        self.cx.run_until_parked();
        self.window
            .update(&mut self.cx, |shell, w, cx| {
                shell.test_goal_draft(participants, text, w, cx)
            })
            .unwrap();
        self.cx.run_until_parked();
        if through_lead {
            self.goal_click("goal-collect");
        }
        self.goal_click("goal-save");
        self.window
            .update(&mut self.cx, |shell, _, _| {
                shell.test_goal_view().goal.clone()
            })
            .unwrap()
    }

    fn goal_send(&mut self, session: i64) -> String {
        self.goal_click(&format!("goal-preview-{session}"));
        let text = self
            .window
            .update(&mut self.cx, |shell, _, cx| {
                let text = shell.test_goal_review(cx);
                assert!(shell.test_goal_loaded(cx));
                text
            })
            .unwrap();
        self.goal_click("goal-send");
        text
    }
}

/// Drive the same controls as a normal review. The provider checks the
/// exact answer object sent over each socket before it will report success.
#[test]
fn three_identical_request_ids_accept_independent_drafts_and_out_of_order_replies() {
    const TEST: &str = "goal_tests::three_identical_request_ids_accept_independent_drafts_and_out_of_order_replies";
    run(TEST, |root| {
        let (mut app, ids) = fixture(root, TEST, ["Chief", "Tempo", "Sable", "Kit"]);
        let goal = app.goal_round(&ids, "DESKTOP-TEAM-CHECK. CONCURRENT-CHOICES");
        app.goal_click("goal-preview-workers");
        app.goal_click("goal-send");
        app.wait("all three worker forms", |m, cx| {
            ids[1..]
                .iter()
                .all(|id| m.chats[id].read(cx).visible_question("0", cx).is_some())
        });
        let rows = goal
            .workers
            .iter()
            .map(|w| format!("home-attention-{}", w.session))
            .collect::<Vec<_>>();
        app.goal_click(&rows[0]);
        app.goal_click("question-option-0-0");
        for index in [2, 1, 0] {
            app.goal_click("rail-home");
            app.goal_click(&rows[index]);
            if index != 0 {
                app.goal_click(&format!("question-option-0-{index}"));
            }
            app.goal_click("question-answer");
            app.wait_for(
                &ids[index + 1],
                [
                    "Tempo received Harbor",
                    "Sable received Relay",
                    "Kit received Glass",
                ][index],
            );
        }
        app.goal_click("rail-home");
        app.goal_click("home-activity");
        app.goal_click("goal-preview-all");
        app.goal_click("goal-send");
        app.wait_for(&ids[0], "VERIFIED-INDIVIDUAL");
        app.goal_click("goal-close");
    });
}

#[test]
fn the_lead_combines_three_decisions_in_one_blocking_form_after_explicit_sharing() {
    const TEST: &str =
        "goal_tests::the_lead_combines_three_decisions_in_one_blocking_form_after_explicit_sharing";
    run(TEST, |root| {
        let (mut app, ids) = fixture(root, TEST, ["Chief", "Tempo", "Sable", "Kit"]);
        let goal = app.start_review(&ids, "DESKTOP-TEAM-CHECK. GROUP-CHOICES", true);
        assert!(goal.collect_questions);
        app.goal_click("goal-preview-workers");
        app.goal_click("goal-send");
        for id in &ids[1..] {
            app.wait_for(id, "options");
        }
        app.goal_click("goal-preview-all");
        assert!(!app.stored(&ids[0]).iter().any(|row| row.is_prompt()));
        app.goal_click("goal-send");
        app.wait("one form for the lead", |m, cx| {
            m.chats[&ids[0]]
                .read(cx)
                .visible_question("0", cx)
                .is_some()
        });
        app.goal_click(&format!("home-attention-{}", goal.lead.session));
        app.goal_click("question-option-2-2");
        app.goal_click("question-answer");
        app.goal_click("question-option-1-1");
        app.goal_click("question-option-0-0");
        app.goal_click("question-answer");
        app.wait_for(&ids[0], "VERIFIED-TOGETHER");
        app.goal_click("rail-home");
        app.goal_click("home-activity");
        app.goal_click("goal-close");
        app.window
            .update(&mut app.cx, |s, _, _| {
                let view = s.test_goal_view();
                assert_eq!(view.goal.state, BotGoalState::Closed);
                assert_eq!(view.goal.approved.len(), 3);
            })
            .unwrap();
    });
}

#[test]
fn a_review_uses_the_real_runner_once_per_member_and_only_selected_excerpts() {
    const TEST: &str =
        "goal_tests::a_review_uses_the_real_runner_once_per_member_and_only_selected_excerpts";
    run(TEST, |root| {
        let (mut app, ids) = fixture(root, TEST, ["Lead", "Piper", "Sage"]);
        let goal = app.goal_round(&ids, "DESKTOP-TEAM-CHECK. Check keyboard focus.");
        assert!(!root.join("home/goal-1").exists());
        for (index, m) in goal.workers.iter().enumerate() {
            let settings = app.manager.read_with(&app.cx, |mngr, cx| {
                mngr.chats[&m.bot_id].read(cx).settings.access
            });
            app.goal_send(m.session);
            app.wait_for(&m.bot_id, &format!("WORKER-EVIDENCE-{}", index + 1));
            app.manager.read_with(&app.cx, |mngr, cx| {
                assert_eq!(mngr.chats[&m.bot_id].read(cx).settings.access, settings);
                assert!(mngr.roster.get(&m.bot_id).unwrap().tasks.is_empty());
            });
        }
        assert!(!root.join("home/goal-lead").exists());
        app.goal_click(&format!("goal-share-{}", goal.workers[0].session));
        let text = app.goal_send(goal.lead.session);
        assert!(text.contains("WORKER-EVIDENCE-1"));
        assert!(!text.contains("WORKER-EVIDENCE-2") && !text.contains("BEYOND-EXCERPT"));
        app.wait_for(&ids[0], "FINAL-EVIDENCE-VERIFIED");
        app.goal_click("goal-close");
        app.window
            .update(&mut app.cx, |shell, _, _| {
                let goal = &shell.test_goal_view().goal;
                assert_eq!(goal.state, BotGoalState::Closed);
                assert_eq!(goal.approved.len(), 1);
                assert_eq!(goal.approved[0].bot_id, ids[1]);
                assert!(goal.lead.result.is_some());
            })
            .unwrap();
        for id in &ids {
            let rows = app.stored(id);
            assert_eq!(
                rows.iter()
                    .filter(|row| row.is_prompt() && row.text.contains("DESKTOP-TEAM-CHECK"))
                    .count(),
                1
            );
        }
    })
}

#[test]
fn ending_a_review_stops_its_worker_and_leaves_the_lead_idle() {
    const TEST: &str = "goal_tests::ending_a_review_stops_its_worker_and_leaves_the_lead_idle";
    run(TEST, |root| {
        let (mut app, ids) = fixture(root, TEST, ["Lead", "Piper"]);
        let goal = app.goal_round(&ids, "DESKTOP-TEAM-CHECK. WAIT-FOR-STOP.");
        let m = &goal.workers[0];
        app.goal_send(m.session);
        app.wait("worker reached the controlled wait", |manager, cx| {
            root.join("home/goal-started").exists()
                && manager.chats[&m.bot_id]
                    .read(cx)
                    .running_goal(&m.message_id)
                    .is_some()
        });
        app.goal_click("goal-end");
        app.goal_click("goal-end");
        app.wait("worker stopped", |manager, cx| {
            manager.chats[&m.bot_id].read(cx).bot_settled()
        });
        app.release("stop");
        app.window
            .update(&mut app.cx, |shell, _, _| {
                let view = shell.test_goal_view();
                assert_eq!(view.goal.state, BotGoalState::Cancelled);
                assert!(view.goal.lead.result.is_none());
                assert!(view.goal.workers[0].result.is_none());
            })
            .unwrap();
        assert!(!root.join("home/goal-lead").exists());
        assert!(app.stored(&ids[0]).iter().all(|row| !row.is_prompt()));
    })
}

#[test]
fn a_persisted_end_survives_a_restart_before_stop_reaches_the_worker() {
    use crate::conversation::turn_driver;
    const TEST: &str =
        "goal_tests::a_persisted_end_survives_a_restart_before_stop_reaches_the_worker";
    run(TEST, |root| {
        let (mut app, ids) = fixture(root, TEST, ["Lead", "Piper"]);
        let goal = app.goal_round(&ids, "DESKTOP-TEAM-CHECK. WAIT-FOR-STOP.");
        let m = &goal.workers[0];
        app.goal_send(m.session);
        app.wait("worker reached the controlled wait", |_, _| {
            root.join("home/goal-started").exists()
        });

        let database = root.join("data/vorkspace.db");
        let project = root.join("project").to_string_lossy().into_owned();
        let endpoint = Endpoint::for_database(&database).unwrap();
        let active = endpoint.active().unwrap();
        assert_eq!(active.len(), 1);
        let expected = active[0].id.clone();
        // Emulate quitting between the database commit and the Stop request.
        let store = Store::open_vorkspace(&database).unwrap();
        store.cancel_bot_goal(&goal.id).unwrap();
        let store: Database = Arc::new(Mutex::new(store));
        let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
        vorkspace_ui::clock::use_test_clock(&cx);
        cx.update(|cx| {
            turn_driver::install(Ok(endpoint.clone()), active, cx);
            assert_eq!(
                turn_driver::goal_run(&store, m, cx).as_ref(),
                Some(&expected)
            );
            let mut different = m.clone();
            different.message_id.push_str("-new");
            assert!(!turn_driver::stop_goal_run(
                &store, &different, &expected, cx
            ));
            assert!(!turn_driver::stop_goal_run(&store, m, "stale", cx));
            assert!(turn_driver::pending_stops(cx).is_empty());
        });
        let window = cx
            .open_window(vorkui::size(px(1440.), px(900.)), |_, cx| {
                cx.new_entity(|cx| Shell::new(store.clone(), Vec::new(), project, None, cx))
            })
            .unwrap();
        let manager = window
            .update(&mut cx, |shell, _, _| shell.bot_manager())
            .unwrap();
        let mut next = Fixture {
            root,
            cx,
            _runner: app._runner,
            manager,
            window,
        };
        next.wait("the rejoined review stops", |manager, cx| {
            turn_driver::goal_run(&store, m, cx).is_none()
                && manager.chats[&m.bot_id].read(cx).bot_settled()
        });
        assert!(endpoint.active().unwrap().is_empty());
        assert!(!root.join("home/goal-lead").exists());
        next.send(&m.bot_id, "work-later");
        next.cx.update(|cx| {
            assert!(!turn_driver::stop_goal_run(&store, m, &expected, cx));
        });
        next.release("later");
        next.wait_for(&m.bot_id, "answer-later");
    })
}
