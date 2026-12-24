//! Contracts exercised through the embedded framework’s public entry points.
use vorkui::{AppContext, TextRun, WindowTextSystem, px};

#[test]
fn changing_line_clamp_keeps_complete_wrapping_geometry() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new_entity(|_| vorkui::EmptyView)
        })
        .unwrap()
    });
    let source = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu";
    let run = TextRun {
        len: source.len(),
        ..Default::default()
    };
    for clamps in [
        [None, Some(1), Some(2), None, Some(3)],
        [Some(2), None, Some(3), Some(1), None],
    ] {
        window
            .update(cx, |_, window, cx| {
                for clamp in clamps {
                    let actual = window
                        .text_system()
                        .shape_text(
                            source.into(),
                            px(14.),
                            std::slice::from_ref(&run),
                            Some(px(50.)),
                            clamp,
                        )
                        .unwrap();
                    let reference = WindowTextSystem::new(cx.text_system().clone())
                        .shape_text(
                            source.into(),
                            px(14.),
                            std::slice::from_ref(&run),
                            Some(px(50.)),
                            clamp,
                        )
                        .unwrap();
                    assert_eq!(actual.len(), 1);
                    assert_eq!(actual[0].text.as_str(), source);
                    assert_eq!(actual[0].wrap_boundaries, reference[0].wrap_boundaries);
                    match clamp {
                        Some(limit) => assert_eq!(actual[0].wrap_boundaries.len(), limit - 1),
                        None => assert!(actual[0].wrap_boundaries.len() > 3),
                    }
                }
            })
            .unwrap();
        cx.refresh().unwrap();
    }
}
