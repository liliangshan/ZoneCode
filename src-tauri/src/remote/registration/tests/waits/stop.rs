//! Disposable controller and CLI. Hold either side of the interrupt write independently.
use super::*;
use crate::runtime::{Execution, Failure};
use crate::storage::CloseKind;
use std::path::Path;

const SHORT: Duration = Duration::from_millis(350);

pub(super) async fn written(r: &Runtimes, t: QueueTarget) {
    timeout(LIMIT, async {
        while r.control_counts(t, None)[1] == 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("missing interrupt");
    assert_eq!(r.control_counts(t, None), [1, 2, 0]);
}

pub(super) fn release(root: &Path) {
    std::fs::write(root.join("project/release-terminal"), []).unwrap();
}

impl Lab {
    pub(super) fn hold(&self) {
        std::fs::write(self._root.path().join("project/hold-terminal"), []).unwrap();
    }

    fn stop_frame(&self, run: Uuid) -> Value {
        self.frame(
            "queue.request",
            json!({"op":"stop","runId":run,"queueVersion":self.version(),"queueId":self.access().queue_id()}),
        )
    }

    fn owner(&self) -> Execution {
        self.r.shared_owner(&self.store, &self.access()).unwrap()
    }

    fn main_state(&self) -> State {
        self.r
            .states()
            .into_iter()
            .find(|s| s.chat_area == Area::Main)
            .unwrap()
    }

    fn still_running(&self, owner: Execution) {
        let s = self.main_state();
        assert_eq!(s.status, Status::Running);
        assert!(s.execution == Some(owner) && s.pid.is_some() && s.failure.is_none());
        let q = self
            .store
            .session(self.target.project_id, Area::Main)
            .unwrap()
            .queue()
            .unwrap();
        assert!(q.results.is_empty() && q.items[0]["state"] == "running");
        let peer = self
            .r
            .states()
            .into_iter()
            .find(|s| s.chat_area == Area::Parallel)
            .unwrap();
        assert!(peer.status == Status::Idle && peer.failure.is_none() && peer.pid.is_some());
    }

    async fn cancelled_once(&self, owner: Execution) {
        timeout(LIMIT, async {
            while self.main_state().status == Status::Running {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let s = self.main_state();
        assert_eq!(s.outcome, Some(TurnOutcome::Cancelled));
        assert!(s.status == Status::Idle && s.pid.is_some());
        assert_eq!(self.r.control_counts(self.target, None), [1, 2, 0]);
        let q = self
            .store
            .session(self.target.project_id, Area::Main)
            .unwrap()
            .queue()
            .unwrap();
        assert_eq!(q.results.len(), 1);
        assert!(
            q.results[0]["status"] == "cancelled"
                && q.results[0]["executionId"] == owner.execution_id.to_string()
        );
    }
}

/// Positive control for D23: a real local approval releases the marker. A later stop
/// can cancel the remaining work, but it cannot take that write back.
#[tokio::test]
async fn desktop_approval_before_stop_is_not_rolled_back() {
    let mut lab = Lab::new().await;
    let folder = lab._root.path().join("project");
    let marker = folder.join("approved-marker");
    std::fs::write(folder.join("permission-on-input"), []).unwrap();
    lab.send(Photos::default());
    let owner = lab.written_control(WaitKind::Permission).await;
    let waiting = lab.heartbeat();
    assert_eq!(waiting["runId"], json!(owner.execution_id));
    assert_eq!(waiting["waitingApproval"], true);
    // Negotiating ordinary answers does not turn a permission into a question.
    assert_eq!(waiting["waitReason"], "desktopApproval");
    assert!(waiting.get("questions").is_none());
    assert!(!marker.exists());
    let version = lab.version();
    let decision = lab
        .r
        .answer_confirmed(owner, "grant", crate::runtime::ControlDecision::Allow);
    assert!(timeout(LIMIT, decision).await.unwrap().is_some());
    timeout(LIMIT, async {
        while !marker.exists() || lab.main_state().waiting_for.is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let resumed = lab.heartbeat();
    assert_eq!(resumed["waitingApproval"], false);
    assert_eq!(resumed["runId"], waiting["runId"]);
    // Checkpointing Allow changed the revision. A click made before that write
    // must report a conflict, not silently acquire the newer permission.
    let lab = &lab;
    let stop = |revision| async move {
        lab.r
            .shared_stop(
                &lab.store,
                &lab.access(),
                revision,
                owner.execution_id,
                lab.reg.stop_session(&lab.office),
            )
            .await
    };
    assert_eq!(stop(version).await.unwrap_err(), "QUEUE_CONFLICT");
    lab.still_running(owner);
    assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 1]);
    // An explicit stop with a fresh snapshot can still interrupt the same run.
    stop(lab.version()).await.unwrap();
    assert_eq!(lab.main_state().outcome, Some(TurnOutcome::Cancelled));
    assert_eq!(lab.r.control_counts(lab.target, None), [1, 2, 1]);
    assert_eq!(std::fs::read(marker).unwrap(), b"fixture");
}

#[tokio::test]
async fn rm4_request_deadline_preserves_late_terminal() {
    let mut lab = Lab::new().await;
    lab.question().await;
    lab.hold();
    let owner = lab.owner();
    let mut frame = lab.stop_frame(owner.execution_id);
    frame["deadline"] = json!(now() + 180);
    let raw = serde_json::to_vec(&frame).unwrap();
    let response = timeout(
        Duration::from_secs(1),
        lab.reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw),
    )
    .await
    .expect("ignored request deadline")
    .unwrap()
    .unwrap();
    assert_eq!(response["code"], "STALE_TARGET");
    lab.still_running(owner);
    assert_eq!(lab.r.control_counts(lab.target, None), [1, 2, 0]);
    let retry = serde_json::to_vec(&lab.stop_frame(owner.execution_id)).unwrap();
    let result = lab
        .reg
        .handle(lab.socket, &lab.office, &lab.store, &lab.r, &retry)
        .await;
    assert!(!result.is_ok_and(|v| v.is_some_and(|f| f["code"] == "")));
    release(lab._root.path());
    lab.cancelled_once(owner).await;
}

#[tokio::test]
async fn rm4_native_deadline_does_not_become_process_timeout() {
    let mut lab = Lab::new().await;
    lab.question().await;
    lab.hold();
    let owner = lab.owner();
    let mut access = lab.access();
    lab.r.control_timeout(SHORT);
    access.deadline = Instant::now() + Duration::from_millis(120);
    let result = lab
        .r
        .shared_stop(
            &lab.store,
            &access,
            lab.version(),
            owner.execution_id,
            lab.reg.stop_session(&lab.office),
        )
        .await;
    assert!(result.is_err());
    lab.still_running(owner);
    release(lab._root.path());
    lab.cancelled_once(owner).await;
}

#[tokio::test]
async fn rm4_logout_revoke_and_session_change_fence_escalation() {
    for case in ["logout", "revoke", "grant", "login", "expired", "identity"] {
        let mut lab = Lab::new().await;
        lab.question().await;
        lab.hold();
        lab.r.control_timeout(SHORT);
        let owner = lab.owner();
        let raw = serde_json::to_vec(&lab.stop_frame(owner.execution_id)).unwrap();
        let (response, ()) = tokio::join!(biased;
            lab.reg.handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw), async {
                written(&lab.r, lab.target).await;
                let office = &lab.office;
                match case {
                    "logout" => {
                        let revision = office.snapshot().await.revision();
                        let (result, ()) = tokio::join!(office.act(&lab.store, revision, Action::Logout {}), async {
                            reply(accept(&lab.listener, "POST ").await.0, json!({"ok":true})).await;
                        });
                        assert!(result.email.is_none());
                    }
                    "revoke" => revoke(office, &lab.store, &lab.listener, lab.target.project_id).await,
                    _ => {
                        let mut state = office.session.try_write().expect("stop held login");
                        match case {
                            "grant" => state.set_grant(lab.target.project_id, Grant::Unauthorized),
                            "expired" => state.user.as_mut().unwrap().expires_at = now(),
                            "identity" => state.machine.as_mut().unwrap().identity_version += 1,
                            _ => state.fence(),
                        }
                    }
                }
            }
        );
        assert!(!response.is_ok_and(|v| v.is_some_and(|f| f["code"] == "")));
        lab.still_running(owner);
        release(lab._root.path());
        lab.cancelled_once(owner).await;
        lab.no_more().await;
    }
}

#[tokio::test]
async fn rm4_delayed_writer_rechecks_before_interrupt() {
    for case in ["revoke", "deadline", "exit", "version"] {
        let mut lab = Lab::new().await;
        lab.question().await;
        let owner = lab.owner();
        let mut frame = lab.stop_frame(owner.execution_id);
        if case == "deadline" {
            frame["deadline"] = json!(now() + 140);
        }
        let raw = serde_json::to_vec(&frame).unwrap();
        let (open, gate) = std::sync::mpsc::channel();
        let before = lab.r.control_counts(lab.target, Some(gate));
        let (result, ()) = tokio::join!(biased;
            lab.reg.handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw), async {
                timeout(LIMIT, async {
                    while !lab.r.control_gate_taken(lab.target) { tokio::task::yield_now().await; }
                }).await.unwrap();
                match case {
                    "exit" => { lab.r.begin_exit(&lab.store).unwrap(); }
                    "version" => lab.r.change_queue(&lab.store, lab.target, QueueAction::Pause {
                        version: frame["queue"]["queueVersion"].as_u64().unwrap(),
                    }).unwrap(),
                    "deadline" => tokio::time::sleep(Duration::from_millis(200)).await,
                    _ => revoke(&lab.office, &lab.store, &lab.listener, lab.target.project_id).await,
                }
                open.send(()).unwrap();
            }
        );
        assert!(!result.is_ok_and(|v| v.is_some_and(|f| f["code"] == "")));
        lab.still_running(owner);
        assert_eq!(lab.r.control_counts(lab.target, None), before);
        assert_eq!(lab.main_state().waiting_for, Some(WaitKind::Question));
        // A legitimate local decision must not join a discarded remote reservation.
        assert_eq!(
            lab.r.stop_execution(owner).await,
            Some(TurnOutcome::Cancelled)
        );
        lab.cancelled_once(owner).await;
    }
}

#[tokio::test]
async fn rm4_close_exit_and_changed_queue_do_not_escalate() {
    for case in ["exit", "close", "version", "clock"] {
        let mut lab = Lab::new().await;
        lab.question().await;
        lab.hold();
        lab.r.control_timeout(SHORT);
        let owner = lab.owner();
        let access = lab.access();
        let version = lab.version();
        let (result, ()) = tokio::join!(biased;
            lab.r.shared_stop(&lab.store, &access, version, owner.execution_id, lab.reg.stop_session(&lab.office)), async {
                written(&lab.r, lab.target).await;
                match case {
                    "exit" => { lab.r.begin_exit(&lab.store).unwrap(); }
                    "close" => { lab.r.begin_close(&lab.store, lab.target.project_id, CloseKind::Close).unwrap(); }
                    "version" => lab.pause(),
                    _ => *access.lease.connection.upgrade().unwrap().lock().unwrap() = Instant::now().into(),
                }
            }
        );
        assert!(result.is_err());
        lab.still_running(owner);
        release(lab._root.path());
        lab.cancelled_once(owner).await;
    }
}

#[tokio::test]
async fn rm4_wrong_owner_and_closed_gates_never_signal() {
    let mut lab = Lab::new().await;
    lab.question().await;
    let owner = lab.owner();
    let version = lab.version();
    for case in [
        "expired",
        "generation",
        "run",
        "scope",
        "queue",
        "version",
        "area",
        "exit",
    ] {
        let mut access = lab.access();
        let mut run = owner.execution_id;
        let mut v = version;
        match case {
            "expired" => access.deadline = Instant::now(),
            "generation" => access.target.generation += 1,
            "run" => run = Uuid::new_v4(),
            "scope" => access.lease.scope.clear(),
            "queue" => access.target.queue_id = Uuid::new_v4(),
            "version" => v += 1,
            "area" => access.target.chat_area = Area::Parallel,
            _ => {
                lab.r.begin_exit(&lab.store).unwrap();
            }
        }
        assert!(
            lab.r
                .shared_stop(
                    &lab.store,
                    &access,
                    v,
                    run,
                    lab.reg.stop_session(&lab.office)
                )
                .await
                .is_err()
        );
        lab.still_running(owner);
        assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 0]);
    }
}

