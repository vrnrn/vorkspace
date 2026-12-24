use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
};

fn temporary() -> tempfile::TempDir {
    // macOS /var is a symlink; exercise the actual, canonical private path.
    tempfile::tempdir_in("/private/tmp").unwrap()
}
fn private_file(path: &Path, data: &[u8]) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(data).unwrap();
}
fn log_path(root: &tempfile::TempDir) -> PathBuf {
    root.path().join("diagnostics")
}
fn incident(now: Instant, millis: u64) -> Option<Incident> {
    let mut activity = Activity {
        presented: true,
        ..Default::default()
    };
    activity.begin(Work::Action("diagnostic_fixture::ForegroundWork"), now);
    activity.end(now + Duration::from_millis(millis))
}

#[test]
fn threshold_filters_frame_budget_noise_and_includes_exact_boundary() {
    let t = Instant::now();
    for millis in [0, 31, 32, 499] {
        assert!(incident(t, millis).is_none());
    }
    for millis in [500, 10_000] {
        assert!(incident(t, millis).is_some());
    }
}

#[test]
fn synthetic_ten_second_foreground_stall_persists_attribution() {
    let root = temporary();
    let path = log_path(&root);
    let startup = Instant::now();
    let run = Run::new();
    let mut sink = Sink::new(path.clone());
    sink.record(&Record::new(
        &run,
        startup,
        incident(startup, 10_000).unwrap(),
    ));
    sink.flush();
    assert!(!sink.disabled);
    drop(sink);
    let data = fs::read_to_string(path.join("hang-0.jsonl")).unwrap();
    assert_eq!(data.lines().count(), 1);
    let record: serde_json::Value = serde_json::from_str(data.trim()).unwrap();
    assert_eq!(record["stall_ms"], 10_000.0);
    assert_eq!(record["phase"], "steady");
    assert_eq!(record["contributors"][0]["kind"], "action");
    assert_eq!(
        record["contributors"][0]["name"],
        "diagnostic_fixture::ForegroundWork"
    );
    assert_eq!(record["contributors"][0]["duration_ms"], 10_000.0);
    assert_eq!(
        fs::metadata(path.join("hang-0.jsonl")).unwrap().mode() & 0o777,
        0o600
    );
}

#[test]
fn first_presentation_and_recent_deliberate_input_label_the_correct_work() {
    let start = Instant::now();
    let mut activity = Activity::default();
    activity.begin(Work::Input("mouse_move"), start);
    activity.presented = true;
    let report = activity.end(start + THRESHOLD).unwrap();
    assert!(!report.steady && !report.in_use);
    let second = start + Duration::from_secs(1);
    activity.begin(Work::Input("key_down"), second);
    let report = activity.end(second + THRESHOLD).unwrap();
    assert!(report.steady && report.in_use);
    let later = second + Duration::from_secs(61);
    activity.begin(Work::Frame, later);
    assert!(!activity.end(later + THRESHOLD).unwrap().in_use);
}

#[test]
fn record_is_allowlisted_and_bounded_even_with_escaped_type_names() {
    let startup = Instant::now();
    const LONG_NAME: &str = concat!(
        "\u{0001}\u{0001}\u{0001}\u{0001}long_static_fixture_name_abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_",
        "long_static_fixture_name_abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_abcdefghijklmnopqrstuvwxyz_"
    );
    let mut activity = Activity::default();
    activity.begin(Work::View(LONG_NAME), startup);
    for n in 1..100 {
        let start = startup + Duration::from_millis((n - 1) * 100);
        activity.begin(Work::View(LONG_NAME), start);
        assert!(activity.end(start + Duration::from_millis(n)).is_none());
        assert!(activity.longest.len() <= MAX_CONTRIBUTORS);
    }
    let timing = activity.end(startup + Duration::from_secs(10)).unwrap();
    let run = Run::new();
    let record = Record::new(&run, startup, timing);
    assert_eq!(record.contributors[0].depth, 0);
    assert_eq!(record.contributors[1].duration_ms, 99.);
    let bytes = encode(&record).unwrap();
    assert!(bytes.len() <= MAX_RECORD_BYTES);
    assert_eq!(record.contributors.len(), MAX_CONTRIBUTORS);
    assert_eq!(record.contributors_elided, 92);
    assert!(
        record
            .contributors
            .iter()
            .all(|c| c.name.as_ref().unwrap().len() <= MAX_STRING_BYTES)
    );
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let mut keys: Vec<_> = value["contributors"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["depth", "duration_ms", "kind", "name", "start_ms"]);
    assert_eq!(bounded(&"🙂".repeat(100)).len(), MAX_STRING_BYTES);
    let mut buffer = BoundedBuffer(Vec::new());
    assert!(buffer.write_all(&vec![b'x'; MAX_RECORD_BYTES]).is_err());
    assert!(buffer.0.is_empty());
}

