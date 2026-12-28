use super::*;
use crate::shell::home::tests::{click, work_window};
use vorkui::{TestAppContext, VisualTestContext};

impl Shell {
    pub(crate) fn test_goal_home(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.show_home(w, cx);
    }

    pub(crate) fn test_goal_draft(
        &mut self,
        ids: &[String],
        goal: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_goal(w, cx);
        self.fill_goal_for_test(ids, goal, cx);
    }

    pub(crate) fn test_goal_view(&self) -> &BotGoalView {
        let state = &self.pages.home.goals;
        assert!(state.error.is_none(), "{:?}", state.error);
        assert!(state.read_error.is_none(), "{:?}", state.read_error);
        state.selected().expect("No current goal")
    }

    pub(crate) fn test_goal_review(&self, cx: &App) -> String {
        let state = &self.pages.home.goals;
        let review = state
            .preview
            .as_ref()
            .and_then(|reviews| reviews.first())
            .unwrap_or_else(|| panic!("Missing review. {:?}", state.error));
        self.review_chat(review, cx).unwrap();
        review.dispatch.prompt.clone()
    }

    pub(crate) fn test_goal_loaded(&self, cx: &App) -> bool {
        let state = &self.pages.home.goals;
        !state.busy
            && state.read.is_none()
            && state.preview.as_ref().is_some_and(|reviews| {
                !reviews.is_empty() && reviews.iter().all(|r| self.review_chat(r, cx).is_ok())
            })
    }

    pub(in crate::shell) fn inspect_goal_fixture(
        &mut self,
        scene: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self
            .app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()
            .unwrap()
            .bots
            .iter()
            .map(|b| b.id.clone())
            .collect::<Vec<_>>();
        let goal = "Review the desktop release for keyboard navigation regressions.";
        if scene == "home-team-new" {
            self.test_goal_draft(&ids, goal, w, cx);
            return;
        }
        let id = {
            let store = locked(&self.store).unwrap();
            let plan = store
                .create_bot_goal(BotGoalDraft {
                    collect_questions: scene == "home-chief",
                    project: self.workspace.project.clone(),
                    lead_bot_id: ids[0].clone(),
                    worker_bot_ids: ids[1..].to_vec(),
                    goal: goal.into(),
                    done_when: "Each finding links to a test or an exact file.".into(),
                })
                .unwrap();
            for (id,report) in ids[1..].iter().zip([
                "Verified the shortcuts in both sidebar layouts. The split focus test passed on all four paths.",
                "Found a missing case in the restore test. The new assertion should cover an empty tab strip.",
            ]){
                let dispatch=store.bot_goal_worker_prompt(&plan.id,id).unwrap();
                store.complete_bot_goal_for_test(&dispatch,report).unwrap();
            }
            plan.id
        };
        self.select_goal(Some(id), cx);
    }
    pub(in crate::shell) fn inspect_goal_report(
        &mut self,
        preview: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.test_goal_view();
        let worker = view.goal.workers[0].bot_id.clone();
        let lead = view.goal.lead.bot_id.clone();
        self.toggle_excerpt(&worker, cx);
        if preview {
            self.preview_goal(&lead, window, cx)
        }
    }
}

#[test]
fn past_goal_pages_remain_reachable_after_opening_a_finished_review() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = work_window(cx, 0);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "home-activity");
    win.update(visual, |shell, _, cx| {
        let bots = &shell
            .app_core
            .read(cx)
            .bot_roster
            .read(cx)
            .committed()
            .unwrap()
            .bots;
        let store = locked(&shell.store).unwrap();
        for n in 0..(PER_PAGE + 1) {
            let goal = store
                .create_bot_goal(BotGoalDraft {
                    collect_questions: false,
                    project: shell.workspace.project.clone(),
                    lead_bot_id: bots[0].id.clone(),
                    worker_bot_ids: vec![bots[1].id.clone()],
                    goal: format!("Check build {n}"),
                    done_when: "Summarize all checks.".into(),
                })
                .unwrap();
            store.cancel_bot_goal(&goal.id).unwrap();
        }
        drop(store);
        shell.refresh_home_goals(true, cx);
    })
    .unwrap();
    visual.run_until_parked();
    let first = win
        .update(visual, |shell, _, _| {
            shell.pages.home.goals.rows[0].goal.id.clone()
        })
        .unwrap();
    click(visual, "goals-older");
    let last = win
        .update(visual, |shell, _, _| {
            let goals = &shell.pages.home.goals;
            assert_eq!(goals.rows.len(), 1);
            assert!(goals.older.is_none());
            goals.rows[0].goal.id.clone()
        })
        .unwrap();
    assert_ne!(first, last);
    click(visual, &format!("goal-open-{last}"));
    win.update(visual, |shell, _, _| {
        assert_eq!(shell.test_goal_view().goal.id, last);
    })
    .unwrap();
    click(visual, "goals-back");
    assert!(visual.debug_bounds(&format!("goal-open-{last}")).is_some());
    click(visual, "goals-newer");
    assert!(visual.debug_bounds(&format!("goal-open-{first}")).is_some());
    assert!(visual.debug_bounds("goals-newer").is_none());
}

