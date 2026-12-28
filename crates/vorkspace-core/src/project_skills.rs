//! Deliberate project skill export. No transcript is copied and no provider is
//! started here. The caller supplies reviewed text and current project access.
use crate::{
    bot::{BotTask, Roster, TaskOutcome},
    provider::{Kind, NativeCommand},
    store::{locked, BotWorkKind, BotWorkRecord, Database, Session, Store},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};

pub const MAX_BYTES: usize = 16 * 1024;
pub const LOCAL_ORIGIN: &str = "vorkspace-project-skill";
const RESERVED: &[&str] = &[
    "plan",
    "compact",
    "review",
    "help",
    "skills",
    "mention",
    "model",
    "permissions",
    "clear",
    "init",
    "config",
    "status",
    "cost",
    "context",
    "doctor",
    "login",
    "logout",
    "resume",
    "fork",
    "export",
    "agents",
    "memory",
    "mcp",
    "feedback",
    "bug",
    "exit",
    "quit",
    "vim",
    "terminal-setup",
    "add-dir",
    "allowed-tools",
    "theme",
    "color",
    "reload-plugins",
    "focus",
    "workflow-launch-exec",
];

#[derive(Clone, Debug)]
pub struct Draft {
    pub project: String,
    pub provider: Kind,
    pub name: String,
    pub description: String,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct SavedSkill {
    pub path: PathBuf,
    pub draft: Draft,
    pub durability_warning: Option<String>,
    digest: String,
    directory: (u64, u64),
    file: (u64, u64),
}

pub fn eligible(record: &BotWorkRecord) -> bool {
    !record.superseded
        && record.evidence.is_some()
        && matches!(&record.kind, BotWorkKind::Task { task }
        if task.result.as_ref().is_some_and(|result| result.outcome == TaskOutcome::Done && result.end_row.is_some()))
}

fn same_attempt(a: &BotTask, b: &BotTask) -> bool {
    a.session == b.session
        && a.message_id == b.message_id
        && a.started_at == b.started_at
        && a.request_origin == b.request_origin
        && a.peer_request == b.peer_request
        && a.peer_hop == b.peer_hop
        && a.result.as_ref().map(|result| {
            (
                result.outcome,
                result.finished_at,
                result.end_row,
                result.history_revision,
            )
        }) == b.result.as_ref().map(|result| {
            (
                result.outcome,
                result.finished_at,
                result.end_row,
                result.history_revision,
            )
        })
}

/// Revalidate the exact attempt and live assignment, including the requesting
/// Bot's current project access. An archived index row grants no authority.
pub fn task_project(store: &Store, record: &BotWorkRecord) -> Result<Session, String> {
    if !eligible(record) {
        return Err("Choose a successful session with an exact saved result".into());
    }
    let current = store
        .bot_work_record(&record.origin, &record.id)?
        .ok_or("This session is no longer available")?;
    let unchanged_attempt = match (&current.kind, &record.kind) {
        (BotWorkKind::Task { task: current }, BotWorkKind::Task { task: expected }) => {
            same_attempt(current, expected)
        }
        _ => false,
    };
    if !eligible(&current)
        || !unchanged_attempt
        || current.evidence != record.evidence
        || current.bot_id != record.bot_id
        || current.session != record.session
    {
        return Err("This session changed. Reopen its current result before saving a skill".into());
    }
    let BotWorkKind::Task { task } = &current.kind else {
        return Err("Choose a completed session".into());
    };
    assigned_task_project(store, record, Some(task))
}

// Saving uses a specific result. Undo acts on an unchanged file already
// published by this preview. A later turn in the same task changes only the
// former. Both operations require the same live assignment and project access.
fn assigned_task_project(
    store: &Store,
    record: &BotWorkRecord,
    expected_attempt: Option<&BotTask>,
) -> Result<Session, String> {
    let roster = Roster::load(store)?;
    let mut matches = roster.bots.iter().flat_map(|bot| {
        bot.tasks
            .iter()
            .filter(|task| task.session == record.session)
            .map(move |task| (bot, task))
    });
    let Some((bot, live)) = matches.next() else {
        return Err("This session is no longer assigned to a Bot".into());
    };
    if bot.id != record.bot_id || matches.next().is_some() {
        return Err("This session’s Bot assignment changed".into());
    }
    if expected_attempt.is_some_and(|task| !same_attempt(live, task)) {
        return Err("This session was continued. Reopen its current result".into());
    }
    let session = store
        .session(record.session)?
        .ok_or("The session’s folder is no longer available")?;
    if !bot.works_on(&session.cwd) {
        return Err("The session’s folder is no longer shared".into());
    }
    let owner = roster
        .bots
        .iter()
        .find(|bot| {
            bot.session_id == Some(record.origin.session)
                || bot.habit_sessions.contains(&record.origin.session)
        })
        .ok_or("The requesting Bot is no longer available")?;
    if !owner.works_on(&session.cwd) {
        return Err("The requesting Bot no longer has access to this folder".into());
    }
    Ok(session)
}

pub fn save_task(
    database: &Database,
    source: &BotWorkRecord,
    draft: Draft,
    known_commands: &[String],
) -> Result<SavedSkill, String> {
    let project = draft.project.clone();
    let check = || {
        let store = locked(database)?;
        if task_project(&store, source)?.cwd != project {
            return Err("The session’s folder changed. Reopen its result".to_string());
        }
        if store.bot_work_result(source, 1)?.is_none() {
            return Err("The saved result changed. Reopen its current version".to_string());
        }
        Ok(store)
    };
    // Check before creating anything, then recheck at publication. The slow
    // file writes and syncs never hold the shared conversation store.
    drop(check()?);
    save_before_publish(draft, known_commands, |_| {}, check)
}

/// A successful removal may still carry a warning if flushing the directory
/// failed. The caller must remove the command from its catalog either way.
pub fn undo_task(
    database: &Database,
    source: &BotWorkRecord,
    saved: &SavedSkill,
) -> Result<Option<String>, String> {
    let check = || {
        let store = locked(database)?;
        if assigned_task_project(&store, source, None)?.cwd != saved.draft.project {
            return Err("The session’s folder changed. Undo will leave the file alone".to_string());
        }
        Ok(store)
    };
    drop(check()?);
    undo_before_move(saved, || {}, check, File::sync_all)
}

fn provider_directory(provider: Kind) -> Result<&'static str, String> {
    match provider {
        Kind::Codex => Ok(".agents"),
        Kind::Claude => Ok(".claude"),
        _ => Err("Choose Codex or Claude for this skill".into()),
    }
}