#[tokio::test]
async fn rm4_session_lock_and_registration_window_bound_waits() {
    for stage in [
        "before",
        "after",
        "heartbeat",
        "account",
        "login-wait",
        "final-wait",
    ] {
        let mut lab = Lab::new().await;
        lab.question().await;
        lab.hold();
        let owner = lab.owner();
        let access = lab.access();
        let mut frame = lab.stop_frame(owner.execution_id);
        if stage == "login-wait" {
            // Registration expires while the first session lock is still unavailable.
            let until = Until::after(Duration::from_millis(200));
            lab.reg.hold_until(Area::Main, until);
            *access.lease.connection.upgrade().unwrap().lock().unwrap() = until;
        } else if stage == "final-wait" {
            // The live account can expire before the original command or heartbeat.
            lab.office
                .session
                .try_write()
                .unwrap()
                .user
                .as_mut()
                .unwrap()
                .expires_at = now() + 200;
        } else {
            frame["deadline"] = json!(now() + 200);
        }
        let raw = serde_json::to_vec(&frame).unwrap();
        if !matches!(stage, "heartbeat" | "account") {
            let before = matches!(stage, "before" | "login-wait");
            let mut held = before.then(|| lab.office.session.try_write().unwrap());
            let mut stop =
                Box::pin(
                    lab.reg
                        .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw),
                );
            if !before {
                tokio::select! {
                    biased;
                    _ = &mut stop => panic!("answered before terminal"),
                    () = written(&lab.r, lab.target) => (),
                }
                held = Some(lab.office.session.try_write().unwrap());
                release(lab._root.path());
            }
            let response = timeout(Duration::from_secs(1), &mut stop)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert_eq!(response["code"], "STALE_TARGET");
            drop(stop);
            drop(held);
            if before {
                assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 0]);
                lab.still_running(owner);
            } else {
                lab.cancelled_once(owner).await;
            }
        } else {
            let mut access = access;
            if stage == "heartbeat" {
                *access.lease.connection.upgrade().unwrap().lock().unwrap() =
                    Until::after(Duration::from_millis(200));
            } else {
                access.lease.expires = now() + 200;
            }
            let result = timeout(
                Duration::from_secs(1),
                lab.r.shared_stop(
                    &lab.store,
                    &access,
                    lab.version(),
                    owner.execution_id,
                    lab.reg.stop_session(&lab.office),
                ),
            )
            .await
            .expect("ignored lease expiry");
            assert!(result.is_err() && !access.lease.live());
            lab.still_running(owner);
            release(lab._root.path());
            lab.cancelled_once(owner).await;
        }
    }
}

