//! Pause the actual stop future. No secondary broadcast receiver stands in for it.
use super::*;
use crate::runtime::{
    Output,
    shared::stop_probe::{ACTIVE, Probe},
};
use std::{
    future::poll_fn,
    pin::Pin as Pinned,
    sync::{Arc, atomic::Ordering::SeqCst, mpsc},
    task::Poll,
};

async fn poll_once<F: Future>(mut f: Pinned<&mut F>) -> Poll<F::Output> {
    tokio::task::unconstrained(poll_fn(|cx| Poll::Ready(f.as_mut().poll(cx)))).await
}

fn queue(l: &Lab) -> crate::storage::Queue {
    let s = l.store.session(l.target.project_id, Area::Main).unwrap();
    assert!(!s.queue_pending().unwrap());
    s.queue().unwrap()
}

fn saved(l: &Lab, owner: Execution, status: &str) {
    let q = queue(l);
    assert_eq!((q.results.len(), q.pending_reports.len()), (1, 1));
    let record = &q.submissions[0];
    assert!(record["execution"] == json!(owner));
    for row in [&q.results[0], &q.pending_reports[0]] {
        assert!(
            row["status"] == status
                && row["itemId"] == record["itemId"]
                && row["executionId"] == json!(owner.execution_id)
                && row["sharedScope"] == record["sharedScope"]
        );
    }
    let peer =
        l.r.states()
            .into_iter()
            .find(|s| s.chat_area == Area::Parallel)
            .unwrap();
    assert!(peer.status == Status::Idle && peer.failure.is_none());
}

fn counts(r: &Runtimes, owner: Execution) -> (usize, usize) {
    let packets = r.observe(owner).unwrap().0;
    assert!(packets.iter().all(|p| p.owner == owner));
    let texts = packets
        .iter()
        .filter(|p| matches!(p.event, Output::Text { .. }))
        .count();
    let ends = packets
        .iter()
        .filter(|p| matches!(p.event, Output::Terminal { .. }))
        .count();
    if ends > 0 {
        assert!(matches!(
            packets.last().unwrap().event,
            Output::Terminal { .. }
        ));
    }
    (texts, ends)
}

fn gate(l: &Lab) -> mpsc::Sender<()> {
    let (release, rx) = mpsc::channel();
    assert_eq!(l.r.control_counts(l.target, Some(rx)), [1, 1, 0]);
    release
}

