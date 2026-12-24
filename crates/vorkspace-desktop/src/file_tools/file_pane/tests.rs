use super::*;

fn file_tab(directory: &std::path::Path, name: &str) -> FileTab {
    FileTab {
        cwd: directory.to_string_lossy().into_owned(),
        path: name.to_owned(),
    }
}

#[test]
fn file_focus_follows_the_visible_body_after_loading() {
    let cx = &mut vorkui::TestAppContext::new();
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path();
    std::fs::write(directory.join("source.txt"), "first\n").unwrap();
    std::fs::write(directory.join("preview.md"), "# Preview\n").unwrap();
    let window = cx.update(|cx| {
        crate::input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| FilePane::new(Default::default(), cx))
        })
        .unwrap()
    });
    window
        .update(cx, |pane, w, cx| {
            pane.set_deferred(true, cx);
            pane.open(file_tab(directory, "source.txt"), true, cx);
            pane.set_visible(true, cx);
            pane.focus_active(w, cx);
        })
        .unwrap();
    let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(visual, |pane, w, cx| {
            assert!(pane.focus.is_focused(w), "the deferred pane retains focus");
            pane.set_deferred(false, cx);
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |pane, w, cx| {
            let editor = pane.active_editor().unwrap();
            assert!(editor.read(cx).input.focus_handle(cx).is_focused(w));
            pane.open(file_tab(directory, "preview.md"), true, cx);
            pane.focus_active(w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |pane, w, cx| {
            assert!(pane.active_editor().unwrap().focus_handle(cx).is_focused(w));
            pane.close_active(cx);
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |pane, w, cx| {
            let editor = pane.active_editor().unwrap();
            assert!(editor.focus_handle(cx).contains_focused(w, cx));
            assert!(editor.read(cx).input.focus_handle(cx).is_focused(w));
        })
        .unwrap();
}

#[test]
fn entering_panes_defer_file_reads() {
    let cx = &mut vorkui::TestAppContext::new();
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path();
    std::fs::write(directory.join("file.txt"), "text\n").unwrap();
    let pane = cx.new_entity(|cx| FilePane::new(Default::default(), cx));
    pane.update(cx, |pane, cx| {
        pane.set_deferred(true, cx);
        pane.open(file_tab(directory, "file.txt"), true, cx);
        pane.set_visible(true, cx);
    });
    cx.run_until_parked();
    let input = pane.read_with(cx, |pane, cx| {
        pane.active_editor().unwrap().read(cx).input.clone()
    });
    assert!(input.read_with(cx, |input, _| input.content.is_empty()));
    pane.update(cx, |pane, cx| pane.set_deferred(false, cx));
    cx.run_until_parked();
    assert_eq!(
        input.read_with(cx, |input, _| input.content.to_string()),
        "text\n"
    );
}

#[test]
fn restoring_only_loads_the_visible_file_and_search_never_replaces_a_pinned_tab() {
    let cx = &mut vorkui::TestAppContext::new();
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    for file in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(dir.join(file), file).unwrap();
    }
    let state = FilePaneState {
        tabs: vec![file_tab(dir, "a.txt"), file_tab(dir, "b.txt")],
        active: 1,
        ..Default::default()
    };
    let pane = cx.new_entity(|cx| FilePane::new(state, cx));
    pane.update(cx, |p, cx| p.set_visible(true, cx));
    cx.run_until_parked();
    pane.update(cx, |p, cx| {
        let content = |ix: usize| {
            p.sources[ix]
                .editor
                .read(cx)
                .input
                .read(cx)
                .content
                .to_string()
        };
        assert_eq!(content(0), "");
        assert_eq!(content(1), "b.txt");
        for name in ["b.txt", "c.txt", "d.txt"] {
            p.open(file_tab(dir, name), false, cx);
        }
        assert_eq!(
            p.state
                .tabs
                .iter()
                .map(|t| t.path.as_str())
                .collect::<Vec<_>>(),
            ["a.txt", "b.txt", "d.txt"]
        );
        p.select(0, cx);
    });
    cx.run_until_parked();
    pane.read_with(cx, |p, cx| {
        assert_eq!(
            p.active_editor()
                .unwrap()
                .read(cx)
                .input
                .read(cx)
                .content
                .as_str(),
            "a.txt"
        );
    });
}

#[test]
fn switching_file_tabs_preserves_the_reading_position() {
    let cx = &mut vorkui::TestAppContext::new();
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path();
    std::fs::write(directory.join("first.txt"), "first\n").unwrap();
    std::fs::write(directory.join("second.txt"), "second\n").unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut pane = FilePane::new(Default::default(), cx);
                pane.open(file_tab(directory, "first.txt"), true, cx);
                pane.set_visible(true, cx);
                pane
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let first = window
        .update(cx, |pane, _, cx| {
            let editor = pane.active_editor().unwrap();
            editor
                .read(cx)
                .input
                .clone()
                .update(cx, |i, cx| i.select_range(1..4, cx));
            editor
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |pane, _, cx| {
            pane.open(file_tab(directory, "second.txt"), true, cx);
            assert_ne!(pane.active_editor().unwrap(), first);
            assert_eq!(pane.sources.len(), 2);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |pane, _, cx| {
            pane.open(file_tab(directory, "first.txt"), true, cx);
            assert_eq!(pane.active_editor().unwrap(), first);
            assert_eq!(
                first.read(cx).input.read(cx).content,
                "first
"
            );
            assert_eq!(first.read(cx).input.read(cx).selection_range(), 1..4);
        })
        .unwrap();
}