/// D17. While a stop is on its way, other phones read, results are confirmed and other directories check their grant. All of
/// them look at the same login, and none of them changes it.
#[tokio::test]
async fn others_who_look_at_the_login_do_not_refuse_a_stop() {
    let mut lab = Lab::new().await;
    lab.question().await;
    let owner = lab.owner();
    let raw = serde_json::to_vec(&lab.stop_frame(owner.execution_id)).unwrap();
    // Somebody looks from before the first check until after the last one.
    let look = lab.office.session.read().await;
    let stop = lab
        .reg
        .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw);
    let reply = timeout(LIMIT, stop).await.unwrap().unwrap().unwrap();
    drop(look);
    assert_eq!(reply["code"], "");
    lab.cancelled_once(owner).await;
}

#[tokio::test]
async fn rm4_local_stop_wins_over_unwritten_or_abandoned_request() {
    for abandon in [false, true] {
        let mut lab = Lab::new().await;
        lab.question().await;
        let owner = lab.owner();
        let access = lab.access();
        let (open, gate) = std::sync::mpsc::channel();
        let before = lab.r.control_counts(lab.target, Some(gate));
        let mut remote = Box::pin(lab.r.shared_stop(
            &lab.store,
            &access,
            lab.version(),
            owner.execution_id,
            lab.reg.stop_session(&lab.office),
        ));
        tokio::select! {
            biased;
            _ = &mut remote => panic!("written through gate"),
            () = async { timeout(LIMIT, async {
                while !lab.r.control_gate_taken(lab.target) { tokio::task::yield_now().await; }
            }).await.unwrap(); } => (),
        }
        assert_eq!(lab.r.control_counts(lab.target, None), before);
        if abandon {
            drop(remote);
            open.send(()).unwrap();
            // FIFO barrier: the local answer behind the abandoned frame must still be deliverable.
            assert!(
                timeout(
                    LIMIT,
                    lab.r
                        .answer_confirmed(owner, "q", crate::runtime::ControlDecision::Cancel)
                )
                .await
                .unwrap()
                .is_some()
            );
            assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 1]);
            lab.still_running(owner);
        } else {
            let (local, (), denied) = tokio::join!(biased; lab.r.stop_execution(owner), async {open.send(()).unwrap();}, remote);
            assert!(denied.is_err());
            assert_eq!(local, Some(TurnOutcome::Cancelled));
            lab.cancelled_once(owner).await;
        }
    }
}

