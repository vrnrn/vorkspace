use super::*;
use gpui::TestAppContext;
use vorkspace_core::{
    automations::{AutomationUpsert, DefinitionRevision},
    store::Store,
};

struct Outcome {
    original: String,
    run_session: Option<String>,
}

/// The user may type while the run is being marked as running.
fn reuse_conversation(cx: &mut TestAppContext, user_types: bool) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("sessions.sqlite");
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let project = project.to_str().unwrap().to_string();
    let store = Store::test(&database).unwrap();
    let mut service = Service::open(&database).unwrap();
    let mut draft = AutomationUpsert::new(project.clone(), "codex".into(), "model".into());
    draft.name = "Review changes".into();
    draft.prompt = "Review pending changes.".into();
    draft.reuse_session = true;
    draft.triggers = Some(Vec::new());
    let automation = service
        .save_definition(draft, DefinitionRevision::New)
        .unwrap();
    let original = store.create("codex", &project).unwrap();
    assert!(
        store
            .link_automation_session(original.id, &automation.id, "codex", &project, None,)
            .unwrap()
    );
    let id = original.id;
    let persisted = store.persisted_session_id(id).unwrap();
    let queued = service
        .run_now(&automation.id, automation.updated_at, 1_000)
        .unwrap();
    let due = service.claim_run(&queued.run.id, 1_000).unwrap().unwrap();
    let run_id = due.run.id.clone();
    let service = Arc::new(Mutex::new(service));
    let mut workspace = Workspace::default();
    workspace.add_project(&project);
    workspace.open(id);
    let saved = serde_json::to_string(&workspace).unwrap();
    let store = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let mut shell = Shell::new(store, vec![original], project.clone(), Some(saved), cx);
                shell.pages.automation_state.service = Some(service.clone());
                shell.ensure_session(id, cx);
                shell
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |shell, window, cx| {
            let view = shell.sessions[&id].clone();
            assert!(view.read(cx).managed_availability(cx) == ManagedAvailability::Available);
            let candidate = Candidate {
                id,
                entity: view.entity_id(),
            };
            shell.pages.automation_state.pending.insert(run_id.clone());
            shell.pages.automation_state.reserved.insert(id);
            let launch = Launch {
                due,
                reveal: false,
                navigation: shell.navigation_revision,
            };
            // Reuse is accepted here; the run's "running" write is still queued.
            shell.finish_automation_preparation(launch, Some(candidate), Ok(None), window, cx);
            if user_types {
                let input = view.read(cx).input.clone();
                input.update(cx, |input, cx| input.set_text("My own message".into(), cx));
            }
        })
        .unwrap();
    cx.run_until_parked();
    let run = service
        .lock()
        .unwrap()
        .runs(&automation.id)
        .unwrap()
        .into_iter()
        .find(|run| run.id == run_id)
        .unwrap();
    Outcome {
        original: persisted,
        run_session: run.session_id,
    }
}

#[gpui::test]
fn a_new_draft_redirects_reuse_to_a_fresh_session(cx: &mut TestAppContext) {
    let outcome = reuse_conversation(cx, true);
    let moved = outcome.run_session.expect("the run has a conversation");
    assert_ne!(
        moved, outcome.original,
        "the run moved to a fresh conversation"
    );
}

#[gpui::test]
fn accepted_reuse_links_the_conversation_to_the_new_run(cx: &mut TestAppContext) {
    let outcome = reuse_conversation(cx, false);
    assert_eq!(outcome.run_session.as_ref(), Some(&outcome.original));
}
