//! A durable retired head and a recovered unknown head have different owners.
use super::*;
use crate::runtime::flow_delay::Recovery;
use crate::storage::Error;

const QUEUE: &str = "main/queue.json";

fn begin(g: &Gated) -> crate::storage::Result<ClosePlan> {
    g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
}

fn cancel(g: &Gated, plan: &ClosePlan) {
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
}

fn access(g: &Gated) -> crate::storage::Result<u64> {
    g.r.with_queue(&g.store, g.t, |_, q| Ok(q.version))
}

fn uncertain(tail: bool) -> Gated {
    let g = prepare(Task::Plain);
    if tail {
        g.tail();
    }
    let before = g.q();
    inject(QUEUE, Fault::QueueSyncTwice, || g.finish("success"));
    let q = g.q();
    assert_eq!(q.version, before.version + 1);
    assert!(q.head.is_none() && q.results.len() == 1 && q.results[0]["status"] == "succeeded");
    assert_eq!(q.results[0]["executionId"], before.items[0]["executionId"]);
    let slot = g.slot();
    let s = locked(&slot);
    assert!(s.unconfirmed.is_some() && s.state.recovery_pending && s.flow_recovery.is_none());
    assert_eq!(s.state.failure, Some(Failure::Preparation));
    drop(s);
    assert_eq!(access(&g), Err(Error::DurabilityUncertain));
    g
}

fn retired(g: &Gated, tail: bool) {
    let before = g.q();
    let slot = g.slot();
    let owner = locked(&slot).unconfirmed.unwrap();
    inject("main", Fault::Directory, || assert!(begin(g).is_err()));
    assert_eq!(locked(&slot).unconfirmed, Some(owner));
    assert_eq!(access(g), Err(Error::DurabilityUncertain));
    if tail {
        // The terminal was confirmed, but publishing the successor pause failed.
        inject(QUEUE, Fault::Replace, || {
            assert_eq!(begin(g).unwrap_err(), Error::Io)
        });
        let s = locked(&slot);
        assert!(s.state.recovery_pending && s.unconfirmed.is_none());
        assert!(matches!(s.flow_recovery, Some(Recovery::Waiting { .. })));
        drop(s);
        assert_eq!(access(g), Err(Error::DurabilityUncertain));
        assert!(g.q().fingerprint().unwrap() == before.fingerprint().unwrap());
    }
    let plan = begin(g).unwrap();
    assert!(plan.affected.is_empty());
    cancel(g, &plan);
    let q = g.q();
    assert_eq!(q.version, before.version + u64::from(tail));
    assert_eq!(q.paused.as_deref(), tail.then_some("manual"));
    assert!(
        q.results == before.results
            && q.submissions == before.submissions
            && q.items == before.items
    );
    let visible = access(g);
    let s = locked(&slot);
    assert!(s.unconfirmed.is_none() && s.flow_recovery.is_none());
    assert!(s.last_result.is_none() && s.state.retired.unwrap().owner == owner);
    assert_eq!(s.state.failure, Some(Failure::Preparation));
    assert!(!s.state.execution_ready && s.current.is_none());
    assert_eq!(s.flushed[0], 1);
    eprintln!(
        "Z56 retired tail={tail} pending={} version_delta={} frames=1",
        s.state.recovery_pending,
        q.version - before.version
    );
    assert_eq!(visible, Ok(q.version));
    assert!(!s.state.recovery_pending);
}

#[test]
fn z56_confirmed_terminal_without_tail_clears_pending() {
    retired(&uncertain(false), false);
}

#[test]
fn z56_retired_execution_is_replaced_by_pause_proof() {
    retired(&uncertain(true), true);
}

#[test]
fn z56_unconfirmed_owner_survives_unknown_and_cancel() {
    let g = prepare(Task::Plain);
    g.tail();
    let before = g.q();
    let slot = g.slot();
    let owner = locked(&slot).state.execution.unwrap();
    inject(QUEUE, Fault::ReplaceTwice, || g.finish("success"));
    assert!(g.q().fingerprint().unwrap() == before.fingerprint().unwrap());
    for _ in 0..2 {
        let plan = begin(&g).unwrap();
        assert_eq!(plan.affected.len(), 1);
        assert_eq!(plan.affected[0].kind, WaitKind::Unknown);
        cancel(&g, &plan);
        let q = g.q();
        assert_eq!(q.version, before.version + 1);
        assert!(q.items[0]["state"] == "unknown" && q.head == before.head && q.results.is_empty());
        assert!(q.items.last() == before.items.last());
        assert_eq!(q.items[0]["executionId"], json!(owner.execution_id));
        assert_eq!(access(&g), Err(Error::DurabilityUncertain));
        let s = locked(&slot);
        assert_eq!(s.unconfirmed, Some(owner));
        assert!(s.state.recovery_pending && !s.state.execution_ready);
        assert_eq!(s.flushed[0], 1);
    }
    assert!(g.r.shutdown());
}

#[test]
fn z56_healthy_frozen_ticket_is_not_failed_recovery() {
    let g = Gated::new();
    let epoch = g.epoch();
    let before = g.q();
    let slot = g.slot();
    assert!(locked(&slot).flow_ticket.is_some());
    let plan = begin(&g).unwrap();
    {
        let s = locked(&slot);
        assert!(s.flow_closing && !s.state.recovery_pending && s.state.failure.is_none());
        assert!(s.flow_ticket.is_none() && s.flow_recovery.is_some());
    }
    cancel(&g, &plan);
    g.tick(epoch);
    let q = g.q();
    assert_eq!(access(&g), Ok(before.version + 1));
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert_eq!(g.frames().len(), 1);
    let s = locked(&slot);
    assert!(s.flow_recovery.is_none() && !s.state.recovery_pending && s.can_send_direct());
}
