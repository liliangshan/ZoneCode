//! Compare a fresh snapshot, the registered operation and its durable effect.
//! Each mutation probe owns a separate synthetic, paused queue.
use super::*;

mod codes;

const SAFE: u64 = 9_007_199_254_740_991;
const CHANGED: &str = "QUEUE_TARGET_CHANGED";
const STALE: &str = "QUEUE_CONFLICT";

fn op(q: &Queue, i: usize, kind: &str) -> Value {
    let row = &q.items[i];
    let mut request = json!({"op":kind,"itemId":row["itemId"],"itemRevision":row["revision"]});
    if kind == "save" {
        request["prompt"] = json!("updated");
    }
    request
}
fn flags(row: &Value) -> [bool; 3] {
    ["canEdit", "canRemove", "editableHere"].map(|field| row[field].as_bool().unwrap())
}

#[tokio::test]
async fn z76_healthy_editor_and_mixed_queue_tail_keep_independent_rights() {
    for index in [0, 1] {
        let (mut l, _) = waiting().await;
        if index == 1 {
            l.send(Photos::default());
            let q = session(&l).queue().unwrap();
            let id = Uuid::deserialize(&q.items[0]["itemId"]).unwrap();
            let editor_id = Uuid::new_v4();
            for action in [
                QueueAction::Begin {
                    item_id: id,
                    revision: 1,
                    editor_id,
                },
                QueueAction::Save {
                    item_id: id,
                    revision: 2,
                    editor_id,
                    text: "local".into(),
                    attachments: vec![],
                },
            ] {
                l.r.change_queue(&l.store, l.target, action).unwrap();
            }
            let snap = read(&mut l).await;
            assert_eq!(snap["canControl"], false);
            assert_eq!(flags(&snap["items"][0]), [false; 3]);
            let q = session(&l).queue().unwrap();
            assert!(snap["items"][0]["itemId"] != q.items[0]["itemId"]);
            for kind in ["begin", "remove"] {
                assert_eq!(wire(&mut l, op(&q, 0, kind)).await["code"], CHANGED);
                assert!(unchanged(&l, &q, [0, 1, 0]));
            }
        }
        for kind in ["begin", "cancel", "begin", "save", "remove"] {
            let q = session(&l).request_queue().unwrap();
            let snap = read(&mut l).await;
            let editing = matches!(kind, "cancel" | "save");
            assert_eq!(flags(&snap["items"][index]), [!editing, !editing, true]);
            if editing {
                let mut other = l.access();
                other.viewer = "viewer-0000000002".to_owned();
                let view = l.r.shared_read(&l.store, &other, None).unwrap();
                assert_eq!(flags(&view["snapshot"]["items"][index]), [false; 3]);
                let intent: Intent = serde_json::from_value(op(&q, index, kind)).unwrap();
                assert_eq!(l.r.shared_change(&l.store, &other, intent), Err(STALE));
                assert!(unchanged(&l, &q, [0, 1, 0]));
            }
            assert_eq!(wire(&mut l, op(&q, index, kind)).await["code"], "");
            let after = session(&l).request_queue().unwrap();
            assert_eq!(after.version, q.version + 1);
            assert_eq!(after.submissions.len(), q.submissions.len());
            assert!(after.results.is_empty() && after.pending_reports.is_empty());
            if index == 1 {
                assert!(after.items[0] == q.items[0]);
            }
            if kind == "remove" {
                assert_eq!(after.items.len(), index);
            } else {
                assert_eq!(
                    after.items[index]["revision"],
                    q.items[index]["revision"].as_u64().unwrap() + 1
                );
                if kind == "save" {
                    assert_eq!(
                        after.items[index]["attachments"],
                        q.items[index]["attachments"]
                    );
                }
            }
            assert_eq!(l.r.control_counts(l.target, None), [0, 1, 0]);
        }
        eprintln!(
            "Z76 healthy position={index} action=5 versions=5 foreign=2 private={} reports=0 submits=0 frames=0",
            2 * index
        );
    }
}

