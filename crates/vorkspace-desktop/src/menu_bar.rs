//! Rebuild the menu bar when its preferences change.
use vorkspace_ui::preferences::Preferences;
use vorkui::{App, Global, Menu};

struct Builder(fn(&Preferences) -> Vec<Menu>);
impl Global for Builder {}

pub(crate) fn install(build: fn(&Preferences) -> Vec<Menu>, cx: &mut App) {
    cx.set_global(Builder(build));
}

pub(crate) fn refresh(preferences: &Preferences, cx: &mut App) {
    if let Some(build) = cx.try_global::<Builder>().map(|builder| builder.0) {
        cx.set_menus(build(preferences));
    }
}
