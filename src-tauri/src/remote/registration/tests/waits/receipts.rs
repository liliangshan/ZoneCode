//! Compare desktop status with actual controller frames. The local HTTP peer only counts GETs.
use super::*;
use crate::storage::{
    Error, Queue,
    tests::{Fault, failing},
};

mod logical;
mod results;
mod settled;

const UNKNOWN: &str = "QUEUE_OUTCOME_UNKNOWN";
const CONFLICT: &str = "SUBMISSION_CONFLICT";
const ID: &str = "original-000000001";
const NEW: &str = "different-00000002";

fn jpeg(shade: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[shade; 12], 2, 2, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

fn photos() -> Photos {
    let mut photos = Photos::default();
    for bytes in [jpeg(12), jpeg(213)] {
        photos.push(digest(&bytes), bytes).unwrap();
    }
    photos
}

fn upload(id: &str) -> Value {
    let images = [12, 213].map(|n| json!({"ref": format!("2000-01-01/{}", digest(&jpeg(n)))}));
    json!({"op":"submit","submissionId":id,"draftRevision":1,"prompt":"fixture","images":images})
}

fn lookup(id: &str) -> Value {
    json!({"op":"lookup","submissionId":id})
}

fn native_id(a: &Access, id: &str) -> Uuid {
    let hash = digest(format!("{}:{id}", a.queue_id()).as_bytes());
    Uuid::parse_str(&hash[..32]).unwrap()
}

fn session(l: &Lab) -> crate::storage::Session<'_> {
    l.store.session(l.target.project_id, Area::Main).unwrap()
}

fn replace(l: &Lab, q: &Queue) {
    replace_at(l._root.path(), l.target, q);
}

fn replace_at(root: &std::path::Path, target: QueueTarget, q: &Queue) {
    let path = root
        .join("data/sessions")
        .join(target.project_id.to_string())
        .join("main/queue.json");
    std::fs::write(path, serde_json::to_vec(q).unwrap()).unwrap();
}

fn seed(r: &Runtimes, store: &Store, a: &Access) -> Value {
    r.shared_send(
        store,
        a,
        ID.into(),
        1,
        "fixture".into(),
        Origin::Mobile(photos()),
    )
    .unwrap()
}

async fn waiting() -> (Lab, Value) {
    let l = Lab::new().await;
    l.pause();
    let saved = seed(&l.r, &l.store, &l.access());
    assert_eq!(
        session(&l).queue().unwrap().submissions[0]["submissionId"],
        json!(native_id(&l.access(), ID))
    );
    (l, saved)
}

fn written(q: &mut Queue, t: QueueTarget) -> Uuid {
    let run = Uuid::new_v4();
    q.head = Some(serde_json::from_value(q.items[0]["itemId"].clone()).unwrap());
    q.items[0]["executionId"] = json!(run);
    q.items[0]["state"] = json!("running");
    q.items[0]["claimedRevision"] = json!(1);
    q.items[0]["phase"] = json!("written");
    q.submissions[0]["execution"] = json!(crate::runtime::Execution {
        project_id: t.project_id,
        chat_area: t.chat_area,
        generation: t.generation,
        execution_id: run
    });
    run
}

// A GET is the gate: no timer or scheduling assumption can move the change before preflight.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate {
    Reject,
    Serve,
    Revoke,
    Switch,
    Duplicate,
    Pending,
    Settled { foreign: bool },
    EditDuringTransfer(EditChange),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditChange {
    OtherEditor,
    Private,
    Index,
    Revision,
}

impl EditChange {
    fn apply(self, q: &mut Queue) {
        match self {
            Self::OtherEditor => q.items[0]["editorId"] = json!(Uuid::new_v4()),
            Self::Private => {
                q.items[0].as_object_mut().unwrap().remove("sharedScope");
            }
            Self::Index => q.submissions[0]["sharedScope"] = json!(NEW),
            Self::Revision => {
                q.items[0]["revision"] = json!(3);
                q.items[0]["state"] = json!("waiting");
                q.items[0].as_object_mut().unwrap().remove("editorId");
                q.version += 1;
            }
        }
    }
}

