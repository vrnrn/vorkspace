//! Provider-neutral question card, retaining selection and native text fields.
use crate::input;
use vorkspace_core::agent::Question;
use vorkspace_ui::radius;
use vorkspace_ui::theme::*;
use vorkui::{
    AnyElement, Context, Entity, EventEmitter, FocusHandle, MouseButton, Role, Subscription,
    Toggled, div, prelude::*, px,
};

pub(crate) struct Answered {
    pub id: String,
    pub answers: Option<Vec<Vec<String>>>,
}
pub(crate) struct KeptOpen {
    pub id: String,
}
pub(crate) struct QuestionCard {
    request: Question,
    /// Once a timer has appeared, keep its footer height stable. A mouse-down
    /// that shrinks the card moves the options before the click completes.
    optional: bool,
    selected: Vec<Vec<String>>,
    option_focus: Vec<Vec<FocusHandle>>,
    turn_generation: Option<u64>,
    fields: Vec<Entity<input::Input>>,
    chat_scroll: vorkui::ScrollHandle,
    _events: Vec<Subscription>,
    _clock: Option<vorkui::Task<()>>,
}
impl EventEmitter<Answered> for QuestionCard {}
impl EventEmitter<KeptOpen> for QuestionCard {}
impl QuestionCard {
    pub(crate) fn new(request: Question, cx: &mut Context<Self>) -> Self {
        let fields: Vec<_> = request
            .items
            .iter()
            .map(|item| {
                cx.new_entity(|cx| {
                    input::Input::field(&item.prompt, "Type an answer…", content(0.4), cx)
                })
            })
            .collect();
        let events = fields
            .iter()
            .map(|field| {
                cx.subscribe(field, |this, _, _: &input::Changed, cx| {
                    this.keep_open(cx);
                    cx.notify();
                })
            })
            .collect();
        let selected = vec![Vec::new(); request.items.len()];
        let option_focus = request
            .items
            .iter()
            .map(|item| item.options.iter().map(|_| cx.focus_handle()).collect())
            .collect();
        let clock = request
            .auto_resolve_at
            .map(|deadline| Self::deadline_clock(deadline, cx));
        Self {
            optional: request.auto_resolve_at.is_some(),
            request,
            selected,
            option_focus,
            turn_generation: None,
            fields,
            chat_scroll: vorkui::ScrollHandle::new(),
            _events: events,
            _clock: clock,
        }
    }
    fn deadline_clock(deadline: u64, cx: &mut Context<Self>) -> vorkui::Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let remaining = deadline.saturating_sub(vorkspace_core::time::now_ms());
                if remaining == 0 {
                    break;
                }
                // Only the last minute has a visible countdown.
                let delay = remaining.saturating_sub(60_000).clamp(1_000, 60_000);
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
    }
    pub(crate) fn id(&self) -> &str {
        &self.request.id
    }
    pub(crate) fn in_turn(mut self, generation: u64) -> Self {
        self.turn_generation = Some(generation);
        self
    }
    pub(crate) fn matches_request(&self, request: &Question, generation: u64) -> bool {
        self.turn_generation == Some(generation)
            && self.request.id == request.id
            && self.request.title == request.title
            && self.request.items == request.items
    }
    pub(crate) fn refresh_question(&mut self, request: Question, cx: &mut Context<Self>) {
        if self.request.auto_resolve_at != request.auto_resolve_at {
            self.request.auto_resolve_at = request.auto_resolve_at;
            self.optional |= request.auto_resolve_at.is_some();
            self._clock = request
                .auto_resolve_at
                .map(|deadline| Self::deadline_clock(deadline, cx));
            cx.notify();
        }
    }
    pub(crate) fn blocks_input(&self) -> bool {
        self.request.auto_resolve_at.is_none()
    }
    fn keep_open(&mut self, cx: &mut Context<Self>) {
        if self.request.auto_resolve_at.take().is_some() {
            self._clock = None;
            cx.emit(KeptOpen {
                id: self.request.id.clone(),
            });
            cx.notify();
        }
    }
    /// Show the prompt in chat, while notifications use the shorter title.
    fn first_prompt(&self) -> &str {
        self.request
            .items
            .iter()
            .map(|item| item.prompt.trim())
            .find(|prompt| !prompt.is_empty())
            .unwrap_or_else(|| self.notification_label())
    }

    #[cfg(test)]
    fn has_draft(&self, cx: &vorkui::App) -> bool {
        self.ready_count(cx) > 0
    }

    pub(crate) fn question_count(&self) -> usize {
        self.request.items.len()
    }

    fn ready_count(&self, cx: &vorkui::App) -> usize {
        (0..self.question_count())
            .filter(|&ix| self.item_ready(ix, cx))
            .count()
    }

    fn item_ready(&self, ix: usize, cx: &vorkui::App) -> bool {
        !self.selected[ix].is_empty()
            || (self.request.items[ix].allow_custom
                && !self.fields[ix].read(cx).content.trim().is_empty())
    }

    pub(crate) fn reveal_question(&self, window: &mut vorkui::Window, cx: &mut Context<Self>) {
        let ix = (0..self.question_count())
            .find(|&ix| !self.item_ready(ix, cx))
            .unwrap_or(0);
        let Some(item) = self.request.items.get(ix) else {
            return;
        };
        self.chat_scroll.scroll_to_item(ix);
        let custom = item.allow_custom && !self.fields[ix].read(cx).content.trim().is_empty();
        if custom || item.options.is_empty() {
            window.focus(&self.fields[ix].read(cx).focus_handle(cx), cx);
        } else {
            let choice = item
                .options
                .iter()
                .position(|option| self.selected[ix].contains(&option.label))
                .unwrap_or(0);
            window.focus(&self.option_focus[ix][choice], cx);
        }
        cx.notify();
    }

    pub(crate) fn notification_label(&self) -> &str {
        if !self.request.title.is_empty() {
            &self.request.title
        } else {
            self.request
                .items
                .first()
                .map(|item| item.prompt.as_str())
                .unwrap_or("Question")
        }
    }
    fn answers(&self, cx: &vorkui::App) -> Vec<Vec<String>> {
        self.request
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                let mut answers = self.selected[ix].clone();
                let text = self.fields[ix].read(cx).content.trim();
                if item.allow_custom && !text.is_empty() {
                    if !item.multiple {
                        answers.clear();
                    }
                    answers.push(text.to_owned());
                }
                answers
            })
            .collect()
    }

    fn choose_option(&mut self, item: usize, option: usize, cx: &mut Context<Self>) {
        self.keep_open(cx);
        let label = self.request.items[item].options[option].label.clone();
        if self.request.items[item].multiple {
            if self.selected[item].contains(&label) {
                self.selected[item].retain(|selected| selected != &label);
            } else {
                self.selected[item].push(label);
            }
        } else {
            self.selected[item] = vec![label];
            self.fields[item].update(cx, |field, cx| field.set_text(String::new(), cx));
        }
        cx.notify();
    }

    fn option_key(
        &mut self,
        item: usize,
        option: usize,
        event: &vorkui::KeyDownEvent,
        window: &mut vorkui::Window,
        cx: &mut Context<Self>,
    ) {
        if self.request.items[item].multiple || !event.keystroke.modifiers.none() {
            return;
        }
        let count = self.request.items[item].options.len();
        let next = match event.keystroke.key.as_str() {
            "right" | "down" => (option + 1) % count,
            "left" | "up" => (option + count - 1) % count,
            "home" => 0,
            "end" => count - 1,
            _ => return,
        };
        self.choose_option(item, next, cx);
        window.focus(&self.option_focus[item][next], cx);
        cx.stop_propagation();
    }
}
impl Render for QuestionCard {
    fn render(&mut self, window: &mut vorkui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = if self.question_count() > 1 {
            (window.viewport_size().height * 0.48).clamp(px(240.), px(600.))
        } else {
            (window.viewport_size().height * 0.4).clamp(px(120.), px(300.))
        };
        self.form(height, cx)
    }
}

