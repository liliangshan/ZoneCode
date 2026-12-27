//! One confirmed submission, three receipt entry points. No live service or stored payload logs.
use super::*;
use crate::runtime::{FileInput, shared::Intent};

fn submit(images: bool) -> Value {
    let mut op = upload(ID);
    if !images {
        op.as_object_mut().unwrap().remove("images");
    }
    op
}

pub(super) fn resources(l: &Lab) -> usize {
    let dir = l
        ._root
        .path()
        .join("data/sessions")
        .join(l.target.project_id.to_string())
        .join("main/attachments");
    std::fs::read_dir(dir).unwrap().fold(0, |n, file| {
        assert!(file.unwrap().file_type().unwrap().is_file());
        n + 1
    })
}

// Start at the actual queue.request adapter, including the pre-download decision.
async fn submitted(images: bool) -> (Lab, Value) {
    let mut l = Lab::new().await;
    l.pause();
    let version = l.version();
    let (reply, gets) = request(&mut l, submit(images), Gate::Serve).await;
    assert_eq!(
        (reply["code"].as_str(), gets),
        (Some(""), if images { 2 } else { 0 })
    );
    let q = session(&l).request_queue().unwrap();
    assert_eq!(
        (q.submissions.len(), q.items.len(), q.version),
        (1, 1, version + 1)
    );
    let a = l.access();
    assert!(q.submissions[0]["submissionId"] == json!(native_id(&a, ID)));
    assert!(
        q.submissions[0]["sharedScope"] == a.lease.scope
            && q.items[0]["sharedScope"] == a.lease.scope
    );
    let expected = json!({"receipt":{"submissionId":ID,"draftRevision":1,"itemId":q.items[0]["itemId"],"queueVersion":q.version}});
    assert!(reply["queue"] == expected);
    assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
    (l, expected)
}

fn private_view(l: &Lab, a: &Access, item_id: Uuid, old: Option<&str>) {
    let snapshot = l.r.shared_read(&l.store, a, None).unwrap();
    let snap = &snapshot["snapshot"];
    let row = &snap["items"][0];
    assert!(row["itemId"] != json!(item_id) && row["revision"] == 0);
    for field in [
        "owned",
        "manageable",
        "canEdit",
        "canRemove",
        "canCopy",
        "canStopItem",
        "editableHere",
    ] {
        assert_eq!(row[field], false, "{field}");
    }
    for field in [
        "text",
        "images",
        "summary",
        "reviewId",
        "executionId",
        "attachments",
    ] {
        assert!(row.get(field).is_none());
    }
    assert!(snap["canControl"] == false && snap["canStop"] == false && snap.get("runId").is_none());
    assert!(l.r.shared_owner(&l.store, a).is_none());
    if let Some(handle) = old {
        for revision in [1, 3] {
            assert!(
                l.r.shared_preview(&l.store, a, item_id, revision, handle)
                    .is_err()
            );
        }
    }
}

async fn settled(images: bool, private: bool) -> (Lab, Value, Queue) {
    finish(images, private, "cancelled").await
}

