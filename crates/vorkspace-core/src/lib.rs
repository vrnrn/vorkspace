//! UI-independent services for the native desktop app.
pub mod accounts;
pub mod agent;
pub mod analytics;
pub mod bot;
pub(crate) mod bot_model;
pub mod catalog;
pub mod context;
mod database;
pub mod files;
pub mod harness_updates;
mod json_line;
pub(crate) mod kind;
pub mod limit;
pub(crate) mod model_cache;
mod private_file;
pub mod process;
pub mod project_appearance;
pub mod provider;
pub mod resources;
pub mod response;
pub mod schedule;
pub mod session;
pub mod session_filters;
pub mod session_groups;
pub(crate) mod shell_env;
pub use shell_env::{account_first_name, home as user_home};
pub mod store;
pub mod time;
pub mod tool;
pub mod transcript;
pub mod visual;
pub mod visual_bridge;
pub mod work;

pub mod composer;

pub mod search;

pub mod cli;

pub mod release_notes;
