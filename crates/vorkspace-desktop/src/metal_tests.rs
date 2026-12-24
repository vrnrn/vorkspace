//! Real Metal regression for the translucent inset shell. No window is opened.
use vorkspace_ui::theme::{content, pane_fill, shell_fill};
use vorkui::render::Renderer;
use vorkui::{Bounds, ContentMask, Corners, DevicePixels, Quad, ScaledPixels, Scene, point, size};

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn radial_cutout_preserves_colored_backdrops_and_nested_fades() {
    use vorkui::render::{edge_fade, radial_cutout};
    use vorkui::{Hsla, black, white};
    let mut renderer = Renderer::headless().unwrap();
    for light in [false, true] {
        for scale in [1., 2.] {
            for clipped in [false, true] {
                let bounds = |x, y, width, height| {
                    Bounds::new(
                        point(ScaledPixels(x * scale), ScaledPixels(y * scale)),
                        size(ScaledPixels(width * scale), ScaledPixels(height * scale)),
                    )
                };
                let full = bounds(0., 0., 128., 144.);
                let cy = if clipped { 24. } else { 64. };
                let mask = bounds(16., cy - 48., 96., 96.);
                let control = bounds(62., cy - 18., 4., 4.);
                let ink = if light { black() } else { white() };
                let quad = |bounds, color: Hsla, effect: vorkui::Effect| Quad {
                    bounds,
                    content_mask: ContentMask { bounds: full },
                    background: color.into(),
                    border_color: Default::default(),
                    effect,
                    corner_radii: Default::default(),
                    border_widths: Default::default(),
                };
                let render = |renderer: &mut Renderer, mode| {
                    let mut scene = Scene::default();
                    for y in (0..144).step_by(8) {
                        for x in (0..128).step_by(8) {
                            let alternate = (x / 8 + y / 8) % 2 == 0;
                            let color = match (light, alternate) {
                                (false, false) => 0x56305280,
                                (false, true) => 0x1e677780,
                                (true, false) => 0xf3c5dcff,
                                (true, true) => 0xc1dae6ff,
                            };
                            scene.push(quad(
                                bounds(x as f32, y as f32, 8., 8.),
                                vorkui::rgba(color).into(),
                                Default::default(),
                            ));
                        }
                    }
                    if mode > 0 {
                        if mode == 2 {
                            scene.push(quad(mask, black(), radial_cutout(true, 0.2)));
                        }
                        // Exercise an independent fade nested inside the surrounding mask.
                        scene.push(quad(full, black(), edge_fade(true, 8. * scale, 8. * scale)));
                        scene.push(quad(full, ink.opacity(0.6), Default::default()));
                        scene.push(quad(full, ink.opacity(0.6), Default::default()));
                        scene.push(quad(
                            full,
                            black(),
                            edge_fade(false, 8. * scale, 8. * scale),
                        ));
                        if mode == 2 {
                            scene.push(quad(mask, black(), radial_cutout(false, 0.2)));
                            // Identity and controls painted after the cutout stay intact.
                            scene.push(quad(control, ink, Default::default()));
                        }
                    }
                    renderer
                        .render_scene_to_image(
                            &scene,
                            size(
                                DevicePixels((128. * scale) as i32),
                                DevicePixels((144. * scale) as i32),
                            ),
                        )
                        .unwrap()
                };
                let background = render(&mut renderer, 0);
                let foreground = render(&mut renderer, 1);
                let cutout = render(&mut renderer, 2);
                let point = |x: f32, y: f32| ((x * scale) as u32, (y * scale) as u32);
                for (x, y) in [point(64., cy), point(61., cy + 3.)] {
                    assert_eq!(
                        cutout.get_pixel(x, y),
                        background.get_pixel(x, y),
                        "center reveals original color and alpha"
                    );
                }
                for (x, y) in [point(5., cy), point(18., cy + 46.)] {
                    assert_eq!(
                        cutout.get_pixel(x, y),
                        foreground.get_pixel(x, y),
                        "outside the circle keeps all content"
                    );
                }
                let (x, y) = point(64., cy - 16.);
                assert_eq!(cutout.get_pixel(x, y)[3], 255);
                assert_eq!(cutout.get_pixel(x, y)[0], if light { 0 } else { 255 });
                let mut previous = -1.;
                for radius in [0.35, 0.55, 0.75, 0.95] {
                    let (x, y) = point(64. + 48. * radius, cy);
                    let channel = if light { 0 } else { 3 };
                    let before = background.get_pixel(x, y)[channel] as f32;
                    let after = foreground.get_pixel(x, y)[channel] as f32;
                    let actual =
                        (cutout.get_pixel(x, y)[channel] as f32 - before) / (after - before);
                    let dx = x as f32 + 0.5 - 64. * scale;
                    let dy = y as f32 + 0.5 - cy * scale;
                    let distance = dx.hypot(dy) / (48. * scale);
                    let t = ((distance - 0.2) / 0.8).clamp(0., 1.);
                    let expected = t.powi(3) * (t * (6. * t - 15.) + 10.);
                    assert!(
                        (actual - expected).abs() < 0.04,
                        "the complete overlapping group follows one gradual fade: {actual} vs {expected}"
                    );
                    assert!(actual > previous);
                    previous = actual;
                }
            }
        }
    }
}

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn background_artwork_mask_rounds_fades_and_blurs_without_touching_the_backdrop() {
    use vorkui::render::background_mask;
    use vorkui::{Edges, Hsla, black, white};
    let mut renderer = Renderer::headless().unwrap();
    let full = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(128.), ScaledPixels(200.)),
    );
    let layer = Bounds::new(
        point(ScaledPixels(8.), ScaledPixels(8.)),
        size(ScaledPixels(112.), ScaledPixels(184.)),
    );
    let quad = |bounds, color: Hsla| Quad {
        bounds,
        content_mask: ContentMask { bounds: full },
        background: color.into(),
        border_color: Default::default(),
        effect: Default::default(),
        corner_radii: Default::default(),
        border_widths: Default::default(),
    };
    let render = |renderer: &mut Renderer, haze, empty, alpha| {
        let mut scene = Scene::default();
        scene.push(quad(full, vorkui::rgba(0x20408080).into()));
        let marker = |begin| {
            let mut q = quad(layer, black());
            q.effect = background_mask(begin, empty, haze, 0.65);
            q.border_widths = Edges {
                left: ScaledPixels(1.),
                ..Default::default()
            };
            q.corner_radii = Corners::all(ScaledPixels(12.));
            q
        };
        scene.push(marker(true));
        for x in 8..120 {
            let stripe = Bounds::new(
                point(ScaledPixels(x as f32), ScaledPixels(8.)),
                size(ScaledPixels(1.), ScaledPixels(184.)),
            );
            scene.push(quad(
                stripe,
                if x % 2 == 0 {
                    black().opacity(alpha)
                } else {
                    white().opacity(alpha)
                },
            ));
        }
        scene.push(marker(false));
        renderer
            .render_scene_to_image(&scene, size(DevicePixels(128), DevicePixels(200)))
            .unwrap()
    };
    let plain = render(&mut renderer, false, true, 1.);
    let base = plain.get_pixel(0, 0);
    assert_eq!(
        plain.get_pixel(8, 8),
        base,
        "the rounded top corner reveals the original backdrop"
    );
    assert_eq!(
        plain.get_pixel(119, 8),
        base,
        "both top corners are clipped"
    );
    assert!(
        (208..=213).contains(&plain.get_pixel(35, 30)[3]),
        "65% opacity over the translucent native backdrop"
    );
    for (percent, fade) in [
        (30., 0.79),
        (42., 0.50),
        (54., 0.20),
        (64., 0.05),
        (72., 0.),
        (90., 0.),
    ] {
        let y = (8. + 184. * percent / 100.) as u32;
        let expected = 128. + 127. * 0.65 * fade;
        assert!(
            (plain.get_pixel(35, y)[3] as f32 - expected).abs() < 3.,
            "Background fade at {percent}%"
        );
    }
    let translucent = render(&mut renderer, false, true, 0.5);
    assert!(
        (167..=173).contains(&translucent.get_pixel(35, 30)[3]),
        "the artwork's alpha survives isolation and masking"
    );
    let haze = render(&mut renderer, true, true, 1.);
    assert_eq!(haze.get_pixel(8, 8), base);
    assert_eq!(
        haze.get_pixel(35, 30),
        plain.get_pixel(35, 30),
        "Haze keeps the top of the artwork sharp"
    );
    let plain_contrast =
        (plain.get_pixel(35, 100)[0] as i32 - plain.get_pixel(34, 100)[0] as i32).abs();
    let haze_contrast =
        (haze.get_pixel(35, 100)[0] as i32 - haze.get_pixel(34, 100)[0] as i32).abs();
    assert!(
        haze_contrast < plain_contrast / 2,
        "Haze blends real Gaussian layers below the sharp top"
    );
    assert_eq!(
        haze.get_pixel(35, 190),
        base,
        "the fade preserves the actual native backdrop"
    );
    let session = render(&mut renderer, false, false, 1.);
    assert!(session.get_pixel(35, 70)[3] < plain.get_pixel(35, 70)[3]);
}

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn tab_title_fade_preserves_the_background_and_only_fades_the_right_edge() {
    use vorkui::render::horizontal_fade;
    use vorkui::{Hsla, black, white};
    let mut renderer = Renderer::headless().unwrap();
    let full = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(192.), ScaledPixels(32.)),
    );
    let label = Bounds::new(
        point(ScaledPixels(8.), ScaledPixels(4.)),
        size(ScaledPixels(80.), ScaledPixels(24.)),
    );
    let quad = |bounds, color: Hsla, effect: vorkui::Effect| Quad {
        bounds,
        content_mask: ContentMask { bounds: full },
        background: color.into(),
        border_color: Default::default(),
        effect,
        corner_radii: Default::default(),
        border_widths: Default::default(),
    };
    let mut scene = Scene::default();
    scene.push(quad(
        full,
        vorkui::rgba(0x20408080).into(),
        Default::default(),
    ));
    // Disjoint labels share draw orders. The renderer must pair their masks
    // even when VorkUI batches both begins before both ends.
    for label in [
        label,
        Bounds::new(point(ScaledPixels(104.), ScaledPixels(4.)), label.size),
    ] {
        scene.push(quad(label, black(), horizontal_fade(true, 40.)));
        scene.push(quad(label, white(), Default::default()));
        scene.push(quad(label, black(), horizontal_fade(false, 40.)));
    }
    let image = renderer
        .render_scene_to_image(&scene, size(DevicePixels(192), DevicePixels(32)))
        .unwrap();
    assert_eq!(
        image.get_pixel(12, 5)[3],
        255,
        "the top and left edges stay clear"
    );
    assert_eq!(
        image.get_pixel(47, 16)[3],
        255,
        "text before the last 40px stays opaque"
    );
    assert!(
        (188..=194).contains(&image.get_pixel(68, 16)[3]),
        "the ramp is halfway faded at 20px"
    );
    assert!(
        (128..=132).contains(&image.get_pixel(87, 16)[3]),
        "the right edge reveals the translucent background"
    );
    assert_eq!(
        image.get_pixel(90, 16)[3],
        128,
        "the mask stays inside the label"
    );
    assert_eq!(
        image.get_pixel(108, 5)[3],
        255,
        "the next tab keeps its own text"
    );
    assert!(
        (188..=194).contains(&image.get_pixel(164, 16)[3]),
        "the next tab has an independent ramp"
    );
    assert!((128..=132).contains(&image.get_pixel(183, 16)[3]));
}

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn transcript_fades_mask_the_group_and_preserve_the_native_background() {
    use vorkui::render::edge_fade;
    use vorkui::{Hsla, black, white};
    let mut renderer = Renderer::headless().unwrap();
    let full = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(32.), ScaledPixels(96.)),
    );
    let mask = Bounds::new(
        point(ScaledPixels(4.), ScaledPixels(8.)),
        size(ScaledPixels(24.), ScaledPixels(80.)),
    );
    let quad = |bounds, color: Hsla, effect: vorkui::Effect| Quad {
        bounds,
        content_mask: ContentMask { bounds: full },
        background: color.into(),
        border_color: Default::default(),
        effect,
        corner_radii: Default::default(),
        border_widths: Default::default(),
    };
    let mut scene = Scene::default();
    scene.push(quad(
        full,
        vorkui::rgba(0x20408080).into(),
        Default::default(),
    ));
    scene.push(quad(mask, black(), edge_fade(true, 16., 24.)));
    // Overlapping fills must fade as one group, rather than accumulate alpha.
    scene.push(quad(mask, white().opacity(0.6), Default::default()));
    scene.push(quad(mask, white().opacity(0.6), Default::default()));
    scene.push(quad(mask, black(), edge_fade(false, 16., 24.)));
    // A control drawn after the mask must remain fully visible.
    let control = Bounds::new(
        point(ScaledPixels(18.), ScaledPixels(82.)),
        size(ScaledPixels(6.), ScaledPixels(4.)),
    );
    scene.push(quad(control, white(), Default::default()));
    let image = renderer
        .render_scene_to_image(&scene, size(DevicePixels(32), DevicePixels(96)))
        .unwrap();
    let alpha = |y| image.get_pixel(8, y)[3] as i32;
    assert_eq!(
        image.get_pixel(0, 48)[3],
        128,
        "outside the transcript retains native transparency"
    );
    assert!(
        alpha(8) < 135 && alpha(87) < 135,
        "both edges reveal the original background"
    );
    assert!(
        (232..=237).contains(&alpha(48)),
        "center retains both overlapping fills"
    );
    assert!(
        (alpha(16) - ((128 + alpha(48)) / 2)).abs() < 7,
        "top midpoint fades the composite once"
    );
    assert!(
        (alpha(76) - ((128 + alpha(48)) / 2)).abs() < 7,
        "bottom midpoint uses its own fade height"
    );
    assert_eq!(
        image.get_pixel(20, 83)[3],
        255,
        "floating controls sit above the mask"
    );
}

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn overlapping_shell_pane_and_hover_preserve_source_over_alpha() {
    vorkspace_ui::theme::configure(&Default::default());
    let shell = shell_fill().a;
    assert!(shell < 1. && pane_fill().a < 1.);
    let composited = |opacity: f32| ((opacity + shell * (1. - opacity)) * 255.).round() as u8;
    let mut renderer = Renderer::headless().unwrap();
    let bounds = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(16.), ScaledPixels(16.)),
    );
    let quad = |background: vorkui::Hsla, radius| Quad {
        bounds,
        content_mask: ContentMask { bounds },
        background: background.into(),
        border_color: Default::default(),
        effect: Default::default(),
        corner_radii: Corners::all(ScaledPixels(radius)),
        border_widths: Default::default(),
    };
    let mut scene = Scene::default();
    scene.push(quad(shell_fill(), 0.));
    scene.push(quad(pane_fill(), 6.));
    let pixels = renderer
        .render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))
        .unwrap();
    let center = pixels.get_pixel(8, 8)[3];
    let corner = pixels.get_pixel(0, 0)[3];
    assert!(
        center.abs_diff(composited(pane_fill().a)) <= 1,
        "pane must retain transparency, alpha={center}"
    );
    assert!(
        corner.abs_diff(composited(0.)) <= 1,
        "rounded corner must expose the shell, alpha={corner}"
    );

    let mut scene = Scene::default();
    scene.push(quad(shell_fill(), 0.));
    scene.push(quad(content(0.1), 0.));
    let pixels = renderer
        .render_scene_to_image(&scene, size(DevicePixels(16), DevicePixels(16)))
        .unwrap();
    assert!(
        pixels.get_pixel(8, 8)[3].abs_diff(composited(0.1)) <= 1,
        "hover fill must not accumulate alpha additively"
    );
}
#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn backdrop_marker_blurs_only_inside_its_rounded_bounds() {
    use vorkui::{Edges, Hsla, black, white};
    let mut renderer = Renderer::headless().unwrap();
    let full = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(64.), ScaledPixels(32.)),
    );
    let quad = |bounds: Bounds<ScaledPixels>, background: Hsla, effect| Quad {
        bounds,
        content_mask: ContentMask { bounds: full },
        background: background.into(),
        effect,
        border_color: Default::default(),
        corner_radii: Corners::all(ScaledPixels(0.)),
        border_widths: Edges::default(),
    };
    let mut scene = Scene::default();
    // A hard black|white edge down the middle.
    scene.push(quad(full, black(), Default::default()));
    scene.push(quad(
        Bounds::new(
            full.center() - point(ScaledPixels(0.), ScaledPixels(16.)),
            size(ScaledPixels(32.), ScaledPixels(32.)),
        ),
        white(),
        Default::default(),
    ));
    // Frosted glass over the left half's right side, with no tint of its own.
    let glass = Bounds::new(
        point(ScaledPixels(16.), ScaledPixels(0.)),
        size(ScaledPixels(32.), ScaledPixels(32.)),
    );
    scene.push(quad(
        glass,
        vorkui::transparent_black(),
        vorkui::render::backdrop_blur(6.),
    ));
    let pixels = renderer
        .render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(32)))
        .unwrap();
    let red = |x| pixels.get_pixel(x, 16)[0];
    // Outside the glass the edge stays hard.
    assert_eq!((red(4), red(60)), (0, 255));
    // Inside, both sides of the edge soften toward each other.
    assert!(
        (20..120).contains(&red(30)),
        "left of edge, red={}",
        red(30)
    );
    assert!(
        (135..236).contains(&red(33)),
        "right of edge, red={}",
        red(33)
    );
}

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn drop_shadows_paint_only_outside_their_element() {
    let mut renderer = Renderer::headless().unwrap();
    let full = Bounds::new(
        point(ScaledPixels(0.), ScaledPixels(0.)),
        size(ScaledPixels(48.), ScaledPixels(48.)),
    );
    let element = Bounds::new(
        point(ScaledPixels(12.), ScaledPixels(12.)),
        size(ScaledPixels(24.), ScaledPixels(24.)),
    );
    let mut scene = Scene::default();
    // An unfilled box with a dark shadow-sm-like drop beneath it.
    scene.push(vorkui::Shadow {
        blur_radius: ScaledPixels(3.),
        bounds: element + point(ScaledPixels(0.), ScaledPixels(2.)),
        corner_radii: Corners::all(ScaledPixels(6.)),
        content_mask: ContentMask { bounds: full },
        color: vorkui::black(),
        element_bounds: element,
        element_corner_radii: Corners::all(ScaledPixels(6.)),
    });
    let pixels = renderer
        .render_scene_to_image(&scene, size(DevicePixels(48), DevicePixels(48)))
        .unwrap();
    let alpha = |x, y| pixels.get_pixel(x, y)[3];
    assert_eq!(alpha(24, 24), 0, "the box's own interior stays clear");
    assert!(alpha(24, 37) > 0, "the drop still shows below the box");
}

