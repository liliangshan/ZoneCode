//! Only the login availability wait is allowed to suspend. Change one fact during that wait.
use super::*;
use crate::storage::{
    Error,
    tests::{Fault, failing},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Login,
    Lease,
    Grant,
    Epoch,
    Deadline,
    SecondReader,
    Exit,
    Ack,
    Generation,
    Scope,
    Duplicate,
    Timestamp,
    Draft,
    Fingerprint,
    Client,
    Pending,
}

async fn confirm(change: Change) {
    let mut l = Lab::new().await;
    l.question().await;
    l.hold();
    let owner = l.owner();
    let mut a = l.access();
    if change == Change::Deadline {
        a.deadline = Instant::now() + SHORT;
    }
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
            saved(&l, owner, "cancelled");
            let mut login = l.office.session.try_lock().unwrap();
            assert!(poll_once(stop.as_mut()).await.is_pending());
            assert_eq!(p.session_denials.load(SeqCst), 1);
            assert_eq!(p.terminal.load(SeqCst), 1);
            assert!(a.lease.live() && Instant::now() < a.deadline);
            // The suspended reader no longer owns a registry, area or storage lock.
            assert!(l.r.matches_history_view(a.target));
            let s = l.store.session(owner.project_id, owner.chat_area).unwrap();
            let original = s.queue().unwrap();
            let mut changed = original.clone();
            let path = l
                ._root
                .path()
                .join("data/sessions")
                .join(owner.project_id.to_string())
                .join("main/queue.json");
            let wake = l.store.report_changes();
            // Keep the old authority alive in the epoch case: a nonzero weak count
            // alone cannot certify that the current login is still the original.
            let _prior = login.authority.clone();
            match change {
                Change::Login => login.revision = Uuid::new_v4(),
                Change::Grant => {
                    login.grants.remove(&owner.project_id);
                }
                Change::Epoch => login.authority = Arc::new(()),
                Change::Lease => {
                    *a.lease.connection.upgrade().unwrap().lock().unwrap() = Instant::now()
                }
                Change::Exit => {
                    l.r.begin_exit(&l.store).unwrap();
                }
                Change::Ack => s
                    .confirm_report(&original.pending_reports[0], None)
                    .unwrap(),
                Change::Generation => {
                    changed.submissions[0]["execution"]["generation"] = json!(owner.generation + 1)
                }
                Change::Scope => changed.results[0]["sharedScope"] = json!("other"),
                Change::Duplicate => changed.results.push(changed.results[0].clone()),
                Change::Timestamp => changed.results[0]["createdAt"] = json!(1),
                Change::Draft => changed.submissions[0]["draftRevision"] = json!(2),
                Change::Fingerprint => {
                    changed.submissions[0]["fingerprint"] = json!("a".repeat(64))
                }
                Change::Client => {
                    changed.submissions[0]["clientSubmission"] = json!(Uuid::new_v4())
                }
                Change::Pending => {
                    let mut next = original.clone();
                    next.version += 1;
                    assert_eq!(
                        failing("main/queue.json", Fault::QueueSyncTwice, || s
                            .save_barrier(&next)),
                        Error::DurabilityUncertain
                    );
                }
                Change::Deadline | Change::SecondReader => (),
            }
            let tampered = original.fingerprint().unwrap() != changed.fingerprint().unwrap();
            if tampered {
                std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
            }
            let before = std::fs::read(&path).unwrap();
            let result = if change == Change::Deadline {
                let result = timeout(LIMIT, stop).await.unwrap();
                assert!(Instant::now() >= a.deadline);
                drop(login);
                result
            } else {
                // A waiter already queued behind us must win the next FIFO handoff.
                // The second try_lock must give up rather than start another wait.
                let mut next = Box::pin(l.office.session.lock());
                if change == Change::SecondReader {
                    assert!(poll_once(next.as_mut()).await.is_pending());
                }
                drop(login);
                assert!(l.office.session.try_lock().is_err());
                let result = timeout(LIMIT, stop).await.unwrap();
                if change == Change::SecondReader {
                    assert!(poll_once(next.as_mut()).await.is_ready());
                }
                result
            };
            assert_eq!(p.attempts.load(SeqCst), 2);
            assert_eq!(
                p.session_denials.load(SeqCst),
                1 + usize::from(change == Change::SecondReader)
            );
            assert_eq!(l.r.control_counts(l.target, None), [1, 2, 0]);
            assert_eq!(counts(&l.r, owner).1, 1);
            assert_eq!(s.queue_pending().unwrap(), change == Change::Pending);
            assert!(!wake.has_changed().unwrap() && before == std::fs::read(&path).unwrap());
            if tampered {
                std::fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
            }
            if change == Change::Ack {
                let q = queue(&l);
                assert!(q.pending_reports.is_empty() && q.results == original.results);
                assert!(result.is_ok());
            } else {
                assert_eq!(result.err(), Some("QUEUE_OUTCOME_UNKNOWN"), "{change:?}");
            }
            eprintln!("{change:?} attempts=2 interrupts=1 terminals=1 written_by_lookup=0");
        })
        .await;
}

#[tokio::test]
async fn z52_final_read_rechecks_original_authority_and_exit() {
    for change in [
        Change::Grant,
        Change::Login,
        Change::Epoch,
        Change::Lease,
        Change::Exit,
    ] {
        confirm(change).await;
    }
}
#[tokio::test]
async fn z52_final_read_uses_one_wait_with_original_cutoff() {
    for change in [Change::Deadline, Change::SecondReader] {
        confirm(change).await;
    }
}
#[tokio::test]
async fn z52_final_read_requires_same_confirmed_execution_and_result() {
    for change in [
        Change::Ack,
        Change::Pending,
        Change::Generation,
        Change::Scope,
        Change::Duplicate,
        Change::Timestamp,
        Change::Draft,
        Change::Fingerprint,
        Change::Client,
    ] {
        confirm(change).await;
    }
}
