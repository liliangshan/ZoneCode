//! One physical success delivered twice; queue persistence and notification are independent.
use super::*;
use crate::storage::{
    CloseKind,
    activity::Kind,
    tests::{Fault, inject},
};

mod cancellation;
mod durability;
mod inventory;
mod successors;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Task {
    Plain,
    Legacy,
    Cc,
}
fn prepare(task: Task) -> Gated {
    match task {
        Task::Plain => Gated::pending("hold", false),
        Task::Legacy => Gated::pending("hold\nhold", true),
        Task::Cc => {
            let g = Gated::new();
            g.next(2);
            assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
            g
        }
    }
}

fn exercise(task: Task, fault: Option<Fault>, closing_first: bool) {
    let g = prepare(task);
    // Prevent the normal control from dispatching its successor during inspection.
    assert!(g.action(Pause {
        version: g.q().version
    }));
    let before = g.q();
    let execution = before.items[0]["executionId"].clone();
    let counts = flushed(&g.r, g.key);
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    let begin = || {
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap()
    };
    let plan = closing_first.then(begin);
    let finish = || g.finish("success");
    match fault {
        Some(Fault::Full) => inject("messages.jsonl", Fault::Full, finish),
        Some(step) => inject("queue.json", step, finish),
        None => finish(),
    }
    let plan = plan.unwrap_or_else(begin);
    let q = g.q();
    let hold = matches!(fault, Some(Fault::Full | Fault::Replace));
    let committed = !hold && task == Task::Plain;
    let events = notices
        .try_iter()
        .map(|e| {
            assert_eq!(json!(e.execution_id), execution);
            e.kind
        })
        .collect::<Vec<_>>();
    println!(
        "task={task:?} fault={fault:?} closing_first={closing_first} frames={counts:?} notices={events:?} results={} version_delta={}",
        q.results.len(),
        q.version - before.version
    );
    if hold {
        assert_eq!(q.head, Some(g.id));
        assert_eq!(q.items[0]["state"], "unknown");
        assert_eq!(q.items[0]["executionId"], execution);
        assert_eq!(q.items[0]["flowDone"], before.items[0]["flowDone"]);
        assert_eq!(events, [Kind::Unknown]);
        assert_eq!(locked(&g.slot()).state.outcome, Some(TurnOutcome::Unknown));
    } else {
        assert_eq!(
            locked(&g.slot()).state.outcome,
            Some(TurnOutcome::Succeeded)
        );
        assert!(q.head.is_none());
        if committed {
            assert_eq!(events, [Kind::Succeeded]);
            assert_eq!(q.results[0]["executionId"], execution);
        } else {
            assert_eq!(q.items[0]["flowDone"], 1);
            assert!(events.is_empty());
        }
    }
    assert_eq!(q.results.len(), usize::from(committed));
    assert!(q.pending_reports.is_empty());
    assert_eq!(q.version, before.version + 1);
    assert_eq!(flushed(&g.r, g.key), counts);
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
    let again = begin();
    g.r.cancel_close(&g.store, g.key.0, again.intent.token)
        .unwrap();
    assert_eq!(g.q().version, q.version);
    assert!(notices.try_recv().is_err());
    g.r.shutdown();
    let startup = g.store.recover_open().unwrap();
    let new = controlled(fixture, 5);
    new.open(&g.store, &startup, g.key.0);
    ready(&new, g.key);
    let after = g.q();
    assert_eq!(after.results, q.results);
    assert_eq!(after.head, q.head);
    if hold {
        assert_eq!(after.items[0]["state"], "unknown");
    }
    assert_eq!(flushed(&new, g.key)[0], 0);
    assert_eq!(g.frames().len(), counts[0]);
    assert!(notices.try_recv().is_err());
    new.shutdown();
}

