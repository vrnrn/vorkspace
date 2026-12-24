//! Direct presentation port of AgentTranscript's ActivityPhaseGroup and PhaseStep.
use std::collections::HashSet;
use vorkspace_core::tool::ToolCall;
use vorkui::{
    AnyElement, App, Bounds, Element, LayoutId, Pixels, StyledText, Window, point, prelude::*,
};

/// Text shaded by a band of light, synchronized with the window's working indicators.
pub(crate) fn shimmer(text: String) -> AnyElement {
    GlyphShimmer {
        text: StyledText::new(text),
        #[cfg(test)]
        fixed_time: None,
    }
    .into_any_element()
}

/// Shade a fixed glyph layout without changing run boundaries or kerning.
struct GlyphShimmer {
    text: StyledText,
    #[cfg(test)]
    fixed_time: Option<f32>,
}
impl Element for GlyphShimmer {
    type Layout = ();
    type Geometry = ();
    fn request_layout(&mut self, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        #[cfg(test)]
        if self.fixed_time.is_none() {
            shimmer_clock_tests::arm_reference_clock(window, cx);
        }
        self.text.request_layout(window, cx)
    }
    fn prepaint(
        &mut self,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text.prepaint(bounds, state, window, cx);
    }
    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if !bounds.intersects(&window.content_mask().bounds) {
            return;
        }
        #[cfg(test)]
        let elapsed = self
            .fixed_time
            .or_else(|| shimmer_clock_tests::reference_elapsed(cx))
            .unwrap_or_else(|| (window.pulse(cx) % 1800) as f32 / 1000.);
        #[cfg(not(test))]
        let elapsed = (window.pulse(cx) % 1800) as f32 / 1000.;
        let center = elapsed - 0.4;
        let layout = self.text.layout();
        let line_height = layout.line_height();
        // Callers use a single truncated line; StyledText's layout keeps
        // overflow, font fallback and plain-text geometry identical.
        let lines = layout.line_layouts();
        window.paint_layer(bounds, |window| {
            for wrapped in lines.iter() {
                let line = &wrapped.unwrapped_layout;
                let baseline = (line_height - line.ascent - line.descent) / 2. + line.ascent;
                let width = f32::from(line.width).max(1.);
                for run in &line.runs {
                    for glyph in &run.glyphs {
                        // Sample at the glyph's middle so a letter lights
                        // as the band's centre crosses it.
                        let x = f32::from(glyph.position.x + line.font_size * 0.25) / width;
                        let lit = vorkspace_ui::fluid::shimmer_sweep(x, center);
                        let origin =
                            bounds.origin + point(glyph.position.x, baseline + glyph.position.y);
                        if glyph.is_emoji {
                            let _ =
                                window.paint_emoji(origin, run.font_id, glyph.id, line.font_size);
                        } else {
                            let _ = window.paint_glyph(
                                origin,
                                run.font_id,
                                glyph.id,
                                line.font_size,
                                vorkspace_ui::theme::content(0.4 + 0.6 * lit),
                            );
                        }
                    }
                }
            }
        });
    }
}

