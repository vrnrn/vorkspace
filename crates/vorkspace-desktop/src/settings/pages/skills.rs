use crate::settings::{
    SettingsView,
    widgets::{icon_action, note, page_header},
};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt};
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, ClipboardItem, Context, Focusable, Role, SharedString, Window, div, prelude::*, px,
};
impl SettingsView {
    pub(in crate::settings) fn refresh_skill_preview(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.skill_preview.clone() else {
            return;
        };
        if self.discovery.skills.iter().any(|skill| skill.path == path) {
            self.preview_skill(path, cx);
        } else {
            self.clear_skill_preview();
        }
    }

    fn preview_skill(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if self.skill_preview.as_ref() != Some(&path) {
            self.skill_preview = Some(path.clone());
            self.skill_preview_text = None;
            self.skill_documents.clear();
        }
        let previous = self
            .skill_preview_text
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .cloned();
        self.skill_preview_generation += 1;
        let generation = self.skill_preview_generation;
        let work = cx.background_executor().spawn(async move {
            const PREVIEW_LIMIT: u64 = 8 * 1024 * 1024;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path)
                .map_err(|e| format!("Could not open SKILL.md. {e}"))?;
            let metadata = file.metadata().map_err(|e| e.to_string())?;
            if !metadata.is_file() {
                return Err("SKILL.md must be a regular file.".into());
            }
            if metadata.len() > PREVIEW_LIMIT {
                return Err("SKILL.md is too large to preview.".into());
            }
            let mut bytes = Vec::new();
            file.take(PREVIEW_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("Could not read SKILL.md. {e}"))?;
            if bytes.len() as u64 > PREVIEW_LIMIT {
                return Err("SKILL.md is too large to preview.".into());
            }
            let text =
                String::from_utf8(bytes).map_err(|e| format!("Could not read SKILL.md. {e}"))?;
            if previous.is_some_and(|data| data.source() == text.as_str()) {
                return Ok(None);
            }
            Ok(Some(super::super::skill_document::DocumentData::new(text)))
        });
        self.skill_preview_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skill_preview_generation == generation
                    && let Some(result) = result.transpose()
                {
                    this.skill_preview_text = Some(result);
                    this.skill_documents.clear();
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(in crate::settings) fn dismiss_skill_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.section != super::super::Section::Skills || self.skill_preview.is_none() {
            return false;
        }
        self.clear_skill_preview();
        window.focus(&self.skill_filter.focus_handle(cx), cx);
        cx.notify();
        true
    }

    fn clear_skill_preview(&mut self) {
        self.skill_preview = None;
        self.skill_preview_generation += 1;
        self.skill_preview_task = None;
        self.skill_preview_text = None;
        self.skill_documents.clear();
    }