#[test]
fn contributor_sources_remove_build_prefix_and_inputs_are_only_variants() {
    let now = Instant::now();
    let loc = std::panic::Location::caller();
    let task = Span {
        start: now,
        elapsed: Duration::from_secs(10),
        work: Work::Task(loc),
        depth: 0,
    };
    let source = Contributor::new(now, task).source.unwrap();
    assert!(source.file.ends_with("hang_diagnostics/tests.rs"));
    assert_eq!((source.line, source.column), (loc.line(), loc.column()));
    let run = Run::new();
    let active = Active::new(&run, now, task);
    let root = temporary();
    let path = log_path(&root);
    let mut sink = Sink::new(path.clone());
    sink.record(&active);
    sink.flush();
    let bytes = fs::read(path.join("hang-0.jsonl")).unwrap();
    assert!(bytes.len() <= MAX_RECORD_BYTES);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["record_kind"], "active_task");
    assert_eq!(value["elapsed_ms"], 10_000.);
    assert_eq!(value["threshold_ms"], 5000);
    assert_eq!(value["work"]["source"]["file"], source.file);
    assert!(value.get("phase").is_none());
    assert_eq!(
        source_file("/private/root/crates/vorkspace-desktop/src/fixture.rs"),
        "vorkspace-desktop/src/fixture.rs"
    );
    assert_eq!(
        source_file("crates/vorkspace-desktop/src/fixture.rs"),
        "vorkspace-desktop/src/fixture.rs"
    );
    assert_eq!(
        source_file("vendor/example/src/fixture.rs"),
        "example/src/fixture.rs"
    );
    assert_eq!(
        source_file("/other-build-root/src/fixture.rs"),
        "fixture.rs"
    );
    assert_eq!(safe_input_kind("unknown_fixture_input"), "other");
    assert_eq!(safe_input_kind("key_down"), "key_down");
}

#[test]
fn rotation_bounds_real_bytes_and_reopens_without_truncation() {
    let root = temporary();
    let path = log_path(&root);
    let mut log = storage::Log::open(&path).unwrap();
    let mut data = vec![b'x'; MAX_RECORD_BYTES];
    *data.last_mut().unwrap() = b'\n';
    for _ in 0..120 {
        log.append(&data).unwrap();
        let total: u64 = (0..3)
            .map(|i| {
                fs::metadata(path.join(format!("hang-{i}.jsonl")))
                    .map(|m| {
                        assert!(m.len() <= storage::FILE_BYTES);
                        m.len()
                    })
                    .unwrap_or(0)
            })
            .sum();
        assert!(total <= storage::FILE_BYTES * 3);
    }
    let before = fs::read(path.join("hang-0.jsonl")).unwrap();
    drop(log);
    let mut log = storage::Log::open(&path).unwrap();
    log.append(b"{}\n").unwrap();
    let after = fs::read(path.join("hang-0.jsonl")).unwrap();
    assert!(after.starts_with(&before));
    assert!(after.ends_with(b"{}\n"));
    assert_eq!(fs::read_dir(&path).unwrap().count(), 4);
}

