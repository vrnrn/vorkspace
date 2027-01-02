//! Sending a response to another session or target.
use super::*;

impl Conversation {
    pub(super) fn last_prompt(&self, cx: &vorkui::App) -> Option<usize> {
        let rows = self.transcript.read(cx).source_rows();
        rows.iter().rposition(|row| row.first && row.role == "user")
    }

    pub(super) fn recall_prompt(
        &mut self,
        turn: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.loaded || self.history_unloaded || self.history_loading() || self.turn_in_flight()
        {
            return;
        }
        let input = self.input.read(cx);
        if self.attaching
            || input.is_composing()
            || !input.content.is_empty()
            || !self.attachments.is_empty()
        {
            self.composer_draft.refusal = Some("Clear the composer to reuse a prompt.");
            cx.notify();
            return;
        }
        if self.last_prompt(cx) != Some(turn) {
            return;
        }
        let rows = self.transcript.read(cx).source_rows();
        let mut end = turn + 1;
        let mut text = rows[turn].text.clone();
        while let Some(row) = rows.get(end).filter(|row| !row.first && row.role == "user") {
            text.push_str(&row.text);
            end += 1;
        }
        let files = rows
            .get(end)
            .map(vorkspace_core::transcript::attachments::paths)
            .transpose();
        match files {
            Ok(paths) => self.attachments = paths.unwrap_or_default(),
            Err(_) => {
                self.composer_draft.refusal = Some("Reattach the files to reuse this prompt.");
                cx.notify();
                return;
            }
        }
        self.response_menu = None;
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        self.persist_composer(cx);
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn install_transfer(&mut self, settings: Settings, cx: &mut Context<Self>) {
        // Only a newly created conversation accepts initial settings.
        if self.loaded || self.history_loading() || self.turn_in_flight() {
            return;
        }
        self.initial_model = None;
        self.settings = settings;
        self.loaded = !self.summary.has_messages;
        self.status = "Ready".into();
        self.refresh_catalog(cx);
        cx.notify();
    }
    pub(super) fn close_response_menu(&mut self, cx: &mut Context<Self>) {
        self.response_menu = None;
        self.response_request = None;
        self.transcript.update(cx, |view, cx| {
            view.target_action = None;
            cx.notify();
        });
        cx.notify();
    }
    pub(super) fn response_request(
        &mut self,
        request: &ResponseRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            ResponseRequest::QuoteSelection { text } => self.bot_quote(text, window, cx),
            ResponseRequest::RecallPrompt { turn } => self.recall_prompt(*turn, window, cx),
            ResponseRequest::Target { turn, anchor } => {
                let row = *turn;
                // Earlier turns can load while the menu is open, which renumbers
                // the rows on screen. Name the turn by its place in the history.
                let turn = row + self.transcript.read(cx).storage_origin().unwrap_or(0);
                if self.response_request.is_some_and(|(at, _)| at == turn) {
                    self.close_response_menu(cx);
                    return;
                }
                let token = Instant::now();
                let anchor = anchor.clone();
                self.menu = None;
                self.response_request = Some((turn, token));
                self.transcript.update(cx, |view, cx| {
                    view.target_action = Some(row);
                    cx.notify();
                });
                self.open_response_menu(turn, token, anchor, window, cx);
                cx.notify();
            }
        }
    }
    pub(super) fn finish_response_target(&mut self, turn: usize, id: &str, cx: &mut Context<Self>) {
        let Ok(target) = serde_json::from_str::<vorkspace_core::response::Target>(id) else {
            return;
        };
        let from = self.response_provider(turn, cx);
        let transcript = self.transcript.read(cx);
        let origin = transcript.storage_origin().unwrap_or(0);
        let Some(row) = turn
            .checked_sub(origin)
            .filter(|row| *row < transcript.source_rows().len())
        else {
            self.close_response_menu(cx);
            return;
        };
        let transfer = Transfer {
            target,
            from,
            session: self.summary.id,
            origin,
            history: transcript.source_snapshot(),
            end: transcript.response_end(row),
            cwd: self.summary.cwd.clone(),
            title: self.summary.title.clone(),
            access: self.settings.access,
        };
        self.close_response_menu(cx);
        cx.emit(transfer);
    }
}
