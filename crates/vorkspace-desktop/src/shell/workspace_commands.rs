//! Authenticated workspace commands use the same pane owner as direct UI input.
use super::*;
use crate::workspace::AppPane;
use serde_json::{Value, json};
use vorkspace_core::files::path_key;

impl Shell {
    fn app_pane_in_project(&self, id: i64, project: &str, cx: &App) -> bool {
        if self.workspace.tab_of(id).is_none() {
            return false;
        }
        if let Some(pane) = self.workspace.app_panes.get(&id) {
            let selected = path_key(&self.workspace.project) == path_key(project);
            return match pane {
                AppPane::Search | AppPane::Board | AppPane::Sessions => {
                    selected && self.pane_in_scope(id, cx)
                }
                AppPane::BotDocument { bot, document } => {
                    selected
                        && self.bots.as_ref().is_some_and(|manager| {
                            let manager = manager.read(cx);
                            manager
                                .roster
                                .get(bot)
                                .is_some_and(|entry| entry.works_on(project))
                                && manager.document_for_pane(bot, document, cx).is_some()
                        })
                }
                AppPane::Bot(bot) => {
                    selected
                        && self.bots.as_ref().is_some_and(|manager| {
                            manager
                                .read(cx)
                                .roster
                                .get(bot)
                                .is_some_and(|bot| bot.works_on(project))
                        })
                }
                AppPane::Files { project: cwd, .. } => {
                    path_key(cwd) == path_key(project) && self.pane_in_scope(id, cx)
                }
            };
        }
        let Some(owner) = self.workspace.session_for_pane(id) else {
            return false;
        };
        self.has_session(owner, cx)
            && path_key(&self.session_metadata(owner, cx).summary.cwd) == path_key(project)
    }

    fn project_tabs(&self, project: &str, cx: &App) -> Vec<TabId> {
        self.visible_tabs(cx)
            .into_iter()
            .filter(|&id| self.check_workspace_tab(id, project, cx).is_ok())
            .collect()
    }

    fn app_pane_data(&self, id: i64, cx: &App) -> Value {
        let Some(pane) = self.workspace.app_panes.get(&id) else {
            if let Some(owner) = self.workspace.file_owners.get(&id) {
                return json!({"kind":"file","sessionId":owner,"title":self.pane_title(id,cx)});
            }
            return json!({"kind":"session","sessionId":id,"title":self.pane_title(id,cx)});
        };
        match pane {
            AppPane::Bot(bot) => json!({"kind":"bot","bot":bot,"title":self.pane_title(id,cx)}),
            AppPane::BotDocument { bot, document } => {
                json!({"kind":"botDocument","bot":bot,"document":document,"title":self.pane_title(id,cx)})
            }
            AppPane::Search => json!({"kind":"search","title":self.pane_title(id,cx)}),
            AppPane::Board => json!({"kind":"tasks","title":self.pane_title(id,cx)}),
            AppPane::Sessions => json!({"kind":"sessions","title":self.pane_title(id,cx)}),
            AppPane::Files { .. } => json!({"kind":"file","title":self.pane_title(id,cx)}),
        }
    }