    pub(super) fn skills_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let query = self.skill_query.trim().to_lowercase();
        let skills = self
            .discovery
            .skills
            .iter()
            .filter(|s| {
                query.is_empty()
                    || format!(
                        "{} {} {} {}",
                        s.name,
                        s.description,
                        s.path.display(),
                        s.provider
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .cloned()
            .collect::<Vec<_>>();
        let preview_open = self
            .skill_preview
            .as_ref()
            .is_some_and(|p| self.discovery.skills.iter().any(|s| &s.path == p));
        let split = self
            .skill_surface
            .get()
            .is_some_and(|b| b.size.width >= px(768.));
        let mut list = div()
            .mx_auto()
            .w_full()
            .max_w(px(1024.))
            .py_8()
            .map(|d| if preview_open { d.px_4() } else { d.px_8() })
            .child(page_header(
                "Skills",
                super::super::Section::Skills.description(),
            ))
            .child(self.skills_toolbar(&skills, cx));
        list = self.skill_catalog_list(list, skills, cx);
        list = list.child(div().pt_3().text_size(px(12.)).line_height(px(16.)).text_color(content(0.4))
            .child("Hidden skills stay on disk but leave vorkspace's picker. Provider-managed skills and commands are unchanged."));
        let surface = self.skill_surface.clone();
        let view = cx.weak_entity();
        let mut layout = self.skill_page_layout(list, split, surface, view);
        layout = self.skill_preview_pane(layout, split, cx);
        vec![layout.into_any_element()]
    }

    fn skill_page_layout(
        &self,
        list: vorkui::Div,
        split: bool,
        surface: crate::popover::AnchorSlot,
        view: vorkui::WeakEntity<Self>,
    ) -> vorkui::Div {
        div()
            .id("skills-surface")
            .debug_selector(|| "skills-surface".into())
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .when(!split, |d| d.flex_col())
            .child(
                vorkui::canvas(
                    move |bounds, window, _| {
                        let split = bounds.size.width >= px(768.);
                        let changed = surface
                            .get()
                            .is_none_or(|old| (old.size.width >= px(768.)) != split);
                        surface.set(Some(bounds));
                        if changed {
                            let view = view.clone();
                            window.on_next_frame(move |_, cx| {
                                let _ = view.update(cx, |_, cx| cx.notify());
                            });
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .id("skills-list-scroll")
                    .debug_selector(|| "skills-list-scroll".into())
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(list),
            )
    }

    fn skill_preview_pane(
        &mut self,
        mut layout: vorkui::Div,
        split: bool,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        if let Some(skill) = self
            .skill_preview
            .as_ref()
            .and_then(|p| self.discovery.skills.iter().find(|s| &s.path == p))
            .cloned()
        {
            let source = self
                .prefs
                .skill_source_paths
                .contains(&skill.path.display().to_string());
            let document = self
                .skill_preview_text
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .cloned()
                .map(|data| {
                    self.skill_documents
                        .entry((skill.path.clone(), source))
                        .or_insert_with(|| {
                            cx.new_entity(|_| {
                                super::super::skill_document::SkillDocument::new(data, source)
                            })
                        })
                        .clone()
                });
            layout = layout.child(
                div()
                    .id("skill-preview-pane")
                    .debug_selector(|| "skill-preview-pane".into())
                    .role(Role::Region)
                    .aria_label("Skill preview")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(split, |d| d.max_w(px(720.)).border_l_1())
                    .when(!split, |d| d.border_t_1())
                    .border_color(content(0.1))
                    .flex()
                    .flex_col()
                    .child(self.skill_preview_header(skill.name, cx))
                    .child(
                        div()
                            .px_4()
                            .pt_1()
                            .pb_3()
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(content(0.1))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.5))
                                    .child(crate::panel_kit::home_relative(&skill.path)),
                            )
                            .child(
                                div()
                                    .mt_3()
                                    .flex()
                                    .justify_end()
                                    .child(self.skill_mode_toggle(source, cx)),
                            ),
                    )
                    .child(div().min_w_0().min_h_0().flex_1().child(
                        if let Some(Err(error)) = &self.skill_preview_text {
                            div()
                                .px_4()
                                .py_5()
                                .id("skill-read-error")
                                .role(Role::Alert)
                                .text_size(px(12.))
                                .text_color(vorkspace_ui::theme::danger())
                                .child(error.clone())
                                .into_any_element()
                        } else if let Some(document) = document {
                            document.into_any_element()
                        } else {
                            note("Loading skill…")
                        },
                    )),
            );
        }

        layout
    }

    fn skill_preview_header(&self, name: String, cx: &mut Context<Self>) -> vorkui::Div {
        div()
            .px_4()
            .pt_4()
            .pb_2()
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .font_weight(vorkui::FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                icon_action(
                    "close-skill-preview",
                    "Close skill preview",
                    "x",
                    24.,
                    14.,
                    0.45,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.dismiss_skill_preview(window, cx);
                })),
            )
    }

