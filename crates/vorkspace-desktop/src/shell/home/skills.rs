//! One deliberate project-skill draft survives ordinary Home navigation.
use super::*;
use vorkspace_core::{
    project_skills::{self, Draft, SavedSkill},
    store::BotWorkRecord,
};

#[derive(Default)]
pub(super) struct Skills {
    store: Option<Database>,
    source: Option<BotWorkRecord>,
    preview: Option<Preview>,
    error: Option<String>,
    busy: bool,
    generation: u64,
    detached: bool,
}

impl Skills {
    fn belongs_to(&self, store: &Database) -> bool {
        self.store
            .as_ref()
            .is_some_and(|owner| std::sync::Arc::ptr_eq(owner, store))
    }
}

struct Preview {
    project: String,
    provider: Kind,
    name: Entity<input::Input>,
    description: Entity<input::Input>,
    body: Entity<input::Input>,
    saved: Option<SavedSkill>,
    excerpt_note: Option<String>,
    undo_note: Option<String>,
    _observations: Vec<Subscription>,
}

fn same(a: &BotWorkRecord, b: &BotWorkRecord) -> bool {
    a.id == b.id && a.origin == b.origin && a.session == b.session
}

impl Preview {
    fn draft(&self, cx: &App) -> Draft {
        Draft {
            project: self.project.clone(),
            provider: self.provider,
            name: self.name.read(cx).content.trim().into(),
            description: self.description.read(cx).content.to_string(),
            body: self.body.read(cx).content.to_string(),
        }
    }
}

fn field(label: &'static str, input: Entity<input::Input>) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(quiet(label))
        .child(
            div()
                .w_full()
                .min_w_0()
                .px_2()
                .py_2()
                .rounded(px(radius::CONTROL))
                .bg(content(0.04))
                .child(input),
        )
}

