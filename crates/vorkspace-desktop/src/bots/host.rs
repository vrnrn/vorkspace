//! Capability-checked app actions used by Bot provider subprocesses.
use super::*;
use crate::conversation::turn_driver;
use serde_json::{Value, json};
use vorkspace_core::bot::{Document, bridge::Call, files, memory};
use vorkspace_core::store::AppCommandAdmission;
use vorkspace_core::time::now_ms;
enum Effect {
    None,
    Groups(String),
}
fn text(v: &Value, key: &str, max: usize) -> Result<String, String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)"))
}
fn id(v: &Value, key: &str) -> Result<i64, String> {
    vorkspace_core::session::id(&v[key]).ok_or_else(|| format!("Provide {key}"))
}
impl Bots {
    pub(super) fn finish_call(
        &mut self,
        call: Call,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        self.finish_call_with_card(call, result, None, cx);
    }

    fn finish_call_with_card(
        &mut self,
        call: Call,
        result: Result<Value, String>,
        habit_card: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        if bot::api::is_read_only(&call.action) {
            let _ = call.reply.send(result);
            return;
        }
        let reply = call.reply.clone();
        let saves_roster =
            result.is_ok() && matches!(call.action.as_str(), "chat.card" | "artifacts.write");
        let record = move |store: &vorkspace_core::store::Store| {
            store.finish_app_command_with_card(
                call.session,
                &call.request_id,
                &call.action,
                &call.input,
                &result,
                habit_card.as_ref(),
            )?;
            Ok(result)
        };
        if !saves_roster {
            let store = self.store.clone();
            cx.background_executor()
                .spawn(async move {
                    let saved = locked(&store).and_then(|db| record(&db));
                    let _ = reply.send(saved.and_then(|result| result));
                })
                .detach();
            return;
        }
        // A card or document belongs to the durable roster writer.
        let saved = self.persist_roster(record, cx);
        cx.spawn(async move |this, cx| {
            let result = saved.recv().await
                .unwrap_or_else(|_| Err("Bot roster write was interrupted".into()))
                .map_err(|error| format!("App action may have executed but its state could not be saved; do not replay: {error}"));
            let _ = this.update(cx, |this, cx| {
                this.roster_write_finished(cx);
                if result.is_ok() {
                    this.open_report_chats(cx);
                    this.changed(cx);
                }
            });
            let _ = reply.send(result.and_then(|result| result));
        }).detach();
    }
    fn call_work(
        &mut self,
        call: Call,
        bot_id: String,
        work: impl FnOnce(Database) -> Result<(Value, Effect), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let store = self.store.clone();
        cx.spawn(async move |this, cx| {
            let admitted = this
                .update(cx, |this, cx| this.operator_view(&call, cx).map(drop))
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let result = match admitted {
                Ok(()) => {
                    cx.background_executor()
                        .spawn(async move { work(store) })
                        .await
                }
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                let result = result.map(|(value, effect)| {
                    match effect {
                        Effect::None => (),
                        Effect::Groups(project) => this.owner.apply_groups(project, cx),
                    }
                    this.reload_files(&bot_id, cx);
                    if call.action.starts_with("habits.") && !bot::api::is_read_only(&call.action) {
                        this.recheck_habits(cx);
                    }
                    this.changed(cx);
                    value
                });
                this.finish_call(call, result, cx);
            });
        })
        .detach();
    }
    pub(crate) fn app_call(&mut self, call: Call, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.app_call_owner(&call, cx).and_then(|bot| {
            let source = self.operator_view(&call, cx)?;
            Ok((
                bot.id.clone(),
                source.entity_id(),
                source.read(cx).submission_generation,
            ))
        });
        let (bot_id, view_id, generation) = match owner {
            Ok(owner) => owner,
            Err(error) => {
                let _ = call.reply.send(Err(error));
                return;
            }
        };
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let admission = Self::admit_app_call(&store, &call);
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
            let _ = this.update_in(cx, |this, window, cx| {
                // Admission can wait for a runner write. Re-check the exact
                // turn, access and current roster before dispatch or reply.
                let owner = (|| {
                    let source = this.operator_view(&call, cx)?;
                    if source.entity_id() != view_id
                        || source.read(cx).submission_generation != generation
                    {
                        return Err("The calling Bot's turn is no longer authorized".into());
                    }
                    this.operator_bot(call.session, cx)
                        .filter(|bot| bot.id == bot_id)
                        .cloned()
                        .ok_or_else(|| "The calling Bot is unavailable".into())
                })();
                match admission {
                    AppCommandAdmission::Admitted => match owner {
                        Ok(bot) => this.dispatch_app_call(call, bot, window, cx),
                        Err(error) => this.finish_call(call, Err(error), cx),
                    },
                    AppCommandAdmission::Completed(result) => {
                        let _ = call.reply.send(owner.and(result));
                    }
                }
            });
        })
        .detach();
    }

    fn dispatch_app_call(
        &mut self,
        call: Call,
        bot: Bot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match call.action.as_str() {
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
        let input = call.input.clone();
        let action = call.action.clone();
        let root = self.root.clone();
        let target = bot.id.clone();
        let project = if action.starts_with("workspace.") || action.starts_with("folders.") {
            match bot.project(input.get("project").and_then(Value::as_str)) {
                Ok(p) => p,
                Err(e) => {
                    self.finish_call(call, Err(e), cx);
                    return;
                }
            }
        } else {
            String::new()
        };
        if action.starts_with("workspace.") {
            let owner = self.owner.clone();
            let manager = cx.entity().downgrade();
            let handle = window.window_handle();
            let app: &mut App = cx;
            app.defer(move |cx| {
                let result = (|| {
                    let manager = manager.upgrade().ok_or("Bot workspace is unavailable")?;
                    manager.read(cx).operator_view(&call, cx)?;
                    handle
                        .update(cx, |_, window, cx| {
                            owner
                                .workspace_action(
                                    call.session,
                                    &project,
                                    &action,
                                    &input,
                                    window,
                                    cx,
                                )
                                .map_err(|error| error.to_string())?
                        })
                        .map_err(|error| error.to_string())?
                })();
                let _ = manager.update(cx, |manager, cx| manager.finish_call(call, result, cx));
            });
            return;
        }
        let mut habit_card = None;
        let result = match action.as_str() {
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
                self.app_move_to_folder(call, input, project, target, cx);
                return;
            }
            "artifacts.list" => {
                let kind = input.get("kind").and_then(Value::as_str);
                let offset = input.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit = input
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(50)
                    .min(200) as usize;
                Ok(json!(
                    bot.documents
                        .iter()
                        .filter(|document| kind.is_none_or(|kind| document.kind == kind))
                        .skip(offset)
                        .take(limit)
                        .collect::<Vec<_>>()
                ))
            }
            "artifacts.read" => input
                .get("id")
                .and_then(Value::as_str)
                .and_then(|id| bot.documents.iter().find(|document| document.id == id))
                .map(|document| json!(document))
                .ok_or_else(|| "Document not found".into()),
            "chat.card" => {
                let mut card = match bot::cards::parse(&input) {
                    Ok(c) => c,
                    Err(e) => {
                        self.finish_call(call, Err(e), cx);
                        return;
                    }
                };
                card["id"] = json!(bot::new_id());
                habit_card = self.hold_card(call.session, &bot.id, card.clone());
                Ok(card)
            }
            "artifacts.write" => self
                .write_document(&bot.id, &input)
                .map(|(document, card)| {
                    habit_card = self.hold_card(call.session, &bot.id, card);
                    json!(document)
                }),
            "soul.read" | "soul.update" | "memory.read" | "memory.search" | "memory.add"
            | "memory.replace" | "memory.remove" | "habits.list" | "habits.add"
            | "habits.update" | "habits.run" | "habits.remove" => {
                self.call_work(
                    call,
                    target.clone(),
                    move |_| Self::app_storage_action(root, target, action, input),
                    cx,
                );
                return;
            }
            _ => Err("Unknown action. Run app help to see supported actions".into()),
        };
        self.finish_call_with_card(call, result, habit_card, cx);
    }

    fn write_document(&mut self, bot: &str, input: &Value) -> Result<(Document, Value), String> {
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("document");
        if !matches!(kind, "document" | "html") {
            return Err("Use document or html".into());
        }
        let title = text(input, "title", 512)?;
        let body = text(input, "body", 512 * 1024)?;
        let id = match input.get("id") {
            Some(_) => text(input, "id", 256)?,
            None => bot::new_id(),
        };
        let summary = input
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(4000)
            .collect();
        let updated_at = now_ms();
        let entry = self.roster.get_mut(bot).ok_or("Bot is unavailable")?;
        let existing = entry
            .documents
            .iter_mut()
            .find(|document| document.id == id);
        let created_at = existing
            .as_ref()
            .map_or(updated_at, |document| document.created_at);
        let document = Document {
            id,
            kind: kind.into(),
            title,
            summary,
            body,
            created_at,
            updated_at,
        };
        if let Some(existing) = existing {
            *existing = document.clone();
        } else {
            entry.documents.push(document.clone());
        }
        let card = json!({
            "id": bot::new_id(),
            "type": "document",
            "documentId": document.id,
            "title": document.title,
            "summary": document.summary
        });
        Ok((document, card))
    }

    fn app_move_to_folder(
        &mut self,
        call: Call,
        input: Value,
        project: String,
        target: String,
        cx: &mut Context<Self>,
    ) {
        let session = match id(&input, "sessionId") {
            Ok(id) => id,
            Err(e) => {
                self.finish_call(call, Err(e), cx);
                return;
            }
        };
        let caller = call.session;
        self.call_work(
            call,
            target,
            move |store| {
                let destination = vorkspace_core::session_groups::FolderDestination::from_parts(
                    input["folderId"].as_str(),
                    input["newFolderName"].as_str(),
                );
                locked(&store)?.move_bot_folder_member(caller, session, &project, destination)?;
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
        if cx.has_global::<crate::Exit>()
            || !turn_driver::owns_call(call, cx)
            || self.operator_bot(call.session, cx).is_none()
        {
            return Err("This Bot no longer owns the active app capability.".into());
        }
        let source = self
            .calling_view(call.session, cx)
            .ok_or("The calling Bot has no attached conversation.")?;
        if !source.read(cx).operator_allows(&call.action) {
            return Err(
                "This action requires an active Bot turn with the appropriate access.".into(),
            );
        }
        Ok(source)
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
        root: PathBuf,
        target: String,
        action: String,
        input: Value,
    ) -> Result<(Value, Effect), String> {
        let value = match action.as_str() {
            "soul.read" => json!(files::read(&root, &target, "SOUL.md")?),
            "soul.update" => {
                let body = input
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|t| t.len() <= 128 * 1024)
                    .ok_or("Provide text")?;
                let expected = text(&input, "expectedHash", 128)?;
                json!({"hash":files::save(&root,&target,"SOUL.md",body,Some(&expected))?})
            }
            "memory.read" => json!(memory::read(
                &root,
                &target,
                input.get("topic").and_then(Value::as_str)
            )?),
            "memory.search" => json!(memory::search(
                &root,
                &target,
                &text(&input, "query", 4000)?,
                input.get("since").and_then(Value::as_str)
            )?),
            "memory.add" | "memory.replace" | "memory.remove" => {
                let entry = if action == "memory.remove" {
                    None
                } else {
                    Some(memory::entry(
                        &text(&input, "fact", 4000)?,
                        &memory::date(),
                        input.get("until").and_then(Value::as_str),
                    )?)
                };
                let find = input
                    .get("find")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let hash = memory::edit(
                    &root,
                    &target,
                    input.get("topic").and_then(Value::as_str),
                    |old| {
                        if action == "memory.add" {
                            Ok(memory::add(old, entry.as_deref().unwrap()))
                        } else {
                            memory::replace(old, find, entry.as_deref(), &memory::date())
                        }
                    },
                )?;
                json!({"hash":hash})
            }
            "habits.list" => json!(habits::load(&root, &target)?),
            "habits.add" => {
                let schedule: habits::Schedule = serde_json::from_value(
                    input.get("schedule").cloned().ok_or("Provide schedule")?,
                )
                .map_err(|e| e.to_string())?;
                let h = Habit::new(
                    text(&input, "name", 480)?,
                    text(&input, "instructions", 32000)?,
                    schedule,
                    now_ms(),
                )?;
                habits::update(&root, &target, |all| {
                    all.push(h.clone());
                    Ok(())
                })?;
                json!(h)
            }
            "habits.update" | "habits.run" | "habits.remove" => {
                Self::app_update_habit(root, target, action, input)?
            }
            _ => unreachable!(),
        };
        Ok((value, Effect::None))
    }

    fn app_update_habit(
        root: PathBuf,
        target: String,
        action: String,
        input: Value,
    ) -> Result<Value, String> {
        let id = text(&input, "id", 128)?;
        habits::update(&root, &target, |all| {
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
