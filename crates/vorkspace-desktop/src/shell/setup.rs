//! Setup covers Home until a new workspace is set up or skipped. Opening
//! anything else leaves it waiting there.
use super::*;
use crate::setup::{Arrival, PATIENCE, SetupEvent, SetupView};
use vorkspace_core::bot::COLOR_CHIEF;

impl Shell {
    pub(super) fn visible_setup(&self) -> Option<&Entity<SetupView>> {
        self.pages.setup.as_ref().filter(|_| self.showing_home())
    }

    /// Show an unfinished setup before the first frame, at the screen it was left.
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
        let (step, prefs) = (self.workspace.setup, self.workspace.preferences.clone());
        let view = cx.new_entity(|cx| SetupView::new(step, bot, prefs, cx));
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
                SetupEvent::Done { open_chat } => this.finish_setup(*open_chat, cx),
            },
        ));
        self.pages.setup = Some(view);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Bot and folder writes land first. Then one save removes the marker, next to the
    /// choices it vouches for, before Chief's chat is prepared from them.
    fn finish_setup(&mut self, open_chat: bool, cx: &mut Context<Self>) {
        let Some(origin) = self.pages.setup.as_ref().map(Entity::entity_id) else {
            return;
        };
        let roster = self.app_core.read(cx).bot_roster.clone();
        let writes = roster.update(cx, |roster, cx| roster.write_barrier(cx));
        cx.spawn(async move |this, cx| {
            if let Some(writes) = writes {
                let _ = writes.recv().await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                // Settings can open a fresh setup while the first one waits.
                let Some(setup) = this.pages.setup.take_if(|view| view.entity_id() == origin)
                else {
                    return;
                };
                this.pages.setup_events = None;
                // Home offers a skipped setup until it is finished.
                if open_chat {
                    this.workspace.setup_skipped = false;
                } else if this.workspace.setup.is_some() {
                    this.workspace.setup_skipped = true;
                }
                this.workspace.setup = None;
                this.save_layout(cx);
                // Something else may have been opened in the meantime.
                if this.showing_home() {
                    this.show_home(window, cx);
                    if open_chat {
                        this.arrive(&setup, cx);
                        this.ask_main_bot(window, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// Let the face close into the avatar above the chat, if that is how this
    /// Bot looks. Any other look starts with its chat in place.
    fn arrive(&mut self, setup: &Entity<SetupView>, cx: &Context<Self>) {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let chief = self
            .workspace
            .main_bot
            .as_deref()
            .and_then(|id| roster?.get(id))
            .is_some_and(|bot| bot.badge_shape() == "hex" && bot.color == COLOR_CHIEF);
        self.pages.arrival = setup.read(cx).eyes().filter(|_| chief).map(|eyes| {
            let patience = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PATIENCE).await;
                let _ = this.update(cx, |this, cx| {
                    if this.pages.arrival.as_ref().is_some_and(Arrival::waiting) {
                        this.cut_arrival(cx);
                    }
                });
            });
            Arrival::new(eyes, patience)
        });
    }

    /// The closing face, over a chat that is already in place and in use.
    pub(super) fn arrival_cover(
        &mut self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        use crate::bot_header::{FACE, TOP};
        let arrival = self.pages.arrival.as_ref()?;
        let bots = self.bots.as_ref().map(|bots| bots.read(cx));
        let loading = bots.is_some_and(|bots| bots.loading_chat());
        // Without a chat there is no avatar to close into.
        let goes_on = loading || bots.is_some_and(|bots| bots.chat().is_some());
        let seen = window.is_visible()
            && window.is_window_active()
            && !cx.reduce_motion()
            && self.bot_active()
            && self.pages.settings.is_none();
        // With messages, a small face sits beside the name. Nothing would match.
        let talked = bots
            .and_then(|bots| bots.chat())
            .is_some_and(|chat| chat.read(cx).summary.has_messages);
        if !seen || !goes_on || (talked && !loading) || arrival.done() {
            self.pages.arrival = None;
            return None;
        }
        if !loading {
            arrival.ready();
        }
        let pane = self.panes.bounds.clone();
        let avatar = move || {
            let pane = pane.get()?;
            let top = pane.top() + px(TOP + FACE / 2.);
            Some(vorkui::point(pane.center().x, top))
        };
        Some(arrival.paint(FACE, avatar).into_any_element())
    }

    /// Using the chat is a reason to stop showing off.
    pub(super) fn cut_arrival(&mut self, cx: &mut Context<Self>) {
        if self.pages.arrival.take().is_some() {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests;
