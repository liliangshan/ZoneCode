use super::*;
use crate::runtime::shared::Intent;
use crate::storage::tests::inject;

#[test]
fn z20_report_reader_excludes_unconfirmed_success() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Instant::now() + Duration::from_secs(60)));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let access = local_access(t, &proof, &clock);
    let receipt = r
        .shared_send(
            &store,
            &access,
            Uuid::new_v4().to_string(),
            1,
            "hold".into(),
            Origin::Mobile(Photos::default()),
        )
        .unwrap();
    let owner = active(&store, t, &receipt["receipt"]["itemId"]);
    let slot = locked(&r.registry).slots[&key].clone();
    let wake = store.report_changes();
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        let mut area = locked(&slot);
        let result = json!({"type":"result","is_error":false,"subtype":"success","executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
        area.apply(&result).unwrap();
    });
    assert!(locked(&slot).state.recovery_pending);
    assert_eq!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .pending_reports
            .len(),
        1
    );
    assert!(store.pending_reports(key.0, key.1).unwrap().is_empty());
    assert!(!wake.has_changed().unwrap());
    assert_ne!(
        r.retry(&store, &startup, key.0, key.1, t.generation)
            .unwrap()
            .generation,
        t.generation
    );
    assert!(wake.has_changed().unwrap());
    let reports = store.pending_reports(key.0, key.1).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].execution_id, owner.execution_id.to_string());
    r.shutdown();
}

#[test]
fn z21_two_shared_reviews_one_view() {
    reviews(false);
}
#[test]
fn z21_review_after_retry_generation() {
    reviews(true);
}
fn reviews(restart: bool) {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Instant::now() + Duration::from_secs(60)));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let mut t = target(&r, &store, key);
    let mut access = local_access(t, &proof, &clock);
    let session = store.session(key.0, key.1).unwrap();
    let mut items = vec![];
    for _ in 0..2 {
        let receipt = r
            .shared_send(
                &store,
                &access,
                Uuid::new_v4().to_string(),
                1,
                "hold".into(),
                Origin::Mobile(Photos::default()),
            )
            .unwrap();
        items.push(receipt["receipt"]["itemId"].clone());
    }
    let mut owners = vec![];
    for (i, item) in items.iter().enumerate() {
        let owner = active(&store, t, item);
        owners.push(owner);
        let slot = locked(&r.registry).slots[&key].clone();
        inject(
            "main/queue.json",
            if restart {
                Fault::ReplaceTwice
            } else {
                Fault::Replace
            },
            || {
                let mut area = locked(&slot);
                let result = json!({"type":"result","is_error":false,"subtype":"success","executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
                area.apply(&result).unwrap();
            },
        );
        if restart {
            assert!(locked(&slot).state.recovery_pending);
            assert_ne!(
                r.retry(&store, &startup, key.0, key.1, t.generation)
                    .unwrap()
                    .generation,
                t.generation
            );
            t = target(&r, &store, key);
            access = local_access(t, &proof, &clock);
        }
        let q = session.queue().unwrap();
        assert_eq!(q.items[0]["state"], "unknown");
        let queue_version = q.version;
        let item_revision = q.items[0]["revision"].as_u64().unwrap();
        let item_id = q.head.unwrap();
        let review_id = owner.execution_id;
        let action = if i == 0 {
            Intent::ReviewResume {
                queue_version,
                item_revision,
                item_id,
                review_id,
            }
        } else {
            Intent::ReviewStop {
                queue_version,
                item_revision,
                item_id,
                review_id,
            }
        };
        r.shared_change(&store, &access, action).unwrap();
        assert_eq!(
            r.change_queue(
                &store,
                t,
                QueueAction::Review {
                    execution_id: review_id,
                    version: queue_version,
                    keep_paused: i == 0
                }
            )
            .err(),
            Some(if i == 0 {
                crate::storage::Error::ProjectBusy
            } else {
                crate::storage::Error::StaleRevision
            })
        );
    }
    let q = session.queue().unwrap();
    assert!(q.items.is_empty());
    assert_eq!(q.results.len(), 2);
    assert_eq!(q.pending_reports.len(), 2);
    assert!(
        q.pending_reports
            .iter()
            .all(|report| report.get("reviewDecisions").is_none()
                && report.get("reviewDecision").is_none())
    );
    assert!(q.results.iter().all(|v| v["reviewed"] == true));
    let s = locked(&locked(&r.registry).slots[&key]).state.clone();
    assert!(
        s.execution_ready
            && s.execution.is_none()
            && !s.recovery_pending
            && s.queue_version == q.version
    );
    let view = json!(startup.view(&store, key.0, key.1).unwrap());
    let d = &view["reviewDecision"];
    assert_eq!(d["version"], q.version);
    assert_eq!(d["generation"], owners[1].generation);
    let list = view["reviewDecisions"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    let mut compatible = list[1].clone();
    assert!(
        compatible
            .as_object_mut()
            .unwrap()
            .remove("submissionId")
            .is_some()
    );
    assert_eq!(&compatible, d);
    for (i, o) in owners.iter().enumerate() {
        assert_eq!(list[i]["executionId"], json!(o.execution_id));
        assert_eq!(list[i]["generation"], o.generation);
    }
    assert!(list[0]["version"].as_u64() < list[1]["version"].as_u64());
    r.shutdown();
    let cold = store.recover_open().unwrap();
    assert_eq!(
        json!(cold.view(&store, key.0, key.1).unwrap())["reviewDecisions"],
        view["reviewDecisions"]
    );
}
