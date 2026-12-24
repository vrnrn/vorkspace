use super::*;
use vorkspace_core::bot::files;

// Settings reads topic bodies only on demand. Keep this separate from AgentFiles,
// whose root memory and topic catalog are also used to build the model prompt.
pub(super) fn load_memory_topics(
    root: &std::path::Path,
    snapshot: &AgentFiles,
) -> Result<Vec<memory_ui::MemoryTopic>, String> {
    let entries = std::fs::read_dir(std::path::Path::new(&snapshot.dir).join("memory"))
        .map_err(|e| format!("Could not list memory topics: {e}"))?;
    let mut topics = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("Could not list memory topics: {e}"))?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if !file_type.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(name) = name.strip_suffix(".md") else {
            continue;
        };
        if name == "archive" || name.starts_with('.') {
            continue;
        }
        // The catalog already contains stems. Do not let read/edit's friendly
        // name normalization alias an unusual filename to a different topic.
        let result = bot::memory::topic(name).and_then(|normalized| {
            if normalized != name {
                return Err("This topic filename cannot be edited safely".into());
            }
            bot::memory::read(root, &snapshot.id, Some(name))
        });
        let (text, error) = match result {
            Ok(file) => (file.text, None),
            Err(error) => (None, Some(error)),
        };
        topics.push(memory_ui::MemoryTopic {
            name: name.into(),
            text,
            error,
        });
    }
    topics.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(topics)
}