fn alter(q: &mut Queue, fault: &str, i: usize) {
    let row = &mut q.items[i];
    match fault {
        "missing" => {
            row.as_object_mut().unwrap().remove("revision");
        }
        "zero" => row["revision"] = json!(0),
        "limit" => row["revision"] = json!(SAFE),
        "type" => row["revision"] = json!("1"),
        "head" => q.head = Some(Uuid::deserialize(&row["itemId"]).unwrap()),
        "phase" => row["phase"] = json!("claimed"),
        "execution" => row["executionId"] = json!(Uuid::new_v4()),
        "claimed" => row["claimedRevision"] = row["revision"].clone(),
        "manifest" => row["attachments"] = Value::Null,
        "duplicate" => q.submissions.push(q.submissions[i].clone()),
        "unbound" => {
            q.submissions.remove(i);
        }
        "scope" => q.submissions[i]["sharedScope"] = json!(NEW),
        "future" => q.submissions[i]["generation"] = json!(u64::MAX),
        "task" => row["taskFlow"] = json!(true),
        "caption" => {
            row["revision"] = json!(3);
            row["text"] = json!("file:unavailable");
        }
        "editing" => {
            row["editorId"] = json!(Uuid::new_v4());
        }
        "too-new" => q.version = SAFE + 1,
        _ => unreachable!(),
    }
}

// Never use a successful mutation to prepare the next negative case.
async fn matrix(faults: &[&str], editing: bool, index: usize) {
    let mut mismatch = 0;
    let mut attempts = 0;
    let mut refused = 0;
    let mut reads = 0;
    let mut writes = 0;
    for &fault in faults {
        let mut offered = [false; 3];
        let mut actual = [false; 2];
        let operations = if editing {
            ["cancel", "save"]
        } else {
            ["begin", "remove"]
        };
        for (position, kind) in operations.into_iter().enumerate() {
            let (mut l, _) = waiting().await;
            if index == 1 {
                l.send(Photos::default());
            }
            let original = session(&l).request_queue().unwrap();
            if editing {
                assert_eq!(
                    wire(&mut l, op(&original, index, "begin")).await["code"],
                    ""
                );
            }
            let mut q = session(&l).request_queue().unwrap();
            let prior = read(&mut l).await;
            assert!(prior["items"][index]["editableHere"] == true);
            alter(&mut q, fault, index);
            replace(&l, &q);
            let initial = evidence(&l);
            let wake = l.store.report_changes();
            let view = l.r.shared_read(&l.store, &l.access(), None);
            let row = if fault == "too-new" {
                assert!(view.is_err());
                reads += 1;
                [false; 3]
            } else {
                let snap = read(&mut l).await;
                assert!(view.is_ok());
                flags(&snap["items"][index])
            };
            if position == 0 {
                offered = row;
            } else {
                assert_eq!(row, offered);
            }
            let request = op(&q, index, kind);
            let reply = wire(&mut l, request).await;
            attempts += 1;
            actual[position] = reply["code"] == "";
            if !actual[position] {
                let expected = match fault {
                    "missing" | "type" => "INVALID_REQUEST",
                    "editing" => STALE,
                    _ => CHANGED,
                };
                assert_eq!(reply["code"], expected, "{fault} {kind}");
            }
            if actual[position] {
                writes += 1;
                assert_eq!(l.version(), q.version + 1);
            } else {
                refused += 1;
                assert!(
                    initial == evidence(&l)
                        && unchanged(&l, &q, [0, 1, 0])
                        && !wake.has_changed().unwrap()
                );
            }
        }
        // A task marker alone disallows Remove; an unsafe caption can still
        // be removed from an otherwise correctly indexed, already edited row.
        let allow = match fault {
            "task" => [true, false],
            "caption" => [false, true],
            _ => [false; 2],
        };
        let want = if editing {
            [false; 3]
        } else {
            [allow[0], allow[1], allow[0]]
        };
        if offered != want || actual != allow {
            mismatch += 1;
        }
        eprintln!(
            "Z76 row editing={editing} pos={index} fault={fault} flags={offered:?} ops={actual:?}"
        );
    }
    eprintln!(
        "Z76 rows editing={editing} pos={index} actions={attempts} rejected={refused} writes={writes} denied_reads={reads} mismatches={mismatch}"
    );
    assert_eq!(mismatch, 0);
}