async fn request(l: &mut Lab, op: Value, gate: Gate) -> (Value, usize) {
    request_as(l, op, gate, None).await
}

async fn request_as(
    l: &mut Lab,
    mut op: Value,
    gate: Gate,
    viewer: Option<&str>,
) -> (Value, usize) {
    let a = l.access();
    if op["op"] != "read" {
        op["queueId"] = json!(a.queue_id());
    }
    let mut frame = l.frame("queue.request", op);
    if let Some(viewer) = viewer {
        frame["browserId"] = json!(viewer);
    }
    let bytes = serde_json::to_vec(&frame).unwrap();
    let mut gets = 0;
    let mut concurrent = None;
    let out = timeout(LIMIT, async {
        let handle = l.reg.handle(l.socket, &l.office, &l.store, &l.r, &bytes);
        tokio::pin!(handle);
        loop {
            tokio::select! {
                result = &mut handle => break result.unwrap().unwrap(),
                (mut stream, len) = accept(&l.listener, "GET ") => {
                    assert_eq!(len, 0);
                    gets += 1;
                    assert!(gets <= 2);
                    if gate == Gate::Reject {
                        reply(stream, Value::Null).await;
                        continue;
                    }
                    if gets == 2 {
                        match gate {
                            Gate::Revoke => {
                                l.office.session.try_write().unwrap().set_grant(a.target.project_id, Grant::Unauthorized);
                            }
                            Gate::Switch => {
                                let mut startup = l.store.recover_open().unwrap();
                                l.r.change_conversation(&l.store, &mut startup, a.target, None).unwrap();
                                assert!(!l.r.matches_history_view(a.target));
                            }
                            Gate::EditDuringTransfer(change) => {
                                let s = l.store.session(l.target.project_id, Area::Main).unwrap();
                                let mut q = s.request_queue().unwrap();
                                change.apply(&mut q);
                                replace_at(l._root.path(), l.target, &q);
                                concurrent = Some((q.fingerprint().unwrap(), l.store.report_changes()));
                            }
                            Gate::Settled { foreign } => {
                                let fingerprint = settled::during_download(&l.r, &l.store, &a, l._root.path(), foreign).await;
                                concurrent = Some((fingerprint, l.store.report_changes()));
                            }
                            Gate::Duplicate | Gate::Pending => {
                                seed(&l.r, &l.store, &a);
                                if gate == Gate::Pending {
                                    let s = l.store.session(a.target.project_id, Area::Main).unwrap();
                                    let mut q = s.queue().unwrap();
                                    q.version += 1;
                                    assert_eq!(failing("main/queue.json", Fault::QueueSyncTwice, || s.save_barrier(&q)), Error::DurabilityUncertain);
                                }
                            }
                            _ => ()
                        }
                    }
                    let body = jpeg([12, 213][gets - 1]);
                    let header = format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", body.len());
                    stream.write_all(header.as_bytes()).await.unwrap();
                    stream.write_all(&body).await.unwrap();
                }
            }
        }
    }).await.expect("bounded local transfer");
    assert!(out["type"] == "queue.reply" && out["requestId"] == frame["requestId"]);
    assert_eq!(out.get("queue").is_some(), out["code"] == "");
    if matches!(gate, Gate::Settled { .. } | Gate::EditDuringTransfer(_)) {
        let (before, wake) = concurrent.expect("missed download handoff");
        assert!(session(l).request_queue().unwrap().fingerprint().unwrap() == before);
        assert!(!wake.has_changed().unwrap());
    }
    (out, gets)
}

fn evidence(l: &Lab) -> (String, usize, [usize; 3], usize, usize) {
    let s = session(l);
    let q = s.queue().unwrap();
    (
        q.fingerprint().unwrap(),
        q.submissions.len(),
        l.r.control_counts(l.target, None),
        q.pending_reports.len(),
        s.report_snapshot().unwrap().pending_reports.len(),
    )
}

