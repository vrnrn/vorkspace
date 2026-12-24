//! Opt-in pixel parity. Renders the main surfaces offscreen so a refactor can be
//! compared byte for byte against the captures of the commit before it.
use super::*;
use crate::settings::Section;
use vorkspace_core::store::Store;

type Open = fn(&mut Shell, &mut Window, &mut Context<Shell>);

fn init_project(project: &str) {
    std::fs::create_dir_all(format!("{project}/src")).unwrap();
    std::fs::write(format!("{project}/README.md"), "# Parity\n").unwrap();
    std::fs::write(
        format!("{project}/src/main.rs"),
        "fn main() {\n    println!(\"changed\");\n}\n",
    )
    .unwrap();
}

const SURFACES: &[(&str, Open)] = &[
    ("chat", |_, _, _| {}),
    ("explorer", |shell, window, cx| {
        shell.show_explorer(window, cx)
    }),
    ("search", |shell, window, cx| {
        shell.open_app_search(window, cx)
    }),
    ("settings-general", |shell, window, cx| {
        shell.open_settings(Section::General, window, cx)
    }),
    ("settings-appearance", |shell, window, cx| {
        shell.open_settings(Section::Appearance, window, cx)
    }),
    ("settings-keybindings", |shell, window, cx| {
        shell.open_settings(Section::Keybindings, window, cx)
    }),
    ("settings-chat", |shell, window, cx| {
        shell.open_settings(Section::Chat, window, cx)
    }),
    ("settings-providers", |shell, window, cx| {
        shell.open_settings(Section::Providers, window, cx)
    }),
    ("settings-bots", |shell, window, cx| {
        shell.open_settings(Section::Bots, window, cx)
    }),
    ("settings-archive", |shell, window, cx| {
        shell.open_settings(Section::Archive, window, cx)
    }),
];

#[test]
#[ignore = "Requires Metal and VORKSPACE_UI_PARITY_DIR"]
fn ui_parity_capture() {
    let output = std::path::PathBuf::from(std::env::var_os("VORKSPACE_UI_PARITY_DIR").unwrap());
    assert!(output.is_absolute() && output.is_dir());
    let fixture = tempfile::tempdir().unwrap();
    let project = fixture.path().join("vorkspace-ui-parity");
    let project = project.to_str().unwrap();
    init_project(project);
    let store = Arc::new(Mutex::new(
        Store::test(std::path::Path::new(":memory:")).unwrap(),
    ));
    let session = {
        let mut store = locked(&store).unwrap();
        let mut session = store.create("codex", project).unwrap();
        store
            .write_rows(
                session.id,
                0,
                &[
                    vorkspace_core::transcript::Row {
                        role: "user".into(),
                        text: "Summarize the change and show the entry point.".into(),
                        first: true,
                        sent_at: None,
                    },
                    vorkspace_core::transcript::Row {
                        role: "assistant".into(),
                        text: "The entry point now **prints** a line:\n\n```rust\nfn main() {\n    println!(\"changed\");\n}\n```\n\n- One file changed\n- No tests affected".into(),
                        first: true,
                        sent_at: None,
                    },
                ],
            )
            .unwrap();
        session.has_messages = true;
        session
    };
    let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
    vorkspace_ui::clock::use_test_clock(&cx);
    for (name, open) in SURFACES {
        let mut state = Workspace::default();
        state.add_project(project);
        state.project = project.into();
        state.open(session.id);
        let saved = serde_json::to_string(&state).unwrap();
        let store = store.clone();
        let summaries = vec![session.clone()];
        let window = cx
            .open_window(vorkui::size(px(1400.), px(900.)), |_, cx| {
                cx.new_entity(|cx| Shell::new(store, summaries, project.into(), Some(saved), cx))
            })
            .unwrap();
        cx.run_until_parked();
        window.update(&mut cx, open).unwrap();
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(400));
        vorkspace_ui::clock::settle_headless_animations(window, &mut cx);
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(output.join(format!("dark-{name}.png")))
            .unwrap();
        cx.update_window(window.into(), |_, window, _| window.remove_window())
            .unwrap();
    }
}