#[tokio::test]
async fn z76_shared_row_revision_and_claim_match_begin_and_remove() {
    matrix(
        &[
            "missing",
            "zero",
            "limit",
            "type",
            "head",
            "phase",
            "execution",
            "claimed",
            "manifest",
            "task",
            "too-new",
        ],
        false,
        0,
    )
    .await;
}
#[tokio::test]
async fn z76_shared_rows_need_their_own_index_not_whole_control() {
    matrix(&["duplicate", "unbound", "scope", "future"], false, 0).await;
}
#[tokio::test]
async fn z76_invalid_tail_has_no_mutation_rights() {
    matrix(
        &[
            "duplicate",
            "unbound",
            "scope",
            "future",
            "caption",
            "claimed",
            "limit",
        ],
        false,
        1,
    )
    .await;
}
#[tokio::test]
async fn z76_shared_editor_rechecks_its_revision_and_disposition() {
    matrix(
        &[
            "missing",
            "zero",
            "limit",
            "head",
            "execution",
            "phase",
            "claimed",
            "duplicate",
            "editing",
        ],
        true,
        0,
    )
    .await;
}

// A question on stdout can beat the writer's durable checkpoint. Under
// the original gate both the registration and the row must stay read-only.
#[tokio::test]
async fn z76_question_before_checkpoint_is_not_a_written_run() {
    let (mut l, _) = waiting().await;
    let (release, gate) = std::sync::mpsc::channel();
    assert_eq!(l.r.control_counts(l.target, Some(gate)), [0, 1, 0]);
    l.r.change_queue(
        &l.store,
        l.target,
        QueueAction::Resume {
            version: l.version(),
        },
    )
    .unwrap();
    let owner = timeout(LIMIT, async {
        loop {
            let state = l.r.registration_state(&l.store, l.target).unwrap().0;
            if state.waiting_for == Some(WaitKind::Question) && l.r.control_gate_taken(l.target) {
                break state.execution.unwrap();
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let q = session(&l).request_queue().unwrap();
    assert!(q.items[0]["phase"] == "claimed" && q.submissions[0]["execution"] == json!(owner));
    assert_eq!(flags(&read(&mut l).await["items"][0]), [false; 3]);
    assert!(l.r.shared_owner(&l.store, &l.access()).is_none());
    let hidden = l.heartbeat();
    assert!(hidden["runId"].is_null() && hidden["questions"].is_null());
    assert!(unchanged(&l, &q, [1, 1, 0]));
    release.send(()).unwrap();
    assert_eq!(l.written_question().await, owner);
    let after = session(&l).request_queue().unwrap();
    assert_eq!(after.items[0]["phase"], "written");
    assert_eq!(after.version, q.version + 1);
    assert!(after.submissions[0]["execution"] == json!(owner));
    assert_eq!(l.heartbeat()["runId"], json!(owner.execution_id));
    assert_eq!(l.r.shared_questions(owner).len(), 1);
    assert!(unchanged(&l, &after, [1, 1, 0]));
    eprintln!("Z76 question before=claimed public=0 after=written public=1 frames=1 answers=0");
}

#[tokio::test]
async fn z77_same_version_execution_change_revokes_the_previous_question() {
    let mut l = Lab::new().await;
    let initial = l.question().await;
    let owner = l.r.shared_owner(&l.store, &l.access()).unwrap();
    let q = session(&l).request_queue().unwrap();
    let mut rebound = q.clone();
    let replacement = written(&mut rebound, l.target);
    assert_ne!(owner.execution_id, replacement);
    assert_eq!(q.version, rebound.version);
    let old = serde_json::to_vec(&l.answer(&initial)).unwrap();
    replace(&l, &rebound);
    let before = evidence(&l);
    let wake = l.store.report_changes();
    let late = l
        .reg
        .handle(l.socket, &l.office, &l.store, &l.r, &old)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(late["code"], "");
    assert!(read(&mut l).await["runId"].is_null());
    assert!(l.r.shared_owner(&l.store, &l.access()).is_none());
    assert!(l.heartbeat()["questions"].is_null());
    assert!(
        unchanged(&l, &rebound, [1, 1, 0])
            && before == evidence(&l)
            && !wake.has_changed().unwrap()
    );
    assert_eq!(l.r.shared_questions(owner).len(), 1);
    // Restore only this fixture's original synthetic binding. A fresh
    // observation and a new explicit answer may write once, never twice.
    replace(&l, &q);
    let current = l.heartbeat();
    assert_eq!(current["runId"], json!(owner.execution_id));
    let fresh = serde_json::to_vec(&l.answer(&current)).unwrap();
    for first in [true, false] {
        let reply = l
            .reg
            .handle(l.socket, &l.office, &l.store, &l.r, &fresh)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reply["code"] == "", first);
    }
    let after = session(&l).request_queue().unwrap();
    assert_eq!(after.submissions.len(), q.submissions.len());
    assert!(after.results.is_empty() && after.pending_reports.is_empty());
    assert_eq!(l.r.control_counts(l.target, None), [1, 1, 1]);
    assert!(l.r.shared_questions(owner).is_empty());
    eprintln!("Z77 rebound stale=1 stale_writes=0 answers=1 duplicate=0 reports=0");
}

#[tokio::test]
async fn z76_changed_index_cannot_authorize_a_queued_answer() {
    let mut l = Lab::new().await;
    let question = l.question().await;
    let owner = l.r.shared_owner(&l.store, &l.access()).unwrap();
    let mut q = session(&l).request_queue().unwrap();
    let frame = serde_json::to_vec(&l.answer(&question)).unwrap();
    let (release, gate) = std::sync::mpsc::channel();
    let frames = l.r.control_counts(l.target, Some(gate));
    // The first poll of the registered request reserves its answer before
    // waiting on the writer. The writer cannot pass the gate until released.
    let mut answer = Box::pin(l.reg.handle(l.socket, &l.office, &l.store, &l.r, &frame));
    std::future::poll_fn(|cx| {
        assert!(answer.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    corrupt(&mut q, "index", l.target);
    replace_at(l._root.path(), l.target, &q);
    release.send(()).unwrap();
    let accepted = answer.await.unwrap().unwrap()["code"] == "";
    let same = unchanged(&l, &q, frames);
    let pending = l.r.shared_questions(owner).len();
    eprintln!("Z76 answer late accepted={accepted} same={same} pending={pending}");
    assert!(!accepted && same && pending == 1);
}

#[tokio::test]
async fn z76_current_run_requires_the_same_confirmed_owner_for_questions() {
    let mut mismatches = 0;
    for fault in [
        "future", "index", "finished", "conflict", "absent", "removed",
    ] {
        let mut l = Lab::new().await;
        let valid = l.question().await;
        let q = session(&l).request_queue().unwrap();
        let owner = l.r.shared_owner(&l.store, &l.access()).unwrap();
        assert_eq!(valid["runId"], json!(owner.execution_id));
        assert_eq!(l.r.shared_questions(owner).len(), 1);
        assert_eq!(read(&mut l).await["canStop"], true);
        let answer = l.answer(&valid);
        let mut bad = q.clone();
        corrupt(&mut bad, fault, l.target);
        replace(&l, &bad);
        let before = evidence(&l);
        let wake = l.store.report_changes();
        let snap = read(&mut l).await;
        assert!(snap["runId"].is_null() && snap["canStop"] == false);
        let direct = l.r.shared_owner(&l.store, &l.access()).is_some();
        let status = l.heartbeat();
        let advertised = status["runId"].is_string();
        let question = status["questions"][0]["id"].is_string();
        let stop = wire(
            &mut l,
            json!({"op":"stop","runId":owner.execution_id,"queueVersion":q.version}),
        )
        .await;
        assert!(stop["code"] != "");
        let raw = serde_json::to_vec(&answer).unwrap();
        let reply = l
            .reg
            .handle(l.socket, &l.office, &l.store, &l.r, &raw)
            .await
            .unwrap()
            .unwrap();
        let answered = reply["code"] == "";
        let same = before == evidence(&l)
            && !wake.has_changed().unwrap()
            && unchanged(&l, &bad, [1, 1, 0]);
        eprintln!(
            "Z76 live fault={fault} snapshot=false owner={direct} run={advertised} question={question} answered={answered} unchanged={same}"
        );
        if direct || advertised || question || answered || !same {
            mismatches += 1;
        }
    }
    assert_eq!(mismatches, 0);
}
