//! Cross the actual append/queue and display-sidecar boundaries; no synthetic success writes.
use super::*;

fn sidecar(g: &Gated) -> std::path::PathBuf {
    g._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/native-todos.json")
}
fn update(g: &Gated, key: &str, text: &str) {
    call(g, key, todo(text), "main");
    result(g, key, false);
}
fn corrupt(g: &Gated) -> Vec<u8> {
    let path = sidecar(g);
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["snapshot"]["revision"] = json!(9007199254740991_u64);
    let bad = serde_json::to_vec(&value).unwrap();
    fs::write(&path, &bad).unwrap();
    bad
}
#[test]
fn z13_clear_lost_append_and_restore_todos() {
    let mut g = Gated::new();
    g.next(2);
    update(&g, "first", "old");
    let bad = corrupt(&g);
    let lost = g.q().items[0]["executionId"].clone();
    super::super::recovery::answer(&g, "not persisted");
    inject("messages.jsonl", Fault::Full, || g.finish("success"));
    assert_eq!(g.q().items[0]["state"], "unknown");
    assert!(!g.action(clear(&g)));
    assert!(g.action(RetryStep {
        execution_id: serde_json::from_value(lost.clone()).unwrap(),
        version: g.q().version
    }));
    let before = g.q();
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    assert!(g.action(clear(&g)));
    let saved = snapshot(&g);
    let row = saved["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(row["clearTail"], json!([lost]));
    assert_eq!(last(&saved)["viewRevision"], 3_000_000);
    assert_eq!(last(&saved)["phase"], "cleared");
    assert!(!saved.to_string().contains("not persisted"));
    assert!(saved["nativeTodos"].is_null());
    assert_eq!(fs::read(sidecar(&g)).unwrap(), bad);
    assert_eq!(g.q().version, before.version + 1);
    assert!(g.q().results.is_empty() && g.q().pending_reports.is_empty());
    assert!(notices.try_recv().is_err());
    assert_eq!(g.frames().len(), 2);
    g.r.submit_text(&g.store, input(&g.store, g.t, "hold"))
        .unwrap();
    g.written(3);
    let stable = g.q();
    update(&g, "restore", "fresh");
    let recovered = snapshot(&g);
    assert_eq!(recovered["nativeTodos"]["todos"][0]["content"], "fresh");
    assert_eq!(
        recovered["messages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == row["id"])
            .unwrap(),
        row
    );
    assert_eq!(g.q().version, stable.version);
    assert_eq!(g.frames().len(), 3);
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    let after = snapshot(&g);
    assert_eq!(after["nativeTodos"], recovered["nativeTodos"]);
    assert!(after["messages"].as_array().unwrap().contains(row));
    println!(
        "clear gap=1 revision=3000000 clear frames=+0 results=0 notices=0; fresh todos, restart preserved"
    );
}
#[test]
fn z13_todos_repair_does_not_trust_old_revision() {
    let g = Gated::pending("hold", false);
    let initial = g.q();
    let frames = flushed(&g.r, g.key);
    let path = sidecar(&g);
    let read = || snapshot(&g)["nativeTodos"].clone();
    update(&g, "first", "old");
    update(&g, "second", "old two");
    assert_eq!(read()["revision"], 2);
    let bad = corrupt(&g);
    assert!(read().is_null());
    let owner = locked(&g.slot()).stream.as_ref().unwrap().owner;
    let replay = || {
        let packets = g.r.observe_view(owner).unwrap().0;
        assert!(
            packets
                .iter()
                .enumerate()
                .all(|(i, p)| p.sequence == i as u64 + 1)
        );
        packets
            .iter()
            .filter_map(|p| match &p.event {
                Output::NativeTodos { snapshot } => Some(json!(snapshot)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(
        replay().is_empty(),
        "damaged sidecar replayed superseded todos"
    );
    call(&g, "denied", todo("rejected"), "main");
    result(&g, "denied", true);
    call(&g, "bad", todo("wrong"), "mismatch");
    result(&g, "bad", false);
    assert_eq!(fs::read(&path).unwrap(), bad);
    update(&g, "third", "repaired");
    let first = read();
    assert_eq!(first["todos"][0]["content"], "repaired");
    assert_eq!(first["revision"], 1);
    let epoch = first["rebuild"].as_u64().unwrap();
    assert!(epoch > 0);
    update(&g, "fourth", "next");
    assert_eq!(read()["revision"], 2);
    assert_eq!(read()["rebuild"], epoch);
    let bad = corrupt(&g);
    inject("native-todos.json", Fault::Replace, || {
        update(&g, "lost", "lost")
    });
    assert_eq!(fs::read(&path).unwrap(), bad);
    call(&g, "empty", json!({"todos":[]}), "main");
    result(&g, "empty", false);
    let empty = read();
    assert_eq!(empty["todos"], json!([]));
    assert!(empty["rebuild"].as_u64().unwrap() > epoch);
    assert_eq!(empty["revision"], 1);
    assert_eq!(replay(), vec![empty]);
    assert_eq!(json!(g.q()), json!(initial));
    assert_eq!(flushed(&g.r, g.key), frames);
    println!("todo repair revision=1→2; second repair empty; queue +0 frames +0");
    g.r.shutdown();
}
#[test]
fn z13_old_todo_schema_io_and_damaged_content() {
    let g = Gated::pending("hold", false);
    let path = sidecar(&g);
    let legacy = json!({"format":1,"projectId":g.key.0,"queueId":g.t.queue_id,"contextGeneration":0,"revision":87,"todos":[],"truncated":false});
    let saved = json!({"schemaVersion":1,"snapshot":legacy,"proof":crate::storage::digest(legacy.to_string().as_bytes())});
    let bytes = serde_json::to_vec(&saved).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(snapshot(&g)["nativeTodos"], legacy);
    inject("native-todos.json", Fault::Read, || {
        update(&g, "io", "not persisted")
    });
    assert_eq!(fs::read(&path).unwrap(), bytes);
    result(&g, "io", false);
    let entries = g.store.activity.rows();
    assert_eq!(
        entries
            .iter()
            .filter(|e| e.kind == crate::storage::activity::Kind::TodoSaveError)
            .count(),
        1
    );
    assert!(!json!(entries).to_string().contains("not persisted"));
    update(&g, "valid", "normal");
    assert_eq!(snapshot(&g)["nativeTodos"]["revision"], 88);
    let mut broken = legacy;
    broken["todos"] = json!([{"content":"not accepted","status":"unknown"}]);
    let body = json!({"schemaVersion":1,"snapshot":broken,"proof":crate::storage::digest(broken.to_string().as_bytes())});
    fs::write(&path, body.to_string()).unwrap();
    assert!(snapshot(&g)["nativeTodos"].is_null());
    update(&g, "recover", "only new content");
    let next = snapshot(&g)["nativeTodos"].clone();
    assert_eq!(next["revision"], 1);
    assert_eq!(next["rebuild"], 1);
    assert_eq!(next["todos"][0]["content"], "only new content");
    let counter = path.with_file_name("native-todos-counter.json");
    let previous = fs::read(&counter).unwrap();
    fs::write(&counter, b"{}").unwrap();
    let good = fs::read(&path).unwrap();
    update(&g, "uncertain", "blocked");
    assert_eq!(fs::read(&path).unwrap(), good);
    fs::write(&counter, previous).unwrap();
    update(&g, "safe", "trusted");
    assert_eq!(snapshot(&g)["nativeTodos"]["revision"], 2);
    g.r.shutdown();
}

#[test]
fn z13_pause_readback_matches_head_and_retry_budget() {
    for reason in ["manual", "cancel", "read"] {
        let g = Gated::new();
        let old = snapshot(&g);
        let epoch = g.epoch();
        let before = g.q();
        match reason {
            "manual" => assert!(g.action(Pause {
                version: before.version
            })),
            "cancel" => {
                let plan =
                    g.r.begin_close(&g.store, g.key.0, crate::storage::CloseKind::Close)
                        .unwrap();
                g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
                    .unwrap();
            }
            _ => inject("queue.json", Fault::Read, || g.tick(epoch)),
        }
        let paused = snapshot(&g);
        assert_eq!(last(&old)["phase"], "betweenSteps");
        assert_eq!(last(&paused)["phase"], "paused");
        assert_eq!(last(&old)["viewRevision"], last(&paused)["viewRevision"]);
        assert_eq!(g.q().version, before.version + 1);
        assert_eq!(
            g.q().items[0]["continuation"],
            before.items[0]["continuation"]
        );
        g.tick(epoch);
        assert_eq!(g.frames().len(), 1);
        assert!(g.action(g.resume(IDS[0])));
        g.written(2);
        println!("pause {reason} same revision, version=+1, late=+0 explicit=+1");
        g.r.shutdown();
    }
}

#[test]
fn z13_todos_foreign_and_unknown_are_not_repaired() {
    let g = Gated::pending("hold", false);
    update(&g, "first", "original");
    let path = sidecar(&g);
    let original = fs::read(&path).unwrap();
    for k in [
        "schemaVersion",
        "format",
        "projectId",
        "queueId",
        "contextGeneration",
    ] {
        let mut doc: Value = serde_json::from_slice(&original).unwrap();
        match k {
            "schemaVersion" => doc[k] = json!(99),
            "projectId" | "queueId" => doc["snapshot"][k] = json!(Uuid::new_v4()),
            _ => doc["snapshot"][k] = json!(99),
        }
        let bytes = serde_json::to_vec(&doc).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(snapshot(&g)["nativeTodos"].is_null());
        update(&g, k, "must not replace");
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, &original).unwrap();
    let link = path.with_extension("link");
    fs::hard_link(&path, &link).unwrap();
    update(&g, "link", "blocked");
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::remove_file(link).unwrap();
    update(&g, "ok", "safe");
    assert_eq!(snapshot(&g)["nativeTodos"]["revision"], 2);
    g.r.shutdown();
}

#[test]
fn z19_saved_review_keeps_body_and_phase() {
    let mut g = Gated::new();
    g.next(2);
    let id = g.q().items[0]["executionId"].clone();
    super::super::recovery::answer(&g, "saved E2");
    inject("queue.json", Fault::Replace, || g.finish("success"));
    let held = snapshot(&g);
    assert_eq!(last(&held)["phase"], "review");
    assert_eq!(last(&held)["viewRevision"], 2_999_999);
    let frames = flushed(&g.r, g.key);
    assert!(g.action(RetryStep {
        execution_id: serde_json::from_value(id.clone()).unwrap(),
        version: g.q().version,
    }));
    let paused = snapshot(&g);
    assert_eq!(paused["reviewDecision"]["executionId"], id);
    assert_eq!(last(&paused)["phase"], "paused");
    assert_eq!(last(&paused)["viewRevision"], 2_999_999);
    let body =
        |view: &Value| view["messages"].as_array().unwrap().last().unwrap()["segments"].clone();
    assert!(body(&paused).to_string().contains("saved E2"));
    assert_eq!(body(&paused), body(&held));
    assert_eq!(flushed(&g.r, g.key), frames);
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    assert_eq!(last(&snapshot(&g))["phase"], "paused");
}

#[test]
fn z19_two_reviewed_gaps_and_cold_clear() {
    let mut g = Gated::new();
    g.next(2);
    let mut lost = Vec::new();
    for turn in 2..=3 {
        let id = g.q().items[0]["executionId"].clone();
        super::super::recovery::answer(&g, "not persisted");
        inject("messages.jsonl", Fault::Full, || g.finish("success"));
        let held = snapshot(&g);
        assert_eq!(last(&held)["phase"], "review");
        assert_eq!(last(&held)["viewRevision"], 1_999_999);
        let version = g.q().version;
        assert!(g.action(RetryStep {
            execution_id: serde_json::from_value(id.clone()).unwrap(),
            version,
        }));
        let view = snapshot(&g);
        assert_eq!(view["reviewDecision"]["version"], version + 1);
        assert_eq!(view["reviewDecision"]["executionId"], id);
        assert_eq!(view["reviewDecision"]["turn"], turn);
        assert_eq!(last(&view)["phase"], "paused");
        assert_eq!(last(&view)["viewRevision"], 1_999_999);
        assert!(!view.to_string().contains("not persisted"));
        lost.push(id);
        if turn == 2 {
            assert!(g.action(g.resume(IDS[0])));
            g.written(3);
        }
    }
    let before = g.q();
    let counts = flushed(&g.r, g.key);
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    assert!(g.action(clear(&g)));
    let saved = snapshot(&g);
    let row = saved["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(row["clearTail"], json!(lost));
    assert!(row.get("clearGaps").is_none());
    assert_eq!(row["requestTrace"]["finalSegments"], json!([]));
    assert_eq!(last(&saved)["phase"], "cleared");
    assert_eq!(last(&saved)["viewRevision"], 4_000_000);
    let q = g.q();
    assert_eq!(q.version, before.version + 1);
    assert!(q.results.is_empty() && q.pending_reports.is_empty() && notices.try_recv().is_err());
    assert_eq!(flushed(&g.r, g.key), counts);
    assert_eq!(g.frames().len(), 3);
    for area in [Area::Parallel, Area::Main] {
        g.r.change_conversation(&g.store, &mut g.startup, g.t, None)
            .unwrap();
        g.key.1 = area;
        g.t = target(&g.r, &g.store, g.key);
        g.r.change_conversation(&g.store, &mut g.startup, g.t, Some(q.queue_id))
            .unwrap();
        g.t = target(&g.r, &g.store, g.key);
        assert_eq!(snapshot(&g)["messages"], saved["messages"]);
    }
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    assert_eq!(snapshot(&g)["messages"], saved["messages"]);
    let mut bad = q;
    bad.version += 1;
    bad.submissions[0]["attempts"][2]["reviewGap"]["ordinal"] = json!(2);
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .save_queue(&bad)
        .unwrap();
    assert_ne!(last(&snapshot(&g))["phase"], "cleared");
    println!(
        "z19 E2/E3 missing frames={counts:?} clear version=+1 frames/results/notices/reports=+0 cold=true"
    );
}

#[test]
fn z16_middle_gap_move_and_standalone_rebuild() {
    let mut g = Gated::new();
    g.next(2);
    update(&g, "old", "before");
    corrupt(&g);
    let lost = g.q().items[0]["executionId"].clone();
    super::super::recovery::answer(&g, "live-only");
    inject("messages.jsonl", Fault::Full, || g.finish("success"));
    let review = snapshot(&g);
    assert_eq!(last(&review)["phase"], "review");
    assert_eq!(
        review["messages"].as_array().unwrap().last().unwrap()["reviewSuccessor"]["executionId"],
        lost
    );
    assert!(g.action(RetryStep {
        execution_id: serde_json::from_value(lost.clone()).unwrap(),
        version: g.q().version
    }));
    let paused = snapshot(&g);
    assert_eq!(paused["reviewDecision"]["executionId"], lost);
    assert_eq!(last(&paused)["phase"], "paused");
    assert!(g.action(g.resume(IDS[0])));
    g.written(3);
    let version = g.q().version;
    call(&g, "fresh", todo("repaired"), "main");
    locked(&g.slot())
        .apply(&json!({"type":"tool_result","tool_use_id":"fresh","is_error":false,"content":"ok"}))
        .unwrap();
    let todos = snapshot(&g)["nativeTodos"].clone();
    assert_eq!(todos["todos"][0]["content"], "repaired");
    result(&g, "fresh", false);
    assert_eq!(g.q().version, version);
    super::super::recovery::answer(&g, "saved E3");
    g.finish("success");
    assert_eq!(last(&snapshot(&g))["viewRevision"], 3_999_999);
    let v = g.q().version;
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    assert!(g.action(clear(&g)));
    let saved = snapshot(&g);
    let row = saved["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last(&saved)["phase"], "cleared");
    assert_eq!(last(&saved)["viewRevision"], 4_000_000);
    assert_eq!(
        row["clearGaps"],
        json!({"format":1,"start":1,"entries":[{"ordinal":2,"executionId":lost}]})
    );
    assert!(row.get("clearTail").is_none());
    assert_eq!(saved["nativeTodos"], todos);
    assert!(!saved.to_string().contains("live-only"));
    let q = g.q();
    assert_eq!(q.version, v + 1);
    assert!(q.results.is_empty() && q.pending_reports.is_empty() && notices.try_recv().is_err());
    assert_eq!(g.frames().len(), 3);
    for area in [Area::Parallel, Area::Main] {
        g.r.change_conversation(&g.store, &mut g.startup, g.t, None)
            .unwrap();
        g.key.1 = area;
        g.t = target(&g.r, &g.store, g.key);
        g.r.change_conversation(&g.store, &mut g.startup, g.t, Some(q.queue_id))
            .unwrap();
        g.t = target(&g.r, &g.store, g.key);
        let moved = snapshot(&g);
        assert_eq!(moved["messages"], saved["messages"]);
        assert_eq!(json!(g.q()), json!(q));
        assert_eq!(moved["nativeTodos"], todos);
    }
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    assert_eq!(snapshot(&g)["messages"], saved["messages"]);
    let mut changed = q;
    changed.version += 1;
    changed.submissions[0]["chatArea"] = json!("parallel");
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .save_queue(&changed)
        .unwrap();
    assert_ne!(last(&snapshot(&g))["phase"], "cleared");
    changed.version += 1;
    changed.submissions[0]["chatArea"] = json!("main");
    changed.submissions[0]["attempts"][1]["reviewGap"]["ordinal"] = json!(3);
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .save_queue(&changed)
        .unwrap();
    assert_ne!(last(&snapshot(&g))["phase"], "cleared");
    println!(
        "z16 middle E2 reviewed; E3 saved; clear +1 version +0 frames/results/notices; main-parallel-main/restart stable"
    );
}