#[test]
fn z08_review_after_transient_failure_does_not_disable_a_healthy_process() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        let g = prepare(task);
        let before = g.q();
        let counts = flushed(&g.r, g.key);
        inject("queue.json", Fault::Replace, || g.finish("success"));
        let held = g.q();
        let execution_id = serde_json::from_value(before.items[0]["executionId"].clone()).unwrap();
        assert_eq!(held.items[0]["state"], "unknown");
        assert!(!g.action(Resume {
            version: held.version
        }));
        assert!(g.action(Review {
            version: held.version,
            execution_id,
            keep_paused: true
        }));
        assert_eq!(flushed(&g.r, g.key), counts);
        assert!(
            locked(&g.slot()).can_send_direct(),
            "{task:?}: review left a healthy slot disabled"
        );
        assert_eq!(g.q().results[0]["status"], "unknown");
        g.r.shutdown();
    }
}

#[test]
fn z15_two_failed_writes_without_reopening() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        let mut g = prepare(task);
        g.tail();
        let slot = g.slot();
        let original = g.q();
        let frames = g.frames().len();
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        inject("queue.json", Fault::ReplaceTwice, || g.finish("success"));
        let old = locked(&slot).state.clone();
        assert!(old.failure.is_some() && !old.execution_ready && notices.try_recv().is_err());
        assert_eq!(g.q().version, original.version);
        let retry = || {
            g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, old.generation)
                .unwrap()
        };
        for fault in [Fault::Read, Fault::Replace] {
            inject("queue.json", fault, || {
                assert_eq!(retry().generation, old.generation)
            });
            assert_eq!(g.q().version, original.version);
        }
        let next = retry();
        assert_ne!(next.generation, old.generation);
        assert_eq!(retry().generation, next.generation);
        g.t = target(&g.r, &g.store, g.key);
        let q = g.q();
        assert_eq!(q.head, original.head);
        assert_eq!(q.version, original.version + 1);
        assert_eq!(q.items[0]["state"], "unknown");
        assert!(q.paused.is_some() && q.results.is_empty());
        assert_eq!(q.items[0]["executionId"], original.items[0]["executionId"]);
        assert_eq!(q.items[0]["flowAttempt"], original.items[0]["flowAttempt"]);
        assert_eq!(
            notices
                .try_iter()
                .filter(|e| e.kind == Kind::Unknown)
                .count(),
            1
        );
        assert_eq!(g.frames().len(), frames);
        let exec = serde_json::from_value(q.items[0]["executionId"].clone()).unwrap();
        let change = if task == Task::Plain {
            Review {
                version: q.version,
                execution_id: exec,
                keep_paused: true,
            }
        } else {
            RetryStep {
                version: q.version,
                execution_id: exec,
            }
        };
        assert!(g.action(change));
        let view = json!(g.startup.view(&g.store, g.key.0, g.key.1).unwrap());
        let d = &view["reviewDecision"];
        assert_eq!(d["executionId"], json!(exec));
        assert_eq!(d["version"], q.version + 1);
        assert_ne!(old.generation, g.t.generation);
        assert_eq!(d["generation"], old.generation);
        assert_eq!(view["reviewDecisions"][0]["generation"], old.generation);
        assert_eq!(view["reviewDecisions"][0]["executionId"], d["executionId"]);
        assert_eq!(
            d["action"],
            if task == Task::Plain {
                "stop"
            } else {
                "retryStep"
            }
        );
        assert_eq!(g.frames().len(), frames);
        println!(
            "z15 double_write {task:?} retries=2 same claim unknown=1 frames=+0, review proof=true"
        );
        g.r.shutdown();
    }
}

