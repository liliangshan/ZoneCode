//! Drive the first session-lock handoff without a timer race. No production controller.
use super::*;
use crate::remote::registration::operations::LOGIN_WAIT;
use std::{
    cell::Cell,
    sync::Arc,
    task::{Context, Poll, Wake, Waker},
};

// The lock remains held when the actual timeout wakes the task. Do not poll the
// handler again until the fixture chooses whether to hand it the mutex first.
#[derive(Default)]
struct Alarm(tokio::sync::Notify);
impl Wake for Alarm {
    fn wake(self: Arc<Self>) {
        self.0.notify_one();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Entry,
    Waiting,
    Acquired,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    Request,
    Probe,
    Account,
    CapturedAccount,
    BothLocal,
    All,
}

#[derive(PartialEq, Eq)]
struct Evidence {
    version: u64,
    fingerprint: String,
    frames: [usize; 3],
}

fn evidence(l: &Lab, t: QueueTarget) -> Evidence {
    let session = l.store.session(t.project_id, t.chat_area).unwrap();
    assert!(!session.queue_pending().unwrap());
    let q = session.queue().unwrap();
    assert!(
        q.queue_id == t.queue_id
            && q.head.is_none()
            && q.results.is_empty()
            && q.pending_reports.is_empty()
    );
    let (state, cli) = l.r.registration_state(&l.store, t).unwrap();
    assert!(
        state.generation == t.generation
            && state.execution.is_none()
            && state.status == Status::Idle
            && cli.is_some()
    );
    let frames = l.r.control_counts(t, None);
    assert_eq!(frames, [0, 1, 0]);
    Evidence {
        version: q.version,
        fingerprint: q.fingerprint().unwrap(),
        frames,
    }
}

pub(super) async fn handle(l: &mut Lab, frame: &Value) -> Result<Option<Value>> {
    let raw = serde_json::to_vec(frame).unwrap();
    timeout(
        LIMIT,
        l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw),
    )
    .await
    .expect("unbounded handler")
}

pub(super) fn reply_code(frame: &Value, out: Result<Option<Value>>, expected: &str) -> Value {
    let response = out.unwrap().unwrap();
    assert!(
        response["type"] == "queue.reply"
            && response["requestId"] == frame["requestId"]
            && response["chatArea"] == frame["chatArea"]
    );
    assert_eq!(response["code"].as_str(), Some(expected));
    assert_eq!(response.get("queue").is_some(), expected.is_empty());
    response
}

fn pause_frame(l: &Lab, a: &Access) -> Value {
    let q = l
        .store
        .session(a.target.project_id, a.target.chat_area)
        .unwrap()
        .queue()
        .unwrap();
    l.frame_for(
        a.target.chat_area,
        "queue.request",
        json!({"op":"pause","queueVersion":q.version,"queueId":a.queue_id()}),
    )
}

