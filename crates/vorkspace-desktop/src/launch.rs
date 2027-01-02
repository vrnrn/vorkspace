//! Resolve the invocation and prepare startup state before VorkUI starts.
use crate::{fixtures, shell::PreparedCore, workspace::Workspace};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
use vorkspace_core::store::{Database, HistorySource};
use vorkspace_core::{
    store::{Session, SessionSidebarMetadata, Store},
    transcript::Transcript,
};
use vorkspace_runtime::runtime::runner::{Address, Feed, Link, Remote};

const HELP: &str =
    "vorkspace-desktop [--cwd PATH] [--dev-data | --vorkspace-data | --vorkspace-db PATH]
The default database uses the current format folder under ~/Library/Application Support/Vorkspace Local.
--dev-data opens an isolated development database.
--vorkspace-data selects the default Vorkspace database.
--vorkspace-db PATH opens a current database or creates one in an empty directory.
--fixture, --chat-fixture and --visual-fixture add local samples to isolated development data only.
--remote HOST shows the saved chats of Vorkspace on another Mac, read-only, over SSH.
--remote-app PATH and --remote-db PATH name its executable and database there.
visual docs prints the native visual SDK reference.
visual check/show --input FILE validates or publishes native session visuals.
visual-mcp runs the session visual tool server over standard input/output.
--check-data validates and lists the selected store read-only, then exits.
With --remote it checks the connection and how long opening a chat takes.";

/// Where a release build is installed.
const REMOTE_APP: &str = "/Applications/vorkspace.app/Contents/MacOS/vorkspace-desktop";

#[derive(Debug, PartialEq, Eq)]
enum DataSource {
    Desktop(Option<PathBuf>),
    Development,
}

#[derive(Debug, Default)]
struct Samples {
    long: bool,
    chat: bool,
    visual: bool,
}

#[derive(Debug)]
struct Options {
    source: DataSource,
    cwd: Option<PathBuf>,
    check_data: bool,
    samples: Samples,
    remote: Option<Address>,
}

impl Options {
    fn parse(
        mut args: impl Iterator<Item = String>,
        mut desktop: bool,
    ) -> Result<Option<Self>, String> {
        let mut desktop_db = None;
        let mut cwd = None;
        let mut check_data = false;
        let mut samples = Samples::default();
        let mut remote = None;
        let mut remote_app = None;
        let mut remote_db = None;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--fixture" => samples.long = true,
                "--chat-fixture" => samples.chat = true,
                "--visual-fixture" => samples.visual = true,
                "--dev-data" => desktop = false,
                "--vorkspace-data" => desktop = true,
                "--vorkspace-db" => {
                    desktop = true;
                    desktop_db = Some(args.next().ok_or("--vorkspace-db needs a path")?.into());
                }
                "--check-data" => check_data = true,
                "--cwd" => cwd = Some(args.next().ok_or("--cwd needs a path")?.into()),
                "--remote" => remote = Some(args.next().ok_or("--remote needs an SSH host")?),
                "--remote-app" => {
                    remote_app = Some(args.next().ok_or("--remote-app needs a path")?)
                }
                "--remote-db" => remote_db = Some(args.next().ok_or("--remote-db needs a path")?),
                "--help" | "-h" => return Ok(None),
                _ => return Err(format!("Unknown option: {arg}")),
            }
        }
        if desktop && samples.requested() {
            return Err(
                "Fixtures require --dev-data; they cannot be written into your vorkspace database."
                    .into(),
            );
        }
        if remote.is_none() && (remote_app.is_some() || remote_db.is_some()) {
            return Err("--remote-app and --remote-db need --remote HOST.".into());
        }
        Ok(Some(Self {
            remote: remote.map(|host| Address {
                host,
                app: remote_app.unwrap_or_else(|| REMOTE_APP.into()),
                database: remote_db,
            }),
            source: if desktop {
                DataSource::Desktop(desktop_db)
            } else {
                DataSource::Development
            },
            cwd,
            check_data,
            samples,
        }))
    }
}

