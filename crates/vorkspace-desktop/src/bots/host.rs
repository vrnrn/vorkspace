//! Capability-checked app actions used by Bot provider subprocesses.
use super::*;
use crate::conversation::turn_driver;
use serde::Deserialize;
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
        // Accepting a reply clears its question in the runner's transaction.
        // A fresh tool call can outrun the corresponding UI notification.
        let refresh = (call.action == "bots.send"
            && self.main_bot.as_deref() == Some(&bot_id)
            && (self.waiting_for_user(&bot_id, cx)
                || self.shared_roster.read(cx).has_pending_writes()))
        .then(|| {
            self.shared_roster
                .update(cx, |shared, cx| shared.refresh_question(call.session, cx))
        });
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
            if admitted && let Some(refresh) = refresh {
                let refreshed = refresh
                    .recv()
                    .await
                    .unwrap_or_else(|_| Err("Cannot check the pending question".into()));
                if let Err(error) = refreshed {
                    finish_app_call(cx.background_executor(), &store, call, Err(error));
                    return;
                }
            }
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
            "artifacts.read" | "artifacts.list" => {
                self.call_work(
                    call,
                    bot.id,
                    view,
                    |call, owner, store| {
                        let input = &call.input;
                        let result = if call.action == "artifacts.read" {
                            let id = input["id"].as_str().ok_or("Document not found")?;
                            let (document, body) = locked(store)?.bot_document(owner, id)?;
                            let mut result = json!(document);
                            result["body"] = Value::String(body);
                            result
                        } else {
                            let documents = locked(store)?.list_bot_documents(
                                owner,
                                input["kind"].as_str(),
                                input["offset"].as_u64().unwrap_or(0),
                                input["limit"].as_u64().unwrap_or(50),
                            )?;
                            json!(documents)
                        };
                        Ok((result, Effect::None))
                    },
                    cx,
                );
                return;
            }
            "bots.create" | "user.ask" | "home.add_item" => {
                self.main_action(call, bot, cx);
                return;
            }
            "bots.send" => {
                self.send_peer(call, &bot, cx);
                return;
            }
            "sessions.start" | "sessions.send" | "sessions.stop" | "sessions.list"
            | "sessions.read" => {
                self.task_action(call, bot, cx);
                return;
            }
            action if action.starts_with("tasks.") || action.starts_with("epics.") => {
                if bot::api::is_read_only(action) {
                    self.call_work(
                        call,
                        bot.id,
                        view,
                        |call, owner, store| {
                            Ok((locked(store)?.run_work_command(owner, call)?, Effect::None))
                        },
                        cx,
                    );
                } else {
                    let reply = call.reply.clone();
                    let saved = self
                        .shared_roster
                        .update(cx, |shared, cx| shared.edit_ticket(bot.id, call, cx));
                    let shared = self.shared_roster.clone();
                    cx.spawn(async move |_, cx| {
                        let result = saved.recv().await.unwrap_or_else(|_| {
                            Err("Work edit could not be confirmed. Check the ticket before trying again.".into())
                        });
                        if result.is_ok() {
                            cx.update(|cx| shared.update(cx, |_, cx| cx.emit(WorkChanged)));
                        }
                        let _ = reply.send(result);
                    })
                    .detach();
                }
                return;
            }
            "bots.list" => {
                self.discover_peers(call, bot.id, view, cx);
                return;
            }
            _ => {}
        }
        let project =
            if call.action.starts_with("workspace.") || call.action.starts_with("folders.") {
                match bot.project(
                    call.input
                        .get("cwd")
                        .or_else(|| call.input.get("project"))
                        .and_then(Value::as_str),
                ) {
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
        let destination = vorkspace_core::session_groups::FolderDestination::from_parts(
            call.input["folderId"].as_str(),
            call.input["newFolderName"].as_str(),
        );
        self.call_work(
            call,
            target,
            view,
            move |call, owner, store| {
                locked(store)?.move_bot_folder_member(
                    owner,
                    call.session,
                    session,
                    &project,
                    destination,
                )?;
                Ok((json!({"moved":true}), Effect::Groups(project)))
            },
            cx,
        );
    }

    pub(super) fn operator_bot(&self, session: i64, cx: &App) -> Option<&Bot> {
        self.roster
            .of_session(session)
            .or_else(|| {
                self.scheduler
                    .running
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

    fn discover_peers(&self, call: Call, sender: String, view: TurnView, cx: &mut Context<Self>) {
        // An unopened Bot can already have its own saved permissions. Check
        // those preferences without creating, resuming or warming its chat.
        let cold: Vec<_> = self
            .shared_roster
            .read(cx)
            .committed()
            .into_iter()
            .flat_map(|roster| &roster.bots)
            .filter(|bot| !self.chats.contains_key(&bot.id))
            .filter_map(|bot| bot.session_id)
            .collect();
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let saved = cx
                .background_executor()
                .spawn(async move {
                    let mut modes = HashMap::new();
                    if !cold.is_empty() {
                        let db = locked(&store)?;
                        for session in cold {
                            if let Some(settings) = db.agent_preferences(session)? {
                                modes.insert(session, super::chief::delegate_access(&settings));
                            }
                        }
                    }
                    Ok::<_, String>(modes)
                })
                .await;
            let result = this
                .update(cx, |this, cx| {
                    this.matching_operator(&call, &sender, view, cx)?;
                    let access = this.operator_view(&call, cx)?.read(cx).settings.access;
                    Ok(this.list_peers(&sender, access, &saved?, cx))
                })
                .unwrap_or_else(|_| Err("This Bot is no longer active".into()));
            let _ = call.reply.send(result);
        })
        .detach();
    }

    fn app_call_owner(&self, call: &Call, cx: &App) -> Result<&Bot, String> {
        let bot = self
            .operator_bot(call.session, cx)
            .ok_or("This Bot no longer owns an active app capability")?;
        bot::api::validate(&call.action, &call.input)?;
        if call.action.starts_with("habits.")
            && call.action != "habits.list"
            && self.scheduler.running.contains_key(&call.session)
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
                let schedule =
                    habits::Schedule::deserialize(input.get("schedule").ok_or("Provide schedule")?)
                        .map_err(|e| e.to_string())?;
                let h = Habit::new(
                    input["name"].as_str().unwrap_or_default().into(),
                    input["instructions"].as_str().unwrap_or_default().into(),
                    schedule,
                    now_ms(),
                )?;
                (json!(habits::add(root, target, h)?), Effect::Habits)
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
        match action {
            "habits.remove" => habits::remove(root, target, &id)?
                .then_some(json!({"removed":true}))
                .ok_or_else(|| "Habit not found".into()),
            "habits.run" => Ok(json!(habits::request_run(root, target, &id)?)),
            "habits.update" => {
                let schedule: Option<habits::Schedule> = input
                    .get("schedule")
                    .map(habits::Schedule::deserialize)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                let edit = habits::Edit {
                    name: input["name"].as_str(),
                    instructions: input["instructions"].as_str(),
                    schedule: schedule.as_ref(),
                    enabled: input["enabled"].as_bool(),
                };
                Ok(json!(habits::edit(root, target, &id, edit, now_ms())?))
            }
            _ => unreachable!(),
        }
    }
}
