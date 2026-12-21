//! Private pipes and disposable loopback lifetime witnesses, never PID lookups.
use super::*;
use std::{
    io::{ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    process::{Child, Stdio},
};

mod deferred;
mod shutdown;

// Bound from the action (not from the end of the action). Startup timeout
// starts at attach; its own budget is separate from the retirement budget.
const START: Duration = Duration::from_secs(3);
const RETIRE: Duration = Duration::from_secs(2);

fn ping(stream: &mut TcpStream) {
    stream.write_all(b"?").unwrap();
    let mut reply = [0];
    stream.read_exact(&mut reply).unwrap();
    assert_eq!(reply, *b"!");
}

fn connected(listener: &TcpListener) -> (u8, TcpStream) {
    let until = Instant::now() + START;
    listener.set_nonblocking(true).unwrap();
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(RETIRE)).unwrap();
                stream.set_write_timeout(Some(RETIRE)).unwrap();
                let mut tag = [0];
                stream.read_exact(&mut tag).unwrap();
                return (tag[0], stream);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < until => {
                thread::sleep(Duration::from_millis(5));
            }
            _ => panic!("fixture failed to connect"),
        }
    }
}

fn ended(stream: &mut TcpStream) -> bool {
    stream.set_nonblocking(true).unwrap();
    match stream.read(&mut [0]) {
        Ok(0) => true,
        Err(e) if e.kind() == ErrorKind::WouldBlock => false,
        Err(e) if e.kind() == ErrorKind::ConnectionReset => true,
        _ => panic!("unexpected fixture data"),
    }
}

// Launched separately in the very same disposable project. Only this guard
// can kill it, and only via the original handle. The JS deadline is a backstop.
struct Control(Child, TcpStream);
impl Control {
    fn start(cwd: &Path) -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut cmd = Command::new("node");
        cmd.env_clear();
        #[cfg(windows)]
        cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        let child = cmd
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/runtime-cli.mjs"))
            .args(["control", "lifetime-probe"])
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env(
                "Z29_FIXTURE_PORT",
                listener.local_addr().unwrap().port().to_string(),
            )
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let (tag, wire) = connected(&listener);
        let mut guard = Self(child, wire);
        assert_eq!(tag, b'H');
        guard.live();
        guard
    }

    fn live(&mut self) {
        assert!(self.0.try_wait().unwrap().is_none());
        ping(&mut self.1);
    }
}
impl Drop for Control {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn launcher(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = fixture(plan)?;
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap());
    let file = plan.profile.join("fixture-port");
    if file.is_file() {
        cmd.arg("lifetime-probe")
            .env("Z29_FIXTURE_PORT", fs::read_to_string(&file).unwrap());
        fs::remove_file(file).unwrap();
    }
    #[cfg(windows)]
    cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    Ok(cmd)
}

struct Tree {
    key: Key,
    slot: Arc<Mutex<Instance>>,
    leader: TcpStream,
    holder: TcpStream,
}
impl Tree {
    fn start(r: &Runtimes, store: &Store, startup: &Startup, key: Key) -> Self {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        fs::write(
            profile(store, key).join("fixture-port"),
            listener.local_addr().unwrap().port().to_string(),
        )
        .unwrap();
        r.ensure(store, startup, key, None).unwrap();
        let slot = locked(&r.registry).slots[&key].clone();
        let (a, first) = connected(&listener);
        let (b, second) = connected(&listener);
        let (leader, holder) = match (a, b) {
            (b'L', b'H') => (first, second),
            (b'H', b'L') => (second, first),
            _ => panic!("expected one leader and one pipe holder"),
        };
        let mut tree = Self {
            key,
            slot,
            leader,
            holder,
        };
        tree.live();
        tree
    }

    fn live(&mut self) {
        ping(&mut self.leader);
        ping(&mut self.holder);
        // One self-reference, plus at least the input and output workers.
        assert!(Arc::weak_count(&self.slot) >= 3);
        assert!(locked(&self.slot).process.is_some());
    }