async fn check(l: &mut Lab, id: &str, native: &str, expected: &str, receipt: Option<&Value>) {
    let before = evidence(l);
    let wake = l.store.report_changes();
    let status =
        l.r.submission_status(&l.store, l.target, native_id(&l.access(), id));
    match native {
        "error" => assert!(status.is_err()),
        "absent" => assert!(status.unwrap().is_none()),
        _ => assert_eq!(json!(status.unwrap().unwrap())["disposition"], native),
    }
    let (read, reads) = request(l, lookup(id), Gate::Reject).await;
    let (photo, gets) = request(l, upload(id), Gate::Reject).await;
    assert!(before == evidence(l) && !wake.has_changed().unwrap());
    assert_eq!(
        (read["code"].as_str(), photo["code"].as_str(), reads + gets),
        (Some(expected), Some(expected), 0),
        "native={native}"
    );
    if let Some(saved) = receipt {
        assert!(read["queue"] == *saved && photo["queue"] == *saved);
        let r = &saved["receipt"];
        assert!(
            r.as_object().unwrap().len() == 4 && r["submissionId"] == id && r["draftRevision"] == 1
        );
    }
}

/// One registration: unconfirmed active image, exact confirmation, expired stop
/// and late cancellation. Keep the other area's original edit grant throughout.
#[tokio::test]
async fn z53_pending_photo_then_expired_stop_preserves_peer() {
    let mut l = Lab::new().await;
    let peer = super::deadlines::Peer::prepare(&mut l).await;
    let saved = seed(&l.r, &l.store, &l.access());
    let written = l.written_question().await;
    l.heartbeat();
    let mut q = session(&l).queue().unwrap();
    let owner = l.r.shared_owner(&l.store, &l.access()).unwrap();
    assert_eq!(owner, written);
    assert!(q.items[0]["phase"] == "written" && q.submissions.len() == 1);
    assert_eq!(l.r.control_counts(l.target, None), [1, 1, 0]);
    q.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .save_barrier(&q)),
        Error::DurabilityUncertain
    );
    // Publication also rebuilds display metadata. Confirm the actual witnessed
    // after-image, never the pre-publication clone or just its version.
    let published = session(&l).queue().unwrap();
    assert!(
        published.version == q.version && published.items == q.items && published.head == q.head
    );
    check(&mut l, ID, "error", UNKNOWN, None).await;
    assert!(session(&l).queue_pending().unwrap());
    peer.preserved(&mut l).await;
    session(&l).confirm_witness(&published).unwrap();
    let q = published;
    check(&mut l, ID, "active", "", Some(&saved)).await;
    l.hold();
    let mut frame = l.frame("queue.request",json!({"op":"stop","runId":owner.execution_id,"queueVersion":q.version,"queueId":l.access().queue_id()}));
    frame["deadline"] = json!(now() + 350);
    let raw = serde_json::to_vec(&frame).unwrap();
    let (reply, ()) = timeout(LIMIT, async {
        tokio::join!(
            l.reg.handle(l.socket, &l.office, &l.store, &l.r, &raw),
            super::stop::written(&l.r, l.target)
        )
    })
    .await
    .unwrap();
    assert_eq!(reply.unwrap().unwrap()["code"], "STALE_TARGET");
    assert!(now() >= frame["deadline"].as_u64().unwrap());
    assert!(session(&l).queue().unwrap().fingerprint().unwrap() == q.fingerprint().unwrap());
    peer.preserved(&mut l).await;
    super::stop::release(l._root.path());
    timeout(LIMIT, async {
        while l.r.registration_state(&l.store, l.target).unwrap().0.status == Status::Running {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let settled = session(&l).request_queue().unwrap();
    assert_eq!(
        (
            settled.results.len(),
            settled.pending_reports.len(),
            settled.submissions.len()
        ),
        (1, 1, 1)
    );
    for row in [&settled.results[0], &settled.pending_reports[0]] {
        assert!(
            row["executionId"] == json!(owner.execution_id)
                && row["status"] == "cancelled"
                && row["itemId"] == saved["receipt"]["itemId"]
                && row["sharedScope"] == q.items[0]["sharedScope"]
        );
    }
    check(&mut l, ID, "settled", "", Some(&saved)).await;
    assert_eq!(l.r.control_counts(l.target, None), [1, 2, 0]);
    peer.preserved(&mut l).await;
}

#[tokio::test]
async fn z51_same_version_bad_head_execution_index_and_orphan() {
    let (mut l, saved) = waiting().await;
    let original = session(&l).queue().unwrap();
    for fault in [
        "head",
        "swapped",
        "execution",
        "index",
        "orphan",
        "orphan-result",
        "duplicate-result",
        "generation",
    ] {
        let mut q = original.clone();
        let run = written(&mut q, l.target);
        match fault {
            "head" => q.head = Some(Uuid::new_v4()),
            "execution" => q.items[0]["executionId"] = json!(Uuid::new_v4()),
            "index" => q.submissions.push(q.submissions[0].clone()),
            "swapped" => {
                let mut other = original.items[0].clone();
                other["submissionId"] = json!(Uuid::new_v4());
                other["itemId"] = json!(Uuid::new_v4());
                q.items.insert(0, other);
            }
            "orphan" => {
                q = original.clone();
                q.submissions.clear();
            }
            "orphan-result" => {
                q.results
                    .push(json!({"submissionId":q.submissions[0]["submissionId"]}));
                q.submissions.clear();
                q.items.clear();
                q.head = None;
            }
            "duplicate-result" => {
                assert!(q.record_shared(run, "succeeded").unwrap());
                q.items.clear();
                q.head = None;
                q.results.push(q.results[0].clone());
            }
            _ => q.submissions[0]["generation"] = json!(l.target.generation + 1),
        }
        replace(&l, &q);
        check(&mut l, ID, "error", UNKNOWN, None).await;
    }
    let mut terminal = original.clone();
    let run = written(&mut terminal, l.target);
    assert!(terminal.record_shared(run, "succeeded").unwrap());
    terminal.items.clear();
    terminal.head = None;
    replace(&l, &terminal);
    check(&mut l, ID, "settled", "", Some(&saved)).await;
    replace(&l, &original);
    check(&mut l, ID, "waiting", "", Some(&saved)).await;
}

#[tokio::test]
async fn z51_legacy_without_disposition_is_not_a_receipt() {
    let (mut l, saved) = waiting().await;
    let item_id = serde_json::from_value(saved["receipt"]["itemId"].clone()).unwrap();
    l.r.change_queue(
        &l.store,
        l.target,
        QueueAction::Remove {
            item_id,
            revision: 1,
        },
    )
    .unwrap();
    check(&mut l, ID, "removed", "", Some(&saved)).await;
    let mut q = session(&l).queue().unwrap();
    assert!(
        q.submissions[0]
            .as_object_mut()
            .unwrap()
            .remove("removed")
            .is_some()
    );
    replace(&l, &q);
    check(&mut l, ID, "unresolved", UNKNOWN, None).await;
}

#[tokio::test]
async fn z51_unconfirmed_absence_does_not_start_a_download() {
    let (mut l, _) = waiting().await;
    let mut q = session(&l).queue().unwrap();
    q.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .save_barrier(&q)),
        Error::DurabilityUncertain
    );
    check(&mut l, NEW, "error", UNKNOWN, None).await;
}