impl Bots {
    pub(crate) fn reset_defaults(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> vorkui::Task<Result<(), String>> {
        let root = self.root.clone();
        let id = id.to_owned();
        let target = id.clone();
        let work = cx.background_executor().spawn(async move {
            let current = files::load(&root, &target)?;
            files::save(
                &root,
                &target,
                "SOUL.md",
                bot::DEFAULT_SOUL,
                Some(&current.soul_hash),
            )?;
            files::load(&root, &target)
        });
        cx.spawn(async move |this, cx| {
            let files = work.await?;
            this.update(cx, |this, cx| {
                let bot = this.roster.get_mut(&id).ok_or("Bot no longer exists")?;
                bot.name.clear();
                let key = format!("{id}:SOUL.md");
                this.fields.remove(&format!("file:{key}"));
                this.file_versions.remove(&key);
                if this.active.as_deref() == Some(&id) {
                    this.files = Some(files);
                }
                this.configure_chat(&id, cx);
                this.save(cx);
                Ok(())
            })
            .map_err(|e| e.to_string())?
        })
    }
    fn file_editor(
        &mut self,
        path: &str,
        text: String,
        hash: String,
        cx: &mut Context<Self>,
    ) -> Entity<Input> {
        let key = format!("{}:{path}", self.settings_identity().unwrap_or_default());
        let field_key = format!("file:{key}");
        if let Some((old, old_hash)) = self.file_versions.get(&key)
            && old_hash != &hash
            && !self.saving_files.contains(&key)
            && let Some(field) = self
                .fields
                .get(&field_key)
                .filter(|f| f.read(cx).content.as_str() == old)
        {
            field.update(cx, |f, cx| f.set_text(text.clone(), cx));
            self.file_versions
                .insert(key.clone(), (text.clone(), hash.clone()));
        }
        self.file_versions
            .entry(key)
            .or_insert((text.clone(), hash));
        self.field(&field_key, "Markdown", text, true, cx)
    }
    pub(super) fn soul_page(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let soul = self
            .creation
            .as_ref()
            .map(|draft| (draft.soul.clone(), files::content_hash(&draft.soul)))
            .or_else(|| {
                self.files.as_ref().map(|files| {
                    (
                        files.soul.clone().unwrap_or_default(),
                        files.soul_hash.clone(),
                    )
                })
            });
        let body = if let Some((text, hash)) = soul {
            let editor = self.file_editor("SOUL.md", text, hash, cx);
            editor.update(cx, |v, cx| {
                v.set_placeholder("Who it is, and what it should always keep in mind", cx)
            });
            let focus = editor.focus_handle(cx);
            div()
                .id("bot-soul-editor")
                .debug_selector(|| "bot-soul-editor".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px_3()
                .py_3()
                .font_family(vorkspace_ui::fonts::MONO)
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(content(0.85))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| w.focus(&focus, cx))
                .child(editor)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .p_6()
                .text_center()
                .text_size(px(12.))
                .text_color(content(0.45))
                .child("Loading…")
                .into_any_element()
        };
        div()
            .id("bot-soul-page")
            .debug_selector(|| "bot-soul-page".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(Self::settings_page_header("Soul"))
            .child(body)
            .into_any_element()
    }
    pub(super) fn settings_page_header(title: &'static str) -> vorkui::Div {
        div()
            .h(px(40.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .pl_4()
            .pr(px(44.))
            .border_b_1()
            .border_color(content(0.04))
            .text_size(px(13.))
            .font_weight(vorkui::FontWeight::MEDIUM)
            .child(div().flex_1().min_w_0().child(title))
    }
    pub(super) fn bind_settings_blurs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = self
            .fields
            .iter()
            .filter(|(key, _)| key.starts_with("file:"))
            .map(|(_, field)| field.clone())
            .collect::<Vec<_>>();
        for field in fields {
            if self.field_blurs.insert(field.entity_id()) {
                self.observations.push(cx.on_blur(
                    &field.focus_handle(cx),
                    window,
                    |this, _, cx| this.save_open_file(cx),
                ));
            }
        }
    }
    pub(super) fn save_open_file(&mut self, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.creation {
            if let Some(field) = self.fields.get(&format!("file:{}:SOUL.md", draft.bot.id)) {
                draft.soul = field.read(cx).content.to_string();
            }
            return;
        }
        let Some(id) = self.active.clone() else {
            return;
        };
        let prefix = format!("{id}:");
        for (key, (old, hash)) in &self.file_versions {
            let Some(path) = key.strip_prefix(&prefix) else {
                continue;
            };
            let Some(field) = self.fields.get(&format!("file:{key}")) else {
                continue;
            };
            let text = &field.read(cx).content;
            if text.as_str() == old || hash.is_empty() || !self.saving_files.insert(key.clone()) {
                continue;
            }
            let root = self.root.clone();
            let id = id.clone();
            let target = id.clone();
            let (key, path, text, hash) =
                (key.clone(), path.to_owned(), text.to_string(), hash.clone());
            let work = cx.background_executor().spawn(async move {
                let result = files::save(&root, &target, &path, &text, Some(&hash));
                (text, result)
            });
            cx.spawn(async move |this, cx| {
                let (text, result) = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.saving_files.remove(&key);
                    match result {
                        Ok(hash) => {
                            this.file_versions.insert(key, (text, hash));
                            this.reload_files(&id, cx);
                            this.recheck_habits(cx);
                        }
                        Err(e) => {
                            this.error = Some(format!(
                                "Could not save: {e}. Your edits are still in the editor."
                            ))
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn file_work(
        &mut self,
        id: String,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.file_work_after(id, work, |_, _, _| {}, cx);
    }

    pub(super) fn file_work_after(
        &mut self,
        id: String,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        saved: impl FnOnce(&mut Self, &str, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let write = self
            .shared_roster
            .update(cx, |shared, cx| shared.write_file(cx, work));
        cx.spawn(async move |this, cx| {
            let result = write
                .recv()
                .await
                .unwrap_or_else(|_| Err("Bot file save was interrupted".into()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        saved(this, &id, cx);
                        this.reload_files(&id, cx);
                        this.recheck_habits(cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                this.changed(cx);
            });
        })
        .detach();
    }
    pub(super) fn reset_conversation(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let identity = |bot: &Bot| bot.session_id;
        let Some(expected) = self.roster.get(id).map(identity) else {
            return;
        };
        let prompt = window.prompt(
            vorkui::PromptLevel::Warning,
            "Reset conversation?",
            Some("The chat will be cleared. Its soul, memory and habits stay."),
            &["Cancel", "Reset"],
            cx,
        );
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            if prompt.await.ok() != Some(1) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let committed = this.shared_roster.read(cx).committed();
                if this.loading_chats.contains(&id)
                    || this.roster.get(&id).map(identity) != Some(expected)
                    || committed.and_then(|roster| roster.get(&id)).map(identity) != Some(expected)
                {
                    this.error = Some(
                        "The conversation changed while the reset was open. Try again.".into(),
                    );
                    this.changed(cx);
                    return;
                }
                this.stop_chat(&id, cx);
                let bot = this.roster.get_mut(&id).expect("validated reset target");
                bot.session_id = None;
                bot.seen_rows = 0;
                this.save(cx);
                this.ensure_chat(&id, cx);
            });
        })
        .detach();
    }
    pub(super) fn stop_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        self.report_reloads.remove(id);
        self.failed_reports.remove(id);
        if let Some(view) = self.chats.remove(id) {
            let session = view.read(cx).summary.id;
            self.conversation_views.borrow_mut().remove(&session);
            view.update(cx, |view, cx| view.bot_stop(cx));
            cx.emit(super::NotificationChanged(session));
        }
    }

    pub(super) fn stop_deleted_bot(&mut self, id: &str, cx: &mut Context<Self>) {
        crate::conversation::turn_driver::stop_rejoining_bot(id, cx);
        self.stop_chat(id, cx);
        self.scheduler.started_cards.remove(id);
        self.open_islands.remove(id);
        self.expanded_islands.remove(id);
        for run in self
            .scheduler
            .running
            .values_mut()
            .filter(|run| run.bot == id)
        {
            run.failure.get_or_insert_with(|| "Bot was deleted".into());
            run.view.update(cx, |view, cx| view.bot_stop(cx));
        }
    }

    pub(super) fn delete_bot(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = window.prompt(
            vorkui::PromptLevel::Warning,
            "Delete bot?",
            Some("Its scheduled habits stop. Its sessions stay saved."),
            &["Cancel", "Delete"],
            cx,
        );
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            if prompt.await.ok() != Some(1) {
                return;
            }
            let Ok(saved) = this.update(cx, |this, cx| {
                this.shared_roster
                    .update(cx, |shared, cx| shared.delete_bot(id, cx))
            }) else {
                return;
            };
            let result = saved
                .recv()
                .await
                .unwrap_or_else(|_| Err("Bot deletion was interrupted".into()));
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(format!("Could not delete the Bot: {error}"));
                    this.changed(cx);
                });
            }
        })
        .detach();
    }
}
