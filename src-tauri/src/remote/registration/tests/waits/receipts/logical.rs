//! Read permissions, the viewer's single-use grant, and the writer are separate observations.
use super::*;
use crate::runtime::shared::Intent;

mod consistency;

async fn idle(tail: bool) -> (Lab, Queue) {
    let (l, _) = waiting().await;
    if tail {
        l.send(Photos::default());
    }
    let mut q = session(&l).request_queue().unwrap();
    written(&mut q, l.target);
    replace(&l, &q);
    assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
    (l, q)
}

fn command(q: &Queue, op: &str) -> Value {
    let mut body = json!({"op":op,"queueVersion":q.version});
    if op == "stopItem" || op.starts_with("review") {
        body["itemId"] = json!(q.head.unwrap());
        body["itemRevision"] = q.items[0]["revision"].clone();
    }
    if op.starts_with("review") {
        body["reviewId"] = q.items[0]["executionId"].clone();
    }
    body
}

async fn wire(l: &mut Lab, op: Value) -> Value {
    let (reply, gets) = request(l, op, Gate::Reject).await;
    assert_eq!(gets, 0);
    reply
}

fn proof(l: &Lab) -> bool {
    {
        let access = l.access();
        l.reg.now().clients.has_review(&access)
    }
}

// Native reads must not install a viewer grant. Only the registered read may do so.
async fn read(l: &mut Lab) -> Value {
    let before = evidence(l);
    let prior = proof(l);
    let native = l.r.shared_read(&l.store, &l.access(), None).unwrap();
    assert_eq!(proof(l), prior);
    let reply = wire(l, json!({"op":"read"})).await;
    assert_eq!(reply["code"], "");
    let snap = &native["snapshot"];
    for field in ["version", "items", "canControl", "canStop", "runId"] {
        assert!(reply["queue"]["snapshot"][field] == snap[field], "{field}");
    }
    let row = &snap["items"][0];
    assert_eq!(
        proof(l),
        row["canStopItem"] == true || row["reviewId"].is_string()
    );
    assert!(evidence(l) == before);
    snap.clone()
}

fn unchanged(l: &Lab, q: &Queue, frames: [usize; 3]) -> bool {
    let after = session(l).queue().unwrap();
    q.version == after.version
        && q.results == after.results
        && q.pending_reports == after.pending_reports
        && q.fingerprint().unwrap() == after.fingerprint().unwrap()
        && l.r.control_counts(l.target, None) == frames
}

fn corrupt(q: &mut Queue, fault: &str, target: QueueTarget) {
    let run = serde_json::from_value(q.items[0]["executionId"].clone()).unwrap();
    match fault {
        "head" => q.head = Some(Uuid::new_v4()),
        "absent" => q.head = None,
        "tail" => q.items[1]["executionId"] = json!(Uuid::new_v4()),
        "index" => q.submissions.push(q.submissions[0].clone()),
        "alias" => q.submissions[1]["submissionId"] = q.submissions[0]["submissionId"].clone(),
        "owner" => q.submissions[1]["execution"] = q.submissions[0]["execution"].clone(),
        "client" => q.submissions[1]["clientSubmission"] = json!(ID),
        "future" => q.submissions[0]["execution"]["generation"] = json!(target.generation + 1),
        "older" => q.submissions[0]["execution"]["generation"] = json!(0),
        "removed" => q.submissions[0]["removed"] = json!({"format":1}),
        "conflict" => q
            .results
            .push(json!({"executionId":Uuid::new_v4(),"itemId":q.head,"status":"failed"})),
        "duplicate" => q.results.push(q.results[0].clone()),
        "foreign" => q.results[0]["sharedScope"] = json!(NEW),
        "outbox" => q.pending_reports[0]["status"] = json!("cancelled"),
        "reviewed" => q.results[0]["reviewed"] = json!(true),
        "history" => q.submissions[0]["reviewDecisions"] = json!([{}]),
        "finished" => assert!(q.record_shared(run, "succeeded").unwrap()),
        _ => unreachable!(),
    }
}

