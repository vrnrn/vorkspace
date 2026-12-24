use super::*;
use base64::Engine;
use vorkui::{VisualTestContext, point};

#[test]
fn completed_svg_and_mermaid_open_the_shell_lightbox() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(crate::image_lightbox::bind);
    let (window, _, active) = super::tests::window(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    for (language, source) in [
        (
            "svg",
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 200"><rect width="400" height="200" fill="#4da3f5"/></svg>"##,
        ),
        ("mermaid", "flowchart LR\n A[Start] --> B[Finish]"),
    ] {
        window
            .update(visual, |shell, _, cx| {
                shell.sessions[&active].update(cx, |view, cx| {
                    view.summary.has_messages = true;
                    cx.notify();
                });
                let transcript = shell.sessions[&active].read(cx).transcript.clone();
                transcript.update(cx, |view, cx| {
                    view.patch(
                        0,
                        vec![vorkspace_core::transcript::Row {
                            role: "assistant".into(),
                            text: format!("```{language}\n{source}\n```"),
                            first: true,
                            sent_at: None,
                        }],
                        cx,
                    )
                });
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let expand = visual.debug_bounds("expand-diagram").unwrap();
        visual.simulate_click(expand.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("image-lightbox").is_some());
        assert!(visual.debug_bounds("diagram-zoom-in").is_some());
        visual.simulate_keystrokes("escape");
        assert!(visual.debug_bounds("image-lightbox").is_none());
        let image = visual.debug_bounds("inline-diagram").unwrap();
        visual.simulate_click(image.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("image-lightbox").is_some());
        visual.simulate_keystrokes("escape");
    }
}

#[test]
fn image_lightbox_opens_from_composer_and_sent_images_and_restores_focus() {
    let cx = &mut vorkui::TestAppContext::new();
    cx.update(|cx| {
        crate::input::bind(cx);
        crate::image_lightbox::bind(cx);
        vorkspace_ui::clock::use_test_clock(cx);
    });
    let (window, _, active) = super::tests::window(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let path = std::env::temp_dir().join(format!(
        "vorkspace-lightbox-{}.png",
        vorkspace_core::bot::new_id()
    ));
    std::fs::write(&path, base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap()).unwrap();
    let input = window
        .update(visual, |shell, window, cx| {
            let input = shell.sessions[&active].read(cx).input.clone();
            shell.sessions[&active].update(cx, |view, cx| {
                view.input
                    .update(cx, |input, cx| input.set_text("Keep this draft".into(), cx));
                cx.notify();
            });
            window.focus(&input.focus_handle(cx), cx);
            input
        })
        .unwrap();
    visual.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem {
            entries: vec![vorkui::ClipboardEntry::ExternalPaths(
                vorkui::ExternalPaths(vec![path.clone()]),
            )],
        })
    });
    let modifier = "cmd";
    visual.simulate_keystrokes(&format!("{modifier}-v"));
    visual.run_until_parked();
    visual.refresh().unwrap();
    let thumbnail = visual.debug_bounds("composer-image-0").unwrap();
    visual.simulate_click(thumbnail.center(), Default::default());
    assert_eq!(
        visual.debug_bounds("image-lightbox").unwrap().size,
        window.update(visual, |_, w, _| w.viewport_size()).unwrap()
    );
    visual.simulate_keystrokes("escape");
    assert!(visual.debug_bounds("image-lightbox").is_none());
    window
        .update(visual, |shell, w, cx| {
            assert!(input.focus_handle(cx).is_focused(w));
            assert_eq!(input.read(cx).content.as_str(), "Keep this draft");
            assert!(shell.image_lightbox.is_none());
        })
        .unwrap();

    // The remove button overlaps the thumbnail but must not open its preview.
    let thumbnail = visual.debug_bounds("composer-image-0").unwrap();
    visual.simulate_click(
        point(thumbnail.right() - px(4.), thumbnail.top() + px(4.)),
        Default::default(),
    );
    assert!(visual.debug_bounds("composer-image-0").is_none());
    assert!(visual.debug_bounds("image-lightbox").is_none());

    let data = base64::engine::general_purpose::STANDARD.encode(br##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="480"><rect width="640" height="480" fill="#4da3f5"/></svg>"##);
    window.update(visual, |shell, _, cx| {
        shell.sessions[&active].update(cx, |view, cx| {
            view.summary.has_messages = true;
            cx.notify();
        });
        let transcript = shell.sessions[&active].read(cx).transcript.clone();
        transcript.update(cx, |view, cx| view.patch(0, vec![
            vorkspace_core::transcript::Row { role: "user".into(), text: "Look at this".into(), first: true, sent_at: None },
            vorkspace_core::transcript::Row { role: vorkspace_core::transcript::attachments::ROLE.into(), text: serde_json::json!([{"kind":"image", "name":"Persisted image", "mimeType":"image/svg+xml", "data":data}]).to_string(), first: true, sent_at: None },
        ], cx));
    }).unwrap();
    visual.refresh().unwrap();
    let sent = visual.debug_bounds("transcript-image-0").unwrap();
    visual.simulate_click(sent.center(), Default::default());
    assert!(visual.debug_bounds("image-lightbox").is_some());
    assert!(visual.debug_bounds("lightbox-image").is_some());
    // A press on the backdrop closes immediately, on mouse down.
    visual.simulate_mouse_down(point(px(4.), px(4.)), MouseButton::Left, Default::default());
    visual.simulate_mouse_up(point(px(4.), px(4.)), MouseButton::Left, Default::default());
    assert!(visual.debug_bounds("image-lightbox").is_none());
    let sent = visual.debug_bounds("transcript-image-0").unwrap();
    visual.simulate_click(sent.center(), Default::default());
    let close = visual.debug_bounds("close-image-preview").unwrap();
    visual.simulate_click(close.center(), Default::default());
    assert!(visual.debug_bounds("image-lightbox").is_none());
    std::fs::remove_file(path).unwrap();
}