#[test]
fn z15_resume_after_claim() {
    for fault in [
        None,
        Some(Fault::ReadAfterSave),
        Some(Fault::ReplaceAfterSave),
        Some(Fault::DirectoryAfterSave),
    ] {
        let mut g = prepare(Task::Plain);
        g.r.submit_text(&g.store, input(&g.store, g.t, "hold"))
            .unwrap();
        assert!(g.action(Pause {
            version: g.q().version
        }));
        g.finish("success");
        let slot = g.slot();
        let version = g.q().version;
        let resume = || assert!(g.action(Resume { version }));
        if let Some(kind) = fault {
            inject("queue.json", kind, resume);
        } else {
            locked(&slot).cut = Some(crate::runtime::tests::checkpoints::Cut::Claimed);
            resume();
        }
        let q = g.q();
        let state = locked(&slot).state.clone();
        assert!(state.failure.is_some() && locked(&slot).flow_recovery.is_some());
        let claimed = q.head.is_some();
        assert_eq!(
            claimed,
            matches!(fault, None | Some(Fault::DirectoryAfterSave))
        );
        let retry = || {
            g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, state.generation)
                .unwrap()
        };
        inject("queue.json", Fault::Read, || {
            assert_eq!(retry().generation, state.generation)
        });
        assert_ne!(retry().generation, state.generation);
        g.t = target(&g.r, &g.store, g.key);
        let held = g.q();
        assert_eq!(held.head, q.head);
        assert_eq!(held.results, q.results);
        assert_eq!(g.frames().len(), 1);
        assert!(!g.action(Resume { version }));
        if claimed {
            assert_eq!(held.items[0]["executionId"], q.items[0]["executionId"]);
            assert_eq!(held.items[0]["state"], "unknown");
            assert!(!g.action(Resume {
                version: held.version
            }));
        } else {
            assert_eq!(held.paused.as_deref(), Some("manual"));
            assert!(g.action(Resume {
                version: held.version
            }));
            g.written(2);
        }
        println!(
            "z15 resume {fault:?} claimed={claimed} recovery=+0 explicit=+{}",
            usize::from(!claimed)
        );
        g.r.shutdown();
    }
}

#[test]
fn z08_both_writes_fail_then_close_only_holds() {
    let g = prepare(Task::Plain);
    let before = g.q();
    let counts = flushed(&g.r, g.key);
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    inject("queue.json", Fault::ReplaceTwice, || g.finish("success"));
    assert_eq!(before.version, g.q().version);
    let slot = g.slot();
    {
        let area = locked(&slot);
        assert!(!area.state.execution_ready);
        assert_eq!(area.state.outcome, Some(TurnOutcome::Unknown));
        assert_eq!(area.last_result.unwrap().1, "unknown");
        let s = area.stream.as_ref().unwrap();
        assert_eq!(s.outcome, Some(TurnOutcome::Unknown));
        assert!(
            s.events
                .iter()
                .all(|p| !matches!(p.event, Output::FinalParts { .. }))
        );
    }
    assert!(notices.try_recv().is_err());
    let plan =
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap();
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
    let q = g.q();
    assert_eq!(q.head, before.head);
    assert_eq!(q.items[0]["state"], "unknown");
    assert!(q.results.is_empty() && q.pending_reports.is_empty());
    assert_eq!(
        notices.try_iter().map(|e| e.kind).collect::<Vec<_>>(),
        [Kind::Unknown]
    );
    assert_eq!(flushed(&g.r, g.key), counts);
    g.r.shutdown();
}

#[test]
fn z08_append_failure() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        exercise(task, Some(Fault::Full), false);
    }
}
#[test]
fn z08_queue_replace_failure() {
    for task in [Task::Legacy, Task::Plain, Task::Cc] {
        exercise(task, Some(Fault::Replace), false);
    }
}
#[test]
fn z08_close_before_result() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        for step in [Fault::Replace, Fault::Full] {
            exercise(task, Some(step), true);
        }
    }
}
#[test]
fn z08_readback_failure() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        exercise(task, Some(Fault::ReadAfterSave), false);
    }
}
#[test]
fn z08_directory_barrier() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        exercise(task, Some(Fault::Directory), false);
    }
}
#[test]
fn z08_controls() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        exercise(task, None, false);
    }
}
#[test]
fn z08_review_notifies_once() {
    for enabled in [true, false] {
        let g = Gated::new();
        g.next(2);
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(enabled, false, false);
        let counts = flushed(&g.r, g.key);
        locked(&g.slot()).stream.as_mut().unwrap().flow_effect = true;
        g.finish("success");
        let q = g.q();
        assert_eq!(q.items[0]["state"], "unknown");
        assert_eq!(q.items[0]["physicalOutcome"], "succeeded");
        assert_eq!(g.view()["batch"]["completed"], 0);
        let plan =
            g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
                .unwrap();
        g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
            .unwrap();
        let kinds = notices.try_iter().map(|n| n.kind).collect::<Vec<_>>();
        println!("review enabled={enabled} frames={counts:?} notices={kinds:?}");
        assert_eq!(kinds, vec![Kind::Unknown; usize::from(enabled)]);
        assert_eq!(
            g.store
                .activity
                .rows()
                .iter()
                .filter(|e| e.kind == Kind::Unknown)
                .count(),
            1
        );
        assert_eq!(flushed(&g.r, g.key), counts);
        assert_eq!(g.q().version, q.version);
        g.r.shutdown();
    }
}
#[test]
fn z08_readback_failure_with_waiting_successor() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        let g = prepare(task);
        g.tail();
        let counts = flushed(&g.r, g.key);
        let before = g.q();
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        inject("queue.json", Fault::ReadAfterSave, || g.finish("success"));
        let q = g.q();
        assert!(q.head.is_none());
        assert_eq!(
            q.paused.as_deref(),
            Some("manual"),
            "{task:?}: successor left without recovery"
        );
        assert_eq!(q.results.len(), usize::from(task == Task::Plain));
        if task != Task::Plain {
            assert_eq!(q.items[0]["flowDone"], 1);
        }
        assert_eq!(
            q.items.last().unwrap()["itemId"],
            before.items.last().unwrap()["itemId"]
        );
        assert_eq!(flushed(&g.r, g.key), counts);
        let slot = g.slot();
        assert!(locked(&slot).flow_ticket.is_none());
        assert_eq!(locked(&slot).state.outcome, Some(TurnOutcome::Succeeded));
        let events = notices.try_iter().map(|e| e.kind).collect::<Vec<_>>();
        assert_eq!(
            events,
            vec![Kind::Succeeded; usize::from(task == Task::Plain)]
        );
        println!(
            "unpaused {task:?} readback fault: frames={counts:?}, delta=0, notices={events:?}, version_delta={}",
            q.version - before.version
        );
        g.r.shutdown();
    }
}