#[tokio::test]
async fn rm4_durable_execution_and_scope_must_match_the_running_head() {
    for fault in ["generation", "scope", "duplicate", "terminal"] {
        let mut lab = Lab::new().await;
        lab.question().await;
        let owner = lab.owner();
        let session = lab
            .store
            .session(lab.target.project_id, Area::Main)
            .unwrap();
        let mut q = session.queue().unwrap();
        q.version += 1;
        match fault {
            "generation" => {
                q.submissions[0]["execution"]["generation"] = json!(owner.generation + 1)
            }
            "scope" => q.submissions[0]["sharedScope"] = json!("different"),
            "duplicate" => q.submissions.push(q.submissions[0].clone()),
            _ => q.results.push(
                json!({"itemId":q.head,"executionId":owner.execution_id,"status":"cancelled"}),
            ),
        }
        session.save_queue(&q).unwrap();
        let out = lab
            .r
            .shared_stop(
                &lab.store,
                &lab.access(),
                q.version,
                owner.execution_id,
                lab.reg.stop_session(&lab.office),
            )
            .await;
        assert!(out.is_err());
        assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 0]);
        assert_eq!(lab.main_state().status, Status::Running);
        assert_eq!(session.queue().unwrap().version, q.version);
    }
}

#[tokio::test]
async fn rm4_live_timeout_and_explicit_stop_are_single_shot() {
    for stalled in [true, false] {
        let mut lab = Lab::new().await;
        lab.question().await;
        let owner = lab.owner();
        if stalled {
            lab.hold();
            lab.r.control_timeout(SHORT);
        }
        let raw = serde_json::to_vec(&lab.stop_frame(owner.execution_id)).unwrap();
        let result = lab
            .reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
            .await
            .unwrap()
            .unwrap();
        if stalled {
            assert_eq!(result["code"], "QUEUE_OUTCOME_UNKNOWN");
            assert_eq!(lab.main_state().failure, Some(Failure::Timeout));
            assert_eq!(lab.main_state().outcome, Some(TurnOutcome::Unknown));
        } else {
            assert_eq!(result["code"], "");
            lab.cancelled_once(owner).await;
        }
        let retry = lab
            .reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
            .await;
        assert!(!retry.is_ok_and(|v| v.is_some_and(|f| f["code"] == "")));
        assert_eq!(lab.r.control_counts(lab.target, None), [1, 2, 0]);
    }
}

mod boundaries;
