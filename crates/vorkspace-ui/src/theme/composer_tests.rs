use super::*;

#[test]
fn status_ink_keeps_contrast_over_dark_surfaces_and_washes() {
    let _restore = test_appearance(&Default::default());
    for (role, expected) in [
        (StatusColor::Danger, 0xf87171),
        (StatusColor::Warning, 0xfbbf24),
        (StatusColor::Success, 0x10b981),
    ] {
        let ink = status(role, 1.);
        assert_eq!(ink, rgb(expected).into());
        assert_eq!(status(role, 0.1), ink.opacity(0.1));
        let pane = floating_fill();
        let card = pane.blend(content(0.03));
        for background in [
            pane,
            card,
            pane.blend(ink.opacity(0.15)),
            card.blend(ink.opacity(0.15)),
        ] {
            let contrast = test_contrast(ink, background);
            assert!(contrast >= 4.5, "{role:?} at {contrast}");
        }
    }
}

#[test]
fn changing_glass_preserves_the_dark_palette_and_sidebar_opacity() {
    let p = crate::preferences::Preferences {
        sidebar_opacity: 43,
        body_glass: false,
        ..Default::default()
    };
    let _restore = test_appearance(&p);
    assert_eq!(shell_fill(), surface(0.43));
    assert_eq!(pane_fill(), surface(1.));
    assert_eq!(accent_color(), rgb(ACCENT).into());
    assert_eq!(content(1.), rgb(TEXT).into());
    assert_eq!(
        highlight_color(0x569cd6),
        syntax_color("var(--syntax-keyword)")
    );
    assert_eq!(composer_fill(), content(0.03));
    assert_eq!(composer_blur(), 24.);
    assert_eq!(composer_border(false), content(0.1));
    assert_eq!(composer_border(true), content(0.2));

    configure(&crate::preferences::Preferences {
        body_glass: true,
        ..p
    });
    assert_eq!(shell_fill(), surface(0.43));
    assert_eq!(pane_fill(), surface(GLASS_PANE_OPACITY));
    assert_eq!(accent_color(), rgb(ACCENT).into());
}