    pub(super) fn app_workspace_action(
        &mut self,
        caller: i64,
        project: &str,
        action: &str,
        input: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        if !self.app_caller_allowed(caller, project, cx) {
            return Err("The caller can no longer control Vorkspace from this folder".into());
        }
        if action == "workspace.list" {
            let tabs = self.workspace.tabs.iter().filter_map(|&tab| {
                let layout = self.workspace.layout(tab);
                let leaves = layout.leaf_ids();
                if leaves.is_empty() || !leaves.iter().all(|&id| self.app_pane_in_project(id, project, cx) && self.pane_in_scope(id, cx)) {
                    return None;
                }
                let panes = leaves.into_iter().map(|id| {
                    let mut data = self.app_pane_data(id, cx);
                    data["paneId"] = json!(id);
                    data["available"] = json!(self.workspace.app_panes.get(&id).is_none_or(|pane| self.app_pane_available(pane, cx)));
                    data
                }).collect::<Vec<_>>();
                let sashes = layout.sashes().into_iter().map(|sash| json!({
                    "sashPath":sash.path,"index":sash.index,"ratio":sash.boundary,
                    "axis": if sash.dir == SplitDir::Right { "horizontal" } else { "vertical" },
                })).collect::<Vec<_>>();
                Some(json!({"tabId":tab,"focusedPaneId":self.workspace.tab_focus(tab),"layout":layout,"panes":panes,"sashes":sashes}))
            }).collect::<Vec<_>>();
            let active = self.workspace.active.filter(|&id| {
                self.app_pane_in_project(id, project, cx) && self.pane_in_scope(id, cx)
            });
            let (available_bots, bots_truncated, available_documents, documents_truncated) =
                if path_key(&self.workspace.project) == path_key(project) {
                    self.bots.as_ref().map(|manager| {
                    let manager = manager.read(cx);
                    let bots = manager.roster.bots.iter().filter(|bot| bot.works_on(project)).collect::<Vec<_>>();
                    let bots_truncated = bots.len() > 100;
                    let names = bots.iter().take(100).map(|bot| json!({"bot":bot.id,"name":bot.label()})).collect::<Vec<_>>();
                    let documents = bots.iter().flat_map(|bot| manager.documents(&bot.id,cx).iter().map(move |document| json!({"bot":bot.id,"document":document.id,"title":document.title}))).take(201).collect::<Vec<_>>();
                    let documents_truncated = documents.len() > 200;
                    (names, bots_truncated, documents.into_iter().take(200).collect(), documents_truncated)
                }).unwrap_or_default()
                } else {
                    (Vec::new(), false, Vec::new(), false)
                };
            let selected_project = (path_key(&self.workspace.project) == path_key(project))
                .then_some(self.workspace.project.as_str());
            return Ok(
                json!({"project":project,"selectedProject":selected_project,"activePaneId":active,"tabs":tabs,

                "availableBots":available_bots,"botsTruncated":bots_truncated,
                "availableBotDocuments":available_documents,"documentsTruncated":documents_truncated}),
            );
        }

        // Mutations may target a shared folder other than the one the user
        // is viewing. Switch through the normal navigation owner first.
        if path_key(&self.workspace.project) != path_key(project) {
            if !self
                .workspace
                .projects
                .iter()
                .any(|path| path_key(path) == path_key(project))
            {
                return Err("Choose a folder added in Settings → Filesystem".into());
            }
            self.select_project(project.to_owned(), window, cx);
        }
        match action {
            "workspace.open" => self.app_workspace_open(project, input, window, cx),
            "workspace.focus" => {
                let id = workspace_id(input, "paneId")?;
                self.check_workspace_pane(id, project, cx)?;
                if self
                    .workspace
                    .app_panes
                    .get(&id)
                    .is_some_and(|pane| !self.app_pane_available(pane, cx))
                {
                    return Err("Pane is unavailable; enable its feature before focusing it".into());
                }
                self.open(id, window, cx);
                if path_key(&self.workspace.project) != path_key(project)
                    || self.workspace.active != Some(id)
                {
                    return Err("Pane navigation changed before focus completed".into());
                }
                Ok(
                    json!({"paneId":id,"tabId":self.workspace.tab_of(id),"focused":self.workspace.active == Some(id)}),
                )
            }
            "workspace.close" => {
                let id = workspace_id(input, "paneId")?;
                self.check_workspace_pane(id, project, cx)?;
                self.close_pane(id, window, cx);
                Ok(json!({"paneId":id,"closed":self.workspace.tab_of(id).is_none()}))
            }
            "workspace.move" => {
                let target = workspace_id(input, "targetPaneId")?;
                self.check_workspace_pane(target, project, cx)?;
                let target_tab = self.workspace.tab_of(target).unwrap();
                self.check_workspace_tab(target_tab, project, cx)?;
                let source = match (input.get("paneId"), input.get("tabId")) {
                    (Some(_), None) => {
                        let id = workspace_id(input, "paneId")?;
                        self.check_workspace_pane(id, project, cx)?;
                        DragSource::Pane(id)
                    }
                    (None, Some(_)) => {
                        let tab = workspace_id(input, "tabId")?;
                        self.check_workspace_tab(tab, project, cx)?;
                        DragSource::Tab(tab)
                    }
                    _ => return Err("Provide exactly one of paneId or tabId".into()),
                };
                if input["edge"] == "tab" {
                    if !self.join_allowed(source, target) {
                        return Err("Only a single pane can join another pane's spot".into());
                    }
                    self.join_panes(source, target, window, cx);
                    let id = source.session();
                    return Ok(json!({"paneId":id,"tabId":self.workspace.tab_of(id),"moved":true}));
                }
                let edge = workspace_edge(input.get("edge").and_then(Value::as_str))?;
                if source.session() == target || !self.placement_allowed(source, target, edge) {
                    return Err(PANE_LIMIT_MESSAGE.into());
                }
                let before = self.active_leaves();
                match source {
                    DragSource::Pane(id) => self.workspace.place(id, target, edge),
                    DragSource::Tab(tab) => self.workspace.place_tab(tab, target, edge),
                    _ => unreachable!("workspace.move only accepts a pane or tab"),
                }
                let focused = self.workspace.active.ok_or("Moved pane lost focus")?;
                self.history
                    .prune(&self.workspace.open_sessions(), self.workspace.active);
                self.finish_workspace_layout(before, focused, window, cx);
                Ok(json!({"paneId":focused,"tabId":self.workspace.tab_of(focused),"moved":true}))
            }
            "workspace.detach" => {
                let id = workspace_id(input, "paneId")?;
                self.check_workspace_pane(id, project, cx)?;
                let tab = self.workspace.tab_of(id).unwrap();
                if !self.workspace.layout(tab).is_split() {
                    return Err("Pane is already its own tab".into());
                }
                let to = input
                    .get("index")
                    .and_then(Value::as_u64)
                    .map(usize::try_from)
                    .transpose()
                    .map_err(|_| "index is too large")?
                    .unwrap_or(usize::MAX);
                self.workspace.detach(id, self.workspace.tabs.len());
                self.reorder_tabs(self.project_tabs(project, cx), &id, to);
                self.panes.motion = None;
                self.fit_active_pane_width();
                self.open(id, window, cx);
                Ok(json!({"paneId":id,"tabId":self.workspace.tab_of(id),"detached":true}))
            }
            "workspace.reorder" => {
                let tab = workspace_id(input, "tabId")?;
                self.check_workspace_tab(tab, project, cx)?;
                let visible = self.project_tabs(project, cx);
                let entry = tab;
                if !visible.contains(&entry) {
                    return Err("Tab is not visible in the selected folder".into());
                }
                let index = input["index"]
                    .as_u64()
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or("Provide index as a non-negative integer")?;
                if index > visible.len() {
                    return Err("index is outside the visible tab strip".into());
                }
                let index = index.min(visible.len() - 1);
                self.reorder_tabs(visible, &entry, index);
                self.publish_layout(cx);
                cx.notify();
                Ok(json!({"tabId":tab,"index":index,"reordered":true}))
            }
            "workspace.resize" => {
                let tab = workspace_id(input, "tabId")?;
                self.check_workspace_tab(tab, project, cx)?;
                let parts = input["sashPath"].as_array().ok_or("Provide sashPath")?;
                if parts.len() > 32 {
                    return Err("sashPath is too long".into());
                }
                let path = parts
                    .iter()
                    .map(|part| {
                        part.as_u64()
                            .and_then(|part| usize::try_from(part).ok())
                            .ok_or("sashPath must contain non-negative child indices")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let index = input["index"]
                    .as_u64()
                    .and_then(|value| usize::try_from(value).ok())
                    .ok_or("Provide index as a non-negative integer")?;
                let ratio = input["ratio"]
                    .as_f64()
                    .filter(|value| value.is_finite() && (0.0..=1.0).contains(value))
                    .ok_or("Provide ratio between 0 and 1")? as f32;
                let sash = self
                    .workspace
                    .layout(tab)
                    .sashes()
                    .into_iter()
                    .find(|sash| sash.path == path && sash.index == index)
                    .ok_or("Sash is no longer in this tab")?;
                let span = if sash.dir == SplitDir::Right {
                    self.pane_available_width() * sash.group.w
                } else {
                    self.panes
                        .bounds
                        .get()
                        .map_or(600., |bounds| bounds.size.height.as_f32())
                        * sash.group.h
                };
                let target = ResizeTarget::Sash {
                    tab,
                    path,
                    index,
                    span,
                };
                let (_, min, max, _) = self
                    .resize_extent(&target)
                    .ok_or("Sash cannot be resized")?;
                let ratio = ratio.clamp(min, max);
                self.set_resize(&target, ratio);
                self.save_layout(cx);
                cx.notify();
                Ok(json!({"tabId":tab,"ratio":ratio,"resized":true}))
            }
            _ => Err("Unknown workspace action".into()),
        }
    }

    fn check_workspace_pane(&self, id: i64, project: &str, cx: &App) -> Result<(), String> {
        if self.app_pane_in_project(id, project, cx) && self.pane_in_scope(id, cx) {
            if let Some(owner) = self.workspace.session_for_pane(id) {
                self.check_live_app_target(owner, cx)?;
            }
            Ok(())
        } else {
            Err("Pane is unavailable in the selected folder and working copy".into())
        }
    }

    fn check_workspace_tab(&self, tab: i64, project: &str, cx: &App) -> Result<(), String> {
        if self.workspace.tab_of(tab) != Some(tab) {
            return Err("tabId must be a tab key from workspace.list".into());
        }
        let leaves = self.workspace.layout(tab).leaf_ids();
        if leaves.is_empty() {
            return Err("Tab has no panes".into());
        }
        for id in leaves {
            self.check_workspace_pane(id, project, cx)?;
        }
        Ok(())
    }

    fn finish_workspace_layout(
        &mut self,
        before: Vec<LayoutLeaf>,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.workspace.tab_of(id)
            && let Some(layout) = self.workspace.layouts.get_mut(&tab)
        {
            layout.even_out(id);
        }
        self.fit_active_pane_width();
        self.begin_pane_motion(before);
        self.open(id, window, cx);
    }

    fn app_workspace_open(
        &mut self,
        project: &str,
        input: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .ok_or("Provide kind")?;
        let target = match input
            .get("placement")
            .and_then(Value::as_str)
            .unwrap_or("tab")
        {
            "tab" => None,
            "right" => Some((workspace_id(input, "targetPaneId")?, Edge::Right)),
            "down" => Some((workspace_id(input, "targetPaneId")?, Edge::Bottom)),
            _ => return Err("placement must be tab, right or down".into()),
        };

        if kind == "session" {
            return self.app_open_session(project, input, target, window, cx);
        }
        let content = self.app_workspace_content(kind, project, input, cx)?;

        let existing = content.as_ref().and_then(|content| {
            self.workspace.app_panes.iter().find_map(|(&id, pane)| {
                (pane.same_resource(content) && self.app_pane_in_project(id, project, cx))
                    .then_some(id)
            })
        });
        if let Some(tab) = existing.and_then(|id| self.workspace.tab_of(id)) {
            // A reusable app resource can bring its entire tiled layout forward.
            // Validate every sibling before navigation changes the selected scope.
            self.check_workspace_tab(tab, project, cx)?;
        }
        if kind == "search" && target.is_none() {
            self.focus_search(window, cx);
            return Ok(json!({"kind":"search","opened":true}));
        }
        let target_before = if let Some((target, edge)) = target {
            self.check_workspace_pane(target, project, cx)?;
            // A not-yet-open file uses the same exempt placeholder as a file
            // dragged from a file pane; it must not count as a fourth content pane.
            let source = existing.map_or_else(
                || {
                    if kind == "file" {
                        DragSource::File(i64::MAX)
                    } else {
                        DragSource::Session(i64::MAX)
                    }
                },
                DragSource::Pane,
            );
            if existing == Some(target) || !self.placement_allowed(source, target, edge) {
                return Err(PANE_LIMIT_MESSAGE.into());
            }
            Some(
                self.workspace
                    .layout(self.workspace.tab_of(target).unwrap())
                    .leaves(),
            )
        } else {
            None
        };

        let file_pane = if kind == "file" {
            let path = workspace_text(input, "path", 4096)?;
            let relative = std::path::Path::new(&path);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| !matches!(part, std::path::Component::Normal(_)))
            {
                return Err("File path must stay within the selected folder".into());
            }
            // The file joins the conversation it opens beside. Beside a Bot, or
            // in an empty window, it gets a pane of its own.
            let beside = target.map(|(target, _)| target).or(self.workspace.active);
            let owner = beside.and_then(|pane| self.workspace.session_for_pane(pane));
            if let Some(owner) = owner {
                if !self.app_pane_in_project(owner, project, cx) {
                    return Err("The file would open beside a session in a different folder".into());
                }
                self.check_live_app_target(owner, cx)?;
            }
            let cwd = self.workspace.project.clone();
            let root = std::path::Path::new(&cwd)
                .canonicalize()
                .map_err(|error| error.to_string())?;
            if root != std::path::Path::new(&cwd) || !self.workspace.shared_folder(&cwd) {
                return Err(
                    "This folder changed. Check Settings → Filesystem before opening files.".into(),
                );
            }
            let absolute = root
                .join(relative)
                .canonicalize()
                .map_err(|error| error.to_string())?;
            if !absolute.starts_with(&root) || !absolute.is_file() {
                return Err("File path must name a file within the selected folder".into());
            }
            if vorkspace_core::files::document::opens_externally(relative)
                || vorkspace_core::files::document::opens_externally(&absolute)
            {
                return Err(
                    "This file opens in its default app. Choose it from Explorer or Quick Open."
                        .into(),
                );
            }
            if let Some(beside) = owner.or(beside) {
                self.open(beside, window, cx);
            }
            self.open_file(
                crate::file_tools::file_pane::FileTab { cwd, path },
                window,
                cx,
            );
            let pane = match owner {
                Some(owner) => {
                    let pane = self
                        .independent_file_pane(owner, cx)
                        .ok_or("File pane could not be detached")?;
                    self.open_file_pane(pane, window, cx);
                    pane
                }
                None => self
                    .workspace
                    .active
                    .filter(|id| {
                        matches!(
                            self.workspace.app_panes.get(id),
                            Some(AppPane::Files { .. })
                        )
                    })
                    .ok_or("The file could not be opened")?,
            };
            Some(pane)
        } else {
            None
        };

        if let Some(content) = content.as_ref() {
            match content {
                AppPane::Bot(_)
                | AppPane::BotDocument { .. }
                | AppPane::Board
                | AppPane::Sessions => {
                    let id = self
                        .workspace
                        .app_pane(content.clone())
                        .ok_or("Could not reserve a pane ID")?;
                    self.open_app_pane(id, window, cx);
                }
                AppPane::Search => self.open_app_search(window, cx),
                AppPane::Files { .. } => return Err("Choose a file to open".into()),
            }
        }
        let id = file_pane
            .or(self.workspace.active)
            .filter(|&id| {
                self.workspace.tab_of(id).is_some()
                    && (file_pane == Some(id)
                        || content.as_ref().is_some_and(|content| {
                            self.workspace
                                .app_panes
                                .get(&id)
                                .is_some_and(|pane| pane.same_resource(content))
                        }))
            })
            .ok_or("The requested pane could not be opened")?;
        if path_key(&self.workspace.project) != path_key(project)
            || !self.app_pane_in_project(id, project, cx)
        {
            return Err(
                "The requested pane moved outside the selected folder while opening".into(),
            );
        }
        // Files opened beside one Bot share a pane, which can be the target itself.
        if let Some((target, edge)) = target.filter(|&(target, _)| target != id) {
            self.check_workspace_pane(target, project, cx)?;
            if !self.placement_allowed(DragSource::Pane(id), target, edge) {
                return Err(
                    "The target changed while opening; the pane remains in its own tab".into(),
                );
            }
            self.workspace.place(id, target, edge);
            self.finish_workspace_layout(target_before.unwrap(), id, window, cx);
        }
        Ok(json!({"paneId":id,"tabId":self.workspace.tab_of(id),"kind":kind,"opened":true}))
    }

    /// Show a conversation in its own tab or beside another pane.
    fn app_open_session(
        &mut self,
        project: &str,
        input: &Value,
        target: Option<(i64, Edge)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let id = workspace_id(input, "id")?;
        self.check_live_app_target(id, cx)?;
        if !self.has_session(id, cx)
            || path_key(&self.session_metadata(id, cx).summary.cwd) != path_key(project)
        {
            return Err("No such session in this folder. Check the session ID and folder.".into());
        }
        if let Some((target, edge)) = target {
            self.check_workspace_pane(target, project, cx)?;
            if target == id || !self.placement_allowed(DragSource::Session(id), target, edge) {
                return Err(PANE_LIMIT_MESSAGE.into());
            }
            self.ensure_session(id, cx)
                .ok_or("The session could not be opened")?;
            let before = self
                .workspace
                .layout(self.workspace.tab_of(target).unwrap())
                .leaves();
            self.workspace.place(id, target, edge);
            self.finish_workspace_layout(before, id, window, cx);
        } else {
            self.open(id, window, cx);
        }
        if self.workspace.active != Some(id) {
            return Err("The session could not be opened".into());
        }
        Ok(
            json!({"paneId":id,"tabId":self.workspace.tab_of(id),"kind":input["kind"],"opened":true}),
        )
    }

    fn app_workspace_content(
        &mut self,
        kind: &str,
        project: &str,
        input: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Option<AppPane>, String> {
        Ok(match kind {
            "file" => None,
            "bot" | "botDocument" => {
                let bot = workspace_text(input, "bot", 256)?;
                let manager = self.bots.as_ref().ok_or("Bots are unavailable")?;
                if !manager
                    .read(cx)
                    .roster
                    .get(&bot)
                    .is_some_and(|entry| entry.works_on(project))
                {
                    return Err("Bot is unavailable in the selected folder".into());
                }
                if kind == "bot" {
                    Some(AppPane::Bot(bot))
                } else {
                    let document = workspace_text(input, "document", 256)?;
                    if manager
                        .read(cx)
                        .document_for_pane(&bot, &document, cx)
                        .is_none()
                    {
                        return Err("Bot document is unavailable".into());
                    }
                    Some(AppPane::BotDocument { bot, document })
                }
            }
            "search" => Some(AppPane::Search),
            "tasks" => Some(AppPane::Board),
            "sessions" => Some(AppPane::Sessions),
            _ => return Err("Unknown workspace pane kind".into()),
        })
    }
}

fn workspace_id(input: &Value, key: &str) -> Result<i64, String> {
    input
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("Provide {key} as an integer pane ID"))
}

fn workspace_edge(edge: Option<&str>) -> Result<Edge, String> {
    match edge {
        Some("left") => Ok(Edge::Left),
        Some("right") => Ok(Edge::Right),
        Some("top") => Ok(Edge::Top),
        Some("bottom") => Ok(Edge::Bottom),
        _ => Err("edge must be left, right, top or bottom".into()),
    }
}

fn workspace_text(input: &Value, key: &str, max: usize) -> Result<String, String> {
    input
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty() && value.len() <= max)
        .map(str::to_owned)
        .ok_or_else(|| format!("Provide {key} (up to {max} bytes)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_sessions_and_a_single_session_are_distinct_panes() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, _, session) = super::super::tests::same_project_window(cx);
        window
            .update(cx, |shell, window, cx| {
                let agent = i64::MAX - 1;
                let folder = shell.session_metadata(session, cx).summary.cwd.clone();
                shell.bind_bot_project(agent, folder.clone(), cx);
                shell.open(session, window, cx);
                for kind in ["tasks", "sessions", "session"] {
                    let mut input = json!({"kind":kind});
                    if kind == "session" {
                        input["id"] = json!(session);
                    }
                    let opened = shell
                        .app_workspace_action(agent, &folder, "workspace.open", &input, window, cx)
                        .unwrap();
                    let id = opened["paneId"].as_i64().unwrap();
                    assert_eq!(opened["kind"], kind);
                    assert_eq!(shell.workspace.active, Some(id));
                    match kind {
                        "tasks" => assert!(shell.on_work_page(AppPane::Board)),
                        "sessions" => assert!(shell.on_work_page(AppPane::Sessions)),
                        _ => assert_eq!(session, id),
                    }
                }
                assert!(
                    locked(&shell.store)
                        .unwrap()
                        .work_board()
                        .unwrap()
                        .tickets
                        .is_empty()
                );
            })
            .unwrap();
    }

    #[test]
    fn operator_reorders_tabs_and_moves_a_mixed_layout_with_ui_admission() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, other, caller) = super::super::tests::same_project_window(cx);
        window
            .update(cx, |shell, window, cx| {
                let agent = i64::MAX - 1;
                shell.bind_bot_project(
                    agent,
                    shell.session_metadata(caller, cx).summary.cwd.clone(),
                    cx,
                );
                shell.open(caller, window, cx);
                let project = shell.workspace.project.clone();
                let search = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.open",
                        &json!({"kind":"search","placement":"right","targetPaneId":caller}),
                        window,
                        cx,
                    )
                    .unwrap()["paneId"]
                    .as_i64()
                    .unwrap();
                let source_tab = shell.workspace.tab_of(caller).unwrap();
                let source_layout = shell.workspace.layout(source_tab);
                assert_eq!(source_layout.leaf_ids(), [caller, search]);
                let target = other;
                let target_tab = shell.workspace.tab_of(target).unwrap();
                let reordered = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.reorder",
                        &json!({"tabId":source_tab,"index":0}),
                        window,
                        cx,
                    )
                    .unwrap();
                assert_eq!(reordered["index"], 0);
                assert_eq!(shell.visible_tabs(cx), [source_tab, target_tab]);
                assert_eq!(shell.workspace.tab_focus(source_tab), search);
                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.reorder",
                            &json!({"tabId":source_tab,"index":99}),
                            window,
                            cx,
                        )
                        .is_err()
                );

                let previous_width = shell.window.viewport_width;
                shell.window.viewport_width = MIN_CHAT_WIDTH * 2.;
                assert_eq!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.move",
                            &json!({"tabId":source_tab,"targetPaneId":target,"edge":"right"}),
                            window,
                            cx,
                        )
                        .unwrap_err(),
                    PANE_LIMIT_MESSAGE
                );
                assert_eq!(shell.workspace.layout(source_tab), source_layout);
                assert_eq!(shell.workspace.tab_of(target), Some(target_tab));
                shell.window.viewport_width = previous_width;

                let moved = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.move",
                        &json!({"tabId":source_tab,"targetPaneId":target,"edge":"bottom"}),
                        window,
                        cx,
                    )
                    .unwrap();
                assert_eq!(moved["paneId"], search);
                assert_eq!(moved["tabId"], target_tab);
                assert_eq!(shell.workspace.tab_of(caller), Some(target_tab));
                assert_eq!(shell.workspace.tab_of(search), Some(target_tab));
                assert!(!shell.workspace.tabs.contains(&source_tab));
                assert_eq!(shell.workspace.layout(target_tab).leaf_ids().len(), 3);
                assert_eq!(shell.workspace.active, Some(search));
            })
            .unwrap();
    }

    #[test]
    fn operator_rejects_a_whole_tab_with_one_foreign_leaf() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, foreign, caller) = super::super::tests::window(cx);
        window
            .update(cx, |shell, window, cx| {
                let agent = i64::MAX - 1;
                shell.bind_bot_project(
                    agent,
                    shell.session_metadata(caller, cx).summary.cwd.clone(),
                    cx,
                );
                shell.open(caller, window, cx);
                let project = shell.workspace.project.clone();
                let tabs = shell.workspace.tabs.clone();
                let search = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.open",
                        &json!({"kind":"search"}),
                        window,
                        cx,
                    )
                    .unwrap();
                assert_eq!(search["opened"], true);
                assert!(search.get("paneId").is_none());
                assert!(shell.pages.search.is_some());
                assert_eq!(shell.workspace.tabs, tabs);
                shell.close_app_search(window, cx);
                let target = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.open",
                        &json!({"kind":"tasks"}),
                        window,
                        cx,
                    )
                    .unwrap()["paneId"]
                    .as_i64()
                    .unwrap();
                assert!(!shell.placement_project_fits(DragSource::Tab(foreign), caller, cx));
                // Inject the disallowed layout directly to check the operator boundary too.
                shell.workspace.place(foreign, caller, Edge::Bottom);
                let source_tab = shell.workspace.tab_of(caller).unwrap();
                let before = shell.workspace.layout(source_tab);
                let move_error = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.move",
                        &json!({"tabId":source_tab,"targetPaneId":target,"edge":"bottom"}),
                        window,
                        cx,
                    )
                    .unwrap_err();
                assert!(move_error.contains("unavailable"), "{move_error}");
                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.reorder",
                            &json!({"tabId":source_tab,"index":0}),
                            window,
                            cx,
                        )
                        .is_err()
                );
                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.resize",
                            &json!({"tabId":source_tab,"sashPath":[],"index":0,"ratio":0.5}),
                            window,
                            cx,
                        )
                        .unwrap_err()
                        .contains("unavailable")
                );
                assert_eq!(shell.workspace.layout(source_tab), before);
                assert_eq!(shell.workspace.tab_of(target), Some(target));
                shell.workspace.detach(foreign, shell.workspace.tabs.len());
                shell.open(caller, window, cx);
            })
            .unwrap();
    }

    #[test]
    fn file_admission_keeps_the_stack_exemption_and_path_boundary() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, _, caller) = super::super::tests::window(cx);
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("report.txt");
        std::fs::write(&file, "A file opened from an app pane").unwrap();
        window
            .update(cx, |shell, window, cx| {
                let agent = i64::MAX - 1;
                shell.bind_bot_project(
                    agent,
                    shell.session_metadata(caller, cx).summary.cwd.clone(),
                    cx,
                );
                shell.open(caller, window, cx);
                let project = shell.workspace.project.clone();
                shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.open",
                        &json!({"kind":"search","placement":"down","targetPaneId":caller}),
                        window,
                        cx,
                    )
                    .unwrap();
                let third = shell
                    .workspace
                    .app_pane(AppPane::Bot("test-sibling".into()))
                    .unwrap();
                shell.workspace.split(third, SplitDir::Down);
                let tab = shell.workspace.tab_of(caller).unwrap();
                let before = shell.workspace.layout(tab);
                assert_eq!(before.leaf_ids().len(), 3);
                assert_eq!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.open",
                            &json!({"kind":"terminal"}),
                            window,
                            cx,
                        )
                        .unwrap_err(),
                    "Unknown workspace pane kind"
                );
                assert_eq!(shell.app_workspace_action(agent, &project, "workspace.open", &json!({
                "kind":"file","path":"../escape","placement":"down","targetPaneId":caller
            }), window, cx).unwrap_err(), "File path must stay within the selected folder");
                assert_eq!(shell.workspace.layout(tab), before);
                shell.open_app_search(window, cx);
                shell.open_file(
                    crate::file_tools::file_pane::FileTab {
                        cwd: project.clone(),
                        path: file.to_string_lossy().into_owned(),
                    },
                    window,
                    cx,
                );
                let file_pane = shell.workspace.active.unwrap();
                assert!(shell.placement_allowed(DragSource::Pane(file_pane), caller, Edge::Bottom));
                let snapshot = shell
                    .app_workspace_action(agent, &project, "workspace.list", &json!({}), window, cx)
                    .unwrap();
                assert!(snapshot["tabs"].as_array().unwrap().iter().any(|tab| {
                    tab["panes"].as_array().unwrap().iter().any(|pane| {
                        pane["paneId"] == json!(file_pane)
                            && pane["kind"] == "file"
                            && pane["title"] == "report.txt"
                            && pane.get("sessionId").is_none()
                    })
                }));
            })
            .unwrap();
    }

    #[test]
    fn operator_workspace_commands_keep_project_scope_and_pane_identity() {
        let cx = &mut vorkui::TestAppContext::new();
        let (window, other, caller) = super::super::tests::window(cx);
        window
            .update(cx, |shell, window, cx| {
                let agent = i64::MAX - 1;
                shell.bind_bot_project(
                    agent,
                    shell.session_metadata(caller, cx).summary.cwd.clone(),
                    cx,
                );
                shell.open(caller, window, cx);
                let project = shell.workspace.project.clone();
                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            "/work/another-project",
                            "workspace.list",
                            &json!({}),
                            window,
                            cx
                        )
                        .is_err()
                );
                assert!(
                    shell
                        .app_workspace_action(
                            other,
                            &project,
                            "workspace.list",
                            &json!({}),
                            window,
                            cx
                        )
                        .is_err()
                );
                let listed = shell
                    .app_workspace_action(agent, &project, "workspace.list", &json!({}), window, cx)
                    .unwrap();
                assert_eq!(listed["activePaneId"], caller);

                let opened = shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.open",
                        &json!({"kind":"search","placement":"right","targetPaneId":caller}),
                        window,
                        cx,
                    )
                    .unwrap();
                let search = opened["paneId"].as_i64().unwrap();
                assert!(search < 0);
                assert_eq!(
                    shell.workspace.tab_of(search),
                    shell.workspace.tab_of(caller)
                );
                let tab = shell.workspace.tab_of(search).unwrap();
                assert_eq!(shell.workspace.layout(tab).leaf_ids().len(), 2);

                let listed = shell
                    .app_workspace_action(agent, &project, "workspace.list", &json!({}), window, cx)
                    .unwrap();
                assert!(listed["tabs"].as_array().unwrap().iter().any(|entry| {
                    entry["tabId"] == tab
                        && entry["panes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|pane| pane["paneId"] == search && pane["kind"] == "search")
                }));
                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.resize",
                            &json!({"tabId":tab,"sashPath":[9],"index":0,"ratio":0.5}),
                            window,
                            cx
                        )
                        .is_err()
                );
                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.resize",
                            &json!({"tabId":tab,"sashPath":["bad"],"index":0,"ratio":0.5}),
                            window,
                            cx
                        )
                        .is_err()
                );

                shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.focus",
                        &json!({"paneId":caller}),
                        window,
                        cx,
                    )
                    .unwrap();
                assert_eq!(shell.workspace.active, Some(caller));
                shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.focus",
                        &json!({"paneId":search}),
                        window,
                        cx,
                    )
                    .unwrap();
                assert_eq!(shell.workspace.active, Some(search));
                shell
                    .app_workspace_action(
                        agent,
                        &project,
                        "workspace.close",
                        &json!({"paneId":search}),
                        window,
                        cx,
                    )
                    .unwrap();
                assert!(shell.workspace.tab_of(search).is_none());
                assert!(shell.workspace.tab_of(caller).is_some());
                shell
                    .bot_manager()
                    .update(cx, |bots, _| bots.roster.bots.clear());

                assert!(
                    shell
                        .app_workspace_action(
                            agent,
                            &project,
                            "workspace.open",
                            &json!({"kind":"search"}),
                            window,
                            cx
                        )
                        .is_err()
                );
            })
            .unwrap();
    }
}