impl QuestionCard {
    fn form(&self, chat_height: vorkui::Pixels, cx: &mut Context<Self>) -> vorkui::Div {
        let items: Vec<AnyElement> = self
            .request
            .items
            .iter()
            .enumerate()
            .map(|(ix, item)| {
                // Free text replaces a single choice in the submitted payload.
                // Reflect that here too so the check mark never promises a
                // different answer from the one about to be sent.
                let picked: &[String] = if item.allow_custom
                    && !item.multiple
                    && !self.fields[ix].read(cx).content.trim().is_empty()
                {
                    &[]
                } else {
                    &self.selected[ix]
                };
                let tab_option = item
                    .options
                    .iter()
                    .position(|option| picked.contains(&option.label))
                    .unwrap_or(0);
                let options: Vec<AnyElement> = item
                    .options
                    .iter()
                    .enumerate()
                    .map(|(oi, option)| {
                        let label = option.label.clone();
                        let selected = picked.contains(&label);
                        let multiple = item.multiple;
                        div()
                            .id(("question-option", ix * 1024 + oi))
                            .debug_selector(move || format!("question-option-{ix}-{oi}"))
                            .role(if multiple {
                                Role::CheckBox
                            } else {
                                Role::RadioButton
                            })
                            .aria_label(label.clone())
                            .aria_description(option.description.clone())
                            .aria_toggled(if selected {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .track_focus(&self.option_focus[ix][oi])
                            .tab_stop(multiple || oi == tab_option)
                            .focus_visible(|style| {
                                style.bg(content(0.16)).border_color(content(0.6))
                            })
                            .rounded(px(radius::CONTROL))
                            .px_2()
                            .py_1()
                            .border_1()
                            .border_color(content(if selected { 0.4 } else { 0.12 }))
                            .bg(content(if selected { 0.12 } else { 0.03 }))
                            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.1)))
                            .cursor_pointer()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1().min_w_0().child(label))
                                    .child(div().w(px(14.)).flex_shrink_0().when(selected, |d| {
                                        d.child(icon("check", 13.).text_color(content(1.)))
                                    })),
                            )
                            .when(!option.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(content(0.55))
                                        .child(option.description.clone()),
                                )
                            })
                            .on_key_down(cx.listener(move |this, event, window, cx| {
                                this.option_key(ix, oi, event, window, cx)
                            }))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.choose_option(ix, oi, cx)),
                            )
                            .into_any_element()
                    })
                    .collect();
                div()
                    .role(if item.multiple {
                        Role::Group
                    } else {
                        Role::RadioGroup
                    })
                    .aria_label(item.prompt.clone())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(item.prompt.clone())
                    .children(options)
                    .when(item.allow_custom, |d| {
                        d.child(
                            div()
                                .mt_1()
                                .px_2()
                                .py_1()
                                .rounded(px(radius::CONTROL))
                                .bg(content(0.05))
                                .child(self.fields[ix].clone()),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        let count = self.question_count();
        let ready = self.ready_count(cx);
        let complete = count != 0 && ready == count;
        let submit = if count <= 1 {
            "Send answer".to_owned()
        } else {
            format!("Send {count} answers")
        };
        let title = self.request.title.trim();
        let show_title =
            !title.is_empty() && title != Question::DEFAULT_TITLE && title != self.first_prompt();
        div()
            .id("provider-question")
            .role(Role::Group)
            .aria_label(if show_title {
                title
            } else {
                self.first_prompt()
            })
            .mb_2()
            .p_3()
            .rounded(px(radius::SURFACE))
            .border_1()
            .border_color(content(0.15))
            .bg(content(0.04))
            .text_size(px(13.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.keep_open(cx)),
            )
            .when(show_title, |d| {
                d.child(div().mb_2().text_size(px(14.)).child(title.to_owned()))
            })
            .child(
                div()
                    .id("provider-question-items")
                    .max_h(chat_height)
                    .overflow_y_scroll()
                    .track_scroll(&self.chat_scroll)
                    .reveal_focus()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(items),
            )
            .when(self.optional, |card| {
                let status = match self.request.auto_resolve_at {
                    Some(deadline) => {
                        let remaining = deadline.saturating_sub(vorkspace_core::time::now_ms());
                        if remaining > 60_000 {
                            "Optional question".to_owned()
                        } else {
                            format!(
                                "Continues without an answer in {}s",
                                remaining.div_ceil(1000)
                            )
                        }
                    }
                    None => "Timer paused · The Bot may still finish".to_owned(),
                };
                card.child(
                    div()
                        .mt_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(24.))
                        .text_size(px(11.))
                        .text_color(content(0.6))
                        .child(div().min_w_0().truncate().child(status))
                        .when(self.request.auto_resolve_at.is_some(), |d| {
                            d.child(
                                crate::controls::button(
                                    "question-pause",
                                    "Pause timer for this question",
                                    true,
                                )
                                .debug_selector(|| "question-pause".into())
                                .flex_shrink_0()
                                .cursor_pointer()
                                .rounded(px(radius::CONTROL))
                                .px_2()
                                .py_1()
                                .text_color(content(0.85))
                                .hover(|d| d.bg(content(0.08)))
                                .child("Pause timer")
                                .on_click(cx.listener(|this, _, _, cx| this.keep_open(cx))),
                            )
                        }),
                )
            })
            .child(
                div()
                    .mt_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .id("question-skip")
                            .debug_selector(|| "question-skip".into())
                            .role(Role::Button)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .aria_label(if count > 1 {
                                "Skip all questions"
                            } else {
                                "Skip question"
                            })
                            .px_2()
                            .py_1()
                            .rounded(px(radius::CONTROL))
                            .bg(content(0.06))
                            .child(if count > 1 { "Skip all" } else { "Skip" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.emit(Answered {
                                    id: this.request.id.clone(),
                                    answers: None,
                                })
                            })),
                    )
                    .child(
                        div()
                            .id("question-answer")
                            .debug_selector(|| "question-answer".into())
                            .role(Role::Button)
                            .aria_disabled(!complete)
                            .when(complete, |button| {
                                button.map(vorkspace_ui::theme::tab_reachable)
                            })
                            .aria_label(&submit)
                            .px_2()
                            .py_1()
                            .rounded(px(radius::CONTROL))
                            .bg(content(if complete { 0.95 } else { 0.03 }))
                            .when(complete, |d| {
                                d.cursor_pointer().text_color(vorkspace_ui::fluid::on_ink())
                            })
                            .opacity(if complete { 1. } else { 0.4 })
                            .child(submit)
                            .when(complete, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    cx.emit(Answered {
                                        id: this.request.id.clone(),
                                        answers: Some(this.answers(cx)),
                                    })
                                }))
                            }),
                    )
                    .when(count > 1, |d| {
                        d.child(
                            div()
                                .debug_selector(move || {
                                    format!("question-ready-{ready}-of-{count}")
                                })
                                .text_size(px(12.))
                                .text_color(content(0.68))
                                .child(format!("{ready} of {count} ready")),
                        )
                    })
                    // Keep the footer's size stable when the last answer is
                    // chosen. In a narrow chat the controls can take two rows.
                    .when(count > 1, |d| {
                        d.child(
                            div()
                                .id("question-next")
                                .debug_selector(|| "question-next".into())
                                .role(Role::Button)
                                .map(vorkspace_ui::theme::tab_reachable)
                                .aria_label(if complete {
                                    "Review answers from the first question"
                                } else {
                                    "Go to the first unanswered question"
                                })
                                .w(px(106.))
                                .text_size(px(12.))
                                .text_color(content(0.82))
                                .cursor_pointer()
                                .hover(|s| s.text_color(content(1.)))
                                .child(if complete {
                                    "Review answers"
                                } else {
                                    "Find unanswered"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reveal_question(window, cx)
                                })),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use vorkspace_core::agent::{QuestionItem, QuestionOption};
    use vorkui::VisualTestContext;

    #[test]
    fn identical_form_refresh_preserves_local_answers_and_schema_changes_do_not_match() {
        let cx = &mut vorkui::TestAppContext::new();
        let request = Question {
            id: "same-id".into(),
            title: "Choose coverage".into(),
            auto_resolve_at: None,
            items: vec![QuestionItem {
                id: "release".into(),
                prompt: "Which releases?".into(),
                multiple: false,
                allow_custom: true,
                options: vec![QuestionOption {
                    id: "current".into(),
                    label: "Current".into(),
                    description: "The current release".into(),
                }],
            }],
        };
        let card = cx.new_entity(|cx| QuestionCard::new(request.clone(), cx).in_turn(7));
        card.update(cx, |card, cx| {
            assert_eq!(card.notification_label(), "Choose coverage");
            assert_eq!(card.first_prompt(), "Which releases?");
            assert!(!card.has_draft(cx));
            card.choose_option(0, 0, cx);
            assert!(card.has_draft(cx));
            card.fields[0].update(cx, |field, cx| field.set_text("A custom draft".into(), cx));
            let mut refreshed = request.clone();
            refreshed.auto_resolve_at = Some(vorkspace_core::time::now_ms() + 60_000);
            assert!(card.matches_request(&refreshed, 7));
            card.refresh_question(refreshed, cx);
            assert!(card.optional && card._clock.is_some());
            assert_eq!(card.answers(cx), vec![vec!["A custom draft"]]);
            assert_eq!(card.selected, vec![vec!["Current"]]);
            assert!(
                !card.matches_request(&request, 8),
                "a new turn retires the form"
            );
            let changes: [fn(&mut Question); 10] = [
                |q| q.id.push('2'),
                |q| q.title.push('?'),
                |q| q.items[0].id.push('2'),
                |q| q.items[0].prompt.push('?'),
                |q| q.items[0].multiple = true,
                |q| q.items[0].allow_custom = false,
                |q| q.items[0].options[0].id.push('2'),
                |q| q.items[0].options[0].label.push('2'),
                |q| q.items[0].options[0].description.push('2'),
                |q| q.items.clear(),
            ];
            for change in changes {
                let mut changed = request.clone();
                change(&mut changed);
                assert!(!card.matches_request(&changed, 7), "{changed:?}");
            }
        });
    }

    #[test]
    fn option_only_questions_support_keyboard_selection_and_one_submission() {
        let cx = &mut vorkui::TestAppContext::new();
        let request = Question {
            id: "keyboard".into(),
            title: "Choose release coverage".into(),
            auto_resolve_at: None,
            items: [false, true]
                .into_iter()
                .enumerate()
                .map(|(index, multiple)| QuestionItem {
                    id: format!("item-{index}"),
                    prompt: if multiple { "Platforms" } else { "Release" }.into(),
                    multiple,
                    allow_custom: false,
                    options: ["First", "Second"]
                        .into_iter()
                        .map(|label| QuestionOption {
                            id: label.into(),
                            label: label.into(),
                            description: String::new(),
                        })
                        .collect(),
                })
                .collect(),
        };
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|cx| QuestionCard::new(request, cx))
            })
            .unwrap()
        });
        let replies = Rc::new(RefCell::new(Vec::new()));
        let output = replies.clone();
        let _events = window
            .update(cx, |_, _, cx| {
                cx.subscribe(&cx.entity(), move |_, _, reply: &Answered, _| {
                    output.borrow_mut().push(reply.answers.clone())
                })
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        let key = crate::controls::press_key;
        key(visual, "tab");
        window
            .update(visual, |card, window, _| {
                assert!(card.option_focus[0][0].is_focused(window));
            })
            .unwrap();
        key(visual, "right");
        key(visual, "space");
        window
            .update(visual, |card, window, cx| {
                assert!(card.option_focus[0][1].is_focused(window));
                assert_eq!(card.answers(cx), vec![vec!["Second"], Vec::<&str>::new()]);
            })
            .unwrap();
        key(visual, "tab");
        key(visual, "space");
        key(visual, "tab");
        key(visual, "enter");
        window
            .update(visual, |card, window, cx| {
                assert!(card.option_focus[1][1].is_focused(window));
                assert_eq!(
                    card.answers(cx),
                    vec![vec!["Second"], vec!["First", "Second"]]
                );
            })
            .unwrap();
        assert!(
            replies.borrow().is_empty(),
            "choosing an option must not submit"
        );
        key(visual, "tab"); // Skip.
        key(visual, "tab"); // Submit.
        key(visual, "enter");
        assert_eq!(
            *replies.borrow(),
            vec![Some(vec![
                vec!["Second".to_owned()],
                vec!["First".to_owned(), "Second".to_owned()]
            ])],
            "one key press and release must send exactly one answer"
        );
    }

    #[test]
    fn question_card_requires_answers_and_preserves_multiple_choices_and_custom_text() {
        let cx = &mut vorkui::TestAppContext::new();
        let request = Question {
            id: "r".into(),
            title: "A question".into(),
            auto_resolve_at: None,
            items: vec![
                QuestionItem {
                    id: "one".into(),
                    prompt: "Choose one".into(),
                    multiple: false,
                    allow_custom: true,
                    options: vec![
                        QuestionOption {
                            id: "a".into(),
                            label: "First".into(),
                            description: String::new(),
                        },
                        QuestionOption {
                            id: "b".into(),
                            label: "Second".into(),
                            description: String::new(),
                        },
                    ],
                },
                QuestionItem {
                    id: "many".into(),
                    prompt: "Choose several".into(),
                    multiple: true,
                    allow_custom: true,
                    options: vec![
                        QuestionOption {
                            id: "a".into(),
                            label: "A".into(),
                            description: String::new(),
                        },
                        QuestionOption {
                            id: "b".into(),
                            label: "B".into(),
                            description: String::new(),
                        },
                    ],
                },
            ],
        };
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|cx| QuestionCard::new(request, cx))
            })
            .unwrap()
        });
        let replies = Rc::new(RefCell::new(Vec::new()));
        let output = replies.clone();
        let _events = window
            .update(cx, |_, _, cx| {
                cx.subscribe(&cx.entity(), move |_, _, reply: &Answered, _| {
                    output.borrow_mut().push(reply.answers.clone())
                })
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let submit = visual.debug_bounds("question-answer").unwrap();
        visual.simulate_click(submit.center(), Default::default());
        assert!(
            replies.borrow().is_empty(),
            "an incomplete answer cannot be submitted"
        );
        assert!(visual.debug_bounds("question-ready-0-of-2").is_some());
        let first = visual.debug_bounds("question-option-0-0").unwrap();
        visual.simulate_click(first.center(), Default::default());
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("question-ready-1-of-2").is_some());
        let next = visual.debug_bounds("question-next").unwrap();
        visual.simulate_click(next.center(), Default::default());
        visual.refresh().unwrap();
        window
            .update(visual, |card, window, cx| {
                assert!(card.option_focus[1][0].is_focused(window));
                assert_eq!(card.answers(cx), vec![vec!["First"], vec![]]);
            })
            .unwrap();
        let submit = visual.debug_bounds("question-answer").unwrap();
        visual.simulate_click(submit.center(), Default::default());
        assert!(replies.borrow().is_empty());
        for selector in [
            "question-option-0-1",
            "question-option-1-0",
            "question-option-1-1",
        ] {
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
            visual.refresh().unwrap();
        }
        let review = visual.debug_bounds("question-next").unwrap();
        assert_eq!(next.size, review.size);
        visual.simulate_click(review.center(), Default::default());
        visual.refresh().unwrap();
        window
            .update(visual, |card, window, cx| {
                assert!(card.option_focus[0][1].is_focused(window));
                assert_eq!(card.ready_count(cx), 2);
                assert!(card.item_ready(0, cx));
                assert_eq!(card.answers(cx), vec![vec!["Second"], vec!["A", "B"]]);
                card.fields[0].update(cx, |field, cx| field.set_text("Custom one".into(), cx));
                card.fields[1].update(cx, |field, cx| field.set_text("Custom extra".into(), cx));
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        // A checkbox toggled after typing must retain the extra answer.
        for _ in 0..2 {
            let option = visual.debug_bounds("question-option-1-1").unwrap();
            visual.simulate_click(option.center(), Default::default());
            visual.refresh().unwrap();
        }
        let submit = visual.debug_bounds("question-answer").unwrap();
        visual.simulate_click(submit.center(), Default::default());
        assert_eq!(
            *replies.borrow(),
            vec![Some(vec![
                vec!["Custom one".to_owned()],
                vec!["A".to_owned(), "B".to_owned(), "Custom extra".to_owned()]
            ])]
        );
    }

    fn optional_card(cx: &mut vorkui::TestAppContext) -> vorkui::WindowHandle<QuestionCard> {
        let request = Question {
            id: "r".into(),
            title: "Optional".into(),
            auto_resolve_at: Some(vorkspace_core::time::now_ms() + 600_000),
            items: vec![QuestionItem {
                id: "one".into(),
                prompt: "Choose".into(),
                multiple: false,
                allow_custom: false,
                options: vec![QuestionOption {
                    id: "a".into(),
                    label: "First".into(),
                    description: String::new(),
                }],
            }],
        };
        cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|cx| QuestionCard::new(request, cx))
            })
            .unwrap()
        })
    }

    #[test]
    fn pause_button_stops_the_current_timer_from_the_keyboard_without_answering() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = optional_card(cx);
        let controls = Rc::new(RefCell::new(Vec::new()));
        let _events = window
            .update(cx, |_, _, cx| {
                let paused = controls.clone();
                let answered = controls.clone();
                [
                    cx.subscribe(&cx.entity(), move |_, _, event: &KeptOpen, _| {
                        paused.borrow_mut().push(("paused", event.id.clone()))
                    }),
                    cx.subscribe(&cx.entity(), move |_, _, event: &Answered, _| {
                        answered.borrow_mut().push(("answered", event.id.clone()))
                    }),
                ]
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let key = crate::controls::press_key;
        key(visual, "tab");
        key(visual, "tab");
        assert!(visual.update(|w, _| w.debug_focused("question-pause")));
        assert!(controls.borrow().is_empty());
        key(visual, "enter");
        assert_eq!(*controls.borrow(), [("paused", "r".to_owned())]);
        assert!(visual.debug_bounds("question-pause").is_none());
        window
            .update(visual, |card, _, cx| {
                assert!(card.request.auto_resolve_at.is_none() && card._clock.is_none());
                assert!(!card.has_draft(cx));
            })
            .unwrap();
    }

    #[test]
    fn pressing_an_option_of_an_optional_question_does_not_move_the_card() {
        let cx = &mut vorkui::TestAppContext::new();
        let window = optional_card(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let option = visual.debug_bounds("question-option-0-0").unwrap();
        let submit = visual.debug_bounds("question-answer").unwrap();
        visual.simulate_mouse_down(
            option.center(),
            vorkui::MouseButton::Left,
            Default::default(),
        );
        visual.refresh().unwrap();
        window
            .update(visual, |card, _, _| {
                assert!(card.request.auto_resolve_at.is_none())
            })
            .unwrap();
        assert_eq!(visual.debug_bounds("question-option-0-0"), Some(option));
        assert_eq!(visual.debug_bounds("question-answer"), Some(submit));
    }
}