// Use independent roots for the direct write after a bad read and the browser write
// after a good read. Never let a pre-fix commit turn the next probe into a stale version.
async fn conflict(l: &mut Lab, q: &Queue, fault: &str, op: &str, prior: bool) -> bool {
    let item = op == "stopItem" || op.starts_with("review");
    let action = command(q, op);
    if prior {
        let snap = read(l).await;
        assert!(proof(l));
        if !item {
            assert_eq!(snap["canControl"], true);
        }
    }
    let mut bad = q.clone();
    corrupt(&mut bad, fault, l.target);
    replace(l, &bad);
    let frames = l.r.control_counts(l.target, None);
    let wake = l.store.report_changes();
    let snap = if prior {
        l.r.shared_read(&l.store, &l.access(), None).unwrap()["snapshot"].clone()
    } else {
        read(l).await
    };
    let row = &snap["items"][0];
    let stop = row["canStopItem"] == true;
    let review = row["reviewId"].is_string();
    let control = snap["canControl"] == true;
    let token = proof(l);
    assert!(unchanged(l, &bad, frames));
    let code = if prior {
        let reply = wire(l, action).await;
        assert_eq!(proof(l), !item);
        reply["code"].as_str().unwrap().to_owned()
    } else {
        let intent: Intent = serde_json::from_value(action).unwrap();
        l.r.shared_change(&l.store, &l.access(), intent)
            .err()
            .unwrap_or("")
            .to_owned()
    };
    let after = session(l).queue().unwrap();
    let same = unchanged(l, &bad, frames) && !wake.has_changed().unwrap();
    eprintln!(
        "Z57 {fault} {op} prior={prior} stop={stop} review={review} control={control} proof={token} code={code:?} delta={}/{}/{} unchanged={same}",
        after.version - bad.version,
        after.results.len() - bad.results.len(),
        after.pending_reports.len() - bad.pending_reports.len()
    );
    !stop && !review && !control && token == prior && !code.is_empty() && same
}

async fn matrix(faults: &[&str], op: &str, status: Option<&str>) {
    let mut errors = vec![];
    for &fault in faults {
        for prior in [false, true] {
            let (mut l, mut q) = idle(true).await;
            if op == "pause" {
                q.paused = None;
            }
            if let Some(status) = status {
                let run = serde_json::from_value(q.items[0]["executionId"].clone()).unwrap();
                assert!(q.record_shared(run, status).unwrap());
                if status == "unknown" {
                    q.items[0]["state"] = json!("unknown");
                    q.items[0]["revision"] = json!(2);
                    q.paused = Some("unknown".into());
                }
            }
            replace(&l, &q);
            if !conflict(&mut l, &q, fault, op, prior).await {
                errors.push((fault, prior));
            }
        }
    }
    assert!(errors.is_empty(), "{op}: {errors:?}");
}

#[tokio::test]
async fn z57_head_tail_and_removal() {
    matrix(&["head", "absent", "tail", "removed"], "stopItem", None).await;
}

#[tokio::test]
async fn z57_unique_index_and_execution_generation() {
    matrix(
        &["index", "alias", "owner", "client", "future", "older"],
        "stopItem",
        None,
    )
    .await;
}

#[tokio::test]
async fn z57_conflicting_result_without_matching_run() {
    matrix(&["conflict"], "stopItem", None).await;
}

#[tokio::test]
async fn z57_terminal_collision_scope_and_report() {
    matrix(
        &["duplicate", "foreign", "index", "outbox"],
        "stopItem",
        Some("succeeded"),
    )
    .await;
}

#[tokio::test]
async fn z57_review_rechecks_original_unknown() {
    matrix(
        &["future", "duplicate", "history", "reviewed", "foreign"],
        "reviewStop",
        Some("unknown"),
    )
    .await;
}

#[tokio::test]
async fn z57_review_resume_rejects_another_claim() {
    matrix(&["owner", "tail"], "reviewResume", Some("unknown")).await;
}

#[tokio::test]
async fn z57_pause_rechecks_the_head() {
    matrix(&["head", "future", "tail"], "pause", None).await;
}

#[tokio::test]
async fn z57_resume_rechecks_the_head() {
    matrix(&["index", "conflict", "removed"], "resume", None).await;
}

