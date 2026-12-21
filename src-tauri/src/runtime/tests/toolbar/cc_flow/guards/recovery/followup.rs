//! Deterministic local gate, post-commit and successor evidence regressions.
use super::*;
use crate::storage::CloseKind;

fn start_peer(g: &mut Gated) {
    g.key.1 = Area::Parallel;
    g.t = target(&g.r, &g.store, g.key);
    let mut req = input(&g.store, g.t, "@llsccai-task fixture-gated");
    req.workflow = true;
    g.id = g.r.submit_text(&g.store, req).unwrap().item_id;
    g.written(1);
    assert!(g.tool(task_mcp::CREATE, proposal("")));
    g.finish("success");
}

#[test]
fn z13_checkpoint_and_both_cancel_writes_fail() {
    let mut g = Gated::pending("@llsccai-task fixture-gated", true);
    assert!(g.tool(task_mcp::CREATE, proposal("")));
    let main = g.t;
    start_peer(&mut g);
    let second = g.epoch();
    g.key.1 = Area::Main;
    g.t = main;
    let slot = g.slot();
    let owner = locked(&slot).stream.as_ref().unwrap().owner;
    let plan =
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap();
    inject("queue.json", Fault::ReadAfterSave, || g.finish("success"));
    let first = g.epoch();
    inject("queue.json", Fault::ReplaceTwice, || {
        g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
            .unwrap();
    });
    let packets = g.r.observe_view(owner).unwrap().0;
    let ends: Vec<_> = packets
        .iter()
        .filter_map(|p| match p.event {
            Output::Terminal { outcome } => Some(outcome),
            _ => None,
        })
        .collect();
    assert_eq!(ends, [TurnOutcome::Succeeded]);
    for (area, epoch) in [(Area::Main, first), (Area::Parallel, second)] {
        g.key.1 = area;
        let state = locked(&g.slot()).state.clone();
        assert_eq!(state.status, Status::Failed);
        let q = g.q();
        assert_eq!(q.submissions[0]["attempts"][0]["status"], "succeeded");
        assert!(q.paused.is_none() && q.results.is_empty() && q.head.is_none());
        let next =
            g.r.retry(&g.store, &g.startup, g.key.0, area, state.generation)
                .unwrap();
        assert_ne!(next.generation, state.generation);
        ready(&g.r, g.key);
        g.tick(epoch);
        assert_eq!(g.q().paused.as_deref(), Some("manual"));
        assert_eq!(q.submissions, g.q().submissions);
        assert_eq!(g.frames().len(), 1);
    }
    println!(
        "close checkpoint read fault, both pause writes failed, both recovered manual, frames=1/1 old wakes +0"
    );
    g.r.shutdown();
}

#[test]
fn z12_cancel_isolates_both_areas_and_exit() {
    for (bad, fault, exit) in [
        (Area::Main, Fault::Read, false),
        (Area::Parallel, Fault::Replace, false),
        (Area::Main, Fault::Directory, false),
        (Area::Main, Fault::Replace, true),
    ] {
        let mut g = Gated::new();
        let project = g.key.0;
        let first = g.epoch();
        start_peer(&mut g);
        let second = g.epoch();
        let path = if bad == Area::Main {
            "main/queue.json"
        } else {
            "parallel/queue.json"
        };
        if exit {
            let plans = g.r.begin_exit(&g.store).unwrap();
            inject(path, fault, || {
                g.r.resolve_exit(&g.store, &mut g.startup, &plans, false)
                    .unwrap()
            });
            assert_eq!(g.r.retry_exit(&g.store, &mut g.startup).unwrap(), None);
        } else {
            let plan =
                g.r.begin_close(&g.store, project, CloseKind::Close)
                    .unwrap();
            let cancel = || g.r.cancel_close(&g.store, project, plan.intent.token);
            inject(path, fault, || {
                assert!(cancel().unwrap().closing.is_none());
            });
            assert!(cancel().is_err());
        }
        for (area, epoch) in [(Area::Main, first), (Area::Parallel, second)] {
            g.key.1 = area;
            let slot = g.slot();
            let state = locked(&slot).state.clone();
            assert!(!locked(&slot).flow_closing);
            assert!(locked(&slot).flow_ticket.is_none());
            g.tick(epoch);
            if area == bad && state.failure.is_some() {
                assert_eq!(state.status, Status::Failed);
                assert!(!state.execution_ready);
                assert!(locked(&slot).flow_recovery.is_some());
                let next =
                    g.r.retry(&g.store, &g.startup, project, area, state.generation)
                        .unwrap();
                assert_ne!(state.generation, next.generation);
                assert_eq!(
                    g.r.retry(&g.store, &g.startup, project, area, state.generation)
                        .unwrap()
                        .generation,
                    next.generation
                );
                ready(&g.r, g.key);
            } else {
                assert!(state.failure.is_none());
            }
            assert_eq!(g.q().paused.as_deref(), Some("manual"));
            assert_eq!(g.q().items[0]["continuation"]["epoch"], json!(epoch));
            assert_eq!(g.frames().len(), 1);
            assert!(g.q().head.is_none() && g.q().results.is_empty());
        }
        println!("cancel {bad:?}/{fault:?} exit={exit} both manual, late wake +0, users=1/1");
        g.r.shutdown();
    }
}