fn waiting_recovery(task: Task, during_close: bool) {
    let mut g = prepare(task);
    // Hold the successor until we have inspected its written checkpoint.
    g.r.submit_text(&g.store, input(&g.store, g.t, "hold"))
        .unwrap();
    let before = g.q();
    let counts = flushed(&g.r, g.key);
    let slot = g.slot();
    let owner = locked(&slot).stream.as_ref().unwrap().owner;
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    if during_close {
        let plan =
            g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
                .unwrap();
        g.finish("success");
        inject("queue.json", Fault::Read, || {
            g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
                .unwrap();
        });
    } else {
        let session = locked(&slot).process.as_ref().unwrap().session;
        let frame = json!({"type":"result", "executionId":owner.execution_id, "uuid":Uuid::new_v4(),
            "session_id":session, "is_error":false, "subtype":"success"});
        inject("queue.json", Fault::ReadTwiceAfterSave, || {
            locked(&slot).apply(&frame).unwrap();
        });
        // A delayed duplicate arrives through the pipe reader after teardown.
        locked(&slot).receive(owner.generation, Ok(frame));
    }
    let state = locked(&slot).state.clone();
    assert_eq!(state.outcome, Some(TurnOutcome::Succeeded));
    assert_eq!(state.status, Status::Failed, "{task:?}: no retry entry");
    assert!(!state.execution_ready && locked(&slot).flow_recovery.is_some());
    let committed = g.q();
    assert_eq!(committed.version, before.version + 1);
    assert_eq!(committed.results.len(), usize::from(task == Task::Plain));
    assert!(committed.head.is_none() && committed.paused.is_none());
    if task == Task::Legacy {
        assert_eq!(committed.items[0]["flowDone"], 1);
    }
    assert_eq!(flushed(&g.r, g.key), counts);
    let packets = g.r.observe_view(owner).unwrap().0;
    let terminals: Vec<_> = packets
        .iter()
        .filter_map(|p| match p.event {
            Output::Terminal { outcome } => Some(outcome),
            _ => None,
        })
        .collect();
    assert_eq!(terminals, [TurnOutcome::Succeeded]);
    let retry = || {
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, state.generation)
            .unwrap()
    };
    inject("queue.json", Fault::Replace, || {
        assert_eq!(retry().generation, state.generation)
    });
    assert_ne!(retry().generation, state.generation);
    g.t = target(&g.r, &g.store, g.key);
    let held = g.q();
    assert_eq!(held.version, committed.version + 1);
    assert_eq!(held.paused.as_deref(), Some("manual"));
    assert_eq!(held.items, committed.items);
    assert_eq!(held.results, committed.results);
    assert_eq!(held.submissions, committed.submissions);
    assert_eq!(g.frames().len(), counts[0]);
    let successes = notices
        .try_iter()
        .filter(|n| n.kind == Kind::Succeeded)
        .count();
    assert_eq!(successes, usize::from(task == Task::Plain));
    assert!(g.action(Resume {
        version: held.version
    }));
    assert!(!g.action(Resume {
        version: held.version
    }));
    g.written(counts[0] + 1);
    println!(
        "waiting {task:?} close={during_close} frames={counts:?} terminal={terminals:?} successes={successes} recovery=+0 resume=+1"
    );
    g.r.shutdown();
}

