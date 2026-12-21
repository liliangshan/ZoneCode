//! OS process tests use disposable project roots and area profiles; no customer configuration is loaded.
use super::*;
mod attachments;
pub(super) mod checkpoints;
mod closing;
mod controls;
mod conversations;
mod fifo;
mod image_mcp;
mod mcp;
mod model_scope;
mod poison;
pub(super) mod reservations;
mod shortcuts;
mod streaming;
mod toolbar;
use crate::storage::Project;
use serde_json::{Value, json};
use std::{fs, path::Path, thread, time::Instant};

/// Two different canonical folders with the same leaf name and a private data root.
fn setup() -> (tempfile::TempDir, Store, [Project; 2], Startup) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let projects = ["first", "second"].map(|name| {
        let cwd = tmp.path().join(name).join("website");
        fs::create_dir_all(&cwd).unwrap();
        store.register(&cwd).unwrap()
    });
    // Lifecycle fixtures need a valid native binding even though their children never request HTTP.
    let provider = Uuid::new_v4();
    let rows = store
        .write_provider(
            crate::storage::ProviderEdit {
                id: provider,
                name: "Offline fixture".into(),
                protocol: crate::storage::Protocol::Anthropic,
                models: vec!["fixture".into()],
                base_url: Some("https://fixture.invalid/v1".into()),
                enabled: Some(true),
                revision: None,
            },
            true,
            None,
        )
        .unwrap();
    store
        .choose_default(provider, "fixture", rows[0].revision)
        .unwrap();
    let startup = store.recover_open().unwrap();
    (tmp, store, projects, startup)
}

/// Use the same isolated toolchain for native smoke tests on either verified CLI.
/// The optional updated fixture only supplies a binary, never the live profile.
fn isolated_runtime(store: &Store) -> Runtimes {
    let runtime = Runtimes::default();
    let program = environment::stage_fixture(store).unwrap().program.unwrap();
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let program = if let Some(binary) = std::env::var_os("ZONECODE_TEST_CLI_345") {
        let mut updated = program;
        updated.use_345_fixture(&binary);
        updated
    } else {
        program
    };
    runtime.configure(Some(program));
    runtime
}

/// The fixture is a real pipe-based child but only available through a test-local launcher.
fn fixture(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = Command::new("node");
    cmd.arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/runtime-cli.mjs"))
        .arg(plan.profile)
        .arg(plan.session.to_string())
        .arg(plan.key.1.name())
        .env_remove("NODE_OPTIONS");
    Ok(cmd)
}

/// Build an independent registry with a deterministic launcher and deadline for each test.
fn controlled(launcher: Launcher, seconds: u64) -> Runtimes {
    Runtimes {
        registry: Default::default(),
        launcher,
        timeout: Duration::from_secs(seconds),
    }
}

