//! Capability-checked app actions used by Bot provider subprocesses.
use super::*;
use crate::conversation::turn_driver;
use serde_json::{Value, json};
use vorkspace_core::bot::{api::text, bridge::Call, files, memory};
use vorkspace_core::store::AppCommandAdmission;
use vorkspace_core::time::now_ms;

type TurnView = (vorkui::EntityId, u64);

enum Effect {
    None,
    Files,
    Habits,
    Groups(String),
}

fn id(v: &Value, key: &str) -> Result<i64, String> {
    vorkspace_core::session::id(&v[key]).ok_or_else(|| format!("Provide {key}"))
}

fn finish_app_call(
    executor: &vorkui::BackgroundExecutor,
    store: &Database,
    call: Call,
    result: Result<Value, String>,
) {
    if bot::api::is_read_only(&call.action) {
        let _ = call.reply.send(result);
        return;
    }
    let store = store.clone();
    executor
        .spawn(async move {
            let saved = locked(&store).and_then(|db| {
                db.finish_app_command(
                    call.session,
                    &call.request_id,
                    &call.action,
                    &call.input,
                    &result,
                )
            });
            let _ = call.reply.send(saved.and(result));
        })
        .detach();
}

impl Bots {
    pub(super) fn finish_call(
        &mut self,
        call: Call,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        finish_app_call(cx.background_executor(), &self.store, call, result);
    }

    fn publish_output(&mut self, bot: String, call: Call, cx: &mut Context<Self>) {
        let reply = call.reply.clone();
        let saved = self
            .shared_roster
            .update(cx, |shared, cx| shared.publish_output(bot, call, cx));
        // SharedRoster publishes committed cards and document events before replying.
        cx.spawn(async move |_, _| {
            let result = saved.recv().await.unwrap_or_else(|_| {
                Err("Bot output save interrupted. Check the request ID before retrying.".into())
            });
            let _ = reply.send(result);
        })
        .detach();
    }

    fn read_document(&self, bot: &str, view: TurnView, call: Call, cx: &mut Context<Self>) {
        let Some(source) = call.input["id"]
            .as_str()
            .and_then(|id| self.document_for_pane(bot, id, cx))
        else {
            let _ = call.reply.send(Err("Document not found".into()));
            return;
        };
        let work = cx.background_executor().spawn(async move {
            let result = locked(&source.store)
                .and_then(|db| db.bot_document_body(&source.bot, &source.document));
            (source, result)
        });
        cx.spawn(async move |this, cx| {
            let (source, body) = work.await;
            let result = this
                .update(cx, |this, cx| {
                    this.matching_operator(&call, &source.bot, view, cx)?;
                    if !this.documents(&source.bot, cx).contains(&source.document) {
                        return Err("Document changed or was removed".to_string());
                    }
                    let mut result = json!(source.document);
                    result["body"] = Value::String(body?);
                    Ok(result)
                })
                .unwrap_or_else(|_| Err("Bot is unavailable".into()));
            let _ = call.reply.send(result);
        })
        .detach();
    }

