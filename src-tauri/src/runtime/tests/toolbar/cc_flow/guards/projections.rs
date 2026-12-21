//! Joint disposition and display regressions, using the same gated CLI as Z08/Z09.
use super::*;
use crate::providers::{Answer, RequestSignal};
use crate::storage::tests::{Fault, inject};

mod consistency;
mod flow_generation;
mod followup;
mod tool_results;

fn snapshot(g: &Gated) -> Value {
    json!(g.startup.view(&g.store, g.key.0, g.key.1).unwrap())
}
fn clear(g: &Gated) -> QueueAction {
    let q = g.q();
    ClearFlow {
        item_id: g.id,
        version: q.version,
        revision: q.items[0]["revision"].as_u64().unwrap(),
    }
}
fn last(view: &Value) -> &Value {
    &view["messages"].as_array().unwrap().last().unwrap()["requestTrace"]["task"]
}
#[test]
fn z10_clear_uses_a_durable_disposition_not_absence() {
    for stage in ["planned", "advanced", "exhausted"] {
        let mut g = Gated::new();
        if stage == "advanced" {
            g.next(2);
            assert!(!g.action(clear(&g)));
            assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
            g.finish("success");
        }
        if stage == "exhausted" {
            for n in 2..=5 {
                g.next(n);
                g.finish("success");
            }
        }
        let epoch = g.epoch();
        g.tail();
        let before = g.q();
        let old = snapshot(&g);
        let counts = flushed(&g.r, g.key);
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        let stale = clear(&g);
        let attempt = clear(&g);
        inject("queue.json", Fault::Replace, || assert!(!g.action(attempt)));
        assert_eq!(g.q().version, before.version);
        assert_eq!(g.q().items, before.items);
        assert_eq!(last(&snapshot(&g)), last(&old));
        assert!(g.action(clear(&g)));
        assert!(!g.action(stale));
        g.tick(epoch);
        let after = g.q();
        assert_eq!(after.version, before.version + 1);
        assert_eq!(after.items.len(), 1);
        assert_eq!(after.paused.as_deref(), Some("manual"));
        assert_eq!(
            after.submissions[0]["attempts"],
            before.submissions[0]["attempts"]
        );
        assert!(after.results.is_empty() && after.pending_reports.is_empty());
        let v = snapshot(&g);
        assert_eq!(last(&v)["phase"], "cleared", "{stage}");
        assert_eq!(
            last(&v)["viewRevision"],
            last(&old)["viewRevision"].as_u64().unwrap() + 1
        );
        assert_eq!(v["queue"]["batch"]["completed"], 0);
        assert!(
            v["messages"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|m| m["role"] == "assistant")
                .all(|m| m["requestTrace"]["finalSegments"] == json!([]))
        );
        assert_eq!(flushed(&g.r, g.key), counts);
        assert!(notices.try_recv().is_err());
        g.r.shutdown();
        g.startup = g.store.recover_open().unwrap();
        assert_eq!(last(&snapshot(&g)), last(&v));
        let mut legacy = after.clone();
        legacy.version += 1;
        legacy.submissions[0]
            .as_object_mut()
            .unwrap()
            .remove("cleared");
        g.store
            .session(g.key.0, g.key.1)
            .unwrap()
            .save_queue(&legacy)
            .unwrap();
        assert_ne!(last(&snapshot(&g))["phase"], "cleared");
        println!("clear stage={stage} frames={counts:?} delta=0 version=+1 results=0 notices=0");
    }
}
#[test]
fn z10_clear_after_reviewed_gap_ends_the_visible_anchor() {
    let mut g = Gated::new();
    g.next(2);
    let lost = g.q().items[0]["executionId"].clone();
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    g.r = controlled(fixture, 5);
    g.r.open(&g.store, &g.startup, g.key.0);
    g.t = target(&g.r, &g.store, g.key);
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    assert!(!g.action(clear(&g)));
    assert!(g.action(RetryStep {
        execution_id: serde_json::from_value(lost.clone()).unwrap(),
        version: q.version,
    }));
    let before = g.q();
    assert_eq!(
        before.submissions[0]["attempts"][1]["reviewGap"]["missing"],
        true
    );
    let old = snapshot(&g);
    assert!(g.action(clear(&g)));
    let mut after = g.q();
    assert_eq!(after.version, before.version + 1);
    assert!(after.results.is_empty() && after.pending_reports.is_empty());
    assert_eq!(after.submissions[0]["cleared"]["executionId"], lost);
    let saved = snapshot(&g);
    assert_eq!(last(&saved)["phase"], "cleared");
    assert_eq!(last(&saved)["viewRevision"], 3_000_000);
    assert_eq!(
        saved["messages"].as_array().unwrap().len(),
        old["messages"].as_array().unwrap().len()
    );
    assert_eq!(g.frames().len(), 2);
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    assert_eq!(last(&snapshot(&g)), last(&saved));
    after.version += 1;
    after.submissions[0]["attempts"][1]["reviewGap"]["ordinal"] = json!(1);
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .save_queue(&after)
        .unwrap();
    assert_ne!(last(&snapshot(&g))["phase"], "cleared");
}

