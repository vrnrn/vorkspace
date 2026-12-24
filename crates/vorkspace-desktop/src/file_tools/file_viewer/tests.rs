use super::*;
use vorkui::{EntityInputHandler, TestAppContext};

#[test]
fn refresh_preserves_selection_and_restores_content_after_an_atomic_replacement() {
    let cx = &mut TestAppContext::new();
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("source.js");
    let replacement = temporary.path().join("replacement.js");
    std::fs::write(&path, "const x = '🙂';\nconst y = 2;\n").unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut viewer = FileViewer::new(
                    path.to_string_lossy().into_owned(),
                    temporary.path().to_string_lossy().into_owned(),
                    cx,
                );
                viewer.set_visible(true, cx);
                viewer
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |viewer, window, cx| {
            viewer.navigate(2, 7, cx);
            viewer.input.update(cx, |input, cx| {
                assert_eq!(input.cursor_location(), (2, 7));
                let original = input.content.clone();
                input.replace_text_in_range(None, "oops", window, cx);
                assert_eq!(input.content, original);
            });
        })
        .unwrap();

    std::fs::write(&replacement, "// inserted\nconst x = '🙂';\nconst y = 2;\n").unwrap();
    std::fs::rename(&replacement, &path).unwrap();
    window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, cx| {
            assert_eq!(viewer.input.read(cx).cursor_location(), (3, 7));
            assert!(viewer.input.read(cx).content.starts_with("// inserted"));
            viewer.set_visible(false, cx);
            assert!(viewer.watch.is_none());
        })
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    window
        .update(cx, |viewer, _, cx| viewer.set_visible(true, cx))
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, cx| {
            assert!(viewer.load_error.is_some());
            assert!(viewer.input.read(cx).content.starts_with("// inserted"));
        })
        .unwrap();
    std::fs::write(&path, "const restored = true;\n").unwrap();
    window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, cx| {
            assert!(viewer.load_error.is_none());
            assert_eq!(viewer.input.read(cx).content, "const restored = true;\n");
        })
        .unwrap();
}

#[test]
fn html_defaults_to_the_rendered_document_and_long_markup_still_opens() {
    let cx = &mut TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let reports = directory.path().join("reports");
    let path = reports.join("report.HTML");
    std::fs::create_dir(&reports).unwrap();
    let text = format!(
        "<script>document.title='ready';</script>{}",
        "x".repeat(document::MAX_LINE_BYTES)
    );
    std::fs::write(&path, &text).unwrap();

    let window = cx.update(|cx| {
        cx.set_global(vorkspace_ui::preferences::Preferences {
            file_view_mode: "source".into(),
            ..Default::default()
        });
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut viewer =
                    FileViewer::new(path.to_string_lossy().into_owned(), String::new(), cx);
                viewer.set_visible(true, cx);
                viewer
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let html = window
        .update(cx, |viewer, _, _| {
            assert!(viewer.preview);
            assert!(viewer.assets.is_some());
            assert!(!viewer.source_available);
            assert_eq!(viewer.source.as_deref(), Some(text.as_str()));
            viewer.html.clone().unwrap()
        })
        .unwrap();
    let text = format!("{text} updated");
    std::fs::write(&path, &text).unwrap();
    window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, _| {
            assert_eq!(viewer.html.as_ref(), Some(&html));
            assert_eq!(viewer.source.as_deref(), Some(text.as_str()));
        })
        .unwrap();
    // Simulate a native event already in its debounce interval. A focus
    // refresh must notice a replacement folder without waiting for that timer.
    window
        .update(cx, |viewer, _, _| {
            let _ = viewer.watch.as_ref().unwrap().wake.try_send(());
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::rename(&reports, directory.path().join("previous")).unwrap();
    std::fs::create_dir(&reports).unwrap();
    std::fs::write(&path, &text).unwrap();
    window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, _| {
            assert_ne!(viewer.html.as_ref(), Some(&html));
            assert!(
                viewer
                    .assets
                    .as_ref()
                    .is_some_and(|root| root.still_names(&reports))
            );
        })
        .unwrap();
}

#[test]
fn html_source_refresh_falls_back_to_preview_when_a_line_outgrows_the_viewer() {
    let cx = &mut TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.html");
    std::fs::write(&path, "<p>A short document</p>").unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut viewer =
                    FileViewer::new(path.to_string_lossy().into_owned(), String::new(), cx);
                viewer.set_visible(true, cx);
                viewer
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, cx| {
            viewer.navigate(1, 5, cx);
            assert!(viewer.source_available && !viewer.preview);
        })
        .unwrap();
    let text = format!("<p>{}</p>", "x".repeat(document::MAX_LINE_BYTES));
    std::fs::write(&path, &text).unwrap();
    window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, _| {
            assert!(viewer.preview && !viewer.source_available);
            assert!(viewer.html.is_some());
            assert_eq!(viewer.source.as_deref(), Some(text.as_str()));
        })
        .unwrap();
}

