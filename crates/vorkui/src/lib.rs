//! A native, on-demand Mac interface for Vorkspace.
mod color;
mod executor;
mod geometry;
pub mod timing;
pub use anyhow::Result;
pub use color::*;
pub use executor::*;
pub use geometry::*;
pub use smol_str::SmolStr as SharedString;
mod style;
pub use style::*;
mod text;
pub use text::*;
mod fonts;
pub use fonts::*;
mod event;
pub use event::*;
mod app;
mod div;
mod element;
mod focus;
mod list;
mod overlay;
mod scroll;
mod state;
mod window;
pub use list::*;
mod access;
mod assets;
mod cache;
mod dialogs;
mod editing;
mod image_view;
mod interaction;
mod paint;
mod platform;
pub mod render;
#[cfg(feature = "test-support")]
pub use render::Scene;
pub use taffy::Position;

pub use access::*;
pub use app::*;
pub use assets::*;
use cache::{CachedView, Frame};
pub use dialogs::*;
pub use div::*;
pub use editing::*;
pub use element::*;
pub use focus::*;
pub use image_view::*;
use interaction::Drag;
pub use overlay::*;
pub use paint::*;
pub use scroll::*;
pub use state::*;
pub use window::*;
pub mod prelude {
    pub use crate::{
        AppContext, Element, EventEmitter, Fluent, Focusable, IntoElement, ParentElement, Render,
        RenderOnce, Styled,
    };
}

#[cfg(feature = "test-support")]
mod testing;
#[cfg(feature = "test-support")]
pub use testing::*;
