use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn retiring_leases_releases_the_pool_before_running_destructors() {
    struct Lease {
        id: usize,
        pool: std::sync::Weak<Mutex<Vec<Lease>>>,
        retired: Arc<Mutex<Vec<usize>>>,
    }
    impl Drop for Lease {
        fn drop(&mut self) {
            let pool = self.pool.upgrade().unwrap();
            assert!(
                pool.try_lock().is_ok(),
                "retirement must not lock out reuse"
            );
            self.retired.lock().unwrap().push(self.id);
        }
    }
    let pool = Arc::new(Mutex::new(Vec::new()));
    let retired = Arc::new(Mutex::new(Vec::new()));
    for id in 0..3 {
        pool.lock().unwrap().push(Lease {
            id,
            pool: Arc::downgrade(&pool),
            retired: retired.clone(),
        });
    }
    let removed = remove_matching(&pool, |entry| entry.id != 1);
    assert!(retired.lock().unwrap().is_empty());
    assert_eq!(pool.lock().unwrap()[0].id, 1);
    drop(removed);
    assert_eq!(*retired.lock().unwrap(), [0, 2]);
    drop(remove_matching(&pool, |_| true));
    assert_eq!(*retired.lock().unwrap(), [0, 2, 1]);
}

#[test]
fn parked_keys_separate_local_owners_and_visual_sessions() {
    let mut request = Request {
        kind: Kind::Codex,
        binary: PathBuf::from("codex"),
        cwd: PathBuf::from("/project"),
        prompt: "hello".into(),
        provider_id: Some("saved-thread".into()),
        model: None,
        settings: Settings::default(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let visual = crate::visual_bridge::Server::start(101).unwrap();
    request.settings.environment = visual.environment(std::path::Path::new("/test/app"));
    let first = process::owned_turn(101, &cancel, || key(&request));
    let mut custom_environment = request.settings.environment.clone();
    custom_environment.insert("VORKSPACE_TEST_EXTRA_ENV".into(), "value".into());
    assert!(!crate::visual_bridge::reusable_environment(
        &custom_environment
    ));
    assert_ne!(first, process::owned_turn(102, &cancel, || key(&request)));
    let other_visual = crate::visual_bridge::Server::start(102).unwrap();
    request.settings.environment = other_visual.environment(std::path::Path::new("/test/app"));
    assert_ne!(first, process::owned_turn(101, &cancel, || key(&request)));
}

#[test]
fn reuses_only_the_same_conversation_and_launch_configuration() {
    const CHILD: &str = "VORKSPACE_PARKED_REUSE_TEST_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // The idle limit and pool are process-wide. Other provider tests
        // must not park competing children while this test checks reuse.
        let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "provider::parked::tests::reuses_only_the_same_conversation_and_launch_configuration",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let binary = dir.path().join("provider");
    let trace = dir.path().join("starts");
    std::fs::write(
        &binary,
        format!(
            r#"#!/usr/bin/env python3
import json,os,sys
with open({:?},'a') as f: f.write(str(os.getpid())+'\n')
def send(v): print(json.dumps(v),flush=True)
prior=None
for line in sys.stdin:
 v=json.loads(line)
 if v.get('id')==1: send({{'id':1,'result':{{}}}})
 elif v.get('method') in ('thread/start','thread/resume'):
  if prior is not None:
   assert v['method']=='thread/resume' and v['id']>prior+1
   send({{'id':prior,'result':{{'thread':{{'id':'stale-thread'}}}}}})
   send({{'id':prior+1,'error':{{'message':'stale response'}}}})
  prior=v['id']
  send({{'id':v['id'],'result':{{'thread':{{'id':'settings-thread'}}}}}})
 elif v.get('method')=='turn/start':
  assert v['params']['threadId']=='settings-thread'
  turn='turn-'+str(v['id'])
  send({{'method':'turn/started','params':{{'turn':{{'id':turn}}}}}})
  send({{'method':'item/agentMessage/delta','params':{{'turnId':turn,'itemId':'answer','delta':'ok'}}}})
  send({{'method':'turn/completed','params':{{'turn':{{'id':turn,'status':'completed'}}}}}})
"#,
            trace.to_str().unwrap()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut request = Request {
        kind: Kind::Codex,
        binary,
        cwd: dir.path().into(),
        prompt: "hello".into(),
        provider_id: None,
        model: None,
        settings: Settings::default(),
    };
    let traces = || std::fs::read_to_string(&trace).unwrap().lines().count();
    let run = |request: &Request| {
        let cancel = Arc::new(AtomicBool::new(false));
        process::owned_turn(103, &cancel, || {
            super::run(request.clone(), cancel.clone(), |_| Ok(()))
        })
        .unwrap();
    };
    run(&request);
    request.provider_id = Some("settings-thread".into());
    run(&request);
    assert_eq!(traces(), 2);
    assert!(POOL.get().is_none());
    assert!(remaining().is_none());

    configure(1, [103].into());
    let visual = crate::visual_bridge::Server::start(103).unwrap();
    request.settings.environment = visual.environment(std::path::Path::new("/test/app"));
    run(&request);
    assert_eq!(traces(), 3);
    assert!(remaining().is_some_and(|wait| wait <= RETENTION));
    drop(visual);
    let visual = crate::visual_bridge::Server::start(103).unwrap();
    request.settings.environment = visual.environment(std::path::Path::new("/test/app"));
    run(&request);
    assert_eq!(traces(), 3);

    request.model = Some("different-model".into());
    run(&request);
    assert_eq!(traces(), 4);
    let replacement = dir.path().join("replacement");
    std::fs::copy(&request.binary, &replacement).unwrap();
    std::fs::rename(&replacement, &request.binary).unwrap();
    run(&request);
    assert_eq!(traces(), 5);

    let (pid, identity) = {
        let mut entries = idle_pool().lock().unwrap();
        let pid = entries[0].wire.child.id();
        let identity = process::identity(pid).unwrap();
        entries[0].expires = Instant::now();
        (pid, identity)
    };
    pool().wake.notify_one();
    let deadline = Instant::now() + Duration::from_secs(3);
    while process::identity(pid).as_deref() == Some(identity.as_str()) {
        assert!(Instant::now() < deadline, "parked child did not expire");
        thread::sleep(Duration::from_millis(5));
    }
    assert!(remaining().is_none());
    request.settings.bot = Some(crate::agent::BotContext {
        bot: crate::bot::Bot::default(),
        root: dir.path().to_owned(),
        executable: PathBuf::from("/test/app"),
    });
    run(&request);
    run(&request);
    assert_eq!(traces(), 7);
    assert!(remaining().is_none());
    configure(0, Default::default());
    drop(remove_matching(idle_pool(), |_| true));
}
