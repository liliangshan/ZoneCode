//! Local-only gates. Each HTTP request is consumed once; only counts survive a call.
use super::*;
use crate::{
    remote::Action,
    runtime::{
        QueueAction,
        shared::{Access, Origin, Photos},
    },
};
use std::{
    future::poll_fn,
    pin::Pin as Pinned,
    task::Poll,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::timeout,
};

mod approvals;
mod deadlines;
mod mounts;
mod receipts;
mod stop;

const LIMIT: Duration = Duration::from_secs(2);
/// Withdrawing a recorded grant names the record, not the directory.
const WITHDRAW: &str = "POST /workspace/api/v1/computers/a/host/revoke ";

/// Let `f` run until it waits for something.
async fn poll_once<F: Future>(mut f: Pinned<&mut F>) -> Poll<F::Output> {
    tokio::task::unconstrained(poll_fn(|cx| Poll::Ready(f.as_mut().poll(cx)))).await
}

struct Lab {
    reg: Registration,
    office: Office,
    listener: TcpListener,
    r: Runtimes,
    store: Store,
    target: QueueTarget,
    socket: Uuid,
    _root: tempfile::TempDir,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

async fn accept(listener: &TcpListener, method: &str) -> (TcpStream, usize) {
    timeout(LIMIT, async {
        let mut request = BufReader::new(listener.accept().await.unwrap().0);
        let mut line = String::new();
        request.read_line(&mut line).await.unwrap();
        assert!(line.starts_with(method));
        let mut length = 0;
        loop {
            line.clear();
            assert!(request.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                length = n.trim().parse::<usize>().unwrap();
            }
        }
        assert!(length <= 1024 * 1024);
        request.read_exact(&mut vec![0; length]).await.unwrap();
        (request.into_inner(), length)
    })
    .await
    .expect("expected one loopback request")
}

async fn reply(mut stream: TcpStream, body: Value) {
    let (status, body) = if body.is_null() {
        (204, String::new())
    } else {
        (200, body.to_string())
    };
    let header = format!(
        "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    timeout(
        LIMIT,
        stream.write_all(format!("{header}{body}").as_bytes()),
    )
    .await
    .unwrap()
    .unwrap();
}

fn catalog(store: &Store, project: Uuid) -> Value {
    json!({"items":listed(store, project, "binding-a", 7),"nextAfter":""})
}
async fn revoke(office: &Office, store: &Store, listener: &TcpListener, project: Uuid) {
    let revision = timeout(LIMIT, office.snapshot())
        .await
        .expect("session held by pending operation")
        .revision();
    let (result, ()) = timeout(LIMIT, async {
        tokio::join!(
            office.act(
                store,
                revision,
                Action::Revoke {
                    project_id: project
                }
            ),
            async {
                reply(accept(listener, "GET ").await.0, catalog(store, project)).await;
                reply(accept(listener, "GET ").await.0, presence()).await;
                let (pending, len) = accept(listener, WITHDRAW).await;
                assert!(len > 0);
                assert!(office.registration(store, project).await.is_err());
                reply(pending, json!({"state":"committed"})).await;
                reply(
                    accept(listener, "GET ").await.0,
                    json!({"items":[],"nextAfter":""}),
                )
                .await;
            }
        )
    })
    .await
    .expect("revoke must finish before gate release");
    assert_eq!(result.problem, None);
    assert_eq!(result.grants.get(&project), Some(&Grant::Unauthorized));
    assert_ne!(result.revision(), revision);
}

impl Lab {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("data")).unwrap();
        let folder = root.path().join("project");
        std::fs::create_dir(&folder).unwrap();
        let id = store.register(&folder).unwrap().project_id;
        offer_model(&store);
        let (r, target) = Runtimes::control_fixture(&store, id);
        // Both chats are there before anything is asked of them, however busy the computer is.
        r.control_target((id, Area::Parallel));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut office = Office::isolated_registration(listener.local_addr().unwrap().port());
        office.seed_grant(id);
        let reg = office.registration(&store, id).await.unwrap();
        let link = link(&reg, true, true);
        let socket = open(&reg, &link);
        let mut lab = Self {
            reg,
            office,
            listener,
            r,
            store,
            target,
            socket,
            _root: root,
        };
        lab.heartbeat();
        lab
    }
    fn heartbeat(&mut self) -> Value {
        let status = self
            .reg
            .status(self.socket, &self.store, &self.r, self.target, true)
            .unwrap();
        let ack = receipt(&status);
        self.reg
            .registered(self.socket, &serde_json::to_vec(&ack).unwrap())
            .unwrap();
        status
    }
    fn frame(&self, kind: &str, queue: Value) -> Value {
        self.frame_for(Area::Main, kind, queue)
    }
    fn frame_for(&self, area: Area, kind: &str, queue: Value) -> Value {
        let (proof, route, _) = self.reg.proof_of(area);
        let mut frame = envelope(kind, &proof, &route);
        frame["identityVersion"] = json!(4);
        frame["browserId"] = json!("viewer-0000000001");
        frame["requestId"] = json!(Uuid::new_v4());
        frame["relayId"] = json!("a".repeat(48));
        frame["deadline"] = json!(now() + 20000);
        frame["queue"] = queue;
        frame
    }
    fn access(&self) -> Access {
        self.access_for(self.target)
    }
    fn access_for(&self, target: QueueTarget) -> Access {
        let state = self.office.session.try_write().unwrap();
        Access {
            target,
            lease: self.reg.lease(self.socket, &state, target).unwrap(),
            viewer: "viewer-0000000001".into(),
            socket: self.socket,
            deadline: Instant::now() + Duration::from_secs(20),
            models: false,
        }
    }
    fn send(&self, photos: Photos) {
        self.r
            .shared_send(
                &self.store,
                &self.access(),
                Uuid::new_v4().to_string(),
                1,
                "test".into(),
                Origin::Mobile(photos),
            )
            .unwrap();
    }
    fn pause(&self) {
        self.r
            .change_queue(
                &self.store,
                self.target,
                QueueAction::Pause {
                    version: self.version(),
                },
            )
            .unwrap();
    }
    fn version(&self) -> u64 {
        self.store
            .session(self.target.project_id, Area::Main)
            .unwrap()
            .queue()
            .unwrap()
            .version
    }
    // A child can emit its question before the input worker records the
    // flush. Only the original claim may advance while the fixture waits.
    async fn written_question(&self) -> crate::runtime::Execution {
        self.written_control(WaitKind::Question).await
    }
    async fn written_control(&self, kind: WaitKind) -> crate::runtime::Execution {
        timeout(LIMIT, async {
            let owner = loop {
                let state = self
                    .r
                    .registration_state(&self.store, self.target)
                    .unwrap()
                    .0;
                if state.waiting_for == Some(kind) {
                    break state.execution.unwrap();
                }
                tokio::task::yield_now().await;
            };
            let session = self
                .store
                .session(self.target.project_id, self.target.chat_area)
                .unwrap();
            loop {
                let q = session.request_queue().unwrap();
                let row = &q.items[0];
                assert!(row["executionId"] == json!(owner.execution_id));
                assert_eq!(q.head.map(|id| json!(id)), Some(row["itemId"].clone()));
                let mut entries = q
                    .submissions
                    .iter()
                    .filter(|s| s["itemId"] == row["itemId"]);
                assert!(entries.next().unwrap()["execution"] == json!(owner));
                assert!(entries.next().is_none());
                if row["phase"] == "written" {
                    assert_eq!(row["state"], "running");
                    return owner;
                }
                assert_eq!(row["phase"], "claimed");
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("question not backed by the original written claim")
    }
    async fn question(&mut self) -> Value {
        self.send(Photos::default());
        let owner = self.written_question().await;
        let status = self.heartbeat();
        assert_eq!(status["runId"], json!(owner.execution_id));
        assert!(status["questions"][0]["id"].is_string());
        status
    }
    fn answer(&self, status: &Value) -> Value {
        let mut frame = self.frame("question.answer", Value::Null);
        for unused in ["queue", "relayId", "identityVersion"] {
            frame.as_object_mut().unwrap().remove(unused);
        }
        frame["questionId"] = status["questions"][0]["id"].clone();
        frame["selections"] = json!([{"selected":[0]}]);
        frame["notes"] = json!("");
        frame
    }
    fn preview(&mut self) -> (Vec<u8>, usize, Access) {
        self.pause();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[16, 32, 48], 1, 1, image::ExtendedColorType::Rgb8)
            .unwrap();
        let mut photos = Photos::default();
        let size = jpeg.len();
        photos.push(digest(&jpeg), jpeg).unwrap();
        self.send(photos);
        self.heartbeat();
        let access = self.access();
        let body = self.r.shared_read(&self.store, &access, None).unwrap();
        let row = &body["snapshot"]["items"][0];
        let frame = self.frame(
            "queue.preview",
            json!({"op":"preview","queueId":access.queue_id(),"itemId":row["itemId"],
            "itemRevision":row["revision"],"resourceId":row["images"][0]["resourceId"]}),
        );
        (serde_json::to_vec(&frame).unwrap(), size, access)
    }
    async fn no_more(&self) {
        assert!(
            timeout(Duration::from_millis(50), self.listener.accept())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn z31_slow_preview_revoked_before_204_is_never_replayed() {
    let mut lab = Lab::new().await;
    let (raw, size, access) = lab.preview();
    let version = lab.version();
    let (result, ()) = tokio::join!(
        lab.reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw),
        async {
            let (stream, len) = accept(&lab.listener, "POST ").await;
            assert_eq!(len, size);
            revoke(
                &lab.office,
                &lab.store,
                &lab.listener,
                lab.target.project_id,
            )
            .await;
            assert!(!access.lease.live());
            reply(stream, Value::Null).await;
        }
    );
    assert!(result.is_err());
    assert!(!lab.reg.confirmed(lab.socket, lab.target, version));
    assert!(
        lab.reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
            .await
            .is_err()
    );
    assert_eq!(lab.r.control_counts(lab.target, None)[0], 0);
    assert_eq!(lab.version(), version);
    lab.no_more().await;
}

#[tokio::test]
async fn z31_preview_after_item_revision_changes_cannot_confirm() {
    preview_revision_change(false).await;
}

#[tokio::test]
async fn z31_preview_rechecks_revision_after_session_lock_wait() {
    preview_revision_change(true).await;
}

async fn preview_revision_change(during_lock: bool) {
    let mut lab = Lab::new().await;
    let (raw, _, access) = lab.preview();
    let body = lab.r.shared_read(&lab.store, &access, None).unwrap();
    let row = &body["snapshot"]["items"][0];
    let before = lab.version();
    let edit = || {
        lab.r
            .change_queue(
                &lab.store,
                lab.target,
                QueueAction::Begin {
                    item_id: serde_json::from_value(row["itemId"].clone()).unwrap(),
                    revision: row["revision"].as_u64().unwrap(),
                    editor_id: Uuid::new_v4(),
                },
            )
            .unwrap();
    };
    let (out, ()) = tokio::join!(
        lab.reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw),
        async {
            let (stream, len) = accept(&lab.listener, "POST ").await;
            assert!(len > 0);
            if !during_lock {
                edit();
                reply(stream, Value::Null).await;
                return;
            }
            // Both branches are polled on this task. A FIFO handoff (try_lock fails
            // immediately after unlock) proves the 204 handler reached its last await.
            let mut held = lab.office.session.try_write().unwrap();
            reply(stream, Value::Null).await;
            timeout(LIMIT, async {
                loop {
                    tokio::task::yield_now().await;
                    drop(held);
                    let Ok(guard) = lab.office.session.try_write() else {
                        break;
                    };
                    held = guard;
                }
            })
            .await
            .expect("preview never waited for session");
            edit();
        }
    );
    assert!(out.is_err());
    assert_eq!(lab.version(), before + 1);
    assert!(access.lease.live());
    lab.no_more().await;
}

/// A later status is answered, but not the one of the click. That shows that the phone is there and nothing about whether
/// the click was in time.
#[tokio::test]
async fn z31_another_answer_does_not_stand_in_for_the_click() {
    let mut lab = Lab::new().await;
    lab.pause();
    lab.send(Photos::default());
    let version = lab.version();
    let (_, intent) = lab
        .reg
        .click(lab.socket, &lab.store, &lab.r, lab.target, version)
        .unwrap();
    lab.heartbeat();
    assert!(lab.reg.confirmed(lab.socket, lab.target, version));
    let out = lab
        .reg
        .continue_desktop(intent, &lab.office, &lab.store, &lab.r)
        .await;
    assert_eq!(out, Err(Issue::Stale));
    assert_eq!(lab.version(), version);
    assert_eq!(lab.r.control_counts(lab.target, None)[0], 0);
    // The confirmation is still there for everything else.
    assert!(lab.reg.confirmed(lab.socket, lab.target, version));
}

#[tokio::test]
async fn z31_continue_already_stale_revision_never_starts() {
    let lab = Lab::new().await;
    lab.pause();
    lab.send(Photos::default());
    let version = lab.version();
    let (status, intent) = lab
        .reg
        .click(lab.socket, &lab.store, &lab.r, lab.target, version)
        .unwrap();
    lab.reg
        .registered(lab.socket, &serde_json::to_vec(&receipt(&status)).unwrap())
        .unwrap();
    lab.send(Photos::default());
    let out = lab
        .reg
        .continue_desktop(intent, &lab.office, &lab.store, &lab.r)
        .await;
    assert_eq!(out, Err(Issue::Stale));
    lab.no_more().await;
    assert_eq!(lab.version(), version + 1);
    assert_eq!(lab.r.control_counts(lab.target, None)[0], 0);
}

#[tokio::test]
async fn z31_office_write_is_serial_without_holding_session_or_regranting_on_expiry() {
    let lab = Lab::new().await;
    let id = lab.target.project_id;
    let revision = lab.office.snapshot().await.revision();
    let access = lab.access();
    let (out, ()) = tokio::join!(
        lab.office
            .act(&lab.store, revision, Action::Revoke { project_id: id }),
        async {
            reply(
                accept(&lab.listener, "GET ").await.0,
                catalog(&lab.store, id),
            )
            .await;
            reply(accept(&lab.listener, "GET ").await.0, presence()).await;
            let pending = accept(&lab.listener, WITHDRAW).await.0;
            let snap = timeout(LIMIT, lab.office.snapshot())
                .await
                .expect("write held session");
            assert!(!access.lease.live());
            assert_eq!(snap.grants.get(&id), Some(&Grant::Unknown));
            assert!(lab.office.registration(&lab.store, id).await.is_err());
            assert_eq!(
                lab.office
                    .act(
                        &lab.store,
                        snap.revision(),
                        Action::Revoke { project_id: id }
                    )
                    .await
                    .problem,
                Some(Issue::Stale)
            );
            lab.office
                .session
                .write()
                .await
                .user
                .as_mut()
                .unwrap()
                .expires_at = now();
            reply(pending, json!({"state":"committed"})).await;
        }
    );
    assert_eq!(out.problem, Some(Issue::Expired));
    assert!(out.grants.is_empty() && out.email.is_none());
    lab.no_more().await;
}

/// A list that cannot be read says nothing about a grant. The controller itself closes a directory whose grant it took
/// away, so a hiccup of the list does not cut off work that goes on.
#[tokio::test]
async fn z31_office_failed_refresh_leaves_open_directories_alone() {
    let lab = Lab::new().await;
    let access = lab.access();
    let id = lab.target.project_id;
    let revision = lab.office.snapshot().await.revision();
    let (out, ()) = tokio::join!(
        lab.office.act(&lab.store, revision, Action::Refresh {}),
        async {
            reply(accept(&lab.listener, "GET ").await.0, json!({})).await;
        }
    );
    assert_eq!(out.problem, Some(Issue::Invalid));
    assert!(!out.checked && access.lease.live());
    assert_eq!(out.grants.get(&id), Some(&Grant::Authorized));
    let status = lab
        .reg
        .status(lab.socket, &lab.store, &lab.r, lab.target, true);
    assert!(status.is_ok());
    lab.no_more().await;
}

/// D02 and D04, desktop side. Withdrawing one directory ends it before the request is sent, and nothing else.
#[tokio::test]
async fn withdrawing_one_directory_leaves_the_other_one_open() {
    let lab = Lab::new().await;
    let id = lab.target.project_id;
    let folder = lab._root.path().join("second");
    std::fs::create_dir(&folder).unwrap();
    let second = lab.store.register(&folder).unwrap().project_id;
    {
        let mut state = lab.office.session.write().await;
        state.managed.insert(second, ("binding-a".into(), 7));
        state.set_grant(second, Grant::Authorized);
    }
    let other = lab.office.registration(&lab.store, second).await.unwrap();
    let access = lab.access();
    let both = || {
        let mut rows = catalog(&lab.store, id);
        let more = catalog(&lab.store, second);
        let items = rows["items"].as_array_mut().unwrap();
        items.extend(more["items"].as_array().unwrap().clone());
        rows
    };
    let revision = lab.office.snapshot().await.revision();
    let (out, ()) = tokio::join!(
        lab.office
            .act(&lab.store, revision, Action::Revoke { project_id: id }),
        async {
            reply(accept(&lab.listener, "GET ").await.0, both()).await;
            reply(accept(&lab.listener, "GET ").await.0, presence()).await;
            let pending = accept(&lab.listener, WITHDRAW).await.0;
            assert!(!access.lease.live() && other.can_publish(lab.socket).is_ok());
            reply(pending, json!({"state":"committed"})).await;
            let rest = catalog(&lab.store, second);
            reply(accept(&lab.listener, "GET ").await.0, rest).await;
        }
    );
    assert_eq!(out.problem, None);
    let grants = [id, second].map(|p| out.grants[&p]);
    assert_eq!(grants, [Grant::Unauthorized, Grant::Authorized]);
    assert!(lab.reg.can_publish(lab.socket).is_err());
    assert!(other.can_publish(lab.socket).is_ok());
    let state = lab.office.session.write().await;
    assert!(other.original(&lab.store, &state).is_ok());
}

#[tokio::test]
async fn z31_superseded_refresh_never_opens_an_unbounded_read_lane() {
    let lab = Lab::new().await;
    let id = lab.target.project_id;
    let revision = lab.office.snapshot().await.revision();
    let (late, ()) = tokio::join!(
        lab.office.act(&lab.store, revision, Action::Refresh {}),
        async {
            let slow = accept(&lab.listener, "GET ").await.0;
            revoke(&lab.office, &lab.store, &lab.listener, id).await;
            let current = lab.office.snapshot().await.revision();
            let concurrent = timeout(
                LIMIT,
                lab.office.act(&lab.store, current, Action::Refresh {}),
            )
            .await
            .expect("read lane repeated");
            assert_eq!(concurrent.problem, Some(Issue::Stale));
            reply(slow, catalog(&lab.store, id)).await;
        }
    );
    assert_eq!(late.problem, Some(Issue::Stale));
    lab.no_more().await;
}

#[tokio::test]
async fn z31_late_refresh_cannot_restore_an_explicit_revoke() {
    for more in [false, true] {
        let lab = Lab::new().await;
        let revision = lab.office.snapshot().await.revision();
        let id = lab.target.project_id;
        let (late, ()) = tokio::join!(
            lab.office.act(&lab.store, revision, Action::Refresh {}),
            async {
                let pending = accept(&lab.listener, "GET ").await.0;
                revoke(&lab.office, &lab.store, &lab.listener, id).await;
                reply(
                    pending,
                    if more {
                        json!({"items":[],"nextAfter":"second"})
                    } else {
                        catalog(&lab.store, id)
                    },
                )
                .await;
            }
        );
        assert_eq!(late.problem, Some(Issue::Stale));
        assert_eq!(late.grants.get(&id), Some(&Grant::Unauthorized));
        assert!(lab.office.registration(&lab.store, id).await.is_err());
        lab.no_more().await;
    }
}

/// The answer to a click arrives, and the grant is withdrawn before the queue is continued.
#[tokio::test]
async fn z31_continue_rechecks_authority_before_unpausing() {
    for revoked in [false, true] {
        let lab = Lab::new().await;
        let id = lab.target.project_id;
        lab.pause();
        lab.send(Photos::default());
        let version = lab.version();
        let (status, intent) = lab
            .reg
            .click(lab.socket, &lab.store, &lab.r, lab.target, version)
            .unwrap();
        lab.reg
            .registered(lab.socket, &serde_json::to_vec(&receipt(&status)).unwrap())
            .unwrap();
        // The click waits for the login, which somebody else is using.
        let held = lab.office.session.write().await;
        let mut go_on = Box::pin(
            lab.reg
                .continue_desktop(intent, &lab.office, &lab.store, &lab.r),
        );
        assert!(poll_once(go_on.as_mut()).await.is_pending());
        let mut held = held;
        if revoked {
            held.set_grant(id, Grant::Unauthorized);
        }
        drop(held);
        let result = go_on.await;
        assert_eq!(result.is_err(), revoked);
        assert!(!lab.reg.confirmed(lab.socket, lab.target, version));
        if revoked {
            assert_eq!(lab.version(), version);
            assert_eq!(lab.r.control_counts(lab.target, None)[0], 0);
        } else {
            timeout(LIMIT, async {
                while lab.r.control_counts(lab.target, None)[0] == 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert_eq!(lab.r.control_counts(lab.target, None)[0], 1);
        }
        lab.no_more().await;
    }
}

#[tokio::test]
async fn z31_preview_late_epoch_expiry_and_duplicates() {
    for case in 0..4 {
        let lab = Lab::new().await;
        let frame = lab.frame("queue.preview", json!({"op":"preview"}));
        let raw = serde_json::to_vec(&frame).unwrap();
        let (result, ()) = tokio::join!(
            lab.reg
                .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw),
            async {
                let (stream, len) = accept(&lab.listener, "POST ").await;
                assert_eq!(len, 0);
                let mut state = timeout(LIMIT, lab.office.session.write()).await.unwrap();
                match case {
                    1 => state.fence(),
                    2 => state.user.as_mut().unwrap().expires_at = now(),
                    // The window shows something else now. That takes nothing away from this directory.
                    3 => state.revise(),
                    _ => (),
                }
                drop(state);
                reply(stream, Value::Null).await;
            }
        );
        let ended = matches!(case, 1 | 2);
        assert_eq!(result.is_err(), ended, "{case}");
        if !ended {
            assert!(
                lab.reg
                    .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
                    .await
                    .unwrap()
                    .is_none()
            );
        } else {
            assert!(!lab.reg.is_open(lab.socket));
        }
        lab.no_more().await;
    }
}

/// D20: poll both decisions against the same pending question in both orders.
/// The writer owns the area mutex; never block a second caller behind a test gate.
#[tokio::test]
async fn exactly_one_of_desktop_and_phone_can_answer() {
    for desktop_first in [true, false] {
        let mut l = Lab::new().await;
        let status = l.question().await;
        let owner =
            l.r.registration_state(&l.store, l.target)
                .unwrap()
                .0
                .execution
                .unwrap();
        let raw = serde_json::to_vec(&l.answer(&status)).unwrap();
        let before = l.r.control_counts(l.target, None);
        let phone = l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw);
        let decision = crate::runtime::ControlDecision::Respond {
            replies: vec![crate::runtime::QuestionReply {
                index: 0,
                choices: vec![0],
                custom: String::new(),
            }],
        };
        let desktop = l.r.answer_confirmed(owner, "q", decision);
        let (local, remote) = timeout(LIMIT, async {
            if desktop_first {
                tokio::join!(biased; desktop, phone)
            } else {
                let (remote, local) = tokio::join!(biased; phone, desktop);
                (local, remote)
            }
        })
        .await
        .unwrap();
        let remote = remote.unwrap().unwrap();
        assert_eq!(local.is_some(), desktop_first);
        assert_eq!(
            remote["code"],
            if desktop_first {
                "QUESTION_EXPIRED"
            } else {
                ""
            }
        );
        assert_eq!(l.r.control_counts(l.target, None)[2], before[2] + 1);
    }
}

#[tokio::test]
async fn z31_answer_revoked_before_pipe_write_keeps_local_question() {
    let mut lab = Lab::new().await;
    let status = lab.question().await;
    let raw = serde_json::to_vec(&lab.answer(&status)).unwrap();
    let (open, gate) = std::sync::mpsc::channel();
    let before = lab.r.control_counts(lab.target, Some(gate));
    let (answer, ()) = tokio::join!(biased;
        lab.reg.handle(lab.socket,&lab.office,&lab.store,&lab.r,&raw),async {
            revoke(&lab.office,&lab.store,&lab.listener,lab.target.project_id).await;
            open.send(()).unwrap();
    });
    assert!(answer.is_err() || answer.unwrap().unwrap()["code"] != "");
    assert_eq!(lab.r.control_counts(lab.target, None), before);
    let owner = lab
        .r
        .registration_state(&lab.store, lab.target)
        .unwrap()
        .0
        .execution
        .unwrap();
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
    assert_eq!(lab.r.control_counts(lab.target, None)[2], before[2] + 1);
}

#[tokio::test]
async fn z31_stop_late_terminal_is_not_an_authorized_reply() {
    for revoked in [false, true] {
        let mut lab = Lab::new().await;
        let status = lab.question().await;
        if revoked {
            lab.hold();
        }
        let frame = lab.frame(
            "queue.request",
            json!({"op":"stop","runId":status["runId"],
            "queueVersion":lab.version(),"queueId":lab.access().queue_id()}),
        );
        let raw = serde_json::to_vec(&frame).unwrap();
        let before = lab.r.control_counts(lab.target, None);
        let (stop, ()) = tokio::join!(biased;
            lab.reg.handle(lab.socket,&lab.office,&lab.store,&lab.r,&raw),async {
                if revoked {
                    stop::written(&lab.r, lab.target).await;
                    let mut state=lab.office.session.try_write().expect("stop held session");
                    state.fence();
                    drop(state);
                    stop::release(lab._root.path());
                }
        });
        assert_eq!(
            stop.is_ok_and(|s| s.is_some_and(|f| f["code"] == "")),
            !revoked
        );
        let retry = lab
            .reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
            .await;
        assert!(!retry.is_ok_and(|s| s.is_some_and(|f| f["code"] == "")));
        let after = lab.r.control_counts(lab.target, None);
        assert_eq!(after, [1, before[1] + 1, 0]);
    }
}

#[tokio::test]
async fn z31_native_stop_consumed_signal_never_confirms_after_revocation() {
    let mut lab = Lab::new().await;
    let _ = lab.question().await;
    let access = lab.access();
    let run = lab.r.shared_owner(&lab.store, &access).unwrap();
    let version = lab.version();
    lab.hold();
    let (out, ()) = tokio::join!(biased;
        lab.r.shared_stop(&lab.store,&access,version,run.execution_id,lab.reg.stop_session(&lab.office)),async {
            stop::written(&lab.r, lab.target).await;
            lab.office.session.write().await.fence();
            stop::release(lab._root.path());
    });
    assert!(out.is_err());
    assert!(
        lab.r
            .shared_stop(
                &lab.store,
                &access,
                version,
                run.execution_id,
                lab.reg.stop_session(&lab.office)
            )
            .await
            .is_err()
    );
    assert_eq!(lab.r.control_counts(lab.target, None), [1, 2, 0]);
}

#[tokio::test]
async fn z31_native_late_answer_checkpoint_not_returned_to_revoked_viewer() {
    let mut lab = Lab::new().await;
    let _ = lab.question().await;
    let access = lab.access();
    let run = lab.r.shared_owner(&lab.store, &access).unwrap();
    let replies = vec![crate::runtime::QuestionReply {
        index: 0,
        choices: vec![0],
        custom: String::new(),
    }];
    let (out, ()) = tokio::join!(biased;
        lab.r.shared_answer(&lab.store,&access,run,"q",replies),async {
            let end=Instant::now()+LIMIT;
            while lab.r.control_counts(lab.target,None)[2]!=1 {
                assert!(Instant::now()<end);
                std::thread::yield_now();
            }
            lab.office.session.try_write().unwrap().fence();
    });
    assert!(out.is_err());
    assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 1]);
}

