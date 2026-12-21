//! Default, local-only queue.request checks. Rejections must be read-only even
//! if a photo transfer or a different editor has already changed the snapshot.
use super::*;

const OTHER: &str = "viewer-0000000002";

fn photo(q: &Queue) -> Value {
    let mut save = op(q, 0, "save");
    save["images"] = upload(ID)["images"].take();
    save
}

async fn editing() -> (Lab, Queue) {
    let (mut l, _) = waiting().await;
    let original = session(&l).request_queue().unwrap();
    assert_eq!(wire(&mut l, op(&original, 0, "begin")).await["code"], "");
    let q = session(&l).request_queue().unwrap();
    assert_eq!(q.items[0]["revision"], 2);
    (l, q)
}

// Exercise the same request both with and without the image upload list.
// Record only operation, phase, public error and counters, never the payload.
async fn denied(l: &mut Lab, case: &str, operation: Value, other: bool, expected: &str) -> bool {
    let q = session(l).request_queue().unwrap();
    let before = evidence(l);
    let files = settled::resources(l);
    let wake = l.store.report_changes();
    let action = operation["op"].as_str().unwrap().to_owned();
    let images = operation.get("images").is_some();
    let (reply, gets) = request_as(l, operation, Gate::Reject, other.then_some(OTHER)).await;
    let code = reply["code"].as_str().unwrap();
    assert!(!code.is_empty() && unchanged(l, &q, before.2));
    assert!(evidence(l) == before && !wake.has_changed().unwrap());
    assert_eq!(settled::resources(l), files);
    eprintln!("S1 {case} {action} images={images} code={code} GET={gets} writes=0");
    code == expected && gets == 0
}

#[tokio::test]
async fn s1_editor_conflict_and_revision_are_not_target_changes() {
    let (mut l, q) = editing().await;
    let mut correct = true;
    for kind in ["save", "cancel"] {
        correct &= denied(&mut l, "other", op(&q, 0, kind), true, STALE).await;
    }
    correct &= denied(&mut l, "other", photo(&q), true, STALE).await;
    for kind in ["begin", "remove"] {
        correct &= denied(&mut l, "editing", op(&q, 0, kind), false, STALE).await;
    }
    let save = op(&q, 0, "save");
    assert_eq!(wire(&mut l, save.clone()).await["code"], "");
    let after = session(&l).request_queue().unwrap();
    assert_eq!(after.version, q.version + 1);
    assert_eq!(after.items[0]["revision"], 3);
    assert_eq!(after.items[0]["attachments"], q.items[0]["attachments"]);
    correct &= denied(&mut l, "stale", save, false, STALE).await;
    correct &= denied(&mut l, "stale", photo(&q), false, STALE).await;
    for kind in ["save", "cancel"] {
        correct &= denied(&mut l, "waiting", op(&after, 0, kind), false, STALE).await;
    }
    let mut missing = op(&after, 0, "remove");
    missing["itemId"] = json!(Uuid::new_v4());
    correct &= denied(&mut l, "missing", missing, false, STALE).await;
    assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
    assert!(correct);
}

#[tokio::test]
async fn s1_claimed_before_user_write_and_written_conflict_at_same_revision() {
    let (mut l, _) = waiting().await;
    let (entered, release) = l.r.hold_user_write(l.target);
    l.r.change_queue(
        &l.store,
        l.target,
        QueueAction::Resume {
            version: l.version(),
        },
    )
    .unwrap();
    timeout(LIMIT, entered).await.unwrap().unwrap();
    let claim = session(&l).request_queue().unwrap();
    assert_eq!(claim.items[0]["state"], "dispatching");
    assert_eq!(claim.items[0]["phase"], "claimed");
    assert_eq!(claim.items[0]["revision"], 1);
    assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
    let mut correct = true;
    for kind in ["begin", "remove"] {
        correct &= denied(&mut l, "dispatching", op(&claim, 0, kind), false, STALE).await;
    }
    assert!(unchanged(&l, &claim, [0, 1, 0]));
    release.send(()).unwrap();
    let owner = l.written_question().await;
    let running = session(&l).request_queue().unwrap();
    // The flush checkpoint and the fixture's pending question each commit once.
    assert_eq!(running.version, claim.version + 2);
    assert_eq!(running.submissions[0]["controls"][0]["state"], "pending");
    assert_eq!(running.items[0]["phase"], "written");
    assert_eq!(running.items[0]["state"], "running");
    assert_eq!(running.items[0]["revision"], 1);
    assert_eq!(claim.submissions[0]["execution"], json!(owner));
    for kind in ["begin", "remove"] {
        correct &= denied(&mut l, "running", op(&claim, 0, kind), false, STALE).await;
    }
    assert!(unchanged(&l, &running, [1, 1, 0]));
    // A running marker by itself must not override invalid ownership or a
    // conflicting claim. Use the same request and revision throughout.
    for fault in [
        "scope",
        "duplicate",
        "private",
        "broken-claim",
        "rebound",
        "report",
    ] {
        let mut bad = running.clone();
        match fault {
            "private" => EditChange::Private.apply(&mut bad),
            "broken-claim" => bad.items[0]["claimedRevision"] = json!(2),
            "rebound" => {
                assert_ne!(written(&mut bad, l.target), owner.execution_id);
            }
            "report" => bad
                .pending_reports
                .push(json!({"itemId":bad.items[0]["itemId"],"runId":owner.execution_id})),
            _ => alter(&mut bad, fault, 0),
        }
        replace(&l, &bad);
        correct &= denied(&mut l, fault, op(&claim, 0, "begin"), false, CHANGED).await;
    }
    replace(&l, &running);
    assert!(unchanged(&l, &running, [1, 1, 0]));
    assert!(correct);
}

