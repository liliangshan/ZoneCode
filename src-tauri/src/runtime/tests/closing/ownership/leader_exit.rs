//! The leader exits independently; only the holder's private lease can release stdout.
use super::*;
use std::sync::mpsc;

mod buffered;

/// The reader takes this one-shot gate after decoding, before checking the pipe.
fn pause_reader(tree: &Tree, kind: &'static str) -> mpsc::Sender<()> {
    let (release, gate) = mpsc::channel();
    locked(&tree.slot).read_gate = Some((kind, gate));
    release
}

fn separate(plan: &Launch<'_>) -> Result<Command, Failure> {
    let port = plan.profile.join("fixture-port");
    if !port.is_file() {
        return launcher(plan);
    }
    let mut cmd = Command::new("node");
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/leader-exit.mjs"))
        .arg("leader")
        .arg(fs::read_to_string(&port).unwrap())
        .arg(plan.session.to_string())
        .arg(if plan.profile.join("silent").exists() {
            "silent"
        } else {
            "ready"
        });
    fs::remove_file(port).unwrap();
    Ok(cmd)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Handshake,
    Idle,
    Running,
    Buffered,
    Late,
}

fn until(deadline: Instant, mut observed: impl FnMut() -> bool) -> bool {
    while !observed() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::yield_now();
    }
    true
}