#[test]
fn system_font_resolves_medium_to_its_own_face() {
    use vorkui::{FontRun, FontWeight, font, px};
    let text = vorkui::MacText::new();
    let width = |weight| {
        let mut f = font(".AppleSystemUIFont");
        f.weight = weight;
        let id = text.font_id(&f).unwrap();
        (
            id,
            text.layout_line(
                "Search",
                px(14.),
                &[FontRun {
                    len: 6,
                    font_id: id,
                }],
            )
            .width,
        )
    };
    let (regular, regular_width) = width(FontWeight::NORMAL);
    let (medium, medium_width) = width(FontWeight::MEDIUM);
    let (semibold, _) = width(FontWeight::SEMIBOLD);
    // `font-medium` labels (rail rows, search, titles) must not fall back to Regular.
    assert_ne!(medium, regular);
    assert_ne!(medium, semibold);
    assert!(medium_width > regular_width);
}

#[test]
#[ignore = "Requires a Metal device; run explicitly on macOS"]
fn disjoint_paths_preserve_gradient_positions_and_overlaps_blend_once() {
    use vorkui::{Background, PathBuilder, hsla, linear_color_stop, linear_gradient, px, rgb};

    let mut renderer = Renderer::headless().unwrap();
    let render = |renderer: &mut Renderer, rects: &[(f32, f32)], color: Background| {
        let mut scene = Scene::default();
        for &(left, right) in rects {
            let mut path = PathBuilder::fill();
            path.move_to(point(px(left), px(19.)));
            path.line_to(point(px(right), px(19.)));
            path.line_to(point(px(right), px(47.)));
            path.line_to(point(px(left), px(47.)));
            let mask = Bounds::new(point(px(0.), px(0.)), size(px(256.), px(48.)));
            scene.add_path(path.build().unwrap(), color, mask);
        }
        renderer
            .render_scene_to_image(&scene, size(DevicePixels(256), DevicePixels(48)))
            .unwrap()
    };
    let gradient = linear_gradient(
        90.,
        linear_color_stop(rgb(0xff0000), 0.),
        linear_color_stop(rgb(0x0000ff), 1.),
    );
    let far = render(&mut renderer, &[(12., 44.), (208., 240.)], gradient);
    let alone = render(&mut renderer, &[(208., 240.)], gradient);
    // Dither depends on screen position, so compare pixels at the same coordinates.
    for x in 208..240 {
        assert_eq!(far.get_pixel(x, 32), alone.get_pixel(x, 32));
    }
    assert!(far.get_pixel(212, 32)[0].abs_diff(far.get_pixel(236, 32)[0]) > 100);
    assert_eq!(far.get_pixel(120, 32)[3], 0);

    let ink = hsla(0., 0., 1., 0.5).into();
    let strips = [(10., 10.6), (10.65, 11.3), (208., 240.)];
    let near = render(&mut renderer, &strips[..2], ink);
    let wide = render(&mut renderer, &strips, ink);
    assert!(near.get_pixel(10, 32)[3] > 0);
    assert_eq!(near.get_pixel(10, 32), wide.get_pixel(10, 32));

    let overlap = render(&mut renderer, &[(12., 44.), (28., 60.)], ink);
    assert!((126..=129).contains(&overlap.get_pixel(20, 32)[3]));
    assert!((190..=193).contains(&overlap.get_pixel(36, 32)[3]));
    assert_eq!(overlap.get_pixel(220, 32)[3], 0);
}