    fn call_work(
        &mut self,
        call: Call,
        bot_id: String,
        view: TurnView,
        work: impl FnOnce(&Call, &str, &Database) -> Result<(Value, Effect), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let admitted = this
                .update(cx, |this, cx| {
                    this.matching_operator(&call, &bot_id, view, cx).map(drop)
                })
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            if let Err(error) = admitted {
                finish_app_call(cx.background_executor(), &store, call, Err(error));
                return;
            }
            let work_store = store.clone();
            let (call, bot_id, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = work(&call, &bot_id, &work_store);
                    (call, bot_id, result)
                })
                .await;
            let result = if bot::api::is_read_only(&call.action) {
                let current = this
                    .update(cx, |this, cx| {
                        this.matching_operator(&call, &bot_id, view, cx).map(drop)
                    })
                    .map_err(|error| error.to_string())
                    .and_then(|result| result);
                current.and(result.map(|(value, _)| value))
            } else {
                // The admitted effect may already have committed. Settle its
                // actual result even if its turn or view has since closed.
                result.map(|(value, effect)| {
                    let _ = this.update(cx, |this, cx| match effect {
                        Effect::None => (),
                        Effect::Files => this.reload_files(&bot_id, cx),
                        Effect::Habits => {
                            this.reload_files(&bot_id, cx);
                            this.recheck_habits(cx);
                        }
                        Effect::Groups(project) => this.owner.apply_groups(project, cx),
                    });
                    value
                })
            };
            finish_app_call(cx.background_executor(), &store, call, result);
        })
        .detach();
    }
    pub(crate) fn app_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.app_call_owner(&call, cx).and_then(|bot| {
            let source = self.operator_view(&call, cx)?;
            Ok((
                bot.id.clone(),
                (source.entity_id(), source.read(cx).submission_generation),
            ))
        });
        let (bot_id, view) = match owner {
            Ok(owner) => owner,
            Err(error) => {
                let _ = call.reply.send(Err(error));
                return;
            }
        };
        let store = self.store.clone();
        let admission_store = store.clone();
        let work = cx.background_executor().spawn(async move {
            let admission = Self::admit_app_call(&admission_store, &call);
            (call, admission)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (call, admission) = work.await;
            let admission = match admission {
                Ok(admission) => admission,
                Err(error) => {
                    let _ = call.reply.send(Err(error));
                    return;
                }
            };
            let admitted = matches!(&admission, AppCommandAdmission::Admitted);
            let mut pending = Some(call);
            let _ = this.update_in(cx, |this, window, cx| {
                let mut call = pending.take().expect("undispatched app call");
                // Admission can wait for a runner write. Re-check the exact
                // turn, access and current roster before dispatch or reply.
                let owner = this.matching_operator(&call, &bot_id, view, cx);
                match admission {
                    AppCommandAdmission::Admitted => match owner {
                        Ok(bot) => {
                            let bot = bot.clone();
                            this.dispatch_app_call(call, bot, view, window, cx);
                        }
                        Err(error) => this.finish_call(call, Err(error), cx),
                    },
                    AppCommandAdmission::Completed(result) => {
                        // Admission verified the original input fingerprint. A newer revision of
                        // the same document must never replace the reply to this exact request.
                        let result = owner.and_then(|_| {
                            let mut result = result?;
                            if call.action == "artifacts.write" {
                                result["body"] = call.input["body"].take();
                            }
                            Ok(result)
                        });
                        let _ = call.reply.send(result);
                    }
                }
            });
            if let Some(call) = pending {
                let result = Err("Bot workspace is unavailable".into());
                if admitted {
                    finish_app_call(cx.background_executor(), &store, call, result);
                } else {
                    let _ = call.reply.send(result);
                }
            }
        })
        .detach();
    }

    fn dispatch_app_call(
        &mut self,
        call: Call,
        bot: Bot,
        view: TurnView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match call.action.as_str() {
            "artifacts.write" | "chat.card" => {
                self.publish_output(bot.id, call, cx);
                return;
            }
            "artifacts.read" => {
                self.read_document(&bot.id, view, call, cx);
                return;
            }
            "bots.send" => {
                self.send_peer(call, &bot, cx);
                return;
            }
            "bots.list" => {
                let result = self.list_peers(&bot.id, cx);
                self.finish_call(call, Ok(result), cx);
                return;
            }
            _ => {}
        }
        let project =
            if call.action.starts_with("workspace.") || call.action.starts_with("folders.") {
                match bot.project(call.input.get("project").and_then(Value::as_str)) {
                    Ok(p) => p,
                    Err(e) => {
                        self.finish_call(call, Err(e), cx);
                        return;
                    }
                }
            } else {
                String::new()
            };
        if call.action.starts_with("workspace.") {
            let owner = self.owner.clone();
            let store = self.store.clone();
            let manager = cx.entity().downgrade();
            let handle = window.window_handle();
            let app: &mut App = cx;
            app.defer(move |cx| {
                let result = (|| {
                    let manager = manager.upgrade().ok_or("Bot workspace is unavailable")?;
                    manager
                        .read(cx)
                        .matching_operator(&call, &bot.id, view, cx)?;
                    handle
                        .update(cx, |_, window, cx| {
                            owner
                                .workspace_action(
                                    call.session,
                                    &project,
                                    &call.action,
                                    &call.input,
                                    window,
                                    cx,
                                )
                                .map_err(|error| error.to_string())?
                        })
                        .map_err(|error| error.to_string())?
                })();
                finish_app_call(cx.background_executor(), &store, call, result);
            });
            return;
        }
        let result = match call.action.as_str() {
            "models.list" => Ok(json!(Kind::ALL.map(|kind| {
                let models = self
                    .chats
                    .values()
                    .map(|view| view.read(cx))
                    .find(|chat| chat.summary.provider == kind.id())
                    .map(|chat| chat.settings_models())
                    .unwrap_or_default();
                json!({"harness":kind.id(),"name":kind.label(),"models":models})
            }))),
            "folders.list" => Ok(json!(self.owner.groups(&project, cx).folders)),
            "folders.move" => {
                self.app_move_to_folder(call, project, bot.id, view, cx);
                return;
            }
            "artifacts.list" => {
                let input = &call.input;
                let kind = input.get("kind").and_then(Value::as_str);
                let offset = input.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit = input
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(50)
                    .min(200) as usize;
                Ok(json!(
                    self.documents(&bot.id, cx)
                        .iter()
                        .filter(|document| kind.is_none_or(|kind| document.kind == kind))
                        .skip(offset)
                        .take(limit)
                        .collect::<Vec<_>>()
                ))
            }
            "soul.read" | "soul.update" | "memory.read" | "memory.search" | "memory.add"
            | "memory.replace" | "memory.remove" | "habits.list" | "habits.add"
            | "habits.update" | "habits.run" | "habits.remove" => {
                let root = self.root.clone();
                self.call_work(
                    call,
                    bot.id,
                    view,
                    move |call, target, _| Self::app_storage_action(&root, target, call),
                    cx,
                );
                return;
            }
            _ => Err("Unknown action. Run app help to see supported actions".into()),
        };
        self.finish_call(call, result, cx);
    }

    fn app_move_to_folder(
        &mut self,
        call: Call,
        project: String,
        target: String,
        view: TurnView,
        cx: &mut Context<Self>,
    ) {
        let session = match id(&call.input, "sessionId") {
            Ok(id) => id,
            Err(e) => {
                self.finish_call(call, Err(e), cx);
                return;
            }
        };
        let caller = call.session;
        let destination = vorkspace_core::session_groups::FolderDestination::from_parts(
            call.input["folderId"].as_str(),
            call.input["newFolderName"].as_str(),
        );
        self.call_work(
            call,
            target,
            view,
            move |_, _, store| {
                locked(store)?.move_bot_folder_member(caller, session, &project, destination)?;
                Ok((json!({"moved":true}), Effect::Groups(project)))
            },
            cx,
        );
    }

    pub(super) fn operator_bot(&self, session: i64, cx: &App) -> Option<&Bot> {
        self.roster
            .of_session(session)
            .or_else(|| {
                self.running
                    .get(&session)
                    .and_then(|run| self.roster.get(&run.bot))
            })
            .filter(|bot| !self.shared_roster.read(cx).removed.contains_key(&bot.id))
    }

    pub(super) fn operator_view(
        &self,
        call: &Call,
        cx: &App,
    ) -> Result<Entity<Conversation>, String> {
        self.operator_source(call, cx).map(|(_, source)| source)
    }

    fn operator_source(
        &self,
        call: &Call,
        cx: &App,
    ) -> Result<(&Bot, Entity<Conversation>), String> {
        let unavailable = "This Bot no longer owns the active app capability.";
        if cx.has_global::<crate::Exit>() || !turn_driver::owns_call(call, cx) {
            return Err(unavailable.into());
        }
        let bot = self.operator_bot(call.session, cx).ok_or(unavailable)?;
        let source = self
            .calling_view(call.session, cx)
            .ok_or("The calling Bot has no attached conversation.")?;
        if !source.read(cx).operator_allows(&call.action) {
            return Err(
                "This action requires an active Bot turn with the appropriate access.".into(),
            );
        }
        Ok((bot, source))
    }

    fn matching_operator(
        &self,
        call: &Call,
        bot_id: &str,
        (view_id, generation): TurnView,
        cx: &App,
    ) -> Result<&Bot, String> {
        let (bot, source) = self.operator_source(call, cx)?;
        if source.entity_id() != view_id || source.read(cx).submission_generation != generation {
            return Err("The calling Bot's turn is no longer authorized".into());
        }
        if bot.id != bot_id {
            return Err("The calling Bot is unavailable".into());
        }
        Ok(bot)
    }

    fn app_call_owner(&self, call: &Call, cx: &App) -> Result<&Bot, String> {
        let bot = self
            .operator_bot(call.session, cx)
            .ok_or("This Bot no longer owns an active app capability")?;
        bot::api::validate(&call.action, &call.input)?;
        if call.action.starts_with("habits.")
            && call.action != "habits.list"
            && self.running.contains_key(&call.session)
        {
            return Err("A habit run cannot schedule more runs".into());
        }
        Ok(bot)
    }

    fn admit_app_call(store: &Database, call: &Call) -> Result<AppCommandAdmission, String> {
        let store = locked(store)?;
        if bot::api::is_read_only(&call.action)
            && !store.app_command_known(call.session, &call.request_id)?
        {
            return Ok(AppCommandAdmission::Admitted);
        }
        store.admit_app_command(call.session, &call.request_id, &call.action, &call.input)
    }

    fn app_storage_action(
        root: &std::path::Path,
        target: &str,
        call: &Call,
    ) -> Result<(Value, Effect), String> {
        let action = call.action.as_str();
        let input = &call.input;
        let result = match action {
            "soul.read" => (json!(files::read(root, target, "SOUL.md")?), Effect::None),
            "soul.update" => {
                let body = input
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|t| t.len() <= 128 * 1024)
                    .ok_or("Provide text")?;
                let expected = text(input, "expectedHash", 128)?;
                (
                    json!({"hash":files::save(root,target,"SOUL.md",body,Some(&expected))?}),
                    Effect::Files,
                )
            }
            "memory.read" => (
                json!(memory::read(
                    root,
                    target,
                    input.get("topic").and_then(Value::as_str)
                )?),
                Effect::None,
            ),
            "memory.search" => (
                json!(memory::search(
                    root,
                    target,
                    &text(input, "query", 4000)?,
                    input.get("since").and_then(Value::as_str)
                )?),
                Effect::None,
            ),
            "memory.add" | "memory.replace" | "memory.remove" => {
                let entry = if action == "memory.remove" {
                    None
                } else {
                    Some(memory::entry(
                        &text(input, "fact", 4000)?,
                        &memory::date(),
                        input.get("until").and_then(Value::as_str),
                    )?)
                };
                let find = input
                    .get("find")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let hash = memory::edit(
                    root,
                    target,
                    input.get("topic").and_then(Value::as_str),
                    |old| {
                        if action == "memory.add" {
                            Ok(memory::add(old, entry.as_deref().unwrap()))
                        } else {
                            memory::replace(old, find, entry.as_deref(), &memory::date())
                        }
                    },
                )?;
                (json!({"hash":hash}), Effect::Files)
            }
            "habits.list" => (json!(habits::load(root, target)?), Effect::None),
            "habits.add" => {
                let schedule: habits::Schedule = serde_json::from_value(
                    input.get("schedule").cloned().ok_or("Provide schedule")?,
                )
                .map_err(|e| e.to_string())?;
                let h = Habit::new(
                    text(input, "name", 480)?,
                    text(input, "instructions", 32000)?,
                    schedule,
                    now_ms(),
                )?;
                habits::update(root, target, |all| {
                    all.push(h.clone());
                    Ok(())
                })?;
                (json!(h), Effect::Habits)
            }
            "habits.update" | "habits.run" | "habits.remove" => (
                Self::app_update_habit(root, target, action, input)?,
                Effect::Habits,
            ),
            _ => unreachable!(),
        };
        Ok(result)
    }

    fn app_update_habit(
        root: &std::path::Path,
        target: &str,
        action: &str,
        input: &Value,
    ) -> Result<Value, String> {
        let id = text(input, "id", 128)?;
        habits::update(root, target, |all| {
            let index = all
                .iter()
                .position(|h| h.id == id)
                .ok_or("Habit not found")?;
            if action == "habits.remove" {
                all.remove(index);
                return Ok(json!({"removed":true}));
            }
            let h = &mut all[index];
            if action == "habits.run" {
                h.run_requested = true;
            } else {
                if let Some(name) = input.get("name").and_then(Value::as_str) {
                    if name.trim().is_empty() || name.chars().count() > 120 {
                        return Err("Invalid habit name".into());
                    }
                    h.name = name.trim().into();
                }
                if let Some(instructions) = input.get("instructions").and_then(Value::as_str) {
                    if instructions.trim().is_empty() || instructions.len() > 32000 {
                        return Err("Invalid habit instructions".into());
                    }
                    h.instructions = instructions.into();
                }
                if let Some(schedule) = input.get("schedule") {
                    h.schedule =
                        serde_json::from_value(schedule.clone()).map_err(|e| e.to_string())?;
                    h.schedule.validate()?;
                    h.next_run_at = h.schedule.next(now_ms())?;
                }
                if let Some(enabled) = input.get("enabled").and_then(Value::as_bool) {
                    h.enabled = enabled;
                    if enabled {
                        h.next_run_at = h.schedule.next(now_ms())?;
                    }
                }
            }
            Ok(json!(h))
        })
    }
}
