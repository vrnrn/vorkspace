//! A real runner and a real relay process, without SSH between them.
use super::*;
use std::{path::Path, thread::JoinHandle, time::Instant};
use vorkspace_core::store::Store;

const DATABASE: &str = "VORKSPACE_TEST_RELAY_DATABASE";
const BUILD: &str = "VORKSPACE_TEST_RELAY_BUILD";
const WAIT: Duration = Duration::from_secs(10);

/// The far end, run by `connect` in a process of its own.
#[test]
fn relay_process() {
    let Some(database) = std::env::var_os(DATABASE) else {
        return;
    };
    relay::relay(&std::env::var(BUILD).unwrap(), Path::new(&database)).unwrap();
}

fn connect(
    database: &Path,
    build: &str,
) -> Result<(Remote, async_channel::Receiver<Feed>), ConnectError> {
    let name = concat!(module_path!(), "::relay_process");
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name.split_once("::").unwrap().1, "--nocapture"])
        .env(DATABASE, database)
        .env(BUILD, build);
    Remote::open(command)
}

struct Host {
    directory: tempfile::TempDir,
    runner: JoinHandle<Result<(), String>>,
}

impl Host {
    fn start() -> (Self, Store) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vorkspace.db");
        let store = Store::test(&path).unwrap();
        let (parent, child) = UnixStream::pair().unwrap();
        let runner = std::thread::spawn(move || server::serve_for(child, &path));
        read::<Result<(), String>>(&parent).unwrap().unwrap();
        (Self { directory, runner }, store)
    }
    fn database(&self) -> PathBuf {
        self.directory.path().join("vorkspace.db")
    }
}

fn chat(store: &Store, turns: usize) -> i64 {
    let id = store.create("codex", "/project").unwrap().id;
    add(store, id, turns);
    id
}

fn add(store: &Store, id: i64, turns: usize) {
    let blocks: Vec<_> = (0..turns * 2)
        .map(|at| {
            let role = ["user", "assistant"][at % 2];
            serde_json::json!({"id": format!("b{at}"), "role": role, "text": format!("row {at}")})
        })
        .collect();
    store.seed_blocks(id, &blocks).unwrap();
}

fn next(feed: &async_channel::Receiver<Feed>) -> Feed {
    let began = Instant::now();
    loop {
        match feed.try_recv() {
            Ok(change) => return change,
            Err(async_channel::TryRecvError::Empty) if began.elapsed() < WAIT => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("no change arrived: {error}"),
        }
    }
}

fn closes(feed: &async_channel::Receiver<Feed>) {
    let began = Instant::now();
    while feed.try_recv() != Err(async_channel::TryRecvError::Closed) {
        assert!(began.elapsed() < WAIT, "the feed stayed open");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_remote_window_reads_pages_and_follows_changes_until_it_leaves() {
    let (host, store) = Host::start();
    let long = chat(&store, 25);
    let other = chat(&store, 1);
    let (remote, feed) = connect(&host.database(), &relay::build()).unwrap();
    let Feed::All(all) = next(&feed) else {
        panic!("a watcher starts from everything");
    };
    let mut ids: Vec<_> = all.iter().map(|saved| saved.session.id).collect();
    ids.sort();
    assert_eq!(ids, [long, other]);

    let link = Link::default();
    assert!(link.history_page(long, None, 10).is_err());
    link.set(Some(remote));
    let page = link.history_page(long, None, 10).unwrap();
    let local = store.indexed_history_page(long, None, 10).unwrap();
    assert_eq!((page.global_start, page.rows), (30, local.rows));
    assert_eq!(page.revision, local.revision);
    let older = link.history_page(long, page.before.as_ref(), 10).unwrap();
    assert_eq!((older.global_start, older.rows.len()), (10, 20));
    assert!(link.history_page(long, None, 0).is_err());

    add(&store, other, 2);
    let revision = store.session_history_revision(other).unwrap();
    // A commit can be noticed between its writes, so wait for the last one.
    loop {
        let Feed::Changed { saved, removed } = next(&feed) else {
            panic!("only changes follow");
        };
        assert!(removed.is_empty());
        assert!(saved.iter().all(|saved| saved.session.id == other));
        if saved.iter().any(|saved| saved.revision == revision) {
            break;
        }
    }
    let mut store = store;
    store.delete(other).unwrap();
    assert_eq!(
        next(&feed),
        Feed::Changed {
            saved: vec![],
            removed: vec![other]
        }
    );

    // The runner outlives its three idle seconds only for the watcher.
    std::thread::sleep(Duration::from_secs(4));
    assert!(!host.runner.is_finished());
    link.set(None);
    let began = Instant::now();
    while !host.runner.is_finished() {
        assert!(began.elapsed() < WAIT, "the runner never retired");
        std::thread::sleep(Duration::from_millis(20));
    }
    host.runner.join().unwrap().unwrap();
}

#[test]
fn a_lost_connection_ends_the_feed_and_every_later_question() {
    let (host, store) = Host::start();
    let id = chat(&store, 1);
    let (remote, feed) = connect(&host.database(), &relay::build()).unwrap();
    next(&feed);
    end(&remote.child);
    closes(&feed);
    let link = Link::default();
    link.set(Some(remote));
    let error = link.history_page(id, None, 10).unwrap_err();
    assert!(error.contains("lost"), "{error}");
}

#[test]
fn another_build_or_missing_data_is_final_and_explained() {
    let (host, _store) = Host::start();
    let error = connect(&host.database(), "other").err().unwrap();
    assert!(!error.retry && error.message.contains("different build"));
    let missing = host.directory.path().join("none.db");
    let error = connect(&missing, &relay::build()).err().unwrap();
    assert!(!error.retry && error.message.contains("no data"));
    assert!(!missing.exists());
}

#[test]
fn ssh_gets_one_quoted_command_and_never_an_option_for_a_host() {
    let address = |host: &str| Address {
        host: host.into(),
        app: "it's here/vorkspace".into(),
        database: Some("$(touch x)".into()),
    };
    let command = address("me@mini").command().unwrap();
    let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
    let expected = format!(
        r"'it'\''s here/vorkspace' --vorkspace-relay {} '$(touch x)'",
        relay::build()
    );
    assert_eq!(args[args.len() - 3..], ["--", "me@mini", &expected]);
    for host in ["", "-oProxyCommand=x", "a b", "a\n"] {
        assert!(address(host).command().is_err(), "{host:?}");
    }
    assert_eq!(relay::build().len(), 32);
}

#[test]
fn only_an_unreachable_mac_is_worth_retrying() {
    for (code, retry) in [
        (Some(255), true),
        (None, true),
        (Some(127), false),
        (Some(2), false),
    ] {
        assert_eq!(refused(code, "detail").retry, retry, "{code:?}");
    }
}
