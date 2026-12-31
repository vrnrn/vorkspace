//! Personal action items. Sending an item starts an ordinary human message
//! to the chosen Bot. It does not transfer the item or mark it done.
use super::*;
use crate::shell::page::{card, link, row, stack, title};
use chrono::{Local, NaiveDate, NaiveDateTime};
use vorkspace_core::store::{ActionEdit, ActionItem};
use vorkui::{ListAlignment, ListOffset, ListState, canvas, fill, point, size};

pub(super) struct Actions {
    pub(super) editor: Option<Editor>,
    pub(super) picker: Option<String>,
    sending: Option<String>,
    completed: bool,
    pub(super) scroll: ListState,
    pub(super) deadline: Option<vorkui::Task<()>>,
}

impl Default for Actions {
    fn default() -> Self {
        Self {
            editor: None,
            picker: None,
            sending: None,
            completed: false,
            scroll: ListState::new(0, ListAlignment::Top, px(90.)),
            deadline: None,
        }
    }
}

impl Actions {
    /// Keep the same item under the pointer when another window changes an
    /// earlier row. At the top, always show a newly added item immediately.
    pub(super) fn sync_items(&mut self, before: &[ActionItem], items: &[ActionItem]) {
        if before == items {
            return;
        }
        // A changed item needs a fresh choice of recipient. Do not silently
        // replace the text about to be sent while the picker is open.
        if let Some(id) = &self.picker
            && before.iter().find(|item| item.id == *id) != items.iter().find(|item| item.id == *id)
        {
            self.picker = None;
        }
        let open = items.partition_point(|t| !t.done);
        self.completed &= open != items.len();
        let mut anchor = self.scroll.logical_scroll_top();
        let count = if self.completed { items.len() } else { open };
        if anchor != ListOffset::default()
            && let Some(previous) = before.get(anchor.item_ix)
            && let Some(index) = items[..count]
                .iter()
                .position(|next| next.id == previous.id && next.done == previous.done)
        {
            anchor.item_ix = index;
        }
        self.scroll.reset(count);
        self.scroll.scroll_to(anchor);
    }
}

pub(super) struct Editor {
    before: Option<ActionItem>,
    text: Entity<input::Input>,
    date: Entity<input::Input>,
    time: Entity<input::Input>,
    _events: Vec<Subscription>,
}

impl Editor {
    pub(super) fn set_saving(&self, saving: bool, cx: &mut Context<Shell>) {
        for field in [&self.text, &self.date, &self.time] {
            field.update(cx, |field, _| field.set_read_only(saving));
        }
    }
}

fn due(value: Option<&str>, now: NaiveDateTime) -> (String, bool) {
    let Some(value) = value else {
        return ("No due date".into(), false);
    };
    let timed = NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M").ok();
    let Some(d) = timed
        .map(|dt| dt.date())
        .or_else(|| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok())
    else {
        return ("No due date".into(), false);
    };
    let today = now.date();
    let label = if d == today {
        "Today".into()
    } else if Some(d) == today.succ_opt() {
        "Tomorrow".into()
    } else {
        d.format(
            if chrono::Datelike::year(&today) == chrono::Datelike::year(&d) {
                "%a, %b %-d"
            } else {
                "%b %-d, %Y"
            },
        )
        .to_string()
    };
    if let Some(dt) = timed {
        (format!("{label} · {}", dt.format("%H:%M")), dt <= now)
    } else {
        (label, d < today)
    }
}

const ADD_HINT: &str = "Add something you want to remember.";

fn action_title() -> Div {
    row()
        .child(icon("list-todo", 18.).text_color(content(0.8)))
        .child(title("Action items"))
}

fn add_action(cx: &mut Context<Shell>) -> Div {
    link("item-add", "Add action item")
        .debug_selector(|| "item-add".into())
        .child(icon("plus", 13.))
        .child("Add item")
        .on_click(cx.listener(|this, _, window, cx| this.edit_action(None, false, window, cx)))
}