    fn gone(&mut self, since: Instant, budget: Duration) {
        let mut leader = false;
        let mut holder = false;
        loop {
            leader |= ended(&mut self.leader);
            holder |= ended(&mut self.holder);
            // Holding the original slot alive prevents a dropped registry
            // from masking a blocked pipe reader or writer. Only self remains.
            let workers = Arc::weak_count(&self.slot).saturating_sub(1);
            assert!(
                since.elapsed() < budget,
                "retirement deadline: leader_closed={leader}, holder_closed={holder}, workers={workers}"
            );
            if leader && holder && workers == 0 && locked(&self.slot).process.is_none() {
                eprintln!("Z29 retired_ms={}", since.elapsed().as_millis());
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn submit(&self, r: &Runtimes, store: &Store, text: &str) -> Execution {
        let state = locked(&self.slot).state.clone();
        assert_eq!(state.status, Status::Idle);
        let id = claim(store, self.key, text);
        assert!(r.accept_claim(store, self.key, state.generation, id));
        locked(&self.slot).state.execution.unwrap()
    }

    fn status(&self, status: Status) -> State {
        let until = Instant::now() + START;
        loop {
            let state = locked(&self.slot).state.clone();
            if state.status == status {
                return state;
            }
            assert!(
                Instant::now() < until,
                "unexpected status: {:?}",
                state.status
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[tokio::test]
async fn z29_stop_only_the_original_turn() {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, START.as_secs());
    let mut tree = Tree::start(&r, &store, &startup, (p.project_id, Area::Main));
    let first = tree.status(Status::Idle);
    let owner = tree.submit(&r, &store, "hold");
    assert_eq!(r.stop_execution(owner).await, Some(TurnOutcome::Cancelled));
    tree.live();
    let next = tree.submit(&r, &store, "hold");
    assert_eq!(r.stop_execution(owner).await, None);
    assert_eq!(r.stop_execution(next).await, Some(TurnOutcome::Cancelled));
    let last = tree.status(Status::Idle);
    assert_eq!((first.generation, first.pid), (last.generation, last.pid));
    assert_eq!(locked(&tree.slot).flushed[0], 2);
    tree.live();
    control.live();
}

fn retire(kind: CloseKind) {
    let (_tmp, store, [p, other], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, START.as_secs());
    let mut trees = [Area::Main, Area::Parallel]
        .map(|area| Tree::start(&r, &store, &startup, (p.project_id, area)));
    let mut peer = Tree::start(&r, &store, &startup, (other.project_id, Area::Main));
    peer.status(Status::Idle);
    for tree in &trees {
        tree.status(Status::Idle);
    }
    if kind == CloseKind::Exit {
        let plans = r.begin_exit(&store).unwrap();
        let start = Instant::now();
        r.resolve_exit(&store, &mut startup, &plans, true).unwrap();
        assert!(r.states().is_empty());
        for tree in &mut trees {
            tree.gone(start, RETIRE);
        }
        peer.gone(start, RETIRE);
    } else {
        if kind == CloseKind::Close {
            trees[0].submit(&r, &store, "hold");
        }
        let plan = r.begin_close(&store, p.project_id, kind).unwrap();
        assert!(matches!(
            r.finish_close(&store, &mut startup, p.project_id, Uuid::new_v4()),
            Err(Error::StaleRevision)
        ));
        for tree in &mut trees {
            tree.live();
        }
        let start = Instant::now();
        let retired = r
            .finish_close(&store, &mut startup, p.project_id, plan.intent.token)
            .unwrap();
        assert_eq!(
            retired.state,
            if kind == CloseKind::Close {
                ProjectState::Closed
            } else {
                ProjectState::Archived
            }
        );
        for tree in &mut trees {
            tree.gone(start, RETIRE);
        }
        peer.live();
        peer.submit(&r, &store, "complete");
        assert_eq!(
            peer.status(Status::Idle).outcome,
            Some(TurnOutcome::Succeeded)
        );
    }
    control.live();
}

#[test]
fn z29_close_active_project() {
    retire(CloseKind::Close);
}
#[test]
fn z29_archive_idle_project() {
    retire(CloseKind::Archive);
}
#[test]
fn z29_whole_app_exit() {
    retire(CloseKind::Exit);
}

fn fault(timeout: bool) {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, START.as_secs());
    let mut peer = Tree::start(&r, &store, &startup, (p.project_id, Area::Parallel));
    peer.status(Status::Idle);
    let key = (p.project_id, Area::Main);
    if timeout {
        fs::write(profile(&store, key).join("silent"), []).unwrap();
    }
    let launched = Instant::now();
    let mut tree = Tree::start(&r, &store, &startup, key);
    if timeout {
        assert_eq!(tree.status(Status::Starting).status, Status::Starting);
        tree.gone(launched, START + RETIRE);
    } else {
        tree.status(Status::Idle);
        let start = Instant::now();
        tree.submit(&r, &store, "exit");
        tree.gone(start, RETIRE);
    }
    let state = tree.status(Status::Failed);
    assert_eq!(
        state.failure,
        Some(if timeout {
            Failure::Timeout
        } else {
            Failure::Exited
        })
    );
    assert!(state.pid.is_none());
    assert_eq!(locked(&tree.slot).flushed[0], usize::from(!timeout));
    peer.live();
    peer.submit(&r, &store, "complete");
    assert_eq!(
        peer.status(Status::Idle).outcome,
        Some(TurnOutcome::Succeeded)
    );
    control.live();
}

/// The holder has its own session and a separate loopback lease. Even during
/// unwind, dropping the test's socket ends it; the fixture also has a hard cap.
#[cfg(target_os = "macos")]
fn separate_holder(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = launcher(plan)?;
    cmd.env("Z29_SEPARATE_HOLDER", "1");
    Ok(cmd)
}

#[cfg(target_os = "macos")]
#[test]
fn rl5_group_boundary_requires_explicit_close_or_quit_retry() {
    for quit in [false, true] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let mut control = Control::start(&p.path);
        let r = controlled(separate_holder, START.as_secs());
        let key = (p.project_id, Area::Main);
        let mut tree = Tree::start(&r, &store, &startup, key);
        let generation = tree.status(Status::Idle).generation;
        let execution = tree.submit(&r, &store, "hold");
        let plans = if quit {
            r.begin_exit(&store).unwrap()
        } else {
            vec![r.begin_close(&store, key.0, CloseKind::Close).unwrap()]
        };
        let plan = plans.iter().find(|plan| plan.project_id == key.0).unwrap();
        assert_eq!(plan.affected.len(), 1);
        let row = || {
            store
                .list_projects()
                .unwrap()
                .into_iter()
                .find(|p| p.project_id == key.0)
                .unwrap()
        };
        let since = Instant::now();
        let first = if quit {
            r.resolve_exit(&store, &mut startup, &plans, true)
        } else {
            r.finish_close(&store, &mut startup, key.0, plan.intent.token)
                .map(drop)
        };
        assert!(matches!(first, Err(Error::Io)));
        let timed_out = since.elapsed();
        assert!(timed_out >= process::REAP_LIMIT && timed_out < RETIRE);
        assert!(ended(&mut tree.leader));
        ping(&mut tree.holder);
        control.live();
        assert_eq!(row().state, ProjectState::Open);
        assert_eq!(row().closing, Some(plan.intent));
        assert!(r.live_confirmation(key.0, plan.intent).is_none());
        assert!(r.cancel_close(&store, key.0, plan.intent.token).is_err());
        assert!(
            r.finish_close(&store, &mut startup, key.0, Uuid::new_v4())
                .is_err()
        );
        assert!(
            r.retry(&store, &startup, key.0, key.1, generation)
                .is_none()
        );
        let session = store.session(key.0, key.1).unwrap();
        let saved = session.queue().unwrap();
        assert_eq!(saved.results.len(), 1);
        assert_eq!(
            saved.results[0]["executionId"],
            json!(execution.execution_id)
        );
        assert_eq!(saved.results[0]["status"], "cancelled");
        let frames = locked(&tree.slot).flushed;
        assert_eq!(frames[0], 1);
        assert!(locked(&tree.slot).process.is_some());
        // Release only this test's lease. EOF by itself is not a retry.
        tree.holder.shutdown(std::net::Shutdown::Write).unwrap();
        let since = Instant::now();
        while !ended(&mut tree.holder) || Arc::weak_count(&tree.slot) > 1 {
            assert!(since.elapsed() < RETIRE);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(row().closing, Some(plan.intent));
        if quit {
            assert_eq!(r.retry_exit(&store, &mut startup).unwrap(), Some(true));
            assert_eq!(r.retry_exit(&store, &mut startup).unwrap(), None);
            assert_eq!(row().state, ProjectState::Open);
        } else {
            r.finish_close(&store, &mut startup, key.0, plan.intent.token)
                .unwrap();
            assert!(
                r.finish_close(&store, &mut startup, key.0, plan.intent.token)
                    .is_err()
            );
            assert_eq!(row().state, ProjectState::Closed);
        }
        tree.gone(since, RETIRE);
        eprintln!(
            "RL5 quit={quit} timeout_ms={} released_to_reap_ms={}",
            timed_out.as_millis(),
            since.elapsed().as_millis()
        );
        assert!(row().closing.is_none() && r.states().is_empty());
        assert!(session.queue().unwrap().fingerprint().unwrap() == saved.fingerprint().unwrap());
        assert_eq!(locked(&tree.slot).flushed, frames);
        control.live();
    }
}

/// A worker stopped after its original flush must not be forgotten by an
/// otherwise successful close, or cause a second interruption on retry.
#[test]
fn z29_close_wait_timeout_keeps_original_gate() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, START.as_secs());
    let mut tree = Tree::start(&r, &store, &startup, (p.project_id, Area::Main));
    tree.status(Status::Idle);
    let (resume, gate) = std::sync::mpsc::channel();
    locked(&tree.slot).write_gate = Some(gate);
    tree.submit(&r, &store, "complete");
    assert_eq!(
        tree.status(Status::Idle).outcome,
        Some(TurnOutcome::Succeeded)
    );
    let until = Instant::now() + START;
    while locked(&tree.slot).write_gate.is_some() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    let plan = r
        .begin_close(&store, p.project_id, CloseKind::Close)
        .unwrap();
    let start = Instant::now();
    assert!(matches!(
        r.finish_close(&store, &mut startup, p.project_id, plan.intent.token),
        Err(Error::Io)
    ));
    assert!(start.elapsed() < RETIRE);
    let row = store
        .list_projects()
        .unwrap()
        .into_iter()
        .find(|row| row.project_id == p.project_id)
        .unwrap();
    assert_eq!(row.closing, Some(plan.intent));
    assert_eq!(row.state, ProjectState::Open);
    assert!(locked(&tree.slot).process.is_some());
    resume.send(()).unwrap();
    let closed = r
        .finish_close(&store, &mut startup, p.project_id, plan.intent.token)
        .unwrap();
    assert_eq!(closed.state, ProjectState::Closed);
    tree.gone(start, RETIRE);
    assert_eq!(locked(&tree.slot).flushed[0], 1);
    control.live();
}

#[test]
fn z29_idle_handoff_preserves_new_generation() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(launcher, START.as_secs());
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    let target = fifo::target(&r, &store, key);
    let start = Instant::now();
    let next = r
        .change_conversation(&store, &mut startup, target, None)
        .unwrap();
    assert!(next.generation > target.generation);
    tree.gone(start, RETIRE);
    let fresh = fifo::target(&r, &store, key);
    assert_eq!(fresh.generation, next.generation);
    assert!(
        r.change_conversation(&store, &mut startup, target, None)
            .is_err()
    );
    assert_eq!(fifo::target(&r, &store, key).generation, next.generation);
    control.live();
}

#[test]
fn z29_leader_exits_with_inherited_stdout() {
    fault(false);
}
#[test]
fn z29_initialization_timeout() {
    fault(true);
}

#[cfg(target_os = "macos")]
#[test]
fn z41_isolated_quit_retries_only_after_explicit_consent() {
    let (_tmp, store, [p, _], startup) = setup();
    let mut control = Control::start(&p.path);
    let r = controlled(separate_holder, START.as_secs());
    let key = (p.project_id, Area::Main);
    let mut tree = Tree::start(&r, &store, &startup, key);
    let t = fifo::target(&r, &store, key);
    let run = r
        .submit_text(&store, fifo::input(&store, t, "hold"))
        .unwrap()
        .execution
        .unwrap();
    let before = fifo::saved(&store, t, |q| q.items[0]["phase"] == "written")
        .fingerprint()
        .unwrap();
    let intent = r
        .begin_close(&store, key.0, CloseKind::Archive)
        .unwrap()
        .intent;
    let rows = store.list_projects().unwrap();
    assert!(rows.iter().any(|row| row.closing == Some(intent)));
    let owner = Ok(store.clone());
    let cache = std::sync::RwLock::new(Ok(startup));
    poison::interrupt(&r.registry);
    let request = |answer| {
        r.settle_exit(&owner, &cache, |prompt| {
            assert!(matches!(prompt, ExitPrompt::LocalCleanup));
            answer
        })
    };
    assert_eq!(request(false), Ok(false));
    tree.live();
    assert!(!locked(&r.registry).reaping);
    let since = Instant::now();
    assert_eq!(request(true), Err(Error::ProjectBusy));
    let waited = since.elapsed();
    assert!(waited >= process::REAP_LIMIT && waited < RETIRE);
    assert!(ended(&mut tree.leader));
    ping(&mut tree.holder);
    assert_eq!(locked(&r.registry).reap_retry.len(), 1);
    assert!(r.states().is_empty() && r.observe(run).is_none());
    assert_eq!(request(false), Ok(false));
    ping(&mut tree.holder);
    let release = Instant::now();
    tree.holder.shutdown(std::net::Shutdown::Write).unwrap();
    tree.gone(release, RETIRE);
    assert_eq!(locked(&r.registry).reap_retry.len(), 1);
    assert_eq!(request(true), Ok(true));
    eprintln!(
        "Z41 timeout_ms={} release_to_retry_ms={} interrupts=0",
        waited.as_millis(),
        release.elapsed().as_millis()
    );
    assert!(locked(&r.registry).reap_retry.is_empty() && r.registry.is_poisoned());
    assert_eq!(locked(&tree.slot).flushed, [1, 1, 0]);
    assert!(store.list_projects().unwrap() == rows);
    assert!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .fingerprint()
            .unwrap()
            == before
    );
    control.live();
}

#[cfg(target_os = "macos")]
mod leader_exit;