#[test]
fn interrupted_tail_is_preserved_as_archive() {
    let root = temporary();
    let path = log_path(&root);
    let log = storage::Log::open(&path).unwrap();
    drop(log);
    fs::write(path.join("hang-0.jsonl"), b"{partial").unwrap();
    let mut log = storage::Log::open(&path).unwrap();
    log.append(b"{}\n").unwrap();
    assert_eq!(fs::read(path.join("hang-1.jsonl")).unwrap(), b"{partial");
    assert_eq!(fs::read(path.join("hang-0.jsonl")).unwrap(), b"{}\n");
}

#[test]
fn empty_polls_and_flush_do_not_create_or_grow_files() {
    let root = temporary();
    let path = log_path(&root);
    let mut sink = Sink::new(path.clone());
    for _ in 0..1000 {
        sink.flush();
    }
    assert!(!path.exists());
    let mut log = storage::Log::open(&path).unwrap();
    log.append(b"{}\n").unwrap();
    sink.writer = Some(log);
    for _ in 0..1000 {
        sink.flush();
    }
    assert_eq!(fs::metadata(path.join("hang-0.jsonl")).unwrap().len(), 3);
}

#[test]
fn concurrent_writer_fails_open_and_restart_releases_lock() {
    let root = temporary();
    let path = log_path(&root);
    let first = storage::Log::open(&path).unwrap();
    assert!(storage::Log::open(&path).is_err());
    drop(first);
    assert!(storage::Log::open(&path).is_ok());
}

#[test]
fn closed_writer_releases_lock_while_a_spawning_child_shares_it() {
    let root = temporary();
    let path = log_path(&root);
    let log = storage::Log::open(&path).unwrap();
    // dup shares the open-file description, as a descriptor copied by fork does.
    let inherited = log.duplicate_lock().unwrap();
    drop(log);
    assert!(storage::Log::open(&path).is_ok());
    drop(inherited);
}

#[test]
fn unsafe_destinations_are_rejected_without_touching_targets() {
    for name in ["hang-0.jsonl", "hang-1.jsonl", "hang-2.jsonl", "hang.lock"] {
        let root = temporary();
        let path = log_path(&root);
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let sentinel = root.path().join("sentinel");
        private_file(&sentinel, b"fixture sentinel");
        symlink(&sentinel, path.join(name)).unwrap();
        assert!(storage::Log::open(&path).is_err());
        assert_eq!(fs::read(&sentinel).unwrap(), b"fixture sentinel");
    }
    let root = temporary();
    let real = root.path().join("real");
    fs::create_dir(&real).unwrap();
    symlink(&real, log_path(&root)).unwrap();
    assert!(storage::Log::open(&log_path(&root)).is_err());
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
    let alias = root.path().join("alias");
    symlink(root.path(), &alias).unwrap();
    assert!(storage::Log::open(&alias.join("diagnostics")).is_err());
    assert!(storage::Log::open(Path::new("relative/diagnostics")).is_err());
    assert!(storage::Log::open(&root.path().join("../diagnostics")).is_err());
}

#[test]
fn hard_links_special_files_oversize_and_shared_permissions_are_rejected() {
    for case in ["hardlink", "directory", "oversize", "shared", "fifo"] {
        let root = temporary();
        let path = log_path(&root);
        let log = storage::Log::open(&path).unwrap();
        drop(log);
        let active = path.join("hang-0.jsonl");
        match case {
            "hardlink" => fs::hard_link(&active, root.path().join("alias")).unwrap(),
            "directory" => {
                fs::remove_file(&active).unwrap();
                fs::create_dir(&active).unwrap();
            }
            "oversize" => fs::OpenOptions::new()
                .write(true)
                .open(&active)
                .unwrap()
                .set_len(storage::FILE_BYTES + 1)
                .unwrap(),
            "shared" => fs::set_permissions(&active, fs::Permissions::from_mode(0o644)).unwrap(),
            "fifo" => {
                use std::os::unix::ffi::OsStrExt;
                fs::remove_file(&active).unwrap();
                let name = std::ffi::CString::new(active.as_os_str().as_bytes()).unwrap();
                assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            }
            _ => unreachable!(),
        }
        assert!(storage::Log::open(&path).is_err(), "{case}");
    }
}