    fn skill_catalog_list(
        &self,
        mut list: vorkui::Div,
        skills: Vec<super::super::data::Skill>,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        if self.discovery_loading {
            list = list.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(0.45))
                    .child("Loading skills…"),
            );
        } else {
            let mut rows = Vec::new();
            if skills.is_empty() {
                rows.push(
                    div()
                        .px_3()
                        .py_3()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child(if self.discovery.skills.is_empty() {
                            "No skills yet."
                        } else {
                            "No matching skills"
                        })
                        .into_any_element(),
                );
            }
            let count = skills.len();
            // A scope badge only distinguishes rows when the list mixes scopes.
            let mixed_scopes = skills.windows(2).any(|w| w[0].scope != w[1].scope);
            for (ix, skill) in skills.into_iter().enumerate() {
                rows.push(self.skill_catalog_row(ix, skill, count, mixed_scopes, cx));
            }
            list = list.child(
                div()
                    .overflow_hidden()
                    .rounded(px(radius::SURFACE))
                    .border_1()
                    .border_color(content(0.1))
                    .children(rows),
            );
        }

        list
    }

    fn skill_catalog_row(
        &self,
        ix: usize,
        skill: super::super::data::Skill,
        count: usize,
        mixed_scopes: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = skill.path.clone();
        let skill_path = path.display().to_string();
        let enabled = !self.prefs.disabled_skill_paths.contains(&skill_path);
        let preview = path.clone();
        let copy = path.clone();
        let reveal = path.clone();
        let name = skill.name.clone();
        div()
            .id(SharedString::from(format!("settings-skill-{ix}")))
            .when(!enabled, |d| d.opacity(0.5))
            .when(self.skill_preview.as_ref() == Some(&path), |d| {
                d.bg(content(0.05))
            })
            .when(ix + 1 < count, |d| {
                d.border_b_1().border_color(content(0.05))
            })
            .px_3()
            .py_2()
            .line_height(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Self::skill_preview_name(&skill, preview, cx))
                    .when(mixed_scopes, |d| {
                        d.child(match skill.scope.as_str() {
                            "user" => vorkspace_ui::fluid::badge("Personal", content(0.45)),
                            "builtin" => vorkspace_ui::fluid::badge(
                                "vorkspace",
                                vorkspace_ui::theme::accent_color(),
                            ),
                            _ => vorkspace_ui::fluid::badge(
                                "Project",
                                vorkspace_ui::theme::success(),
                            ),
                        })
                    })
                    .child(
                        div()
                            .w(px(80.))
                            .flex_shrink_0()
                            .truncate()
                            .text_right()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(skill.provider),
                    )
                    .child(self.toggle(
                        "include-skill",
                        format!("Include {} in vorkspace catalog", skill.name),
                        enabled,
                        false,
                        cx,
                        move |this, on, cx| {
                            this.update(cx, |p| {
                                p.disabled_skill_paths.retain(|p| p != &skill_path);
                                if !on {
                                    p.disabled_skill_paths.push(skill_path.clone());
                                }
                            })
                        },
                    )),
            )
            .when(!skill.description.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(2.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .child(skill.description),
                )
            })
            .child(Self::skill_path_actions(path, copy, reveal, name, cx))
            .into_any_element()
    }

    fn skill_preview_name(
        skill: &super::super::data::Skill,
        preview: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .id("preview-name")
            .role(Role::Button)
            .map(vorkspace_ui::theme::tab_reachable)
            .aria_label(format!("Preview {}", skill.name))
            .min_w_0()
            .flex_1()
            .truncate()
            .text_size(px(12.))
            .cursor_pointer()
            .child(skill.name.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.preview_skill(preview.clone(), cx);
            }))
    }

    fn skill_path_actions(
        path: std::path::PathBuf,
        copy: std::path::PathBuf,
        reveal: std::path::PathBuf,
        name: String,
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .mt(px(2.))
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(content(0.35))
                    .child(crate::panel_kit::home_relative(&path)),
            )
            .child(
                icon_action(
                    "skill-preview",
                    format!("Preview skill {name}"),
                    "eye",
                    20.,
                    12.,
                    0.4,
                    false,
                )
                .debug_selector(|| "skill-preview-action".into())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.preview_skill(path.clone(), cx);
                })),
            )
            .child(
                icon_action(
                    "skill-copy",
                    format!("Copy path of {name}"),
                    "copy",
                    20.,
                    12.,
                    0.4,
                    false,
                )
                .debug_selector(|| "skill-copy-action".into())
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.display().to_string()))
                }),
            )
            .child(
                icon_action(
                    "skill-reveal",
                    format!("Reveal {name} in file explorer"),
                    "folder-open",
                    20.,
                    12.,
                    0.4,
                    false,
                )
                .debug_selector(|| "skill-reveal-action".into())
                .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
            )
    }

    fn skills_toolbar(
        &self,
        skills: &[super::super::data::Skill],
        cx: &mut Context<Self>,
    ) -> vorkui::Div {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .pb_3()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(content(0.4))
                            .flex_shrink_0()
                            .child(if self.discovery_loading {
                                "…".into()
                            } else {
                                format!(
                                    "{} {}",
                                    skills.len(),
                                    if skills.len() == 1 { "skill" } else { "skills" }
                                )
                            }),
                    )
                    .child(
                        crate::controls::page::search_frame(&self.skill_filter.focus_handle(cx))
                            .max_w(px(208.))
                            .min_w_0()
                            .flex_1()
                            .child(icon("search-01", 14.))
                            .child(div().min_w_0().flex_1().child(self.skill_filter.clone())),
                    )
                    .child(
                        icon_action(
                            "refresh-skills",
                            "Refresh skills",
                            "refresh-cw",
                            24.,
                            14.,
                            0.45,
                            self.discovery_loading,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if !this.discovery_loading {
                                this.refresh(cx);
                            }
                        })),
                    ),
            )
    }
    fn skill_mode_toggle(&self, source: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("skill-document-mode")
            .role(Role::TabList)
            .aria_label("Markdown view")
            .flex()
            .rounded(px(radius::CONTROL))
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.1))
            .p(px(2.))
            .children(
                [(false, "Preview"), (true, "Source")]
                    .into_iter()
                    .map(|(value, label)| {
                        div()
                            .id(label)
                            .debug_selector(move || {
                                format!("settings-skill-document-{}", label.to_lowercase())
                            })
                            .role(Role::Tab)
                            .aria_label(label)
                            .aria_selected(source == value)
                            .rounded(px(radius::SMALL))
                            .px_2()
                            .py(px(2.))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(if source == value { 1. } else { 0.45 }))
                            .when(source == value, |d| d.bg(content(0.12)))
                            .cursor_pointer()
                            .hover(|s| s.text_color(content(0.8)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(path) = &this.skill_preview {
                                    let path = path.display().to_string();
                                    this.update(cx, |p| {
                                        p.skill_source_paths.retain(|s| s != &path);
                                        if value {
                                            p.skill_source_paths.push(path);
                                        }
                                    });
                                }
                            }))
                    }),
            )
            .into_any_element()
    }
}