pub fn destination(draft: &Draft) -> Result<PathBuf, String> {
    validate_name(&draft.name)?;
    Ok(Path::new(&draft.project)
        .join(provider_directory(draft.provider)?)
        .join("skills")
        .join(&draft.name)
        .join("SKILL.md"))
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || name.starts_with('-')
        || name.ends_with('-')
        || name.contains("--")
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err("Use a skill name of 1–64 lowercase letters, digits and single hyphens".into());
    }
    if RESERVED.contains(&name) {
        return Err("That name is reserved for a provider or app command".into());
    }
    Ok(())
}

fn validate_project(project: &str) -> Result<(), String> {
    if !Path::new(project).is_absolute() || project.len() > 4096 {
        return Err("Choose a local folder".into());
    }
    if Path::new(project)
        .components()
        .eq(Path::new("/").components())
        || crate::user_home()
            .is_some_and(|home| Path::new(project).components().eq(home.components()))
    {
        return Err("Choose a folder inside a volume. This preview cannot install skills for the entire account or at the filesystem root.".into());
    }
    Ok(())
}

pub fn render(draft: &Draft, known_commands: &[String]) -> Result<String, String> {
    destination(draft)?;
    validate_project(&draft.project)?;
    if known_commands
        .iter()
        .any(|name| name.trim_start_matches(['/', '$']) == draft.name)
    {
        return Err("A provider command or skill already uses that name".into());
    }
    if draft.description.trim().is_empty()
        || draft.description.chars().count() > 200
        || draft.description.chars().any(char::is_control)
    {
        return Err("Add a description of up to 200 characters on one line".into());
    }
    if draft.body.trim().is_empty() || draft.body.contains('\0') {
        return Err("Write and review the reusable steps before saving".into());
    }
    let text = format!(
        "---\nname: {}\ndescription: {}\n---\n\n{}\n",
        serde_json::to_string(&draft.name).map_err(|e| e.to_string())?,
        serde_json::to_string(draft.description.trim()).map_err(|e| e.to_string())?,
        draft.body.trim()
    );
    if text.len() > MAX_BYTES {
        return Err("Keep the complete skill under 16 KiB".into());
    }
    Ok(text)
}

