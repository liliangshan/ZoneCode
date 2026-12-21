//! Close, archive and quit against real controlled children and disposable, versioned state.
use super::*;
use crate::storage::{CloseKind, Error, ProjectAction, ProjectState};

#[cfg(any(target_os = "macos", windows))]
mod ownership;

/// Snapshot the unique child PIDs of a ready project before any user frame is sent.
fn pair(r: &Runtimes, id: Uuid) -> [u32; 2] {
    [Area::Main, Area::Parallel].map(|area| wait(r, (id, area), Status::Idle).pid.unwrap())
}

/// Use the native claim path; wait for the matching child to actually receive its text or report its question.
fn running(r: &Runtimes, store: &Store, key: Key, text: &str, kind: WaitKind) -> Uuid {
    let generation = wait(r, key, Status::Idle).generation;
    let id = claim(store, key, text);
    assert!(r.accept_claim(store, key, generation, id));
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let slot = locked(&r.registry).slots[&key].clone();
        if profile(store, key).join("received.jsonl").is_file()
            && locked(&slot).wait.unwrap_or(WaitKind::Running) == kind
        {
            return id;
        }
        assert!(Instant::now() < until, "missing {kind:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Acceptance: two twin projects, archive and close, cold restart, read history, restore one, quit and restart.
#[test]
fn four_zero_zero_two() {
    let (tmp, store, [a, b], mut startup) = setup();
    let r = controlled(fixture, 10);
    r.restore(&store, &startup);
    let ids = [pair(&r, a.project_id), pair(&r, b.project_id)];
    assert_eq!(
        ids.iter()
            .flatten()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    let peer = store.session(b.project_id, Area::Parallel).unwrap();
    let mut q = peer.queue().unwrap();
    q.items
        .push(json!({"itemId":"later","state":"waiting","revision":1,"text":"do not resend"}));
    q.version += 1;
    peer.save_queue(&q).unwrap();
    r.project_action(
        &store,
        &mut startup,
        a.project_id,
        ProjectState::Open,
        ProjectAction::Close,
    )
    .unwrap();
    assert_eq!(pair(&r, b.project_id), ids[1]);
    r.project_action(
        &store,
        &mut startup,
        b.project_id,
        ProjectState::Open,
        ProjectAction::Archive,
    )
    .unwrap();
    assert!(r.states().is_empty());
    drop(r);
    drop(store);
    let root = tmp.path().join("data");
    let store = Store::open(&root).unwrap();
    let mut startup = store.recover_open().unwrap();
    let r = controlled(fixture, 10);
    r.restore(&store, &startup);
    assert!(r.states().is_empty());
    for area in [Area::Main, Area::Parallel] {
        startup.display(&store, b.project_id, area).unwrap();
    }
    assert!(r.states().is_empty());
    r.project_action(
        &store,
        &mut startup,
        b.project_id,
        ProjectState::Archived,
        ProjectAction::Restore,
    )
    .unwrap();
    let restored = pair(&r, b.project_id);
    assert_eq!(r.states().len(), 2);
    let quit = r.begin_exit(&store).unwrap();
    assert_eq!(quit.len(), 1);
    r.resolve_exit(&store, &mut startup, &quit, true).unwrap();
    assert!(r.states().is_empty());
    drop(r);
    drop(store);
    let store = Store::open(&root).unwrap();
    let r = controlled(fixture, 10);
    r.restore(&store, &store.recover_open().unwrap());
    let reopened = pair(&r, b.project_id);
    assert_eq!(r.states().len(), 2);
    let saved = store
        .session(b.project_id, Area::Parallel)
        .unwrap()
        .queue()
        .unwrap();
    assert_eq!(saved.items, q.items);
    assert_eq!(saved.paused.as_deref(), Some("restarted"));
    assert!(
        !profile(&store, (b.project_id, Area::Parallel))
            .join("received.jsonl")
            .exists()
    );
    println!(
        "initial={ids:?}; closed+archived=0; cold=0; history=0; restore={restored:?}; quit=0; open-only={reopened:?}; replay=0"
    );
}

/// Both areas are gated before confirmation, but cancelling leaves every original pause and revision intact.
#[test]
fn cancel_retains_original_queue_and_children() {
    let (_tmp, store, [a, b], mut startup) = setup();
    let r = controlled(fixture, 10);
    r.restore(&store, &startup);
    let id = a.project_id;
    let pids = pair(&r, id);
    let peer = pair(&r, b.project_id);
    let owner = store.session(id, Area::Main).unwrap();
    let mut q = owner.queue().unwrap();
    q.paused = Some("manual".into());
    q.version += 1;
    owner.save_queue(&q).unwrap();
    let key = (id, Area::Parallel);
    let exec = claim(&store, key, "hold");
    let generation = wait(&r, key, Status::Idle).generation;
    let snapshot = || {
        [Area::Main, Area::Parallel].map(|area| {
            serde_json::to_vec(&store.session(id, area).unwrap().queue().unwrap()).unwrap()
        })
    };
    let before = snapshot();
    let plan = r.begin_close(&store, id, CloseKind::Archive).unwrap();
    assert!(!r.accept_claim(&store, key, generation, exec));
    assert!(r.cancel_close(&store, id, Uuid::new_v4()).is_err());
    assert!(r.begin_close(&store, id, CloseKind::Close).is_err());
    r.cancel_close(&store, id, plan.intent.token).unwrap();
    assert_eq!(before, snapshot());
    assert_eq!(pair(&r, id), pids);
    assert!(r.accept_claim(&store, key, generation, exec));
    let quit = r.begin_exit(&store).unwrap();
    assert_eq!(quit.len(), 2);
    assert!(
        quit.iter()
            .any(|p| p.affected.iter().any(|a| a.kind == WaitKind::Running))
    );
    r.resolve_exit(&store, &mut startup, &quit, false).unwrap();
    assert_eq!(before, snapshot());
    assert_eq!(pair(&r, b.project_id), peer);
    assert_eq!(wait(&r, key, Status::Running).pid, Some(pids[1]));
}

/// Waiting questions and tool permission requests stay on the original execution until its actual result.
#[test]
fn questions_permissions_and_terminal_results() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let r = controlled(fixture, 10);
    let id = p.project_id;
    r.open(&store, &startup, id);
    let one = running(&r, &store, (id, Area::Main), "question", WaitKind::Question);
    let two = running(
        &r,
        &store,
        (id, Area::Parallel),
        "permission",
        WaitKind::Permission,
    );
    let plan = r.begin_close(&store, id, CloseKind::Archive).unwrap();
    assert_eq!(
        plan.affected.iter().map(|a| a.kind).collect::<Vec<_>>(),
        [WaitKind::Question, WaitKind::Permission]
    );
    r.cancel_close(&store, id, plan.intent.token).unwrap();
    assert_eq!(r.states().len(), 2);
    let plan = r.begin_close(&store, id, CloseKind::Archive).unwrap();
    assert_eq!(
        r.finish_close(&store, &mut startup, id, plan.intent.token)
            .unwrap()
            .state,
        ProjectState::Archived
    );
    assert!(r.states().is_empty());
    for (area, execution) in [(Area::Main, one), (Area::Parallel, two)] {
        let q = store.session(id, area).unwrap().queue().unwrap();
        assert_eq!(q.results.len(), 1);
        assert_eq!(q.results[0]["executionId"], execution.to_string());
        assert_eq!(q.results[0]["status"], "cancelled");
        assert!(q.head.is_none());
    }
    assert!(
        r.finish_close(&store, &mut startup, id, plan.intent.token)
            .is_err()
    );
}

/// Completion can win the stop race. A successful terminal frame must never be rewritten as cancellation.
#[test]
fn natural_completion_wins() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let id = p.project_id;
    let r = controlled(fixture, 10);
    r.open(&store, &startup, id);
    running(&r, &store, (id, Area::Main), "finish", WaitKind::Running);
    let plans = r.begin_exit(&store).unwrap();
    r.resolve_exit(&store, &mut startup, &plans, true).unwrap();
    let q = store.session(id, Area::Main).unwrap().queue().unwrap();
    assert_eq!(q.results[0]["status"], "succeeded");
    assert!(
        store
            .list_projects()
            .unwrap()
            .iter()
            .all(|p| p.state == ProjectState::Open && p.closing.is_none())
    );
}

/// Crash after gating: no cold launch, no automatic close, no fake result and no resend after review.
#[test]
fn interrupted_close_needs_review() {
    let (tmp, store, [a, b], startup) = setup();
    let id = a.project_id;
    let r = controlled(fixture, 10);
    r.open(&store, &startup, id);
    let execution = running(&r, &store, (id, Area::Main), "hold", WaitKind::Running);
    let plan = r.begin_close(&store, id, CloseKind::Archive).unwrap();
    drop(r);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let mut startup = store.recover_open().unwrap();
    let r = controlled(fixture, 10);
    r.restore(&store, &startup);
    assert!(r.states().iter().all(|s| s.project_id == b.project_id));
    assert!(
        r.review_close(&store, &mut startup, id, Uuid::new_v4())
            .is_err()
    );
    let row = r
        .review_close(&store, &mut startup, id, plan.intent.token)
        .unwrap();
    assert_eq!(row.state, ProjectState::Closed);
    assert!(row.closing.is_none());
    let q = store.session(id, Area::Main).unwrap().queue().unwrap();
    assert_eq!(q.items[0]["executionId"], execution.to_string());
    assert_eq!(q.items[0]["state"], "unknown");
    assert!(q.results.is_empty());
    assert_eq!(q.paused.as_deref(), Some("unknown"));
}

/// Neither a control ACK nor an unexpected exit is a terminal outcome.
#[test]
fn missing_result_never_confirms_success() {
    for text in ["ack-only", "disconnect"] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let id = p.project_id;
        let r = controlled(fixture, 2);
        r.open(&store, &startup, id);
        running(&r, &store, (id, Area::Main), text, WaitKind::Running);
        let plan = r.begin_close(&store, id, CloseKind::Close).unwrap();
        let err = r
            .finish_close(&store, &mut startup, id, plan.intent.token)
            .unwrap_err();
        assert!(matches!(err, Error::ProjectBusy | Error::InvalidReference));
        let row = store
            .list_projects()
            .unwrap()
            .into_iter()
            .find(|p| p.project_id == id)
            .unwrap();
        assert_eq!(row.state, ProjectState::Open);
        assert_eq!(row.closing, Some(plan.intent));
        let q = store.session(id, Area::Main).unwrap().queue().unwrap();
        assert!(q.results.is_empty());
        assert!(q.head.is_some());
        assert_eq!(q.items[0]["state"], "unknown");
        assert_eq!(q.paused.as_deref(), Some("unknown"));
        assert!(r.cancel_close(&store, id, plan.intent.token).is_err());
        let reviewed = r
            .review_close(&store, &mut startup, id, plan.intent.token)
            .unwrap();
        assert_eq!(reviewed.state, ProjectState::Closed);
        assert!(r.states().is_empty());
        let after = store.session(id, Area::Main).unwrap().queue().unwrap();
        assert_eq!(q.items, after.items);
        assert!(after.results.is_empty());
    }
}