#[test]
fn z15_cancel_readback_and_exit_retry() {
    for kind in [
        CloseKind::Close,
        CloseKind::Archive,
        CloseKind::Remove,
        CloseKind::Exit,
    ] {
        let mut g = Gated::new();
        let first = g.epoch();
        start_peer(&mut g);
        let second = g.epoch();
        let id = g.key.0;
        if kind == CloseKind::Exit {
            let plans = g.r.begin_exit(&g.store).unwrap();
            assert!(plans.len() > 1);
            inject("projects", Fault::DirectoryThenRead, || {
                assert!(
                    g.r.resolve_exit(&g.store, &mut g.startup, &plans, false)
                        .is_err()
                )
            });
            assert_eq!(
                g.r.retry_exit(&g.store, &mut g.startup).unwrap(),
                Some(false)
            );
            assert_eq!(g.r.retry_exit(&g.store, &mut g.startup).unwrap(), None);
        } else {
            let plan = g.r.begin_close(&g.store, id, kind).unwrap();
            let cancel = || g.r.cancel_close(&g.store, id, plan.intent.token);
            inject("projects", Fault::DirectoryThenRead, || {
                assert!(cancel().is_err())
            });
            assert!(g.r.cancel_close(&g.store, id, Uuid::new_v4()).is_err());
            inject("projects", Fault::Directory, || assert!(cancel().is_err()));
            assert!(locked(&g.slot()).flow_closing);
            assert!(cancel().is_ok());
            assert!(cancel().is_err());
        }
        for (area, epoch) in [(Area::Main, first), (Area::Parallel, second)] {
            g.key.1 = area;
            g.tick(epoch);
            assert_eq!(g.frames().len(), 1);
            assert!(!locked(&g.slot()).flow_closing);
            assert_eq!(g.q().paused.as_deref(), Some("manual"));
        }
        println!("z15 gate {kind:?} peer recovered, stale wakes +0");
        g.r.shutdown();
    }
}

#[test]
fn z15_gate_late_sync_failure() {
    let g = Gated::new();
    let plan =
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap();
    let cancel = || g.r.cancel_close(&g.store, g.key.0, plan.intent.token);
    inject("projects", Fault::DirectoryTwice, || {
        assert!(cancel().is_err())
    });
    // Inspect the physical replacement, not the sidebar's gated projection.
    let bytes = fs::read(
        g._dir
            .path()
            .join(format!("data/projects/{}.json", g.key.0)),
    )
    .unwrap();
    let disk_open = serde_json::from_slice::<crate::storage::Project>(&bytes)
        .unwrap()
        .closing
        .is_none();
    assert!(
        g.store
            .list_projects()
            .unwrap()
            .iter()
            .any(|p| p.project_id == g.key.0 && p.closing == Some(plan.intent))
    );
    let retry = cancel().err();
    let closing = locked(&g.slot()).flow_closing;
    println!("z15 gate disk_released={disk_open} retry_error={retry:?} closing={closing}");
    g.r.shutdown();
    assert!(disk_open && retry.is_none() && !closing);
}

#[test]
fn z12_cancel_gate_and_checkpoint_during_dialog() {
    let g = Gated::pending("@llsccai-task fixture-gated", true);
    assert!(g.tool(task_mcp::CREATE, proposal("")));
    let plan =
        g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
            .unwrap();
    g.finish("success");
    let cancel = || g.r.cancel_close(&g.store, g.key.0, plan.intent.token);
    inject("projects", Fault::Replace, || assert!(cancel().is_err()));
    assert!(locked(&g.slot()).flow_closing);
    assert_eq!(
        g.store
            .list_projects()
            .unwrap()
            .into_iter()
            .find(|p| p.project_id == g.key.0)
            .unwrap()
            .closing,
        Some(plan.intent)
    );
    inject("queue.json", Fault::Replace, || {
        cancel().unwrap();
    });
    let state = locked(&g.slot()).state.clone();
    if state.failure.is_some() {
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, state.generation)
            .unwrap();
        ready(&g.r, g.key);
    }
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    assert!(cancel().is_err());
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