impl DataSource {
    fn database(&self) -> Result<PathBuf, String> {
        let home = vorkspace_core::user_home();
        let desktop = || {
            home.as_deref()
                .map(|h| default_database(h, "Vorkspace Local"))
        };
        match self {
            Self::Desktop(path) => path.clone().or_else(desktop).ok_or_else(|| {
                "Could not locate your home directory for the desktop database.".into()
            }),
            Self::Development => {
                let database = std::env::var_os("VORKSPACE_DEV_DATA_DIR")
                    .filter(|path| !path.is_empty())
                    .map(|dir| PathBuf::from(dir).join("vorkspace.db"))
                    .or_else(|| home.as_deref().map(|h| default_database(h, "Vorkspace Local Development")))
                    .ok_or("Could not locate your home directory. Set VORKSPACE_DEV_DATA_DIR to an isolated directory.")?;
                if desktop().is_some_and(|path| same_database(&database, &path)) {
                    return Err("The isolated development directory points at the desktop database. Choose a separate VORKSPACE_DEV_DATA_DIR.".into());
                }
                Ok(database)
            }
        }
    }
}

fn default_database(home: &Path, folder: &str) -> PathBuf {
    home.join("Library/Application Support")
        .join(folder)
        .join("format-10")
        .join("vorkspace.db")
}

fn same_database(left: &Path, right: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    if std::fs::metadata(left)
        .ok()
        .zip(std::fs::metadata(right).ok())
        .is_some_and(|(left, right)| left.dev() == right.dev() && left.ino() == right.ino())
    {
        return true;
    }
    database_location(left)
        .zip(database_location(right))
        .is_some_and(|(left, right)| left == right)
}

