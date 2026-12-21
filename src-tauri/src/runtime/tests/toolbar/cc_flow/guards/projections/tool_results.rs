//! Results must be owned, complete and valid before taking a tool's one result slot.
use super::*;

fn receipt(id: &str) -> Value {
    json!({"type":"tool_result","tool_use_id":id,"content":"private-result-canary","is_error":false})
}
fn batch(parts: Vec<Value>) -> Value {
    json!({"type":"user","message":{"role":"user","content":parts}})
}
fn apply(g: &Gated, frame: &Value) {
    locked(&g.slot()).apply(frame).unwrap();
}
fn results(g: &Gated) -> Vec<(usize, bool)> {
    let owner = locked(&g.slot()).stream.as_ref().unwrap().owner;
    let packets = g.r.observe_view(owner).unwrap().0;
    packets
        .iter()
        .filter_map(|p| match &p.event {
            Output::ToolResult {
                segment,
                failed,
                content,
                ..
            } => {
                assert!(content.is_null());
                Some((*segment, *failed))
            }
            _ => None,
        })
        .collect()
}
fn revision(g: &Gated) -> u64 {
    snapshot(g)["nativeTodos"]["revision"]
        .as_u64()
        .unwrap_or_default()
}

#[test]
fn z17_invalid_then_valid() {
    let g = Gated::pending("hold", false);
    call(&g, "one", todo("verified"), "main");
    let mut bad = receipt("one");
    bad["is_error"] = json!("false");
    apply(&g, &bad);
    let early = results(&g).len();
    let before = revision(&g);
    result(&g, "one", false);
    let after = revision(&g);
    println!("z17 invalid early_results={early} revision={before}->{after}");
    assert_eq!((early, before, after), (0, 0, 1));
    assert_eq!(results(&g), [(0, false)]);
    g.r.shutdown();
}

#[test]
fn z17_mixed_results() {
    let g = Gated::pending("hold", false);
    let before = flushed(&g.r, g.key);
    let queue = g.q();
    for (n, foreign_first) in [false, true].into_iter().enumerate() {
        let id = format!("todo-{n}");
        call(&g, &id, todo("current"), "main");
        let mut foreign = receipt(if foreign_first { &id } else { "other" });
        foreign["parent_tool_use_id"] = json!("child");
        foreign["is_error"] = json!(true);
        let mut parts = vec![receipt(&id), foreign];
        if foreign_first {
            parts.reverse();
        }
        apply(&g, &batch(parts));
        println!(
            "z17 mixed foreign_first={foreign_first} revision={}",
            revision(&g)
        );
        assert_eq!(revision(&g), n as u64 + 1);
        assert_eq!(results(&g)[n], (n, false));
        apply(&g, &receipt(&id));
        assert_eq!(revision(&g), n as u64 + 1);
    }
    assert_eq!(results(&g).len(), 2);
    assert_eq!(flushed(&g.r, g.key), before);
    assert_eq!(g.q().version, queue.version);
    g.r.shutdown();
}

#[test]
fn z17_result_orders_and_legacy() {
    let g = Gated::pending("hold", false);
    let mut success = 0;
    for (n, (field, value)) in [
        ("is_error", Value::Null),
        ("is_error", json!(1)),
        ("content", json!({})),
        ("content", json!(false)),
        ("content", Value::Null),
        ("content", json!([{"type":"text","text":false}])),
        ("content", json!([null])),
        ("content", json!([{"type":"image","source":{}}])),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("case-{n}");
        call(&g, &id, todo("sample"), "main");
        let mut malformed = receipt(&id);
        malformed[field] = value;
        apply(&g, &batch(vec![malformed.clone()]));
        assert_eq!(results(&g).len(), n, "invalid {field} #{n}");
        assert_eq!(revision(&g), success);
        let mut valid = receipt(&id);
        if n % 2 == 0 {
            valid.as_object_mut().unwrap().remove("is_error");
            valid["content"] = json!([{"type":"text","text":"ok"}]);
            success += 1;
        } else {
            valid["is_error"] = json!(true);
        }
        apply(&g, &valid);
        apply(&g, &malformed);
        result(&g, &id, false);
        assert_eq!(results(&g).len(), n + 1);
        assert_eq!(results(&g)[n], (n, n % 2 != 0));
        assert_eq!(revision(&g), success);
    }
    println!("z17 result orders=8 success={success} failed=4 late_updates=0");
    g.r.shutdown();
}