pub fn command(draft: &Draft) -> Result<NativeCommand, String> {
    Ok(NativeCommand {
        name: draft.name.clone(),
        description: draft.description.trim().into(),
        invocation: draft.name.clone(),
        source: draft.provider,
        origin: Some(LOCAL_ORIGIN.into()),
        skill_path: (draft.provider == Kind::Codex)
            .then(|| destination(draft).map(|path| path.to_string_lossy().into_owned()))
            .transpose()?,
        aliases: Vec::new(),
        input_hint: None,
        subcommands: Vec::new(),
    })
}

fn name(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| "Invalid folder path".into())
}
fn identity(file: &File) -> Result<(u64, u64), String> {
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    Ok((metadata.dev(), metadata.ino()))
}
fn open_at(parent: &File, component: &str, directory: bool) -> Result<File, String> {
    let component = name(component)?;
    let flags = libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | if directory { libc::O_DIRECTORY } else { 0 };
    // SAFETY: the parent descriptor and CString are valid for the call.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), component.as_ptr(), flags) };
    if fd < 0 {
        return Err(format!(
            "Cannot open a file or folder: {}. Symlinked paths are not supported",
            std::io::Error::last_os_error()
        ));
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn project_root(project: &str) -> Result<File, String> {
    validate_project(project)?;
    let mut directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open("/")
        .map_err(|e| e.to_string())?;
    for component in Path::new(project).components() {
        match component {
            Component::RootDir => {}
            Component::Normal(part) => {
                directory = open_at(
                    &directory,
                    part.to_str().ok_or("Invalid working folder")?,
                    true,
                )?
            }
            _ => return Err("Choose a folder without . or .. in its path".into()),
        }
    }
    if let Some(home) = crate::user_home().and_then(|home| std::fs::metadata(home).ok()) {
        if identity(&directory)? == (home.dev(), home.ino()) {
            return Err(
                "Choose a folder inside your home directory. This preview cannot install skills for the entire account."
                    .into(),
            );
        }
    }
    Ok(directory)
}
fn make_directory(parent: &File, component: &str, exclusive: bool) -> Result<File, String> {
    let part = name(component)?;
    let made = unsafe { libc::mkdirat(parent.as_raw_fd(), part.as_ptr(), 0o700) };
    if made < 0
        && (exclusive || std::io::Error::last_os_error().raw_os_error() != Some(libc::EEXIST))
    {
        return Err(
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
                "A skill with that name already exists; choose a new name".into()
            } else {
                std::io::Error::last_os_error().to_string()
            },
        );
    }
    if made == 0 {
        parent.sync_all().map_err(|error| error.to_string())?;
    }
    open_at(parent, component, true)
}
fn skill_parent(draft: &Draft, create: bool) -> Result<File, String> {
    let root = project_root(&draft.project)?;
    let provider = if create {
        make_directory(&root, provider_directory(draft.provider)?, false)?
    } else {
        open_at(&root, provider_directory(draft.provider)?, true)?
    };
    if create && draft.provider == Kind::Claude && exists(&provider, "commands")? {
        let commands = open_at(&provider, "commands", true)?;
        if exists(&commands, &format!("{}.md", draft.name))? {
            return Err(
                "A slash command in this folder already uses that name. Choose another name."
                    .into(),
            );
        }
    }
    if create {
        make_directory(&provider, "skills", false)
    } else {
        open_at(&provider, "skills", true)
    }
}

fn exists(parent: &File, component: &str) -> Result<bool, String> {
    let component = name(component)?;
    let mut metadata = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: fstatat writes only into the valid stat allocation; the result
    // is used only to test existence, never to follow a link.
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            component.as_ptr(),
            metadata.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } == 0
    {
        return Ok(true);
    }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ENOENT) {
        Ok(false)
    } else {
        Err(error.to_string())
    }
}
fn unlink(parent: &File, component: &str, directory: bool) -> Result<(), String> {
    let part = name(component)?;
    if unsafe {
        libc::unlinkat(
            parent.as_raw_fd(),
            part.as_ptr(),
            if directory { libc::AT_REMOVEDIR } else { 0 },
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn owned(file: &mut File, saved: &SavedSkill) -> Result<bool, String> {
    if identity(file)? != saved.file || !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes.len() <= MAX_BYTES && hash(&bytes) == saved.digest)
}

/// Publish a complete new file without ever replacing a pre-existing name.
#[cfg(any(test, feature = "test-support"))]
pub fn save(draft: Draft, known_commands: &[String]) -> Result<SavedSkill, String> {
    save_before_publish(draft, known_commands, |_| {}, || Ok(()))
}

fn save_before_publish<T>(
    draft: Draft,
    known_commands: &[String],
    before_publish: impl FnOnce(&Path),
    check: impl FnOnce() -> Result<T, String>,
) -> Result<SavedSkill, String> {
    let text = render(&draft, known_commands)?;
    let parent = skill_parent(&draft, true)?;
    let directory = make_directory(&parent, &draft.name, true)?;
    let folder_id = identity(&directory)?;
    let temporary = format!(".vorkspace-{}", crate::session::new_id());
    let part = name(&temporary)?;
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            part.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut file = unsafe { File::from_raw_fd(fd) };
    let result = (|| {
        file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        let mut saved = SavedSkill {
            path: destination(&draft)?,
            digest: hash(text.as_bytes()),
            directory: folder_id,
            file: identity(&file)?,
            draft: draft.clone(),
            durability_warning: None,
        };
        before_publish(&saved.path);
        let current_parent = skill_parent(&draft, false)?;
        if identity(&current_parent)? != identity(&parent)?
            || identity(&open_at(&current_parent, &draft.name, true)?)? != identity(&directory)?
        {
            return Err("The destination changed while saving; no skill was published".into());
        }
        if !owned(&mut open_at(&directory, &temporary, false)?, &saved)? {
            return Err("The temporary skill changed. No skill was published".into());
        }
        let target = name("SKILL.md")?;
        let store = check()?;
        if unsafe {
            libc::linkat(
                directory.as_raw_fd(),
                part.as_ptr(),
                directory.as_raw_fd(),
                target.as_ptr(),
                0,
            )
        } < 0
        {
            return Err("The destination already has a skill file; nothing was overwritten".into());
        }
        drop(store);
        saved.durability_warning = directory
            .sync_all()
            .err()
            .map(|error| format!("The file was saved, but flushing its folder failed. {error}"));
        Ok(saved)
    })();
    if identity(&file).is_ok_and(|original| {
        open_at(&directory, &temporary, false).and_then(|current| identity(&current))
            == Ok(original)
    }) {
        let _ = unlink(&directory, &temporary, false);
    }
    if result.is_err()
        && open_at(&parent, &draft.name, true).and_then(|f| identity(&f)) == Ok(folder_id)
    {
        let _ = unlink(&parent, &draft.name, true);
    }
    result
}

fn rename_exclusive(directory: &File, from: &str, to: &str) -> Result<(), String> {
    let from = name(from)?;
    let to = name(to)?;
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            directory.as_raw_fd(),
            from.as_ptr(),
            directory.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            directory.as_raw_fd(),
            from.as_ptr(),
            directory.as_raw_fd(),
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}

/// Atomically move the current name aside, then verify ownership again before
/// deleting. A replacement racing Undo is restored without overwriting a newer
/// name; a failed restore preserves its bytes in the reported quarantine path.
#[cfg(any(test, feature = "test-support"))]
pub fn undo(saved: &SavedSkill) -> Result<Option<String>, String> {
    undo_before_move(saved, || {}, || Ok(()), File::sync_all)
}

fn at_destination(saved: &SavedSkill) -> bool {
    skill_parent(&saved.draft, false)
        .and_then(|parent| open_at(&parent, &saved.draft.name, true))
        .and_then(|directory| identity(&directory))
        == Ok(saved.directory)
}

fn undo_before_move<T>(
    saved: &SavedSkill,
    before_move: impl FnOnce(),
    check: impl FnOnce() -> Result<T, String>,
    sync: impl FnOnce(&File) -> std::io::Result<()>,
) -> Result<Option<String>, String> {
    let parent = skill_parent(&saved.draft, false)?;
    let directory = open_at(&parent, &saved.draft.name, true)?;
    if identity(&directory)? != saved.directory {
        return Err("The skill directory changed; Undo will leave it alone".into());
    }
    if !owned(&mut open_at(&directory, "SKILL.md", false)?, saved)? {
        return Err("The skill file changed; Undo will leave it alone".into());
    }
    before_move();
    if !at_destination(saved) {
        return Err(
            "The shared folder or skill directory moved. Undo will leave the file alone.".into(),
        );
    }
    let temporary = format!(".vorkspace-undo-{}", crate::session::new_id());
    let store = check()?;
    rename_exclusive(&directory, "SKILL.md", &temporary)?;
    drop(store);
    let unchanged =
        open_at(&directory, &temporary, false).and_then(|mut file| owned(&mut file, saved));
    if unchanged != Ok(true) || !at_destination(saved) {
        if rename_exclusive(&directory, &temporary, "SKILL.md").is_err() {
            return Err(format!(
                "The skill changed during Undo. Its bytes are preserved at {}",
                saved.path.with_file_name(&temporary).display()
            ));
        }
        return Err("The skill changed during Undo; the current file was preserved".into());
    }
    if let Err(error) = unlink(&directory, &temporary, false) {
        if rename_exclusive(&directory, &temporary, "SKILL.md").is_ok() {
            return Err(format!(
                "Undo could not remove the file. The original was restored. {error}"
            ));
        }
        return Ok(Some(format!("The skill was removed from its original path, but the old file is still at {}. {error}",saved.path.with_file_name(&temporary).display())));
    }
    // Nothing after unlink can turn this back into an unsent Undo.
    let flush = sync(&directory);
    if open_at(&parent, &saved.draft.name, true).and_then(|f| identity(&f)) == Ok(saved.directory)
        && unlink(&parent, &saved.draft.name, true).is_ok()
    {
        let _ = parent.sync_all();
    }
    Ok(flush
        .err()
        .map(|error| format!("The skill was removed, but flushing its folder failed. {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    fn draft(project: &Path, provider: Kind) -> Draft {
        Draft {
            project: project
                .canonicalize()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            provider,
            name: "build-check".into(),
            description: "Check a project's build before review".into(),
            body: "1. Run the configured build.\n2. Review its output.".into(),
        }
    }

    fn indexed(store: &mut Store, project: &str) -> (Roster, BotWorkRecord) {
        use crate::bot::{Bot, BotTask, RequestOrigin, TaskResult};
        let lead = store.create("codex", project).unwrap().id;
        let worker = store.create("codex", project).unwrap().id;
        let mut roster = Roster::default();
        roster.bots.push(Bot {
            session_id: Some(lead),
            projects: vec![project.into()],
            ..Default::default()
        });
        roster.save(store).unwrap();
        store
            .deliver_test_prompt(lead, 0, "request", "Review this build")
            .unwrap();
        store
            .deliver_test_prompt(worker, 0, "task", "Check the build")
            .unwrap();
        store
            .write_rows(
                worker,
                1,
                &[crate::transcript::Row {
                    role: "assistant".into(),
                    text: "The build passed".into(),
                    first: true,
                    sent_at: None,
                }],
            )
            .unwrap();
        let origin = RequestOrigin {
            session: lead,
            message_id: "request".into(),
        };
        roster.bots[0].tasks.push(BotTask {
            ticket: None,
            queued_prompt: None,
            session: worker,
            request_origin: Some(origin.clone()),
            title: "Build".into(),
            started_at: 1,
            message_id: Some("task".into()),
            peer_request: None,
            peer_hop: 0,
            result: Some(TaskResult {
                outcome: TaskOutcome::Done,
                finished_at: 2,
                summary: "Passed".into(),
                end_row: Some(2),
                history_revision: Some(store.session_history_revision(worker).unwrap()),
                batch: None,
                delivered: true,
            }),
        });
        roster.save(store).unwrap();
        let record = store
            .bot_request_work(&origin, None, 10)
            .unwrap()
            .work
            .remove(0);
        (roster, record)
    }

    #[test]
    fn legacy_reassigned_and_no_longer_entitled_tasks_cannot_publish_a_skill() {
        let project = tempfile::tempdir().unwrap();
        let draft = draft(project.path(), Kind::Codex);
        let mut store = Store::test(Path::new(":memory:")).unwrap();
        let (mut roster, record) = indexed(&mut store, &draft.project);
        assert!(eligible(&record));
        assert!(task_project(&store, &record).is_ok());
        roster.bots[0].tasks[0].result.as_mut().unwrap().batch = Some("delivery-batch".into());
        roster.bots[0].tasks[0].result.as_mut().unwrap().delivered = false;
        roster.save(&store).unwrap();
        assert!(
            task_project(&store, &record).is_ok(),
            "delivery metadata does not replace the successful attempt"
        );
        let store = std::sync::Arc::new(std::sync::Mutex::new(store));
        let mut legacy = record.clone();
        legacy.evidence = None;
        assert!(!eligible(&legacy));
        assert!(save_task(&store, &legacy, draft.clone(), &[]).is_err());
        roster.bots[0].projects.clear();
        roster.save(&locked(&store).unwrap()).unwrap();
        assert!(save_task(&store, &record, draft.clone(), &[]).is_err());
        assert!(!project.path().join(".agents").exists());
        roster.bots[0].projects = vec![draft.project.clone()];
        roster.bots[0].tasks[0].message_id = Some("continued".into());
        roster.bots[0].tasks[0].result = None;
        roster.save(&locked(&store).unwrap()).unwrap();
        assert!(save_task(&store, &record, draft, &[]).is_err());
        assert!(!project.path().join(".agents").exists());
    }
    #[test]
    fn undo_survives_a_continuation_but_still_requires_the_same_live_assignment() {
        let dir = tempfile::tempdir().unwrap();
        let draft = draft(dir.path(), Kind::Codex);
        let mut store = Store::test(Path::new(":memory:")).unwrap();
        let (mut roster, record) = indexed(&mut store, &draft.project);
        let db = std::sync::Arc::new(std::sync::Mutex::new(store));
        let saved = save_task(&db, &record, draft.clone(), &[]).unwrap();
        let original = std::fs::read(&saved.path).unwrap();
        let bot = &mut roster.bots[0];
        bot.tasks[0].message_id = Some("new-attempt".into());
        bot.tasks[0].result = None;
        bot.projects.clear();
        roster.save(&locked(&db).unwrap()).unwrap();
        assert!(undo_task(&db, &record, &saved).is_err());
        assert_eq!(std::fs::read(&saved.path).unwrap(), original);

        roster.bots[0].projects = vec![draft.project.clone()];
        roster.save(&locked(&db).unwrap()).unwrap();
        assert!(task_project(&locked(&db).unwrap(), &record).is_err());
        let mut wrong_bot = record.clone();
        wrong_bot.bot_id = "different".into();
        assert!(undo_task(&db, &wrong_bot, &saved).is_err());
        assert_eq!(std::fs::read(&saved.path).unwrap(), original);
        assert!(undo_task(&db, &record, &saved).unwrap().is_none());
        assert!(!saved.path.exists());
    }

    #[test]
    fn front_matter_preserves_names_that_yaml_would_treat_as_other_types() {
        let project = tempfile::tempdir().unwrap();
        let mut draft = draft(project.path(), Kind::Claude);
        draft.description = "Use after checking \"reports\" in drive C:".into();
        for name in ["null", "false", "0123", "2026-12-01"] {
            draft.name = name.into();
            let text = render(&draft, &[]).unwrap();
            let mut lines = text.lines();
            assert_eq!(lines.next(), Some("---"));
            for (key, expected) in [
                ("name: ", name),
                ("description: ", draft.description.as_str()),
            ] {
                let value = lines.next().unwrap().strip_prefix(key).unwrap();
                assert_eq!(serde_json::from_str::<String>(value).unwrap(), expected);
            }
            assert_eq!(lines.next(), Some("---"));
        }
    }

    #[test]
    fn saves_exact_preview_for_each_provider_without_overwriting_and_can_undo() {
        for provider in [Kind::Codex, Kind::Claude] {
            let project = tempfile::tempdir().unwrap();
            let draft = draft(project.path(), provider);
            let text = render(&draft, &[]).unwrap();
            let saved = save(draft.clone(), &[]).unwrap();
            assert_eq!(std::fs::read_to_string(&saved.path).unwrap(), text);
            assert!(save(draft.clone(), &[]).is_err());
            undo(&saved).unwrap();
            assert!(!saved.path.exists());
            assert!(save(draft, &[]).is_ok());
        }
    }
    #[test]
    fn invalid_names_reserved_commands_and_oversized_content_never_create_files() {
        let project = tempfile::tempdir().unwrap();
        let mut draft = draft(project.path(), Kind::Codex);
        let mut account_wide = draft.clone();
        account_wide.project = "/".into();
        assert!(render(&account_wide, &[]).is_err());
        if let Some(home) = crate::user_home() {
            account_wide.project = home.to_string_lossy().into_owned();
            assert!(render(&account_wide, &[]).is_err());
        }
        for invalid in [
            "../outside",
            "/tmp/file",
            ".hidden",
            "UPPER",
            "a--b",
            "-name",
            "plan",
            "review",
        ] {
            draft.name = invalid.into();
            assert!(save(draft.clone(), &[]).is_err());
        }
        draft.name = "build-check".into();
        assert!(save(draft.clone(), &["build-check".into()]).is_err());
        draft.body = "x".repeat(MAX_BYTES);
        assert!(save(draft, &[]).is_err());
        assert!(!project.path().join(".agents").exists());
    }
    #[test]
    fn symlinked_directories_and_changed_files_are_preserved() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), project.path().join(".agents")).unwrap();
        let draft = draft(project.path(), Kind::Codex);
        assert!(save(draft.clone(), &[]).is_err());
        assert!(!outside.path().join("skills").exists());
        std::fs::remove_file(project.path().join(".agents")).unwrap();
        let saved = save(draft, &[]).unwrap();
        std::fs::write(&saved.path, "user edits").unwrap();
        assert!(undo(&saved).is_err());
        assert_eq!(std::fs::read_to_string(&saved.path).unwrap(), "user edits");
        std::fs::remove_file(&saved.path).unwrap();
        symlink(outside.path().join("untouched"), &saved.path).unwrap();
        assert!(undo(&saved).is_err());
        assert!(std::fs::symlink_metadata(&saved.path)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn a_parent_symlink_swap_before_publication_does_not_redirect_the_write() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let draft = draft(project.path(), Kind::Codex);
        let root = PathBuf::from(&draft.project);
        let result = save_before_publish(
            draft,
            &[],
            |_| {
                std::fs::rename(root.join(".agents"), root.join("held-agents")).unwrap();
                symlink(outside.path(), root.join(".agents")).unwrap();
            },
            || Ok(()),
        );
        assert!(result.is_err());
        assert!(!outside.path().join("skills").exists());
        assert!(!root
            .join("held-agents/skills/build-check/SKILL.md")
            .exists());
    }

    #[test]
    fn undo_never_follows_a_moved_project_to_an_external_symlink() {
        let parent = tempfile::tempdir().unwrap();
        let project = parent.path().canonicalize().unwrap().join("project");
        std::fs::create_dir(&project).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let saved = save(draft(&project, Kind::Codex), &[]).unwrap();
        let moved = project.with_file_name("moved-project");
        std::fs::rename(&project, &moved).unwrap();
        symlink(outside.path(), &project).unwrap();
        assert!(undo(&saved).is_err());
        assert!(moved.join(".agents/skills/build-check/SKILL.md").exists());
        assert!(!outside.path().join(".agents").exists());
    }

    #[test]
    fn an_undo_flush_failure_still_reports_the_removed_command() {
        let project = tempfile::tempdir().unwrap();
        let saved = save(draft(project.path(), Kind::Codex), &[]).unwrap();
        let warning = undo_before_move(
            &saved,
            || {},
            || Ok(()),
            |_| Err(std::io::Error::other("offline")),
        )
        .unwrap();
        assert!(warning.unwrap().contains("removed"));
        assert!(!saved.path.exists());
    }

    #[test]
    fn save_and_undo_recheck_at_publication_and_leave_newer_work_alone() {
        let project = tempfile::tempdir().unwrap();
        let draft = draft(project.path(), Kind::Codex);
        let revoked = || Err::<(), String>("Project access changed".into());
        assert!(save_before_publish(draft.clone(), &[], |_| {}, revoked).is_err());
        assert!(!destination(&draft).unwrap().exists());
        let saved = save(draft.clone(), &[]).unwrap();
        assert!(undo_before_move(&saved, || {}, revoked, File::sync_all).is_err());
        assert_eq!(
            std::fs::read_to_string(&saved.path).unwrap(),
            render(&draft, &[]).unwrap()
        );
    }

    #[test]
    fn a_replaced_temporary_file_is_neither_published_nor_removed() {
        let project = tempfile::tempdir().unwrap();
        let draft = draft(project.path(), Kind::Codex);
        let path = destination(&draft).unwrap();
        let result = save_before_publish(
            draft,
            &[],
            |path| {
                let dir = path.parent().unwrap();
                let staged = std::fs::read_dir(dir)
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path();
                std::fs::remove_file(&staged).unwrap();
                std::fs::write(&staged, "Newer file").unwrap();
            },
            || Ok(()),
        );
        assert!(result.is_err());
        assert!(!path.exists());
        let entry = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read_to_string(entry.path()).unwrap(), "Newer file");
    }

    #[test]
    fn a_legacy_claude_slash_command_is_never_shadowed_by_export() {
        let project = tempfile::tempdir().unwrap();
        let commands = project.path().join(".claude/commands");
        std::fs::create_dir_all(&commands).unwrap();
        std::fs::write(commands.join("build-check.md"), "Existing command").unwrap();
        assert!(save(draft(project.path(), Kind::Claude), &[]).is_err());
        assert_eq!(
            std::fs::read_to_string(commands.join("build-check.md")).unwrap(),
            "Existing command"
        );
        assert!(!project.path().join(".claude/skills/build-check").exists());
    }

    #[test]
    fn a_directory_moved_outside_the_project_during_undo_keeps_its_file() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let saved = save(draft(project.path(), Kind::Codex), &[]).unwrap();
        let original = Path::new(&saved.draft.project).join(".agents");
        let moved = outside.path().join("moved-agents");
        assert!(undo_before_move(
            &saved,
            || {
                std::fs::rename(&original, &moved).unwrap();
                symlink(&moved, &original).unwrap();
            },
            || Ok(()),
            File::sync_all
        )
        .is_err());
        assert_eq!(
            std::fs::read_to_string(moved.join("skills/build-check/SKILL.md")).unwrap(),
            render(&saved.draft, &[]).unwrap()
        );
    }
    #[test]
    fn bounded_display_titles_and_summaries_do_not_change_task_attempt_identity() {
        let project = tempfile::tempdir().unwrap();
        let draft = draft(project.path(), Kind::Codex);
        let mut store = Store::test(Path::new(":memory:")).unwrap();
        let (mut roster, record) = indexed(&mut store, &draft.project);
        roster.bots[0].tasks[0].title = "T".repeat(180);
        roster.bots[0].tasks[0].result.as_mut().unwrap().summary = format!("{}…", "S".repeat(480));
        roster.save(&store).unwrap();
        let bounded = store
            .bot_work_record(&record.origin, &record.id)
            .unwrap()
            .unwrap();
        let BotWorkKind::Task { task } = &bounded.kind else {
            panic!("task")
        };
        assert!(task.title.chars().count() < roster.bots[0].tasks[0].title.chars().count());
        assert!(
            task.result.as_ref().unwrap().summary.chars().count()
                < roster.bots[0].tasks[0]
                    .result
                    .as_ref()
                    .unwrap()
                    .summary
                    .chars()
                    .count()
        );
        assert!(task_project(&store, &bounded).is_ok());
        assert!(
            task_project(&store, &record).is_ok(),
            "display edits preserve an already open draft"
        );
    }
}
