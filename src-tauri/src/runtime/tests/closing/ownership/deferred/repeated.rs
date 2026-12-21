//! The second inventory may repair the main area without replacing its CLI.
//! A later failure must neither undo that repair nor unblock another owner.
use super::*;
use crate::storage::tests::failing;

const QUEUE: &str = "main/queue.json";

async fn interrupted(peer: bool) -> Prompt {
    let mut g = Prompt::start(launcher, peer).await;
    g.exit();
    g.cancel();
    g.held();
    blocked(&g);
    g
}

fn blocked(g: &Prompt) {
    assert!(locked(&g.tree.slot).state.recovery_pending);
    assert_eq!(
        g.r.change_queue(
            &g.store,
            g.original,
            QueueAction::Pause {
                version: g.waiting.version,
            }
        ),
        Err(Error::DurabilityUncertain)
    );
}

fn begin(g: &Prompt) -> crate::storage::Result<ClosePlan> {
    g.r.begin_close(&g.store, g.tree.key.0, CloseKind::Close)
}

fn cancel(g: &Prompt, plan: &ClosePlan) {
    assert_ne!(plan.intent.token, g.token);
    assert!(g.r.cancel_close(&g.store, g.tree.key.0, g.token).is_err());
    g.r.cancel_close(&g.store, g.tree.key.0, plan.intent.token)
        .unwrap();
    assert!(
        g.r.cancel_close(&g.store, g.tree.key.0, plan.intent.token)
            .is_err()
    );
}

fn repaired(g: &Prompt) -> Queue {
    let q = g.session().request_queue().unwrap();
    assert_eq!(q.version, g.waiting.version + 1);
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert!(q.head.is_none() && q.items == g.waiting.items);
    assert!(q.results == g.waiting.results && q.submissions == g.waiting.submissions);
    let pending = {
        let s = locked(&g.tree.slot);
        assert!(s.pending_review.is_none() && s.pending_queue.is_none());
        assert!(s.unconfirmed.is_none() && s.flow_recovery.is_none());
        assert!(s.advance_on_cancel.is_none() && !s.flow_closing);
        assert_eq!(s.state.queue_version, q.version);
        assert_eq!(s.state.generation, g.original.generation);
        assert_eq!(s.state.failure, Some(Failure::Exited));
        assert_eq!(s.state.outcome, Some(TurnOutcome::Succeeded));
        assert!(!s.state.execution_ready && !s.can_send_direct());
        assert_eq!(s.flushed[0], 1);
        s.state.recovery_pending
    };
    let visible =
        g.r.with_queue(&g.store, g.original, |_, saved| Ok(saved.version));
    eprintln!(
        "Z56 pending={pending} pause_delta=1 queue_access={:?} successor_frames=0",
        visible.as_ref().err()
    );
    assert_eq!(visible, Ok(q.version));
    assert!(!pending);
    q
}

#[tokio::test]
async fn z56_cancel_twice_then_retry_and_resume() {
    let g = interrupted(true).await;
    let peer = (g.tree.key.0, Area::Parallel);
    let other = locked(&g.r.registry).slots[&peer].clone();
    let owner = locked(&other).state.execution.unwrap();
    let snapshot = || {
        g.store
            .session(peer.0, peer.1)
            .unwrap()
            .request_queue()
            .unwrap()
            .fingerprint()
            .unwrap()
    };
    let before = snapshot();
    let plan = begin(&g).unwrap();
    assert_eq!(plan.affected.len(), 1);
    assert_eq!(plan.affected[0].area, Area::Parallel);
    assert_eq!(
        g.r.with_queue(&g.store, g.original, |_, _| Ok(())),
        Err(Error::ProjectBusy)
    );
    cancel(&g, &plan);
    let q = repaired(&g);
    // The repaired version must survive yet another inventory and a real retry.
    cancel(&g, &begin(&g).unwrap());
    assert!(repaired(&g).fingerprint().unwrap() == q.fingerprint().unwrap());
    let next = g.retry();
    assert!(next.generation > g.original.generation);
    let t = fifo::target(&g.r, &g.store, g.tree.key);
    let slot = locked(&g.r.registry).slots[&g.tree.key].clone();
    let log = profile(&g.store, g.tree.key).join("received.jsonl");
    assert!(!log.exists() && locked(&slot).flushed[0] == 0);
    assert!(
        g.session().request_queue().unwrap().fingerprint().unwrap() == q.fingerprint().unwrap()
    );
    let resume = || QueueAction::Resume { version: q.version };
    assert!(g.r.change_queue(&g.store, g.original, resume()).is_err());
    g.r.change_queue(&g.store, t, resume()).unwrap();
    assert!(g.r.change_queue(&g.store, t, resume()).is_err());
    let done = fifo::saved(&g.store, t, |q| q.results.len() == 2);
    let execution = locked(&slot).state.execution.unwrap();
    assert!(execution.generation == t.generation && execution.execution_id != g.tick);
    assert!(done.items.is_empty() && done.results[0] == g.waiting.results[0]);
    assert_eq!(done.results[1]["itemId"], q.items[0]["itemId"]);
    assert_eq!(
        done.results[1]["executionId"],
        json!(execution.execution_id)
    );
    assert_eq!(done.results[1]["status"], "succeeded");
    let received = fs::read_to_string(log).unwrap();
    assert_eq!(received.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&received).unwrap()["executionId"],
        json!(execution.execution_id)
    );
    assert_eq!(locked(&slot).flushed[0], 1);
    assert!(snapshot() == before);
    assert_eq!(locked(&other).state.execution, Some(owner));
    assert_eq!(locked(&other).flushed, [1, 1, 0]);
    assert_eq!(
        g.r.stop_execution(owner).await,
        Some(TurnOutcome::Succeeded)
    );
    assert!(g.r.shutdown());
}