#[test]
fn z17_incomplete_echo_cannot_finish_tool() {
    let g = Gated::pending("hold", false);
    call(&g, "half", todo("half"), "half");
    apply(&g, &receipt("half"));
    assert!(results(&g).is_empty());
    assert_eq!(revision(&g), 0);
    apply(
        &g,
        &json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":todo("half").to_string()}}),
    );
    apply(&g, &json!({"type":"content_block_stop","index":0}));
    result(&g, "half", false);
    assert_eq!(results(&g), [(0, false)]);
    assert_eq!(revision(&g), 1);
    g.r.shutdown();
}

#[test]
fn z17_receipt_envelope_cannot_override_source() {
    let g = Gated::pending("hold", false);
    let request = call(&g, "one", todo("current"), "main");
    for (key, value) in [
        ("role", json!("assistant")),
        ("parent_tool_use_id", json!("child")),
        ("session_id", json!(Uuid::new_v4())),
        ("generation", json!(false)),
        ("modelRequestId", json!(Uuid::new_v4())),
    ] {
        let mut frame = batch(vec![receipt("one")]);
        frame["message"][key] = value;
        apply(&g, &frame);
        assert!(results(&g).is_empty(), "conflicting message {key}");
        assert_eq!(revision(&g), 0);
    }
    let mut frame = batch(vec![receipt("one")]);
    frame["message"]["modelRequestId"] = json!(request);
    apply(&g, &frame);
    assert_eq!(results(&g), [(0, false)]);
    assert_eq!(revision(&g), 1);
    g.r.shutdown();
}

#[test]
fn z17_current_request_cannot_settle_an_older_call() {
    let g = Gated::pending("hold", false);
    call(&g, "old", todo("old"), "main");
    let next = call(&g, "new", todo("new"), "main");
    let mut wrong = receipt("old");
    wrong["modelRequestId"] = json!(next);
    apply(&g, &wrong);
    assert!(results(&g).is_empty(), "standalone crossed request");
    apply(&g, &batch(vec![wrong]));
    assert!(results(&g).is_empty(), "part crossed request");
    let mut mixed = batch(vec![receipt("old"), receipt("new")]);
    mixed["modelRequestId"] = json!(next);
    apply(&g, &mixed);
    assert_eq!(results(&g), [(1, false)]);
    assert_eq!(revision(&g), 1);
    // A legacy SDK result still belongs to the original segment, not to the latest request.
    result(&g, "old", true);
    assert_eq!(results(&g), [(1, false), (0, true)]);
    assert_eq!(revision(&g), 1);
    g.r.shutdown();
}

#[test]
fn z17_mixed_results_preserve_interrupt_text() {
    let g = Gated::pending("hold", false);
    call(&g, "one", todo("current"), "main");
    let mut foreign = receipt("one");
    foreign["parent_tool_use_id"] = json!("child");
    locked(&g.slot()).interrupt = Some((Uuid::new_v4(), true));
    apply(
        &g,
        &batch(vec![
            foreign,
            json!({"type":"text","text":"[Request interrupted by user for tool use]"}),
            receipt("one"),
        ]),
    );
    assert!(locked(&g.slot()).stream.as_ref().unwrap().interrupted);
    assert_eq!(results(&g), [(0, false)]);
    assert_eq!(revision(&g), 0);
    g.r.shutdown();
}

