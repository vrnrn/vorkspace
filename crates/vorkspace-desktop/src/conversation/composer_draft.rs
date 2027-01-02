//! One optional autosave. Sending and editing never wait for SQLite.
use super::*;
use serde_json::{Value, json};
use std::sync::Mutex;

struct Snapshot {
    id: String,
    text: vorkui::SharedString,
    selection: std::ops::Range<usize>,
    files: Vec<std::path::PathBuf>,
    cwd: String,
}

/// A message shown as sent while its CLI starts. It returns to the composer
/// if the CLI never accepts it.
struct Offered {
    draft: Arc<Snapshot>,
    row: usize,
}

pub(super) struct State {
    pub(super) writer: Arc<Writer>,
    timer: Option<vorkui::Task<()>>,
    current: Option<Arc<Snapshot>>,
    generation: u64,
    loading: Option<vorkui::Task<()>>,
    restoring: bool,
    submission: Option<(String, u64)>,
    offered: Option<Offered>,
    pub(super) refusal: Option<&'static str>,
    /// Why the last send was refused, shown only when asked for.
    pub(super) reason: Option<String>,
    pub(super) tried_send: bool,
}

pub(super) const KEPT: &str = "Draft kept";

pub(super) struct Writer {
    store: Database,
    session: i64,
    pending: Mutex<Option<Arc<Snapshot>>>,
}

impl State {
    pub(super) fn new(store: Database, session: i64) -> Self {
        Self {
            writer: Arc::new(Writer {
                store,
                session,
                pending: Mutex::default(),
            }),
            timer: None,
            current: None,
            generation: 0,
            loading: None,
            restoring: false,
            submission: None,
            offered: None,
            refusal: None,
            reason: None,
            tried_send: false,
        }
    }
    pub(super) fn flush(&self) -> Result<(), String> {
        flush(&self.writer)
    }
    fn stage(&self, snapshot: Arc<Snapshot>) {
        *self
            .writer
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
    }
    pub(super) fn generation(&self) -> u64 {
        self.generation
    }
    pub(super) fn submitting(&self) -> bool {
        self.submission.is_some()
    }
    /// The sent message has left the composer, so its text is a newer draft.
    pub(super) fn offered(&self) -> bool {
        self.offered.is_some()
    }
    pub(super) fn pending_origin(&self) -> Option<&String> {
        self.submission.as_ref().map(|(id, _)| id)
    }
    pub(super) fn ready_for_replacement(&self) -> bool {
        self.loading.is_none() && !self.submitting()
    }
}

impl Writer {
    pub(super) fn pending(&self) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }
}

pub(super) fn flush(writer: &Writer) -> Result<(), String> {
    if !writer.pending() {
        return Ok(());
    }
    // Serialize writers first, then pick up the newest snapshot. The input never
    // holds this lock over a SQLite operation or JSON encoding.
    let store = locked(&writer.store)?;
    let Some(snapshot) = writer
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    else {
        return Ok(());
    };
    let files: Vec<_> = snapshot
        .files
        .iter()
        .map(|path| json!({"path": path}))
        .collect();
    let payload = json!({"cwd": snapshot.cwd, "text":snapshot.text,
        "selectionStart":snapshot.selection.start,"selectionEnd":snapshot.selection.end,
        "attachments":files});
    store.save_composer_draft(writer.session, &snapshot.id, &payload)?;
    let mut pending = writer.pending.lock().unwrap_or_else(|e| e.into_inner());
    if pending
        .as_ref()
        .is_some_and(|latest| Arc::ptr_eq(latest, &snapshot))
    {
        *pending = None;
    }
    Ok(())
}

impl Conversation {
    pub(super) fn is_current_draft(&self, id: &str, cx: &vorkui::App) -> bool {
        self.composer_draft.current.as_ref().is_some_and(|draft| {
            draft.id == id
                && draft.text == self.input.read(cx).content
                && draft.files == self.attachments
        })
    }

    /// The original message ID stays blocked against replay, even after
    /// review. Only an explicit Keep draft can make a new, editable copy.
    pub(super) fn keep_draft_copy(&mut self, cx: &mut Context<Self>) {
        self.composer_draft.current = None;
        self.persist_composer(cx);
    }

    pub(super) fn prepare_composer_submission(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if self.composer_draft.submitting() {
            return None;
        }
        self.persist_composer(cx);
        let id = self.composer_draft.current.as_ref()?.id.clone();
        self.composer_draft.submission = Some((id.clone(), self.settings.revision));
        Some(id)
    }