/// A disk fault after a terminal frame cannot discard it or force a second interrupt on retry.
#[test]
fn retry_after_failed_queue_or_project_write() {
    use crate::storage::tests::{Fault, failing};
    for file in ["queue.json", "projects"] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let id = p.project_id;
        let r = controlled(fixture, 5);
        r.open(&store, &startup, id);
        let execution = running(&r, &store, (id, Area::Main), "error", WaitKind::Running);
        let plan = r.begin_close(&store, id, CloseKind::Archive).unwrap();
        assert_eq!(
            failing(file, Fault::Full, || r.finish_close(
                &store,
                &mut startup,
                id,
                plan.intent.token
            )),
            Error::StorageFull
        );
        let row = store
            .list_projects()
            .unwrap()
            .into_iter()
            .find(|p| p.project_id == id)
            .unwrap();
        assert_eq!(row.closing, Some(plan.intent));
        assert_eq!(row.state, ProjectState::Open);
        assert_eq!(r.states().is_empty(), file == "projects");
        assert_eq!(
            r.finish_close(&store, &mut startup, id, plan.intent.token)
                .unwrap()
                .state,
            ProjectState::Archived
        );
        let q = store.session(id, Area::Main).unwrap().queue().unwrap();
        assert_eq!(q.results.len(), 1);
        assert_eq!(q.results[0]["executionId"], execution.to_string());
        assert_eq!(q.results[0]["status"], "failed");
        assert!(r.states().is_empty());
    }
}

