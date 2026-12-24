//! Prepare a chat wallpaper texture once. Cover cropping, corner clipping and
//! view-relative masks happen while painting, including during live resize.
use crate::image_source::to_render_image;
use std::{collections::HashMap, hash::Hash, path::Path, sync::Arc};
use vorkspace_core::project_appearance::{
    Background, Effect, Scope, background_texture, read_image,
};
use vorkspace_ui::{preferences::Preferences, radius};
use vorkui::{
    App, Asset, Context, Corners, Entity, ObjectFit, RenderImage, Role, Window, canvas, div, img,
    prelude::*, px,
};

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: String,
    effect: Effect,
}

/// All panes use one wallpaper. Retain its effects across tab switches, but
/// release even pending textures when that wallpaper is replaced or cleared.
pub(crate) fn forget(path: &str, cx: &mut App) {
    let mut key = Key {
        path: path.to_owned(),
        effect: Effect::None,
    };
    for effect in Effect::ALL {
        key.effect = effect;
        cx.remove_asset::<BackgroundTexture>(&key);
    }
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
    Ok(to_render_image(background_texture(source, key.effect)))
}

pub(crate) fn settings(prefs: &Preferences) -> Option<Background> {
    Some(Background {
        path: prefs.chat_background.clone()?,
        effect: Effect::ALL
            .into_iter()
            .find(|effect| effect.id() == prefs.chat_background_effect)
            .unwrap_or_default(),
        scope: if prefs.chat_background_scope == "empty" {
            Scope::Empty
        } else {
            Scope::All
        },
        empty_opacity: prefs.chat_background_empty.clamp(5, 65) as f32 / 100.,
        session_opacity: prefs.chat_background_session.clamp(5, 65) as f32 / 100.,
    })
}

/// Each pane retains its mask and scroll-independent view. VorkUI shares the texture.
pub(crate) fn for_chat<K: Clone + Eq + Hash>(
    views: &mut HashMap<K, Entity<ChatBackground>>,
    id: &K,
    prefs: &Preferences,
    empty: bool,
    cx: &mut App,
) -> Option<Entity<ChatBackground>> {
    let Some(settings) = settings(prefs).filter(|s| s.opacity(empty) > 0.) else {
        views.remove(id);
        return None;
    };
    let view = views
        .entry(id.clone())
        .or_insert_with(|| cx.new_entity(|_| ChatBackground::default()));
    view.update(cx, |background, cx| {
        background.configure(Some(settings), empty, cx)
    });
    Some(view.clone())
}

#[derive(Default)]
pub(crate) struct ChatBackground {
    preview: bool,
    settings: Option<Background>,
    empty: bool,
    key: Option<Key>,
    image: Option<Arc<RenderImage>>,
    failed: bool,
    loading: bool,
}
impl ChatBackground {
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
    fn mask(&self, begin: bool, haze: bool, opacity: f32) -> impl IntoElement {
        let corners = if self.preview {
            Corners::all(px(radius::SURFACE - 1.))
        } else {
            Corners::default()
        };
        let empty = self.empty;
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

impl Render for ChatBackground {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(settings) = self
            .settings
            .as_ref()
            .filter(|s| s.opacity(self.empty) > 0.)
        else {
            return div().into_any_element();
        };
        let opacity = settings.opacity(self.empty);
        // Haze is a mask applied at paint time. It shares the original image.
        let haze = settings.effect == Effect::GradientBlur;
        let effect = if haze { Effect::None } else { settings.effect };
        if self.loading
            || self
                .key
                .as_ref()
                .is_none_or(|key| key.effect != effect || key.path != settings.path)
        {
            self.prepare(
                Key {
                    path: settings.path.clone(),
                    effect,
                },
                window,
                cx,
            );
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
                d.child(self.mask(true, haze, opacity))
                    .child(img(image).size_full().object_fit(ObjectFit::Cover))
                    .child(self.mask(false, haze, opacity))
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