async fn until(mut seen: impl FnMut() -> bool) {
    timeout(LIMIT, async {
        while !seen() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("missed stop boundary");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Current,
    Expired,
    Revoked,
    NextHead,
    Exit,
    Stalled,
}

async fn burst(end: End) {
    let mut l = Lab::new().await;
    l.question().await;
    l.hold();
    std::fs::write(l._root.path().join("project/burst-before-terminal"), []).unwrap();
    let owner = l.owner();
    let mut a = l.access();
    if end == End::Stalled {
        l.r.control_timeout(SHORT);
    }
    if end == End::Expired {
        a.deadline = Instant::now() + SHORT;
    }
    let p = Arc::new(Probe::default());
    let open = gate(&l);
    ACTIVE
        .scope(p.clone(), async {
            let mut stop = Box::pin(l.r.shared_stop(
                &l.store,
                &a,
                l.version(),
                owner.execution_id,
                l.reg.stop_session(&l.office),
            ));
            assert!(poll_once(stop.as_mut()).await.is_pending());
            until(|| l.r.control_gate_taken(l.target)).await;
            assert_eq!(p.attempts.load(SeqCst), 1);
            open.send(()).unwrap();
            written(&l.r, l.target).await;
            until(|| counts(&l.r, owner) == (640, 0)).await;
            assert_eq!(p.skipped.load(SeqCst), 0);
            // For the healthy case the terminal is already in the ring when we see Lagged.
            if end != End::Current {
                assert!(poll_once(stop.as_mut()).await.is_pending());
                assert_eq!(p.skipped.load(SeqCst), 128);
            }
            if end != End::Stalled {
                release(l._root.path());
                l.cancelled_once(owner).await;
                saved(&l, owner, "cancelled");
                assert_eq!(counts(&l.r, owner), (640, 1));
                match end {
                    End::Expired => {
                        assert!(Instant::now() < a.deadline);
                        assert!(
                            tokio::time::timeout_at(
                                a.deadline.into(),
                                std::future::pending::<()>()
                            )
                            .await
                            .is_err()
                        );
                    }
                    End::Revoked => {
                        l.office
                            .session
                            .try_lock()
                            .unwrap()
                            .grants
                            .remove(&owner.project_id);
                    }
                    End::NextHead => {
                        l.send(Photos::default());
                        let next = l.written_question().await;
                        assert_eq!(l.owner(), next);
                        assert_ne!(next.execution_id, owner.execution_id);
                    }
                    End::Exit => {
                        l.r.begin_exit(&l.store).unwrap();
                    }
                    _ => (),
                }
            }
            let out = timeout(LIMIT, stop).await.unwrap();
            assert_eq!(
                out.is_ok(),
                matches!(end, End::Current | End::NextHead),
                "{end:?}"
            );
            let lag = p.skipped.load(SeqCst);
            let received = p.terminal.load(SeqCst);
            assert!(lag >= 128);
            assert_eq!(
                received,
                usize::from(!matches!(end, End::Stalled | End::Expired))
            );
            if end == End::Stalled {
                assert_eq!(l.main_state().failure, Some(Failure::Timeout));
                assert_eq!(p.attempts.load(SeqCst), 3);
                assert_eq!(counts(&l.r, owner), (640, 1));
                saved(&l, owner, "unknown");
            } else {
                assert!(l.main_state().failure.is_none());
                assert_eq!(p.attempts.load(SeqCst), 2);
                saved(&l, owner, "cancelled");
            }
            let frames = l.r.control_counts(l.target, None);
            assert_eq!(frames, [1 + usize::from(end == End::NextHead), 2, 0]);
            eprintln!("{end:?} skipped={lag} received={received} interrupts=1 results=1 reports=1");
        })
        .await;
}

#[tokio::test]
async fn z52_lagged_then_terminal_with_original_and_replaced_head() {
    for end in [End::Current, End::NextHead] {
        burst(end).await;
    }
}
#[tokio::test]
async fn z52_lagged_late_revoked_and_exit_keep_the_original_result() {
    for end in [End::Expired, End::Revoked, End::Exit] {
        burst(end).await;
    }
}
#[tokio::test]
async fn z52_lagged_missing_terminal_requires_real_process_budget() {
    burst(End::Stalled).await;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Admission,
    Write,
    Escalation,
}

async fn busy(stage: Stage, registry: bool) {
    let mut l = Lab::new().await;
    l.question().await;
    l.hold();
    let owner = l.owner();
    let a = l.access();
    let version = l.version();
    let original = queue(&l).fingerprint().unwrap();
    l.r.control_timeout(SHORT);
    let p = Arc::new(Probe {
        admission_busy: registry && stage == Stage::Admission,
        ..Probe::default()
    });
    ACTIVE
        .scope(p.clone(), async {
            let mut stop = Box::pin(l.r.shared_stop(
                &l.store,
                &a,
                version,
                owner.execution_id,
                l.reg.stop_session(&l.office),
            ));
            let open = (stage == Stage::Write).then(|| gate(&l));
            if stage != Stage::Admission {
                assert!(poll_once(stop.as_mut()).await.is_pending());
                if stage == Stage::Write {
                    until(|| l.r.control_gate_taken(l.target)).await;
                } else {
                    written(&l.r, l.target).await;
                }
            }
            let login = (!registry).then(|| l.office.session.try_lock().unwrap());
            let held = (registry && stage != Stage::Admission).then(|| l.r.hold_registry());
            if let Some(tx) = open {
                tx.send(()).unwrap();
            }
            let out = timeout(LIMIT, stop).await.unwrap();
            drop((login, held));
            assert!(out.is_err());
        })
        .await;
    let expected = match stage {
        Stage::Admission => 1,
        Stage::Write => 2,
        Stage::Escalation => 3,
    };
    assert_eq!(p.attempts.load(SeqCst), expected);
    assert_eq!(p.session_denials.load(SeqCst), usize::from(!registry));
    assert_eq!(p.registry_denials.load(SeqCst), usize::from(registry));
    l.still_running(owner);
    assert!(
        a.lease.live() && l.version() == version && original == queue(&l).fingerprint().unwrap()
    );
    let sent = usize::from(stage == Stage::Escalation);
    assert_eq!(l.r.control_counts(l.target, None), [1, 1 + sent, 0]);
    assert_eq!(counts(&l.r, owner).1, 0);
    if sent == 1 {
        release(l._root.path());
        l.cancelled_once(owner).await;
        saved(&l, owner, "cancelled");
        assert_eq!(counts(&l.r, owner).1, 1);
    }
    eprintln!("{stage:?} registry={registry} denied=1 interrupts={sent} results={sent}");
}

#[tokio::test]
async fn z52_login_busy_never_authorizes_a_signal_or_escalation() {
    for stage in [Stage::Admission, Stage::Write, Stage::Escalation] {
        busy(stage, false).await;
    }
}
#[tokio::test]
async fn z52_registry_busy_never_authorizes_a_signal_or_escalation() {
    for stage in [Stage::Admission, Stage::Write, Stage::Escalation] {
        busy(stage, true).await;
    }
}

#[tokio::test]
async fn z52_forward_registry_lock_after_terminal_is_not_a_permit_denial() {
    let mut l = Lab::new().await;
    l.question().await;
    l.hold();
    let owner = l.owner();
    let a = l.access();
    let p = Arc::new(Probe::default());
    ACTIVE
        .scope(p.clone(), async {
            let mut stop = Box::pin(l.r.shared_stop(
                &l.store,
                &a,
                l.version(),
                owner.execution_id,
                l.reg.stop_session(&l.office),
            ));
            assert!(poll_once(stop.as_mut()).await.is_pending());
            written(&l.r, l.target).await;
            release(l._root.path());
            l.cancelled_once(owner).await;
            let before = queue(&l).fingerprint().unwrap();
            p.final_registry.set(l.r.hold_registry()).unwrap();
            assert!(timeout(LIMIT, stop).await.unwrap().is_ok());
            assert_eq!(p.final_busy.load(SeqCst), 1);
            assert_eq!(p.registry_denials.load(SeqCst), 0);
            assert_eq!(p.attempts.load(SeqCst), 2);
            assert_eq!(p.terminal.load(SeqCst), 1);
            assert_eq!(l.r.control_counts(l.target, None), [1, 2, 0]);
            assert!(before == queue(&l).fingerprint().unwrap());
            saved(&l, owner, "cancelled");
        })
        .await;
}

mod confirmation;
mod registration;

#[tokio::test]
async fn z52_confirm_already_saved_cancel_after_short_login_read() {
    let mut l = Lab::new().await;
    l.question().await;
    l.hold();
    let owner = l.owner();
    let a = l.access();
    let frame = l.stop_frame(owner.execution_id);
    let raw = serde_json::to_vec(&frame).unwrap();
    let p = Arc::new(Probe::default());
    let reply = ACTIVE
        .scope(p.clone(), async {
            let mut handler = Box::pin(l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw));
            assert!(poll_once(handler.as_mut()).await.is_pending());
            written(&l.r, l.target).await;
            release(l._root.path());
            until(|| counts(&l.r, owner).1 == 1).await;
            let s = l.store.session(owner.project_id, owner.chat_area).unwrap();
            let q = s.queue().unwrap();
            assert!(
                !s.queue_pending().unwrap()
                    && q.results.len() == 1
                    && q.results[0]["status"] == "cancelled"
            );
            let login = l.office.session.try_lock().unwrap();
            assert!(poll_once(handler.as_mut()).await.is_pending());
            assert_eq!(p.terminal.load(SeqCst), 1);
            assert_eq!(p.session_denials.load(SeqCst), 1);
            assert!(a.lease.live() && now() < frame["deadline"].as_u64().unwrap());
            drop(login);
            assert!(l.office.session.try_lock().is_err());
            timeout(LIMIT, handler).await.unwrap().unwrap().unwrap()
        })
        .await;
    assert!(
        l.reg.checked
            && l.reg
                .original(&l.store, &l.office.session.try_lock().unwrap())
                .is_ok()
    );
    assert!(now() < frame["deadline"].as_u64().unwrap() && a.lease.live());
    l.cancelled_once(owner).await;
    saved(&l, owner, "cancelled");
    assert_eq!(reply["code"].as_str(), Some(""));
}
