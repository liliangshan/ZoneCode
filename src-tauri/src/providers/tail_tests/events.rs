//! Only synthetic labels are used. Failure diagnostics contain case names and counts only.
use super::*;

fn delta() -> Value {
    json!({"type":"response.output_text.delta","output_index":1,"item_id":"m","content_index":0,"delta":TEXT})
}
fn signal() -> Value {
    json!({"type":"response.reasoning_summary_text.delta","output_index":0,"item_id":"r","summary_index":0,"delta":"x"})
}
fn item(i: usize, value: Value) -> Value {
    json!({"type":"response.output_item.done","output_index":i,"item":value})
}
async fn matrix(group: &str, rows: Vec<(&str, Vec<Value>, char)>) {
    let peer = Peer::new(V1Response).await;
    let mut expected = String::new();
    let mut actual = String::new();
    for (label, events, want) in rows {
        let got = mark(verdict(&peer, &events).await);
        if got != want {
            eprintln!("Z64 mismatch {group} {label} expected={want} got={got}");
        }
        expected.push(want);
        actual.push(got);
    }
    eprintln!("Z64 events {group} expected={expected} actual={actual}");
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn z64_content_part_kind_does_not_authorize_reasoning_text() {
    let mut failed = 0;
    for kind in ["response.content_part.added", "response.content_part.done"] {
        let mut rows = vec![];
        for (label, i, id, ty, want) in [
            ("message", 1, "m", "output_text", 'Y'),
            ("reasoning", 0, "r", "reasoning_text", 'U'),
            ("ordinary", 1, "m", "reasoning_text", 'U'),
            ("refusal", 1, "m", "refusal", 'U'),
            ("call", 1, "m", "function_call", 'U'),
            ("wrong-item", 0, "r", "output_text", 'U'),
            ("wrong-id", 1, "r", "output_text", 'U'),
        ] {
            let part = json!({"type":kind,"output_index":i,"item_id":id,"content_index":0,"part":{"type":ty,"text":TEXT}});
            rows.push((label, vec![part, both()], want));
        }
        let unknown = json!({"type":kind,"part":{"type":"reasoning_text"}});
        rows.push(("unbound", vec![unknown, both()], 'U'));
        let peer = Peer::new(V1Response).await;
        let mut actual = String::new();
        for (_, events, _) in &rows {
            actual.push(mark(verdict(&peer, events).await));
        }
        let expected: String = rows.iter().map(|(_, _, want)| *want).collect();
        eprintln!("Z64 parts {kind} expected={expected} actual={actual}");
        failed += usize::from(actual != expected);
    }
    assert_eq!(failed, 0);
}

#[tokio::test]
async fn z64_explicit_output_identity_and_final_item_kind() {
    let mut wrong_id = signal();
    wrong_id["item_id"] = json!("m");
    let mut wrong_index = signal();
    wrong_index["output_index"] = json!(1);
    let mut orphan = signal();
    orphan["output_index"] = json!(3);
    let mut wrong_delta = delta();
    wrong_delta["output_index"] = json!(0);
    let mut wrong_text = delta();
    wrong_text["item_id"] = json!("r");
    let mut missing = both();
    missing["response"]["output"][0]
        .as_object_mut()
        .unwrap()
        .remove("id");
    let mut duplicate = both();
    duplicate["response"]["output"][1]["id"] = json!("r");
    let mut bad_index = signal();
    bad_index["output_index"] = json!("zero");
    let mut bad_item = reasoning();
    bad_item["id"] = json!("other");
    matrix(
        "binding",
        vec![
            (
                "paired",
                vec![item(0, reasoning()), delta(), item(1, message()), both()],
                'Y',
            ),
            ("inverted", vec![item(1, reasoning()), both()], 'U'),
            ("different-id", vec![item(0, bad_item), both()], 'U'),
            (
                "missing-item",
                vec![item(0, reasoning()), finish(json!([message()]))],
                'U',
            ),
            ("wrong-summary-id", vec![wrong_id, both()], 'U'),
            ("wrong-summary-index", vec![wrong_index, both()], 'U'),
            ("orphan-summary", vec![orphan, both()], 'U'),
            ("missing-final-id", vec![signal(), missing], 'U'),
            ("duplicate-id", vec![signal(), duplicate], 'U'),
            ("bad-index", vec![bad_index, both()], 'U'),
            ("visible-index", vec![wrong_delta, both()], 'U'),
            ("visible-id", vec![wrong_text, both()], 'U'),
        ],
    )
    .await;
}

#[tokio::test]
async fn z64_public_summary_is_separate_from_visible_text() {
    let peer = Peer::new(V1Response).await;
    let mut end = both();
    let part = json!({"type":"summary_text","text":"x"});
    end["response"]["output"][0]["summary"] = json!([part]);
    let why = end["response"]["output"][0].clone();
    let mut added = reasoning();
    added["status"] = json!("in_progress");
    let mut initial = item(0, added);
    initial["type"] = json!("response.output_item.added");
    let mut done = signal();
    done["type"] = json!("response.reasoning_summary_text.done");
    done["text"] = done["delta"].take();
    let finish_part = json!({"type":"response.reasoning_summary_part.done","output_index":0,"item_id":"r","summary_index":0,"part":part});
    let events = vec![
        initial,
        signal(),
        done,
        finish_part,
        item(0, why),
        delta(),
        end.clone(),
    ];
    for bytes in [
        raw(&events),
        raw(&[
            json!({"type":"response.reasoning_summary_text.delta","delta":"x"}),
            json!({"type":"response.output_text.delta","delta":TEXT}),
            end,
        ]),
    ] {
        assert!(pure(&bytes, true, 1).is_ok());
        for public in [true, false] {
            let mut d = Decoder::summary_stream(V1Response);
            d.capture_blocks(public);
            d.feed(&bytes, &mut |_| {}).unwrap();
            let blocks = d.take_blocks();
            assert_eq!(blocks.iter().filter(|b| b.0).count(), usize::from(public));
            assert_eq!(blocks.iter().filter(|b| !b.0 && b.1 == TEXT).count(), 1);
            assert!(d.finish(&[]).unwrap().text == TEXT);
            assert_eq!(relay(&peer, &bytes, public).await, Ok(usize::from(public)));
        }
    }
    eprintln!("Z64 public variants=2 modes=2 visible=1");
}

#[tokio::test]
async fn z64_no_refusal_call_or_conflicting_completion() {
    let mut refused = reasoning();
    refused["refusal"] = json!(true);
    let mut hidden = reasoning();
    hidden["content"] = json!([{"type":"refusal"}]);
    let mut tool = reasoning();
    tool["content"] = json!([{"type":"function_call"}]);
    let mut wrong = message();
    wrong["content"][0]["text"] = json!("other");
    let mut details = both();
    details["response"]["incomplete_details"] = json!({});
    let mut rejected = both();
    rejected["response"]["refusal"] = json!(true);
    let mut failed = both();
    failed["response"]["error"] = json!({});
    let mut only = reasoning();
    only["summary"] = json!([{"type":"summary_text","text":"x"}]);
    let call = json!({"type":"function_call","name":"lookup","call_id":"c1","arguments":"{}"});
    matrix(
        "reject",
        vec![
            ("no-completed", vec![delta()], 'I'),
            ("only-reasoning", vec![signal(), finish(json!([only]))], 'U'),
            ("refused", vec![rejected], 'U'),
            (
                "refusal-event",
                vec![json!({"type":"response.refusal.delta"}), both()],
                'U',
            ),
            ("function", vec![finish(json!([message(), call]))], 'U'),
            (
                "function-event",
                vec![
                    json!({"type":"response.function_call_arguments.delta"}),
                    both(),
                ],
                'U',
            ),
            ("details", vec![details], 'U'),
            ("error", vec![failed], 'U'),
            ("item-text", vec![item(1, wrong.clone()), both()], 'U'),
            (
                "delta-text",
                vec![delta(), finish(json!([reasoning(), wrong]))],
                'U',
            ),
            (
                "reasoning-refusal",
                vec![finish(json!([refused, message()]))],
                'U',
            ),
            ("reasoning-part-refusal", vec![item(0, hidden), both()], 'U'),
            (
                "reasoning-part-call",
                vec![finish(json!([tool, message()]))],
                'U',
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn z64_part_ownership_cannot_be_replaced_by_equal_aggregate_text() {
    let mut d = delta();
    d["content_index"] = json!(2);
    let mut second = message();
    second["id"] = json!("m2");
    second["content"][0]["text"] = json!("");
    let mut first = message();
    let mut swapped = second.clone();
    swapped["content"][0]["text"] = json!(TEXT);
    first["content"][0]["text"] = json!("");
    let mut broken = delta();
    broken["content_index"] = Value::Null;
    let bad_part = json!({"type":"response.reasoning_summary_part.done","part":{"type":"refusal"},"output_index":0});
    let mut changed = reasoning();
    changed["summary"] = json!([{"type":"function_call"}]);
    let mut mixed = message();
    mixed["content"]
        .as_array_mut()
        .unwrap()
        .push(json!({"type":"reasoning_text"}));
    let mut private = reasoning();
    private["content"] = json!([{"type":"reasoning_text","text":"x"}]);
    let mut bad_key = signal();
    bad_key["summary_index"] = Value::Null;
    let mut invalid = signal();
    invalid["item_id"] = Value::Null;
    matrix(
        "parts",
        vec![
            (
                "empty-second",
                vec![delta(), finish(json!([reasoning(), message(), second]))],
                'Y',
            ),
            (
                "moved-delta",
                vec![delta(), finish(json!([reasoning(), first, swapped]))],
                'U',
            ),
            ("unknown-part", vec![d, both()], 'U'),
            ("bad-part-index", vec![broken, both()], 'U'),
            ("bad-summary-index", vec![bad_key, both()], 'U'),
            ("null-event-id", vec![invalid, both()], 'U'),
            ("summary-refusal", vec![bad_part, both()], 'U'),
            (
                "summary-call",
                vec![finish(json!([changed, message()]))],
                'U',
            ),
            ("wrong-part", vec![finish(json!([reasoning(), mixed]))], 'U'),
            ("embedded", vec![finish(json!([private, message()]))], 'Y'),
        ],
    )
    .await;
}

#[tokio::test]
async fn z64_reasoning_only_events_must_match_their_item() {
    let mut failures = 0;
    for kind in [
        "response.reasoning_text.delta",
        "response.reasoning_text.done",
        "response.reasoning_summary_part.added",
        "response.reasoning_summary_part.done",
        "response.reasoning_summary_text.done",
    ] {
        let mut event = json!({"type":kind,"item_id":"r","output_index":0});
        if kind.contains("part.") {
            event["part"] = json!({"type":"summary_text","text":"x"});
        } else {
            event[if kind.ends_with("delta") {
                "delta"
            } else {
                "text"
            }] = json!("x");
        }
        let mut other = event.clone();
        other["output_index"] = json!(1);
        other["item_id"] = json!("m");
        let mut orphan = event.clone();
        orphan["output_index"] = json!(8);
        let peer = Peer::new(V1Response).await;
        let mut actual = String::new();
        for v in [event, other, orphan] {
            actual.push(mark(verdict(&peer, &[v, both()]).await));
        }
        eprintln!("Z64 ownership {kind} expected=YUU actual={actual}");
        assert_eq!(&actual[..1], "Y");
        if actual != "YUU" {
            failures += 1;
        }
    }
    assert_eq!(failures, 0);
}

#[tokio::test]
async fn z64_provisional_text_and_ambiguous_reasoning_stay_untrusted() {
    let added = |s: &str| json!({"type":"response.content_part.added","output_index":1,"item_id":"m","part":{"type":"output_text","text":s}});
    let mut wrong = item(1, message());
    wrong["type"] = json!("response.output_item.added");
    wrong["item"]["content"][0]["text"] = json!("different");
    let mut duplicated = reasoning();
    duplicated["id"] = json!("r2");
    let twin = finish(json!([reasoning(), duplicated, message()]));
    let mut anonymous = signal();
    anonymous.as_object_mut().unwrap().remove("output_index");
    anonymous.as_object_mut().unwrap().remove("item_id");
    let mut broken = reasoning();
    broken["summary"] = json!({"type":"refusal"});
    let mut bad = reasoning();
    bad["content"] = json!({"type":"function_call"});
    let mut incomplete = reasoning();
    incomplete["incomplete_details"] = json!({});
    let refused = json!({"type":"response.reasoning_summary_part.done","output_index":0,"part":{"type":"summary_text","refusal":true}});
    let mut null_id = reasoning();
    null_id["id"] = Value::Null;
    matrix(
        "additional",
        vec![
            ("initial-empty", vec![added(""), both()], 'Y'),
            ("initial-prefix", vec![added(&TEXT[..3]), both()], 'Y'),
            ("initial-conflict", vec![added("different"), both()], 'U'),
            ("item-prefix-conflict", vec![wrong, both()], 'U'),
            ("one-legacy", vec![anonymous.clone(), both()], 'Y'),
            ("indexed-twin", vec![signal(), twin.clone()], 'Y'),
            ("unbound-twin", vec![anonymous, twin], 'U'),
            (
                "refusal-container",
                vec![finish(json!([broken, message()]))],
                'U',
            ),
            ("call-container", vec![finish(json!([bad, message()]))], 'U'),
            (
                "incomplete-item",
                vec![finish(json!([incomplete, message()]))],
                'U',
            ),
            ("summary-part-refusal", vec![refused, both()], 'U'),
            (
                "bad-final-id",
                vec![finish(json!([null_id, message()]))],
                'U',
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn z64_private_fragments_are_neither_text_nor_public_summary() {
    let peer = Peer::new(V1Response).await;
    let mut end = both();
    end["response"]["output"][0]["content"] = json!([{"type":"reasoning_text","text":"x"}]);
    let mut next = delta();
    next["delta"] = json!(&TEXT[3..]);
    let mut first = delta();
    first["delta"] = json!(&TEXT[..3]);
    let frames = vec![
        json!({"type":"response.reasoning_text.delta","output_index":0,"item_id":"r","delta":"x"}),
        json!({"type":"response.reasoning_text.done","output_index":0,"item_id":"r","text":"x"}),
        first,
        next,
        end,
    ];
    let bytes = raw(&frames);
    for public in [false, true] {
        let mut d = Decoder::summary_stream(V1Response);
        d.capture_blocks(public);
        for byte in bytes.chunks(1) {
            d.feed(byte, &mut |_| {}).unwrap();
        }
        let blocks = d.take_blocks();
        assert_eq!(blocks.len(), 2);
        assert!(blocks.iter().all(|(thinking, _)| !thinking));
        assert!(d.finish(&[]).unwrap().text == TEXT);
        assert_eq!(relay(&peer, &bytes, public).await, Ok(0));
    }
    eprintln!("Z64 private modes=2 visible_parts=2 public_blocks=0");
}

#[tokio::test]
async fn z64_ordinary_tool_continuation_keeps_its_original_binding() {
    let peer = Peer::new(V1Response).await;
    let bound = BoundRequest::prepare(
        &peer.store,
        (peer.project, Area::Main),
        ModelRole::Normal,
        "sample",
    )
    .unwrap();
    let mut d = Decoder::new(V1Response);
    let bytes = stream(V1Response);
    for byte in bytes.as_bytes().chunks(1) {
        d.feed(byte, &mut |_| {}).unwrap();
    }
    let answer = d
        .finish(&[Tool {
            name: "lookup",
            description: "",
            schema: json!({}),
        }])
        .unwrap();
    assert_eq!(answer.calls.len(), 1);
    let ids = [answer.calls[0].id.clone()];
    let result = |id: &str| json!({"stream":true,"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}]});
    assert!(bound.accepts_cli(&result(&ids[0]), Some(&ids)));
    assert!(!bound.accepts_cli(&result("other"), Some(&ids)));
    assert!(!bound.accepts_cli(&result(&ids[0]), None));
    assert!(pure(bytes.as_bytes(), true, 1).is_err());
    eprintln!("Z64 ordinary tools=1 correct=1 foreign=0 unbound=0 compact=0");
}
