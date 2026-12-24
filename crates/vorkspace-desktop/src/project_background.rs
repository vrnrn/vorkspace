//! Prepare a chat wallpaper texture once. Cover cropping, corner clipping and
//! view-relative masks happen while painting, including during live resize.
use crate::image_source::to_render_image;
use std::{path::Path, sync::Arc};
use vorkspace_core::project_appearance::background_texture;
use vorkspace_core::project_appearance::{Background, Effect, read_image};
use vorkspace_ui::radius;
use vorkui::Corners;
use vorkui::{
    App, Asset, Context, ObjectFit, RenderImage, Role, Window, canvas, div, img, prelude::*, px,
};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    effect: Effect,
}

struct BackgroundTexture;
impl Asset for BackgroundTexture {
    type Source = Key;
    type Output = Result<Arc<RenderImage>, String>;

    fn load(
        key: Key,
        _: &mut App,
    ) -> impl std::future::Future<Output = Self::Output> + Send + 'static {
        // The worker only owns the path and the effect.
        prepare_texture(key)
    }
}

async fn prepare_texture(key: Key) -> Result<Arc<RenderImage>, String> {
    let source = read_image(Path::new(&key.path))?;
    Ok(to_render_image(background_texture(&source, key.effect)))
}

#[derive(Default)]
pub(crate) struct ProjectBackground {
    preview: bool,
    settings: Option<Background>,
    empty: bool,
    key: Option<Key>,
    image: Option<Arc<RenderImage>>,
    failed: bool,
    loading: bool,
}
impl ProjectBackground {
    #[cfg(test)]
    pub(crate) fn prepared_image(&self) -> Option<Arc<RenderImage>> {
        self.image.clone()
    }
    pub(crate) fn preview() -> Self {
        Self {
            preview: true,
            ..Self::default()
        }
    }
    pub(crate) fn configure(
        &mut self,
        settings: Option<Background>,
        empty: bool,
        cx: &mut Context<Self>,
    ) {
        if self.settings == settings && self.empty == empty {
            return;
        }
        if self.settings.as_ref().map(|s| &s.path) != settings.as_ref().map(|s| &s.path) {
            self.loading = false;
            self.image = None;
            self.key = None;
            self.failed = false;
        }
        self.settings = settings;
        self.empty = empty;
        cx.notify();
    }
    fn prepare(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        self.key = Some(key.clone());
        self.failed = false;
        // VorkUI shares pending jobs and completed textures across views. A warm
        // hit returns in this render, with the same prepared render sprite.
        // Closing the first tab cannot cancel a load another tab is waiting on.
        match window.use_asset::<BackgroundTexture>(&key, cx) {
            Some(Ok(image)) => {
                self.image = Some(image);
                self.loading = false;
            }
            Some(Err(_)) => {
                self.image = None;
                self.failed = true;
                self.loading = false;
            }
            None => self.loading = true,
        }
    }
    fn mask(&self, begin: bool, settings: &Background) -> impl IntoElement {
        let corners = if self.preview {
            Corners::all(px(radius::SURFACE - 1.))
        } else {
            Corners::default()
        };
        let empty = self.empty;
        let opacity = settings.opacity(empty);
        let haze = settings.effect == Effect::GradientBlur;
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                window.paint_quad(
                    vorkui::fill(bounds, vorkui::black())
                        .corner_radii(corners)
                        .border_widths(vorkui::Edges {
                            left: px(1.),
                            ..Default::default()
                        })
                        .effect(vorkui::render::background_mask(begin, empty, haze, opacity)),
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Render for ProjectBackground {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(settings) = self.settings.clone().filter(|s| s.opacity(self.empty) > 0.) else {
            return div().into_any_element();
        };
        let key = Key {
            path: settings.path.clone(),
            effect: settings.effect,
        };
        if self.key.as_ref() != Some(&key) || self.loading {
            self.prepare(key, window, cx);
        }
        div()
            .id("project-chat-background")
            .debug_selector(|| "project-chat-background".into())
            .role(Role::Image)
            .aria_label("Chat background")
            .absolute()
            .size_full()
            .overflow_hidden()
            .when_some(self.image.clone(), |d, image| {
                d.child(self.mask(true, &settings))
                    .child(img(image).size_full().object_fit(ObjectFit::Cover))
                    .child(self.mask(false, &settings))
            })
            .when(self.preview && self.failed, |d| {
                d.child(
                    div()
                        .p_4()
                        .role(Role::Status)
                        .text_size(px(12.))
                        .text_color(vorkspace_ui::theme::warning())
                        .child("The selected image could not be loaded."),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
