use super::*;

impl Bots {
    pub(crate) fn search_conversations(&self) -> Vec<Entity<Conversation>> {
        self.chats
            .values()
            .chain(self.scheduler.running.values().map(|run| &run.view))
            .cloned()
            .collect()
    }
    pub(crate) fn open_search_session(
        &mut self,
        session: i64,
        jump: Option<(usize, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(bot) = self.roster.of_session(session) else {
            return false;
        };
        let id = bot.id.clone();
        self.open(&id, window, cx);
        self.pending_jump = jump.map(|(row, query)| (session, row, query));
        if let Some(view) = self.chats.get(&id).cloned() {
            self.reveal_pending_jump(&view, cx);
        }
        true
    }

    /// Opening a cold Bot is asynchronous. Keep its row with the original
    /// conversation until it attaches. Never open a second history view.
    pub(super) fn reveal_pending_jump(
        &mut self,
        view: &Entity<Conversation>,
        cx: &mut Context<Self>,
    ) {
        if let Some((session, _, _)) = &self.pending_jump
            && view.read(cx).summary.id == *session
            && self.current().and_then(|bot| bot.session_id) == Some(*session)
            && let Some((_, row, query)) = self.pending_jump.take()
        {
            view.update(cx, |chat, cx| chat.reveal_search(row, query, cx));
        }
    }
}