pub(crate) fn file_icon(path: &str, side: f32) -> AnyElement {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    vorkspace_ui::file_icons::file_type_icon(name, false, false, side)
}
pub(crate) fn summary<'a>(
    tools: impl IntoIterator<Item = &'a ToolCall>,
    live: bool,
) -> (String, &'static str) {
    let mut order = Vec::new();
    let mut reads = HashSet::new();
    let mut edits = HashSet::new();
    let mut searches = 0;
    let mut read_calls = 0;
    let mut edit_calls = 0;
    let mut commands = 0;
    let mut others = 0;
    let mut current = "think";
    for tool in tools {
        let (action, target) = tool.summary();
        let kind = match action.as_str() {
            "Read" | "List" | "Search" | "Find" => "research",
            "Edit" | "Write" => "edit",
            "Run" => "run",
            _ => "other",
        };
        if !order.contains(&kind) {
            order.push(kind);
        }
        if live {
            current = kind;
        }
        match action.as_str() {
            "Read" => {
                read_calls += 1;
                reads.insert(target);
            }
            "Edit" | "Write" => {
                edit_calls += 1;
                edits.insert(target);
            }
            "Search" | "Find" | "List" => searches += 1,
            "Run" => commands += 1,
            _ => others += 1,
        }
    }
    let file_label = |paths: &HashSet<String>| {
        if paths.len() == 1 {
            paths
                .iter()
                .next()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_owned()
        } else {
            format!("{} files", paths.len())
        }
    };
    let title = order
        .iter()
        .map(|kind| {
            let live = *kind == current;
            match *kind {
                "research" if searches > 0 && !reads.is_empty() => if live {
                    "Exploring the project"
                } else {
                    "Explored the project"
                }
                .into(),
                "research" if !reads.is_empty() => format!(
                    "{} {}",
                    if live { "Reading" } else { "Read" },
                    file_label(&reads)
                ),
                "research" => if live {
                    "Searching the project"
                } else {
                    "Searched the project"
                }
                .into(),
                "edit" => format!(
                    "{} {}",
                    if live { "Editing" } else { "Edited" },
                    file_label(&edits)
                ),
                "run" => format!(
                    "{} {}",
                    if live { "Running" } else { "Ran" },
                    if commands == 1 {
                        "a command".into()
                    } else {
                        format!("{commands} commands")
                    }
                ),
                _ => format!(
                    "{} {}",
                    if live { "Running" } else { "Ran" },
                    if others == 1 {
                        "a tool".into()
                    } else {
                        format!("{others} tools")
                    }
                ),
            }
        })
        .collect::<Vec<String>>()
        .join(" · ");
    // Equal call counts keep the first matching icon.
    let mut dominant = "terminal";
    let mut most = 0;
    for (count, icon) in [
        (edit_calls, "pencil-line"),
        (commands, "terminal"),
        (read_calls + searches, "search"),
        (others, "terminal"),
    ] {
        if count > most {
            most = count;
            dominant = icon;
        }
    }
    (title, dominant)
}
/// CSS .zen-phase-step: left 6px spine, 8px quarter curve, 20px content inset.
pub(crate) fn rail(last: bool) -> impl IntoElement {
    rail_branch(last, true)
}
pub(crate) fn rail_branch(last: bool, branch: bool) -> impl IntoElement {
    // Theme ink, so the rail is as quiet on paper as it is on dark.
    let color = vorkspace_ui::theme::content(0.14);
    vorkui::div()
        .absolute()
        .top_0()
        .left(vorkui::px(6.))
        .w(vorkui::px(9.))
        .h_full()
        .child(
            vorkui::div()
                .absolute()
                .top_0()
                .left_0()
                .w(vorkui::px(1.))
                .map(|d| {
                    if last {
                        d.h(vorkui::px(7.))
                    } else {
                        d.h_full()
                    }
                })
                .bg(color),
        )
        .when(branch, |d| {
            d.child(
                vorkui::svg()
                    .path("tool-branch")
                    .absolute()
                    .left_0()
                    .top(vorkui::px(6.))
                    .size(vorkui::px(9.))
                    .text_color(color),
            )
        })
}

#[cfg(test)]
mod shimmer_tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use vorkui::{Context, Render, canvas, div, px};

    struct Preview {
        elapsed: f32,
        geometry: Rc<RefCell<Option<(Pixels, String)>>>,
    }
    impl Render for Preview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let elapsed = self.elapsed;
            let geometry = self.geometry.clone();
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .truncate()
                .child(
                    canvas(
                        move |_, window, cx| {
                            let text = "GPT-6.1-Sol working for 29s · office AV café 漢字";
                            let shimmer = GlyphShimmer {
                                text: StyledText::new(text),
                                fixed_time: Some(elapsed),
                            };
                            let layout = shimmer.text.layout().clone();
                            let mut shimmer = shimmer.into_any_element();
                            let available = vorkui::size(
                                vorkui::AvailableSpace::Definite(px(220.)),
                                vorkui::AvailableSpace::MinContent,
                            );
                            let measured = shimmer.layout_as_root(available, window, cx);
                            let plain = StyledText::new(text);
                            let plain_layout = plain.layout().clone();
                            let plain = plain
                                .into_any_element()
                                .layout_as_root(available, window, cx);
                            assert_eq!(measured, plain);
                            let glyphs = |layout: &vorkui::TextLayout| {
                                layout
                                    .line_layouts()
                                    .iter()
                                    .map(|line| format!("{:?}", line.unwrapped_layout.runs))
                                    .collect::<String>()
                            };
                            assert_eq!(glyphs(&layout), glyphs(&plain_layout));
                            *geometry.borrow_mut() = Some((measured.width, glyphs(&layout)));
                        },
                        |_, _, _, _| {},
                    )
                    .w_full()
                    .h(px(20.)),
                )
        }
    }
    #[test]
    fn sweep_preserves_plain_text_kerning_ligatures_and_glyph_positions() {
        let cx = &mut vorkui::TestAppContext::new();
        let geometry = Rc::new(RefCell::new(None));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|_| Preview {
                    elapsed: 0.,
                    geometry: geometry.clone(),
                })
            })
            .unwrap()
        });
        let mut first = None;
        for elapsed in [0., 0.2, 0.6, 1., 1.59, 1.6] {
            window
                .update(cx, |view, _, cx| {
                    view.elapsed = elapsed;
                    cx.notify();
                })
                .unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
            let current = geometry.borrow().clone().expect("shimmer was measured");
            if let Some(first) = &first {
                assert_eq!(first, &current);
            } else {
                first = Some(current);
            }
        }
    }
}