// A real failed pause on another slot rejects inventory before its project gate.
fn pending_pause(g: &Prompt, key: Key) -> QueueTarget {
    g.r.ensure(&g.store, &g.startup, key, None).unwrap();
    let t = fifo::target(&g.r, &g.store, key);
    let version = g
        .store
        .session(key.0, key.1)
        .unwrap()
        .queue()
        .unwrap()
        .version;
    inject("parallel/queue.json", Fault::QueueSyncTwice, || {
        assert_eq!(
            g.r.change_queue(&g.store, t, QueueAction::Pause { version }),
            Err(Error::DurabilityUncertain)
        );
    });
    let slot = locked(&g.r.registry).slots[&key].clone();
    assert_eq!(locked(&slot).pending_queue, Some((t.queue_id, version + 1)));
    t
}

fn check_unwound(g: &Prompt, blocked: QueueTarget) {
    {
        let registry = locked(&g.r.registry);
        assert!(!registry.exiting && registry.exit_retry.is_none() && registry.closing.is_empty());
        let other = locked(&registry.slots[&(blocked.project_id, blocked.chat_area)]);
        assert!(other.state.recovery_pending && other.pending_queue.is_some());
        assert_eq!(other.flushed[0], 0);
    }
    assert!(
        g.store
            .list_projects()
            .unwrap()
            .iter()
            .all(|p| p.closing.is_none())
    );
    assert!(
        g.store
            .session(blocked.project_id, blocked.chat_area)
            .unwrap()
            .queue_pending()
            .unwrap()
    );
    assert_eq!(
        g.r.with_queue(&g.store, blocked, |_, _| Ok(())),
        Err(Error::DurabilityUncertain)
    );
    repaired(g);
}