/// Keep both the issued capability and its original, already-consumed request.
/// A fresh status or re-login here would hide loss of the peer's old evidence.
pub(super) struct Peer {
    access: Access,
    version: u64,
    begin: Value,
    until: Until,
    seen: Instant,
    before: Evidence,
}
impl Peer {
    pub(super) async fn prepare(l: &mut Lab) -> Self {
        let t = l.r.control_target((l.target.project_id, Area::Parallel));
        let status = l.reg.status(l.socket, &l.store, &l.r, t, true).unwrap();
        assert_eq!(
            l.reg
                .registered(l.socket, &serde_json::to_vec(&receipt(&status)).unwrap()),
            Ok(Area::Parallel)
        );
        let access = l.access_for(t);
        let pause = pause_frame(l, &access);
        reply_code(&pause, handle(l, &pause).await, "");
        let submit = l.frame_for(t.chat_area,"queue.request", json!({"op":"submit","queueId":access.queue_id(),"submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"fixture"}));
        let saved = reply_code(&submit, handle(l, &submit).await, "");
        let begin = l.frame_for(t.chat_area,"queue.request", json!({"op":"begin","queueId":access.queue_id(),"itemId":saved["queue"]["receipt"]["itemId"],"itemRevision":1}));
        let result = reply_code(&begin, handle(l, &begin).await, "");
        assert!(result["queue"]["itemRevision"] == 2);
        let (editing, seen) = l.reg.now().clients.viewer_evidence(&access, &begin);
        assert!(editing);
        let until = *access.lease.connection.upgrade().unwrap().lock().unwrap();
        assert_eq!(until, l.reg.proof_of(t.chat_area).2);
        let version = l.reg.now().held(t.chat_area).unwrap().version;
        Self {
            access,
            begin,
            until,
            seen: seen.unwrap(),
            version,
            before: evidence(l, t),
        }
    }

    pub(super) async fn preserved(&self, l: &mut Lab) {
        let t = self.access.target;
        assert!(l.reg.confirmed(l.socket, t, self.version));
        assert!(l.reg.proof_of(t.chat_area).2 == self.until && self.access.lease.live());
        assert_eq!(
            *self
                .access
                .lease
                .connection
                .upgrade()
                .unwrap()
                .lock()
                .unwrap(),
            self.until
        );
        assert_eq!(
            l.reg
                .now()
                .clients
                .viewer_evidence(&self.access, &self.begin),
            (true, Some(self.seen))
        );
        let snapshot = l.r.shared_read(&l.store, &self.access, None).unwrap();
        let row = &snapshot["snapshot"]["items"][0];
        assert!(row["state"] == "editing" && row["revision"] == 2 && row["editableHere"] == true);
        reply_code(&self.begin, handle(l, &self.begin).await, "STALE_TARGET");
        let read = l.frame_for(t.chat_area, "queue.request", json!({"op":"read"}));
        let reply = reply_code(&read, handle(l, &read).await, "");
        assert!(reply["queue"] == snapshot);
        assert!(self.before == evidence(l, t));
    }

    pub(super) fn cancel_frame(&self, l: &Lab) -> Value {
        l.frame_for(
            self.access.target.chat_area,
            "queue.request",
            json!({
                "op":"cancel", "queueId":self.access.queue_id(),
                "itemId":self.begin["queue"]["itemId"], "itemRevision":2
            }),
        )
    }

    async fn cancel(&self, l: &mut Lab) {
        let t = self.access.target;
        let cancel = self.cancel_frame(l);
        let reply = reply_code(&cancel, handle(l, &cancel).await, "");
        assert!(reply["queue"]["itemRevision"] == 3);
        let after = evidence(l, t);
        assert_eq!(after.version, self.before.version + 1);
        assert!(self.before.frames == after.frames);
    }
}

pub(super) struct Control {
    lab: Lab,
    access: Access,
    before: Evidence,
}
impl Control {
    pub(super) async fn new() -> Self {
        let lab = Lab::new().await;
        let access = lab.access();
        let before = evidence(&lab, lab.target);
        Self {
            lab,
            access,
            before,
        }
    }
    pub(super) async fn verify(&mut self) {
        let l = &mut self.lab;
        assert!(
            self.access.lease.live() && l.reg.confirmed(l.socket, l.target, self.before.version)
        );
        let read = l.frame("queue.request", json!({"op":"read"}));
        let reply = reply_code(&read, handle(l, &read).await, "");
        assert!(reply["queue"]["snapshot"]["queueId"] == self.access.queue_id());
        assert!(evidence(l, l.target) == self.before);
    }
}

// The selected clock is short; the other two extend far past the observation
// budget. On a tie we wait for all relevant clocks rather than inferring cause.
fn arm(l: &mut Lab, main: &mut Access, f: &mut Value, stage: Stage, end: End) -> Instant {
    let span = if stage == Stage::Entry {
        Duration::ZERO
    } else {
        Duration::from_millis(200)
    };
    arm_for(l, main, f, span, end)
}

pub(super) fn arm_for(
    l: &mut Lab,
    main: &mut Access,
    f: &mut Value,
    span: Duration,
    end: End,
) -> Instant {
    let at = Instant::now() + span;
    let wall = now() + span.as_millis() as u64;
    if matches!(end, End::Probe | End::BothLocal | End::All) {
        l.reg.hold_until(Area::Main, at.into());
        *main.lease.connection.upgrade().unwrap().lock().unwrap() = at.into();
    }
    if matches!(end, End::Account | End::CapturedAccount | End::All) {
        l.reg.expires = wall;
        if end != End::CapturedAccount {
            l.office
                .session
                .try_write()
                .unwrap()
                .user
                .as_mut()
                .unwrap()
                .expires_at = wall;
            main.lease.expires = wall;
        }
    }
    if matches!(end, End::Request | End::BothLocal | End::All) {
        f["deadline"] = json!(wall);
    }
    at
}

async fn boundary(
    l: &mut Lab,
    frame: &Value,
    stage: Stage,
    at: Instant,
    change: impl FnOnce(&mut Session),
) -> Result<Option<Value>> {
    let raw = serde_json::to_vec(frame).unwrap();
    let mut held = l.office.session.try_write().unwrap();
    let mut run = Box::pin(l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw));
    let reached = || LOGIN_WAIT.with(Cell::get);
    LOGIN_WAIT
        .scope(Cell::new(None), async {
            let alarm = Arc::new(Alarm::default());
            let wake = Waker::from(alarm.clone());
            let first = run.as_mut().poll(&mut Context::from_waker(&wake));
            if stage == Stage::Entry {
                assert!(reached().is_none());
                return match first {
                    Poll::Ready(out) => out,
                    _ => panic!("expired frame waited"),
                };
            }
            assert!(first.is_pending());
            let (until, locked) = reached().expect("did not enter initial wait");
            // The first poll must select the armed window, not one of the
            // other clocks (20 s, 90 s, or the long-lived account).
            assert!(!locked && until >= at - Duration::from_millis(1));
            assert!(until <= Instant::now() + Duration::from_millis(200));
            change(&mut held);
            // An early scheduler wake (e.g. cooperative budget) is not a timer.
            // Keep the mutex and re-register that wake until the deadline fires.
            timeout(LIMIT, async {
                loop {
                    alarm.0.notified().await;
                    if Instant::now() >= until {
                        break;
                    }
                    assert!(
                        run.as_mut()
                            .poll(&mut Context::from_waker(&wake))
                            .is_pending()
                    );
                }
            })
            .await
            .expect("no deadline wake");
            assert!(Instant::now() >= until);
            let out = if stage == Stage::Waiting {
                let result = timeout(LIMIT, &mut run).await.unwrap();
                drop(held);
                result
            } else {
                // The timer is ready too. Tokio checks the operation first. Its FIFO
                // handoff makes the lock unavailable to any later contender.
                drop(held);
                assert!(l.office.session.try_write().is_err());
                timeout(LIMIT, &mut run).await.unwrap()
            };
            assert_eq!(reached(), Some((until, stage == Stage::Acquired)));
            out
        })
        .await
}

async fn local(stage: Stage, end: End, control: &mut Control) {
    let mut l = Lab::new().await;
    let peer = Peer::prepare(&mut l).await;
    let mut main = l.access();
    let before = evidence(&l, l.target);
    let mut f = pause_frame(&l, &main);
    let at = arm(&mut l, &mut main, &mut f, stage, end);
    let until = *main.lease.connection.upgrade().unwrap().lock().unwrap();
    let result = boundary(&mut l, &f, stage, at, |_| {}).await;
    reply_code(&f, result, "STALE_TARGET");
    assert!(before == evidence(&l, l.target) && peer.before == evidence(&l, peer.access.target));
    control.verify().await;
    let valid = end == End::Request;
    eprintln!(
        "stage={stage:?} end={end:?} open={} main={} peer={} queue_delta=0 pipe_delta=0",
        l.reg.is_open(l.socket),
        main.lease.live(),
        peer.access.lease.live()
    );
    assert!(l.reg.is_open(l.socket));
    assert_eq!(main.lease.live(), valid);
    assert_eq!(l.reg.confirmed(l.socket, l.target, before.version), valid);
    assert_eq!(
        *main.lease.connection.upgrade().unwrap().lock().unwrap(),
        until
    );
    peer.preserved(&mut l).await;
    if valid {
        let fresh = pause_frame(&l, &main);
        reply_code(&fresh, handle(&mut l, &fresh).await, "");
        assert_eq!(l.version(), before.version + 1);
    } else {
        assert!(l.r.shared_read(&l.store, &main, None).is_err());
        let late = pause_frame(&l, &main);
        reply_code(&late, handle(&mut l, &late).await, "STALE_TARGET");
        assert!(before == evidence(&l, l.target));
        l.heartbeat();
        assert!(!main.lease.live() && l.access().lease.live());
    }
    peer.cancel(&mut l).await;
}

#[tokio::test]
async fn z50_expired_probe_does_not_rebind_rejected_frame() {
    for stage in [Stage::Entry, Stage::Waiting, Stage::Acquired] {
        let mut l = Lab::new().await;
        let mut main = l.access();
        let before = evidence(&l, l.target);
        let mut f = pause_frame(&l, &main);
        let at = arm(&mut l, &mut main, &mut f, stage, End::Probe);
        reply_code(
            &f,
            boundary(&mut l, &f, stage, at, |_| {}).await,
            "STALE_TARGET",
        );
        assert!(before == evidence(&l, l.target));
        l.heartbeat();
        assert!(!main.lease.live() && l.access().lease.live());
        let late = handle(&mut l, &f).await;
        eprintln!(
            "stage={stage:?} rebind_delta={}",
            l.version() - before.version
        );
        reply_code(&f, late, "STALE_TARGET");
        assert!(before == evidence(&l, l.target));
        let fresh = pause_frame(&l, &l.access());
        reply_code(&fresh, handle(&mut l, &fresh).await, "");
        assert_eq!(l.version(), before.version + 1);
    }
}

#[tokio::test]
async fn z50_request_only_preserves_both_areas() {
    let mut control = Control::new().await;
    for stage in [Stage::Entry, Stage::Waiting, Stage::Acquired] {
        local(stage, End::Request, &mut control).await;
    }
}

#[tokio::test]
async fn z50_probe_only_does_not_retire_its_peer() {
    let mut control = Control::new().await;
    for stage in [Stage::Entry, Stage::Waiting, Stage::Acquired] {
        local(stage, End::Probe, &mut control).await;
    }
    local(Stage::Acquired, End::BothLocal, &mut control).await;
}

async fn revoked(
    l: &mut Lab,
    main: &Access,
    peer: &Peer,
    before: &Evidence,
    originals: &[Value; 2],
    control: &mut Control,
) {
    assert!(before == &evidence(l, main.target) && peer.before == evidence(l, peer.access.target));
    control.verify().await;
    revoked_routes(l, main, peer, originals).await;
    assert!(before == &evidence(l, main.target) && peer.before == evidence(l, peer.access.target));
    // Two things are left to do: say goodbye for this opening, and free the message that the viewer was editing.
    assert!(l.reg.detach(l.socket).is_ok());
    l.reg.release_viewers(&l.store, &l.r, l.socket).unwrap();
    let queue = l
        .store
        .session(peer.access.target.project_id, Area::Parallel);
    let queue = queue.unwrap().queue().unwrap();
    assert_eq!(queue.version, peer.before.version + 1);
    assert_eq!(queue.items[0]["state"], "waiting");
    let again = l.reg.release_viewers(&l.store, &l.r, l.socket);
    assert!(again.is_err() && l.reg.detach(l.socket).is_err());
}

pub(super) async fn revoked_routes(
    l: &mut Lab,
    main: &Access,
    peer: &Peer,
    originals: &[Value; 2],
) {
    assert!(peer.before == evidence(l, peer.access.target));
    assert!(!l.reg.is_open(l.socket));
    {
        let now = l.reg.now();
        assert!(now.areas.is_empty());
        // Only the reservation is still known, and nothing that would allow an operation.
        assert_eq!(
            now.clients.viewer_evidence(&peer.access, &peer.begin),
            (true, None)
        );
    }
    for (a, frame) in [main, &peer.access].into_iter().zip(originals) {
        assert!(!a.lease.live() && a.lease.connection.upgrade().is_none());
        assert!(l.r.shared_read(&l.store, a, None).is_err());
        assert!(matches!(handle(l, frame).await, Err(Issue::Disabled)));
        assert!(
            l.reg
                .status(l.socket, &l.store, &l.r, a.target, true)
                .is_err()
        );
    }
    assert!(peer.before == evidence(l, peer.access.target));
}

async fn invalidation(
    stage: Stage,
    end: End,
    change: impl FnOnce(&mut Session),
    control: &mut Control,
) {
    let mut l = Lab::new().await;
    let peer = Peer::prepare(&mut l).await;
    let mut main = l.access();
    let before = evidence(&l, l.target);
    let originals = [pause_frame(&l, &main), peer.cancel_frame(&l)];
    let mut f = pause_frame(&l, &main);
    let at = arm(&mut l, &mut main, &mut f, stage, end);
    let result = boundary(&mut l, &f, stage, at, change).await;
    reply_code(&f, result, "STALE_TARGET");
    eprintln!(
        "stage={stage:?} end={end:?} open={} peer={}",
        l.reg.is_open(l.socket),
        peer.access.lease.live()
    );
    revoked(&mut l, &main, &peer, &before, &originals, control).await;
}

#[tokio::test]
async fn z50_account_expiry_before_wait() {
    let mut control = Control::new().await;
    invalidation(Stage::Entry, End::Account, |_| {}, &mut control).await;
}
#[tokio::test]
async fn z50_account_expiry_while_waiting() {
    let mut control = Control::new().await;
    invalidation(Stage::Waiting, End::Account, |_| {}, &mut control).await;
}
#[tokio::test]
async fn z50_account_expiry_at_handoff() {
    let mut control = Control::new().await;
    for end in [End::Account, End::CapturedAccount, End::All] {
        invalidation(Stage::Acquired, end, |_| {}, &mut control).await;
    }
}

#[tokio::test]
async fn z50_concurrent_authority_loss_wins_over_local_deadline() {
    let mut control = Control::new().await;
    for cause in [
        "grant",
        "device",
        "regrant",
        "token",
        "epoch",
        "live-expiry",
        "logout",
        "fenced-wait",
    ] {
        let stage = if cause == "fenced-wait" {
            Stage::Waiting
        } else {
            Stage::Acquired
        };
        let end = if cause == "device" {
            End::Probe
        } else {
            End::Request
        };
        eprintln!("cause={cause}");
        invalidation(
            stage,
            end,
            |s| match cause {
                "grant" => {
                    let id = *s.allowed.keys().next().unwrap();
                    s.set_grant(id, Grant::Unauthorized);
                }
                "device" => s.machine.as_mut().unwrap().identity_version += 1,
                "regrant" => {
                    let id = *s.allowed.keys().next().unwrap();
                    s.managed.get_mut(&id).unwrap().1 += 1;
                    s.align(id);
                }
                "token" => s.user.as_mut().unwrap().token = "changed".into(),
                "live-expiry" => s.user.as_mut().unwrap().expires_at = now(),
                "logout" => s.clear(),
                _ => s.fence(), // For "epoch" and "fenced-wait".
            },
            &mut control,
        )
        .await;
    }
}

#[tokio::test]
async fn z50_disconnect_and_explicit_revoke_reject_both_old_routes() {
    let mut control = Control::new().await;
    for disconnect in [true, false] {
        let mut l = Lab::new().await;
        let peer = Peer::prepare(&mut l).await;
        let main = l.access();
        let before = evidence(&l, l.target);
        let originals = [pause_frame(&l, &main), peer.cancel_frame(&l)];
        if disconnect {
            l.reg.disconnect(l.socket);
        } else {
            revoke(&l.office, &l.store, &l.listener, l.target.project_id).await;
            assert!(!main.lease.live() && !peer.access.lease.live());
            let frame = pause_frame(&l, &main);
            reply_code(&frame, handle(&mut l, &frame).await, "STALE_TARGET");
        }
        revoked(&mut l, &main, &peer, &before, &originals, &mut control).await;
    }
}

/// A single-area lease can also expire during I/O, after initial admission.
/// Hold a zero-length loopback preview at its response, never send any image.
#[tokio::test]
async fn z50_expired_area_at_final_recheck_keeps_peer() {
    let mut control = Control::new().await;
    let mut l = Lab::new().await;
    let peer = Peer::prepare(&mut l).await;
    let main = l.access();
    let before = evidence(&l, l.target);
    let f = l.frame("queue.preview", json!({"op":"preview"}));
    let raw = serde_json::to_vec(&f).unwrap();
    let (result, ()) = tokio::join!(
        l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw),
        async {
            let (socket, bytes) = accept(&l.listener, "POST ").await;
            assert_eq!(bytes, 0);
            *main.lease.connection.upgrade().unwrap().lock().unwrap() = Instant::now().into();
            reply(socket, Value::Null).await;
        }
    );
    assert!(matches!(result, Err(Issue::Stale)) && !main.lease.live());
    let late = pause_frame(&l, &main);
    reply_code(&late, handle(&mut l, &late).await, "STALE_TARGET");
    assert!(before == evidence(&l, l.target));
    control.verify().await;
    peer.preserved(&mut l).await;
    peer.cancel(&mut l).await;
}