#[tokio::test]
async fn z57_real_run_is_not_an_idle_placeholder() {
    let mut l = Lab::new().await;
    l.question().await;
    let q = session(&l).request_queue().unwrap();
    let snap = read(&mut l).await;
    assert!(snap["canStop"] == true && snap["runId"] == q.items[0]["executionId"]);
    assert!(!proof(&l));
    assert_eq!(
        wire(&mut l, command(&q, "stopItem")).await["code"],
        "QUEUE_CONFLICT"
    );
    let mut errors = vec![];
    for fault in ["future", "index", "finished"] {
        let mut bad = q.clone();
        corrupt(&mut bad, fault, l.target);
        replace(&l, &bad);
        let snap = read(&mut l).await;
        let op = json!({"op":"stop","runId":q.items[0]["executionId"],"queueVersion":q.version});
        let reply = wire(&mut l, op).await;
        assert!(reply["code"] != "" && unchanged(&l, &bad, [1, 1, 0]) && !proof(&l));
        if snap["canStop"] != false || snap["canControl"] != false || !snap["runId"].is_null() {
            errors.push(fault);
        }
    }
    replace(&l, &q);
    assert!(errors.is_empty(), "advertised: {errors:?}");
}

#[tokio::test]
async fn z57_single_use_proof_does_not_follow_a_rebound_execution() {
    let (mut l, mut q) = idle(false).await;
    let first = read(&mut l).await;
    assert!(proof(&l) && first["runId"].is_null());
    let stop = command(&q, "stopItem");
    let original = q.items[0]["executionId"].clone();
    let other = written(&mut q, l.target);
    assert_ne!(original, json!(other));
    replace(&l, &q);
    let reply = wire(&mut l, stop).await;
    assert!(!proof(&l));
    assert_eq!(reply["code"], "QUEUE_CONFLICT");
    assert!(unchanged(&l, &q, [0, 1, 0]));
    let next = read(&mut l).await;
    assert!(
        next["items"][0]["canStopItem"] == true && !next.to_string().contains(&other.to_string())
    );
}

#[tokio::test]
async fn z57_unclaimed_front_and_unresumable_pause() {
    let (mut l, _) = waiting().await;
    let mut q = session(&l).request_queue().unwrap();
    assert_eq!(read(&mut l).await["canControl"], true);
    q.paused = Some("attachment".into());
    replace(&l, &q);
    let snap = read(&mut l).await;
    assert_eq!(
        wire(&mut l, command(&q, "resume")).await["code"],
        "QUEUE_CONFLICT"
    );
    assert!(unchanged(&l, &q, [0, 1, 0]));
    q.paused = None;
    q.submissions.push(q.submissions[0].clone());
    replace(&l, &q);
    let bad = read(&mut l).await;
    let reply = wire(&mut l, command(&q, "pause")).await;
    assert_eq!(
        (
            snap["canControl"].as_bool(),
            bad["canControl"].as_bool(),
            reply["code"] != "",
            unchanged(&l, &q, [0, 1, 0])
        ),
        (Some(false), Some(false), true, true)
    );
}

#[tokio::test]
async fn z57_private_tail_allows_only_review_stop() {
    let (mut l, mut q) = idle(true).await;
    let tail = q.items[1].as_object_mut().unwrap();
    tail.remove("sharedScope");
    tail.remove("sharedDesktop");
    replace(&l, &q);
    let snap = read(&mut l).await;
    assert!(snap["canControl"] == false && snap["items"][1]["manageable"] == false);
    assert!(
        snap["items"][1]["itemId"] != q.items[1]["itemId"] && snap["items"][1]["text"].is_null()
    );
    assert_eq!(wire(&mut l, command(&q, "stopItem")).await["code"], "");
    let held = session(&l).request_queue().unwrap();
    read(&mut l).await;
    assert_eq!(
        wire(&mut l, command(&held, "reviewResume")).await["code"],
        "QUEUE_CONFLICT"
    );
    assert!(!proof(&l) && unchanged(&l, &held, [0, 1, 0]));
    read(&mut l).await;
    assert_eq!(wire(&mut l, command(&held, "reviewStop")).await["code"], "");
    let done = session(&l).request_queue().unwrap();
    assert!(done.items == q.items[1..] && done.paused.as_deref() == Some("manual"));
    assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
}

