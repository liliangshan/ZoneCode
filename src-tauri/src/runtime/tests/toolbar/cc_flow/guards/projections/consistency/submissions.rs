//! A submission's receipt, its admission and its durable disposition are independent facts.
use super::*;
use crate::storage::tests::{Fault, failing, inject};

mod peer;

fn fresh(test: impl FnOnce(&Store, &Startup, &Runtimes, Key, QueueTarget, &Path)) {
    let (dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let path = dir
        .path()
        .join("data/sessions")
        .join(key.0.to_string())
        .join("main/queue.json");
    test(&store, &startup, &r, key, t, &path);
    r.shutdown();
}
fn one_frame(store: &Store, key: Key) {
    let end = Instant::now() + Duration::from_secs(4);
    while frame_count(store, key) == 0 {
        assert!(Instant::now() < end);
        thread::yield_now();
    }
    assert_eq!(frame_count(store, key), 1);
}
#[test]
fn z25_lost_append_witness_cannot_authorize_a_different_waiting_queue() {
    fresh(|store, startup, r, key, t, path| {
        let s = store.session(key.0, key.1).unwrap();
        assert_eq!(
            failing("main/queue.json", Fault::QueueSyncTwice, || r
                .submit_text(store, input(store, t, "hold"))),
            Error::DurabilityUncertain
        );
        // An unrelated confirmation is not the append writer's proof.
        let saved = s.queue().unwrap();
        s.confirm_queue(&saved).unwrap();
        let mut changed = json!(saved);
        changed["submissions"][0]["draftRevision"] = json!(71);
        let prior = serde_json::to_vec(&changed).unwrap();
        fs::write(path, &prior).unwrap();
        let held = r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        assert!(held.recovery_pending && held.generation == t.generation);
        assert!(prior == fs::read(path).unwrap());
        assert_eq!(frame_count(store, key), 0);
    });
}
#[test]
fn z25_lost_claim_witness_blocks_retry() {
    for settlement in [false, true] {
        fresh(|store, startup, r, key, t, path| {
            let s = store.session(key.0, key.1).unwrap();
            let _ = failing("main/queue.json", Fault::QueueSyncTwice, || {
                r.submit_text(store, input(store, t, "/cost"))
            });
            if settlement {
                inject("main/queue.json", Fault::QueueSyncTwice, || {
                    let _ = r.retry(store, startup, key.0, key.1, t.generation);
                });
            }
            s.confirm_queue(&s.queue().unwrap()).unwrap();
            let prior = fs::read(path).unwrap();
            let held = r.retry(store, startup, key.0, key.1, t.generation).unwrap();
            assert!(held.recovery_pending && held.generation == t.generation);
            assert!(prior == fs::read(path).unwrap());
            assert_eq!(frame_count(store, key), 0);
        });
    }
}
#[test]
fn z26_saved_but_never_admitted_requires_review() {
    fresh(|store, _, r, key, t, _| {
        let req = input(store, t, "hold");
        let id = req.submission_id;
        let err = failing("main/queue.json", Fault::ReadAfterClaim, || {
            r.submit_text(store, req)
        });
        assert_eq!(err, Error::DurabilityUncertain);
        let status = || json!(r.submission_status(store, t, id).unwrap().unwrap());
        let held = status();
        assert_eq!(held["kind"], "saved");
        assert_eq!(held["disposition"], "unknown");
        let execution_id =
            serde_json::from_value(held["execution"]["executionId"].clone()).unwrap();
        let version = held["observedVersion"].as_u64().unwrap();
        r.change_queue(
            store,
            t,
            QueueAction::Review {
                version,
                execution_id,
                keep_paused: true,
            },
        )
        .unwrap();
        assert_eq!(status()["disposition"], "reviewed");
        assert_eq!(frame_count(store, key), 0);
    });
}
#[test]
fn z26_pause_clear_or_explicit_resume() {
    for flow in [false, true] {
        fresh(|store, startup, r, key, t, _| {
            let mut request = input(
                store,
                t,
                if flow {
                    "@llsccai-task fixture"
                } else {
                    "hold"
                },
            );
            request.workflow = flow;
            let id = request.submission_id;
            let err = failing("main/queue.json", Fault::QueueSyncTwice, || {
                r.submit_text(store, request)
            });
            assert_eq!(err, Error::DurabilityUncertain);
            r.retry(store, startup, key.0, key.1, t.generation).unwrap();
            let next = target(r, store, key);
            let status = || json!(r.submission_status(store, next, id).unwrap().unwrap());
            let held = status();
            assert_eq!(held["disposition"], "waiting");
            let version = held["observedVersion"].as_u64().unwrap();
            let item_id = serde_json::from_value(held["itemId"].clone()).unwrap();
            assert_eq!(frame_count(store, key), 0);
            let action = if flow {
                QueueAction::ClearFlow {
                    version,
                    item_id,
                    revision: 1,
                }
            } else {
                QueueAction::Resume { version }
            };
            r.change_queue(store, next, action).unwrap();
            if flow {
                assert_eq!(status()["disposition"], "cleared");
                assert_eq!(frame_count(store, key), 0);
            } else {
                one_frame(store, key);
                let active = status();
                assert_eq!(active["disposition"], "active");
                assert_eq!(active["generation"], t.generation);
                assert_eq!(active["execution"]["generation"], next.generation);
            }
        });
    }
}
#[test]
fn rh3_absent_submission_excludes_orphan_and_pending_writes() {
    fresh(|store, startup, r, key, t, path| {
        let s = store.session(key.0, key.1).unwrap();
        let request = input(store, t, "hold");
        let id = request.submission_id;
        let absent = Uuid::new_v4();
        let _ = failing("main/queue.json", Fault::QueueSyncTwice, || {
            r.submit_text(store, request)
        });
        assert!(r.submission_status(store, t, absent).is_err());
        r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        let next = target(r, store, key);
        assert!(r.submission_status(store, t, absent).is_err());
        let query = |id| r.submission_status(store, next, id);
        let _ = failing("main/queue.json", Fault::Read, || query(absent));
        assert!(query(absent).unwrap().is_none());
        assert!(query(id).unwrap().is_some());
        // Only the native reader sees submissionId on a live queue row. A
        // missing index cannot turn a still-present row into a negative reply.
        let mut q = s.queue().unwrap();
        q.submissions.clear();
        let bytes = serde_json::to_vec(&q).unwrap();
        fs::write(path, &bytes).unwrap();
        assert!(query(id).is_err(), "orphan was reported absent");
        assert!(fs::read(path).unwrap() == bytes);
        assert_eq!(frame_count(store, key), 0);
    });
}
#[test]
fn z26_waiting_removal_proof() {
    fresh(|store, startup, r, key, t, path| {
        let s = store.session(key.0, key.1).unwrap();
        let request = input(store, t, "hold");
        let id = request.submission_id;
        let _ = failing("main/queue.json", Fault::QueueSyncTwice, || {
            r.submit_text(store, request)
        });
        assert!(r.submission_status(store, t, id).is_err());
        r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        assert!(r.submission_status(store, t, id).is_err());
        let next = target(r, store, key);
        let status = || json!(r.submission_status(store, next, id).unwrap().unwrap());
        assert_eq!(status()["disposition"], "waiting");
        assert_eq!(status()["generation"], t.generation);
        let t = next;
        let row = s.queue().unwrap();
        let item_id = serde_json::from_value(row.items[0]["itemId"].clone()).unwrap();
        r.change_queue(
            store,
            t,
            QueueAction::Remove {
                item_id,
                revision: 1,
            },
        )
        .unwrap();
        let q = s.queue().unwrap();
        assert!(q.items.is_empty());
        let proof = &q.submissions[0]["removed"];
        assert_eq!(proof["format"], 1);
        assert_eq!(proof["version"], q.version);
        assert_eq!(proof["revision"], 1);
        assert_eq!(proof["submissionId"], row.items[0]["submissionId"]);
        assert_eq!(proof["itemId"], json!(item_id));
        let original = fs::read(path).unwrap();
        // The previous queue schema stored opaque submission objects. The old
        // receipt reader ignores disposition data; a round trip must retain it.
        let rollback: Queue = serde_json::from_slice(&original).unwrap();
        let old_receipt: crate::runtime::SubmissionReceipt =
            serde_json::from_value(rollback.submissions[0].clone()).unwrap();
        assert_eq!(old_receipt.submission_id, id);
        assert_eq!(old_receipt.item_id, item_id);
        assert!(old_receipt.execution.is_none());
        let restored: Queue =
            serde_json::from_slice(&serde_json::to_vec(&rollback).unwrap()).unwrap();
        restored.check_removals().unwrap();
        assert_eq!(&restored.submissions[0]["removed"], proof);
        assert_eq!(status()["disposition"], "removed");
        assert_eq!(status()["observedVersion"], q.version);
        assert!(fs::read(path).unwrap() == original);
        let mut bad: Value = serde_json::from_slice(&original).unwrap();
        let d = bad["submissions"][0]
            .as_object_mut()
            .unwrap()
            .remove("removed")
            .unwrap();
        fs::write(path, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert_eq!(status()["disposition"], "unresolved");
        bad["submissions"][0]["removed"] = d;
        bad["submissions"][0]["removed"]["format"] = json!(99);
        let bytes = serde_json::to_vec(&bad).unwrap();
        fs::write(path, &bytes).unwrap();
        assert!(r.submit_text(store, input(store, t, "hold")).is_err());
        assert!(fs::read(path).unwrap() == bytes);
        assert_eq!(frame_count(store, key), 0);
    });
}
#[test]
fn z25_append_confirm_then_pause_conflict() {
    fresh(|store, startup, r, key, t, path| {
        let _ = failing("main/queue.json", Fault::QueueSyncTwice, || {
            r.submit_text(store, input(store, t, "hold"))
        });
        inject("main/queue.json", Fault::Replace, || {
            assert_eq!(
                r.retry(store, startup, key.0, key.1, t.generation)
                    .unwrap()
                    .generation,
                t.generation
            );
        });
        let bytes = fs::read(path).unwrap();
        let mut q: Value = serde_json::from_slice(&bytes).unwrap();
        q["submissions"][0]["draftRevision"] = json!(51);
        let bad = serde_json::to_vec(&q).unwrap();
        fs::write(path, &bad).unwrap();
        assert_eq!(
            r.retry(store, startup, key.0, key.1, t.generation)
                .unwrap()
                .generation,
            t.generation
        );
        assert!(bad == fs::read(path).unwrap());
        fs::write(path, bytes).unwrap();
        assert_ne!(
            r.retry(store, startup, key.0, key.1, t.generation)
                .unwrap()
                .generation,
            t.generation
        );
        assert_eq!(
            store
                .session(key.0, key.1)
                .unwrap()
                .queue()
                .unwrap()
                .paused
                .as_deref(),
            Some("manual")
        );
        assert_eq!(frame_count(store, key), 0);
    });
}
#[test]
fn z25_cold_unconfirmed_claim_or_settlement() {
    for settle in [false, true] {
        let (dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let t = target(&r, &store, key);
        let _ = failing("main/queue.json", Fault::DirectoryAfterSave, || {
            r.submit_text(&store, input(&store, t, "hold"))
        });
        if settle {
            inject("main/queue.json", Fault::QueueSyncTwice, || {
                let _ = r.retry(&store, &startup, key.0, key.1, t.generation);
            });
        }
        let before = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert!(
            store
                .session(key.0, key.1)
                .unwrap()
                .queue_pending()
                .unwrap()
        );
        r.shutdown();
        drop((r, startup, store));
        let deadline = Instant::now() + Duration::from_secs(3);
        let store = loop {
            match Store::open(&dir.path().join("data")) {
                Err(Error::InUse) if Instant::now() < deadline => thread::yield_now(),
                other => break other.unwrap(),
            }
        };
        let startup = store.recover_open().unwrap();
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let _ = target(&r, &store, key);
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert_eq!(q.items[0]["state"], "unknown");
        assert!(q.paused.is_some());
        assert_eq!(q.items[0]["executionId"], before.items[0]["executionId"]);
        assert_eq!(q.pending_reports.len(), before.pending_reports.len());
        assert!(q.results.is_empty());
        r.shutdown();
        assert_eq!(frame_count(&store, key), 0);
    }
}
// Keep the real file and the pipe stable while a reader sees a contradictory
// snapshot. A repeated submit with the same identity must not bypass that reader.
fn reject_snapshot(
    r: &Runtimes,
    store: &Store,
    path: &Path,
    t: QueueTarget,
    request: &TextSubmission,
    bad: &Queue,
    case: &str,
) {
    let bytes = serde_json::to_vec(bad).unwrap();
    fs::write(path, &bytes).unwrap();
    assert!(
        r.submission_status(store, t, request.submission_id)
            .is_err(),
        "status accepted {case}"
    );
    assert!(
        r.lookup_submission(store, t, request.submission_id)
            .is_err(),
        "receipt accepted {case}"
    );
    assert_eq!(
        r.submit_text(store, request.clone()).err(),
        Some(Error::DurabilityUncertain),
        "retry did not preserve uncertainty: {case}"
    );
    assert!(fs::read(path).unwrap() == bytes);
}

#[test]
fn rm5_live_head_and_waiting_tail() {
    fresh(|store, _, r, key, t, path| {
        let a = input(store, t, "hold");
        let first = r.submit_text(store, a.clone()).unwrap();
        wait_queue(store, key, |q| q.items[0]["phase"] == "written");
        one_frame(store, key);
        let b = input(store, t, "tail");
        let tail = r.submit_text(store, b.clone()).unwrap();
        assert!(tail.execution.is_none());
        let status = |id| json!(r.submission_status(store, t, id).unwrap().unwrap());
        assert_eq!(status(a.submission_id)["disposition"], "active");
        assert_eq!(status(b.submission_id)["disposition"], "waiting");
        assert_eq!(r.submit_text(store, b.clone()).unwrap(), tail);
        let original = fs::read(path).unwrap();
        let q: Queue = serde_json::from_slice(&original).unwrap();
        for case in [
            "swapped",
            "foreign head",
            "no head",
            "execution",
            "phase",
            "revision",
            "duplicate item",
            "duplicate submission",
            "second owner",
            "second execution",
            "foreign row",
        ] {
            let mut bad = q.clone();
            match case {
                "swapped" => bad.items.swap(0, 1),
                "foreign head" => bad.head = Some(tail.item_id),
                "no head" => bad.head = None,
                "execution" => bad.items[0]["executionId"] = json!(Uuid::new_v4()),
                "phase" => bad.items[0]["phase"] = json!("claimed"),
                "revision" => bad.items[0]["claimedRevision"] = json!(2),
                "duplicate item" => bad.items.push(q.items[0].clone()),
                "duplicate submission" => bad.submissions.push(q.submissions[0].clone()),
                "second owner" => {
                    bad.submissions[1]["execution"] = q.submissions[0]["execution"].clone()
                }
                "second execution" => {
                    bad.items[1]["executionId"] = q.items[0]["executionId"].clone()
                }
                "foreign row" => bad.items[0]["submissionId"] = json!(Uuid::new_v4()),
                _ => unreachable!(),
            }
            reject_snapshot(r, store, path, t, &a, &bad, case);
        }
        for case in ["missing head", "second claim", "future generation"] {
            let mut bad = q.clone();
            match case {
                "missing head" => bad.head = None,
                "second claim" => {
                    bad.items[1]["state"] = json!("running");
                    bad.items[1]["phase"] = json!("written");
                    bad.items[1]["claimedRevision"] = json!(1);
                    bad.items[1]["executionId"] = json!(Uuid::new_v4());
                    bad.submissions[1]["execution"] = q.submissions[0]["execution"].clone();
                    bad.submissions[1]["execution"]["executionId"] =
                        bad.items[1]["executionId"].clone();
                }
                "future generation" => {
                    bad.submissions[0]["execution"]["generation"] = json!(t.generation + 1)
                }
                _ => unreachable!(),
            }
            let request = if case == "missing head" { &b } else { &a };
            reject_snapshot(r, store, path, t, request, &bad, case);
            if case != "future generation" {
                let bytes = fs::read(path).unwrap();
                assert!(r.submit_text(store, input(store, t, "another")).is_err());
                assert!(fs::read(path).unwrap() == bytes);
            }
        }
        let mut orphan = q.clone();
        orphan.submissions.remove(0);
        let bytes = serde_json::to_vec(&orphan).unwrap();
        fs::write(path, &bytes).unwrap();
        assert_eq!(
            r.submit_text(store, a.clone()).err(),
            Some(Error::DurabilityUncertain)
        );
        assert!(fs::read(path).unwrap() == bytes);
        fs::write(path, original).unwrap();
        assert_eq!(r.submit_text(store, a).unwrap(), first);
        assert_eq!(frame_count(store, key), 1);
    });
}

#[test]
fn rm5_waiting_and_editing_never_own_a_claim() {
    fresh(|store, _, r, key, t, path| {
        let s = store.session(key.0, key.1).unwrap();
        let version = s.queue().unwrap().version;
        r.change_queue(store, t, QueueAction::Pause { version })
            .unwrap();
        let req = input(store, t, "hold");
        let receipt = r.submit_text(store, req.clone()).unwrap();
        let item_id = receipt.item_id;
        for editing in [false, true] {
            if editing {
                r.change_queue(
                    store,
                    t,
                    QueueAction::Begin {
                        item_id,
                        revision: 1,
                        editor_id: Uuid::new_v4(),
                    },
                )
                .unwrap();
            }
            let status = r
                .submission_status(store, t, req.submission_id)
                .unwrap()
                .unwrap();
            assert_eq!(json!(status)["disposition"], "waiting");
            let original = fs::read(path).unwrap();
            let q: Queue = serde_json::from_slice(&original).unwrap();
            for case in ["occupied", "dangling", "phase", "claim", "result"] {
                let mut bad = q.clone();
                match case {
                    "occupied" => bad.head = Some(item_id),
                    "dangling" => bad.head = Some(Uuid::new_v4()),
                    "phase" => bad.items[0]["phase"] = json!("claimed"),
                    "claim" => bad.items[0]["claimedRevision"] = json!(1),
                    "result" => bad.results.push(
                        json!({"itemId":item_id,"executionId":Uuid::new_v4(),"status":"failed"}),
                    ),
                    _ => unreachable!(),
                }
                reject_snapshot(r, store, path, t, &req, &bad, case);
            }
            fs::write(path, original).unwrap();
        }
        assert_eq!(frame_count(store, key), 0);
    });
}

#[test]
fn rm5_active_and_unknown_result_conflicts() {
    for unknown in [false, true] {
        fresh(|store, _, r, key, t, path| {
            let req = input(store, t, "hold");
            if unknown {
                assert_eq!(
                    failing("main/queue.json", Fault::ReadAfterClaim, || r
                        .submit_text(store, req.clone())),
                    Error::DurabilityUncertain
                );
            } else {
                r.submit_text(store, req.clone()).unwrap();
                wait_queue(store, key, |q| q.items[0]["phase"] == "written");
                one_frame(store, key);
            }
            let original = fs::read(path).unwrap();
            let q: Queue = serde_json::from_slice(&original).unwrap();
            let id = &q.items[0]["executionId"];
            let result = json!({"itemId":q.head,"executionId":id,"status":"succeeded"});
            for case in [
                "terminal",
                "item only",
                "execution only",
                "local unknown",
                "duplicate",
                "foreign first",
            ] {
                let mut bad = q.clone();
                bad.results.push(result.clone());
                match case {
                    "terminal" => (),
                    "item only" => bad.results[0]["executionId"] = json!(Uuid::new_v4()),
                    "execution only" => bad.results[0]["itemId"] = json!(Uuid::new_v4()),
                    "local unknown" => {
                        bad.results[0]["status"] = json!("unknown");
                        bad.results[0]["reviewed"] = json!(false);
                    }
                    "duplicate" => bad.results.push(result.clone()),
                    "foreign first" => {
                        bad.results.clear();
                        bad.items
                            .insert(0, json!({"itemId":Uuid::new_v4(),"state":"waiting"}));
                    }
                    _ => unreachable!(),
                }
                reject_snapshot(r, store, path, t, &req, &bad, case);
            }
            if unknown {
                // A single, scoped unreviewed notification is not a settlement.
                let mut shared = q.clone();
                shared.items[0]["sharedScope"] = json!("fixture");
                shared.submissions[0]["sharedScope"] = json!("fixture");
                assert!(
                    shared
                        .record_shared(serde_json::from_value(id.clone()).unwrap(), "unknown")
                        .unwrap()
                );
                shared.pending_reports.clear();
                fs::write(path, serde_json::to_vec(&shared).unwrap()).unwrap();
                let check = r
                    .submission_status(store, t, req.submission_id)
                    .unwrap()
                    .unwrap();
                assert_eq!(json!(check)["disposition"], "unknown");
                for case in ["reviewed", "scope", "duplicate"] {
                    let mut bad = shared.clone();
                    match case {
                        "reviewed" => bad.results[0]["reviewed"] = json!(true),
                        "scope" => bad.results[0]["sharedScope"] = json!("other"),
                        "duplicate" => bad.results.push(shared.results[0].clone()),
                        _ => unreachable!(),
                    }
                    reject_snapshot(r, store, path, t, &req, &bad, case);
                }
            }
            fs::write(path, original).unwrap();
            assert_eq!(frame_count(store, key), usize::from(!unknown));
        });
    }
}

#[test]
fn rm5_terminal_requires_one_retired_owner() {
    fresh(|store, _, r, key, t, path| {
        let req = input(store, t, "B");
        let receipt = r.submit_text(store, req.clone()).unwrap();
        let q = wait_queue(store, key, |q| q.results.len() == 1 && q.items.is_empty());
        let status = r
            .submission_status(store, t, req.submission_id)
            .unwrap()
            .unwrap();
        assert_eq!(json!(status)["disposition"], "settled");
        for case in ["dangling", "duplicate", "foreign execution", "foreign item"] {
            let mut bad = q.clone();
            match case {
                "dangling" => bad.head = Some(receipt.item_id),
                "duplicate" => bad.results.push(q.results[0].clone()),
                "foreign execution" => bad.results[0]["executionId"] = json!(Uuid::new_v4()),
                "foreign item" => bad.results[0]["itemId"] = json!(Uuid::new_v4()),
                _ => unreachable!(),
            }
            reject_snapshot(r, store, path, t, &req, &bad, case);
        }
        fs::write(path, serde_json::to_vec(&q).unwrap()).unwrap();
        assert_eq!(r.submit_text(store, req).unwrap(), receipt);
        assert_eq!(frame_count(store, key), 1);
    });
}

#[test]
fn rm5_final_waiting_is_the_original_first_row() {
    for fault in [
        Fault::FinalForeignFirst,
        Fault::FinalConflictingHead,
        Fault::FinalResultConflict,
    ] {
        fresh(|store, _, r, key, t, _| {
            // Defer the first dispatch without publishing a claim.
            locked(&locked(&r.registry).slots[&key]).flow_closing = true;
            let req = input(store, t, "hold");
            let err = failing("main/queue.json", fault, || {
                r.submit_text(store, req.clone())
            });
            assert_eq!(err, Error::DurabilityUncertain);
            let status = r
                .submission_status(store, t, req.submission_id)
                .unwrap()
                .unwrap();
            assert_eq!(json!(status)["disposition"], "waiting");
            assert!(r.submit_text(store, req).unwrap().execution.is_none());
            assert_eq!(frame_count(store, key), 0);
        });
    }
}

#[tokio::test]
async fn rm5_written_command_checks_the_post_flush_snapshot() {
    let (dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let path = dir
        .path()
        .join(format!("data/sessions/{}/main/queue.json", key.0));
    let s = store.session(key.0, key.1).unwrap();
    let mut req = input(&store, t, "/compact");
    req.draft_revision = s
        .save_draft(s.draft().unwrap().revision, req.text.clone(), vec![])
        .unwrap();
    fs::write(profile(&store, key).join("hold-compact"), []).unwrap();
    let (open, gate) = std::sync::mpsc::channel();
    locked(&locked(&r.registry).slots[&key]).write_gate = Some(gate);
    // Poll up to the writer subscription. Do not poll the reply again until
    // the real writer has flushed and we have staged the conflicting read.
    let mut send = std::pin::pin!(r.submit_confirmed(&store, req.clone()));
    tokio::select! {
        biased;
        _ = &mut send => panic!("acknowledged before flush"),
        _ = std::future::ready(()) => (),
    }
    assert_eq!(s.queue().unwrap().submissions[0]["kind"], "claimed");
    open.send(()).unwrap();
    let mut q = wait_queue(&store, key, |q| q.submissions[0]["kind"] == "written");
    one_frame(&store, key);
    let original = fs::read(&path).unwrap();
    q.results
        .push(json!({"itemId":q.head,"executionId":q.items[0]["executionId"],"status":"failed"}));
    let bytes = serde_json::to_vec(&q).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(send.await.err(), Some(Error::DurabilityUncertain));
    reject_snapshot(&r, &store, &path, t, &req, &q, "post-flush conflict");
    assert!(fs::read(&path).unwrap() == bytes);
    assert_eq!(s.draft().unwrap().revision, req.draft_revision);
    assert!(s.draft().unwrap().text == req.text);
    fs::write(&path, original).unwrap();
    let saved = r.submit_confirmed(&store, req).await.unwrap();
    assert_eq!(saved.kind, ReceiptKind::Written);
    assert_eq!(frame_count(&store, key), 1);
    r.shutdown();
}

#[test]
fn z24_post_admission_receipt() {
    for fault in [
        Fault::FinalOwnerChanged,
        Fault::FinalOwnerMissing,
        Fault::FinalRead,
        Fault::FinalMissing,
        Fault::FinalDuplicate,
        Fault::FinalMalformed,
        Fault::FinalConflictingHead,
        Fault::FinalForeignFirst,
        Fault::FinalResultConflict,
        Fault::FinalDuplicateItem,
    ] {
        for text in ["hold", "/cost"] {
            fresh(|store, _, r, key, t, _| {
                let request = input(store, t, text);
                let err = failing("main/queue.json", fault, || {
                    r.submit_text(store, request.clone())
                });
                one_frame(store, key);
                let saved = r
                    .lookup_submission(store, t, request.submission_id)
                    .unwrap()
                    .unwrap();
                assert!(saved.execution.is_some());
                assert_eq!(err, Error::DurabilityUncertain);
                assert_eq!(r.submit_text(store, request).unwrap(), saved);
                assert_eq!(
                    store
                        .session(key.0, key.1)
                        .unwrap()
                        .queue()
                        .unwrap()
                        .submissions
                        .len(),
                    1
                );
                assert_eq!(frame_count(store, key), 1);
            });
        }
    }
}
#[test]
fn z24_command_unadmitted() {
    fresh(|store, startup, r, key, t, _| {
        let s = store.session(key.0, key.1).unwrap();
        assert_eq!(
            failing("main/queue.json", Fault::Replace, || r
                .submit_text(store, input(store, t, "/cost"))),
            Error::Io
        );
        assert!(s.queue().unwrap().submissions.is_empty());
        let err = failing("main/queue.json", Fault::ReadTwiceAfterSave, || {
            r.submit_text(store, input(store, t, "/cost"))
        });
        let claim = s.queue().unwrap();
        assert_eq!(claim.items[0]["phase"], "claimed");
        let state = r
            .states()
            .into_iter()
            .find(|v| v.project_id == key.0 && v.chat_area == key.1)
            .unwrap();
        assert!(state.recovery_pending && state.failure.is_some());
        assert!(!s.queue_pending().unwrap());
        assert_eq!(err, Error::DurabilityUncertain);
        let next = r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        assert_ne!(next.generation, t.generation);
        let held = s.queue().unwrap();
        assert_eq!(held.version, claim.version + 1);
        assert_eq!(held.items[0]["state"], "unknown");
        assert_eq!(held.submissions[0]["kind"], "claimed");
        let t2 = target(r, store, key);
        let id = serde_json::from_value(held.submissions[0]["submissionId"].clone()).unwrap();
        let status = || json!(r.submission_status(store, t2, id).unwrap().unwrap());
        assert_eq!(status()["disposition"], "unknown");
        r.change_queue(
            store,
            t2,
            QueueAction::Review {
                version: held.version,
                execution_id: serde_json::from_value(held.items[0]["executionId"].clone()).unwrap(),
                keep_paused: false,
            },
        )
        .unwrap();
        assert!(s.queue().unwrap().items.is_empty());
        assert_eq!(status()["disposition"], "reviewed");
        assert_eq!(status()["kind"], "claimed");
        assert_eq!(frame_count(store, key), 0);
    });
}
fn conflicts(
    store: &Store,
    startup: &Startup,
    r: &Runtimes,
    key: Key,
    t: QueueTarget,
    path: &Path,
) {
    let bytes = fs::read(path).unwrap();
    let q: Value = serde_json::from_slice(&bytes).unwrap();
    let session = store.session(key.0, key.1).unwrap();
    let pending = session.queue_pending().unwrap();
    for field in [
        "submissionId",
        "text",
        "attachments",
        "revision",
        "projectId",
        "queueId",
        "chatArea",
        "itemId",
        "executionId",
        "generation",
        "draftRevision",
        "results",
        "tail",
        "duplicate",
        "old",
        "new",
    ] {
        let mut bad = q.clone();
        let id = json!(uuid::Uuid::new_v4());
        match field {
            "submissionId" => {
                bad["items"][0][field] = id.clone();
                bad["submissions"][0][field] = id;
            }
            "text" => bad["items"][0][field] = json!("other"),
            "chatArea" => bad["items"][0][field] = json!("parallel"),
            "attachments" => bad["items"][0][field] = json!([{}]),
            "revision" => bad["items"][0][field] = json!(9),
            "generation" | "draftRevision" => bad["submissions"][0][field] = json!(90),
            "results" => bad[field] = json!([{"executionId":id}]),
            "tail" => bad["items"]
                .as_array_mut()
                .unwrap()
                .push(json!({"itemId":id})),
            "duplicate" => bad["submissions"]
                .as_array_mut()
                .unwrap()
                .push(q["submissions"][0].clone()),
            "old" => bad["version"] = json!(q["version"].as_u64().unwrap() - 1),
            "new" => bad["version"] = json!(q["version"].as_u64().unwrap() + 1),
            _ => bad["items"][0][field] = id,
        }
        let edited = serde_json::to_vec(&bad).unwrap();
        fs::write(path, &edited).unwrap();
        let next = r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        assert_eq!(next.generation, t.generation, "{field}");
        assert!(next.recovery_pending && next.failure.is_some());
        assert_eq!(session.queue_pending().unwrap(), pending);
        assert!(fs::read(path).unwrap() == edited);
    }
    fs::write(path, bytes).unwrap();
}
#[test]
fn z25_first_claim_baseline() {
    fresh(|store, startup, r, key, t, path| {
        let s = store.session(key.0, key.1).unwrap();
        let v = s.queue().unwrap().version;
        assert_eq!(
            failing("main/queue.json", Fault::DirectoryAfterSave, || r
                .submit_text(store, input(store, t, "hold"))),
            Error::DurabilityUncertain
        );
        let view = startup.view(store, key.0, key.1).unwrap();
        assert!(view.queue_pending);
        assert_eq!(view.queue.version, v + 1);
        assert_eq!(view.queue.items[0].state, "waiting");
        assert!(view.queue.items[0].execution_id.is_none());
        conflicts(store, startup, r, key, t, path);
        assert_ne!(
            r.retry(store, startup, key.0, key.1, t.generation)
                .unwrap()
                .generation,
            t.generation
        );
        assert_eq!(s.queue().unwrap().items[0]["state"], "unknown");
        assert_eq!(frame_count(store, key), 0);
    });
}
#[test]
fn z25_claim_and_settlement_identity() {
    for (text, fault) in [
        ("/cost", Fault::QueueSyncTwice),
        ("hold", Fault::DirectoryAfterSave),
        ("/cost", Fault::ReadTwiceAfterSave),
    ] {
        fresh(|store, startup, r, key, t, path| {
            let s = store.session(key.0, key.1).unwrap();
            let _ = failing("main/queue.json", fault, || {
                r.submit_text(store, input(store, t, text))
            });
            let notices = store.activity.subscribe();
            store.activity.configure(true, true, true);
            let wake = store.report_changes();
            let c = s.queue().unwrap().version;
            for (fault, version) in [(Fault::Replace, c), (Fault::QueueSyncTwice, c + 1)] {
                inject("main/queue.json", fault, || {
                    assert_eq!(
                        r.retry(store, startup, key.0, key.1, t.generation)
                            .unwrap()
                            .generation,
                        t.generation
                    );
                });
                assert_eq!(s.queue().unwrap().version, version);
                assert_eq!(s.queue_pending().unwrap(), version == c + 1);
                conflicts(store, startup, r, key, t, path);
                assert!(notices.try_recv().is_err() && !wake.has_changed().unwrap());
            }
            let g = r
                .retry(store, startup, key.0, key.1, t.generation)
                .unwrap()
                .generation;
            assert_ne!(g, t.generation);
            assert_eq!(
                r.retry(store, startup, key.0, key.1, g).unwrap().generation,
                g
            );
            let q = s.queue().unwrap();
            assert_eq!(q.version, c + 1);
            assert_eq!(q.items[0]["state"], "unknown");
            assert!(q.results.is_empty() && !s.queue_pending().unwrap());
            assert!(q.pending_reports.is_empty() && !wake.has_changed().unwrap());
            assert!(notices.try_iter().count() <= 1);
            assert_eq!(frame_count(store, key), 0);
        });
    }
}