#[test]
fn team_goal_requires_explicit_roles_and_sends_nothing_on_save_or_preview() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = work_window(cx, 0);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let ids = win
        .update(visual, |s, _, cx| {
            s.app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap()
                .bots
                .iter()
                .map(|b| b.id.clone())
                .collect::<Vec<_>>()
        })
        .unwrap();
    click(visual, "home-activity");
    click(visual, "home-new-goal");
    win.update(visual, |s, _, cx| {
        s.fill_goal_for_test(&[], "Check the navigation defaults.", cx)
    })
    .unwrap();
    click(visual, "goal-save");
    win.update(visual, |s, _, _| {
        assert!(locked(&s.store).unwrap().bot_goals(20).unwrap().is_empty())
    })
    .unwrap();
    click(visual, &format!("goal-Lead-{}", ids[0]));
    click(visual, &format!("goal-Worker-{}", ids[1]));
    click(visual, "goal-save");
    let session = win
        .update(visual, |s, _, cx| {
            let view = s.test_goal_view();
            assert_eq!(view.goal.workers.len(), 1);
            assert_eq!(view.goal.lead.bot_id, ids[0]);
            assert_eq!(view.goal.workers[0].bot_id, ids[1]);
            assert!(
                view.members
                    .iter()
                    .all(|m| m.delivery == BotWorkDelivery::Pending)
            );
            assert!(
                s.notification_chat(view.goal.workers[0].session, cx)
                    .is_none()
            );
            assert!(s.workspace.tabs.is_empty());
            view.goal.workers[0].session
        })
        .unwrap();
    click(visual, &format!("goal-preview-{session}"));
    assert!(visual.debug_bounds("goal-send").is_some());
    assert!(visual.update(|w, _| w.debug_focused("goal-review")));
    let chat = win
        .update(visual, |s, _, cx| {
            assert!(
                s.test_goal_review(cx)
                    .contains("Check the navigation defaults.")
            );
            let chat = s.notification_chat(session, cx).unwrap();
            assert!(!chat.read(cx).turn_in_flight());
            chat.read(cx)
                .input
                .clone()
                .update(cx, |field, cx| field.set_text("Private draft".into(), cx));
            chat
        })
        .unwrap();
    win.update(visual, |s, _, cx| {
        let review = s.pages.home.goals.preview.clone().unwrap();
        assert!(s.review_chat(&review[0], cx).is_err());
        s.send_goal(&review, cx);
        assert!(!s.pages.home.goals.busy);
        assert_eq!(&*chat.read(cx).input.read(cx).content, "Private draft");
        assert!(s.workspace.tabs.is_empty());
    })
    .unwrap();
    visual.run_until_parked();
    click(visual, "goal-dismiss");
    click(visual, "goal-end");
    click(visual, "goal-keep");
    click(visual, "goal-end");
    click(visual, "goal-end");
    win.update(visual, |s, _, cx| {
        let view = s.test_goal_view();
        assert_eq!(view.goal.state, BotGoalState::Cancelled);
        assert!(
            view.members
                .iter()
                .all(|m| m.delivery == BotWorkDelivery::Pending)
        );
        assert!(!chat.read(cx).turn_in_flight());
    })
    .unwrap();
}