#[tokio::test]
async fn z51_runtime_recovery_is_not_a_negative_lookup() {
    let (mut l, _) = waiting().await;
    let before = session(&l).queue().unwrap();
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || l
            .r
            .change_queue(
                &l.store,
                l.target,
                QueueAction::Resume {
                    version: before.version
                }
            )),
        Error::DurabilityUncertain
    );
    assert!(
        l.r.states()
            .iter()
            .any(|s| s.chat_area == Area::Main && s.recovery_pending)
    );
    assert!(session(&l).queue_pending().unwrap());
    check(&mut l, ID, "error", UNKNOWN, None).await;
    check(&mut l, NEW, "error", UNKNOWN, None).await;
}

#[tokio::test]
async fn z51_same_scope_requires_the_original_client_binding() {
    let (mut l, _) = waiting().await;
    let good = session(&l).queue().unwrap();
    for field in ["sharedScope", "clientSubmission"] {
        let mut bad = good.clone();
        bad.submissions[0][field] = json!(NEW);
        replace(&l, &bad);
        check(&mut l, ID, "waiting", UNKNOWN, None).await;
        assert_eq!(
            l.r.shared_send(
                &l.store,
                &l.access(),
                ID.into(),
                1,
                "fixture".into(),
                Origin::Mobile(photos())
            )
            .err(),
            Some(UNKNOWN)
        );
    }
    replace(&l, &good);
}

