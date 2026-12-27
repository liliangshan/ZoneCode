//! Only the login availability wait is allowed to suspend. Change one fact during that wait.
use super::*;
use crate::runtime::shared::steady;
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
    NextWriter,
    NextReader,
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
            saved(&l, owner, "cancelled");
            let mut login = l.office.session.try_write().unwrap();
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
            // Keep the old rights alive in the epoch case: a nonzero weak count
            // alone cannot certify that the current ones are still the original.
            let allowed = login.allowed.get_mut(&owner.project_id).unwrap();
            let _prior = allowed.rights.clone();
            match change {
                Change::Login => login.user.as_mut().unwrap().token = "changed".into(),
                Change::Grant => login.set_grant(owner.project_id, Grant::Unauthorized),
                Change::Epoch => allowed.rights = Arc::new(()),
                Change::Lease => {
                    *a.lease.connection.upgrade().unwrap().lock().unwrap() = Instant::now().into()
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
                Change::Deadline | Change::NextWriter | Change::NextReader => (),
            }
            let tampered = original.fingerprint().unwrap() != changed.fingerprint().unwrap();
            if tampered {
                std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
            }
            let before = std::fs::read(&path).unwrap();
            let result = if change == Change::Deadline {
                // Nobody gives the login back. With this clock the next thing that happens is the end of the request, however
                // busy the computer is.
                tokio::time::pause();
                let result = timeout(Duration::from_secs(60), stop).await.unwrap();
                let late = steady().checked_duration_since(a.deadline);
                assert!(late.is_some_and(|late| late < Duration::from_millis(10)));
                drop(login);
                result
            } else {
                // Whoever is already queued behind us gets the login next. If that is another
                // change, the second try must give up rather than start another wait. Somebody
                // who only looks at it does not get in the way.
                let session = &l.office.session;
                let mut next = Box::pin(async {
                    if change == Change::NextReader {
                        drop(session.read().await);
                    } else {
                        drop(session.write().await);
                    }
                });
                let second = matches!(change, Change::NextWriter | Change::NextReader);
                if second {
                    assert!(poll_once(next.as_mut()).await.is_pending());
                }
                drop(login);
                assert!(session.try_write().is_err());
                let result = timeout(LIMIT, stop).await.unwrap();
                if second {
                    assert!(poll_once(next.as_mut()).await.is_ready());
                }
                result
            };
            assert_eq!(p.attempts.load(SeqCst), 2);
            assert_eq!(
                p.session_denials.load(SeqCst),
                1 + usize::from(change == Change::NextWriter)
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
            } else if change == Change::NextReader {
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
    // The clock stands still after the last one.
    for change in [Change::NextWriter, Change::NextReader, Change::Deadline] {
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