impl Shell {
    pub(super) fn skill_button(
        &self,
        record: &BotWorkRecord,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !project_skills::eligible(record) {
            return None;
        }
        let state = &self.pages.home.skills;
        let occupied = state.belongs_to(&self.store) && state.source.is_some();
        if occupied
            && state
                .source
                .as_ref()
                .is_some_and(|source| same(source, record))
        {
            return None;
        }
        let source = record.clone();
        let label = if occupied {
            "Close the current skill preview first"
        } else {
            "Save as skill"
        };
        Some(
            secondary_button(
                SharedString::from(format!("home-skill-{}", record.id)),
                label,
                false,
                occupied,
            )
            .debug_selector({
                let id = record.id.clone();
                move || format!("home-skill-{id}")
            })
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if !occupied {
                    this.open_skill_preview(source.clone(), window, cx);
                }
            })),
        )
    }

    pub(super) fn skill_preview(
        &self,
        record: &BotWorkRecord,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if self.pages.home.skills.detached {
            return None;
        }
        self.render_skill_preview(record, cx)
    }

    /// Home keeps this recovery surface outside paged work. A removed source
    /// can never strand a draft or prevent the person starting another one.
    pub(super) fn skill_draft_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        let state = &self.pages.home.skills;
        if !state.belongs_to(&self.store) {
            return None;
        }
        let source = state.source.as_ref()?;
        let busy = state.busy;
        let detached = state.detached;
        if !detached
            && self
                .pages
                .home
                .work
                .previewed_record()
                .is_some_and(|row| same(source, row))
        {
            return None;
        }
        let discard = if state
            .preview
            .as_ref()
            .is_some_and(|preview| preview.saved.is_some())
        {
            "Close preview"
        } else {
            "Discard draft"
        };
        Some(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .id("home-skill-draft-notice")
                .debug_selector(|| "home-skill-draft-notice".into())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            quiet(format!("Skill preview · {}", source.title))
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(
                            secondary_button(
                                "home-skill-resume",
                                if detached {
                                    "Collapse preview"
                                } else {
                                    "Continue preview"
                                },
                                false,
                                busy,
                            )
                            .debug_selector(|| "home-skill-resume".into())
                            .child(if detached {
                                "Collapse preview"
                            } else {
                                "Continue preview"
                            })
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    if !busy {
                                        let skills = &mut this.pages.home.skills;
                                        skills.detached = !detached;
                                        if skills.detached
                                            && let Some(draft) = &skills.preview
                                            && draft.saved.is_none()
                                        {
                                            window.focus(&draft.name.focus_handle(cx), cx);
                                        }
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                        .when(!detached, |d| {
                            d.child(
                                secondary_button("home-skill-discard", discard, false, busy)
                                    .debug_selector(|| "home-skill-discard".into())
                                    .child(discard)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !busy {
                                            this.close_skill_preview(cx);
                                        }
                                    })),
                            )
                        }),
                )
                .when(detached, |d| {
                    d.children(self.render_skill_preview(source, cx))
                }),
        )
    }

    fn render_skill_preview(&self, record: &BotWorkRecord, cx: &mut Context<Self>) -> Option<Div> {
        let state = &self.pages.home.skills;
        if !state.belongs_to(&self.store) {
            return None;
        }
        if !state
            .source
            .as_ref()
            .is_some_and(|source| same(source, record))
        {
            return None;
        }
        let busy = state.busy;
        let close = if state
            .preview
            .as_ref()
            .is_some_and(|preview| preview.saved.is_some())
        {
            "Close"
        } else {
            "Discard preview"
        };
        let mut view = div()
            .id("home-skill-preview")
            .debug_selector(|| "home-skill-preview".into())
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded(px(radius::CONTAINER))
            .border_1()
            .border_color(content(0.16))
            .bg(content(0.025))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Folder skill"),
                    )
                    .child(
                        secondary_button("home-skill-close", close, false, busy)
                            .debug_selector(|| "home-skill-discard".into())
                            .child(close)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !busy {
                                    this.close_skill_preview(cx);
                                }
                            })),
                    ),
            );
        if let Some(preview) = &state.preview {
            if let Some(saved) = &preview.saved {
                view = view
                    .child(quiet(format!(
                        "Saved for {} in this folder",
                        saved.draft.provider.label()
                    )))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.))
                            .child(saved.path.to_string_lossy().into_owned()),
                    )
                    .when_some(saved.durability_warning.clone(), |d, warning| {
                        d.child(quiet(warning).text_color(warning_color()))
                    })
                    .child(
                        secondary_button("home-skill-undo", "Undo save", true, busy)
                            .debug_selector(|| "home-skill-undo".into())
                            .child(if busy { "Undoing…" } else { "Undo save" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !busy {
                                    this.undo_skill(cx);
                                }
                            })),
                    );
            } else {
                view = self.skill_editor(view, preview, busy, cx);
            }
        } else if busy {
            view = view.child(quiet("Checking the saved session and folder access…"));
        }
        Some(view.when_some(state.error.clone(), |d, error| {
            d.child(quiet(error).text_color(vorkspace_ui::theme::danger()))
        }))
    }

    fn skill_editor(
        &self,
        view: Div,
        preview: &Preview,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let draft = preview.draft(cx);
        let rendered = project_skills::render(&draft, &[]);
        let ready = !busy && rendered.is_ok();
        let destination = project_skills::destination(&draft)
            .map(|path| {
                path.strip_prefix(&draft.project)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|_| {
                let directory = if draft.provider == Kind::Claude {
                    ".claude"
                } else {
                    ".agents"
                };
                format!("{directory}/skills/<name>/SKILL.md")
            });
        let provider_buttons = [Kind::Codex, Kind::Claude].into_iter().map(|provider| {
            secondary_button(
                SharedString::from(format!("home-skill-provider-{}", provider.id())),
                provider.label(),
                false,
                busy,
            )
            .debug_selector(move || format!("home-skill-provider-{}", provider.id()))
            .when(provider == draft.provider, |d| {
                d.bg(content(0.12)).border_color(content(0.3))
            })
            .child(provider.label())
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.pages.home.skills.busy
                    && let Some(preview) = &mut this.pages.home.skills.preview
                {
                    preview.provider = provider;
                    this.pages.home.skills.error = None;
                    cx.notify();
                }
            }))
        });
        let preview_box = div()
            .id("home-skill-file-preview")
            .debug_selector(|| "home-skill-file-preview".into())
            .w_full()
            .min_w_0()
            .max_h(px(180.))
            .overflow_y_scroll()
            .p_3()
            .rounded(px(radius::CONTROL))
            .bg(content(0.04));
        let preview_box = match rendered {
            Ok(text) => preview_box
                .font_family(vorkspace_ui::fonts::MONO)
                .text_size(px(11.))
                .line_height(px(17.))
                .child(text),
            Err(_) if draft.name.is_empty() => preview_box.child(quiet(
                "Enter a name, a description and reusable steps to preview SKILL.md.",
            )),
            Err(reason) => preview_box.child(quiet(reason)),
        };
        view.when_some(preview.undo_note.clone(), |d, warning| {
            d.child(quiet(warning).text_color(warning_color()))
        })
        .child(quiet("Write steps you can reuse. You can add an excerpt from the session below."))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(quiet("Provider"))
                .children(provider_buttons),
        )
        .child(quiet(format!("Folder · {}", preview.project)))
        .child(field("Name · lowercase letters, digits and hyphens", preview.name.clone()).debug_selector(||"home-skill-name".into()))
        .child(field("When should this skill be used?", preview.description.clone()))
        .child(field("Reusable steps", preview.body.clone()))
        .child(
            secondary_button("home-skill-use-result", "Append saved result excerpt", false, busy)
                .debug_selector(|| "home-skill-use-result".into())
                .child("Append saved result excerpt")
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.pages.home.skills.busy {
                        this.append_skill_result(cx);
                    }
                })),
        )
        .when_some(preview.excerpt_note.clone(), |d, note| d.child(quiet(note)))
        .child(quiet(format!("File · {destination}")))
        .child(preview_box)
        .child(quiet("Remove private details before saving. This file can be committed or shared with the folder. The provider can use it in later work."))
        .child(
            primary_button("home-skill-save", "Save folder skill", !ready)
                .debug_selector(|| "home-skill-save".into())
                .child(if busy { "Saving…" } else { "Save folder skill" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if ready {
                        this.save_project_skill(cx);
                    }
                })),
        )
    }

    fn close_skill_preview(&mut self, cx: &mut Context<Self>) {
        if self.pages.home.skills.busy {
            return;
        }
        let generation = self.pages.home.skills.generation.wrapping_add(1);
        self.pages.home.skills = Skills {
            generation,
            ..Default::default()
        };
        cx.notify();
    }

    fn skill_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.pages.home.skills.busy = busy;
        if let Some(preview) = &self.pages.home.skills.preview {
            for field in [&preview.name, &preview.description, &preview.body] {
                field.update(cx, |field, _| field.set_read_only(busy));
            }
        }
        cx.notify();
    }

    fn open_skill_preview(
        &mut self,
        source: BotWorkRecord,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pages.home.skills.belongs_to(&self.store) {
            self.pages.home.skills = Skills {
                generation: self.pages.home.skills.generation.wrapping_add(1),
                ..Default::default()
            };
        }
        if self.pages.home.skills.source.is_some() {
            return;
        }
        let offset = self.pages.home.scroll.offset();
        let focused = window.focused(cx);
        let navigation = self.navigation_revision;
        let state = &mut self.pages.home.skills;
        state.store = Some(self.store.clone());
        state.source = Some(source.clone());
        state.busy = true;
        state.error = None;
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        let store = self.store.clone();
        let owning_store = store.clone();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            project_skills::task_project(&db, &source)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.pages.home.skills.generation != generation
                    || !std::sync::Arc::ptr_eq(&this.store, &owning_store)
                {
                    return;
                }
                this.pages.home.skills.busy = false;
                match result {
                    Ok(session) => {
                        let name = cx.new_entity(|cx| {
                            let mut field = input::Input::field(
                                "Skill name",
                                "e.g. build-check",
                                content(0.4),
                                cx,
                            );
                            field.set_max_chars(64);
                            field
                        });
                        let description = cx.new_entity(|cx| {
                            let mut field = input::Input::field(
                                "Skill description",
                                "When to use this procedure",
                                content(0.4),
                                cx,
                            );
                            field.set_max_chars(200);
                            field
                        });
                        let body = cx.new_entity(|cx| {
                            let mut field =
                                input::Input::markdown_editor("Write the reusable steps", cx);
                            field.set_max_chars(12000);
                            field.set_font_size(12.);
                            field
                        });
                        let mut observations = Vec::new();
                        for field in [&name, &description, &body] {
                            observations.push(cx.observe(field, |_, _, cx| cx.notify()));
                        }
                        let home = &this.pages.home;
                        if navigation == this.navigation_revision
                            && home.work.visible
                            && home
                                .work
                                .previewed_record()
                                .zip(home.skills.source.as_ref())
                                .is_some_and(|(a, b)| same(a, b))
                            && home.scroll.offset() == offset
                            && window.focused(cx) == focused
                        {
                            window.focus(&name.focus_handle(cx), cx);
                        }
                        this.pages.home.skills.preview = Some(Preview {
                            project: session.cwd,
                            provider: if Kind::from_id(&session.provider) == Kind::Claude {
                                Kind::Claude
                            } else {
                                Kind::Codex
                            },
                            name,
                            description,
                            body,
                            saved: None,
                            excerpt_note: None,
                            undo_note: None,
                            _observations: observations,
                        });
                    }
                    Err(error) => this.pages.home.skills.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn append_skill_result(&mut self, cx: &mut Context<Self>) {
        if self.pages.home.skills.busy || !self.pages.home.skills.belongs_to(&self.store) {
            return;
        }
        let Some(source) = self.pages.home.skills.source.clone() else {
            return;
        };
        let generation = self.pages.home.skills.generation;
        let store = self.store.clone();
        self.pages.home.skills.error = None;
        self.skill_busy(true, cx);
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            project_skills::task_project(&db, &source)?;
            db.bot_work_result(&source, 4000)?
                .ok_or_else(|| "The exact saved result is no longer available".to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.pages.home.skills.generation != generation
                    || !this.pages.home.skills.belongs_to(&this.store)
                {
                    return;
                }
                this.skill_busy(false, cx);
                match result {
                    Ok(evidence) => {
                        if let Some(preview) = &mut this.pages.home.skills.preview {
                            let existing = preview.body.read(cx).content.to_string();
                            let text = if existing.trim().is_empty() {
                                evidence.text
                            } else {
                                format!("{existing}\n\n{}", evidence.text)
                            };
                            if text.len() > project_skills::MAX_BYTES
                                || text.chars().count() > 12000
                            {
                                this.pages.home.skills.error = Some(
                                    "Trim the current steps before appending this excerpt".into(),
                                );
                            } else {
                                preview.body.update(cx, |body, cx| body.set_text(text, cx));
                                preview.excerpt_note = Some(format!(
                                    "Appended saved rows {}–{}{}; review them before saving.",
                                    evidence.start_row + 1,
                                    evidence.end_row,
                                    if evidence.truncated {
                                        " (excerpt limited to 4,000 characters)"
                                    } else {
                                        ""
                                    }
                                ));
                            }
                        }
                    }
                    Err(error) => this.pages.home.skills.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_project_skill(&mut self, saved: &SavedSkill, present: bool, cx: &mut Context<Self>) {
        let command = present
            .then(|| project_skills::command(&saved.draft).ok())
            .flatten();
        for view in self.notification_chats(cx) {
            view.update(cx, |view, cx| {
                view.update_project_skill(
                    &saved.draft.project,
                    saved.draft.provider,
                    &saved.draft.name,
                    command.clone(),
                    cx,
                )
            });
        }
    }

    fn save_project_skill(&mut self, cx: &mut Context<Self>) {
        if self.pages.home.skills.busy || !self.pages.home.skills.belongs_to(&self.store) {
            return;
        }
        let Some(preview) = &self.pages.home.skills.preview else {
            return;
        };
        if preview.saved.is_some() {
            return;
        }
        let draft = preview.draft(cx);
        let Some(source) = self.pages.home.skills.source.clone() else {
            return;
        };
        let known: Vec<_> = self
            .notification_chats(cx)
            .iter()
            .flat_map(|view| {
                view.read(cx)
                    .project_skill_names(&draft.project, draft.provider, cx)
            })
            .collect();
        if let Err(error) = project_skills::render(&draft, &known) {
            self.pages.home.skills.error = Some(error);
            cx.notify();
            return;
        }
        let generation = self.pages.home.skills.generation;
        let store = self.store.clone();
        self.pages.home.skills.error = None;
        self.skill_busy(true, cx);
        let work = cx
            .background_executor()
            .spawn(async move { project_skills::save_task(&store, &source, draft, &known) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.pages.home.skills.generation != generation
                    || !this.pages.home.skills.belongs_to(&this.store)
                {
                    return;
                }
                this.skill_busy(false, cx);
                match result {
                    Ok(saved) => {
                        this.refresh_project_skill(&saved, true, cx);
                        if let Some(preview) = &mut this.pages.home.skills.preview {
                            preview.saved = Some(saved);
                            preview.undo_note = None;
                        }
                    }
                    Err(error) => this.pages.home.skills.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn undo_skill(&mut self, cx: &mut Context<Self>) {
        if self.pages.home.skills.busy || !self.pages.home.skills.belongs_to(&self.store) {
            return;
        }
        let Some(saved) = self
            .pages
            .home
            .skills
            .preview
            .as_ref()
            .and_then(|preview| preview.saved.clone())
        else {
            return;
        };
        let Some(source) = self.pages.home.skills.source.clone() else {
            return;
        };
        let generation = self.pages.home.skills.generation;
        let store = self.store.clone();
        let work_saved = saved.clone();
        self.pages.home.skills.error = None;
        self.skill_busy(true, cx);
        let work = cx
            .background_executor()
            .spawn(async move { project_skills::undo_task(&store, &source, &work_saved) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.pages.home.skills.generation != generation
                    || !this.pages.home.skills.belongs_to(&this.store)
                {
                    return;
                }
                this.skill_busy(false, cx);
                match result {
                    Ok(warning) => {
                        this.refresh_project_skill(&saved, false, cx);
                        if let Some(preview) = &mut this.pages.home.skills.preview {
                            preview.saved = None;
                            preview.undo_note = warning;
                        }
                    }
                    Err(error) => this.pages.home.skills.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn warning_color() -> vorkui::Hsla {
    vorkspace_ui::theme::warning()
}

#[cfg(test)]
mod tests;