#[tokio::test]
async fn z51_directory_witness_blocks_hit_miss_and_snapshot() {
    let (mut l, saved) = waiting().await;
    let mut q = session(&l).queue().unwrap();
    written(&mut q, l.target);
    q.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .save_barrier(&q)),
        Error::DurabilityUncertain
    );
    assert!(session(&l).queue_pending().unwrap());
    assert!(
        !l.r.states()
            .iter()
            .find(|s| s.chat_area == Area::Main)
            .unwrap()
            .recovery_pending
    );
    let (snap, count) = request(&mut l, json!({"op":"read"}), Gate::Reject).await;
    assert_eq!(
        (
            snap["code"].as_str(),
            snap["queue"]["snapshot"]["items"][0]["canStopItem"].as_bool(),
            count
        ),
        (Some(UNKNOWN), None, 0)
    );
    check(&mut l, ID, "error", UNKNOWN, None).await;
    check(&mut l, NEW, "error", UNKNOWN, None).await;
    let exact = session(&l).queue().unwrap();
    let mut changed = exact.clone();
    changed.paused = Some("different".into());
    replace(&l, &changed);
    check(&mut l, ID, "error", UNKNOWN, None).await;
    assert!(session(&l).confirm_witness(&changed).is_err());
    replace(&l, &exact);
    session(&l).confirm_witness(&exact).unwrap();
    check(&mut l, ID, "active", "", Some(&saved)).await;
    // This external advance did not update the runtime's version; absence is not authoritative.
    check(&mut l, NEW, "error", UNKNOWN, None).await;
}

#[tokio::test]
async fn z51_unknown_and_ack_only_are_not_pending_user_writes() {
    let (mut l, saved) = waiting().await;
    let mut q = session(&l).queue().unwrap();
    let run = written(&mut q, l.target);
    q.items[0]["state"] = json!("unknown");
    q.items[0]["revision"] = json!(2);
    q.paused = Some("unknown".into());
    assert!(q.record_shared(run, "unknown").unwrap());
    replace(&l, &q);
    check(&mut l, ID, "unknown", "", Some(&saved)).await;
    let report = &q.pending_reports[0];
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .confirm_report(report, None)),
        Error::DurabilityUncertain
    );
    assert!(!session(&l).queue_pending().unwrap());
    let exact = session(&l).queue().unwrap();
    assert!(
        exact.pending_reports.is_empty()
            && session(&l).report_snapshot().unwrap().pending_reports.len() == 1
    );
    check(&mut l, ID, "unknown", "", Some(&saved)).await;
    assert!(session(&l).report_snapshot().unwrap().pending_reports.len() == 1);
    let mut changed = exact.clone();
    changed.paused = Some("other".into());
    replace(&l, &changed);
    check(&mut l, ID, "error", UNKNOWN, None).await;
    replace(&l, &exact);
    session(&l).confirm_report(report, None).unwrap();
    check(&mut l, ID, "unknown", "", Some(&saved)).await;
}

#[tokio::test]
async fn z51_fingerprint_must_agree_with_the_original_revision() {
    let (mut l, _) = waiting().await;
    for fault in ["draftRevision", "missing", "text", "manifest"] {
        let mut q = session(&l).queue().unwrap();
        let original = q.clone();
        match fault {
            "draftRevision" => q.submissions[0]["draftRevision"] = json!(2),
            "missing" => q.submissions[0]["fingerprint"] = Value::Null,
            "text" => q.items[0]["text"] = json!("other"),
            _ => q.items[0]["attachments"].as_array_mut().unwrap().reverse(),
        }
        replace(&l, &q);
        check(&mut l, ID, "waiting", UNKNOWN, None).await;
        replace(&l, &original);
    }
}