#[test]
fn review_again_requires_a_new_save_and_carries_no_answers_or_selected_evidence() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = work_window(cx, 0);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    win.update(visual, |s, w, cx| {
        s.inspect_goal_fixture("home-chief", w, cx)
    })
    .unwrap();
    visual.run_until_parked();
    let previous = win
        .update(visual, |s, w, cx| {
            let goal = s.test_goal_view().goal.clone();
            s.review_again(&goal.id, w, cx);
            assert!(s.pages.home.goals.editor.is_none());
            s.toggle_excerpt(&goal.workers[0].bot_id, cx);
            assert_eq!(s.pages.home.goals.share.len(), 1);
            s.finish_goal(&goal.id, true, cx);
            s.finish_goal(&goal.id, true, cx);
            goal
        })
        .unwrap();
    visual.run_until_parked();
    click(visual, "goal-again");
    win.update(visual, |s, _, _| {
        let state = &s.pages.home.goals;
        assert!(
            state.editor.is_some(),
            "Failed to repeat: {:?}, project {:?}, current project {:?}, busy {}",
            state.error,
            previous.project,
            s.workspace.project,
            state.busy
        );
        assert!(state.selected.is_none() && state.preview.is_none());
        assert!(state.share.is_empty() && state.evidence.is_empty());
        assert_eq!(locked(&s.store).unwrap().bot_goals(20).unwrap().len(), 1);
    })
    .unwrap();
    click(visual, "goal-save");
    win.update(visual, |s, _, _| {
        let view = s.test_goal_view();
        let next = &view.goal;
        assert_ne!(previous.id, next.id);
        assert_eq!(previous.project, next.project);
        assert_eq!(previous.goal, next.goal);
        assert_eq!(previous.done_when, next.done_when);
        assert!(previous.collect_questions && next.collect_questions);
        assert!(next.approved.is_empty());
        assert!(
            view.members
                .iter()
                .all(|m| m.delivery == BotWorkDelivery::Pending)
        );
        assert_eq!(next.workers.len(), previous.workers.len());
        for (before, after) in members(&previous).zip(members(next)) {
            assert_eq!(before.bot_id, after.bot_id);
            assert_ne!(before.message_id, after.message_id);
            assert!(after.result.is_none());
        }
        assert!(s.workspace.tabs.is_empty());
    })
    .unwrap();
}

#[test]
fn shared_preview_checks_every_worker_before_launch_and_never_includes_the_lead() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = work_window(cx, 0);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let ids = win
        .update(visual, |s, w, cx| {
            let ids: Vec<_> = s
                .app_core
                .read(cx)
                .bot_roster
                .read(cx)
                .committed()
                .unwrap()
                .bots
                .iter()
                .map(|b| b.id.clone())
                .collect();
            s.test_goal_draft(&ids, "Check the release.", w, cx);
            ids
        })
        .unwrap();
    visual.run_until_parked();
    click(visual, "goal-save");
    win.update(visual, |s, w, cx| {
        s.preview_recipients(&ids, w, cx);
        s.preview_recipients(&[ids[1].clone(), ids[1].clone()], w, cx);
        assert!(!s.pages.home.goals.busy);
        assert!(s.pages.home.goals.preview.is_none());
    })
    .unwrap();
    click(visual, "goal-preview-workers");
    assert!(visual.update(|w, _| w.debug_focused("goal-review")));
    let preview = win
        .update(visual, |s, _, cx| {
            let reviews = s.pages.home.goals.preview.clone().unwrap();
            assert_eq!(reviews.len(), 2);
            assert!(reviews.iter().map(|r| &r.bot).eq(ids[1..].iter()));
            assert_eq!(reviews[0].dispatch.prompt, reviews[1].dispatch.prompt);
            assert_ne!(
                reviews[0].dispatch.message_id,
                reviews[1].dispatch.message_id
            );
            assert!(reviews.iter().all(|r| s.review_chat(r, cx).is_ok()));
            let second = s.review_chat(&reviews[1], cx).unwrap();
            second
                .read(cx)
                .input
                .clone()
                .update(cx, |input, cx| input.set_text("Private draft".into(), cx));
            s.send_goal(&reviews[..1], cx);
            assert!(!s.pages.home.goals.busy);
            s.send_goal(&reviews, cx);
            assert!(!s.pages.home.goals.busy);
            assert_eq!(&*second.read(cx).input.read(cx).content, "Private draft");
            let first = s.review_chat(&reviews[0], cx).unwrap();
            assert!(!first.read(cx).turn_in_flight());
            assert!(s.workspace.tabs.is_empty());
            reviews
        })
        .unwrap();
    visual.run_until_parked();
    click(visual, "goal-dismiss");
    win.update(visual, |s, _, cx| {
        s.send_goal(&preview, cx);
        assert!(!s.pages.home.goals.busy);
        let goal = s.test_goal_view();
        assert!(
            goal.members
                .iter()
                .all(|m| m.delivery == BotWorkDelivery::Pending)
        );
    })
    .unwrap();
}