fn checkpoint(fault: Fault) {
    let mut g = Gated::new();
    g.next(2);
    g.finish("success");
    g.next(3);
    let before = g.q();
    assert_eq!(before.items[0]["flowAttempt"]["retriesUsed"], 1);
    let slot = g.slot();
    let owner = locked(&slot).stream.as_ref().unwrap().owner;
    let frames = flushed(&g.r, g.key);
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    if fault == Fault::ReplaceAfterSave {
        locked(&slot).cut = Some(Cut::Arm);
    }
    let frame = {
        let a = locked(&slot);
        json!({"type":"result","executionId":a.current,"uuid":Uuid::new_v4(),"session_id":a.process.as_ref().unwrap().session,"is_error":false,"subtype":"success"})
    };
    inject("queue.json", fault, || {
        locked(&slot).apply(&frame).unwrap();
    });
    let q = g.q();
    assert_eq!(q.version, before.version + 1);
    assert_eq!(q.submissions[0]["attempts"][2]["status"], "succeeded");
    assert!(q.results.is_empty() && q.head.is_none());
    let state = locked(&slot).state.clone();
    assert_eq!(state.status, Status::Failed);
    assert_eq!(state.outcome, Some(TurnOutcome::Succeeded));
    assert!(locked(&slot).flow_recovery.is_some());
    locked(&slot).receive(state.generation, Ok(frame));
    let packets = g.r.observe_view(owner).unwrap().0;
    let ends = packets
        .iter()
        .filter_map(|p| {
            if let Output::Terminal { outcome } = p.event {
                Some(outcome)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(ends, [TurnOutcome::Succeeded]);
    assert_eq!(
        packets
            .iter()
            .filter(|p| matches!(p.event, Output::TaskState { .. }))
            .count(),
        1
    );
    assert!(
        !packets
            .iter()
            .any(|p| matches!(p.event, Output::FinalParts { .. }))
    );
    assert_eq!(frames, flushed(&g.r, g.key));
    assert!(
        !notices
            .try_iter()
            .any(|n| n.kind == crate::storage::activity::Kind::Succeeded)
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
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    assert_eq!(g.q().items[0]["continuation"], q.items[0]["continuation"]);
    assert_eq!(g.frames().len(), 3);
    g.tick(g.epoch());
    let stale = g.resume(IDS[0]);
    assert!(g.action(g.resume(IDS[0])));
    assert!(!g.action(stale));
    g.written(4);
    assert_eq!(g.q().items[0]["flowAttempt"]["retriesUsed"], 2);
    println!(
        "checkpoint {fault:?} terminal={ends:?} frames={frames:?} recovery=+0 explicit=+1 retries=1->2 results=0"
    );
    g.r.shutdown();
}
#[test]
fn z12_checkpoint_read_twice() {
    checkpoint(Fault::ReadTwiceAfterSave);
}
#[test]
fn z12_checkpoint_arm_and_pause() {
    checkpoint(Fault::ReplaceAfterSave);
}

#[test]
fn z12_review_binds_only_a_verified_successor() {
    let g = Gated::new();
    let slot = g.slot();
    let epoch = g.epoch();
    locked(&slot).cut = Some(Cut::Claimed);
    let _ = locked(&slot).wake_flow(epoch, Instant::now() + Duration::from_secs(6));
    let mut q = g.q();
    let successor = q.items[0]["executionId"].clone();
    // The process poll must not tag a pre-write failure with the previous execution.
    assert_eq!(
        json!(locked(&slot).state.execution)["executionId"],
        successor
    );
    let view = || json!(g.startup.view(&g.store, g.key.0, g.key.1).unwrap());
    let state = view();
    let prior = state["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(prior["requestTrace"]["task"]["phase"], "review");
    assert_eq!(
        prior["reviewSuccessor"],
        json!({"format":1,"executionId":successor,"generation":g.t.generation,"turn":2})
    );
    assert!(state.get("submissions").is_none() && state["queue"].get("submissions").is_none());
    assert_eq!(g.q().version, q.version);
    assert_eq!(g.frames().len(), 1);
    let session = g.store.session(g.key.0, g.key.1).unwrap();
    for kind in [
        "foreign",
        "duplicate",
        "ordinal",
        "execution",
        "uncommitted",
    ] {
        q.version += 1;
        let mut changed = q.clone();
        match kind {
            "foreign" => changed.submissions[0]["projectId"] = json!(Uuid::new_v4()),
            "duplicate" => changed.submissions.push(q.submissions[0].clone()),
            "ordinal" => changed.items[0]["displayTurn"] = json!(3),
            "execution" => {
                changed.submissions[0]["execution"]["executionId"] = json!(Uuid::new_v4())
            }
            _ => changed.submissions[0]["attempts"][0]["status"] = json!("unknown"),
        }
        session.save_queue(&changed).unwrap();
        if let Ok(v) = g.startup.view(&g.store, g.key.0, g.key.1) {
            assert!(
                json!(v)["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|r| r.get("reviewSuccessor").is_none()),
                "{kind}"
            );
        }
    }
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}
