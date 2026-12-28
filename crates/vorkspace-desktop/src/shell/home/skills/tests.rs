use super::*;
use std::sync::{Arc, Mutex};
use vorkspace_core::store::Store;
use vorkui::{TestAppContext, VisualTestContext, WindowHandle};

fn setup(cx: &mut TestAppContext) -> (WindowHandle<Shell>, BotWorkRecord, tempfile::TempDir) {
    let project = tempfile::tempdir().unwrap();
    let folder = project
        .path()
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut store = Store::test(std::path::Path::new(":memory:")).unwrap();
    super::super::fixtures::seed(&mut store, &folder, 2);
    let request = store
        .bot_request_history(None, 1)
        .unwrap()
        .requests
        .remove(0);
    let record = store
        .bot_request_work(&request.origin, None, 1)
        .unwrap()
        .work
        .remove(0);
    let summaries = store.sessions().unwrap();
    let mut workspace = Workspace::default();
    workspace.add_project(&folder);
    workspace.project = folder.clone();
    let saved = serde_json::to_string(&workspace).unwrap();
    let win = cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                Shell::new(
                    Arc::new(Mutex::new(store)),
                    summaries,
                    folder,
                    Some(saved),
                    cx,
                )
            })
        })
        .unwrap()
    });
    win.update(cx, |_, window, _| {
        window.resize(vorkui::size(px(1200.), px(1800.)))
    })
    .unwrap();
    cx.run_until_parked();
    click(
        &mut VisualTestContext::from_window(win.into(), cx),
        "home-activity",
    );
    win.update(cx, |shell, _, cx| {
        shell.inspect_home_work_fixture(false, cx)
    })
    .unwrap();
    cx.run_until_parked();
    win.update(cx, |shell, _, cx| shell.inspect_home_work_fixture(true, cx))
        .unwrap();
    cx.run_until_parked();
    (win, record, project)
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    let point = visual.update(|window, _| window.logical_to_platform_bounds(bounds).center());
    visual.simulate_click(point, Default::default());
    visual.run_until_parked();
}

fn write(win: WindowHandle<Shell>, cx: &mut VisualTestContext) {
    win.update(cx, |shell, _, cx| {
        let preview = shell.pages.home.skills.preview.as_ref().unwrap();
        for (input, text) in [
            (&preview.name, "build-check"),
            (&preview.description, "Use before reviewing a build"),
            (
                &preview.body,
                "1. Run the project's tests.\n2. Report failures and the command used.",
            ),
        ] {
            input.update(cx, |input, cx| input.set_text(text.into(), cx));
        }
    })
    .unwrap();
    cx.run_until_parked();
}

