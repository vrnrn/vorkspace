//! Habit list, editor, run history and manual controls in Bot settings.
use super::panels::button;
use super::*;
use vorkspace_core::bot::habits::{FileChange, Run, Schedule};
use vorkspace_core::time::now_ms;
use vorkspace_ui::radius;

pub(super) fn save_file_condition(
    store: &Database,
    root: &std::path::Path,
    bot_id: &str,
    habit_id: &str,
    condition: Option<FileChange>,
) -> Result<(), String> {
    let projects = {
        let db = locked(store)?;
        let roster = bot::Roster::load(&db)?;
        roster
            .get(bot_id)
            .ok_or("Bot is no longer available")?
            .projects
            .clone()
    };
    habits::configure_change(root, bot_id, habit_id, condition, &projects)
}

#[derive(Default)]
pub(super) struct HabitUi {
    saving: bool,
    revision: u64,
    error: Option<String>,
    picker_field: Option<&'static str>,
    expanded: HashSet<(String, u64)>,
    change_enabled: bool,
    change_editing: bool,
}

fn duration(ms: u64) -> String {
    let seconds = (ms.saturating_add(500) / 1000).max(1);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds.is_multiple_of(60) {
        format!("{}m", seconds / 60)
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}
fn when(at: u64, now: u64) -> String {
    let Some(at) = chrono::DateTime::from_timestamp_millis(at as i64) else {
        return String::new();
    };
    let at = at.with_timezone(&chrono::Local);
    let today = chrono::DateTime::from_timestamp_millis(now as i64)
        .map(|d| d.with_timezone(&chrono::Local).date_naive());
    if Some(at.date_naive()) == today {
        format!("Today {}", at.format("%H:%M"))
    } else if now.saturating_sub(at.timestamp_millis().max(0) as u64) < 6 * 24 * 60 * 60 * 1000 {
        at.format("%a %H:%M").to_string()
    } else {
        at.format("%b %-d, %H:%M").to_string()
    }
}
fn same_day(a: u64, b: u64) -> bool {
    let day = |at| {
        chrono::DateTime::from_timestamp_millis(at as i64)
            .map(|d| d.with_timezone(&chrono::Local).date_naive())
    };
    day(a).is_some() && day(a) == day(b)
}
/// One row per habit, following HabitsList's today/upcoming/done/later order.
fn grouped_habits(
    habits: &[Habit],
    now: u64,
    running: impl Fn(&Habit) -> Option<u64>,
) -> [Vec<usize>; 3] {
    let mut upcoming = Vec::new();
    let mut done = Vec::new();
    let mut later = Vec::new();
    for (ix, h) in habits.iter().enumerate() {
        let checking = h
            .only_when_changed
            .as_ref()
            .is_none_or(|change| change.blocked.is_none());
        if let Some(since) = running(h) {
            upcoming.push((0, since, ix));
        } else if h.run_requested || h.enabled && checking && h.next_run_at <= now {
            upcoming.push((1, now, ix));
        } else if h.enabled && checking && same_day(h.next_run_at, now) {
            upcoming.push((2, h.next_run_at, ix));
        } else if let Some(last) = h
            .runs
            .first()
            .map(|r| r.at)
            .or(h.last_run_at)
            .filter(|at| same_day(*at, now))
        {
            done.push((last, ix));
        } else {
            later.push((!h.enabled, h.next_run_at, ix));
        }
    }
    upcoming.sort_by_key(|item| (item.0, item.1));
    done.sort_by_key(|item| item.0);
    later.sort_by_key(|item| (item.0, item.1));
    [
        upcoming.into_iter().map(|item| item.2).collect(),
        done.into_iter().map(|item| item.1).collect(),
        later.into_iter().map(|item| item.2).collect(),
    ]
}
fn section(title: &'static str) -> vorkui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .border_t_1()
        .border_color(content(0.1))
        .px_2()
        .pt_3()
        .pb_4()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .px_2()
                .text_size(px(11.))
                .font_weight(vorkui::FontWeight::MEDIUM)
                .text_color(content(0.4))
                .child(title),
        )
}
fn property(label: &'static str, value: impl IntoElement) -> vorkui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_start()
        .gap_2()
        .text_size(px(12.))
        .line_height(px(28.))
        .child(
            div()
                .w(px(80.))
                .flex_shrink_0()
                .text_color(content(0.45))
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(content(0.85))
                .child(value),
        )
}
/// Fixed controls must never be compressed by a large, scrollable draft.
fn habit_field(field: Entity<Input>) -> vorkui::Div {
    div()
        .px_2()
        .py_1()
        .rounded(px(radius::CONTROL))
        .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .overflow_hidden()
        .child(field)
}
fn habit_icon_button(
    id: SharedString,
    label: &'static str,
    glyph: &'static str,
    page: bool,
) -> vorkui::Div {
    crate::controls::icon_button(id, label, true)
        .when(!page, |d| {
            d.opacity(0.)
                .group_hover("bot-habit", |s| s.opacity(1.))
                .focus_visible(|s| s.opacity(1.).bg(content(0.15)))
        })
        .text_color(content(0.5))
        .hover(|s| {
            s.bg(vorkspace_ui::fluid::hover(0.08))
                .text_color(content(1.))
        })
        .child(icon(glyph, 14.))
}
impl Bots {
    pub(super) fn attention_views(&self, id: &str, cx: &App) -> Vec<Entity<Conversation>> {
        self.scheduler
            .running
            .values()
            .filter(|run| run.bot == id && run.view.read(cx).needs_approval())
            .map(|run| run.view.clone())
            .collect()
    }