#[tokio::test]
async fn s1_invalid_edit_target_is_rejected_before_download() {
    let (mut l, original) = editing().await;
    let mut correct = true;
    for fault in [
        "private",
        "scope",
        "duplicate",
        "unbound",
        "future",
        "claimed",
        "manifest",
        "limit",
        "missing-editor",
        "caption",
    ] {
        let mut q = original.clone();
        match fault {
            "private" => EditChange::Private.apply(&mut q),
            "missing-editor" => q.items[0]["editorId"] = Value::Null,
            _ => alter(&mut q, fault, 0),
        }
        replace(&l, &q);
        correct &= denied(&mut l, fault, op(&q, 0, "save"), false, CHANGED).await;
        correct &= denied(&mut l, fault, photo(&q), false, CHANGED).await;
        if fault == "caption" {
            assert_eq!(flags(&read(&mut l).await["items"][0]), [false, false, true]);
            assert_eq!(wire(&mut l, op(&q, 0, "cancel")).await["code"], "");
            let after = session(&l).request_queue().unwrap();
            assert_eq!(after.version, q.version + 1);
            assert_eq!(after.items[0]["state"], "waiting");
            assert_eq!(wire(&mut l, op(&after, 0, "remove")).await["code"], "");
            assert_eq!(l.version(), after.version + 1);
        } else {
            correct &= denied(&mut l, fault, op(&q, 0, "cancel"), false, CHANGED).await;
        }
    }
    assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
    assert!(correct);
}

#[tokio::test]
async fn s1_photo_writer_rechecks_the_edit_after_the_last_get() {
    let mut correct = true;
    for (change, expected) in [
        (EditChange::OtherEditor, STALE),
        (EditChange::Revision, STALE),
        (EditChange::Private, CHANGED),
        (EditChange::Index, CHANGED),
    ] {
        let (mut l, q) = editing().await;
        let files = settled::resources(&l);
        let (reply, gets) = request(&mut l, photo(&q), Gate::EditDuringTransfer(change)).await;
        let code = reply["code"].as_str().unwrap();
        assert_eq!(gets, 2);
        assert_eq!(settled::resources(&l), files);
        assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
        let after = session(&l).request_queue().unwrap();
        assert_eq!(
            after.version,
            q.version + u64::from(change == EditChange::Revision)
        );
        assert!(after.results.is_empty() && after.pending_reports.is_empty());
        assert_eq!(after.submissions.len(), 1);
        eprintln!("S1 late {change:?} code={code} GET={gets} writes=0");
        correct &= code == expected;
    }
    assert!(correct);
}

#[tokio::test]
async fn s1_photo_owner_saves_once_and_stale_repeat_never_downloads() {
    let (mut l, q) = editing().await;
    let save = photo(&q);
    let (reply, gets) = request(&mut l, save.clone(), Gate::Serve).await;
    assert_eq!((reply["code"].as_str(), gets), (Some(""), 2));
    let after = session(&l).request_queue().unwrap();
    assert_eq!(after.version, q.version + 1);
    assert_eq!(after.items[0]["state"], "waiting");
    assert_eq!(after.items[0]["revision"], 3);
    assert_eq!(after.items[0]["attachments"].as_array().unwrap().len(), 2);
    assert!(after.items[0]["attachments"] != q.items[0]["attachments"]);
    // The display proof follows the new caption. All original receipt fields
    // and the submission identity must survive the edit unchanged.
    let mut expected = q.submissions;
    assert!(after.submissions[0]["displayDigest"].is_string());
    assert!(after.submissions[0]["displayDigest"] != expected[0]["displayDigest"]);
    expected[0]["displayDigest"] = after.submissions[0]["displayDigest"].clone();
    assert!(after.submissions == expected);
    assert!(after.results.is_empty() && after.pending_reports.is_empty());
    assert!(unchanged(&l, &after, [0, 1, 0]));
    eprintln!("S1 photo owner GET={gets} writes=1 frames=0");
    assert!(denied(&mut l, "repeated", save, false, STALE).await);
}
