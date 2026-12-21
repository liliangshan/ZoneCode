//! Keep the original index, item and execution unless that exact binding is under test.
use super::*;

fn change(q: &mut Queue, case: &str) {
    let other = json!(digest(b"other-grant"));
    let result = &mut q.results[0];
    match case {
        "foreign" => result["sharedScope"] = other,
        "null" => result["sharedScope"] = Value::Null,
        "empty" => result["sharedScope"] = json!(""),
        "array" => result["sharedScope"] = json!([]),
        "object" => result["sharedScope"] = json!({}),
        "number" => result["sharedScope"] = json!(1),
        "missing-scope" => {
            result.as_object_mut().unwrap().remove("sharedScope");
        }
        "legacy" => {
            result
                .as_object_mut()
                .unwrap()
                .retain(|k, _| matches!(k.as_str(), "status" | "itemId" | "executionId"));
            q.submissions[0].as_object_mut().unwrap().remove("kind");
        }
        "report-scope" => q.pending_reports[0]["sharedScope"] = other,
        "report-run" => q.pending_reports[0]["runId"] = json!(Uuid::new_v4()),
        "run-alias" => {
            q.pending_reports[0]["itemId"] = json!(Uuid::new_v4());
            q.pending_reports[0]["executionId"] = json!(Uuid::new_v4());
        }
        "report-item" => q.pending_reports[0]["itemId"] = json!(Uuid::new_v4()),
        "report-owner" => q.pending_reports[0]["executionId"] = json!(Uuid::new_v4()),
        "report-duplicate" => q.pending_reports.push(q.pending_reports[0].clone()),
        "result-duplicate" => q.results.push(q.results[0].clone()),
        "submission-duplicate" => q.submissions.push(q.submissions[0].clone()),
        "index-alias" => {
            let mut alias = q.submissions[0].clone();
            alias["submissionId"] = json!(Uuid::new_v4());
            alias["itemId"] = json!(Uuid::new_v4());
            alias["execution"] = Value::Null;
            q.submissions.push(alias);
        }
        "item" => result["itemId"] = json!(Uuid::new_v4()),
        "run" => result["executionId"] = json!(Uuid::new_v4()),
        "route" => result["chatArea"] = json!("parallel"),
        "generation" => q.submissions[0]["execution"]["generation"] = json!(0),
        "fingerprint" => q.submissions[0]["fingerprint"] = json!("x".repeat(64)),
        "index-scope" => q.submissions[0]["sharedScope"] = other,
        "index-client" => q.submissions[0]["clientSubmission"] = json!(NEW),
        "bad-kind" => q.submissions[0]["kind"] = json!("written"),
        "missing-result" => q.results.clear(),
        "legacy-item" | "legacy-execution" | "legacy-status" => {
            let field = match case {
                "legacy-item" => "itemId",
                "legacy-status" => "status",
                _ => "executionId",
            };
            result.as_object_mut().unwrap().remove(field);
        }
        field => {
            assert!(
                q.submissions[0]
                    .as_object_mut()
                    .unwrap()
                    .remove(field)
                    .is_some()
            );
        }
    }
}

async fn faults(ack: bool, cases: &[&str]) {
    let mut failed = vec![];
    for images in [false, true] {
        let (mut l, saved, source) = settled(images, false).await;
        if ack {
            session(&l)
                .confirm_report(&source.pending_reports[0], None)
                .unwrap();
        }
        let original = session(&l).request_queue().unwrap();
        for &case in cases {
            let mut q = original.clone();
            change(&mut q, case);
            replace(&l, &q);
            if !verdict(&mut l, images, &saved, case, UNKNOWN).await {
                failed.push((images, case));
            }
        }
        replace(&l, &original);
        assert!(verdict(&mut l, images, &saved, "restored", "").await);
    }
    eprintln!(
        "Z62 ack={ack} cases={} incorrect={} GET=0 delta=0",
        cases.len() * 2,
        failed.len()
    );
    assert!(failed.is_empty(), "{failed:?}");
}

#[tokio::test]
async fn z62_explicit_foreign_or_malformed_result_after_ack() {
    faults(
        true,
        &["foreign", "null", "empty", "array", "object", "number"],
    )
    .await;
}

#[tokio::test]
async fn z62_outbox_cannot_contradict_the_result_or_owner() {
    faults(
        false,
        &[
            "foreign",
            "missing-scope",
            "report-scope",
            "report-run",
            "run-alias",
            "report-owner",
            "report-item",
            "report-duplicate",
        ],
    )
    .await;
}

#[tokio::test]
async fn z62_settled_requires_unique_index_item_and_execution() {
    faults(
        true,
        &[
            "result-duplicate",
            "submission-duplicate",
            "index-alias",
            "item",
            "run",
            "route",
            "generation",
            "fingerprint",
            "index-scope",
            "index-client",
            "bad-kind",
        ],
    )
    .await;
}

#[tokio::test]
async fn z62_missing_original_bindings_are_not_a_miss() {
    faults(
        true,
        &[
            "legacy-item",
            "legacy-execution",
            "legacy-status",
            "missing-result",
            "sharedScope",
            "clientSubmission",
            "submissionId",
            "execution",
            "itemId",
            "draftRevision",
            "version",
        ],
    )
    .await;
}

