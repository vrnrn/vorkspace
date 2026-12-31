//! The transcript and the controls it is built from: input, menus, Markdown,
//! code, diagrams, visuals and the image viewer. Nothing here knows about the
//! Shell, conversations or Bots, so edits there leave this crate compiled.
pub mod activity;
pub mod assets;
pub mod avatar;
pub mod bot_header;
pub mod color_picker;
pub mod controls;
pub mod diagrams;
pub mod file_link;
pub mod image_lightbox;
pub mod image_source;
pub mod input;
pub mod markdown;
pub mod native_view;
pub mod panel_kit;
pub mod popover;
pub mod response_actions;
mod syntax;
pub mod task_link;
pub mod transcript;
mod visuals;