#[test]
fn skill_preview_starts_empty_saves_the_exact_reviewed_file_and_undoes_it() {
    let cx = &mut TestAppContext::new();
    let (win, record, _project) = setup(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    let count = win
        .update(visual, |shell, _, _| {
            locked(&shell.store).unwrap().sessions().unwrap().len()
        })
        .unwrap();
    click(visual, &format!("home-skill-{}", record.id));
    assert!(visual.debug_bounds("home-skill-preview").is_some());
    win.update(visual, |shell, window, cx| {
        let preview = shell.pages.home.skills.preview.as_ref().unwrap();
        assert!(preview.name.focus_handle(cx).is_focused(window));
        assert!(preview.name.read(cx).content.is_empty());
        assert!(preview.body.read(cx).content.is_empty());
        assert!(preview.description.read(cx).content.is_empty());
    })
    .unwrap();
    write(win, visual);
    let expected = win
        .update(visual, |shell, _, cx| {
            project_skills::render(
                &shell.pages.home.skills.preview.as_ref().unwrap().draft(cx),
                &[],
            )
            .unwrap()
        })
        .unwrap();
    click(visual, "home-skill-save");
    let path = win
        .update(visual, |shell, _, _| {
            assert!(
                shell.pages.home.skills.error.is_none(),
                "{:?}",
                shell.pages.home.skills.error
            );
            assert_eq!(
                locked(&shell.store).unwrap().sessions().unwrap().len(),
                count,
                "export starts no provider conversation"
            );
            shell
                .pages
                .home
                .skills
                .preview
                .as_ref()
                .unwrap()
                .saved
                .as_ref()
                .unwrap()
                .path
                .clone()
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert!(!expected.contains("All shortcuts passed"));
    click(visual, "home-skill-undo");
    assert!(!path.exists());
    win.update(visual, |shell, _, cx| {
        let preview = shell.pages.home.skills.preview.as_ref().unwrap();
        assert!(preview.saved.is_none());
        assert!(
            preview
                .body
                .read(cx)
                .content
                .contains("Run the project's tests")
        );
    })
    .unwrap();
}

#[test]
fn explicit_result_append_and_navigation_preserve_the_draft_until_discard() {
    let cx = &mut TestAppContext::new();
    let (win, record, _project) = setup(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, &format!("home-skill-{}", record.id));
    click(visual, "home-skill-use-result");
    let entity = win
        .update(visual, |shell, _, cx| {
            let preview = shell.pages.home.skills.preview.as_ref().unwrap();
            assert!(
                preview
                    .body
                    .read(cx)
                    .content
                    .contains("All shortcuts passed")
            );
            preview.body.entity_id()
        })
        .unwrap();
    win.update(visual, |shell, window, cx| {
        shell.open(record.origin.session, window, cx);
        shell.show_home(window, cx);
    })
    .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("home-skill-preview").is_none());
    click(visual, "home-activity");
    assert!(visual.debug_bounds("home-skill-preview").is_some());
    assert!(visual.debug_bounds("home-skill-resume").is_none());
    click(visual, "home-all-requests");
    assert!(visual.debug_bounds("home-skill-preview").is_none());
    click(visual, "home-skill-resume");
    assert!(visual.debug_bounds("home-skill-preview").is_some());
    win.update(visual, |shell, _, cx| {
        let preview = shell.pages.home.skills.preview.as_ref().unwrap();
        assert_eq!(preview.body.entity_id(), entity);
        assert!(
            preview
                .body
                .read(cx)
                .content
                .contains("All shortcuts passed")
        );
    })
    .unwrap();
    click(visual, "home-skill-discard");
    assert!(visual.debug_bounds("home-skill-draft-notice").is_none());
    win.update(visual, |shell, _, _| {
        assert!(shell.pages.home.skills.source.is_none())
    })
    .unwrap();
}

#[test]
fn stale_source_refuses_save_and_global_discard_recovers_after_task_deletion() {
    let cx = &mut TestAppContext::new();
    let (win, record, project) = setup(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, &format!("home-skill-{}", record.id));
    write(win, visual);
    win.update(visual, |shell, _, _| {
        let db = locked(&shell.store).unwrap();
        let mut roster = vorkspace_core::bot::Roster::load(&db).unwrap();
        roster
            .get_mut(&record.bot_id)
            .unwrap()
            .tasks
            .retain(|task| task.session != record.session);
        roster.save(&db).unwrap();
    })
    .unwrap();
    win.update(visual, |shell, _, cx| {
        shell.save_project_skill(cx);
        // Refresh history after removing the task from the current roster.
        shell.refresh_home_work(false, cx);
    })
    .unwrap();
    visual.run_until_parked();
    assert!(
        !project
            .path()
            .join(".agents/skills/build-check/SKILL.md")
            .exists()
    );
    win.update(visual, |shell, _, cx| {
        assert!(shell.pages.home.skills.error.is_some());
        assert!(
            shell
                .pages
                .home
                .skills
                .preview
                .as_ref()
                .unwrap()
                .body
                .read(cx)
                .content
                .contains("Run the project's tests")
        );
    })
    .unwrap();
    // Past work survives a roster change. Deleting its conversation also
    // removes the historical row and the entire inline preview.
    assert!(visual.debug_bounds("home-skill-preview").is_some());
    win.update(visual, |shell, _, cx| {
        locked(&shell.store)
            .unwrap()
            .delete(record.session)
            .unwrap();
        shell.refresh_home_work(false, cx);
    })
    .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("home-skill-draft-notice").is_some());
    assert!(visual.debug_bounds("home-skill-preview").is_none());
    click(visual, "home-skill-discard");
    win.update(visual, |shell, _, _| {
        assert!(shell.pages.home.skills.source.is_none())
    })
    .unwrap();
}

#[test]
fn skill_undo_refuses_a_changed_file_and_keeps_the_saved_record() {
    let cx = &mut TestAppContext::new();
    let (win, record, _project) = setup(cx);
    let visual = &mut VisualTestContext::from_window(win.into(), cx);
    click(visual, &format!("home-skill-{}", record.id));
    write(win, visual);
    click(visual, "home-skill-provider-claude");
    click(visual, "home-skill-save");
    let path = win
        .update(visual, |shell, _, _| {
            shell
                .pages
                .home
                .skills
                .preview
                .as_ref()
                .unwrap()
                .saved
                .as_ref()
                .unwrap()
                .path
                .clone()
        })
        .unwrap();
    assert!(
        path.to_string_lossy()
            .contains(".claude/skills/build-check/SKILL.md")
    );
    std::fs::write(&path, "User edited this skill").unwrap();
    click(visual, "home-skill-undo");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "User edited this skill"
    );
    win.update(visual, |shell, _, _| {
        assert!(shell.pages.home.skills.error.is_some());
        assert!(
            shell
                .pages
                .home
                .skills
                .preview
                .as_ref()
                .unwrap()
                .saved
                .is_some()
        );
    })
    .unwrap();
}