/// Late successful output is not a prompt to interrupt and is never replaced by an unknown head.
#[test]
fn completed_before_gate_is_saved_without_prompt() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let id = p.project_id;
    let key = (id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, id);
    let ready = wait(&r, key, Status::Idle);
    let execution = claim(&store, key, "complete");
    assert!(r.accept_claim(&store, key, ready.generation, execution));
    wait(&r, key, Status::Idle);
    let plan = r.begin_close(&store, id, CloseKind::Archive).unwrap();
    assert!(plan.affected.is_empty());
    r.finish_close(&store, &mut startup, id, plan.intent.token)
        .unwrap();
    let q = store.session(id, Area::Main).unwrap().queue().unwrap();
    assert_eq!(q.results[0]["status"], "succeeded");
    assert!(q.head.is_none());
}

/// A confirmed quit can release an unresponsive child, but must keep the project gated for next launch.
#[test]
fn exit_with_lost_result_requires_review_on_next_launch() {
    let (tmp, store, [a, b], mut startup) = setup();
    let id = a.project_id;
    let r = controlled(fixture, 5);
    r.restore(&store, &startup);
    let exec = running(
        &r,
        &store,
        (id, Area::Main),
        "disconnect",
        WaitKind::Running,
    );
    running(
        &r,
        &store,
        (id, Area::Parallel),
        "finish",
        WaitKind::Running,
    );
    let plans = r.begin_exit(&store).unwrap();
    r.resolve_exit(&store, &mut startup, &plans, true).unwrap();
    assert!(r.states().is_empty());
    drop(r);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let mut startup = store.recover_open().unwrap();
    let r = controlled(fixture, 5);
    r.restore(&store, &startup);
    pair(&r, b.project_id);
    assert_eq!(r.states().len(), 2);
    let q = store.session(id, Area::Main).unwrap().queue().unwrap();
    assert_eq!(q.items[0]["executionId"], exec.to_string());
    assert_eq!(q.items[0]["state"], "unknown");
    assert!(q.results.is_empty());
    let sibling = store.session(id, Area::Parallel).unwrap().queue().unwrap();
    assert_eq!(sibling.results[0]["status"], "succeeded");
    let row = store
        .list_projects()
        .unwrap()
        .into_iter()
        .find(|row| row.project_id == id)
        .unwrap();
    let intent = row.closing.unwrap();
    assert_eq!(intent.kind, CloseKind::Exit);
    assert_eq!(
        r.review_close(&store, &mut startup, id, intent.token)
            .unwrap()
            .state,
        ProjectState::Closed
    );
}

