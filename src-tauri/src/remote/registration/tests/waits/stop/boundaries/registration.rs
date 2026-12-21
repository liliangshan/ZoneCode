//! Check the registration immediately on the two early stop exits, before any new frame.
use super::*;
use crate::remote::registration::operations::{LOGIN_WAIT, STOP_EDGE, StopEdge};
use deadlines::{Control, End as Clock, Peer, arm_for, handle, reply_code, revoked_routes};
use std::cell::Cell;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Point {
    Busy,
    Missing,
    Queued,
    Written,
    Saved,
}

async fn exercise(point: Point, clock: Clock, fence: bool) {
    let mut control = Control::new().await;
    let mut l = Lab::new().await;
    let peer = Peer::prepare(&mut l).await;
    l.question().await;
    l.hold();
    let owner = l.owner();
    let mut a = l.access();
    let original = queue(&l);
    assert!(original.items[0]["phase"] == "written" && original.results.is_empty());
    assert_eq!(l.r.control_counts(l.target, None), [1, 1, 0]);
    let originals = [
        l.frame("queue.request", json!({"op":"read"})),
        peer.cancel_frame(&l),
    ];
    let mut frame = l.stop_frame(owner.execution_id);
    let version = l.reg.probes[&Area::Main].version;
    let seq = l.reg.seq;
    let open = (point == Point::Queued).then(|| gate(&l));
    let probe = Arc::new(Probe::default());
    let has_write = matches!(point, Point::Written | Point::Saved);
    let expired = matches!(clock, Clock::Account | Clock::All);
    let global = expired || fence;
    let start = Instant::now();
    let at = arm_for(&mut l, &mut a, &mut frame, SHORT, clock);
    let account = l.reg.expires;
    let raw = serde_json::to_vec(&frame).unwrap();
    let mut handler = Box::pin(l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw));
    let edge = || STOP_EDGE.with(Cell::get).unwrap();
    let drive = async {
        // Poll exactly through the first successful login and lease. The connection lock
        // cannot be taken earlier: the normal lease check itself reads that clock.
        assert!(poll_once(handler.as_mut()).await.is_pending());
        assert_eq!(edge(), StopEdge::Leased);
        let (login, acquired) = LOGIN_WAIT.with(Cell::get).unwrap();
        assert!(acquired && login > Instant::now() && login <= Instant::now() + SHORT);
        if matches!(point, Point::Busy | Point::Missing) {
            if point == Point::Missing {
                // Simulate preemption through the selected real cutoff, not a failed login.
                let cutoff = at.max(login);
                assert!(
                    tokio::time::timeout_at(cutoff.into(), std::future::pending::<()>())
                        .await
                        .is_err()
                );
                assert!(Instant::now() >= cutoff);
            }
            let mut state = l.office.session.try_lock().unwrap();
            if fence {
                state.fence();
            }
            let out = poll_fn(|cx| {
                let connection = a.lease.connection.upgrade().unwrap();
                let _busy = (point == Point::Busy).then(|| connection.try_lock().unwrap());
                if point == Point::Busy {
                    assert!(Instant::now() < login && !expired);
                }
                let Poll::Ready(reply) = handler.as_mut().poll(cx) else {
                    panic!("early stop waited for a lock");
                };
                Poll::Ready(reply)
            })
            .await;
            assert_eq!(edge(), StopEdge::Missing);
            assert_eq!(probe.attempts.load(SeqCst), 0);
            return out;
        }
        assert!(poll_once(handler.as_mut()).await.is_pending());
        let StopEdge::Waiting(until_stop) = edge() else {
            panic!("stop not armed")
        };
        assert!(until_stop <= login && until_stop > Instant::now());
        if point == Point::Queued {
            until(|| l.r.control_gate_taken(l.target)).await;
            assert_eq!(l.r.stop_flags(owner), (true, false));
        } else {
            written(&l.r, l.target).await;
            assert_eq!(l.r.stop_flags(owner), (false, true));
        }
        let mut state = l.office.session.try_lock().unwrap();
        let session = l.store.session(owner.project_id, owner.chat_area).unwrap();
        if point == Point::Saved {
            release(l._root.path());
            until(|| counts(&l.r, owner).1 == 1).await;
            let q = session.queue().unwrap();
            assert!(!session.queue_pending().unwrap() && q.results.len() == 1);
            assert!(q.results[0]["status"] == "cancelled");
        }
        assert!(poll_once(handler.as_mut()).await.is_pending());
        let confirmed = usize::from(point == Point::Saved);
        assert_eq!(probe.terminal.load(SeqCst), confirmed);
        assert_eq!(probe.session_denials.load(SeqCst), confirmed);
        assert!(l.r.matches_history_view(a.target));
        let snapshot = session.queue().unwrap().fingerprint().unwrap();
        let wake = l.store.report_changes();
        assert!(Instant::now() < until_stop);
        if fence {
            state.fence();
        }
        // The inner deadline may fire first. Keep the original login busy through the
        // outer timer so recheck cannot return an indistinguishable normal rejection.
        let out = timeout(LIMIT, &mut handler).await.expect("unbounded stop");
        assert_eq!(edge(), StopEdge::Elapsed(until_stop));
        assert!(Instant::now() >= until_stop);
        assert_eq!(probe.session_denials.load(SeqCst), confirmed);
        assert_eq!(probe.attempts.load(SeqCst), 1 + usize::from(has_write));
        assert!(!wake.has_changed().unwrap() && !session.queue_pending().unwrap());
        assert!(snapshot == session.queue().unwrap().fingerprint().unwrap());
        out
    };
    let reply = ACTIVE
        .scope(
            probe.clone(),
            LOGIN_WAIT.scope(Cell::new(None), STOP_EDGE.scope(Cell::new(None), drive)),
        )
        .await;
    drop(handler);
    reply_code(&frame, reply, "STALE_TARGET");
    // No heartbeat, handler, or call to can_publish between the reply and this snapshot.
    let seen = l.reg.clients.viewer_evidence(&a, &frame).1.is_some();
    let retained = (
        l.reg.checked,
        l.reg.socket == Some(l.socket),
        l.reg.hello.is_some(),
        l.reg.seq,
        l.reg.probes.len(),
        seen,
    );
    assert_eq!(now() >= account, expired);
    assert_eq!(l.reg.epoch.live().is_err(), fence);
    let live = a.lease.live();
    let confirmed = l.reg.confirmed(l.socket, l.target, version);
    let elapsed = start.elapsed().as_millis();
    if let Some(open) = open {
        open.send(()).unwrap();
        until(|| !l.r.stop_flags(owner).0).await;
    }
    let writes = usize::from(has_write);
    assert_eq!(l.r.control_counts(l.target, None), [1, 1 + writes, 0]);
    if point != Point::Saved {
        l.still_running(owner);
        assert_eq!(counts(&l.r, owner).1, 0);
        assert!(queue(&l).fingerprint().unwrap() == original.fingerprint().unwrap());
        if has_write {
            release(l._root.path());
        } else {
            assert_eq!(l.r.stop_flags(owner), (false, false));
            assert_eq!(l.main_state().waiting_for, Some(WaitKind::Question));
        }
    }
    if has_write {
        l.cancelled_once(owner).await;
        saved(&l, owner, "cancelled");
    }
    assert_eq!(counts(&l.r, owner).1, writes);
    assert!(l.main_state().failure.is_none());
    let after = queue(&l).fingerprint().unwrap();
    eprintln!(
        "Z61 {point:?} {clock:?} fence={fence} elapsed_ms={elapsed} retained={retained:?} main_live={live} confirmed={confirmed} writes={writes} terminals={writes}"
    );
    control.verify().await;
    if global {
        assert_eq!(retained, (false, false, false, 0, 0, false));
        assert!(!live && !confirmed);
        revoked_routes(&mut l, &a, &peer, &originals).await;
    } else {
        assert_eq!(retained, (true, true, true, seq, 2, true));
        let valid = clock == Clock::Request;
        assert_eq!((live, confirmed), (valid, valid));
        assert_eq!(l.r.shared_read(&l.store, &a, None).is_ok(), valid);
        peer.preserved(&mut l).await;
        reply_code(
            &originals[0],
            handle(&mut l, &originals[0]).await,
            if valid { "" } else { "STALE_TARGET" },
        );
    }
    assert!(after == queue(&l).fingerprint().unwrap());
    assert_eq!(l.r.control_counts(l.target, None), [1, 1 + writes, 0]);
    assert_eq!(counts(&l.r, owner).1, writes);
}