impl Shell {
    pub(in crate::shell) fn inspect_skill_fixture(
        &mut self,
        fill: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !fill {
            let source = self.pages.home.work.previewed_record().unwrap().clone();
            self.open_skill_preview(source, window, cx);
            return;
        }
        let preview = self
            .pages
            .home
            .skills
            .preview
            .as_ref()
            .expect("Skill preview");
        for (input, text) in [
            (&preview.name, "keyboard-check"),
            (
                &preview.description,
                "Verify keyboard navigation after changing panes or shortcuts.",
            ),
            (
                &preview.body,
                "1. Walk through both sidebar layouts using Tab.\n2. Close a split and verify that focus returns to the task.\n3. Report any unreachable action and the keys used.",
            ),
        ] {
            input.update(cx, |input, cx| input.set_text(text.into(), cx));
        }
        self.pages.home.scroll.scroll_to_bottom();
        cx.notify();
    }
}

#[test]
fn opening_a_skill_reveals_its_first_field_unless_the_person_already_moved_on() {
    for moved in [false, true] {
        let cx = &mut TestAppContext::new();
        let (win, record, _project) = setup(cx);
        win.update(cx, |_, w, _| w.resize(vorkui::size(px(860.), px(390.))))
            .unwrap();
        cx.run_until_parked();
        win.update(cx, |shell, w, cx| {
            shell.open_skill_preview(record, w, cx);
            if moved {
                shell
                    .pages
                    .home
                    .scroll
                    .set_offset(vorkui::point(px(0.), px(-42.)));
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        win.update(cx, |s, w, cx| {
            let name = &s.pages.home.skills.preview.as_ref().unwrap().name;
            assert_eq!(name.focus_handle(cx).is_focused(w), !moved);
            let scroll = &s.pages.home.scroll;
            if moved {
                assert_eq!(scroll.offset().y, px(-42.));
            } else {
                let field = w.debug_bounds("home-skill-name").unwrap();
                assert!(
                    field.top() >= scroll.bounds().top()
                        && field.bottom() <= scroll.bounds().bottom()
                );
            }
        })
        .unwrap();
    }
}