#[test]
fn explicit_html_reload_preserves_the_request_until_a_visible_read() {
    let cx = &mut TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("report.html");
    let style = directory.path().join("report.css");
    std::fs::write(&path, "<link rel=stylesheet href=report.css><p>Report").unwrap();
    std::fs::write(&style, "p { color: navy; }").unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut viewer =
                    FileViewer::new(path.to_string_lossy().into_owned(), String::new(), cx);
                viewer.set_visible(true, cx);
                viewer
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let original = window
        .update(cx, |viewer, _, cx| {
            viewer.reload();
            viewer.set_visible(false, cx);
            viewer.html.clone().unwrap()
        })
        .unwrap();
    std::fs::write(&style, "p { color: green; }").unwrap();
    window
        .update(cx, |viewer, _, cx| viewer.set_visible(true, cx))
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, _| {
            assert!(!viewer.force_reload);
            assert!(viewer.html.as_ref().is_some_and(|html| html != &original));
        })
        .unwrap();
}

#[test]
fn markdown_retains_its_preview_and_analyzes_source_only_when_shown() {
    let cx = &mut TestAppContext::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("README.MD");
    std::fs::write(&path, "# A heading\n\nRead the source.\n").unwrap();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|cx| {
                let mut viewer =
                    FileViewer::new(path.to_string_lossy().into_owned(), String::new(), cx);
                viewer.set_visible(true, cx);
                viewer
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let markdown = window
        .update(cx, |viewer, _, _| {
            assert!(viewer.preview);
            assert!(viewer.analysis.is_none());
            viewer.markdown.clone().unwrap()
        })
        .unwrap();
    let preview_text = "# Updated heading\n\nRead the source.\n";
    std::fs::write(&path, preview_text).unwrap();
    window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |viewer, _, cx| {
            assert_eq!(viewer.markdown.as_ref(), Some(&markdown));
            assert_eq!(markdown.read(cx).source_rows()[0].text, preview_text);
            assert!(viewer.analysis.is_none());
            assert!(!markdown.read(cx).can_suspend_history());
            viewer.set_visible(false, cx);
            assert!(markdown.read(cx).can_suspend_history());
            viewer.navigate(3, 2, cx);
            assert!(!viewer.preview);
            assert_eq!(viewer.input.read(cx).cursor_location(), (3, 2));
            assert!(viewer.analysis.is_none());
            viewer.set_visible(true, cx);
        })
        .unwrap();
    cx.run_until_parked();
    let latest = "# Latest heading\n\nKeep the newest saved Markdown.\n";
    for edited in ["# Changed again\n\nEdit in source mode.\n", latest] {
        std::fs::write(&path, edited).unwrap();
        window.update(cx, |viewer, _, _| viewer.refresh()).unwrap();
        cx.run_until_parked();
        window
            .update(cx, |viewer, _, cx| {
                assert!(!viewer.preview);
                assert_eq!(viewer.input.read(cx).content, edited);
                assert_eq!(markdown.read(cx).source_rows()[0].text, preview_text);
            })
            .unwrap();
    }
    window
        .update(cx, |viewer, _, cx| {
            assert!(viewer.analysis.as_ref().is_some_and(Task::is_finished));
            assert!(markdown.read(cx).can_suspend_history());
            viewer.show_preview(true, cx);
            assert_eq!(viewer.markdown.as_ref(), Some(&markdown));
            assert_eq!(markdown.read(cx).source_rows()[0].text, latest);
            assert!(!markdown.read(cx).can_suspend_history());
        })
        .unwrap();
}