#[test]
fn preview_all_excerpts_is_explicit_and_never_restores_a_deselected_report() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = work_window(cx, 0);
    win.update(cx, |s, w, cx| s.inspect_goal_fixture("home-chief", w, cx))
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, "goal-preview-all");
    win.update(visual, |s, w, cx| {
        assert!(w.debug_focused("goal-review"));
        let message = s.test_goal_review(cx);
        assert!(message.contains("single point of contact"));
        assert!(message.contains("split focus test") && message.contains("missing case"));
        let goal = s.test_goal_view().goal.clone();
        let stale = s.pages.home.goals.preview.clone().unwrap();
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].bot, goal.lead.bot_id);
        assert_eq!(stale[0].excerpts.len(), 2);
        s.toggle_excerpt(&goal.workers[0].bot_id, cx);
        s.preview_all_reports(&goal.id, w, cx);
        s.send_goal(&stale, cx);
        assert_eq!(
            s.pages.home.goals.share,
            vec![goal.workers[1].bot_id.clone()]
        );
        assert!(s.pages.home.goals.preview.is_none());
        assert!(!s.pages.home.goals.busy);
        let saved = locked(&s.store)
            .unwrap()
            .bot_goal(&goal.id)
            .unwrap()
            .unwrap();
        assert!(saved.goal.approved.is_empty());
        assert!(
            saved
                .members
                .iter()
                .any(|m| m.bot_id == goal.lead.bot_id && m.delivery == BotWorkDelivery::Pending)
        );
    })
    .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("goal-preview-all").is_none());
}

#[test]
fn the_lead_preview_only_includes_selected_current_worker_evidence() {
    let cx = &mut TestAppContext::new();
    let (win, _, _) = work_window(cx, 0);
    win.update(cx, |s, w, cx| s.inspect_goal_fixture("home-team", w, cx))
        .unwrap();
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let (lead, worker) = win
        .update(visual, |s, _, _| {
            let view = s.test_goal_view();
            (view.goal.lead.session, view.goal.workers[0].session)
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds(&format!("goal-preview-{lead}"))
            .is_none()
    );
    click(visual, &format!("goal-share-{worker}"));
    click(visual, &format!("goal-preview-{lead}"));
    win.update(visual, |s, w, cx| {
        assert!(w.debug_focused("goal-review"));
        let prompt = s.test_goal_review(cx);
        assert!(prompt.contains("split focus test"));
        assert!(!prompt.contains("missing case"));
        let view = s.test_goal_view();
        let goal = &view.goal;
        assert!(
            locked(&s.store)
                .unwrap()
                .bot_goal(&goal.id)
                .unwrap()
                .unwrap()
                .goal
                .approved
                .is_empty()
        );
        let preview = s.pages.home.goals.preview.clone().unwrap();
        s.toggle_excerpt(&goal.workers[0].bot_id.clone(), cx);
        s.send_goal(&preview, cx);
        assert!(!s.pages.home.goals.busy);
        assert!(s.pages.home.goals.preview.is_none());
        s.open_work_source(worker, None, w, cx);
    })
    .unwrap();
    visual.run_until_parked();
    win.update(visual, |s, _, _| {
        assert!(s.pages.home.goals.evidence.is_empty());
        assert!(s.pages.home.goals.rows.is_empty());
    })
    .unwrap();
}

#[test]
fn preview_reveals_the_message_without_arming_send_or_overriding_manual_scroll() {
    for scrolled in [false, true] {
        let cx = &mut TestAppContext::new();
        let (win, _, _) = work_window(cx, 0);
        win.update(cx, |s, w, cx| {
            w.resize(vorkui::size(px(860.), px(420.)));
            s.inspect_goal_fixture("home-team", w, cx);
        })
        .unwrap();
        cx.run_until_parked();
        let visual = &mut VisualTestContext::from_window(win.into(), cx);
        win.update(visual, |s, w, cx| {
            s.inspect_goal_report(true, w, cx);
            if scrolled {
                s.pages
                    .home
                    .scroll
                    .set_offset(vorkui::point(px(0.), px(-40.)));
            }
        })
        .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        win.update(visual, |s, w, cx| {
            assert!(s.test_goal_loaded(cx));
            assert!(!w.debug_focused("goal-send"));
            let scroll = &s.pages.home.scroll;
            if scrolled {
                assert!(!w.debug_focused("goal-review"));
                assert_eq!(scroll.offset().y, px(-40.));
            } else {
                assert!(w.debug_focused("goal-review"));
                assert!(scroll.offset().y < px(0.));
                let message = w.debug_bounds("goal-review").unwrap();
                assert!(
                    message.top() >= scroll.bounds().top()
                        && message.top() < scroll.bounds().bottom()
                );
            }
        })
        .unwrap();
        if !scrolled {
            crate::controls::press_key(visual, "enter");
            win.update(visual, |s, _, cx| assert!(s.test_goal_loaded(cx)))
                .unwrap();
        }
    }
}