impl Shell {
    // A single wake-up at the next timed item. No polling or background jobs.
    pub(super) fn schedule_item_deadline(&mut self, cx: &mut Context<Self>) {
        let home = &mut self.pages.home;
        home.actions.deadline = None;
        let now = Local::now().naive_local();
        let next = home
            .cards
            .items
            .iter()
            .filter(|item| !item.done)
            .filter_map(|item| {
                NaiveDateTime::parse_from_str(item.due.as_deref()?, "%Y-%m-%d %H:%M").ok()
            })
            .filter(|dt| dt.date() == now.date() && *dt > now)
            .min()
            // During the repeated hour, the first occurrence may be in the past.
            .and_then(|dt| vorkspace_core::time::local_minute_ms(dt).latest());
        let Some(next) = next else {
            return;
        };
        home.actions.deadline = Some(cx.spawn(async move |this, cx| {
            crate::wait_until(next, cx).await;
            let _ = this.update(cx, |this, cx| {
                this.schedule_item_deadline(cx);
                cx.notify();
            });
        }));
    }

    fn edit_action(
        &mut self,
        before: Option<ActionItem>,
        date_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let home = &mut self.pages.home;
        if home.cards.saving || home.actions.sending.is_some() || home.actions.editor.is_some() {
            return;
        }
        let text = cx.new_entity(|cx| {
            let mut field =
                input::Input::field("Action item", "What do you need to do?", content(0.45), cx);
            field.set_max_chars(240);
            if let Some(item) = &before {
                field.set_text(item.title.clone(), cx);
            }
            field
        });
        let (saved_date, saved_time) = before
            .as_ref()
            .and_then(|item| item.due.as_deref())
            .map_or(("", ""), |s| s.split_once(' ').unwrap_or((s, "")));
        let date = cx.new_entity(|cx| {
            let mut field =
                input::Input::field("Optional due date", "YYYY-MM-DD", content(0.45), cx);
            field.set_max_chars(10);
            if !saved_date.is_empty() {
                field.set_text(saved_date.to_owned(), cx);
            }
            field
        });
        let time = cx.new_entity(|cx| {
            let mut field = input::Input::field("Optional due time", "HH:MM", content(0.45), cx);
            field.set_max_chars(12);
            if !saved_time.is_empty() {
                field.set_text(saved_time.to_owned(), cx);
            }
            field
        });
        let events = [&text, &date, &time]
            .into_iter()
            .map(|f| {
                cx.subscribe(f, |this, _, _: &input::Submitted, cx| {
                    this.commit_action(cx)
                })
            })
            .collect();
        window.focus(&if date_focus { &date } else { &text }.focus_handle(cx), cx);
        home.actions.picker = None;
        home.cards.message = None;
        home.actions.editor = Some(Editor {
            before,
            text,
            date,
            time,
            _events: events,
        });
        cx.notify();
    }

    fn commit_action(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.pages.home.actions.editor else {
            return;
        };
        let text = edit.text.read(cx);
        let date = edit.date.read(cx);
        let time = edit.time.read(cx);
        if text.is_composing() || date.is_composing() || time.is_composing() {
            return;
        }
        let title = text.content.trim().to_string();
        let due =
            match ActionItem::deadline(&date.content, &time.content, Local::now().date_naive()) {
                Ok(value) => value,
                Err(error) => {
                    self.pages.home.cards.message = Some(error);
                    cx.notify();
                    return;
                }
            };
        let change = if let Some(before) = edit.before.clone() {
            ActionEdit::Update { before, title, due }
        } else {
            ActionEdit::Add { title, due }
        };
        self.save_action_edit(change, cx);
    }

    pub(super) fn cancel_action(&mut self, cx: &mut Context<Self>) {
        if !self.pages.home.cards.saving {
            self.pages.home.actions.editor = None;
            self.pages.home.actions.picker = None;
            self.pages.home.cards.message = None;
            cx.notify();
        }
    }