#[test]
fn failure_disables_until_next_run_and_recovery_preserves_files() {
    let root = temporary();
    let path = log_path(&root);
    private_file(&path, b"fixture sentinel");
    let startup = Instant::now();
    let run = Run::new();
    let record = Record::new(&run, startup, incident(startup, 800).unwrap());
    let mut sink = Sink::new(path.clone());
    sink.record(&record);
    assert!(sink.disabled);
    assert_eq!(fs::read(&path).unwrap(), b"fixture sentinel");
    fs::remove_file(&path).unwrap();
    sink.record(&record);
    assert!(!path.exists()); // No recurring retry after the destination changes.
    let mut next_run = Sink::new(path.clone());
    next_run.record(&record);
    assert!(!next_run.disabled);
    assert!(path.join("hang-0.jsonl").exists());
    symlink(root.path().join("sentinel"), path.join("hang-2.jsonl")).unwrap();
    next_run.record(&record);
    assert!(next_run.disabled); // Rotation/append validation failures also stop capture.
}

#[test]
fn unwritable_parent_and_directory_permissions_fail_without_cleanup() {
    let root = temporary();
    let path = log_path(&root);
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let result = storage::Log::open(&path);
    fs::set_permissions(root.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(result.is_err());
    assert!(!path.exists());
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(storage::Log::open(&path).is_err());
    assert_eq!(fs::read_dir(&path).unwrap().count(), 0);
}

#[test]
fn setup_and_shutdown_keep_empty_capture_lazy() {
    let root = temporary();
    let path = log_path(&root);
    let mut cx = vorkui::TestAppContext::new();
    cx.update(|app| start(app, path.clone()));
    cx.update(|app| app.spawn(async |_: &mut vorkui::AsyncApp| {}).detach());
    cx.run_until_parked();
    drop(cx);
    assert!(!path.exists());
}

#[test]
fn writer_flushes_completed_work_and_releases_its_lock_on_shutdown() {
    let root = temporary();
    let path = log_path(&root);
    let now = Instant::now();
    let mut writer = watch::Writer::open(path.clone(), now).unwrap();
    writer.begin(Work::Paint, now);
    writer.finish(incident(now, 499));
    assert!(!path.exists());
    writer.begin(Work::Paint, now);
    writer.finish(incident(now, 900));
    drop(writer);
    let data = fs::read_to_string(path.join("hang-0.jsonl")).unwrap();
    let value: serde_json::Value = serde_json::from_str(data.trim()).unwrap();
    assert_eq!(value["stall_ms"], 900.);
    assert!(storage::Log::open(&path).is_ok());
}

#[test]
fn rotation_failure_disables_capture_and_leaves_unrelated_files() {
    let root = temporary();
    let path = log_path(&root);
    let log = storage::Log::open(&path).unwrap();
    let active = path.join("hang-0.jsonl");
    fs::OpenOptions::new()
        .write(true)
        .open(&active)
        .unwrap()
        .set_len(storage::FILE_BYTES)
        .unwrap();
    private_file(&path.join("unrelated.fixture"), b"fixture sentinel");
    let startup = Instant::now();
    let run = Run::new();
    let record = Record::new(&run, startup, incident(startup, 800).unwrap());
    let mut sink = Sink::new(path.clone());
    sink.writer = Some(log);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o500)).unwrap();
    sink.record(&record);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(sink.disabled);
    assert_eq!(fs::metadata(&active).unwrap().len(), storage::FILE_BYTES);
    assert_eq!(
        fs::read(path.join("unrelated.fixture")).unwrap(),
        b"fixture sentinel"
    );
    let mut next_run = Sink::new(path.clone());
    next_run.record(&record);
    assert!(!next_run.disabled);
    assert_eq!(
        fs::read(path.join("unrelated.fixture")).unwrap(),
        b"fixture sentinel"
    );
}