#[cfg(test)]
mod shimmer_clock_tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
        time::{Duration, Instant},
    };
    use vorkui::{
        App, Context, Entity, Render, VisualTestContext, Window, div,
        prelude::*,
        px,
        timing::{Event, Work},
    };

    const PULSE: Duration = Duration::from_millis(50);
    const FRAMES: usize = 40;
    thread_local! {
        static REFERENCE_START: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    // Reproduce the retired one-clock-per-label scheduling in the benchmark only.
    pub(super) fn arm_reference_clock(window: &mut Window, cx: &mut App) {
        if REFERENCE_START.get().is_none() {
            return;
        }
        window.use_keyed_state("shimmer:reference", cx, |_, cx| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(PULSE).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
        });
    }

    pub(super) fn reference_elapsed(cx: &App) -> Option<f32> {
        let start = REFERENCE_START.get()?;
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(start);
        Some((elapsed.as_millis() % 1800) as f32 / 1000.)
    }

    struct Label {
        active: bool,
        renders: usize,
    }

    impl Render for Label {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            div().child(if self.active {
                super::shimmer("Thinking".into())
            } else {
                div().child("Ready").into_any_element()
            })
        }
    }

    #[test]
    fn working_labels_pulse_only_while_visible_and_motion_is_enabled() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = cx.add_window(|_, _| Label {
            active: true,
            renders: 0,
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let renders = |visual: &mut VisualTestContext| {
            window.update(visual, |label, _, _| label.renders).unwrap()
        };
        let step = |visual: &mut VisualTestContext| {
            let before = renders(visual);
            for _ in 0..4 {
                visual.executor().advance_clock(PULSE);
                visual.run_until_parked();
            }
            renders(visual) - before
        };
        let moved = step(visual);
        assert!(moved > 0, "the label redraws as the band moves");
        assert!(moved <= 4, "no more often than the shimmer's frame rate");

        visual.update(|_, cx| cx.set_reduce_motion(true));
        window.update(visual, |_, _, cx| cx.notify()).unwrap();
        visual.run_until_parked();
        assert_eq!(step(visual), 0, "Reduce Motion stops pulse invalidations");

        visual.update(|_, cx| cx.set_reduce_motion(false));
        window
            .update(visual, |label, _, cx| {
                label.active = false;
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(
            step(visual),
            0,
            "an idle label never schedules another pulse"
        );
        assert!(!visual.update(|window, _| window.pulse_pending()));
    }

    struct LabelColumn {
        copies: usize,
        labels: &'static [&'static str],
    }

    impl Render for LabelColumn {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(260.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_size(px(13.))
                .children(self.labels.iter().enumerate().map(|(ix, text)| {
                    div().id(ix).truncate().child(if ix < self.copies {
                        super::shimmer((*text).into())
                    } else {
                        div().child(*text).into_any_element()
                    })
                }))
        }
    }

    struct Columns(Vec<Entity<LabelColumn>>);

    impl Render for Columns {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex().gap(px(6.)).children(self.0.iter().cloned())
        }
    }

    #[derive(Default)]
    struct Sample {
        clock_polls: usize,
        layouts: usize,
        foreground: Duration,
        stack: Vec<Instant>,
    }

    fn sample(reference: bool, labels_active: [usize; 3]) -> Sample {
        let cx = &mut vorkui::TestAppContext::new();
        REFERENCE_START.set(reference.then(|| cx.executor().now()));
        let label_text: [&[&str]; 3] = [
            &[
                "Working on background imports",
                "Check the workspace navigation",
                "Run the release checks",
                "Draft onboarding plan",
            ],
            &[
                "Thinking",
                "Reading the relevant files",
                "Searching the workspace",
                "Running checks",
            ],
            &[
                "Read src/layout.rs",
                "Find visit history references",
                "Run cargo check",
                "Inspect background cache",
            ],
        ];
        let window = cx.add_window(|_, cx| {
            Columns(
                label_text
                    .into_iter()
                    .zip(labels_active)
                    .map(|(labels, copies)| cx.new_entity(|_| LabelColumn { copies, labels }))
                    .collect(),
            )
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.simulate_resize(vorkui::size(px(900.), px(400.)));
        visual.run_until_parked();

        let measurements = Rc::new(RefCell::new(Sample::default()));
        let observer = measurements.clone();
        visual.update(|_, cx| {
            cx.observe_foreground(move |event| {
                let mut sample = observer.borrow_mut();
                match event {
                    Event::Start(work, start) => {
                        sample.stack.push(start);
                        match work {
                            Work::Task(location)
                                if location.file().ends_with("activity.rs")
                                    || location.file().ends_with("window.rs") =>
                            {
                                sample.clock_polls += 1;
                            }
                            Work::Layout => sample.layouts += 1,
                            _ => {}
                        }
                    }
                    Event::End(end) => {
                        if let Some(start) = sample.stack.pop()
                            && sample.stack.is_empty()
                        {
                            sample.foreground += end - start;
                        }
                    }
                    Event::Presented => {}
                }
            });
        });
        for _ in 0..FRAMES {
            visual.executor().advance_clock(PULSE);
            visual.run_until_parked();
        }
        visual.update(|_, cx| cx.observe_foreground(|_| {}));
        REFERENCE_START.set(None);
        std::mem::take(&mut *measurements.borrow_mut())
    }

    #[test]
    #[ignore = "Explicit foreground scheduling benchmark"]
    fn working_label_cpu_cost() {
        for (case, labels) in [
            ("idle", [0, 0, 0]),
            ("one sidebar label", [1, 0, 0]),
            ("one chat label", [0, 1, 0]),
            ("one task label", [0, 0, 1]),
            ("twelve working labels", [4, 4, 4]),
        ] {
            for sample_index in 0..5 {
                let reference_first = sample_index % 2 == 0;
                for reference in [reference_first, !reference_first] {
                    let sample = sample(reference, labels);
                    eprintln!(
                        "{case}, {}: clock_polls={} layouts={} foreground_us={}",
                        if reference { "per label" } else { "shared" },
                        sample.clock_polls,
                        sample.layouts,
                        sample.foreground.as_micros()
                    );
                    let active: usize = labels.iter().sum();
                    let clocks = if reference {
                        active
                    } else {
                        usize::from(active > 0)
                    };
                    assert_eq!(sample.clock_polls, clocks * FRAMES);
                    assert_eq!(sample.layouts, if active == 0 { 0 } else { FRAMES });
                }
            }
        }
    }
}

#[cfg(test)]
mod shimmer_frames {
    use super::*;
    use vorkui::{Context, Render, div, px};

    struct Frames;
    impl Render for Frames {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .p(px(16.))
                .bg(vorkui::rgb(0x161616))
                .text_color(vorkspace_ui::theme::content(1.))
                .text_size(px(14.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children((0..16).map(|i| {
                    let t = i as f32 * 0.1;
                    div()
                        .id(i)
                        .flex()
                        .gap(px(12.))
                        .child(div().w(px(40.)).child(format!("{t:.1}")))
                        .child(div().w(px(320.)).child(GlyphShimmer {
                            text: StyledText::new("Thinking about the layout"),
                            fixed_time: Some(t),
                        }))
                }))
        }
    }

    /// Writes one image of the shimmer at sixteen moments of its sweep.
    #[test]
    #[ignore = "Requires Metal and VORKSPACE_SHIMMER_FRAMES"]
    fn shimmer_frames_capture() {
        let out = std::path::PathBuf::from(std::env::var_os("VORKSPACE_SHIMMER_FRAMES").unwrap());
        let mut cx = vorkui::HeadlessAppContext::new(crate::assets::Assets);
        vorkspace_ui::clock::use_test_clock(&cx);
        vorkspace_ui::theme::configure(&Default::default());
        let window = cx
            .open_window(vorkui::size(px(420.), px(496.)), |_, cx| {
                cx.new_entity(|_| Frames)
            })
            .unwrap();
        cx.run_until_parked();
        cx.capture_screenshot(window.into())
            .unwrap()
            .save(&out)
            .unwrap();
    }
}