    fn action_editor(&self, edit: &Editor, cx: &mut Context<Self>) -> Div {
        let saving = self.pages.home.cards.saving;
        let field = |id: &'static str, input: Entity<input::Input>| {
            div()
                .debug_selector(move || id.into())
                .bg(content(0.07))
                .rounded(px(8.))
                .px_2()
                .py_1p5()
                .min_w_0()
                .child(input)
        };
        let date = edit.date.clone();
        let time = edit.time.clone();
        let label = if edit.before.is_some() { "Save" } else { "Add" };
        stack(9.)
            .child(field("item-title", edit.text.clone()))
            .child(
                row()
                    .flex_wrap()
                    .child(field("item-date", edit.date.clone()).w(px(118.)))
                    .child(field("item-time", edit.time.clone()).w(px(86.))),
            )
            .child(row().flex_wrap().gap(px(12.)).children(
                [("Today", 0), ("Tomorrow", 1), ("Clear", -1)].map(|(label, n)| {
                    let date = date.clone();
                    let time = time.clone();
                    link(("quick-date", (n + 1) as usize), label)
                        .child(label)
                        .debug_selector(move || format!("item-date-{label}"))
                        .on_click(move |_, _, cx| {
                            if saving {
                                return;
                            }
                            if n < 0 {
                                time.update(cx, |field, cx| field.set_text(String::new(), cx));
                            }
                            let value = if n < 0 {
                                String::new()
                            } else {
                                (Local::now().date_naive() + chrono::Duration::days(n)).to_string()
                            };
                            date.update(cx, |field, cx| field.set_text(value, cx));
                        })
                }),
            ))
            .child(
                row()
                    .flex_wrap()
                    .when_some(edit.before.clone(), |d, old| {
                        d.child(
                            secondary_button("item-delete", "Remove action item", true, saving)
                                .child("Delete")
                                .debug_selector(|| "item-delete".into())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.save_action_edit(ActionEdit::Delete(old.clone()), cx)
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        secondary_button("item-cancel", "Cancel", false, saving)
                            .child("Cancel")
                            .debug_selector(|| "item-cancel".into())
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_action(cx))),
                    )
                    .child(
                        primary_button("item-save", label, saving)
                            .child(label)
                            .debug_selector(|| "item-save".into())
                            .on_click(cx.listener(|this, _, _, cx| this.commit_action(cx))),
                    ),
            )
    }

    /// Nothing saved, nothing being written and nothing to report.
    pub(super) fn action_list_empty(&self) -> bool {
        let home = &self.pages.home;
        home.cards.loaded
            && home.cards.items.is_empty()
            && home.cards.item_error.is_none()
            && home.cards.message.is_none()
            && home.actions.editor.is_none()
    }

    pub(super) fn empty_action_card(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let hint = || quiet(ADD_HINT);
        card()
            .debug_selector(|| "home-action-items".into())
            .gap_2()
            .child(
                page::card_header()
                    .child(
                        row()
                            .gap(px(16.))
                            .child(action_title())
                            .when(wide, |d| d.child(hint())),
                    )
                    .child(add_action(cx)),
            )
            .when(!wide, |d| d.child(hint()))
    }

    pub(super) fn action_card(&self, cx: &mut Context<Self>) -> Div {
        let home = &self.pages.home;
        let state = &home.actions;
        let items = &home.cards.items;
        let open = items.partition_point(|t| !t.done);
        let closed = items.len() - open;
        let picker = state.picker.is_some();
        let head = page::card_header()
            .child(action_title())
            .when(state.editor.is_none(), |d| d.child(add_action(cx)));
        let count = state.scroll.item_count();
        let mut panel = card()
            .debug_selector(|| "home-action-items".into())
            .gap(px(16.))
            .on_action(
                cx.listener(|this, _: &vorkspace_ui::actions::DismissMenu, _, cx| {
                    this.cancel_action(cx)
                }),
            )
            .child(head)
            .when_some(state.editor.as_ref(), |d, e| {
                d.child(self.action_editor(e, cx))
            })
            .when_some(
                home.cards
                    .item_error
                    .clone()
                    .or_else(|| home.cards.message.clone()),
                |d, text| d.child(quiet(text).text_color(warning()).role(Role::Alert)),
            )
            .when(
                home.cards.loaded
                    && home.cards.item_error.is_none()
                    && open == 0
                    && (!state.completed || closed == 0)
                    && state.editor.is_none(),
                |d| {
                    d.child(quiet(if items.is_empty() {
                        ADD_HINT
                    } else {
                        "You’re all caught up."
                    }))
                },
            );
        // The list is the only scrolling region. Long titles and a recipient
        // picker can grow inside it without moving the header or footer.
        let min_height = if count == 0 {
            0.
        } else if state.editor.is_some() {
            118.
        } else {
            252.
        };
        let scroll = state.scroll.clone();
        let owner = cx.weak_entity();
        let now = Local::now().naive_local();
        let rows = vorkui::list(scroll.clone(), move |index, _, cx| {
            owner
                .update(cx, |this, cx| {
                    let item = &this.pages.home.cards.items[index];
                    div()
                        .when(index + 1 < count, |d| d.pb(px(20.)))
                        .child(this.action_row(index, item, now, cx))
                })
                .unwrap_or_else(|_| div())
        });
        let list = div()
            .id("personal-list")
            .debug_selector(|| "personal-list".into())
            .role(Role::Group)
            .aria_label("Personal action items")
            .absolute()
            .inset_0()
            .pr_2()
            .child(rows.size_full());
        panel = panel.child(
            div()
                .flex_1()
                .relative()
                .min_h(px(min_height))
                .child(list)
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, window, _| {
                            let view = scroll.viewport_bounds().size.height.as_f32();
                            let extent = scroll.max_scroll().as_f32();
                            let thumb = vorkspace_ui::editor_scrollbar::Metrics::new(
                                scroll.scroll_offset().as_f32(),
                                view + extent,
                                view,
                                view,
                            );
                            if thumb.scrollable {
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            b.origin + point(px(0.), px(thumb.thumb_top)),
                                            size(px(3.), px(thumb.thumb_height)),
                                        ),
                                        content(0.28),
                                    )
                                    .corner_radii(px(1.5)),
                                );
                            }
                        },
                    )
                    .absolute()
                    .right_0()
                    .top_0()
                    .w(px(3.))
                    .h_full(),
                ),
        );
        panel.child(
            row()
                .flex_wrap()
                .border_t_1()
                .border_color(content(0.08))
                .pt_3()
                .justify_between()
                .child(quiet(if home.cards.loaded {
                    format!("{open} open")
                } else {
                    "Personal list".into()
                }))
                .when(closed > 0, |d| {
                    d.child(
                        link("toggle-completed", "Show or hide completed action items")
                            .debug_selector(|| "toggle-completed".into())
                            .aria_expanded(state.completed)
                            .child(if state.completed {
                                "Hide completed".into()
                            } else {
                                format!("Show {closed} completed")
                            })
                            .child(icon(
                                if state.completed {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                },
                                12.,
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let state = &mut this.pages.home.actions;
                                state.completed = !state.completed;
                                state.picker = None;
                                if state.completed {
                                    state.scroll.reset(open + closed);
                                    state.scroll.scroll_to_reveal_item(open);
                                } else {
                                    state.scroll.reset(open);
                                }
                                cx.notify();
                            })),
                    )
                })
                .when(closed == 0 && !picker && home.cards.loaded, |d| {
                    d.child(quiet("Personal list"))
                }),
        )
    }

    fn action_row(
        &self,
        index: usize,
        item: &ActionItem,
        now: NaiveDateTime,
        cx: &mut Context<Self>,
    ) -> Div {
        let home = &self.pages.home;
        let state = &home.actions;
        let busy = home.cards.saving || state.editor.is_some() || state.sending.is_some();
        let expanded = state.picker.as_deref() == Some(&item.id);
        let (when, overdue) = due(item.due.as_deref(), now);
        let item_id = item.id.clone();
        let toggle = item.clone();
        let edit = item.clone();
        let date = item.clone();
        let check = button(
            ("item-check", index),
            format!(
                "{} {}",
                if item.done { "Reopen" } else { "Complete" },
                item.title
            ),
            !busy,
        )
        .aria_toggled(if item.done {
            vorkui::Toggled::True
        } else {
            vorkui::Toggled::False
        })
        .debug_selector(move || format!("item-check-{index}"))
        .size(px(18.))
        .mt(px(1.))
        .rounded(px(5.))
        .border_1()
        .border_color(content(0.42))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .items_center()
        .when(item.done, |d| {
            d.bg(content(0.12))
                .child(icon("check", 13.).text_color(content(0.9)))
        })
        .when(!busy, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(content(0.12)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_action_edit(ActionEdit::Toggle(toggle.clone()), cx)
                }))
        });
        let text = button(("item-title", index), format!("Edit {}", item.title), !busy)
            .debug_selector(move || format!("edit-item-{index}"))
            .min_w_0()
            .flex_1()
            .text_color(content(if item.done { 0.55 } else { 0.94 }))
            .child(item.title.clone())
            .when(!busy, |d| {
                d.cursor_pointer()
                    .hover(|s| s.text_color(content(1.)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit_action(Some(edit.clone()), false, window, cx)
                    }))
            });
        let controls = row()
            .ml(px(26.))
            .gap(px(6.))
            .flex_wrap()
            .child(
                chip(("due", index), "Change due date and time", !busy)
                    .child(icon("calendar-day", 13.))
                    .child(when)
                    .when(overdue && !item.done, |d| d.text_color(warning()))
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_action(Some(date.clone()), true, window, cx)
                        }))
                    }),
            )
            .child(
                chip(("item-send", index), "Send to Bot", !busy)
                    .debug_selector(move || format!("send-item-{index}"))
                    .aria_expanded(expanded)
                    .child(icon("paper-plane", 13.))
                    .child(if state.sending.as_ref() == Some(&item.id) {
                        "Sending…"
                    } else {
                        "Send to Bot"
                    })
                    .when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            if !expanded {
                                // The recipient picker grows below the selected row.
                                this.pages.home.actions.scroll.scroll_to(ListOffset {
                                    item_ix: index,
                                    offset_in_item: px(0.),
                                });
                            }
                            this.pages.home.actions.picker = (!expanded).then(|| item_id.clone());
                            this.pages.home.cards.message = None;
                            cx.notify();
                        }))
                    }),
            );
        stack(6.)
            .flex_shrink_0()
            .debug_selector(move || format!("action-item-{index}"))
            .child(row().items_start().child(check).child(text))
            .child(controls)
            .when(expanded, |d| d.child(self.action_recipients(item, cx)))
    }

    fn action_recipients(&self, item: &ActionItem, cx: &mut Context<Self>) -> Div {
        let roster = self.app_core.read(cx).bot_roster.read(cx).committed();
        let recipients = roster.into_iter().flat_map(|r| r.bots.iter()).map(|bot| {
            let owner = bot.id.clone();
            let saved = item.clone();
            let key = format!("send-to-{}", bot.id);
            button(
                SharedString::from(key.clone()),
                format!("Send to {}", bot.label()),
                true,
            )
            .map(list_row)
            .debug_selector(move || key.clone())
            .py_1p5()
            .gap_2()
            .child(crate::avatar::bot_avatar(bot, "idle", 19.))
            .child(div().flex_1().min_w_0().truncate().child(bot.label()))
            .child(icon("paper-plane", 14.))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.submit_action(owner.clone(), saved.clone(), cx)
            }))
        });
        stack(3.)
            .ml(px(26.))
            .rounded(px(10.))
            .bg(content(0.065))
            .p_2()
            .debug_selector(|| "item-recipients".into())
            .child(
                row().justify_between().child(quiet("Send to Bot")).child(
                    link("close-recipients", "Cancel")
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_action(cx))),
                ),
            )
            .children(recipients)
            .when(roster.is_none_or(|r| r.bots.is_empty()), |d| {
                d.child(quiet("No Bots available."))
            })
            .child(quiet("Only this item is sent. It stays on your list."))
    }

    fn submit_action(&mut self, owner: String, item: ActionItem, cx: &mut Context<Self>) {
        let home = &mut self.pages.home;
        if home.cards.saving
            || home.actions.sending.is_some()
            || home.actions.picker.as_ref() != Some(&item.id)
        {
            return;
        }
        home.actions.picker = None;
        let id = item.id.clone();
        let send = self
            .bots
            .clone()
            .ok_or_else(|| "Your team is still loading.".to_owned())
            .and_then(|bots| {
                bots.update(cx, |bots, cx| {
                    bots.send_direct_request(
                        owner,
                        crate::conversation::DirectRequest::Item(item),
                        cx,
                    )
                })
            });
        let send = match send {
            Ok(send) => send,
            Err(e) => {
                home.cards.message = Some(e);
                cx.notify();
                return;
            }
        };
        home.actions.sending = Some(id);
        let navigation = self.navigation_revision;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = send.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pages.home.actions.sending = None;
                let here = this.navigation_revision == navigation && this.showing_home();
                match result {
                    Ok(session) if here => {
                        this.show_notice_target(Target(session), window, cx);
                    }
                    Ok(_) => {}
                    Err(e) if here => this.pages.home.cards.message = Some(e),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
fn chip(id: (&'static str, usize), label: &'static str, enabled: bool) -> Div {
    button(id, label, enabled)
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .py(px(2.))
        .rounded_full()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(content(0.72))
        .bg(content(0.065))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(content(0.12)).text_color(content(0.96)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipient_choice_survives_an_insert_but_never_follows_an_edited_or_removed_item() {
        let item = ActionItem {
            id: "one".into(),
            title: "Verify the cache".into(),
            due: None,
            done: false,
        };
        let mut actions = Actions {
            picker: Some(item.id.clone()),
            ..Default::default()
        };
        let other = ActionItem {
            id: "two".into(),
            ..item.clone()
        };
        let inserted = [other, item.clone()];
        actions.sync_items(std::slice::from_ref(&item), &inserted);
        assert_eq!(actions.picker.as_ref(), Some(&item.id));
        let mut edited = inserted.clone();
        edited[1].due = Some("2027-03-01".into());
        actions.sync_items(&inserted, &edited);
        assert!(actions.picker.is_none());
        actions.picker = Some(item.id);
        actions.sync_items(&edited, &edited[..1]);
        assert!(actions.picker.is_none());
    }

    #[test]
    fn date_only_time_only_and_local_deadlines_have_distinct_meanings() {
        let day = NaiveDate::from_ymd_opt(2028, 2, 29).unwrap();
        let noon = day.and_hms_opt(12, 0, 0).unwrap();
        assert_eq!(ActionItem::deadline("", "", day).unwrap(), None);
        assert_eq!(
            ActionItem::deadline("", "2:30 PM", day).unwrap().as_deref(),
            Some("2028-02-29 14:30")
        );
        assert_eq!(
            ActionItem::deadline("", "9:05", day).unwrap().as_deref(),
            Some("2028-02-29 09:05")
        );
        assert_eq!(
            ActionItem::deadline("2028-03-01", "12:00 am", day)
                .unwrap()
                .as_deref(),
            Some("2028-03-01 00:00")
        );
        for (value, normalized) in [("12 am", "00:00"), ("2 pm", "14:00"), ("12PM", "12:00")] {
            assert_eq!(
                ActionItem::deadline("", value, day).unwrap(),
                Some(format!("{day} {normalized}"))
            );
        }
        for invalid in ["25:99", "13pm", "0am", "am", "2:70 pm", "🕞pm"] {
            assert!(ActionItem::deadline("", invalid, day).is_err());
        }
        assert_eq!(due(Some("2028-02-29"), noon), ("Today".into(), false));
        assert_eq!(
            due(Some("2028-02-29 11:59"), noon),
            ("Today · 11:59".into(), true)
        );
        assert_eq!(
            due(Some("2028-02-29 12:01"), noon),
            ("Today · 12:01".into(), false)
        );
        assert_eq!(
            due(Some("2028-03-01 00:00"), noon),
            ("Tomorrow · 00:00".into(), false)
        );
    }
}
