//! Setup covers Home until a new workspace is set up or skipped. Opening
//! anything else leaves it waiting there.
use super::*;
use crate::setup::{SetupEvent, SetupView};

impl Shell {
    pub(super) fn visible_setup(&self) -> Option<&Entity<SetupView>> {
        self.pages.setup.as_ref().filter(|_| self.showing_home())
    }

    /// Show an unfinished setup before the first frame, at the step it was left.
    pub(super) fn resume_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.setup.is_some() && self.pages.setup.is_none() {
            self.start_setup(window, cx);
        }
    }

    /// Go through setup again. Nothing is marked unfinished.
    pub(super) fn open_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pages.setup = None;
        self.show_home(window, cx);
        self.start_setup(window, cx);
    }

    fn start_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let bot = self
            .workspace
            .main_bot
            .as_deref()
            .and_then(|id| roster?.get(id).cloned());
        let folders = roster
            .map(|roster| roster.filesystem_roots().to_vec())
            .unwrap_or_default();
        let (step, prefs) = (self.workspace.setup, self.workspace.preferences.clone());
        let view = cx.new_entity(|cx| SetupView::new(step, bot, prefs, folders, cx));
        self.pages.setup_events = Some(cx.subscribe_in(
            &view,
            window,
            |this, view, event: &SetupEvent, window, cx| match event {
                SetupEvent::Step(step) => {
                    // Going through it again never marks the workspace unfinished.
                    if let Some(saved) = &mut this.workspace.setup {
                        *saved = *step;
                        this.save_layout(cx);
                    }
                    window.focus(&view.focus_handle(cx), cx);
                }
                SetupEvent::Changed { before, after } => {
                    this.edit_preferences(Some(window), cx, |prefs| {
                        prefs.apply_edits(before, after)
                    });
                }
                SetupEvent::AddFolders => this.choose_setup_folders(cx),
                SetupEvent::RemoveFolder(folder) => {
                    this.change_folders(vec![], Some(folder.clone()), cx)
                }
                SetupEvent::Done { open_chat } => this.finish_setup(*open_chat, cx),
            },
        ));
        self.pages.setup = Some(view);
        self.focus_active(window, cx);
        cx.notify();
    }

    fn choose_setup_folders(&self, cx: &mut Context<Self>) {
        let picker = crate::settings::prompt_for_folders(cx);
        cx.spawn(async move |this, cx| {
            let picked = picker.await;
            let _ = this.update(cx, |this, cx| match picked {
                Ok(paths) if paths.is_empty() => {}
                Ok(paths) => this.change_folders(paths, None, cx),
                Err(error) => this.show_setup_error(Some(error), cx),
            });
        })
        .detach();
    }

    pub(super) fn show_setup_error(&self, error: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = &self.pages.setup {
            view.update(cx, |view, cx| {
                view.error = error;
                cx.notify();
            });
        }
    }

    /// Folder writes land first. Then one save removes the marker, next to the
    /// choices it vouches for, before Chief's chat is prepared from them.
    fn finish_setup(&mut self, open_chat: bool, cx: &mut Context<Self>) {
        let roster = self.app_core.read(cx).bot_roster.clone();
        let writes = roster.update(cx, |roster, cx| roster.write_barrier(cx));
        cx.spawn(async move |this, cx| {
            if let Some(writes) = writes {
                let _ = writes.recv().await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if this.pages.setup.take().is_none() {
                    return;
                }
                this.pages.setup_events = None;
                this.workspace.setup = None;
                this.save_layout(cx);
                // Something else may have been opened in the meantime.
                if this.showing_home() {
                    this.show_home(window, cx);
                    if open_chat {
                        this.ask_main_bot(window, cx);
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