    /// Show a launched message as sent and clear the composer. The saved draft
    /// stays as it is until the CLI accepts the message.
    pub(super) fn offer_composer_submission(&mut self, prompt: &str, cx: &mut Context<Self>) {
        let Some(draft) = self.composer_draft.current.take() else {
            return;
        };
        let mut sent = vorkspace_core::transcript::Transcript::default();
        sent.begin("user");
        sent.append(prompt);
        // Sizes are read with the provider's own copy, away from this thread.
        if !draft.files.is_empty() {
            sent.rows.push(vorkspace_core::transcript::Row {
                role: vorkspace_core::transcript::attachments::ROLE.into(),
                text: vorkspace_core::transcript::attachments::from_paths(&draft.files).to_string(),
                first: true,
                sent_at: None,
            });
        }
        let row = self.transcript.update(cx, |view, cx| {
            let row = view.source_rows().len();
            view.patch(row, sent.rows, cx);
            row
        });
        self.composer_draft.offered = Some(Offered { draft, row });
        // A draft still being read from storage is older than this message.
        self.composer_draft.loading = None;
        self.composer_draft.generation = self.composer_draft.generation.wrapping_add(1);
        self.attachments.clear();
        self.input
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        self.update_draft_hint(cx);
        cx.notify();
    }

    /// Bring an unaccepted message back, ahead of anything typed since.
    pub(super) fn return_offered(&mut self, cx: &mut Context<Self>) {
        let Some(Offered { draft, row }) = self.composer_draft.offered.take() else {
            return;
        };
        self.transcript
            .update(cx, |view, cx| view.withdraw_from(row, cx));
        let typed = self.input.read(cx).content.clone();
        let untouched = typed.is_empty() && self.attachments.is_empty();
        let text = match (draft.text.is_empty(), typed.is_empty()) {
            (_, true) => draft.text.to_string(),
            (true, false) => typed.to_string(),
            (false, false) => format!("{}\n\n{typed}", draft.text),
        };
        let typed_files = std::mem::replace(&mut self.attachments, draft.files.clone());
        for file in typed_files {
            if !self.attachments.contains(&file) {
                self.attachments.push(file);
            }
        }
        self.composer_draft.restoring = true;
        self.input.update(cx, |input, cx| {
            input.set_text(text, cx);
            if untouched {
                input.select_utf16(draft.selection.clone(), cx);
            }
        });
        self.composer_draft.restoring = false;
        // An untouched message keeps its ID, which its receipt refers to.
        let draft = if untouched {
            draft
        } else {
            self.snapshot(vorkspace_core::session::new_id(), cx)
        };
        self.composer_draft.current = Some(draft.clone());
        self.save_draft(draft, cx);
        self.update_draft_hint(cx);
        cx.notify();
    }

    pub(super) fn accept_composer_submission(&mut self, id: &str, cx: &mut Context<Self>) {
        // A reattached turn can acknowledge work offered by the previous
        // window. Discard a draft read that predates the runner's claim.
        if self.composer_draft.loading.is_some() {
            self.load_composer(cx);
        }
        let same_settings = self
            .composer_draft
            .submission
            .as_ref()
            .is_some_and(|(origin, revision)| origin == id && *revision == self.settings.revision);
        if self
            .composer_draft
            .pending_origin()
            .is_some_and(|origin| origin == id)
        {
            self.composer_draft.submission = None;
            if self.composer_draft.offered.take().is_some() {
                if same_settings && self.settings.plan {
                    self.clear_submitted_mode(cx);
                }
                if self.composer_draft.current.is_none() {
                    // Nothing typed since. Remove the accepted message's draft.
                    let empty = self.snapshot(vorkspace_core::session::new_id(), cx);
                    self.save_draft(empty, cx);
                }
                cx.notify();
            }
        }
        // The observer may not yet have run for an edit in this UI turn.
        self.persist_composer(cx);
        self.clear_offered_draft(id, same_settings, cx);
    }

    fn clear_offered_draft(&mut self, id: &str, same_settings: bool, cx: &mut Context<Self>) {
        if self
            .composer_draft
            .current
            .as_ref()
            .is_some_and(|s| s.id == id)
            && !self.input.read(cx).is_composing()
        {
            self.attachments.clear();
            self.input
                .update(cx, |input, cx| input.set_text(String::new(), cx));
            self.persist_composer(cx);
            if same_settings && self.settings.plan {
                self.clear_submitted_mode(cx);
            }
        }
        cx.notify();
    }

    pub(super) fn finish_composer_submission(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .composer_draft
            .pending_origin()
            .is_some_and(|o| o == id)
        {
            self.composer_draft.submission = None;
            self.return_offered(cx);
            self.persist_composer(cx);
            cx.notify();
        }
    }