/// Test the shipping handshake rather than the answer-writer fixture's special grant.
#[tokio::test]
async fn unnegotiated_answers_never_reach_the_child() {
    for waits in [false, true] {
        let mut lab = Lab::new().await;
        let mut hello: Value = serde_json::from_slice(&greeting(true, true)).unwrap();
        hello["desktopWaitV1"] = json!(waits);
        hello["remoteQuestionsV1"] = json!(!waits);
        let hello = Negotiated::from_hello(&serde_json::to_vec(&hello).unwrap()).unwrap();
        let link = Arc::new(Link::new(lab.reg.pin.identity.clone(), hello));
        lab.socket = open(&lab.reg, &link);
        lab.heartbeat();
        lab.send(Photos::default());
        let owner = lab.written_question().await;
        let status = lab.heartbeat();
        assert_eq!(status["runId"], json!(owner.execution_id));
        assert_eq!(status["waitingApproval"], false);
        assert_eq!(
            status.get("waitReason").and_then(Value::as_str),
            waits.then_some("desktopQuestion")
        );
        assert!(status.get("questions").is_none());
        let old = lab.answer(&json!({"questions":[{"id":"a".repeat(64)}]}));
        let raw = serde_json::to_vec(&old).unwrap();
        let response = lab
            .reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(response["code"], "QUESTION_EXPIRED");
        assert_eq!(lab.r.control_counts(lab.target, None), [1, 1, 0]);
        assert_eq!(
            lab.r.stop_execution(owner).await,
            Some(TurnOutcome::Cancelled)
        );
    }
}

