use super::*;
use vorkui::size;

fn wallpaper(effect: Effect) -> Background {
    Background {
        path: concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../vorkspace-view/assets/vorkspace.png"
        )
        .into(),
        effect,
        ..Default::default()
    }
}

#[test]
fn a_missing_wallpaper_can_be_replaced_in_the_preview() {
    let cx = &mut vorkui::TestAppContext::new();
    let dir = tempfile::tempdir().unwrap();
    let window = cx.add_window(|_, _| ChatBackground {
        settings: Some(Background {
            path: dir.path().join("missing.png").to_string_lossy().into(),
            ..Default::default()
        }),
        empty: true,
        ..ChatBackground::preview()
    });
    cx.run_until_parked();
    window
        .update(cx, |background, _, cx| {
            assert!(background.failed);
            assert!(!background.loading);
            background.configure(Some(wallpaper(Effect::None)), true, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |background, _, _| {
            assert!(!background.failed);
            assert!(background.prepared_image().is_some());
        })
        .unwrap();
}

#[test]
fn new_views_share_pending_artwork_and_draw_warm_images_on_the_first_frame() {
    let cx = &mut vorkui::TestAppContext::new();
    struct Surface(Vec<vorkui::Entity<ChatBackground>>);
    impl Render for Surface {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .relative()
                .size_full()
                .children(self.0.iter().cloned())
        }
    }
    let settings = wallpaper(Effect::Dither);
    let window = cx.add_window(|_, cx| {
        Surface(
            (0..2)
                .map(|_| {
                    cx.new_entity(|_| ChatBackground {
                        settings: Some(settings.clone()),
                        empty: true,
                        ..Default::default()
                    })
                })
                .collect(),
        )
    });
    let image = window
        .update(cx, |surface, _, cx| {
            let first = surface.0[0].read(cx).image.as_ref().unwrap();
            let second = surface.0[1].read(cx).image.as_ref().unwrap();
            assert!(
                Arc::ptr_eq(first, second),
                "concurrent views must share a single preparation job"
            );
            first.clone()
        })
        .unwrap();
    let warm = window
        .update(cx, |surface, _, cx| {
            // Drop the original views, as Close All does before its new tab
            // appears. The application's prepared artwork remains available.
            surface.0.clear();
            let warm = cx.new_entity(|_| ChatBackground {
                preview: true,
                settings: Some(settings.clone()),
                empty: true,
                ..Default::default()
            });
            surface.0.push(warm.clone());
            cx.notify();
            warm
        })
        .unwrap();
    // Draw exactly once without giving a new worker a chance to finish.
    cx.update_window(window.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx);
    })
    .unwrap();
    warm.read_with(cx, |background, _cx| {
        assert!(!background.loading);
        assert!(Arc::ptr_eq(background.image.as_ref().unwrap(), &image));
        assert!(image.size(0).width.0 > 0);
    });
    warm.update(cx, |background, cx| {
        background.configure(Some(wallpaper(Effect::None)), true, cx);
    });
    cx.run_until_parked();
    warm.read_with(cx, |background, _| {
        assert!(
            !Arc::ptr_eq(background.image.as_ref().unwrap(), &image),
            "different effects need different textures"
        );
    });
    warm.update(cx, |background, cx| {
        background.configure(Some(settings), true, cx)
    });
    cx.update_window(window.into(), |_, window, cx| {
        window.simulate_next_frame(cx);
        window.draw(cx);
    })
    .unwrap();
    warm.read_with(cx, |background, _| {
        assert!(!background.loading);
        assert!(
            Arc::ptr_eq(background.image.as_ref().unwrap(), &image),
            "returning to an effect reuses its prepared texture immediately"
        );
    });
}

#[test]
fn live_resize_and_opacity_reuse_the_texture_without_a_background_job() {
    let cx = &mut vorkui::TestAppContext::new();
    let window = cx.add_window(|_, _| ChatBackground {
        settings: Some(wallpaper(Effect::Dither)),
        empty: true,
        ..ChatBackground::preview()
    });
    let image = window
        .root(cx)
        .unwrap()
        .read_with(cx, |bg, _| bg.prepared_image().unwrap());
    for (dimensions, empty, opacity) in [
        (size(px(640.), px(900.)), true, 0.17),
        (size(px(1400.), px(650.)), false, 0.33),
    ] {
        window
            .update(cx, |background, _, cx| {
                let mut settings = wallpaper(Effect::Dither);
                settings.empty_opacity = 0.17;
                settings.session_opacity = 0.33;
                background.configure(Some(settings), empty, cx);
            })
            .unwrap();
        cx.simulate_window_resize(window.into(), dimensions);
        window
            .update(cx, |background, window, _| {
                assert!(!background.loading);
                assert!(Arc::ptr_eq(background.image.as_ref().unwrap(), &image));
                let effect = vorkui::render::background_mask(false, empty, false, opacity);
                let mask = window
                    .painted_quads()
                    .into_iter()
                    .find(|q| q.effect == effect)
                    .expect("visible mask with the current opacity");
                let scale = window.scale_factor();
                assert_eq!(mask.bounds.origin, Default::default());
                assert_eq!(mask.bounds.size.width.0, dimensions.width.as_f32() * scale);
                assert_eq!(
                    mask.bounds.size.height.0,
                    dimensions.height.as_f32() * scale
                );
                assert_eq!(mask.corner_radii.top_left.0, (radius::SURFACE - 1.) * scale);
            })
            .unwrap();
    }
}