#[tokio::test]
async fn z57_witness_blocks_snapshot_and_consumes_old_proof() {
    let (mut l, q) = idle(false).await;
    assert_eq!(read(&mut l).await["items"][0]["canStopItem"], true);
    let mut next = q.clone();
    next.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .save_barrier(&next)),
        Error::DurabilityUncertain
    );
    let published = session(&l).queue().unwrap();
    assert!(session(&l).queue_pending().unwrap());
    assert_eq!(
        l.r.shared_read(&l.store, &l.access(), None).err(),
        Some(UNKNOWN)
    );
    assert_eq!(wire(&mut l, command(&q, "stopItem")).await["code"], UNKNOWN);
    assert!(!proof(&l));
    assert_eq!(wire(&mut l, json!({"op":"read"})).await["code"], UNKNOWN);
    assert!(!proof(&l));
    assert!(unchanged(&l, &published, [0, 1, 0]));
    session(&l).confirm_witness(&published).unwrap();
    assert_eq!(read(&mut l).await["items"][0]["canStopItem"], true);
}

#[tokio::test]
async fn z57_ack_witness_is_not_a_review_or_a_queue_barrier() {
    let (mut l, q) = idle(false).await;
    read(&mut l).await;
    assert_eq!(wire(&mut l, command(&q, "stopItem")).await["code"], "");
    let held = session(&l).request_queue().unwrap();
    let expected = &held.pending_reports[0];
    read(&mut l).await;
    let lease = l.access().lease;
    let reports = l.r.queued_reports(&l.store, l.target, &lease).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || l
            .r
            .save_report_ack(&l.store, l.target, &lease, &reports[0])),
        Error::DurabilityUncertain
    );
    let ack = session(&l).request_queue().unwrap();
    assert!(!session(&l).queue_pending().unwrap());
    assert!(
        ack.pending_reports.is_empty()
            && held.results == ack.results
            && ack.version == held.version
    );
    assert!(ack.items == held.items && ack.paused == held.paused);
    let snap = read(&mut l).await;
    assert!(proof(&l) && snap["items"][0]["reviewId"] == held.items[0]["executionId"]);
    assert!(session(&l).report_snapshot().unwrap().pending_reports == held.pending_reports);
    let mut changed = ack.clone();
    changed.paused = Some("manual".into());
    replace(&l, &changed);
    assert_eq!(
        l.r.shared_read(&l.store, &l.access(), None).err(),
        Some(UNKNOWN)
    );
    assert_eq!(
        wire(&mut l, command(&held, "reviewStop")).await["code"],
        UNKNOWN
    );
    assert!(!proof(&l) && unchanged(&l, &changed, [0, 1, 0]));
    assert_eq!(wire(&mut l, json!({"op":"read"})).await["code"], UNKNOWN);
    assert!(!proof(&l));
    replace(&l, &ack);
    session(&l).confirm_report(expected, None).unwrap();
    assert!(unchanged(&l, &ack, [0, 1, 0]));
    assert!(
        session(&l)
            .report_snapshot()
            .unwrap()
            .pending_reports
            .is_empty()
    );
    let restored = read(&mut l).await;
    assert!(proof(&l) && restored["items"][0]["reviewId"] == held.items[0]["executionId"]);
}

#[tokio::test]
async fn z57_one_terminal_releases_only_the_head() {
    for status in ["succeeded", "failed", "cancelled"] {
        let (mut l, mut q) = idle(true).await;
        let run = serde_json::from_value(q.items[0]["executionId"].clone()).unwrap();
        assert!(q.record_shared(run, status).unwrap());
        q.paused = None;
        replace(&l, &q);
        let snap = read(&mut l).await;
        assert!(snap["items"][0]["canStopItem"] == true && snap["canStop"] == false && proof(&l));
        assert_eq!(wire(&mut l, command(&q, "stopItem")).await["code"], "");
        let after = session(&l).request_queue().unwrap();
        assert!(!proof(&l) && after.head.is_none() && after.items == q.items[1..]);
        assert_eq!(after.paused.as_deref(), Some("manual"));
        assert_eq!(after.version, q.version + 1);
        assert!(after.results == q.results && after.pending_reports == q.pending_reports);
        assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
    }
}