fn observe(phase: Phase) {
    let (_tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let mut control = Control::start(&p.path);
    let r = controlled(separate, 8);
    if phase == Phase::Handshake {
        fs::write(profile(&store, key).join("silent"), []).unwrap();
    }
    let mut tree = Tree::start(&r, &store, &startup, key);
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap();
    let state = if phase == Phase::Handshake {
        tree.status(Status::Starting)
    } else {
        ready(&r, key)
    };
    let t = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: before.queue_id,
    };
    let terminal = matches!(phase, Phase::Buffered | Phase::Late);
    let execution = if terminal || phase == Phase::Running {
        let owner = r
            .submit_text(&store, fifo::input(&store, t, "hold"))
            .unwrap()
            .execution
            .unwrap();
        let mut byte = [0];
        tree.leader.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"U");
        fifo::saved(&store, t, |q| q.items[0]["phase"] == "written");
        Some(owner.execution_id)
    } else {
        None
    };
    let release = terminal.then(|| pause_reader(&tree, "result"));
    let tail = (phase == Phase::Buffered).then(|| {
        let queued = r
            .submit_text(&store, fifo::input(&store, t, "next"))
            .unwrap();
        assert!(queued.execution.is_none());
        queued.item_id
    });
    let start = Instant::now();
    tree.leader
        .write_all(if terminal { b"T" } else { b"X" })
        .unwrap();
    assert!(until(start + START, || ended(&mut tree.leader)));
    let exit = start.elapsed();
    assert!(until(start + START, || locked(&tree.slot)
        .exit_seen
        .is_some()));
    let seen = locked(&tree.slot).exit_seen.unwrap();
    {
        let area = locked(&tree.slot);
        assert!(area.draining() && area.state.pid.is_none() && !area.state.execution_ready);
        assert!(area.request.is_none());
        if let Some(owner) = area.state.execution {
            assert!(area.owns_turn(owner) && !area.matches(owner));
        }
    }
    assert!(
        r.submit_text(&store, fifo::input(&store, t, "during drain"))
            .is_err()
    );
    let mut result = None;
    if terminal {
        assert!(until(seen + process::EXIT_DRAIN, || locked(&tree.slot)
            .read_gate
            .is_none()));
        assert!(session.queue().unwrap().results.is_empty());
    }
    if phase == Phase::Buffered {
        release.as_ref().unwrap().send(()).unwrap();
        let q = fifo::saved(&store, t, |q| !q.results.is_empty());
        result = Some(seen.elapsed().as_millis());
        assert_eq!(q.results.len(), 1);
        assert_eq!(q.results[0]["status"], "succeeded");
        assert!(q.results[0]["executionId"] == json!(execution));
    }
    let failed = until(seen + Duration::from_millis(900), || {
        locked(&tree.slot).state.status == Status::Failed
    });
    let elapsed = seen.elapsed();
    ping(&mut tree.holder);
    control.live();
    let old = locked(&tree.slot).state.clone();
    eprintln!(
        "Z39 {phase:?} leader_eof_ms={} detect_ms={} terminal_after_detect_ms={result:?} observed_ms={} state={:?} ready={} holder_live=true",
        exit.as_millis(),
        seen.duration_since(start).as_millis(),
        elapsed.as_millis(),
        old.status,
        old.execution_ready
    );
    assert!(
        failed && elapsed < Duration::from_millis(900),
        "old generation still usable with inherited stdout"
    );
    assert!(elapsed >= process::EXIT_DRAIN);
    assert!(locked(&tree.slot).failed_process.is_some());
    assert_eq!(old.generation, state.generation);
    assert_eq!(old.failure, Some(Failure::Exited));
    assert!(!old.execution_ready && old.pid.is_none());
    assert_eq!(
        locked(&tree.slot).flushed[0],
        usize::from(execution.is_some())
    );
    let q = session.queue().unwrap();
    match phase {
        Phase::Handshake | Phase::Idle => {
            assert!(q.fingerprint().unwrap() == before.fingerprint().unwrap())
        }
        Phase::Running | Phase::Late => {
            assert_eq!(old.outcome, Some(TurnOutcome::Unknown));
            assert!(q.results.is_empty() && q.items[0]["executionId"] == json!(execution));
            assert_eq!(q.items[0]["state"], "unknown");
        }
        Phase::Buffered => {
            assert_eq!(old.outcome, Some(TurnOutcome::Succeeded));
            assert_eq!(q.results.len(), 1);
            assert_eq!(q.paused.as_deref(), Some("manual"));
            assert!(q.head.is_none() && q.items.len() == 1);
            assert_eq!(q.items[0]["itemId"], json!(tail));
            assert_eq!(q.items[0]["state"], "waiting");
            assert!(q.items[0]["executionId"].is_null());
        }
    }
    assert!(
        r.submit_text(&store, fifo::input(&store, t, "new"))
            .is_err()
    );
    let plan =
        (phase == Phase::Buffered).then(|| r.begin_close(&store, key.0, CloseKind::Close).unwrap());
    let first = Instant::now();
    if let Some(plan) = &plan {
        assert!(plan.affected.is_empty());
        assert!(matches!(
            r.finish_close(&store, &mut startup, key.0, plan.intent.token),
            Err(Error::Io)
        ));
        assert!(locked(&tree.slot).failed_process.is_some());
        assert!(!r.states().is_empty());
        assert_eq!(locked(&r.registry).closing[&key.0].intent, plan.intent);
    } else {
        if phase == Phase::Idle {
            assert!(
                r.retry(&store, &startup, key.0, key.1, old.generation)
                    .is_none()
            );
            assert!(
                r.retry(&store, &startup, key.0, key.1, old.generation)
                    .is_none()
            );
            assert_eq!(r.states()[0].generation, old.generation);
        } else {
            assert!(!r.shutdown(), "blocked reader reported as reaped");
        }
        let registry = locked(&r.registry);
        assert_eq!(registry.reap_retry.len(), 1);
        assert_eq!(registry.reap_retry[0].0, key);
    }
    let timed_out = first.elapsed();
    assert!(timed_out >= process::REAP_LIMIT && timed_out < RETIRE);
    assert_eq!(
        Arc::weak_count(&tree.slot),
        2,
        "only the reader and the self-reference remain"
    );
    ping(&mut tree.holder);
    let freed = Instant::now();
    tree.holder.shutdown(std::net::Shutdown::Write).unwrap();
    if phase == Phase::Late {
        release.as_ref().unwrap().send(()).unwrap();
    }
    tree.gone(freed, RETIRE);
    let workers = freed.elapsed();
    if let Some(plan) = plan {
        assert_eq!(locked(&r.registry).closing[&key.0].intent, plan.intent);
        let closed = r
            .finish_close(&store, &mut startup, key.0, plan.intent.token)
            .unwrap();
        assert!(closed.closing.is_none() && closed.state == ProjectState::Closed);
        assert!(locked(&tree.slot).failed_process.is_none());
    } else if phase == Phase::Idle {
        let next = r
            .retry(&store, &startup, key.0, key.1, old.generation)
            .unwrap();
        assert!(next.generation > old.generation);
        assert_eq!(ready(&r, key).generation, next.generation);
        locked(&tree.slot).receive(old.generation, Err(Failure::Exited));
        assert_eq!(r.states()[0].status, Status::Idle);
    } else {
        assert!(r.shutdown());
    }
    let reaped = freed.elapsed();
    assert!(reaped < RETIRE && locked(&r.registry).reap_retry.is_empty());
    eprintln!(
        "Z39 {phase:?} timeout_ms={} release_after_detect_ms={} workers_after_release_ms={} cleanup_after_release_ms={}",
        timed_out.as_millis(),
        freed.duration_since(seen).as_millis(),
        workers.as_millis(),
        reaped.as_millis()
    );
    assert!(q.fingerprint().unwrap() == session.queue().unwrap().fingerprint().unwrap());
    assert_eq!(
        locked(&tree.slot).flushed[0],
        usize::from(execution.is_some())
    );
    control.live();
}

#[test]
fn z39_before_handshake() {
    observe(Phase::Handshake);
}
#[test]
fn z39_idle() {
    observe(Phase::Idle);
}
#[test]
fn z39_running_without_terminal() {
    observe(Phase::Running);
}
#[test]
fn z39_buffered_terminal() {
    observe(Phase::Buffered);
}
#[test]
fn z39_terminal_callback_after_cutoff_cannot_change_review() {
    observe(Phase::Late);
}