    fn habit_running_since(&self, habit: &Habit) -> Option<u64> {
        self.scheduler
            .running
            .values()
            .find(|r| r.habit == habit.id && self.active.as_deref() == Some(r.bot.as_str()))
            .map(|r| r.launched)
            .or(habit.running_since)
    }
    fn habit_busy(&self, habit: &Habit) -> bool {
        self.habit_running_since(habit).is_some()
            || habit.run_requested
            || habit.enabled
                && habit.next_run_at <= now_ms()
                && habit
                    .only_when_changed
                    .as_ref()
                    .is_none_or(|change| change.blocked.is_none())
    }
    pub(super) fn habits_settings(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                Self::settings_page_header("Habits").child(
                    button("bot-new-habit", "New habit")
                        .debug_selector(|| "bot-new-habit".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.route = Some(Route::NewHabit);
                            this.clear_habit_fields();
                            cx.notify();
                        })),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .pb_3()
                    .child(self.habits_list(bot, cx)),
            )
            .into_any_element()
    }
    pub(super) fn habits_list(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let groups = grouped_habits(&self.habits, now_ms(), |h| self.habit_running_since(h));
        div().id("bot-habits-list").debug_selector(|| "bot-habits-list".into())
            .size_full().min_w_0().overflow_y_scroll().p_2().flex().flex_col().gap_4()
            .when(self.habits.is_empty(), |d| d.child(
                div().flex_1().min_h(px(160.)).flex()
                    .child(super::panels::empty_state("clock", &format!("Ask {} to put recurring work on a schedule, like a morning digest or a weekly report.", bot.label())))))
            .children(["Up next today", "Done today", "Later"].into_iter().zip(groups).filter(|(_, items)| !items.is_empty()).map(|(title, items)| {
                div().flex_shrink_0().w_full().min_w_0().flex().flex_col().gap_1p5()
                    .child(div().px_2().text_size(px(11.)).text_color(content(0.4)).child(title))
                    .children(items.into_iter().map(|ix| self.habit_row(&self.habits[ix], bot, cx)))
            })).into_any_element()
    }
    fn habit_row(&self, h: &Habit, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let id = h.id.clone();
        let since = self.habit_running_since(h);
        let subtitle = if let Some(since) = since {
            format!("Running now · {}", duration(now_ms().saturating_sub(since)))
        } else if self.habit_busy(h) {
            "Starting…".into()
        } else if let Some(change) = &h.only_when_changed {
            if !h.enabled {
                format!("Paused · {}", h.schedule.label())
            } else if change.blocked.is_some() {
                "Review the last change before retrying".into()
            } else if change.last_error.is_some() {
                format!("File check failed · {}", h.schedule.label())
            } else {
                format!("When changed · {}", h.schedule.label())
            }
        } else if h.enabled {
            h.schedule.label()
        } else {
            format!("Paused · {}", h.schedule.label())
        };
        div()
            .id(SharedString::from(format!("bot-habit-{id}")))
            .debug_selector({
                let id = id.clone();
                move || format!("bot-habit-{id}")
            })
            .group("bot-habit")
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .rounded(px(radius::CONTROL))
            .flex()
            .items_center()
            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
            .child(
                div()
                    .id(SharedString::from(format!("bot-habit-open-{id}")))
                    .role(Role::Button)
                    .aria_label(h.name.clone())
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_2()
                    .py_2()
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(radius::CONTROL))
                            .bg(content(0.06))
                            .child(if since.is_some() {
                                div()
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(rgb(bot.color))
                                    .into_any_element()
                            } else {
                                icon("clock", 14.)
                                    .text_color(content(if h.enabled { 0.6 } else { 0.3 }))
                                    .into_any_element()
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .line_height(px(20.))
                                    .truncate()
                                    .text_color(content(if h.enabled || since.is_some() {
                                        0.85
                                    } else {
                                        0.45
                                    }))
                                    .child(h.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .truncate()
                                    .text_color(content(0.4))
                                    .child(subtitle),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.route = Some(Route::Habit(id.clone()));
                        this.clear_habit_fields();
                        cx.notify();
                    })),
            )
            .child(self.habit_actions(h, false, cx).pr_2())
            .into_any_element()
    }
    fn habit_actions(&self, h: &Habit, page: bool, cx: &mut Context<Self>) -> vorkui::Div {
        let busy = self.habit_busy(h);
        let running = self.habit_running_since(h).is_some();
        let run = h.id.clone();
        let toggle = h.id.clone();
        let remove = h.id.clone();
        let suffix = if page {
            String::new()
        } else {
            format!("-{}", h.id)
        };
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(
                habit_icon_button(
                    SharedString::from(format!("bot-habit-run{suffix}")),
                    if running {
                        "Already running"
                    } else if busy {
                        "Starting"
                    } else if h.only_when_changed.is_some() {
                        "Run now · ignores file condition"
                    } else {
                        "Run now"
                    },
                    "zap",
                    page,
                )
                .debug_selector({
                    let suffix = suffix.clone();
                    move || format!("bot-habit-run{suffix}")
                })
                .tab_stop(!busy)
                .when(busy, |d| {
                    d.opacity(if page { 0.35 } else { 0. }).when(!page, |d| {
                        d.group_hover("bot-habit", |s| s.opacity(0.35))
                            .focus_visible(|s| s.opacity(0.35).bg(content(0.15)))
                    })
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !busy {
                        this.request_habit(&run, cx);
                    }
                })),
            )
            .child(
                habit_icon_button(
                    SharedString::from(format!("bot-habit-toggle{suffix}")),
                    if h.enabled { "Pause" } else { "Resume" },
                    if h.enabled { "pause" } else { "play" },
                    page,
                )
                .debug_selector({
                    let suffix = suffix.clone();
                    move || format!("bot-habit-toggle{suffix}")
                })
                .on_click(cx.listener(move |this, _, _, cx| this.habit_toggle(&toggle, cx))),
            )
            .child(
                habit_icon_button(
                    SharedString::from(format!("bot-habit-delete{suffix}")),
                    "Remove",
                    "trash",
                    page,
                )
                .debug_selector(move || format!("bot-habit-delete{suffix}"))
                .on_click(cx.listener(move |this, _, _, cx| this.remove_habit(&remove, cx))),
            )
    }
    pub(super) fn clear_habit_fields(&mut self) {
        self.fields.retain(|key, _| !key.starts_with("habit-"));
        self.habit_ui.error = None;
        self.habit_ui.change_enabled = false;
        self.habit_ui.change_editing = false;
        self.habit_ui.revision = self.habit_ui.revision.wrapping_add(1);
    }
    pub(super) fn habit_toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(bot) = self.active.clone() else {
            return;
        };
        let root = self.root.clone();
        let target = bot.clone();
        let id = id.to_string();
        self.file_work(
            bot,
            move || habits::toggle(&root, &target, &id, now_ms()),
            cx,
        );
    }
    pub(super) fn habit_page(
        &mut self,
        bot: &Bot,
        id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(id) = id {
            let Some(h) = self.habits.iter().find(|h| h.id == id).cloned() else {
                return div()
                    .size_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.page_header("Habit", cx))
                    .child(
                        div()
                            .p_4()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(if self.files.is_none() && self.error.is_none() {
                                "Loading habit…"
                            } else {
                                "This habit is no longer available."
                            }),
                    )
                    .into_any_element();
            };
            return self.habit_detail(bot, h, cx);
        }
        self.new_habit_page(bot, window, cx)
    }
    fn habit_detail(&mut self, bot: &Bot, h: Habit, cx: &mut Context<Self>) -> AnyElement {
        let since = self.habit_running_since(&h);
        let mut info = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(property(
                if h.only_when_changed.is_some() {
                    "Checks"
                } else {
                    "Runs"
                },
                if h.enabled {
                    h.schedule.label()
                } else {
                    "Paused".into()
                },
            ));
        if since.is_none() && self.habit_busy(&h) {
            info = info.child(property("Next", "Starting…"));
        } else if h.enabled
            && h.only_when_changed
                .as_ref()
                .is_none_or(|change| change.blocked.is_none())
        {
            info = info.child(property(
                if h.only_when_changed.is_some() {
                    "Next check"
                } else {
                    "Next"
                },
                when(h.next_run_at, now_ms()),
            ));
        }
        let condition = self.habit_condition_section(bot, &h, cx);
        let mut history = section("Recent runs");
        if let Some(since) = since {
            history = history.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_2()
                    .py_2()
                    .text_size(px(12.))
                    .child(
                        div()
                            .size(px(8.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(bot.color)),
                    )
                    .child(div().flex_1().min_w_0().child("Running now"))
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(content(0.4))
                            .child(duration(now_ms().saturating_sub(since))),
                    ),
            );
        }
        if h.runs.is_empty() && since.is_none() {
            history = history.child(
                div()
                    .px_2()
                    .py_3()
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child("It hasn't run yet."),
            );
        }
        for run in &h.runs {
            history = history.child(self.habit_run_row(bot, &h, run, cx));
        }
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                self.page_header(&h.name, cx)
                    .child(self.habit_actions(&h, true, cx)),
            )
            .child(
                div()
                    .id("bot-habit-editor")
                    .debug_selector(|| "bot-habit-editor".into())
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(info)
                    .child(condition)
                    .child(
                        section("What it does").child(
                            div()
                                .id("bot-habit-instructions")
                                .debug_selector(|| "bot-habit-instructions".into())
                                .w_full()
                                .min_w_0()
                                .flex_shrink_0()
                                .px_2()
                                .text_size(px(12.))
                                .line_height(px(20.))
                                .text_color(content(0.75))
                                .child(h.instructions.clone()),
                        ),
                    )
                    .child(history),
            )
            .into_any_element()
    }
    fn habit_run_row(&self, bot: &Bot, h: &Habit, run: &Run, cx: &mut Context<Self>) -> AnyElement {
        let key = (h.id.clone(), run.at);
        let expanded = self.habit_ui.expanded.contains(&key);
        let detail = run
            .report
            .as_ref()
            .or(run.error.as_ref())
            .is_some_and(|text| !text.is_empty());
        let (label, color) = match run.outcome.as_str() {
            "posted" => ("Messaged you", rgb(bot.color).into()),
            "quiet" => ("Nothing to report", content(0.25)),
            "missed" => ("Missed", vorkspace_ui::theme::warning()),
            _ => ("Couldn't finish", vorkspace_ui::theme::danger()),
        };
        let time = format!(
            "{}{}",
            when(run.at, now_ms()),
            if run.duration_ms > 0 {
                format!(" · {}", duration(run.duration_ms))
            } else {
                String::new()
            }
        );
        let mut card = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .rounded(px(radius::CONTROL))
            .when(expanded && detail, |d| d.bg(content(0.05)))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "bot-habit-history-{}-{}",
                        h.id, run.at
                    )))
                    .debug_selector({
                        let id = h.id.clone();
                        let at = run.at;
                        move || format!("bot-habit-history-{id}-{at}")
                    })
                    .role(Role::Button)
                    .aria_label(format!("{label}, {time}"))
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .py_2()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2p5()
                    .text_size(px(12.))
                    .when(detail, |d| {
                        d.aria_expanded(expanded)
                            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.05)))
                    })
                    .child(div().size(px(8.)).flex_shrink_0().rounded_full().bg(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(72.))
                            .truncate()
                            .text_color(content(0.85))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(time),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if detail {
                            if !this.habit_ui.expanded.remove(&key) {
                                this.habit_ui.expanded.insert(key.clone());
                            }
                            cx.notify();
                        }
                    })),
            );
        if expanded && detail {
            let mut body = div()
                .id(SharedString::from(format!(
                    "bot-habit-report-{}-{}",
                    h.id, run.at
                )))
                .debug_selector({
                    let id = h.id.clone();
                    let at = run.at;
                    move || format!("bot-habit-report-{id}-{at}")
                })
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .overflow_hidden()
                .pl(px(26.))
                .pr_3()
                .pb_3()
                .text_size(px(12.))
                .line_height(px(20.));
            if let Some(report) = &run.report {
                let source = Some(crate::file_link::Source::bot(
                    bot,
                    bot.projects.first().cloned().unwrap_or_default(),
                ));
                for (ix, row) in vorkspace_model::markdown_model::parse_full(report)
                    .blocks
                    .iter()
                    .flat_map(|b| crate::markdown::rows(&b.block))
                    .enumerate()
                {
                    body = body.child(div().w_full().min_w_0().flex_shrink_0().child(
                        crate::markdown::body_selected(
                            &row,
                            format!("habit-report-{}-{}-{ix}", h.id, run.at).into(),
                            crate::markdown::Tone::Normal,
                            None,
                            &source,
                        ),
                    ));
                }
            } else if let Some(error) = &run.error {
                body = body.child(
                    div()
                        .text_color(vorkspace_ui::theme::danger())
                        .child(error.clone()),
                );
            }
            card = card.child(body);
        }
        card.into_any_element()
    }
    #[cfg(test)]
    pub(crate) fn show_habit_condition_for_capture(&mut self, cx: &mut Context<Self>) {
        self.show_settings_section("habits", cx);
        self.route = Some(Route::NewHabit);
        self.habit_ui.change_enabled = true;
        self.field("habit-name", "Name", "Build review".into(), false, cx);
        self.field(
            "habit-file",
            "Relative file path",
            "build/status.txt".into(),
            false,
            cx,
        );
        let instructions = cx.new_entity(Input::habit_instructions);
        instructions.update(cx, |input, cx| {
            input.set_text(
                "Check the build status. Summarize any failing checks and link to their logs."
                    .into(),
                cx,
            )
        });
        self.fields
            .insert("habit-instructions".into(), instructions);
        cx.notify();
    }

    fn habit_condition_value(&self, cx: &App) -> Result<Option<FileChange>, String> {
        if !self.habit_ui.change_enabled {
            return Ok(None);
        }
        FileChange::new(
            self.value("habit-project", cx),
            self.value("habit-file", cx),
        )
        .map(Some)
    }

    fn habit_condition_fields(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        self.field(
            "habit-project",
            "Folder",
            bot.projects.first().cloned().unwrap_or_default(),
            false,
            cx,
        );
        let file = self.field(
            "habit-file",
            "Relative file path, e.g. build/status.txt",
            String::new(),
            false,
            cx,
        );
        let enabled = self.habit_ui.change_enabled;
        let saving = self.habit_ui.saving;
        let project = self.schedule_picker(
            "habit-project",
            "Folder",
            self.value("habit-project", cx),
            bot.projects
                .iter()
                .map(|path| (path.clone(), path.clone()))
                .collect(),
            cx,
        );
        section("Only when changed")
            .id("bot-habit-condition-fields")
            .debug_selector(|| "bot-habit-condition-fields".into())
            .child(
                button("bot-habit-condition-toggle", "Check a file before running")
                    .debug_selector(|| "bot-habit-condition-toggle".into())
                    .role(Role::CheckBox)
                    .aria_toggled(if enabled { vorkui::Toggled::True } else { vorkui::Toggled::False })
                    .tab_stop(!saving)
                    .aria_disabled(saving)
                    .child(icon(if enabled { "check-hi" } else { "circle" }, 14.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !saving {
                            this.habit_ui.change_enabled = !enabled;
                            this.habit_ui.error = None;
                            cx.notify();
                        }
                    })),
            )
            .when(enabled, |d| d
                .child(property("Folder", project))
                .child(property("File", habit_field(file)))
                .child(div().px_2().text_size(px(11.)).line_height(px(17.)).text_color(content(0.45))
                    .child(if bot.projects.is_empty() {
                        "Add a folder in Settings → Filesystem first."
                    } else {
                        "The first check remembers the file as it is. Later checks run the Habit only if its contents change. Choose a UTF-8 file up to 256 KiB. Hidden paths and symbolic links are excluded."
                    })),
            )
            .into_any_element()
    }

    fn habit_condition_section(
        &mut self,
        bot: &Bot,
        habit: &Habit,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = habit.id.clone();
        let busy = self.habit_busy(habit) || self.habit_ui.saving;
        if self.habit_ui.change_editing {
            if let Some(condition) = &habit.only_when_changed {
                self.field(
                    "habit-project",
                    "Folder",
                    condition.project.clone(),
                    false,
                    cx,
                );
                self.field(
                    "habit-file",
                    "Relative file path",
                    condition.path.clone(),
                    false,
                    cx,
                );
            }
            let fields = self.habit_condition_fields(bot, cx);
            return div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .child(fields)
                .child(
                    div()
                        .px_4()
                        .pb_3()
                        .flex()
                        .gap_2()
                        .child(
                            button("bot-habit-condition-save", "Save condition")
                                .debug_selector(|| "bot-habit-condition-save".into())
                                .tab_stop(!busy)
                                .aria_disabled(busy)
                                .when(busy, |d| d.opacity(0.4))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !busy {
                                        match this.habit_condition_value(cx) {
                                            Ok(condition) => {
                                                this.persist_habit_condition(&id, condition, cx)
                                            }
                                            Err(error) => {
                                                this.habit_ui.error = Some(error);
                                                cx.notify();
                                            }
                                        }
                                    }
                                })),
                        )
                        .child(button("bot-habit-condition-cancel", "Cancel").on_click(
                            cx.listener(|this, _, _, cx| {
                                if !this.habit_ui.saving {
                                    this.clear_habit_fields();
                                    cx.notify();
                                }
                            }),
                        )),
                )
                .when_some(self.habit_ui.error.clone(), |d, error| {
                    d.child(
                        div()
                            .px_4()
                            .pb_3()
                            .text_size(px(12.))
                            .text_color(vorkspace_ui::theme::danger())
                            .child(error),
                    )
                })
                .into_any_element();
        }
        let enabled = habit.only_when_changed.is_some();
        let mut section = section("Only when changed")
            .id("bot-habit-condition")
            .debug_selector(|| "bot-habit-condition".into());
        if let Some(condition) = &habit.only_when_changed {
            section = section
                .child(property("File", condition.path.clone()))
                .child(property("Folder", condition.project.clone()))
                .child(property("Status", condition.status()))
                .child(property("Checked", condition.last_check_at.map(|at| when(at, now_ms())).unwrap_or_else(|| "Not yet".into())))
                .child(property("Baseline", condition.baseline.as_ref().map(|snapshot| format!("{} · {} bytes · {}", when(snapshot.observed_at, now_ms()), snapshot.bytes, &snapshot.digest[..8])).unwrap_or_else(|| "First successful scheduled check".into())))
                .child(property("Activity", format!("{} checks · {} skipped · {} attempts · {} handled", condition.checks, condition.skipped, condition.attempts, condition.handled)))
                .when_some(condition.pending.as_ref(), |d, snapshot| d.child(property("Pending", format!("{} · {} bytes · {}", when(snapshot.observed_at, now_ms()), snapshot.bytes, &snapshot.digest[..8]))))
                .when_some(condition.last_handled_at, |d, at| d.child(property("Handled", when(at, now_ms()))))
                .child(div().px_2().text_size(px(11.)).line_height(px(17.)).text_color(content(0.45))
                    .child("Scheduled checks skip unchanged files and edits Vorkspace can trace to this Habit. Run now bypasses the check and leaves the baseline alone."));
            if let Some(error) = condition.blocked.as_ref().or(condition.last_error.as_ref()) {
                section = section.child(
                    div()
                        .px_2()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(vorkspace_ui::theme::danger())
                        .child(error.clone()),
                );
            }
            if condition.blocked.is_some() {
                let retry = habit.id.clone();
                let can_retry = !busy && habit.enabled;
                section = section
                    .child(div().px_2().text_size(px(11.)).line_height(px(17.)).text_color(content(0.45)).child("Review the latest run before retrying; its actions may already have happened. Retry checks the current file again."))
                    .child(button("bot-habit-change-retry", if habit.enabled { "Retry change" } else { "Resume the Habit to retry" })
                        .debug_selector(|| "bot-habit-change-retry".into())
                        .tab_stop(can_retry).aria_disabled(!can_retry).when(!can_retry, |d| d.opacity(0.4))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if can_retry {
                                let Some(bot) = this.active.clone() else { return; };
                                let root = this.root.clone();
                                let target = bot.clone();
                                let retry = retry.clone();
                                this.file_work(bot, move || habits::retry_change(&root, &target, &retry, now_ms()), cx);
                            }
                        })));
            } else if condition.last_error.is_some() && habit.enabled {
                section = section.child(property("Retry", when(habit.next_run_at, now_ms())));
            }
        } else {
            section = section.child(div().px_2().text_size(px(12.)).line_height(px(18.)).text_color(content(0.5)).child("Runs at every scheduled time. Add a file condition to skip unchanged checks."));
        }
        section
            .child(
                button(
                    "bot-habit-condition-edit",
                    if enabled {
                        "Change condition"
                    } else {
                        "Add file condition"
                    },
                )
                .debug_selector(|| "bot-habit-condition-edit".into())
                .tab_stop(!busy)
                .aria_disabled(busy)
                .when(busy, |d| d.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !busy {
                        this.clear_habit_fields();
                        this.habit_ui.change_enabled = enabled;
                        this.habit_ui.change_editing = true;
                        cx.notify();
                    }
                })),
            )
            .into_any_element()
    }

    fn persist_habit_condition(
        &mut self,
        id: &str,
        condition: Option<FileChange>,
        cx: &mut Context<Self>,
    ) {
        if self.habit_ui.saving {
            return;
        }
        let Some(bot) = self.active.clone() else {
            return;
        };
        let target = bot.clone();
        let habit_id = id.to_string();
        let root = self.root.clone();
        let store = self.store.clone();
        let revision = self.habit_ui.revision;
        self.habit_ui.saving = true;
        self.habit_ui.error = None;
        let work = self.shared_roster.update(cx, |shared, cx| {
            shared.write_file(cx, move || {
                save_file_condition(&store, &root, &target, &habit_id, condition)
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work
                .recv()
                .await
                .unwrap_or_else(|_| Err("Habit condition save was interrupted".into()));
            let _ = this.update(cx, |this, cx| {
                this.habit_ui.saving = false;
                if this.active.as_deref() == Some(&bot) && this.habit_ui.revision == revision {
                    match result {
                        Ok(()) => this.clear_habit_fields(),
                        Err(error) => this.habit_ui.error = Some(error),
                    }
                }
                this.reload_files(&bot, cx);
                this.recheck_habits(cx);
                this.changed(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn new_habit_page(
        &mut self,
        bot: &Bot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let fresh = !self.fields.contains_key("habit-name");
        let name = self.field("habit-name", "Name", String::new(), false, cx);
        let instructions = if let Some(field) = self.fields.get("habit-instructions") {
            field.clone()
        } else {
            let field = cx.new_entity(Input::habit_instructions);
            self.observations
                .push(cx.subscribe(&field, |_, _, _: &input::Changed, cx| cx.notify()));
            self.fields
                .insert("habit-instructions".into(), field.clone());
            field
        };
        if fresh {
            // Views are rendered lazily during prepaint. The chat composer may
            // already have claimed this frame's accessibility focus, so moving
            // focus here would let the new field claim it a second time.
            let manager = cx.weak_entity();
            let focus = name.focus_handle(cx);
            let field_id = name.entity_id();
            let revision = self.habit_ui.revision;
            window.on_next_frame(move |window, cx| {
                let _ = manager.update(cx, |this, cx| {
                    if this.route == Some(Route::NewHabit)
                        && this.habit_ui.revision == revision
                        && this
                            .fields
                            .get("habit-name")
                            .is_some_and(|field| field.entity_id() == field_id)
                    {
                        window.focus(&focus, cx);
                    }
                });
            });
            instructions.update(cx, |f, _| {
                f.set_font_size(12.);
                f.set_line_height(20.);
            });
            for field in [&name, &instructions] {
                self.observations
                    .push(cx.subscribe(field, |this, _, _: &input::Submitted, cx| {
                        this.save_habit(cx)
                    }));
            }
        }
        for (key, text) in [
            ("habit-kind", "daily"),
            ("habit-time", "09:00"),
            ("habit-minute", "0"),
            ("habit-weekday", "1"),
        ] {
            self.field(key, key, text.into(), false, cx);
        }
        let ready = !self.habit_ui.saving
            && !self.value("habit-name", cx).trim().is_empty()
            && !self.value("habit-instructions", cx).trim().is_empty()
            && (!self.habit_ui.change_enabled || !self.value("habit-file", cx).trim().is_empty());
        let condition = self.habit_condition_fields(bot, cx);
        let next = self
            .habit_schedule(cx)
            .next(now_ms())
            .map(|at| when(at, now_ms()))
            .unwrap_or_else(|_| "Choose a valid time (HH:MM)".into());
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                self.page_header("New habit", cx).child(
                    button(
                        "bot-habit-save",
                        if self.habit_ui.saving {
                            "Creating…"
                        } else {
                            "Create"
                        },
                    )
                    .debug_selector(|| "bot-habit-save".into())
                    .flex_shrink_0()
                    .h(px(24.))
                    .py_0()
                    .px_2()
                    .bg(content(0.1))
                    .when(!ready, |d| d.opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if ready {
                            this.save_habit(cx);
                        }
                    })),
                ),
            )
            .child(
                div()
                    .id("bot-habit-editor")
                    .debug_selector(|| "bot-habit-editor".into())
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("bot-habit-name-field")
                            .debug_selector(|| "bot-habit-name-field".into())
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .px_2()
                            .pt_3()
                            .child(
                                habit_field(name)
                                    .h(px(32.))
                                    .py_1p5()
                                    .font_weight(vorkui::FontWeight::MEDIUM),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .px_4()
                            .py_3()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(property(
                                if self.habit_ui.change_enabled {
                                    "Checks"
                                } else {
                                    "Runs"
                                },
                                self.schedule_controls(cx),
                            ))
                            .child(property(
                                if self.habit_ui.change_enabled {
                                    "Next check"
                                } else {
                                    "Next"
                                },
                                next,
                            )),
                    )
                    .child(condition)
                    .child(
                        section("What it does")
                            .child(
                                div()
                                    .id("bot-habit-prompt-field")
                                    .debug_selector(|| "bot-habit-prompt-field".into())
                                    .w_full()
                                    .min_w_0()
                                    .flex_shrink_0()
                                    .child(habit_field(instructions)),
                            )
                            .when_some(self.habit_ui.error.clone(), |d, error| {
                                d.child(
                                    div()
                                        .px_2()
                                        .pt_2()
                                        .text_size(px(12.))
                                        .text_color(vorkspace_ui::theme::danger())
                                        .child(error),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
    fn habit_schedule(&self, cx: &App) -> Schedule {
        Schedule {
            schedule_kind: self.value("habit-kind", cx),
            time: self.value("habit-time", cx).trim().into(),
            minute: self.value("habit-minute", cx).parse().unwrap_or(60),
            day_of_week: self.value("habit-weekday", cx).parse().unwrap_or(7),
        }
    }
    fn schedule_picker(
        &self,
        field: &'static str,
        label: &'static str,
        current: String,
        choices: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = choices
            .iter()
            .find(|(value, _)| value == &current)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| current.clone());
        let anchor = AnchorSlot::default();
        let focus = self.fields[field].focus_handle(cx);
        let keyboard_choices = choices.clone();
        let keyboard_anchor = anchor.clone();
        let expanded = self.picker.is_some() && self.habit_ui.picker_field == Some(field);
        div()
            .id(field)
            .debug_selector(move || format!("bot-{field}-picker"))
            .role(Role::ComboBox)
            .aria_label(format!("{label}: {selected}"))
            .aria_expanded(expanded)
            .track_focus(&focus)
            .tab_index(0)
            .relative()
            .h(px(28.))
            .max_w_full()
            .flex_shrink_0()
            .px_2()
            .rounded(px(radius::CONTROL))
            .bg(content(0.1))
            .hover(|s| s.bg(vorkspace_ui::fluid::hover(0.14)))
            .flex()
            .items_center()
            .gap_1()
            .text_size(px(12.))
            .line_height(px(16.))
            .child(anchor.probe())
            .child(div().min_w_0().truncate().child(selected))
            .child(icon("chevron-down", 12.))
            .on_key_down(
                cx.listener(move |this, event: &vorkui::KeyDownEvent, window, cx| {
                    if matches!(
                        event.keystroke.key.as_str(),
                        "enter" | "space" | "down" | "up"
                    ) {
                        this.open_schedule_picker(
                            field,
                            label,
                            keyboard_choices.clone(),
                            keyboard_anchor.clone(),
                            window,
                            cx,
                        );
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.fields[field].focus_handle(cx), cx);
                this.open_schedule_picker(
                    field,
                    label,
                    choices.clone(),
                    anchor.clone(),
                    window,
                    cx,
                );
            }))
            .into_any_element()
    }
    fn open_schedule_picker(
        &mut self,
        field: &'static str,
        label: &'static str,
        choices: Vec<(String, String)>,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.value(field, cx);
        let items = choices
            .into_iter()
            .map(|(value, label)| {
                crate::popover::MenuAction::new(value.clone(), label)
                    .checked(value == current)
                    .into()
            })
            .collect();
        let menu = cx.new_entity(|cx| {
            Menu::new(label, items, window, cx)
                .width(240.)
                .select_value(&current)
        });
        let picked = cx.subscribe(&menu, move |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(value, _) = event
                && let Some(input) = this.fields.get(field)
            {
                input.update(cx, |input, cx| input.set_text(value.to_string(), cx));
            }
            this.picker = None;
            this.habit_ui.picker_field = None;
            cx.notify();
        });
        self.habit_ui.picker_field = Some(field);
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(anchor),
            width: 240.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    fn schedule_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let kind = self.value("habit-kind", cx);
        let choices = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(value, label)| (value.to_string(), label.to_string()))
                .collect()
        };
        let days = [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ];
        div()
            .id("bot-habit-schedule")
            .debug_selector(|| "bot-habit-schedule".into())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .py_0p5()
            .child(self.schedule_picker(
                "habit-kind",
                "Repeats",
                kind.clone(),
                choices(&[
                    ("daily", "Daily"),
                    ("weekdays", "Weekdays"),
                    ("weekly", "Weekly"),
                    ("hourly", "Hourly"),
                ]),
                cx,
            ))
            .when(kind == "weekly", |d| {
                d.child(div().text_color(content(0.45)).child("on")).child(
                    self.schedule_picker(
                        "habit-weekday",
                        "Day",
                        self.value("habit-weekday", cx),
                        days.into_iter()
                            .enumerate()
                            .map(|(ix, label)| (ix.to_string(), label.into()))
                            .collect(),
                        cx,
                    ),
                )
            })
            .child(div().text_color(content(0.45)).child("at"))
            .when(kind == "hourly", |d| {
                d.child(
                    self.schedule_picker(
                        "habit-minute",
                        "Minute",
                        self.value("habit-minute", cx),
                        [0, 15, 30, 45]
                            .into_iter()
                            .map(|minute| (minute.to_string(), format!(":{minute:02}")))
                            .collect(),
                        cx,
                    ),
                )
            })
            .when(kind != "hourly", |d| {
                d.child(
                    habit_field(self.fields["habit-time"].clone())
                        .w(px(84.))
                        .h(px(28.))
                        .bg(content(0.1)),
                )
            })
            .into_any_element()
    }
    fn save_habit(&mut self, cx: &mut Context<Self>) {
        if self.habit_ui.saving || self.route != Some(Route::NewHabit) {
            return;
        }
        let Some(bot) = self.active.clone() else {
            return;
        };
        let name = self.value("habit-name", cx);
        let instructions = self.value("habit-instructions", cx);
        let habit = match Habit::new(name, instructions, self.habit_schedule(cx), now_ms())
            .and_then(|mut habit| {
                habit.only_when_changed = self.habit_condition_value(cx)?;
                Ok(habit)
            }) {
            Ok(h) => h,
            Err(error) => {
                self.habit_ui.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.habit_ui.saving = true;
        self.habit_ui.error = None;
        let root = self.root.clone();
        let target = bot.clone();
        let revision = self.habit_ui.revision;
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            if let Some(condition) = &habit.only_when_changed {
                let db = locked(&store)?;
                let roster = bot::Roster::load(&db)?;
                condition.assigned_project(
                    &roster
                        .get(&target)
                        .ok_or("Bot is no longer available")?
                        .projects,
                )?;
            }
            habits::add(&root, &target, habit)
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.habit_ui.saving = false;
                match result {
                    Ok(_) => {
                        this.reload_files(&bot, cx);
                        this.recheck_habits(cx);
                        if this.active.as_deref() == Some(&bot)
                            && this.route == Some(Route::NewHabit)
                            && this.habit_ui.revision == revision
                        {
                            this.route = None;
                            this.clear_habit_fields();
                        }
                    }
                    Err(error) => {
                        if this.active.as_deref() == Some(&bot)
                            && this.habit_ui.revision == revision
                        {
                            this.habit_ui.error = Some(error);
                        }
                    }
                }
                this.changed(cx);
            });
        })
        .detach();
        cx.notify();
    }
    fn request_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .habits
            .iter()
            .find(|h| h.id == id)
            .is_none_or(|h| self.habit_busy(h))
        {
            return;
        }
        let Some(bot) = self.active.clone() else {
            return;
        };
        let root = self.root.clone();
        let target = bot.clone();
        let id = id.to_string();
        if let Some(h) = self.habits.iter_mut().find(|h| h.id == id) {
            h.run_requested = true;
        }
        let work = cx
            .background_executor()
            .spawn(async move { habits::request_run(&root, &target, &id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.error = Some(error);
                }
                this.reload_files(&bot, cx);
                this.recheck_habits(cx);
                this.changed(cx);
            });
        })
        .detach();
        cx.notify();
    }
    fn remove_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(bot) = self.active.clone() else {
            return;
        };
        let root = self.root.clone();
        let target = bot.clone();
        let id = id.to_string();
        let removed = id.clone();
        let work = cx
            .background_executor()
            .spawn(async move { habits::remove(&root, &target, &id) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => {
                        this.reload_files(&bot, cx);
                        this.recheck_habits(cx);
                        if this.active.as_deref() == Some(&bot)
                            && this.route == Some(Route::Habit(removed.clone()))
                        {
                            this.route = None;
                            this.clear_habit_fields();
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                this.changed(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    // Hover-only actions must also paint when reached without moving the mouse.
    #[test]
    fn habit_action_is_visible_for_keyboard_focus_and_activates_once() {
        let cx = &mut vorkui::TestAppContext::new();
        struct Action {
            clicks: usize,
        }
        impl Render for Action {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(
                    habit_icon_button("keyboard-habit".into(), "Pause", "pause", false)
                        .debug_selector(|| "keyboard-habit".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clicks += 1;
                            cx.notify();
                        })),
                )
            }
        }
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new_entity(|_| Action { clicks: 0 })
            })
            .unwrap()
        });
        let visual = &mut vorkui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let before = visual.debug_bounds("keyboard-habit").unwrap();
        window
            .update(visual, |_, window, cx| window.focus_next(cx))
            .unwrap();
        visual.run_until_parked();
        visual.simulate_keystrokes("right");
        visual.refresh().unwrap();
        assert_eq!(visual.debug_bounds("keyboard-habit").unwrap(), before);
        visual.update(|window, _| {
            assert!(
                window
                    .painted_quads()
                    .iter()
                    .any(|q| q.background == vorkui::Background::from(content(0.15))),
                "focus paints the action even without row hover"
            );
        });
        crate::controls::press_key(visual, "space");
        window
            .update(visual, |view, _, _| assert_eq!(view.clicks, 1))
            .unwrap();
    }

    #[test]
    fn habits_list_groups_today_with_running_first_and_paused_last() {
        let at = |day, hour| {
            chrono::Local
                .with_ymd_and_hms(2026, 10, day, hour, 0, 0)
                .single()
                .unwrap()
                .timestamp_millis() as u64
        };
        let now = at(12, 12);
        let make = |name: &str, next_run_at| {
            let mut h = Habit::new(
                name.into(),
                "Check updates".into(),
                Schedule::default(),
                now,
            )
            .unwrap();
            h.id = name.into();
            h.next_run_at = next_run_at;
            h
        };
        let mut morning = make("Morning", at(13, 9));
        morning.last_run_at = Some(at(12, 8));
        let mut paused = make("Paused", at(13, 7));
        paused.enabled = false;
        let mut starting = make("Starting", at(13, 9));
        starting.run_requested = true;
        let habits = [
            make("Weekly", at(16, 9)),
            make("Evening", at(12, 18)),
            morning,
            paused,
            starting,
            make("Running", at(13, 9)),
        ];
        assert_eq!(
            grouped_habits(&habits, now, |h| (h.id == "Running").then_some(at(12, 11))),
            [vec![5, 4, 1], vec![2], vec![0, 3]]
        );
    }

    #[test]
    fn a_habit_that_ran_and_is_due_again_today_is_only_upcoming() {
        let now = chrono::Local
            .with_ymd_and_hms(2026, 10, 12, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp_millis() as u64;
        let mut h = Habit::new(
            "Hourly".into(),
            "Check builds".into(),
            Schedule {
                schedule_kind: "hourly".into(),
                ..Default::default()
            },
            now,
        )
        .unwrap();
        h.last_run_at = Some(now - 60_000);
        assert_eq!(
            grouped_habits(&[h], now, |_| None),
            [vec![0], vec![], vec![]]
        );
        assert_eq!(duration(72_000), "1m 12s");
        assert_eq!(duration(60_000), "1m");
    }
}