/// Resolve the existing part of a path even before its database is created.
fn database_location(path: &Path) -> Option<PathBuf> {
    let absolute = std::path::absolute(path).ok()?;
    let (ancestor, mut location) = absolute.ancestors().find_map(|ancestor| {
        ancestor
            .canonicalize()
            .ok()
            .map(|resolved| (ancestor, resolved))
    })?;
    for component in absolute.strip_prefix(ancestor).ok()?.components() {
        match component {
            std::path::Component::Normal(name) => location.push(name),
            std::path::Component::ParentDir => {
                location.pop();
            }
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(location)
}

impl Samples {
    fn requested(&self) -> bool {
        self.long || self.chat || self.visual
    }

    fn seed(&self, db: &mut Store, cwd: &str) -> Result<(), String> {
        let mut save = |title, history: Transcript| {
            let session = db.create("codex", cwd)?;
            db.title(session.id, title)?;
            db.write_rows(session.id, 0, &history.rows)
        };
        if self.long {
            let mut history = Transcript::default();
            let started = Instant::now();
            for i in 0..10_000 {
                history.begin(if i % 2 == 0 { "user" } else { "assistant" });
                history.append(&format!("Message {i:05} · Native transcript stress fixture.\nUnicode stays intact: 🙂 漢字 café. Scroll up while another session streams.\nThis message is local fixture data; sending resumes a new real provider conversation."));
            }
            let count = history.rows.len();
            save("Scroll lab · 10,000 messages", history)?;
            eprintln!("Seeded {count} rows in {:?}", started.elapsed());
        }
        if self.chat {
            save("Native chat · Markdown and tools", fixtures::chat())?;
        }
        if self.visual {
            save(
                "Native visuals · Controls, charts and drawings",
                fixtures::visuals(),
            )?;
        }
        Ok(())
    }
}

pub(crate) struct Startup {
    pub db: Database,
    pub runner: Result<vorkspace_runtime::runtime::runner::Endpoint, String>,
    pub active: Vec<vorkspace_runtime::runtime::runner::ActiveRun>,
    pub sessions: Vec<Session>,
    pub metadata: SessionSidebarMetadata,
    pub core: PreparedCore,
    pub workspace: Workspace,
    pub diagnostics_path: Option<PathBuf>,
}

pub(crate) enum Launch {
    App(Box<Startup>),
    Remote(Address),
}

pub(crate) fn prepare() -> Option<Launch> {
    let mut args = std::env::args().skip(1).peekable();
    match args.peek().map(String::as_str) {
        Some("--vorkspace-runner") => {
            let path = args.nth(1).unwrap_or_else(|| fail("Missing database.", 2));
            vorkspace_runtime::runtime::runner::serve_database(Path::new(&path))
                .unwrap_or_else(|error| fail(&error, 1));
            return None;
        }
        Some("--vorkspace-relay") => {
            let build = args.nth(1).unwrap_or_else(|| fail("Missing build.", 2));
            let database = args
                .next()
                .map(PathBuf::from)
                .map_or_else(|| DataSource::Desktop(None).database(), Ok);
            database
                .and_then(|path| vorkspace_runtime::runtime::runner::relay(&build, &path))
                .unwrap_or_else(|error| fail(&error, 1));
            return None;
        }
        Some("visual-mcp") => {
            vorkspace_core::visual_bridge::mcp_stdio().unwrap_or_else(|error| fail(&error, 1));
            return None;
        }
        Some("visual" | "app") => {
            let visual = args.next().as_deref() == Some("visual");
            let rest = args.collect::<Vec<_>>();
            let result = if visual {
                vorkspace_core::visual_bridge::client(&rest)
            } else {
                vorkspace_core::bot::bridge::client(&rest)
            };
            let value =
                result.unwrap_or_else(|error| serde_json::json!({"ok":false,"error":error}));
            println!("{value}");
            if value["ok"] == false {
                std::process::exit(1);
            }
            return None;
        }
        _ => {}
    }

    let Some(options) = Options::parse(args, bundle_uses_desktop_data().unwrap_or(true))
        .unwrap_or_else(|error| fail(&error, 2))
    else {
        println!("{HELP}");
        return None;
    };
    if let Some(address) = options.remote {
        if !options.check_data {
            return Some(Launch::Remote(address));
        }
        check_remote(&address).unwrap_or_else(|error| fail(&error, 1));
        return None;
    }
    let database = options
        .source
        .database()
        .unwrap_or_else(|error| fail(&error, 2));
    let db = if options.check_data {
        Store::read_vorkspace(&database)
    } else {
        open_app_store(&database)
    }
    .unwrap_or_else(|error| fail(&format!("Cannot open {}: {error}", database.display()), 1));
    if options.check_data {
        let count = db.check_data().unwrap_or_else(|error| fail(&error, 1));
        eprintln!(
            "Database: {}\n{} saved sessions.",
            database.display(),
            count
        );
        return None;
    }
    let startup = prepare_startup(db, &database, options).unwrap_or_else(|error| fail(&error, 1));
    Some(Launch::App(Box::new(startup)))
}

fn check_remote(address: &Address) -> Result<(), String> {
    let began = Instant::now();
    let (remote, feed) = Remote::connect(address).map_err(|error| error.message)?;
    let Ok(Feed::All(mut saved)) = feed.recv_blocking() else {
        return Err("The connection to that Mac was lost.".into());
    };
    eprintln!("{} saved sessions in {:?}.", saved.len(), began.elapsed());
    saved.sort_by_key(|saved| std::cmp::Reverse(saved.session.updated_at));
    let link = Link::default();
    link.set(Some(remote));
    for saved in saved.iter().filter(|s| s.session.has_messages).take(20) {
        let began = Instant::now();
        let page = link.history_page(saved.session.id, None, 10)?;
        let bytes: usize = page.rows.iter().map(|row| row.text.len()).sum();
        let took = began.elapsed();
        eprintln!(
            "Session {}: {bytes} bytes of text in {took:?}",
            saved.session.id
        );
    }
    Ok(())
}

// Directory ownership spans the database, Bot homes and attachments.
// Serialize first publication even when two launches choose different filenames.
fn open_app_store(database: &Path) -> Result<Store, String> {
    if database.try_exists().map_err(|e| e.to_string())? {
        return Store::open_vorkspace(database);
    }
    let parent = database
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let directory = std::fs::File::open(parent).map_err(|e| e.to_string())?;
    directory.lock().map_err(|e| e.to_string())?;
    if !database.try_exists().map_err(|e| e.to_string())? {
        for entry in parent.read_dir().map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            if name != ".DS_Store" && !vorkspace_core::store::initialization_file(&name) {
                return Err(format!(
                    "Choose an empty Vorkspace data folder. {} already contains files.",
                    parent.display()
                ));
            }
        }
    }
    Store::open_vorkspace(database)
}

fn prepare_startup(mut db: Store, database: &Path, options: Options) -> Result<Startup, String> {
    // Failure to inspect another process must never make saved conversations
    // unreadable. Pause new work until the existing owner can be identified.
    let mut active = Vec::new();
    let runner =
        vorkspace_runtime::runtime::runner::Endpoint::for_database(database).and_then(|endpoint| {
            active = endpoint.active()?;
            Ok(endpoint)
        });
    db.start_attachment_cache()
        .map_err(|error| format!("Cannot prepare attachment storage: {error}"))?;
    db.recover_local_submissions()
        .map_err(|error| format!("Cannot recover pending submissions: {error}"))?;
    let saved = db.ui_state()?;
    let explicit_project = options.cwd.is_some();
    let mut sessions = db.sessions()?;
    let cwd = launch_cwd(
        options.cwd,
        matches!(options.source, DataSource::Desktop(_)) || bundle_uses_desktop_data().is_some(),
        saved.as_deref(),
        &sessions,
    );
    // Only an explicit folder supplied for a new workspace is an initial grant.
    // Never infer a grant from cwd, the last session or Finder's home directory.
    if !options.samples.requested() {
        let project =
            (explicit_project && Path::new(&cwd).is_dir() && Path::new(&cwd).parent().is_some())
                .then_some(cwd.as_str());
        db.initialize_main_bot(project)?;
    }
    let saved = db.ui_state()?;
    let core = PreparedCore::read(&db);
    if options.samples.requested() {
        options.samples.seed(&mut db, &cwd)?;
        sessions = db.sessions()?;
    }
    // With no tabs, Home owns the first frame. A conversation is created
    // only when the person starts one.
    let mut workspace = Workspace::restore_sessions(saved.as_deref(), &sessions, &cwd)?;
    workspace.apply_filesystem(&db.filesystem_roots()?);
    Ok(Startup {
        metadata: db.session_sidebar_metadata(&workspace.projects),
        db: Arc::new(Mutex::new(db)),
        runner,
        active,
        sessions,
        core,
        workspace,
        diagnostics_path: std::path::absolute(database)
            .ok()
            .and_then(|path| path.parent().map(|root| root.join("diagnostics"))),
    })
}

fn launch_cwd(
    explicit: Option<PathBuf>,
    desktop: bool,
    saved: Option<&str>,
    sessions: &[Session],
) -> String {
    let specified = explicit.is_some();
    if !specified && desktop {
        let saved_project = saved
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
            .and_then(|state| {
                state["project"]
                    .as_str()
                    .filter(|project| !project.is_empty())
                    .map(str::to_owned)
            });
        // Finder and the Dock supply no explicit working folder. On a
        // fresh install avoid silently treating the user's home as a project.
        return saved_project
            .or_else(|| sessions.first().map(|session| session.cwd.clone()))
            .unwrap_or_default();
    }
    let cwd =
        explicit.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let cwd = cwd.canonicalize().unwrap_or(cwd);
    let root = cwd.parent().is_none();
    let cwd = cwd.to_string_lossy().into_owned();
    // A development launch can still inherit `/` as its working directory.
    if specified || !root {
        return cwd;
    }
    sessions
        .iter()
        .find(|session| session.cwd != cwd)
        .map(|session| session.cwd.clone())
        .or_else(|| vorkspace_core::user_home().map(|home| home.to_string_lossy().into_owned()))
        .unwrap_or(cwd)
}

fn fail(error: &str, code: i32) -> ! {
    eprintln!("{error}");
    std::process::exit(code);
}

// Finder launches the executable directly, so Info.plist supplies its default data mode.
fn bundle_uses_desktop_data() -> Option<bool> {
    let exe = std::env::current_exe().ok()?;
    let plist = std::fs::read_to_string(exe.parent()?.parent()?.join("Info.plist")).ok()?;
    plist_data_mode(&plist)
}

fn plist_data_mode(plist: &str) -> Option<bool> {
    let rest = plist.split("<key>VorkspaceDataMode</key>").nth(1)?;
    let mode = rest
        .trim_start()
        .strip_prefix("<string>")?
        .split('<')
        .next()?;
    match mode {
        "vorkspace-data" => Some(true),
        "dev-data" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_launch_shows_home_without_creating_a_session_or_choosing_a_folder() {
        for specified in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let database = root.path().join("vorkspace.db");
            let dir = root.path().canonicalize().unwrap();
            let db = open_app_store(&database).unwrap();
            let options = Options {
                source: DataSource::Desktop(Some(database.clone())),
                cwd: specified.then(|| dir.clone()),
                check_data: false,
                samples: Samples::default(),
                remote: None,
            };
            let startup = prepare_startup(db, &database, options).unwrap();
            assert!(startup.sessions.is_empty());
            let setup = vorkspace_core::store::SetupStep::Name;
            assert_eq!(startup.workspace.setup, Some(setup));
            assert!(startup.db.lock().unwrap().sessions().unwrap().is_empty());
            assert!(startup.workspace.tabs.is_empty());
            assert_eq!(startup.workspace.active, None);
            let db = startup.db.lock().unwrap();
            let roster = vorkspace_core::bot::Roster::load(&db).unwrap();
            let [chief] = roster.bots.as_slice() else {
                panic!("expected just Chief")
            };
            assert_eq!(chief.name, "Chief");
            assert!(chief.session_id.is_none());
            assert_eq!(
                startup.workspace.main_bot.as_deref(),
                Some(chief.id.as_str())
            );
            assert_eq!(
                chief.projects,
                specified
                    .then(|| dir.to_string_lossy().to_string())
                    .into_iter()
                    .collect::<Vec<_>>()
            );
            if specified {
                assert_eq!(startup.workspace.project, dir.to_string_lossy());
            } else {
                assert!(startup.workspace.project.is_empty());
                assert!(startup.workspace.projects.is_empty());
            }
        }
    }

    #[test]
    fn a_saved_layout_restores_history_without_granting_its_folders() {
        let data = tempfile::tempdir().unwrap();
        let previous = tempfile::tempdir().unwrap();
        let folder = previous.path().canonicalize().unwrap();
        let cwd = folder.to_str().unwrap();
        let database = data.path().join("vorkspace.db");
        let db = open_app_store(&database).unwrap();
        let session = db.create("codex", cwd).unwrap();
        let mut roster = vorkspace_core::bot::Roster::default();
        let mut owner = roster.draft();
        owner.name = "Riley".into();
        let id = roster.create(owner).unwrap().id.clone();
        roster.save(&db).unwrap();
        db.save_ui_state(
            &serde_json::json!({
                "project":cwd, "projects":[cwd], "main_bot":id,
                "tabs":[session.id], "active":session.id
            })
            .to_string(),
        )
        .unwrap();
        let startup = prepare_startup(
            db,
            &database,
            Options {
                source: DataSource::Desktop(Some(database.clone())),
                cwd: Some(folder.clone()),
                check_data: false,
                samples: Samples::default(),
                remote: None,
            },
        )
        .unwrap();
        assert_eq!(startup.workspace.main_bot.as_deref(), Some(id.as_str()));
        assert_eq!(startup.workspace.active, Some(session.id));
        assert!(startup.workspace.setup.is_none());
        assert!(startup.workspace.project.is_empty());
        assert!(startup.workspace.projects.is_empty());
        let db = startup.db.lock().unwrap();
        let after = vorkspace_core::bot::Roster::load(&db).unwrap();
        assert!(after.get(&id).unwrap().projects.is_empty());
        assert_eq!(db.session(session.id).unwrap().unwrap().cwd, cwd);
        assert!(db.available_filesystem().unwrap().is_empty());
    }

    #[test]
    fn bundle_plist_selects_the_data_mode() {
        let plist = |mode: &str| {
            format!("<dict>\n<key>VorkspaceDataMode</key><string>{mode}</string>\n</dict>")
        };
        assert_eq!(plist_data_mode(&plist("vorkspace-data")), Some(true));
        assert_eq!(plist_data_mode(&plist("dev-data")), Some(false));
        assert_eq!(plist_data_mode(&plist("other")), None);
        assert_eq!(plist_data_mode("<dict></dict>"), None);
    }

    #[test]
    fn resolves_the_last_data_flag_and_rejects_missing_paths_and_desktop_samples() {
        let parse = |args: &[&str]| Options::parse(args.iter().map(|arg| (*arg).to_owned()), true);
        let args = [
            "--vorkspace-db",
            "/tmp/custom.db",
            "--dev-data",
            "--vorkspace-data",
        ];
        assert_eq!(
            parse(&args).unwrap().unwrap().source,
            DataSource::Desktop(Some("/tmp/custom.db".into()))
        );
        assert_eq!(parse(&["--cwd"]).unwrap_err(), "--cwd needs a path");
        assert!(parse(&["--fixture"]).is_err());
        let isolated = parse(&["--dev-data", "--fixture"]).unwrap().unwrap();
        assert_eq!(isolated.source, DataSource::Development);
        assert!(isolated.samples.requested());
    }

    #[test]
    fn creating_an_app_database_requires_its_own_directory() {
        let root = tempfile::tempdir().unwrap();
        let unrelated = root.path().join("existing");
        std::fs::create_dir(&unrelated).unwrap();
        let path = root.path().join("vorkspace.db");
        assert!(open_app_store(&path).is_err());
        assert!(!path.exists());
        let fresh = default_database(root.path(), "Vorkspace Local");
        let previous = root
            .path()
            .join("Library/Application Support/Vorkspace Local/vorkspace.db");
        std::fs::create_dir_all(previous.parent().unwrap()).unwrap();
        std::fs::write(&previous, b"previous data").unwrap();
        let session = open_app_store(&fresh)
            .unwrap()
            .create("codex", "/project")
            .unwrap();
        assert_eq!(
            open_app_store(&fresh).unwrap().sessions().unwrap()[0].id,
            session.id
        );
        assert_eq!(std::fs::read(previous).unwrap(), b"previous data");
    }

    #[test]
    fn concurrent_launches_share_one_database_and_one_chief_without_starting_a_chat() {
        let root = tempfile::tempdir().unwrap();
        let barrier = std::sync::Barrier::new(4);
        let results = std::thread::scope(|scope| {
            let launches = ["left.db", "right.db", "left.db", "right.db"].map(|name| {
                let path = root.path().join(name);
                let gate = &barrier;
                scope.spawn(move || {
                    gate.wait();
                    open_app_store(&path).map(|db| {
                        db.initialize_main_bot(None).unwrap();
                        let roster = vorkspace_core::bot::Roster::load(&db).unwrap();
                        let [chief] = roster.bots.as_slice() else {
                            panic!("expected one Chief across both launches");
                        };
                        assert!(chief.session_id.is_none());
                        let state: serde_json::Value =
                            serde_json::from_str(&db.ui_state().unwrap().unwrap()).unwrap();
                        assert_eq!(state["main_bot"], chief.id);
                        (name, chief.id.clone())
                    })
                })
            });
            launches.map(|t| t.join().unwrap())
        });
        let opened: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        assert_eq!(opened.len(), 2, "{results:?}");
        assert_eq!(opened[0], opened[1]);
        assert!(
            results
                .iter()
                .filter_map(|r| r.as_ref().err())
                .all(|e| e.contains("empty Vorkspace"))
        );
        let db = Store::read_vorkspace(&root.path().join(opened[0].0)).unwrap();
        assert_eq!(db.check_data().unwrap(), 0);
    }

    #[test]
    fn development_paths_reject_aliases_before_and_after_database_creation() {
        let dir = tempfile::tempdir().unwrap();
        let desktop = dir.path().join("desktop");
        let development = dir.path().join("development");
        std::fs::create_dir(&desktop).unwrap();
        std::os::unix::fs::symlink(&desktop, &development).unwrap();
        let db = desktop.join("vorkspace.db");
        assert!(same_database(&db, &development.join("vorkspace.db")));
        assert!(same_database(&db, &desktop.join("missing/../vorkspace.db")));
        assert!(!same_database(
            &db,
            &dir.path().join("isolated/vorkspace.db")
        ));
        std::fs::write(&db, "fixture").unwrap();
        let alias = dir.path().join("hardlink.db");
        std::fs::hard_link(&db, &alias).unwrap();
        assert!(same_database(&db, &alias));
    }

    #[test]
    fn another_mac_is_addressed_by_its_ssh_host_and_optional_paths() {
        let parse = |args: &[&str]| {
            Options::parse(args.iter().map(|arg| arg.to_string()), true)
                .map(|options| options.unwrap().remote)
        };
        let remote = parse(&["--remote", "mini"]).unwrap().unwrap();
        assert_eq!(
            (remote.host.as_str(), remote.app.as_str()),
            ("mini", REMOTE_APP)
        );
        assert_eq!(remote.database, None);
        let args = [
            "--remote-app",
            "bin/v",
            "--remote",
            "mini",
            "--remote-db",
            "x.db",
        ];
        let remote = parse(&args).unwrap().unwrap();
        assert_eq!(
            (remote.app.as_str(), remote.database.as_deref()),
            ("bin/v", Some("x.db"))
        );
        assert_eq!(parse(&[]).unwrap(), None);
        assert!(parse(&["--remote-app", "bin/v"]).is_err());
        assert!(parse(&["--remote"]).is_err());
    }
}