#[tokio::test]
async fn z51_text_legacy_and_active_receipt_do_not_repeat_a_frame() {
    let mut l = Lab::new().await;
    let state = l.question().await;
    assert!(state["questions"][0]["id"].is_string());
    let mut q = session(&l).queue().unwrap();
    let id = q.submissions[0]["clientSubmission"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(l.r.control_counts(l.target, None), [1, 1, 0]);
    assert_eq!(q.items[0]["phase"], "written");
    let old = q.clone();
    q.submissions[0].as_object_mut().unwrap().remove("kind");
    replace(&l, &q);
    let before = evidence(&l);
    let expected = json!({"receipt":{"submissionId":id,"draftRevision":1,"itemId":q.items[0]["itemId"],"queueVersion":q.submissions[0]["version"]}});
    let text = json!({"op":"submit","submissionId":id,"draftRevision":1,"prompt":"test"});
    let mut empty = text.clone();
    empty["images"] = json!([]);
    for op in [lookup(&id), text, empty] {
        let (reply, gets) = request(&mut l, op, Gate::Reject).await;
        assert!(reply["queue"] == expected && gets == 0 && evidence(&l) == before);
    }
    let (reply, gets) = request(&mut l, upload(&id), Gate::Reject).await;
    assert_eq!((reply["code"].as_str(), gets), (Some(CONFLICT), 0));
    assert!(before == evidence(&l));
    replace(&l, &old);
}

#[tokio::test]
async fn z51_fresh_download_duplicate_and_fingerprint_conflict() {
    let mut l = Lab::new().await;
    l.pause();
    let before = evidence(&l);
    assert!(
        l.r.submission_status(&l.store, l.target, native_id(&l.access(), ID))
            .unwrap()
            .is_none()
    );
    let (miss, count) = request(&mut l, lookup(ID), Gate::Reject).await;
    assert!(miss["queue"] == json!({"receipt":null}) && count == 0 && before == evidence(&l));
    let (out, gets) = request(&mut l, upload(ID), Gate::Serve).await;
    assert_eq!((out["code"].as_str(), gets), (Some(""), 2));
    let after = evidence(&l);
    assert_eq!((after.1, after.2, after.3, after.4), (1, [0, 1, 0], 0, 0));
    check(&mut l, ID, "waiting", "", Some(&out["queue"])).await;
    for field in ["prompt", "images", "hash", "draftRevision"] {
        let mut changed = upload(ID);
        match field {
            "prompt" => changed["prompt"] = json!("different"),
            "images" => changed["images"].as_array_mut().unwrap().reverse(),
            "hash" => {
                changed["images"][0] = json!({"ref":format!("2000-01-01/{}",digest(&jpeg(80)))})
            }
            _ => changed["draftRevision"] = json!(2),
        }
        let (reply, gets) = request(&mut l, changed, Gate::Reject).await;
        assert_eq!((reply["code"].as_str(), gets), (Some(CONFLICT), 0));
        assert!(after == evidence(&l));
    }
}

#[tokio::test]
async fn z51_transfer_rechecks_authority_target_and_final_dedupe() {
    for gate in [Gate::Revoke, Gate::Switch, Gate::Duplicate, Gate::Pending] {
        let mut l = Lab::new().await;
        l.pause();
        let s = session(&l);
        let old = s.queue().unwrap();
        let (reply, gets) = request(&mut l, upload(ID), gate).await;
        assert_eq!(gets, 2);
        let q = session(&l).queue().unwrap();
        let expected = match gate {
            Gate::Duplicate => {
                assert_eq!(q.version, old.version + 1);
                assert_eq!(reply["queue"]["receipt"]["itemId"], q.items[0]["itemId"]);
                ""
            }
            Gate::Pending => {
                assert!(session(&l).queue_pending().unwrap());
                assert_eq!(q.version, old.version + 2);
                UNKNOWN
            }
            Gate::Switch => {
                assert_ne!(old.queue_id, q.queue_id);
                "STALE_TARGET"
            }
            _ => {
                assert!(old.fingerprint().unwrap() == q.fingerprint().unwrap());
                "STALE_TARGET"
            }
        };
        assert_eq!(reply["code"].as_str(), Some(expected));
        assert_eq!(
            q.submissions.len(),
            usize::from(matches!(gate, Gate::Pending | Gate::Duplicate))
        );
        assert!(q.results.is_empty() && q.pending_reports.is_empty());
        if gate != Gate::Switch {
            assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
        }
    }
}