#[tokio::test]
async fn z57_stop_then_review_with_or_without_ack() {
    for op in ["reviewStop", "reviewResume"] {
        for ack in [false, true] {
            let (mut l, q) = idle(false).await;
            let stop = command(&q, "stopItem");
            assert_eq!(wire(&mut l, stop.clone()).await["code"], "QUEUE_CONFLICT");
            let snap = read(&mut l).await;
            assert!(
                snap["canStop"] == false && snap["items"][0]["canStopItem"] == true && proof(&l)
            );
            let mut stale = stop.clone();
            stale["itemRevision"] = json!(2);
            assert_eq!(wire(&mut l, stale).await["code"], "QUEUE_CONFLICT");
            assert!(!proof(&l) && unchanged(&l, &q, [0, 1, 0]));
            read(&mut l).await;
            assert_eq!(wire(&mut l, stop).await["code"], "");
            let held = session(&l).request_queue().unwrap();
            assert!(!proof(&l) && held.head == q.head && held.version == q.version + 1);
            assert!(held.paused.as_deref() == Some("unknown") && held.items[0]["revision"] == 2);
            assert!(
                held.results.len() == 1
                    && held.results[0]["status"] == "unknown"
                    && held.results[0]["reviewed"] == false
            );
            assert_eq!(held.pending_reports.len(), 1);
            let snap = read(&mut l).await;
            assert!(snap["canControl"] == false && snap["items"][0]["canStopItem"] == false);
            assert!(snap["items"][0]["reviewId"] == q.items[0]["executionId"] && proof(&l));
            if ack {
                let lease = l.access().lease;
                let reports = l.r.queued_reports(&l.store, l.target, &lease).unwrap();
                assert_eq!(reports.len(), 1);
                l.r.save_report_ack(&l.store, l.target, &lease, &reports[0])
                    .unwrap();
                let saved = session(&l).request_queue().unwrap();
                assert!(saved.version == held.version && saved.pending_reports.is_empty());
                assert!(
                    saved.items == held.items
                        && saved.results == held.results
                        && saved.paused == held.paused
                );
                let native = l.r.shared_read(&l.store, &l.access(), None).unwrap();
                assert!(
                    native["snapshot"]["items"][0]["reviewId"] == q.items[0]["executionId"]
                        && proof(&l)
                );
            }
            assert_eq!(
                wire(&mut l, command(&held, "resume")).await["code"],
                "REVIEW_REQUIRED"
            );
            assert_eq!(wire(&mut l, command(&held, op)).await["code"], "");
            let done = session(&l).request_queue().unwrap();
            assert!(!proof(&l) && done.head.is_none() && done.items.is_empty());
            assert_eq!(done.version, held.version + 1);
            assert_eq!(done.paused.is_some(), op == "reviewStop");
            assert!(done.results.len() == 1 && done.results[0]["reviewed"] == true);
            assert_eq!(done.pending_reports.len(), usize::from(!ack));
            assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
        }
    }
}

#[tokio::test]
async fn z69_same_version_rebound_needs_a_new_snapshot_even_after_denial() {
    let (mut l, mut q) = idle(false).await;
    let version = q.version;
    let op = command(&q, "stopItem");
    let previous = q.items[0]["executionId"].clone();
    assert_eq!(read(&mut l).await["items"][0]["canStopItem"], true);
    let current = written(&mut q, l.target);
    assert_ne!(previous, json!(current));
    replace(&l, &q);
    assert_eq!(q.version, version);
    let before = evidence(&l);
    let wake = l.store.report_changes();
    for _ in 0..2 {
        assert_eq!(wire(&mut l, op.clone()).await["code"], "QUEUE_CONFLICT");
        assert!(!proof(&l) && unchanged(&l, &q, [0, 1, 0]));
        assert!(evidence(&l) == before && !wake.has_changed().unwrap());
    }
    assert_eq!(read(&mut l).await["items"][0]["canStopItem"], true);
    assert_eq!(wire(&mut l, command(&q, "stopItem")).await["code"], "");
    let saved = session(&l).request_queue().unwrap();
    assert_eq!(saved.version, version + 1);
    assert_eq!(saved.results.len(), 1);
    assert_eq!(saved.results[0]["executionId"], json!(current));
    assert_eq!(saved.results[0]["status"], "unknown");
    assert_eq!(saved.pending_reports.len(), 1);
    assert!(!proof(&l) && unchanged(&l, &saved, [0, 1, 0]));
    eprintln!("Z69 rebound stale=2 stale_delta=0 new_review=1 GET=0 interrupt=0");
}