#[tokio::test]
async fn z56_second_slot_rejects_after_main_repair() {
    let g = interrupted(false).await;
    let other = pending_pause(&g, (g.tree.key.0, Area::Parallel));
    assert_eq!(begin(&g).unwrap_err(), Error::DurabilityUncertain);
    check_unwound(&g, other);
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z56_later_project_rolls_back_exit_not_repair() {
    let mut g = interrupted(true).await;
    let id = g.tree.key.0;
    // Both fixture projects have the same label. Do not depend on UUID order.
    g.r.project_action(
        &g.store,
        &mut g.startup,
        id,
        ProjectState::Open,
        ProjectAction::Pin,
    )
    .unwrap();
    let projects = g.store.list_projects().unwrap();
    assert_eq!(projects[0].project_id, id);
    let other = pending_pause(&g, (projects[1].project_id, Area::Parallel));
    let peer = locked(&g.r.registry).slots[&(id, Area::Parallel)].clone();
    let owner = locked(&peer).state.execution.unwrap();
    assert_eq!(
        g.r.begin_exit(&g.store).unwrap_err(),
        Error::DurabilityUncertain
    );
    check_unwound(&g, other);
    assert!(g.r.retry_exit(&g.store, &mut g.startup).unwrap().is_none());
    assert_eq!(locked(&peer).state.execution, Some(owner));
    assert_eq!(locked(&peer).flushed, [1, 1, 0]);
    assert!(!locked(&peer).flow_closing);
    assert_eq!(
        g.r.stop_execution(owner).await,
        Some(TurnOutcome::Succeeded)
    );
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z56_hold_conflict_and_sync_only_pause() {
    let g = interrupted(false).await;
    let before = fs::read(g.path()).unwrap();
    let mut wrong = g.waiting.clone();
    wrong.submissions.last_mut().unwrap()["draftRevision"] = json!(71);
    let changed = serde_json::to_vec(&wrong).unwrap();
    fs::write(g.path(), &changed).unwrap();
    assert_eq!(begin(&g).unwrap_err(), Error::StaleRevision);
    g.held();
    blocked(&g);
    assert!(fs::read(g.path()).unwrap() == changed);
    fs::write(g.path(), &before).unwrap();
    assert_eq!(failing(QUEUE, Fault::Replace, || begin(&g)), Error::Io);
    g.held();
    blocked(&g);
    assert!(fs::read(g.path()).unwrap() == before);
    assert_eq!(
        failing(QUEUE, Fault::QueueSyncTwice, || begin(&g)),
        Error::DurabilityUncertain
    );
    let paused = g.session().queue().unwrap();
    assert_eq!(paused.version, g.waiting.version + 1);
    assert_eq!(paused.paused.as_deref(), Some("manual"));
    let fingerprint = paused.fingerprint().unwrap();
    let bytes = fs::read(g.path()).unwrap();
    let held = || {
        blocked(&g);
        assert!(
            matches!(&locked(&g.tree.slot).flow_recovery,Some(Recovery::Pause(after)) if after==&fingerprint)
        );
        assert!(g.session().queue_pending().unwrap());
        let view = g
            .startup
            .view(&g.store, g.tree.key.0, g.tree.key.1)
            .unwrap();
        assert!(view.queue_pending && view.queue.paused.is_none());
        assert_eq!(view.queue.version, g.waiting.version);
    };
    held();
    let mut wrong = paused;
    wrong.paused = Some("restarted".into());
    let changed = serde_json::to_vec(&wrong).unwrap();
    fs::write(g.path(), &changed).unwrap();
    assert_eq!(begin(&g).unwrap_err(), Error::StaleRevision);
    assert!(fs::read(g.path()).unwrap() == changed);
    held();
    fs::write(g.path(), &bytes).unwrap();
    assert_eq!(
        failing("main", Fault::Directory, || begin(&g)),
        Error::DurabilityUncertain
    );
    held();
    cancel(&g, &begin(&g).unwrap());
    assert!(!g.session().queue_pending().unwrap() && fs::read(g.path()).unwrap() == bytes);
    let q = repaired(&g);
    assert!(q.fingerprint().unwrap() == fingerprint);
    // Local removal is permitted without granting this failed process a new turn.
    let remove = QueueAction::Remove {
        item_id: serde_json::from_value(q.items[0]["itemId"].clone()).unwrap(),
        revision: q.items[0]["revision"].as_u64().unwrap(),
    };
    g.r.change_queue(&g.store, g.original, remove).unwrap();
    let after = g.session().request_queue().unwrap();
    assert!(after.items.is_empty() && after.results == q.results);
    assert_eq!(after.version, q.version + 1);
    assert_eq!(locked(&g.tree.slot).flushed[0], 1);
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z69_two_failed_exits_then_local_cancel_keep_separate_owners() {
    let mut g = interrupted(true).await;
    let id = g.tree.key.0;
    g.r.project_action(
        &g.store,
        &mut g.startup,
        id,
        ProjectState::Open,
        ProjectAction::Pin,
    )
    .unwrap();
    let projects = g.store.list_projects().unwrap();
    assert_eq!(projects[0].project_id, id);
    let later = pending_pause(&g, (projects[1].project_id, Area::Parallel));
    let peer = locked(&g.r.registry).slots[&(id, Area::Parallel)].clone();
    let owner = locked(&peer).state.execution.unwrap();
    let snapshot = |project| {
        g.store
            .session(project, Area::Parallel)
            .unwrap()
            .queue()
            .unwrap()
            .fingerprint()
            .unwrap()
    };
    let original = (snapshot(id), snapshot(later.project_id));
    for _ in 0..2 {
        assert_eq!(
            g.r.begin_exit(&g.store).unwrap_err(),
            Error::DurabilityUncertain
        );
        check_unwound(&g, later);
        assert!(g.r.cancel_close(&g.store, id, g.token).is_err());
        let plan = begin(&g).unwrap();
        assert_eq!(plan.affected.len(), 1);
        assert_eq!(plan.affected[0].area, Area::Parallel);
        cancel(&g, &plan);
        check_unwound(&g, later);
        assert!(original == (snapshot(id), snapshot(later.project_id)));
        let area = locked(&peer);
        assert!(area.matches(owner) && !area.flow_closing);
        assert_eq!(area.flushed, [1, 1, 0]);
    }
    assert_eq!(
        g.r.stop_execution(owner).await,
        Some(TurnOutcome::Succeeded)
    );
    assert!(g.r.shutdown());
    eprintln!("Z69 exits=2 pause_delta=1 stale=2 peer_interrupt_before_confirmation=0");
}
