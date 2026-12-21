//! One real pipe per temporary area. Assertions inspect both the durable head and actual CLI input.
use super::{
    fifo::{input, saved, target},
    streaming::until,
    *,
};
use crate::storage::digest;
use ControlDecision::{Allow, Cancel, Deny, Respond};

mod demo;
pub(super) mod installed;

/// Build a reply using only question/choice indices and user-supplied free text.
fn reply(index: usize, choices: &[usize], custom: &str) -> QuestionReply {
    QuestionReply {
        index,
        choices: choices.to_vec(),
        custom: custom.to_owned(),
    }
}

/// Read a disposable CLI's captured requests. Production never logs answers or tool arguments.
fn log(store: &Store, key: Key, name: &str) -> Vec<Value> {
    fs::read_to_string(profile(store, key).join(name))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Verify the committed waiting state before admitting any decision. Re-subscribing is read-only.
async fn pending(r: &Runtimes, store: &Store, owner: Execution, request: &str, kind: WaitKind) {
    let matches = |e: &Output| matches!(e, Output::Permission{request_id,..} | Output::Question{request_id,..} if request_id == request);
    until(r, owner, matches).await;
    assert_eq!(
        r.observe(owner)
            .unwrap()
            .0
            .iter()
            .filter(|p| matches(&p.event))
            .count(),
        1
    );
    let state = r
        .states()
        .into_iter()
        .find(|s| s.execution == Some(owner))
        .unwrap();
    assert_eq!(state.status, Status::Running);
    assert_eq!(state.waiting_for, Some(kind));
    let queue = store
        .session(owner.project_id, owner.chat_area)
        .unwrap()
        .queue()
        .unwrap();
    assert_eq!(
        queue.items[0]["executionId"],
        owner.execution_id.to_string()
    );
    assert_eq!(queue.items[0]["itemId"], queue.head.unwrap().to_string());
    let entry = queue
        .submissions
        .iter()
        .find(|s| s["execution"] == json!(owner))
        .unwrap();
    assert!(
        entry["controls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["requestHash"] == digest(request.as_bytes()) && c["state"] == "pending")
    );
}

/// Require the flushed reply to name the original turn and request. No second response may enter stdin.
async fn respond(
    r: &Runtimes,
    owner: Execution,
    id: &str,
    decision: ControlDecision,
    kind: Resolution,
) {
    let ack = tokio::time::timeout(
        Duration::from_secs(5),
        r.answer_confirmed(owner, id, decision),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        (ack.execution, ack.request_id.as_str(), ack.resolution),
        (owner, id, kind)
    );
    assert!(!r.answer_execution(owner, id, Cancel));
}

/// Single, multiple, per-question text, cancel, deny and allow continue the same head. The successor
/// deliberately recycles a permission ID so a test based on request ID alone would allow the wrong action.
#[tokio::test]
async fn one_head_seven_replies_and_independent_parallel_turn() {
    use crate::storage::activity::Kind;
    let (_tmp, store, [p, _], startup) = setup();
    let notices = store.activity.subscribe();
    store.activity.configure(true, true, true);
    let r = controlled(fixture, 4);
    let key = (p.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let main = target(&r, &store, key);
    let other = target(&r, &store, (key.0, Area::Parallel));
    let a = r
        .submit_text(&store, input(&store, main, "control-series"))
        .unwrap()
        .execution
        .unwrap();
    let b = r
        .submit_text(&store, input(&store, main, "reuse-control"))
        .unwrap();
    pending(&r, &store, a, "one", WaitKind::Question).await;
    r.submit_text(&store, input(&store, other, "X")).unwrap();
    saved(&store, other, |q| q.results.len() == 1);
    let x = log(&store, (key.0, Area::Parallel), "received.jsonl");
    assert_eq!(x.len(), 1);
    assert_eq!(x[0]["text"], "X");
    assert!(!r.answer_execution(
        Execution {
            chat_area: Area::Parallel,
            ..a
        },
        "one",
        Cancel
    ));
    assert!(!r.answer_execution(a, "one", Allow));
    for invalid in [
        reply(1, &[0], ""),
        reply(0, &[], "  "),
        reply(0, &[0, 1], ""),
        reply(0, &[5], ""),
    ] {
        assert!(!r.answer_execution(
            a,
            "one",
            Respond {
                replies: vec![invalid]
            }
        ));
    }
    respond(
        &r,
        a,
        "one",
        Respond {
            replies: vec![reply(0, &[1], "")],
        },
        Resolution::Single,
    )
    .await;
    pending(&r, &store, a, "many", WaitKind::Question).await;
    assert!(!r.answer_execution(
        a,
        "many",
        Respond {
            replies: vec![reply(0, &[0, 0], "")]
        }
    ));
    respond(
        &r,
        a,
        "many",
        Respond {
            replies: vec![reply(0, &[0, 1], "")],
        },
        Resolution::Multiple,
    )
    .await;
    pending(&r, &store, a, "other", WaitKind::Question).await;
    respond(
        &r,
        a,
        "other",
        Respond {
            replies: vec![reply(0, &[], "自填内容")],
        },
        Resolution::Custom,
    )
    .await;
    pending(&r, &store, a, "mix", WaitKind::Question).await;
    assert!(!r.answer_execution(
        a,
        "mix",
        Respond {
            replies: vec![reply(0, &[], "不完整")]
        }
    ));
    respond(
        &r,
        a,
        "mix",
        Respond {
            replies: vec![reply(0, &[0], ""), reply(1, &[1], "仅移动版")],
        },
        Resolution::Mixed,
    )
    .await;
    pending(&r, &store, a, "cancel", WaitKind::Question).await;
    respond(&r, a, "cancel", Cancel, Resolution::Cancelled).await;
    pending(&r, &store, a, "deny", WaitKind::Permission).await;
    assert!(!r.answer_execution(
        a,
        "deny",
        Respond {
            replies: vec![reply(0, &[], "允许")]
        }
    ));
    respond(&r, a, "deny", Deny, Resolution::Denied).await;
    pending(&r, &store, a, "access", WaitKind::Permission).await;
    let held = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert!(held.results.is_empty() && held.items[1]["state"] == "waiting");
    assert_eq!(log(&store, key, "received.jsonl").len(), 1);
    respond(&r, a, "access", Allow, Resolution::Allowed).await;
    let next = saved(&store, main, |q| {
        q.results.len() == 1 && q.head == Some(b.item_id)
    });
    let second: Execution =
        serde_json::from_value(next.submissions[1]["execution"].clone()).unwrap();
    pending(&r, &store, second, "access", WaitKind::Permission).await;
    assert!(!r.answer_execution(a, "access", Allow));
    assert_eq!(r.stop_execution(a).await, None);
    respond(&r, second, "access", Deny, Resolution::Denied).await;
    let done = saved(&store, main, |q| q.results.len() == 2);
    let mut delivered = Vec::new();
    for _ in 0..11 {
        delivered.push(
            notices
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap(),
        );
    }
    assert!(notices.try_recv().is_err());
    assert!(delivered.iter().all(|n| n.project_id == key.0));
    assert_eq!(
        delivered
            .iter()
            .filter(|n| n.chat_area == Area::Parallel)
            .map(|n| n.kind)
            .collect::<Vec<_>>(),
        [Kind::Succeeded]
    );
    assert_eq!(
        delivered
            .iter()
            .filter(|n| n.execution_id == a.execution_id)
            .map(|n| n.kind)
            .collect::<Vec<_>>(),
        [
            Kind::Question,
            Kind::Question,
            Kind::Question,
            Kind::Question,
            Kind::Question,
            Kind::Authorization,
            Kind::Authorization,
            Kind::Succeeded
        ]
    );
    assert_eq!(
        delivered
            .iter()
            .filter(|n| n.execution_id == second.execution_id)
            .map(|n| n.kind)
            .collect::<Vec<_>>(),
        [Kind::Authorization, Kind::Succeeded]
    );
    let audit = &done.submissions[0]["controls"];
    assert_eq!(
        audit
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["state"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "single",
            "multiple",
            "custom",
            "mixed",
            "cancelled",
            "denied",
            "allowed"
        ]
    );
    for private in ["选择主题", "自填内容", "test-only.html", "仅移动版"] {
        assert!(!audit.to_string().contains(private));
    }
    let inputs = log(&store, key, "received.jsonl");
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0]["session"], inputs[1]["session"]);
    let replies = log(&store, key, "controls.jsonl");
    assert_eq!(replies.len(), 8);
    assert!(
        replies[..7]
            .iter()
            .all(|row| row["owner"] == a.execution_id.to_string())
    );
    assert_eq!(
        replies[0]["response"]["updatedInput"]["answers"],
        json!({"选择主题":"深色"})
    );
    assert_eq!(
        replies[1]["response"]["updatedInput"]["answers"],
        json!({"页面":"首页, 导航, 帮助"})
    );
    assert_eq!(
        replies[2]["response"]["updatedInput"]["answers"],
        json!({"选择主题":"自填内容"})
    );
    assert_eq!(
        replies[3]["response"]["updatedInput"]["answers"],
        json!({"选择主题":"浅色","页面":"帮助\n仅移动版"})
    );
    assert_eq!(replies[4]["response"]["message"], "Cancelled by user");
    assert_eq!(replies[5]["response"]["message"], "Declined by user");
    assert_eq!(
        replies[6]["response"]["updatedInput"],
        json!({"file_path":"test-only.html"})
    );
    assert_eq!(replies[7]["response"]["behavior"], "deny");
    println!("Main: two turns, seven replies on the first, one on the second. Parallel: X only.");
}

/// A withdrawn control cannot be reopened by a duplicate. Stopping a pending turn must not cancel its successor.
#[tokio::test]
async fn withdrawal_and_stop_expire_only_the_original_requests() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    let key = (p.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let a = r
        .submit_text(&store, input(&store, t, "withdraw-control"))
        .unwrap()
        .execution
        .unwrap();
    let b = r
        .submit_text(&store, input(&store, t, "reuse-control"))
        .unwrap();
    pending(&r, &store, a, "many", WaitKind::Question).await;
    assert!(!r.answer_execution(a, "one", Cancel));
    assert_eq!(r.stop_bound(a, Some("one")).await, None);
    let (backlog, _) = r.observe_view(a).unwrap();
    assert!(
        backlog
            .iter()
            .enumerate()
            .all(|(index, p)| p.sequence == index as u64 + 1)
    );
    assert_eq!(
        backlog
            .iter()
            .filter_map(|p| match &p.event {
                Output::Question { request_id, .. } => Some(request_id.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["many"]
    );
    assert!(r.observe(a).unwrap().0.iter().any(|p|matches!(&p.event,Output::Closed{request_id,resolution:Resolution::Withdrawn} if request_id=="one")));
    assert_eq!(
        r.stop_bound(a, Some("many")).await,
        Some(TurnOutcome::Cancelled)
    );
    let q = saved(&store, t, |q| q.head == Some(b.item_id));
    assert_eq!(q.submissions[0]["controls"][0]["state"], "withdrawn");
    assert_eq!(q.submissions[0]["controls"][1]["state"], "expired");
    let next = serde_json::from_value(q.submissions[1]["execution"].clone()).unwrap();
    pending(&r, &store, next, "access", WaitKind::Permission).await;
    assert_eq!(r.stop_execution(a).await, None);
    assert!(!r.answer_execution(a, "many", Cancel));
    respond(&r, next, "access", Deny, Resolution::Denied).await;
    let done = saved(&store, t, |q| q.results.len() == 2);
    assert_eq!(done.results[0]["status"], "cancelled");
    assert_eq!(done.results[1]["status"], "succeeded");
    assert_eq!(log(&store, key, "controls.jsonl").len(), 1);
}

/// A crash preserves review evidence but no replayable answer or permission, even on a fresh generation.
#[tokio::test]
async fn interrupted_consent_is_not_replayed() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    let key = (p.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let owner = r
        .submit_text(&store, input(&store, t, "reuse-control"))
        .unwrap()
        .execution
        .unwrap();
    pending(&r, &store, owner, "access", WaitKind::Permission).await;
    r.shutdown();
    let recovered = store.recover_open().unwrap();
    let r = controlled(fixture, 4);
    r.open(&store, &recovered, key.0);
    wait(&r, key, Status::Idle);
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(q.submissions[0]["controls"][0]["state"], "expired");
    assert!(q.paused.is_some() && !r.answer_execution(owner, "access", Allow));
    assert!(log(&store, key, "controls.jsonl").is_empty());
    assert_eq!(log(&store, key, "received.jsonl").len(), 1);
}

/// An authorized child changes a fixed fixture under a temporary root. Tool IDs are deliberately
/// reused across executions; duplicate, failed, unapproved and mismatched results must not grant undo.
#[tokio::test]
async fn file_records_require_verified_results() {
    let (_tmp, store, [project, _], startup) = setup();
    let key = (project.project_id, Area::Parallel);
    let runtime = controlled(fixture, 5);
    runtime.open(&store, &startup, key.0);
    let t = target(&runtime, &store, key);
    fs::write(profile(&store, key).join("file-test-enabled"), []).unwrap();
    let path = project.path.join("fixture.txt");
    for text in [
        "file-denied",
        "file-foreign",
        "file-failed",
        "file-create",
        "file-delete",
    ] {
        let owner = runtime
            .submit_text(&store, input(&store, t, text))
            .unwrap()
            .execution
            .unwrap();
        pending(&runtime, &store, owner, "file-grant", WaitKind::Permission).await;
        let (decision, resolution) = if text == "file-denied" {
            (Deny, Resolution::Denied)
        } else {
            (Allow, Resolution::Allowed)
        };
        respond(&runtime, owner, "file-grant", decision, resolution).await;
        until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        let records = store.file_changes(key.0).unwrap();
        match text {
            "file-create" => {
                assert_eq!(records.len(), 1);
                assert_eq!(records[0].kind, "added");
                assert_eq!(records[0].chat_area, Some(key.1));
                assert_eq!(fs::read_to_string(&path).unwrap(), "new file");
            }
            "file-delete" => {
                assert_eq!(records.len(), 2);
                assert_eq!(records[0].kind, "deleted");
                assert!(!path.exists());
                assert!(!store.file_change(key.0, records[1].id).unwrap().can_undo);
                store.undo_change(key.0, records[0].id).unwrap();
                assert_eq!(fs::read_to_string(&path).unwrap(), "new file");
            }
            "file-denied" => {
                assert!(records.is_empty());
                assert!(!path.exists());
            }
            _ => {
                assert!(records.is_empty());
                assert_eq!(fs::read_to_string(&path).unwrap(), "new file");
                fs::remove_file(&path).unwrap();
            }
        }
    }
    runtime.shutdown();
}