#[test]
fn z17_mixed_after_malformed_and_restored_summary() {
    let mut g = Gated::pending("hold", false);
    let before = g.q();
    let frames = flushed(&g.r, g.key);
    let history = snapshot(&g);
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    let request = Uuid::new_v4();
    let msg = request.to_string();
    let calls: Vec<_> = ["first", "second", "third"]
        .into_iter()
        .map(|id| Call {
            id: id.into(),
            name: "TodoWrite".into(),
            arguments: todo(id),
        })
        .collect();
    let echo: Vec<_> = calls
        .iter()
        .map(|call| json!({"type":"tool_use","id":call.id,"name":call.name,"input":call.arguments}))
        .collect();
    let answer = Answer {
        calls,
        ..Default::default()
    };
    {
        let slot = g.slot();
        let mut area = locked(&slot);
        let stream = area.stream.as_mut().unwrap();
        for signal in [
            RequestSignal::Sending,
            RequestSignal::Response(&msg),
            RequestSignal::Completed(&answer),
        ] {
            stream.observe_request(stream.owner, request, None, false, signal);
        }
    }
    apply(
        &g,
        &json!({"type":"assistant","message":{"id":msg,"content":echo}}),
    );
    let mut bad = receipt("first");
    bad["content"] = json!({"invalid":true});
    apply(&g, &bad);
    assert!(results(&g).is_empty());
    let mut wrong = receipt("first");
    wrong["executionId"] = json!(Uuid::new_v4());
    wrong["is_error"] = json!(true);
    let mut outer = batch(vec![receipt("first")]);
    outer["chatArea"] = json!("parallel");
    apply(&g, &outer);
    assert!(results(&g).is_empty());
    let mut failed = receipt("second");
    failed["is_error"] = json!(true);
    apply(
        &g,
        &batch(vec![
            wrong,
            receipt("first"),
            json!({"type":"tool_result","tool_use_id":false}),
            failed,
        ]),
    );
    assert_eq!(revision(&g), 1);
    assert_eq!(results(&g), [(0, false), (1, true)]);
    apply(&g, &receipt("first"));
    result(&g, "second", false);
    assert_eq!(revision(&g), 1);
    let mut foreign = receipt("third");
    foreign["modelRequestId"] = json!(Uuid::new_v4());
    let mut valid = receipt("third");
    valid["modelRequestId"] = json!(request);
    apply(&g, &batch(vec![foreign, valid, receipt("third")]));
    assert_eq!(results(&g), [(0, false), (1, true), (2, false)]);
    let view = snapshot(&g);
    assert_eq!(view["nativeTodos"]["revision"], 2);
    assert_eq!(view["nativeTodos"]["todos"][0]["content"], "third");
    assert_eq!(history["messages"], view["messages"]);
    assert_eq!(history["draft"], view["draft"]);
    let owner = locked(&g.slot()).stream.as_ref().unwrap().owner;
    let raw = g.r.observe(owner).unwrap().0;
    let replay = g.r.observe_view(owner).unwrap().0;
    assert_eq!(raw.len(), replay.len());
    assert_eq!(
        raw.iter()
            .filter(|p| matches!(p.event, Output::NativeTodos { .. }))
            .count(),
        2
    );
    assert_eq!(
        replay
            .iter()
            .filter(|p| matches!(p.event, Output::NativeTodos { .. }))
            .count(),
        1
    );
    assert_eq!(
        replay
            .iter()
            .filter(|p| matches!(p.event, Output::TodoSkipped))
            .count(),
        1
    );
    assert_eq!(json!(g.q()), json!(before));
    assert_eq!(flushed(&g.r, g.key), frames);
    assert!(notices.try_recv().is_err());
    super::super::recovery::answer(&g, "saved summary");
    g.finish("success");
    let saved = snapshot(&g);
    let tools = last(&saved)["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    for (i, tool) in tools.iter().enumerate() {
        assert_eq!(tool["name"], "TodoWrite");
        assert_eq!(tool["segment"], i);
        assert_eq!(tool["modelRequestId"], json!(request));
        assert_eq!(tool["status"], if i == 1 { "failed" } else { "success" });
    }
    assert!(!saved.to_string().contains("private-result-canary"));
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    let cold = snapshot(&g);
    assert_eq!(last(&cold), last(&saved));
    assert_eq!(cold["nativeTodos"], view["nativeTodos"]);
    println!(
        "z17 mixed live/cold=[success,failed,success] revisions=2 replay=1 skipped=1 frames={frames:?} delta=[0,0,0] queue_delta=0 notices=0"
    );
}