#[test]
fn z12_waiting_plain_double_read() {
    waiting_recovery(Task::Plain, false);
}

#[test]
fn z12_waiting_legacy_double_read() {
    waiting_recovery(Task::Legacy, false);
}

#[test]
fn z12_waiting_cancel_read() {
    waiting_recovery(Task::Plain, true);
}

#[test]
fn z08_close_confirm_cannot_repeat_lost_commit() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        let mut g = prepare(task);
        let before = g.q();
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        let plan =
            g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
                .unwrap();
        inject("queue.json", Fault::Replace, || g.finish("success"));
        let counts = flushed(&g.r, g.key);
        assert!(
            g.r.finish_close(&g.store, &mut g.startup, g.key.0, plan.intent.token)
                .is_err()
        );
        let after = g.q();
        assert_eq!(after.head, before.head);
        assert_eq!(after.items[0]["state"], "unknown");
        assert_eq!(after.items[0]["flowDone"], before.items[0]["flowDone"]);
        assert_eq!(after.results, before.results);
        assert_eq!(
            notices.try_iter().map(|n| n.kind).collect::<Vec<_>>(),
            [Kind::Unknown]
        );
        assert_eq!(flushed(&g.r, g.key), counts);
        g.r.shutdown();
    }
}

#[test]
fn z08_disconnected_notification_does_not_repeat() {
    let g = prepare(Task::Plain);
    g.store.activity.configure(true, false, false);
    drop(g.store.activity.subscribe());
    g.finish("success");
    let q = g.q();
    assert_eq!(q.results.len(), 1);
    let notices = g.store.activity.subscribe();
    let plan =
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap();
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
    assert!(notices.try_recv().is_err());
    assert_eq!(g.q().version, q.version);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z16_double_write_review_then_claim_cut() {
    let mut g = prepare(Task::Plain);
    g.tail();
    let execution = serde_json::from_value(g.q().items[0]["executionId"].clone()).unwrap();
    inject("queue.json", Fault::ReplaceTwice, || g.finish("success"));
    let old = locked(&g.slot()).state.clone();
    assert!(old.recovery_pending);
    g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, old.generation)
        .unwrap();
    g.t = target(&g.r, &g.store, g.key);
    let version = g.q().version;
    locked(&g.slot()).cut = Some(crate::runtime::tests::checkpoints::Cut::Claimed);
    assert!(g.action(Review {
        execution_id: execution,
        version,
        keep_paused: false
    }));
    let q = g.q();
    assert_eq!(q.results.len(), 1);
    assert_eq!(q.results[0]["executionId"], json!(execution));
    assert_eq!(q.results[0]["reviewed"], true);
    let v = json!(g.startup.view(&g.store, g.key.0, g.key.1).unwrap());
    assert_eq!(v["reviewDecision"]["action"], "review");
    assert_eq!(v["reviewDecision"]["executionId"], json!(execution));
    let next = q.items[0]["executionId"].clone();
    assert!(next.is_string() && next != json!(execution));
    let state = locked(&g.slot()).state.clone();
    assert!(state.failure.is_some());
    g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, state.generation)
        .unwrap();
    let held = g.q();
    assert_eq!(held.items[0]["state"], "unknown");
    assert_eq!(held.items[0]["executionId"], next);
    assert_eq!(held.results, q.results);
    assert_eq!(g.frames().len(), 1);
    println!("z16 double write -> review -> claimed cut: distinct holds, results=1 user=1 extra=0");
    g.r.shutdown();
}