    fn install_composer_payload(&mut self, payload: &Value, cx: &mut Context<Self>) {
        self.composer_draft.restoring = true;
        self.attachments = payload["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file["path"].as_str().map(std::path::PathBuf::from))
            .collect();
        self.input.update(cx, |input, cx| {
            input.set_text(payload["text"].as_str().unwrap_or_default().into(), cx);
            let start = payload["selectionStart"].as_u64().unwrap_or(0) as usize;
            let end = payload["selectionEnd"].as_u64().unwrap_or(start as u64) as usize;
            input.select_utf16(start..end, cx);
        });
        self.composer_draft.restoring = false;
        self.update_draft_hint(cx);
    }

    // A previous window's send can be refused after the opening read skipped
    // it. SQLite exposes only unsent drafts. Never replace an edit or selection.
    pub(super) fn load_composer(&mut self, cx: &mut Context<Self>) {
        if self.composer_draft.generation != 0 || self.composer_draft.current.is_some() {
            return;
        }
        let writer = self.composer_draft.writer.clone();
        let work = cx.background_executor().spawn(async move {
            locked(&writer.store)
                .ok()?
                .composer_draft(writer.session)
                .ok()
                .flatten()
        });
        self.composer_draft.loading = Some(cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update(cx, |this, cx| {
                this.composer_draft.loading = None;
                if let Some(saved) = saved
                    && this.composer_draft.generation == 0
                    && this.composer_draft.current.is_none()
                    && this.input.read(cx).content.is_empty()
                    && !this.input.read(cx).is_composing()
                    && this.attachments.is_empty()
                    && !this.attaching
                {
                    this.install_composer_payload(&saved.payload, cx);
                    this.composer_draft.current = Some(this.snapshot(saved.id, cx));
                }
                cx.notify();
            });
        }));
    }

    fn snapshot(&self, id: String, cx: &vorkui::App) -> Arc<Snapshot> {
        let input = self.input.read(cx);
        Arc::new(Snapshot {
            id,
            text: input.content.clone(),
            selection: input.selection_utf16(),
            files: self.attachments.clone(),
            cwd: self.summary.cwd.clone(),
        })
    }

    fn update_draft_hint(&mut self, cx: &mut Context<Self>) {
        let present = !self.attachments.is_empty() || !self.input.read(cx).content.is_empty();
        if self.draft_hint != present {
            self.draft_hint = present;
            cx.emit(SessionChanged::Draft);
        }
    }

    pub(super) fn capture_composer(&mut self, cx: &mut Context<Self>) -> bool {
        if self.composer_draft.restoring {
            return false;
        }
        let input = self.input.read(cx);
        let current = self.composer_draft.current.as_deref();
        if current.is_none() && input.content.is_empty() && self.attachments.is_empty() {
            return false;
        }
        let unchanged = current.filter(|s| s.text == input.content && s.files == self.attachments);
        if unchanged.is_some_and(|s| s.selection == input.selection_utf16()) {
            return false;
        }
        let replacing_offer = unchanged.is_none()
            && current.is_some_and(|s| {
                self.composer_draft
                    .submission
                    .as_ref()
                    .is_some_and(|(id, revision)| {
                        *id == s.id && *revision == self.settings.revision
                    })
            });
        let id = unchanged
            .map(|s| s.id.clone())
            .unwrap_or_else(vorkspace_core::session::new_id);
        let snapshot = self.snapshot(id, cx);
        let clear_plan = replacing_offer
            && self.settings.plan
            && vorkspace_core::composer::consume_command(&input.content, "plan").is_none();
        let edited = unchanged.is_none();
        let state = &mut self.composer_draft;
        state.loading = None;
        if edited {
            self.turn.details_scroll = None;
            state.generation = state.generation.wrapping_add(1);
            state.refusal = None;
            state.reason = None;
            state.tried_send = false;
        }
        state.current = Some(snapshot.clone());
        state.stage(snapshot);
        self.update_draft_hint(cx);
        if clear_plan {
            self.clear_submitted_mode(cx);
        }
        true
    }

    pub(crate) fn append_file_comment(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let input = self.input.read(cx);
        if input.is_composing() {
            return Err("Finish typing in the destination chat, then try again.".into());
        }
        if !self.composer_draft.ready_for_replacement() {
            return Err(
                "Open the destination chat and wait for its draft to load, then try again.".into(),
            );
        }
        let draft = input.content.as_str();
        let separator = if draft.is_empty() || draft.ends_with("\n\n") {
            ""
        } else if draft.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let text = format!("{draft}{separator}{}\n\n", text.trim());
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        Ok(())
    }

    pub(super) fn persist_composer(&mut self, cx: &mut Context<Self>) {
        if self.capture_composer(cx) {
            self.autosave(cx);
        }
    }

    fn save_draft(&mut self, snapshot: Arc<Snapshot>, cx: &mut Context<Self>) {
        self.composer_draft.stage(snapshot);
        self.autosave(cx);
    }

    fn autosave(&mut self, cx: &mut Context<Self>) {
        let writer = self.composer_draft.writer.clone();
        let delay = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(150));
        self.composer_draft.timer = Some(cx.background_executor().spawn(async move {
            delay.await;
            let _ = flush(&writer);
        }));
    }
}

#[cfg(test)]
mod tests;