/// Only the native quit path may resume an interrupted batch. Retry respects a cancelled decision.
#[test]
fn failed_exit_resumes_only_the_remaining_gates() {
    use crate::storage::tests::{Fault, failing};
    for stop in [false, true] {
        let (_tmp, store, [a, b], mut startup) = setup();
        let r = controlled(fixture, 5);
        r.restore(&store, &startup);
        let ids = [pair(&r, a.project_id), pair(&r, b.project_id)];
        let plans = r.begin_exit(&store).unwrap();
        assert!(
            r.cancel_close(&store, plans[0].project_id, plans[0].intent.token)
                .is_err()
        );
        assert!(
            r.finish_close(
                &store,
                &mut startup,
                plans[0].project_id,
                plans[0].intent.token
            )
            .is_err()
        );
        failing("projects", Fault::Replace, || {
            r.resolve_exit(&store, &mut startup, &plans, stop)
        });
        assert_eq!(r.retry_exit(&store, &mut startup).unwrap(), Some(stop));
        assert_eq!(r.retry_exit(&store, &mut startup).unwrap(), None);
        if stop {
            assert!(r.states().is_empty());
        } else {
            assert_eq!([pair(&r, a.project_id), pair(&r, b.project_id)], ids);
        }
        assert!(
            store
                .list_projects()
                .unwrap()
                .iter()
                .all(|p| p.state == ProjectState::Open && p.closing.is_none())
        );
    }
}
