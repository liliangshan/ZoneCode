//! Distinguish a normal stop from loss after a potential external effect.
use super::*;

fn cancel(task: Task, subtype: &str, lost: bool, enabled: bool) {
    let g = prepare(task);
    g.tail();
    let before = g.q();
    let original = &before.items[0];
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(enabled, false, false);
    let slot = g.slot();
    let frames = flushed(&g.r, g.key);
    // Keep the normal cancellation control's ordinary tail paused for inspection.
    if !lost {
        assert!(g.action(Pause {
            version: before.version
        }));
    }
    let baseline = g.q().version;
    {
        let mut area = locked(&slot);
        if lost {
            area.stream.as_mut().unwrap().flow_effect = true;
            area.apply(&json!({"type":"error"})).unwrap();
        }
        if subtype == "error_during_execution" {
            area.interrupt = Some((Uuid::new_v4(), true));
            area.stream.as_mut().unwrap().interrupted = true;
        }
        let frame = json!({"type":"result","executionId":area.current,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session,"is_error":true,"subtype":subtype});
        area.apply(&frame).unwrap();
        area.apply(&frame).unwrap();
    }
    let plan =
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap();
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
    let q = g.q();
    assert_eq!(q.version, baseline + 1);
    assert!(q.paused.is_some());
    assert_eq!(q.items.last(), before.items.last());
    assert_eq!(flushed(&g.r, g.key), frames);
    assert!(locked(&slot).flow_ticket.is_none());
    let kinds = notices.try_iter().map(|n| n.kind).collect::<Vec<_>>();
    println!(
        "cancel {task:?} {subtype} lost={lost} frames={frames:?} delta=0 held={} notices={kinds:?} results={} version=+1",
        q.head == before.head,
        q.results.len()
    );
    if lost {
        assert_eq!(q.head, before.head);
        assert_eq!(q.items[0]["executionId"], original["executionId"]);
        assert_eq!(q.items[0]["state"], "unknown");
        assert_eq!(q.items[0]["flowDone"], original["flowDone"]);
        assert!(q.results.is_empty());
        assert_eq!(kinds, vec![Kind::Unknown; usize::from(enabled)]);
        assert_eq!(locked(&slot).state.outcome, Some(TurnOutcome::Unknown));
        assert!(!g.action(Resume { version: q.version }));
    } else {
        assert!(q.head.is_none());
        assert_eq!(locked(&slot).state.outcome, Some(TurnOutcome::Cancelled));
        if task == Task::Plain {
            assert_eq!(q.results.len(), 1);
            assert_eq!(q.results[0]["status"], "cancelled");
            assert_eq!(kinds, [Kind::Cancelled]);
        } else {
            assert!(q.results.is_empty() && kinds.is_empty());
            assert_eq!(q.items[0]["flowDone"], original["flowDone"]);
            assert_eq!(
                q.submissions[0]["attempts"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()["status"],
                "cancelled"
            );
        }
    }
    g.r.shutdown();
    let startup = g.store.recover_open().unwrap();
    let fresh = controlled(fixture, 5);
    fresh.open(&g.store, &startup, g.key.0);
    ready(&fresh, g.key);
    let after = g.q();
    assert_eq!(after.head, q.head);
    assert_eq!(after.results, q.results);
    assert_eq!(after.items.last(), before.items.last());
    assert!(after.paused.is_some());
    assert_eq!(flushed(&fresh, g.key)[0], 0);
    assert!(notices.try_recv().is_err());
    fresh.shutdown();
}

#[test]
fn z11_close_first_lost_cancel_never_retires_claim() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        let mut g = prepare(task);
        g.tail();
        let before = g.q();
        let frames = flushed(&g.r, g.key);
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        let plan =
            g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
                .unwrap();
        let slot = g.slot();
        {
            let mut area = locked(&slot);
            area.apply(&json!({"type":"assistant","message":{"id":"local","content":[{"type":"tool_use","id":"local-edit","name":"Edit","input":{}}]}})).unwrap();
            area.apply(&json!({"type":"error"})).unwrap();
        }
        g.finish("cancelled");
        assert!(
            g.r.finish_close(&g.store, &mut g.startup, g.key.0, plan.intent.token)
                .is_err()
        );
        let q = g.q();
        assert_eq!(q.head, before.head);
        assert_eq!(q.items[0]["state"], "unknown");
        assert_eq!(q.items[0]["executionId"], before.items[0]["executionId"]);
        assert_eq!(q.items[0]["flowDone"], before.items[0]["flowDone"]);
        assert_eq!(q.items.last(), before.items.last());
        assert_eq!(q.results, before.results);
        assert_eq!(
            notices.try_iter().map(|n| n.kind).collect::<Vec<_>>(),
            [Kind::Unknown]
        );
        assert_eq!(flushed(&g.r, g.key), frames);
        g.r.shutdown();
    }
}

#[test]
fn stop_during_relay_never_erases_an_independent_loss() {
    for lost in [false, true] {
        let g = prepare(Task::Plain);
        let slot = g.slot();
        {
            let mut area = locked(&slot);
            area.interrupt = Some((Uuid::new_v4(), true));
            let stream = area.stream.as_mut().unwrap();
            stream.flow_effect = true;
            stream.interrupted_relay = true;
            stream.interrupted = true;
            if lost {
                area.apply(&json!({"type":"error"})).unwrap();
            }
        }
        g.finish("error_during_execution");
        let q = g.q();
        if lost {
            assert_eq!(q.items[0]["state"], "unknown");
            assert!(q.paused.is_some() && q.results.is_empty());
        } else {
            assert_eq!(q.results[0]["status"], "cancelled");
            assert!(q.paused.is_none() && q.items.is_empty());
        }
        g.r.shutdown();
    }
}

#[test]
fn z11_normal_cancel_does_not_force_review() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        cancel(task, "cancelled", false, true);
    }
}
#[test]
fn z11_cancel_after_loss_holds_every_task() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        for subtype in ["cancelled", "interrupted", "error_during_execution"] {
            cancel(task, subtype, true, subtype != "interrupted");
        }
    }
}