fn call(g: &Gated, id: &str, input: Value, origin: &str) -> Uuid {
    let slot = g.slot();
    let mut area = locked(&slot);
    let s = area.stream.as_mut().unwrap();
    let request = Uuid::new_v4();
    let parent = (origin == "child").then_some("agent");
    let a = Answer {
        calls: vec![Call {
            id: id.into(),
            name: "TodoWrite".into(),
            arguments: input.clone(),
        }],
        ..Default::default()
    };
    let msg = request.to_string();
    for signal in [
        RequestSignal::Sending,
        RequestSignal::Response(&msg),
        RequestSignal::Completed(&a),
    ] {
        s.observe_request(s.owner, request, parent, origin == "compact", signal);
    }
    let actual = if origin == "mismatch" {
        todo("not-bound")
    } else {
        input
    };
    if origin == "half" {
        area.apply(&json!({"type":"message_start","message":{"id":msg}}))
            .unwrap();
        area.apply(&json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":id,"name":"TodoWrite","input":{}}})).unwrap();
    } else {
        area.apply(&json!({"type":"assistant","parent_tool_use_id":parent,"message":{"id":msg,"content":[{"type":"tool_use","id":id,"name":"TodoWrite","input":actual}]}})).unwrap();
    }
    request
}
fn result(g: &Gated, id: &str, failed: bool) {
    locked(&g.slot()).apply(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"is_error":failed,"content":"private-result-canary"}]}})).unwrap();
}
fn todo(text: &str) -> Value {
    json!({"todos":[{"content":text,"status":"in_progress","activeForm":"checking"}]})
}
#[test]
fn z10_native_todos_require_exact_success() {
    todo_sequence(Gated::pending("hold", false));
    let cc = Gated::new();
    cc.next(2);
    todo_sequence(cc);
}
fn todo_sequence(g: Gated) {
    let before = g.q();
    let counts = flushed(&g.r, g.key);
    let read = || snapshot(&g)["nativeTodos"].clone();
    assert!(read().is_null());
    call(&g, "one", todo("first"), "main");
    assert!(read().is_null());
    result(&g, "one", false);
    let initial = read();
    assert_eq!(initial["todos"][0]["content"], "first");
    result(&g, "one", false);
    assert_eq!(read(), initial);
    for key in [
        "child", "compact", "mismatch", "half", "failed", "unknown", "bad", "private",
    ] {
        let mut input = todo(key);
        match key {
            "unknown" => input["todos"][0]["raw"] = json!("private-extra-canary"),
            "bad" => input["todos"][0]["status"] = json!(42),
            "private" => input["todos"][0]["content"] = json!("password=private-value-canary"),
            _ => {}
        }
        call(&g, key, input, key);
        result(&g, key, key == "failed");
        assert_eq!(read(), initial, "{key}");
    }
    for (id, hidden) in [
        ("path", "check /var/local/private-canary.txt"),
        ("relative", "read ./.private/private-canary.txt"),
        ("windows", "read ..\\private-canary.txt"),
        ("diagnostic", "<thinking>private-canary</thinking>"),
    ] {
        let mut input = todo("safe");
        input["todos"][0]["activeForm"] = json!(hidden);
        call(&g, id, input, "main");
        result(&g, id, false);
        assert!(read() == initial, "rejected {id} changed display");
    }
    for (id, bad) in [("malformed", json!("false")), ("nil", Value::Null)] {
        call(&g, id, todo("invalid result"), "main");
        locked(&g.slot()).apply(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":id,"is_error":bad,"content":"private-result-canary"}]}})).unwrap();
        assert_eq!(read(), initial);
    }
    call(&g, "reused", todo("old"), "main");
    call(&g, "reused", todo("new"), "main");
    result(&g, "reused", false);
    assert_eq!(read(), initial);
    call(&g, "late", todo("late"), "main");
    call(&g, "newest", todo("newest"), "main");
    result(&g, "newest", false);
    let newest = read();
    assert_eq!(newest["revision"], 2);
    result(&g, "late", false);
    assert_eq!(read(), newest);
    let many = vec![json!({"content":"💬".repeat(510),"status":"completed"}); 102];
    call(&g, "bounded", json!({"todos":many}), "main");
    result(&g, "bounded", false);
    let limited = read();
    assert_eq!(limited["todos"].as_array().unwrap().len(), 100);
    assert_eq!(
        limited["todos"][0]["content"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        500
    );
    assert_eq!(limited["truncated"], true);
    call(&g, "empty", json!({"todos":[]}), "main");
    result(&g, "empty", false);
    assert_eq!(read()["todos"], json!([]));
    assert_eq!(read()["revision"], 4);
    assert_eq!(g.q().version, before.version);
    assert_eq!(g.q().items, before.items);
    assert_eq!(counts, flushed(&g.r, g.key));
    let owner = locked(&g.slot()).stream.as_ref().unwrap().owner;
    // Count original commits independently of the filtered desktop backlog.
    let packets = g.r.observe(owner).unwrap().0;
    let replay = g.r.observe_view(owner).unwrap().0;
    assert_eq!(packets.len(), replay.len());
    assert_eq!(
        replay
            .iter()
            .filter(|p| matches!(p.event, Output::NativeTodos { .. }))
            .count(),
        1
    );
    let wire = packets
        .iter()
        .map(|p| json!(p.as_ref()))
        .collect::<Vec<_>>();
    assert_eq!(
        wire.iter()
            .filter(|p| p["event"]["type"] == "nativeTodos")
            .count(),
        4
    );
    assert!(!json!(wire).to_string().contains("canary"));
    assert!(
        json!(g.startup.view(&g.store, g.key.0, Area::Parallel).unwrap())["nativeTodos"].is_null()
    );
    println!("todo updates=4 replay=0 version delta=0 frames delta=0");
    g.r.shutdown();
}
#[test]
fn z10_todo_disk_is_optional_scoped_and_read_only() {
    let g = Gated::pending("hold", false);
    let dir = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main");
    let file = dir.join("native-todos.json");
    let read = || snapshot(&g)["nativeTodos"].clone();
    let before = g.q();
    assert!(read().is_null() && !file.exists());
    call(&g, "valid", todo("stage 1/2"), "main");
    result(&g, "valid", false);
    let good = fs::read(&file).unwrap();
    let checked = read();
    assert_eq!(checked["revision"], 1);
    assert!(!String::from_utf8_lossy(&good).contains("canary"));
    call(&g, "lost", todo("not committed"), "main");
    inject("native-todos.json", Fault::Replace, || {
        result(&g, "lost", false)
    });
    assert_eq!(read(), checked);
    for variant in [
        "schema", "format", "digest", "unknown", "foreign", "project", "reset", "status",
    ] {
        let mut saved: Value = serde_json::from_slice(&good).unwrap();
        match variant {
            "schema" => saved["schemaVersion"] = json!(99),
            "format" => saved["snapshot"]["format"] = json!(99),
            "digest" => saved["snapshot"]["revision"] = json!(2),
            "unknown" => saved["snapshot"]["todos"][0]["raw"] = json!(true),
            "foreign" => saved["snapshot"]["queueId"] = json!(Uuid::new_v4()),
            "project" => saved["snapshot"]["projectId"] = json!(Uuid::new_v4()),
            "reset" => saved["snapshot"]["contextGeneration"] = json!(3),
            _ => saved["snapshot"]["todos"][0]["status"] = json!("invalid"),
        }
        if variant != "digest" {
            saved["proof"] = json!(crate::storage::digest(
                saved["snapshot"].to_string().as_bytes()
            ));
        }
        let bytes = serde_json::to_vec(&saved).unwrap();
        fs::write(&file, &bytes).unwrap();
        assert!(read().is_null(), "{variant}");
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
    fs::write(&file, good).unwrap();
    assert_eq!(read(), checked);
    assert_eq!(before.items, g.q().items);
    assert_eq!(before.version, g.q().version);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z16_standalone_todo_result() {
    let g = Gated::pending("hold", false);
    let version = g.q().version;
    let frames = flushed(&g.r, g.key);
    for (n, aggregate) in [false, true].into_iter().enumerate() {
        let id = format!("only-{n}");
        call(&g, &id, todo("test"), "main");
        let event = json!({"type":"tool_result","tool_use_id":id,"is_error":false,"content":"ok"});
        for fake in [
            json!({"type":"assistant","message":{"content":[event]}}),
            json!({"type":"stream_event","event":event}),
            json!({"type":"stream_event","event":{"type":"content_block_start","index":7,"content_block":event}}),
        ] {
            locked(&g.slot()).apply(&fake).unwrap();
            assert_eq!(
                snapshot(&g)["nativeTodos"]["revision"]
                    .as_u64()
                    .unwrap_or(0),
                n as u64
            );
        }
        for key in [
            "parent_tool_use_id",
            "executionId",
            "generation",
            "projectId",
            "chatArea",
            "queueId",
            "modelRequestId",
        ] {
            let mut foreign = event.clone();
            foreign[key] = json!("foreign");
            locked(&g.slot()).apply(&foreign).unwrap();
            locked(&g.slot())
                .apply(&json!({"type":"user","message":{"content":[foreign]}}))
                .unwrap();
            assert_eq!(
                snapshot(&g)["nativeTodos"]["revision"]
                    .as_u64()
                    .unwrap_or(0),
                n as u64,
                "{key}"
            );
        }
        if aggregate {
            result(&g, &id, false);
        } else {
            locked(&g.slot()).apply(&event).unwrap();
        }
        let first = snapshot(&g)["nativeTodos"].clone();
        assert_eq!(first["revision"], n + 1);
        if aggregate {
            locked(&g.slot()).apply(&event).unwrap();
        } else {
            result(&g, &id, false);
        }
        assert_eq!(snapshot(&g)["nativeTodos"], first);
    }
    assert_eq!(g.q().version, version);
    assert_eq!(flushed(&g.r, g.key), frames);
    println!("z16 todo standalone/aggregate revisions=1,2 duplicate=+0 frames=+0 version=+0");
    g.r.shutdown();
}

#[test]
fn z16_cleared_history_other_area() {
    let mut g = Gated::new();
    assert!(g.action(clear(&g)));
    assert_eq!(last(&snapshot(&g))["phase"], "cleared");
    let old = g.t.queue_id;
    g.r.change_conversation(&g.store, &mut g.startup, g.t, None)
        .unwrap();
    g.key.1 = Area::Parallel;
    g.t = target(&g.r, &g.store, g.key);
    let changed =
        g.r.change_conversation(&g.store, &mut g.startup, g.t, Some(old));
    changed.unwrap();
    g.t = target(&g.r, &g.store, g.key);
    let v = snapshot(&g);
    let phase = last(&v)["phase"].clone();
    println!("z16 move accepted phase={phase}");
    g.r.shutdown();
    assert_eq!(phase, "cleared");
}

#[test]
fn z10_clear_keeps_todos_and_reset_discards_them() {
    let mut g = Gated::new();
    g.next(2);
    let before = g.q();
    call(&g, "todo", todo("independent"), "main");
    result(&g, "todo", false);
    assert_eq!(g.q().items, before.items);
    assert_eq!(g.q().version, before.version);
    let todos = snapshot(&g)["nativeTodos"].clone();
    assert_eq!(todos["todos"][0]["content"], "independent");
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
    g.finish("success");
    assert!(g.action(clear(&g)));
    assert_eq!(last(&snapshot(&g))["phase"], "cleared");
    assert_eq!(snapshot(&g)["nativeTodos"], todos);
    assert!(g.q().results.is_empty());
    assert_eq!(g.frames().len(), 2);
    let md = history_markdown(
        &g.store,
        &g.startup,
        g.key.0,
        g.key.1,
        &["U", "A", "S", "F", "C", "?"].map(str::to_owned),
    )
    .unwrap();
    assert!(!md.contains("independent") && !md.contains("canary"));
    let previous = g.t.queue_id;
    g.r.change_conversation(&g.store, &mut g.startup, g.t, None)
        .unwrap();
    g.t = target(&g.r, &g.store, g.key);
    assert!(snapshot(&g)["nativeTodos"].is_null());
    g.r.change_conversation(&g.store, &mut g.startup, g.t, Some(previous))
        .unwrap();
    g.t = target(&g.r, &g.store, g.key);
    assert_eq!(snapshot(&g)["nativeTodos"], todos);
    let version = g.q().version;
    g.r.reset_context(&g.store, &mut g.startup, g.t, version)
        .unwrap();
    assert!(snapshot(&g)["nativeTodos"].is_null());
    assert_eq!(g.q().version, version);
    g.r.shutdown();
}