#[tokio::test]
async fn z61_missing_deadline_local_only() {
    exercise(Point::Busy, Clock::Request, false).await;
    for clock in [Clock::Request, Clock::Probe, Clock::BothLocal] {
        exercise(Point::Missing, clock, false).await;
    }
}

#[tokio::test]
async fn z61_missing_deadline_busy_and_fenced() {
    exercise(Point::Busy, Clock::Request, true).await;
}

#[tokio::test]
async fn z61_missing_deadline_account() {
    exercise(Point::Missing, Clock::Account, false).await;
}

#[tokio::test]
async fn z61_missing_deadline_simultaneous_expiry() {
    exercise(Point::Missing, Clock::All, false).await;
}

#[tokio::test]
async fn z61_outer_timeout_local_only() {
    for point in [Point::Queued, Point::Written, Point::Saved] {
        for clock in [Clock::Request, Clock::Probe] {
            exercise(point, clock, false).await;
        }
    }
}

#[tokio::test]
async fn z61_outer_timeout_fenced_before_admission() {
    exercise(Point::Queued, Clock::Request, true).await;
}

#[tokio::test]
async fn z61_outer_timeout_account_after_write() {
    exercise(Point::Written, Clock::Account, false).await;
}

#[tokio::test]
async fn z61_outer_timeout_fenced_after_write() {
    exercise(Point::Written, Clock::Probe, true).await;
}

#[tokio::test]
async fn z61_outer_timeout_saved_during_simultaneous_expiry() {
    exercise(Point::Saved, Clock::All, false).await;
}

#[tokio::test]
async fn z61_outer_timeout_fenced_during_final_read() {
    exercise(Point::Saved, Clock::Request, true).await;
}
