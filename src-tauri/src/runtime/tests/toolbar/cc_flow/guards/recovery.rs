//! Recovery uses an actual disposable stdin pipe; advance only the ticket clock.
use super::*;
use crate::runtime::tests::checkpoints::Cut;
use crate::storage::{
    task_history::Target,
    tests::{Fault, inject},
};

mod followup;

#[test]
fn z09_replacement_view_is_read_only_and_scoped() {
    let g = Gated::pending("hold", false);
    let owner = locked(&g.slot()).stream.as_ref().unwrap().owner;
    let version = g.q().version;
    let counts = flushed(&g.r, g.key);
    let first = g.r.attach_view(owner).unwrap();
    assert!(
        g.r.attach_view(Execution {
            generation: owner.generation + 1,
            ..owner
        })
        .is_none()
    );
    assert!(
        g.r.attach_view(Execution {
            chat_area: Area::Parallel,
            ..owner
        })
        .is_none()
    );
    assert!(!first.has_changed().unwrap());
    let last = g.r.attach_view(owner).unwrap();
    assert!(first.has_changed().unwrap());
    for _ in 0..3 {
        drop(g.r.observe_view(owner).unwrap());
    }
    assert!(!last.has_changed().unwrap());
    assert_eq!(g.q().version, version);
    assert_eq!(flushed(&g.r, g.key), counts);
    g.finish("success");
    assert_eq!(g.q().results.len(), 1);
    g.r.shutdown();
}

