use super::*;
use vorkspace_core::session::display_title;

impl Conversation {
    pub(crate) fn display_title(&self) -> String {
        display_title(&self.summary.title, &self.summary.provider).replace('\n', " ")
    }

    pub(crate) fn rename(&mut self, title: String, cx: &mut Context<Self>) {
        self.summary.title = title;
        cx.emit(SessionChanged::Catalog);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_first_prompt_cannot_replace_a_manual_name() {
        let store = vorkspace_core::store::Store::test(Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/tmp").unwrap();
        assert_eq!(
            session
                .first_prompt_title("  Colons:\n 東京   café ")
                .as_deref(),
            Some("Colons: 東京 café")
        );
        let title = session.first_prompt_title("Initial prompt").unwrap();
        store.title(session.id, "Mine").unwrap();
        assert!(
            !store
                .replace_title(session.id, &session.title, &title)
                .unwrap()
        );
        assert_eq!(store.session(session.id).unwrap().unwrap().title, "Mine");
    }
}
