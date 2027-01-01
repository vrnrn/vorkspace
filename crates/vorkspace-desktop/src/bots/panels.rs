use vorkspace_ui::radius;
mod overview;
mod settings_modal;
use super::*;
use crate::{
    pickers::{ModelList, ModelPicked},
    popover::{MenuAction, MenuItem, MenuStyle, Side},
};
use vorkui::{Div, FontWeight};
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SettingsSection {
    General,
    Soul,
    Memory,
    Habits,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Route {
    Habit(String),
    NewHabit,
}
impl Route {
    pub(super) fn key(&self) -> String {
        match self {
            Self::Habit(id) => format!("habit:{id}"),
            Self::NewHabit => "new-habit".into(),
        }
    }
}
pub(super) struct OpenPicker {
    pub(super) menu: Entity<Menu>,
    pub(super) anchor: Anchor,
    pub(super) width: f32,
    pub(super) align: crate::popover::Align,
    pub(super) _events: Vec<Subscription>,
}
pub(super) use crate::controls::bot_button as button;
fn setting(label: &str, description: Option<&str>, control: AnyElement) -> Div {
    div()
        .min_h(px(48.))
        .flex()
        .items_center()
        .gap_4()
        .px_3()
        .py_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(content(0.9))
                        .child(label.to_string()),
                )
                .when_some(description, |d, text| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(20.))
                            .text_color(content(0.4))
                            .child(text.to_string()),
                    )
                }),
        )
        .child(
            div()
                .w(px(224.))
                .max_w(vorkui::relative(0.6))
                .min_w_0()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_end()
                .pr_1p5()
                .text_size(px(12.))
                .text_color(content(0.85))
                .child(control),
        )
}
fn heading(title: &str, description: Option<&str>) -> Div {
    div()
        .pt_7()
        .pb_2()
        .px_1()
        .text_size(px(12.))
        .text_color(content(0.7))
        .font_weight(FontWeight::MEDIUM)
        .child(title.to_string())
        .when_some(description, |d, text| {
            d.child(
                div()
                    .line_height(px(20.))
                    .text_color(content(0.4))
                    .font_weight(FontWeight::NORMAL)
                    .child(text.to_string()),
            )
        })
}
fn card() -> Div {
    div()
        .rounded(px(radius::SURFACE))
        .border_1()
        .border_color(content(0.04))
        .overflow_hidden()
        .bg(content(0.02))
        .flex()
        .flex_col()
}
/// botPanelParts' EmptyState: an icon over a short, centred note.
pub(super) fn empty_state(glyph: &'static str, message: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .px_6()
        .py_10()
        .text_center()
        .child(icon(glyph, 18.).text_color(content(0.55)))
        .child(
            div()
                .max_w(px(288.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.55))
                .child(message.to_string()),
        )
        .into_any_element()
}
struct LookChanged {
    bot: Bot,
}
struct LookEditor {
    bot: Bot,
    editing_color: bool,
    custom: Entity<crate::color_picker::ColorPicker>,
    focus: vorkui::FocusHandle,
    _events: Vec<Subscription>,
}
impl EventEmitter<LookChanged> for LookEditor {}
impl LookEditor {
    fn new(bot: Bot, cx: &mut Context<Self>) -> Self {
        let custom = cx.new_entity(|cx| crate::color_picker::ColorPicker::new(bot.color, cx));
        let events = vec![cx.subscribe(
            &custom,
            |this, _, event: &crate::color_picker::Picked, cx| {
                this.bot.color = event.0;
                this.publish(cx);
            },
        )];
        Self {
            bot,
            custom,
            editing_color: false,
            focus: cx.focus_handle(),
            _events: events,
        }
    }

    fn publish(&self, cx: &mut Context<Self>) {
        cx.emit(LookChanged {
            bot: self.bot.clone(),
        });
        cx.notify();
    }

    /// Every body, previewed as this Bot wearing it.
    fn shape_section(&self, prefix: &'static str, cx: &mut Context<Self>) -> AnyElement {
        const SHAPE_LABELS: [(&str, &str); 8] = [
            ("squircle", "Squircle"),
            ("circle", "Circle"),
            ("rounded", "Rounded"),
            ("pill", "Capsule"),
            ("hex", "Hexagon"),
            ("octagon", "Octagon"),
            ("ghost", "Ghost"),
            ("tv", "Screen"),
        ];
        let current = self.bot.badge_shape();
        div()
            .px_1()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.75))
                    .child("Shape"),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{prefix}-shape-dropdown")))
                    .debug_selector(|| "bot-shape-options".into())
                    .role(Role::TabList)
                    .aria_label("Shape")
                    .flex()
                    .gap_1()
                    .children(SHAPE_LABELS.iter().map(|&(shape_id, label)| {
                        let selected = current == shape_id;
                        let mut look = crate::avatar::BotLookConfig::from_bot(&self.bot);
                        look.shape = shape_id;
                        div()
                            .id(SharedString::from(format!("{prefix}-shape-{shape_id}")))
                            .debug_selector(move || format!("bot-shape-{shape_id}"))
                            .role(Role::RadioButton)
                            .aria_label(label)
                            .aria_selected(selected)
                            .map(vorkspace_ui::theme::tab_reachable)
                            .h(px(40.))
                            .flex_1()
                            .min_w_0()
                            .rounded(px(radius::CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |d| {
                                d.bg(content(0.1)).border_1().border_color(content(0.2))
                            })
                            .hover(|d| d.bg(vorkspace_ui::fluid::hover(0.06)))
                            .cursor_pointer()
                            .child(crate::avatar::avatar_with_look(look, "idle", 24.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.bot.shape = shape_id.into();
                                this.publish(cx);
                            }))
                    })),
            )
            .into_any_element()
    }
}