#[test]
fn z09_arm_failure_never_issues_a_permit() {
    let g = Gated::pending("@llsccai-task fixture-gated", true);
    assert!(g.tool(task_mcp::CREATE, proposal("")));
    locked(&g.slot()).cut = Some(Cut::Arm);
    g.finish("success");
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    assert_eq!(g.view()["items"][0]["failureReason"], "autoContinue");
    assert!(locked(&g.slot()).flow_ticket.is_none());
    g.tick(g.epoch());
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z09_wake_before_claim() {
    for fault in [
        Fault::Read,
        Fault::Replace,
        Fault::ReplaceTwice,
        Fault::ReadTwice,
    ] {
        let mut g = Gated::new();
        for n in 2..=3 {
            g.next(n);
            g.finish("success");
        }
        let before = g.q();
        let epoch = g.epoch();
        let slot = g.slot();
        inject("queue.json", fault, || {
            let _ = locked(&slot).wake_flow(epoch, Instant::now() + Duration::from_secs(6));
        });
        assert!(locked(&slot).flow_ticket.is_none());
        if matches!(fault, Fault::ReplaceTwice | Fault::ReadTwice) {
            assert_eq!(locked(&slot).state.status, Status::Failed);
            assert!(
                g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
                    .is_some()
            );
            g.t = target(&g.r, &g.store, g.key);
        }
        let held = g.q();
        assert_eq!(held.paused.as_deref(), Some("manual"), "{fault:?}");
        assert_eq!(
            held.items[0]["continuation"],
            before.items[0]["continuation"]
        );
        assert_eq!(held.items[0]["continuation"]["retriesUsed"], 1);
        assert_eq!(held.items[0]["failureReason"], "autoContinue");
        assert_eq!(held.version, before.version + 1);
        let stale = g.resume(IDS[0]);
        g.tick(epoch);
        g.tail();
        g.tick(epoch);
        assert!(!g.action(stale));
        assert_eq!(g.frames().len(), 3);
        let twice = g.resume(IDS[0]);
        assert!(g.action(g.resume(IDS[0])));
        assert!(!g.action(twice));
        g.written(4);
        assert_eq!(g.q().items[0]["flowAttempt"]["retriesUsed"], 2);
        println!(
            "wake {fault:?} paused +1 reads/late wakes +0 frames, explicit resume +1 retry 1->2"
        );
        g.r.shutdown();
    }
}

#[test]
fn z09_explicit_resume_rename_boundary() {
    for fault in [Fault::Replace, Fault::Directory] {
        let g = Gated::new();
        g.next(2);
        g.finish("success");
        assert!(g.action(Pause {
            version: g.q().version
        }));
        let before = g.q();
        let counts = flushed(&g.r, g.key);
        let resume = g.resume(IDS[0]);
        inject("queue.json", fault, || assert!(!g.action(resume)));
        let after = g.q();
        if fault == Fault::Replace {
            assert_eq!(after.version, before.version);
            assert_eq!(after.items, before.items);
            assert_eq!(after.paused, before.paused);
        } else {
            assert_eq!(after.head, Some(g.id));
            assert_eq!(after.items[0]["state"], "unknown");
            assert_eq!(after.items[0]["flowAttempt"]["retriesUsed"], 1);
            assert!(!g.action(g.resume(IDS[0])));
        }
        assert_eq!(flushed(&g.r, g.key), counts);
        assert_eq!(g.frames().len(), 2);
        assert!(locked(&g.slot()).flow_ticket.is_none());
        g.r.shutdown();
    }
}

#[test]
fn z09_failed_process_cannot_drop_a_waiting_hold() {
    let mut g = Gated::new();
    let slot = g.slot();
    let epoch = g.epoch();
    inject("queue.json", Fault::Replace, || {
        locked(&slot).fail(Failure::Exited)
    });
    let state =
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
            .unwrap();
    assert_ne!(state.generation, g.t.generation);
    g.t = target(&g.r, &g.store, g.key);
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    g.tick(epoch);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z09_interrupted_retry_keeps_budget_after_explicit_review() {
    let g = Gated::new();
    g.next(2);
    g.finish("success");
    g.next(3);
    let before = g.q();
    assert_eq!(before.items[0]["flowAttempt"]["retriesUsed"], 1);
    let exec = serde_json::from_value(before.items[0]["executionId"].clone()).unwrap();
    answer(&g, "partial");
    locked(&g.slot()).stream.as_mut().unwrap().flow_review = true;
    g.finish("success");
    assert!(g.action(RetryStep {
        execution_id: exec,
        version: g.q().version
    }));
    assert!(
        g.q().submissions[0]["attempts"][2]
            .get("reviewGap")
            .is_none()
    );
    assert_eq!(g.frames().len(), 3);
    assert!(g.action(g.resume(IDS[0])));
    g.written(4);
    assert_eq!(g.q().items[0]["flowAttempt"]["retriesUsed"], 1);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
    g.finish("success");
    for (n, step) in [(5, IDS[1]), (6, IDS[2])] {
        g.next(n);
        assert!(g.tool(task_mcp::UPDATE, completion(step)));
        answer(&g, step);
        g.finish("success");
    }
    let q = g.q();
    let target = Target::Batch {
        chat_area: g.key.1,
        generation: g.t.generation,
        queue_id: g.t.queue_id,
        batch_id: g.id,
        item_id: g.id,
        execution_id: serde_json::from_value(q.results[0]["executionId"].clone()).unwrap(),
    };
    let detail = json!(
        g.store
            .read_task_detail(g.key.0, Uuid::new_v4(), target)
            .unwrap()
    );
    assert_eq!(detail["detail"]["replies"][0], "partial");
    assert_eq!(detail["detail"]["answer"], IDS[2]);
    assert!(detail["detail"].get("missingReplies").is_none());
    g.r.shutdown();
}

#[test]
fn z09_wake_already_claimed_requires_review() {
    let g = Gated::new();
    g.next(2);
    g.finish("success");
    let slot = g.slot();
    let epoch = g.epoch();
    locked(&slot).cut = Some(Cut::Claimed);
    let _ = locked(&slot).wake_flow(epoch, Instant::now() + Duration::from_secs(6));
    let q = g.q();
    assert_eq!(q.head, Some(g.id));
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(q.items[0]["flowAttempt"]["retriesUsed"], 1);
    assert!(!g.action(g.resume(IDS[0])));
    g.tick(epoch);
    assert_eq!(g.frames().len(), 2);
    g.r.shutdown();
}

pub(super) fn answer(g: &Gated, text: &str) {
    use crate::providers::{Answer, RequestSignal};
    let slot = g.slot();
    let mut area = locked(&slot);
    let s = area.stream.as_mut().unwrap();
    let request = Uuid::new_v4();
    let a = Answer {
        text: text.into(),
        ..Default::default()
    };
    for signal in [
        RequestSignal::Sending,
        RequestSignal::Response("reply"),
        RequestSignal::Completed(&a),
    ] {
        s.observe_request(s.owner, request, None, false, signal);
    }
    s.ingest(&json!({"type":"assistant","message":{"id":"reply","content":[{"type":"text","text":text}]}}),false).unwrap();
}
fn gap(claimed: bool) {
    let mut g = Gated::new();
    g.next(2);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
    answer(&g, "middle");
    g.finish("success");
    if claimed {
        // Stop immediately after the durable claim but before the input worker.
        let slot = g.slot();
        let mut area = locked(&slot);
        area.cut = Some(Cut::Claimed);
        area.flow_ticket.take();
        assert!(
            area.dispatch(&g.store, g.q(), crate::runtime::queue::Dispatch::Queued)
                .is_err()
        );
    } else {
        g.next(3);
    }
    let lost = g.q().items[0]["executionId"].clone();
    let frames = g.frames().len();
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    g.r = controlled(fixture, 5);
    g.r.open(&g.store, &g.startup, g.key.0);
    g.t = target(&g.r, &g.store, g.key);
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    let exec = serde_json::from_value(lost.clone()).unwrap();
    let dir = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main");
    let path = dir.join("messages.jsonl");
    let prior = fs::read(&path).unwrap();
    let retry = || RetryStep {
        execution_id: exec,
        version: q.version,
    };
    if claimed {
        fs::write(&path, [prior.as_slice(), b"{broken"].concat()).unwrap();
        assert!(
            !g.action(retry()),
            "a torn transcript is not proof of absence"
        );
        assert_eq!(g.q().version, q.version);
        fs::write(&path, &prior).unwrap();
    }
    assert!(g.action(retry()));
    assert!(!g.action(retry()));
    assert_eq!(g.frames().len(), frames);
    assert!(g.action(g.resume(IDS[1])));
    g.written(frames + 1);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[1])));
    answer(&g, "saved");
    g.finish("success");
    g.next(frames + 2);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[2])));
    answer(&g, "final");
    g.finish("success");
    let q = g.q();
    assert_eq!(q.results.len(), 1);
    let attempts = q.submissions[0]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 5);
    assert_eq!(attempts[2]["executionId"], lost);
    let snapshot = || {
        ["messages.jsonl", "draft.json", "queue.json"].map(|name| fs::read(dir.join(name)).unwrap())
    };
    let bytes = snapshot();
    let counts = flushed(&g.r, g.key);
    let read = || {
        let query = Uuid::new_v4();
        let page = json!(g.store.list_task_history(g.key.0, query, None).unwrap());
        assert_eq!(page["rows"].as_array().unwrap().len(), 1);
        let target = Target::History {
            snapshot_id: query,
            entry_id: serde_json::from_value(page["rows"][0]["entryId"].clone()).unwrap(),
        };
        let d = json!(
            g.store
                .read_task_detail(g.key.0, Uuid::new_v4(), target)
                .unwrap()
        );
        g.store.cancel_task_history(g.key.0, query);
        d
    };
    let d = read();
    assert_eq!(d["state"], "ready");
    assert_eq!(d["detail"]["missingReplies"], true);
    assert_eq!(d["detail"]["replies"], json!(["middle", "saved"]));
    assert_eq!(d["detail"]["answer"], "final");
    assert_eq!(q.results[0]["taskDetail"]["format"], 2);
    assert_eq!(snapshot(), bytes);
    assert_eq!(flushed(&g.r, g.key), counts);
    let batch = Target::Batch {
        chat_area: g.key.1,
        generation: g.t.generation,
        queue_id: g.t.queue_id,
        batch_id: g.id,
        item_id: g.id,
        execution_id: serde_json::from_value(q.results[0]["executionId"].clone()).unwrap(),
    };
    assert_eq!(
        json!(
            g.store
                .read_task_detail(g.key.0, Uuid::new_v4(), batch)
                .unwrap()
        )["detail"],
        d["detail"]
    );
    let raw = String::from_utf8(bytes[0].clone()).unwrap();
    for part in ["middle", "final", "saved"] {
        let mut lines = raw
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).unwrap()["text"] != part)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(lines.len() < raw.trim_end().len());
        lines.push('\n');
        fs::write(&path, lines).unwrap();
        assert_ne!(read()["state"], "ready");
    }
    fs::write(&path, &bytes[0]).unwrap();
    for mode in ["forge", "ordinal", "swap", "foreign", "delete"] {
        let mut altered = q.clone();
        let a = altered.submissions[0]["attempts"].as_array_mut().unwrap();
        match mode {
            "forge" => a[1]["reviewGap"] = a[2]["reviewGap"].clone(),
            "ordinal" => a[2]["reviewGap"]["ordinal"] = json!(1),
            "swap" => a.swap(2, 3),
            "foreign" => a[2]["reviewGap"]["projectId"] = json!(Uuid::new_v4()),
            _ => {
                a[2].as_object_mut().unwrap().remove("reviewGap");
            }
        }
        fs::write(
            dir.join("queue.json"),
            serde_json::to_vec(&altered).unwrap(),
        )
        .unwrap();
        assert_ne!(read()["state"], "ready", "{mode}");
    }
    fs::write(dir.join("queue.json"), &bytes[2]).unwrap();
    assert_eq!(read()["state"], "ready");
    assert_eq!(flushed(&g.r, g.key), counts);
    assert_eq!(snapshot(), bytes);
    println!(
        "gap claimed={claimed} turns=5 previous frames={frames} restart+review=0 explicit+next=2 read delta=0 history=1 rejected mutations=8"
    );
    g.r.shutdown();
}
#[test]
fn z09_gap_claimed() {
    gap(true)
}
#[test]
fn z09_gap_written() {
    gap(false)
}