/// Bound all waits and print only the public process facts when an assertion fails.
fn wait(r: &Runtimes, key: Key, status: Status) -> State {
    let until = Instant::now() + Duration::from_secs(24);
    loop {
        let row = r
            .states()
            .into_iter()
            .find(|s| (s.project_id, s.chat_area) == key)
            .unwrap();
        if row.status == status {
            return row;
        }
        assert!(
            Instant::now() < until && row.status != Status::Missing && row.status != Status::Failed,
            "expected {status:?}, got {:?}, failure={:?}, generation={}, recovery_pending={}",
            row.status,
            row.failure,
            row.generation,
            row.recovery_pending
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Enable the native text interface only on this test's isolated, already initialized child.
fn ready(runtime: &Runtimes, key: Key) -> State {
    wait(runtime, key, Status::Idle);
    let registry = locked(&runtime.registry);
    let mut slot = locked(&registry.slots[&key]);
    slot.state.execution_ready = true;
    slot.state.clone()
}

/// Extract just the temporary files recorded by the controlled child in this exact area.
fn profile(store: &Store, key: Key) -> PathBuf {
    store.session(key.0, key.1).unwrap().cli_profile().unwrap()
}

/// Commit a fresh head before handoff. Tests do not inject messages through the renderer or history.
fn claim(store: &Store, key: Key, text: &str) -> Uuid {
    let owner = store.session(key.0, key.1).unwrap();
    let mut q = owner.queue().unwrap();
    let execution = Uuid::new_v4();
    let head = Uuid::new_v4();
    q.head = Some(head);
    q.version += 1;
    q.items = vec![
        json!({"itemId":head,"executionId":execution,"state":"dispatching","phase":"claimed","text":text}),
    ];
    owner.save_queue(&q).unwrap();
    execution
}

/// Four independently addressed pipes; a held head blocks only its own queue, not another area or project.
#[test]
fn four_processes_have_private_inputs_and_queues() {
    let (_tmp, store, projects, startup) = setup();
    let r = controlled(fixture, 20);
    r.restore(&store, &startup);
    let mut pids = std::collections::HashSet::new();
    let mut queues = std::collections::HashSet::new();
    let mut sessions = std::collections::HashSet::new();
    let mut turns = vec![];
    for p in &projects {
        for area in [Area::Main, Area::Parallel] {
            let key = (p.project_id, area);
            let row = wait(&r, key, Status::Idle);
            assert!(pids.insert(row.pid.unwrap()));
            assert_eq!(row.cwd.as_ref(), Some(&p.path));
            let q = store.session(key.0, key.1).unwrap().queue().unwrap();
            assert!(queues.insert(q.queue_id));
            assert!(!profile(&store, key).join("received.jsonl").exists());
            println!("before first input: {row:?}");
            turns.push((key, row));
        }
    }
    assert_eq!(r.states().len(), 4);
    r.restore(&store, &startup);
    for (n, (key, row)) in turns.iter().enumerate() {
        let text = if n == 0 {
            "hold".to_string()
        } else {
            format!("area-{n}")
        };
        let execution = claim(&store, *key, &text);
        assert!(!r.accept_claim(&store, *key, row.generation + 1, execution));
        assert!(r.accept_claim(&store, *key, row.generation, execution));
        assert!(!r.accept_claim(&store, *key, row.generation, execution));
        if n != 0 {
            wait(&r, *key, Status::Idle);
        }
    }
    for (n, (key, row)) in turns.iter().enumerate() {
        let path = profile(&store, *key).join("received.jsonl");
        let line = fs::read_to_string(path).unwrap();
        assert_eq!(line.lines().count(), 1);
        let log: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(log["pid"], row.pid.unwrap());
        assert_eq!(log["area"], key.1.name());
        assert_eq!(log["cwd"], row.cwd.as_ref().unwrap().to_str().unwrap());
        assert_eq!(
            log["text"],
            if n == 0 {
                "hold".into()
            } else {
                format!("area-{n}")
            }
        );
        assert!(sessions.insert(log["session"].to_string()));
        println!("input: {} {}", log["pid"], log["text"]);
        let registry = locked(&r.registry);
        let slot = locked(&registry.slots[key]);
        assert_eq!(slot.current.is_some(), n == 0);
        assert_eq!(slot.last_result.is_some(), n != 0);
        assert_eq!(
            slot.queue.as_ref().unwrap().queue_id,
            store
                .session(key.0, key.1)
                .unwrap()
                .queue()
                .unwrap()
                .queue_id
        );
    }
    assert_eq!(wait(&r, turns[0].0, Status::Running).pid, turns[0].1.pid);
    r.close(projects[0].project_id);
    assert_eq!(r.states().len(), 2);
    r.shutdown();
    r.restore(&store, &startup);
    assert!(r.states().is_empty());
}

/// A bad ACK never produces idle; re-opening the folder is not an instruction to retry it.
#[test]
fn isolated_failure_retry_and_stale_output() {
    let (_tmp, store, [p, _], startup) = setup();
    let id = p.project_id;
    let a = (id, Area::Main);
    let b = (id, Area::Parallel);
    let marker = profile(&store, b).join("fail");
    fs::write(&marker, []).unwrap();
    let r = controlled(fixture, 20);
    r.open(&store, &startup, id);
    let main = wait(&r, a, Status::Idle);
    let bad = wait(&r, b, Status::Failed);
    assert_eq!(bad.failure, Some(Failure::Handshake));
    assert!(bad.pid.is_none());
    fs::remove_file(marker).unwrap();
    r.open(&store, &startup, id);
    assert_eq!(wait(&r, b, Status::Failed).generation, bad.generation);
    r.retry(&store, &startup, id, b.1, bad.generation).unwrap();
    let good = wait(&r, b, Status::Idle);
    assert!(good.generation > bad.generation);
    assert_eq!(good.cwd, main.cwd);
    assert_ne!(good.pid, main.pid);
    assert_eq!(
        r.retry(&store, &startup, id, b.1, bad.generation)
            .unwrap()
            .pid,
        good.pid
    );
    assert_eq!(
        r.retry(&store, &startup, id, a.1, main.generation)
            .unwrap()
            .pid,
        main.pid
    );
    let execution = claim(&store, b, "hold");
    assert!(r.accept_claim(&store, b, good.generation, execution));
    {
        let registry = locked(&r.registry);
        let mut slot = locked(&registry.slots[&b]);
        slot.receive(
            bad.generation,
            Ok(json!({"type":"result","executionId":execution})),
        );
        slot.receive(bad.generation, Err(Failure::Exited));
        assert_eq!(slot.current, Some(execution));
        assert!(slot.last_result.is_none());
    }
    assert_eq!(wait(&r, b, Status::Running).pid, good.pid);
    let unchanged = wait(&r, a, Status::Idle);
    println!("single retry: before={main:?}, {bad:?}; after={unchanged:?}, {good:?}");
    assert_eq!(
        (unchanged.pid, unchanged.generation),
        (main.pid, main.generation)
    );
}

/// A malformed frame or stalled handshake is a failure, not a timer-based transition to idle.
#[test]
fn malformed_silent_and_exited_children() {
    let (_tmp, store, [p, _], startup) = setup();
    let a = (p.project_id, Area::Main);
    let b = (p.project_id, Area::Parallel);
    fs::write(profile(&store, a).join("silent"), []).unwrap();
    fs::write(profile(&store, b).join("invalid"), []).unwrap();
    let r = controlled(fixture, 3);
    r.open(&store, &startup, p.project_id);
    let broken = wait(&r, b, Status::Failed);
    assert_eq!(broken.failure, Some(Failure::Protocol));
    assert_eq!(wait(&r, a, Status::Starting).status, Status::Starting);
    fs::remove_file(profile(&store, b).join("invalid")).unwrap();
    r.retry(&store, &startup, b.0, b.1, broken.generation)
        .unwrap();
    let ready = wait(&r, b, Status::Idle);
    let exec = claim(&store, b, "exit");
    assert!(r.accept_claim(&store, b, ready.generation, exec));
    assert_eq!(wait(&r, b, Status::Failed).failure, Some(Failure::Exited));
    assert_eq!(wait(&r, a, Status::Failed).failure, Some(Failure::Timeout));
    assert!(r.states().iter().all(|s| s.pid.is_none()));
}

/// Missing CLI and a project archived after preflight must not create any live child.
#[test]
fn missing_and_archived_are_not_ready() {
    let (tmp, store, [mut p, other], startup) = setup();
    let r = controlled(|_| Err(Failure::Missing), 20);
    r.open(&store, &startup, other.project_id);
    assert!(
        r.states()
            .iter()
            .all(|row| row.status == Status::Missing && row.pid.is_none())
    );
    p.state = crate::storage::ProjectState::Archived;
    fs::write(
        tmp.path()
            .join(format!("data/projects/{}.json", p.project_id)),
        serde_json::to_vec(&p).unwrap(),
    )
    .unwrap();
    let r = controlled(fixture, 20);
    r.open(&store, &startup, p.project_id);
    assert!(
        r.states()
            .iter()
            .all(|row| row.failure == Some(Failure::Preparation) && row.pid.is_none())
    );
    r.close(p.project_id);
    r.open(&store, &store.recover_open().unwrap(), p.project_id);
    assert!(r.states().is_empty());
}

/// Exercise the exact picker and menu services with live subprocesses, including an alias and pending work.
#[test]
fn project_actions_do_not_duplicate_or_wake_archives() {
    use crate::storage::{ProjectAction::*, ProjectState::*};
    let (tmp, store, [p, _], mut startup) = setup();
    let id = p.project_id;
    let r = controlled(fixture, 20);
    let selected = r
        .select_folder(&store, &mut startup, &p.path, None)
        .unwrap();
    assert_eq!(selected.project_id, id);
    let pids =
        || [Area::Main, Area::Parallel].map(|a| wait(&r, (id, a), Status::Idle).pid.unwrap());
    let initial = pids();
    #[cfg(unix)]
    let alias = {
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&p.path, &alias).unwrap();
        alias
    };
    #[cfg(not(unix))]
    let alias = tmp.path().join("first/website/../website");
    assert_eq!(
        r.select_folder(&store, &mut startup, &alias, None)
            .unwrap()
            .project_id,
        id
    );
    r.project_action(&store, &mut startup, id, Open, Pin)
        .unwrap();
    r.project_action(
        &store,
        &mut startup,
        id,
        Open,
        Rename {
            name: "project label".into(),
        },
    )
    .unwrap();
    assert_eq!(initial, pids());
    assert_eq!(r.states().len(), 2);
    let session = store.session(id, Area::Main).unwrap();
    let mut q = session.queue().unwrap();
    q.items
        .push(json!({"itemId":"pending","state":"waiting","text":"never replay"}));
    q.version += 1;
    session.save_queue(&q).unwrap();
    r.project_action(&store, &mut startup, id, Open, Close)
        .unwrap();
    assert!(r.states().is_empty());
    let reopened = r
        .select_folder(&store, &mut startup, &p.path, None)
        .unwrap();
    assert_eq!(reopened.project_id, id);
    let second = pids();
    assert_eq!(
        session.queue().unwrap().paused.as_deref(),
        Some("restarted")
    );
    r.project_action(&store, &mut startup, id, Open, Archive)
        .unwrap();
    assert!(r.states().is_empty());
    let old = r.select_folder(&store, &mut startup, &alias, None).unwrap();
    assert_eq!((old.project_id, old.state), (id, Archived));
    startup.display(&store, id, Area::Parallel).unwrap();
    assert!(r.states().is_empty());
    assert_eq!(store.list_projects().unwrap().len(), 2);
    r.project_action(&store, &mut startup, id, Archived, Restore)
        .unwrap();
    let restored = pids();
    assert!(
        !profile(&store, (id, Area::Main))
            .join("received.jsonl")
            .exists()
    );
    assert_eq!(session.queue().unwrap().items, q.items);
    r.project_action(&store, &mut startup, id, Open, Remove)
        .unwrap();
    assert!(r.states().is_empty());
    println!(
        "duplicate/rename {initial:?} -> close 0 -> reopen {second:?} -> archive/pick 0 -> restore {restored:?} -> remove 0"
    );
}

/// A normal project operation cannot discard an executing head, including when the peer is idle.
#[test]
fn project_actions_refuse_busy_retirement() {
    use crate::storage::{ProjectAction::*, ProjectState::Open};
    let (_tmp, store, [p, _], mut startup) = setup();
    let r = controlled(fixture, 20);
    let id = p.project_id;
    r.open(&store, &startup, id);
    let main = wait(&r, (id, Area::Main), Status::Idle);
    let peer = wait(&r, (id, Area::Parallel), Status::Idle);
    let key = (id, Area::Main);
    assert!(r.accept_claim(&store, key, main.generation, claim(&store, key, "hold")));
    for action in [Close, Archive, Remove] {
        assert_eq!(
            r.project_action(&store, &mut startup, id, Open, action),
            Err(crate::storage::Error::ProjectBusy)
        );
    }
    assert_eq!(wait(&r, key, Status::Running).pid, main.pid);
    assert_eq!(wait(&r, (id, Area::Parallel), Status::Idle).pid, peer.pid);
}

/// Opt-in production launcher test: no user frame, model call, inherited account or project scripts.
#[test]
#[ignore = "requires a locally installed Claude Code CLI with stream-json initialize support"]
fn installed_cli_before_first_send() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = Runtimes::default();
    let installation = environment::stage_fixture(&store).unwrap();
    println!(
        "verified private Claude Code {}",
        installation.tools[0].package.version
    );
    r.configure(installation.program);
    let id = p.project_id;
    r.open(&store, &startup, id);
    let rows = [Area::Main, Area::Parallel].map(|area| wait(&r, (id, area), Status::Idle));
    assert_ne!(rows[0].pid, rows[1].pid);
    r.open(&store, &startup, id);
    for row in &rows {
        println!("native before user input: {row:?}");
        assert_eq!(row.cwd.as_ref(), Some(&p.path));
        assert_eq!(wait(&r, (id, row.chat_area), Status::Idle).pid, row.pid);
        let session = store.session(id, row.chat_area).unwrap();
        assert!(session.queue().unwrap().items.is_empty());
        session
            .visit_events(|_| panic!("unexpected user frame"))
            .unwrap();
    }
    assert_eq!(fs::read_dir(p.path).unwrap().count(), 0);
    r.shutdown();
    assert!(r.states().is_empty());
}