impl vorkui::Render for LookEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const COLOR_NAMES: [&str; 10] = [
            "Blue",
            "Coral",
            "Yellow",
            "Green",
            "Pink",
            "Purple",
            "Teal",
            "Orange",
            "Indigo",
            "Off-white",
        ];
        div()
            .id("bot-settings-look-picker")
            .debug_selector(|| "bot-settings-look-picker".into())
            .role(Role::Dialog)
            .aria_label("Mascot and color")
            .track_focus(&self.focus)
            .p_3()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.shape_section("settings-bot", cx))
            .child(
                div()
                    .px_1()
                    .text_size(px(12.))
                    .text_color(content(0.75))
                    .child("Color"),
            )
            .child(
                div()
                    .id("bot-color-options")
                    .role(Role::Group)
                    .aria_label("Color")
                    .px_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(
                        bot::COLORS_BOT
                            .into_iter()
                            .chain([bot::COLOR_CHIEF])
                            .zip(COLOR_NAMES)
                            .enumerate()
                            .map(|(index, (color, name))| {
                                div()
                                    .id(("settings-color", index))
                                    .debug_selector(move || format!("bot-color-{index}"))
                                    .role(Role::RadioButton)
                                    .map(vorkspace_ui::theme::tab_reachable)
                                    .aria_label(name)
                                    .aria_selected(self.bot.color == color)
                                    .size(px(26.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .when(self.bot.color == color, |d| {
                                        d.border_2().border_color(content(0.8))
                                    })
                                    .child(avatar::color_swatch(color, 20.))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bot.color = color;
                                        this.custom
                                            .update(cx, |picker, cx| picker.set_color(color, cx));
                                        this.publish(cx);
                                    }))
                            }),
                    ),
            )
            .child(
                icon_button("settings-bot-color-button", "Custom color", "palette")
                    .debug_selector(|| "settings-bot-color-button".into())
                    .aria_expanded(self.editing_color)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing_color = !this.editing_color;
                        cx.notify();
                    })),
            )
            .when(self.editing_color, |d| d.child(self.custom.clone()))
    }
}

impl Bots {
    pub(super) fn open_settings_look(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.settings_bot(id).cloned() else {
            return;
        };
        let editor = cx.new_entity(|cx| LookEditor::new(bot, cx));
        let focus = editor.read(cx).focus.clone();
        let changed = cx.subscribe(&editor, |this, _, event: &LookChanged, cx| {
            this.edit_settings_bot(
                &event.bot.id,
                |bot| {
                    bot.shape.clone_from(&event.bot.shape);
                    bot.color = event.bot.color;
                },
                cx,
            );
        });
        let menu = cx.new_entity(|cx| {
            Menu::new(
                "Mascot and color",
                vec![MenuItem::Custom(editor.into(), focus)],
                window,
                cx,
            )
            .width(360.)
        });
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        let anchor = Anchor::Slot(self.settings_anchor.clone());
        self.picker = Some(OpenPicker {
            menu,
            anchor,
            width: 360.,
            align: crate::popover::Align::Center,
            _events: vec![changed, closed],
        });
        cx.notify();
    }
    pub(super) fn field(
        &mut self,
        key: &str,
        label: &str,
        text: String,
        multi: bool,
        cx: &mut Context<Self>,
    ) -> Entity<Input> {
        if let Some(field) = self.fields.get(key) {
            return field.clone();
        }
        let label = label.to_string();
        let field = cx.new_entity(|cx| {
            let mut f = if multi {
                Input::markdown_editor(&label, cx)
            } else if key == "memory-fact" || key.starts_with("memory-edit:") {
                Input::memory_fact(&label, cx)
            } else {
                Input::field(label.clone(), label.clone(), content(0.35), cx)
            };
            f.set_font_size(if key == "memory-fact" || key.starts_with("memory-edit:") {
                12.
            } else {
                13.
            });
            f.set_placeholder(label, cx);
            if key == "bot-name" {
                f.set_max_chars(40);
            } else if key == "bot-specialty" {
                f.set_max_chars(bot::chief::SPECIALTY_CHARS);
            }
            f.set_text(text, cx);
            f
        });
        let key_owned = key.to_string();
        self.observations.push(
            cx.subscribe(&field, move |this, input, _: &input::Changed, cx| {
                if this
                    .fields
                    .get(&key_owned)
                    .is_none_or(|current| current.entity_id() != input.entity_id())
                {
                    return;
                }
                if matches!(key_owned.as_str(), "bot-name" | "bot-specialty") {
                    let text = input.read(cx).content.clone();
                    if let Some(id) = this
                        .creation
                        .as_ref()
                        .map(|draft| draft.bot.id.clone())
                        .or(this.active.clone())
                    {
                        this.edit_settings_bot(
                            &id,
                            |bot| {
                                if key_owned == "bot-name" {
                                    bot.name = text.trim().chars().take(40).collect();
                                } else {
                                    bot.specialty = bot::chief::specialty(&text);
                                }
                            },
                            cx,
                        );
                    }
                }
                cx.notify();
            }),
        );
        self.fields.insert(key.into(), field.clone());
        field
    }
    pub(super) fn value(&self, key: &str, cx: &App) -> String {
        self.fields
            .get(key)
            .map(|f| f.read(cx).content.to_string())
            .unwrap_or_default()
    }
}
