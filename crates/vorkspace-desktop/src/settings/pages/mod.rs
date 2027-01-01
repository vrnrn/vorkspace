//! One file per Settings page.
mod appearance;
mod chat;
mod general;
mod keybindings;
mod profile;
mod providers;
mod workspace;
pub(crate) use workspace::prompt_for_folders;

use super::{Section, SettingsView};
use vorkui::{AnyElement, Context, Window};

impl SettingsView {
    pub(super) fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.section {
            Section::General => self.general_page(cx),
            Section::Profile => self.profile_page(),
            Section::Filesystem => self.filesystem_page(cx),
            Section::Execution => self.execution_page(cx),
            Section::Appearance => self.appearance_page(cx),
            Section::Keybindings => self.keybindings_page(window, cx),
            Section::Chat => self.chat_page(cx),
            Section::Providers => self.providers_page(cx),
        }
    }
}