#[tokio::test]
async fn reset_waits_for_the_original_result_without_moving_the_slot() {
    let l = Lab::new().await;
    let t = l.target;
    let mut startup = l.store.recover_open().unwrap();
    let from = l.reg.provenance(t.chat_area);
    let slot = l.store.office_slot(t.project_id, t.chat_area).unwrap();
    let scope = l.reg.scope(t);
    assert_eq!(l.store.fixture_from(t, &scope, Some(&from), 1), 1);
    let session = l.store.session(t.project_id, t.chat_area).unwrap();
    let q = session.request_queue().unwrap();
    assert!(matches!(
        l.r.reset_context(&l.store, &mut startup, t, q.version),
        Err(crate::storage::Error::ProjectBusy)
    ));
    assert_eq!(
        l.store.office_slot(t.project_id, t.chat_area).unwrap(),
        slot
    );
    assert_eq!(
        session.request_queue().unwrap().pending_reports,
        q.pending_reports
    );
}

/// D20: an expired decision never rides a live registration. The controller
/// can keep displaying the question after the native lease has ended.
#[tokio::test]
async fn question_deadline_and_status_clock_are_independent() {
    let mut l = Lab::new().await;
    l.question().await;
    tokio::time::pause();
    let status = l.heartbeat();
    let lease = l.access().lease;
    let mut elapsed = 0;
    for age in [89, 90, 299, 300] {
        tokio::time::advance(Duration::from_secs(age - elapsed)).await;
        elapsed = age;
        assert_eq!(lease.live(), age < 90);
        let mut f = l.answer(&status);
        if age == 89 {
            f["deadline"] = json!(now());
        }
        let raw = serde_json::to_vec(&f).unwrap();
        let result = l
            .reg
            .handle(l.socket, &l.office, &l.store, &l.r, &raw)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["code"], "QUESTION_EXPIRED");
        assert_eq!(l.r.control_counts(l.target, None)[2], 0);
    }
}

#[tokio::test]
async fn z31_answer_success_duplicate_and_wrong_route() {
    let mut lab = Lab::new().await;
    let status = lab.question().await;
    let frame = lab.answer(&status);
    let mut bad = frame.clone();
    bad["chatArea"] = json!("parallel");
    assert!(
        lab.reg
            .handle(
                lab.socket,
                &lab.office,
                &lab.store,
                &lab.r,
                &serde_json::to_vec(&bad).unwrap()
            )
            .await
            .is_err()
    );
    let raw = serde_json::to_vec(&frame).unwrap();
    for first in [true, false] {
        let result = lab
            .reg
            .handle(lab.socket, &lab.office, &lab.store, &lab.r, &raw)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["code"] == "", first);
    }
    assert_eq!(lab.r.control_counts(lab.target, None)[2], 1);
}