pub(super) async fn finish(images: bool, private: bool, outcome: &str) -> (Lab, Value, Queue) {
    let (l, saved) = submitted(images).await;
    let a = l.access();
    let item_id = serde_json::from_value(saved["receipt"]["itemId"].clone()).unwrap();
    let snapshot = l.r.shared_read(&l.store, &a, None).unwrap();
    let old = snapshot["snapshot"]["items"][0]["images"][0]["resourceId"].as_str();
    assert_eq!(old.is_some(), images);
    let change = |action| l.r.change_queue(&l.store, l.target, action).unwrap();
    if private {
        // Real local edit, not a hand-deleted scope. Keep one original JPEG on disk;
        // even a matching old handle must no longer be a remote preview grant.
        let original = session(&l).request_queue().unwrap();
        let editor_id = Uuid::new_v4();
        change(QueueAction::Begin {
            item_id,
            revision: 1,
            editor_id,
        });
        let attachments = if let Some(handle) = old {
            assert!(l.r.shared_preview(&l.store, &a, item_id, 2, handle).is_ok());
            vec![FileInput::Retain {
                resource_id: serde_json::from_value(
                    original.items[0]["attachments"][0]["id"].clone(),
                )
                .unwrap(),
            }]
        } else {
            Vec::new()
        };
        change(QueueAction::Save {
            item_id,
            revision: 2,
            editor_id,
            text: "private-local-edit".into(),
            attachments,
        });
        let edited = session(&l).request_queue().unwrap();
        let row = &edited.items[0];
        assert!(row["revision"] == 3 && row["text"] != original.items[0]["text"]);
        assert_eq!(
            row["attachments"].as_array().unwrap().len(),
            usize::from(images)
        );
        for key in ["sharedScope", "sharedDesktop", "sharedImages"] {
            assert!(row.get(key).is_none());
        }
        for key in [
            "sharedScope",
            "clientSubmission",
            "submissionId",
            "itemId",
            "fingerprint",
            "version",
        ] {
            assert!(edited.submissions[0][key] == original.submissions[0][key]);
        }
        private_view(&l, &a, item_id, old);
        assert!(
            l.r.shared_change(
                &l.store,
                &a,
                Intent::Begin {
                    item_id,
                    item_revision: 3
                }
            )
            .is_err()
        );
        assert!(l.r.shared_read(&l.store, &a, Some(ID)).unwrap() == saved);
    }
    change(QueueAction::Resume {
        version: l.version(),
    });
    let owner = l.written_question().await;
    let running = session(&l).request_queue().unwrap();
    // Waiting for the checkpoint must not hide a replacement or a second
    // dispatch. The original admission is the only source for this verdict.
    assert_eq!(running.head, Some(item_id));
    assert_eq!(running.items.len(), 1);
    assert_eq!(running.submissions.len(), 1);
    assert_eq!(running.items[0]["itemId"], saved["receipt"]["itemId"]);
    assert_eq!(running.items[0]["executionId"], json!(owner.execution_id));
    assert_eq!(running.submissions[0]["clientSubmission"], ID);
    assert!(running.results.is_empty() && running.pending_reports.is_empty());
    assert!(!session(&l).queue_pending().unwrap());
    assert!(
        running.items[0]["phase"] == "written"
            && running.submissions[0]["execution"] == json!(owner)
    );
    assert_eq!(l.r.control_counts(l.target, None), [1, 1, 0]);
    if private {
        private_view(&l, &a, item_id, old);
    } else {
        assert!(l.r.shared_owner(&l.store, &a) == Some(owner));
    }
    let interrupts = usize::from(outcome == "cancelled");
    if interrupts == 1 {
        assert_eq!(
            timeout(LIMIT, l.r.stop_execution(owner)).await.unwrap(),
            Some(TurnOutcome::Cancelled)
        );
    } else {
        let project = l._root.path().join("project");
        std::fs::write(project.join("finish-on-answer"), []).unwrap();
        if outcome == "failed" {
            std::fs::write(project.join("fail-on-answer"), []).unwrap();
        }
        let decision = crate::runtime::ControlDecision::Respond {
            replies: vec![crate::runtime::QuestionReply {
                index: 0,
                choices: vec![0],
                custom: String::new(),
            }],
        };
        assert!(l.r.answer_execution(owner, "q", decision));
        timeout(LIMIT, async {
            while l.r.registration_state(&l.store, l.target).unwrap().0.status == Status::Running {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("no terminal after the native answer");
    }
    let q = session(&l).request_queue().unwrap();
    assert!(q.head.is_none() && q.items.is_empty() && !session(&l).queue_pending().unwrap());
    assert_eq!(
        (
            q.submissions.len(),
            q.results.len(),
            q.pending_reports.len()
        ),
        (1, 1, usize::from(!private))
    );
    let result = &q.results[0];
    assert!(
        result["status"] == outcome
            && result["executionId"] == json!(owner.execution_id)
            && result["itemId"] == json!(item_id)
    );
    if private {
        assert!(result.get("sharedScope").is_none());
    } else {
        assert!(result["sharedScope"] == a.lease.scope);
    }
    assert_eq!(
        l.r.control_counts(l.target, None),
        [1, 1 + interrupts, 1 - interrupts]
    );
    assert_eq!(
        l.r.queued_reports(&l.store, l.target, &a.lease)
            .unwrap()
            .len(),
        usize::from(!private)
    );
    let status =
        l.r.submission_status(&l.store, l.target, native_id(&a, ID))
            .unwrap()
            .unwrap();
    assert_eq!(json!(status)["disposition"], "settled");
    eprintln!(
        "Z62 source images={images} private={private} outcome={outcome} GET={} written=1 interrupts={interrupts} terminal=1 reports={}",
        if images { 2 } else { 0 },
        q.pending_reports.len()
    );
    (l, saved, q)
}

// Compare exact four-field responses rather than treating a missing receipt as denial.
// The native writer is called separately: a preflight hit skips it on the wire.
async fn verdict(l: &mut Lab, images: bool, saved: &Value, name: &str, expected: &str) -> bool {
    let before = evidence(l);
    let files = resources(l);
    let wake = l.store.report_changes();
    let a = l.access();
    let changed = expected == CONFLICT;
    let text = if changed { "different" } else { "fixture" };
    let mut op = submit(images);
    op["prompt"] = json!(text);
    let intent = Intent::Submit {
        submission_id: ID.into(),
        draft_revision: 1,
        prompt: text.into(),
    };
    let hashes = if images {
        vec![digest(&jpeg(12)), digest(&jpeg(213))]
    } else {
        Vec::new()
    };
    let (lookup_reply, reads) = request(l, lookup(ID), Gate::Reject).await;
    let preflight = l.r.photo_check(&l.store, &a, &intent, &hashes);
    let (wire, gets) = request(l, op, Gate::Reject).await;
    let writer = l.r.shared_send(
        &l.store,
        &a,
        ID.into(),
        1,
        text.into(),
        Origin::Mobile(if images { photos() } else { Photos::default() }),
    );
    let valid = |v: &Value, code: &str| {
        v["code"] == code
            && if code.is_empty() {
                v["queue"] == *saved
            } else {
                v.get("queue").is_none()
            }
    };
    let lookup_code = if changed { "" } else { expected };
    let read_ok = valid(&lookup_reply, lookup_code);
    let wire_ok = valid(&wire, expected);
    let (photo_ok, writer_ok) = if expected.is_empty() {
        (
            preflight.as_ref().is_ok_and(|v| v.as_ref() == Some(saved)),
            writer.as_ref() == Ok(saved),
        )
    } else {
        (preflight == Err(expected), writer == Err(expected))
    };
    assert!(!l.reg.now().clients.has_review(&a));
    assert!(evidence(l) == before && !wake.has_changed().unwrap() && files == resources(l));
    assert_eq!(reads + gets, 0);
    let pass = read_ok && wire_ok && photo_ok && writer_ok;
    if !pass {
        eprintln!(
            "Z62 mismatch images={images} case={name} lookup={} photo={} wire={} writer={} GET=0 delta=0",
            lookup_reply["code"],
            preflight.err().unwrap_or("ok"),
            wire["code"],
            writer.err().unwrap_or("ok")
        );
    }
    pass
}

#[tokio::test]
async fn z62_completed_and_failed_turns_never_share_the_private_outcome() {
    for outcome in ["succeeded", "failed"] {
        for images in [false, true] {
            for private in [false, true] {
                let (mut l, saved, mut q) = finish(images, private, outcome).await;
                assert!(verdict(&mut l, images, &saved, outcome, "").await);
                q.results[0]["sharedScope"] = json!(digest(b"different-scope"));
                replace(&l, &q);
                assert!(verdict(&mut l, images, &saved, "foreign", UNKNOWN).await);
            }
        }
    }
}

#[tokio::test]
async fn z62_private_desktop_save_retains_only_the_original_receipt() {
    for images in [false, true] {
        let (mut l, saved, q) = settled(images, true).await;
        assert!(verdict(&mut l, images, &saved, "private", "").await);
        assert!(verdict(&mut l, images, &saved, "changed", CONFLICT).await);
        let mut other = l.access();
        other.lease.scope = digest(b"separate-registration");
        let before = evidence(&l);
        assert!(l.r.shared_read(&l.store, &other, Some(ID)).unwrap() == json!({"receipt":null}));
        assert!(
            l.r.queued_reports(&l.store, l.target, &other.lease)
                .unwrap()
                .is_empty()
        );
        assert!(before == evidence(&l) && q.results == session(&l).queue().unwrap().results);
    }
}

#[tokio::test]
async fn z62_shared_settlement_survives_ack_and_changed_payload_conflicts() {
    for images in [false, true] {
        let (mut l, saved, q) = settled(images, false).await;
        assert!(verdict(&mut l, images, &saved, "pending", "").await);
        session(&l)
            .confirm_report(&q.pending_reports[0], None)
            .unwrap();
        assert!(
            session(&l)
                .request_queue()
                .unwrap()
                .pending_reports
                .is_empty()
        );
        assert!(verdict(&mut l, images, &saved, "ack", "").await);
        assert!(verdict(&mut l, images, &saved, "changed", CONFLICT).await);
        let (mut op, mut hashes) = (upload(ID), [12, 213]);
        op["images"].as_array_mut().unwrap().reverse();
        hashes.reverse();
        let before = evidence(&l);
        let (reply, gets) = request(&mut l, op, Gate::Reject).await;
        assert_eq!((reply["code"].as_str(), gets), (Some(CONFLICT), 0));
        let mut reversed = Photos::default();
        for shade in hashes {
            let bytes = jpeg(shade);
            reversed.push(digest(&bytes), bytes).unwrap();
        }
        assert_eq!(
            l.r.shared_send(
                &l.store,
                &l.access(),
                ID.into(),
                1,
                "fixture".into(),
                Origin::Mobile(reversed)
            )
            .err(),
            Some(CONFLICT)
        );
        assert!(before == evidence(&l));
    }
}

// A competing native writer finishes *after* preflight but before GET #2 returns.
// Capture the exact winning snapshot, not the state before that independent append.
pub(super) async fn during_download(
    r: &Runtimes,
    store: &Store,
    a: &Access,
    root: &std::path::Path,
    foreign: bool,
) -> String {
    let t = a.target;
    let s = store.session(t.project_id, t.chat_area).unwrap();
    assert!(s.request_queue().unwrap().submissions.is_empty());
    let saved = seed(r, store, a);
    let owner = loop {
        let state = r.registration_state(store, t).unwrap().0;
        if state.waiting_for == Some(WaitKind::Question) {
            break state.execution.unwrap();
        }
        tokio::task::yield_now().await;
    };
    assert_eq!(r.stop_execution(owner).await, Some(TurnOutcome::Cancelled));
    let mut q = s.request_queue().unwrap();
    assert!(q.items.is_empty() && q.results[0]["itemId"] == saved["receipt"]["itemId"]);
    assert_eq!(r.control_counts(t, None), [1, 2, 0]);
    if foreign {
        q.results[0]["sharedScope"] = json!(digest(b"another-scope"));
        replace_at(root, t, &q);
    }
    q.fingerprint().unwrap()
}

#[tokio::test]
async fn z62_settlement_during_transfer_is_rechecked_by_the_writer() {
    for foreign in [false, true] {
        let mut l = Lab::new().await;
        let (reply, gets) = request(&mut l, upload(ID), Gate::Settled { foreign }).await;
        let q = session(&l).request_queue().unwrap();
        assert_eq!(gets, 2);
        assert_eq!(
            (
                q.submissions.len(),
                q.results.len(),
                q.pending_reports.len()
            ),
            (1, 1, 1)
        );
        assert!(q.items.is_empty() && !session(&l).queue_pending().unwrap());
        assert_eq!(l.r.control_counts(l.target, None), [1, 2, 0]);
        assert_eq!(resources(&l), 2);
        eprintln!(
            "Z62 transfer foreign={foreign} GET={gets} winner=1 extra=0 code={}",
            reply["code"]
        );
        if foreign {
            assert!(reply["code"] == UNKNOWN && reply.get("queue").is_none());
        } else {
            let record = &q.submissions[0];
            assert!(
                reply["code"] == ""
                    && reply["queue"]
                        == json!({"receipt":{"submissionId":ID,"itemId":record["itemId"],"draftRevision":1,"queueVersion":record["version"]}})
            );
        }
    }
}

mod evidence_cases;