#[tokio::test]
async fn z62_same_client_in_another_scope_is_distinct() {
    let (mut l, original, source) = settled(true, false).await;
    let mut other = l.access();
    other.lease.scope = digest(b"separate-scope");
    let intent = Intent::Submit {
        submission_id: ID.into(),
        draft_revision: 1,
        prompt: "fixture".into(),
    };
    let hashes = [12, 213].map(|n| digest(&jpeg(n)));
    let before = evidence(&l);
    assert!(l.r.shared_read(&l.store, &other, Some(ID)).unwrap() == json!({"receipt": null}));
    assert!(
        l.r.photo_check(&l.store, &other, &intent, &hashes)
            .unwrap()
            .is_none()
    );
    assert!(
        l.r.queued_reports(&l.store, l.target, &other.lease)
            .unwrap()
            .is_empty()
    );
    assert!(before == evidence(&l));
    if source.paused.is_none() {
        l.pause();
    }
    let second = seed(&l.r, &l.store, &other);
    assert!(second["receipt"]["itemId"] != original["receipt"]["itemId"]);
    assert!(l.r.shared_read(&l.store, &other, Some(ID)).unwrap() == second);
    assert!(l.r.shared_read(&l.store, &l.access(), Some(ID)).unwrap() == original);
    let q = session(&l).request_queue().unwrap();
    assert_eq!(
        (
            q.submissions.len(),
            q.results.len(),
            q.pending_reports.len()
        ),
        (2, 1, 1)
    );
    assert_eq!(l.r.control_counts(l.target, None), [1, 2, 0]);
    assert!(q.submissions[0]["submissionId"] != q.submissions[1]["submissionId"]);
    session(&l)
        .confirm_report(&source.pending_reports[0], None)
        .unwrap();
    l.r.change_queue(
        &l.store,
        l.target,
        QueueAction::Remove {
            item_id: serde_json::from_value(second["receipt"]["itemId"].clone()).unwrap(),
            revision: 1,
        },
    )
    .unwrap();
    assert!(verdict(&mut l, true, &original, "same-client", "").await);
}

#[tokio::test]
async fn z62_authoritative_receipt_never_uses_a_pending_afterimage() {
    let (mut l, saved, q) = settled(true, false).await;
    let report = &q.pending_reports[0];
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .confirm_report(report, None)),
        Error::DurabilityUncertain
    );
    assert!(verdict(&mut l, true, &saved, "ack-pending", "").await);
    let exact = session(&l).request_queue().unwrap();
    assert!(
        exact.pending_reports.is_empty()
            && session(&l).report_snapshot().unwrap().pending_reports.len() == 1
    );
    let mut bad = exact.clone();
    change(&mut bad, "foreign");
    replace(&l, &bad);
    assert!(verdict(&mut l, true, &saved, "ack-conflict", UNKNOWN).await);
    replace(&l, &exact);
    session(&l).confirm_report(report, None).unwrap();
    let mut pending = exact;
    pending.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session(&l)
            .save_barrier(&pending)),
        Error::DurabilityUncertain
    );
    assert!(verdict(&mut l, true, &saved, "pending", UNKNOWN).await);
    assert!(session(&l).queue_pending().unwrap());
}

#[tokio::test]
async fn z62_receipt_does_not_depend_on_an_unrelated_outbox_or_display_metadata() {
    let (mut l, saved, source) = settled(true, false).await;
    let mut q = source.clone();
    let mut unrelated = q.pending_reports[0].clone();
    unrelated["executionId"] = json!(Uuid::new_v4());
    unrelated["runId"] = unrelated["executionId"].clone();
    unrelated["itemId"] = json!(Uuid::new_v4());
    unrelated["sharedScope"] = json!(digest(b"different-registration"));
    q.pending_reports.push(unrelated);
    replace(&l, &q);
    assert!(verdict(&mut l, true, &saved, "unrelated", "").await);
    replace(&l, &source);
    session(&l)
        .confirm_report(&source.pending_reports[0], None)
        .unwrap();
    let mut old = session(&l).request_queue().unwrap();
    old.results[0]
        .as_object_mut()
        .unwrap()
        .remove("sharedScope");
    assert!(old.results[0].get("createdAt").is_some());
    replace(&l, &old);
    assert!(verdict(&mut l, true, &saved, "no-scope-after-ack", "").await);
    assert!(
        l.r.queued_reports(&l.store, l.target, &l.access().lease)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn z62_legacy_without_result_scope_can_prove_only_the_submission() {
    for images in [false, true] {
        let (mut l, saved, source) = settled(images, false).await;
        session(&l)
            .confirm_report(&source.pending_reports[0], None)
            .unwrap();
        let mut q = session(&l).request_queue().unwrap();
        change(&mut q, "legacy");
        replace(&l, &q);
        assert!(verdict(&mut l, images, &saved, "legacy", "").await);
        assert!(verdict(&mut l, images, &saved, "legacy-changed", CONFLICT).await);
        assert!(
            l.r.queued_reports(&l.store, l.target, &l.access().lease)
                .unwrap()
                .is_empty()
        );
        assert!(session(&l).queue().unwrap().results == q.results);
    }
}
