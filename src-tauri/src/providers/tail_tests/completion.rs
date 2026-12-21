//! Check the legacy text stream against the existing positional completion
//! contract. Only verdicts and event ordinals appear in diagnostics.
use super::*;

fn delta() -> Value {
    json!({"type":"response.output_text.delta","delta":TEXT})
}
fn done() -> Value {
    json!({"type":"response.output_text.done","text":TEXT})
}
fn at(mut event: Value, i: usize, id: &str) -> Value {
    event["output_index"] = json!(i);
    event["item_id"] = json!(id);
    event["content_index"] = json!(0);
    event
}
fn reason() -> Value {
    json!({"type":"response.output_item.done","output_index":0,"item":reasoning()})
}
fn field_done(name: &str, value: Value) -> Value {
    let mut frame = done();
    frame[name] = value;
    frame
}

// Same events as in the full-body and byte-at-a-time runs, this time
// recording the first failing event. 0 means complete; EOF is len + 1.
fn stage(events: &[Value], compact: bool) -> (char, usize) {
    let mut d = if compact {
        Decoder::summary_stream(V1Response)
    } else {
        Decoder::new(V1Response)
    };
    let mut output = String::new();
    let mut terminals = 0;
    for (i, event) in events.iter().enumerate() {
        match d.feed(data(event.clone()).as_bytes(), &mut |part| {
            output.push_str(part)
        }) {
            Ok(end) => terminals += usize::from(end),
            Err(error) => return (mark(Err(error)), i + 1),
        }
    }
    match d.finish(&[]) {
        Ok(answer) => {
            assert!(
                terminals == 1 && output == TEXT && answer.text == TEXT && answer.calls.is_empty()
            );
            ('Y', 0)
        }
        Err(error) => (mark(Err(error)), events.len() + 1),
    }
}

struct Case {
    name: &'static str,
    events: Vec<Value>,
    expected: (char, usize),
    ordinary: char,
}
fn case(name: &'static str, events: Vec<Value>, expected: (char, usize)) -> Case {
    Case {
        name,
        events,
        expected,
        ordinary: 'Y',
    }
}
const OK: (char, usize) = ('Y', 0);
fn reject(i: usize) -> (char, usize) {
    ('U', i)
}

async fn matrix(group: &str, cases: Vec<Case>) {
    let peer = Peer::new(V1Response).await;
    let mut wrong = 0;
    let mut compact = String::new();
    let mut normal = String::new();
    let mut steps = String::new();
    for c in cases {
        let bytes = raw(&c.events);
        let got = stage(&c.events, true);
        let ordinary = stage(&c.events, false);
        compact.push(got.0);
        normal.push(ordinary.0);
        steps.push_str(&got.1.to_string());
        let mut matched = got == c.expected && ordinary.0 == c.ordinary;
        for width in [bytes.len(), 1] {
            matched &= mark(pure(&bytes, true, width)) == got.0;
            matched &= mark(pure(&bytes, false, width)) == ordinary.0;
        }
        // The actual writer must still withhold every byte on rejection. The
        // inherited relay fixture also checks one POST and one final message.
        for public in [false, true] {
            let delivered = relay(&peer, &bytes, public).await;
            matched &= mark(delivered.map(|public_blocks| assert_eq!(public_blocks, 0))) == got.0;
        }
        if !matched {
            wrong += 1;
            eprintln!(
                "Z75 mismatch {group} {} expected={:?}/{} actual={got:?}/{ordinary:?}",
                c.name, c.expected, c.ordinary
            );
        }
    }
    eprintln!(
        "Z75 {group} compact={compact} normal={normal} steps={steps} posts={} wrong={wrong}",
        compact.len() * 2
    );
    assert_eq!(wrong, 0);
}

#[tokio::test]
async fn z75_same_unlocated_delta_with_and_without_completion() {
    let mut cases = vec![];
    for (name, prefix, end, with_done) in [
        ("single", vec![delta()], finish(json!([message()])), OK),
        ("late", vec![delta()], both(), reject(3)),
        ("known", vec![reason(), delta()], both(), reject(3)),
        ("indexed", vec![reason(), at(delta(), 1, "m")], both(), OK),
    ] {
        let mut baseline = prefix.clone();
        baseline.push(end.clone());
        let mut pair = prefix;
        pair.push(if name == "indexed" {
            at(done(), 1, "m")
        } else {
            done()
        });
        pair.push(end);
        assert!(
            pair[..pair.len() - 2] == baseline[..baseline.len() - 1]
                && pair.last() == baseline.last()
        );
        cases.push(case(name, baseline, OK));
        cases.push(case(name, pair, with_done));
    }
    let item = json!({"type":"response.output_item.done","item":message()});
    cases.push(case(
        "legacy-item",
        vec![delta(), done(), item, finish(json!([message()]))],
        OK,
    ));
    cases.push(case(
        "late-reason",
        vec![delta(), done(), reason(), both()],
        reject(3),
    ));
    cases.push(case(
        "located-done",
        vec![delta(), at(done(), 1, "m"), both()],
        OK,
    ));
    cases.push(case(
        "explicit-final-only",
        vec![at(done(), 1, "m"), both()],
        OK,
    ));
    matrix("pairs", cases).await;
}

#[tokio::test]
async fn z75_explicit_fields_must_not_become_anonymous() {
    let mut cases = vec![];
    for (name, frame, want) in [
        ("id-only", field_done("item_id", json!("m")), reject(3)),
        ("zero", field_done("output_index", json!(0)), reject(3)),
        (
            "part-only",
            field_done("content_index", json!(0)),
            reject(3),
        ),
        ("one", field_done("output_index", json!(1)), OK),
        ("located", at(done(), 1, "m"), OK),
        ("wrong-id", at(done(), 1, "r"), reject(3)),
        ("orphan", at(done(), 2, "m"), reject(3)),
        (
            "wrong-part",
            {
                let mut f = at(done(), 1, "m");
                f["content_index"] = json!(1);
                f
            },
            reject(3),
        ),
    ] {
        cases.push(case(name, vec![delta(), frame, both()], want));
    }
    let single = finish(json!([message()]));
    for (name, key, value, want) in [
        ("id-zero", "item_id", json!("m"), OK),
        ("wrong-zero-id", "item_id", json!("r"), reject(3)),
        ("index-zero", "output_index", json!(0), OK),
        ("part-zero", "content_index", json!(0), OK),
        ("null-index", "output_index", Value::Null, reject(2)),
        ("bad-index", "output_index", json!("0"), reject(2)),
        ("negative-index", "output_index", json!(-1), reject(2)),
        ("null-part", "content_index", Value::Null, reject(2)),
        ("bad-part", "content_index", json!(false), reject(2)),
        ("null-id", "item_id", Value::Null, reject(2)),
        ("bad-id", "item_id", json!(0), reject(2)),
        ("blank-id", "item_id", json!(""), reject(2)),
        ("null-text", "text", Value::Null, ('I', 2)),
        ("bad-text", "text", json!(1), ('I', 2)),
    ] {
        cases.push(case(
            name,
            vec![delta(), field_done(key, value), single.clone()],
            want,
        ));
    }
    matrix("locator", cases).await;
}

#[tokio::test]
async fn z75_part_evidence_is_not_an_aggregate_or_a_terminal() {
    let single = finish(json!([message()]));
    let mut empty = message();
    empty["content"][0]["text"] = json!("");
    let mut second = message();
    second["id"] = json!("m2");
    let mut empty_second = empty.clone();
    empty_second["id"] = json!("m2");
    let mut parts = message();
    parts["content"] = json!([{"type":"output_text","text":""},{"type":"output_text","text":TEXT}]);
    let mut stale = both();
    stale["response"]["output_text"] = json!("other");
    let mut refused = both();
    refused["response"]["refusal"] = json!(true);
    let mut incomplete = both();
    incomplete["response"]["output"][1]["status"] = json!("incomplete");
    let mut wrong = message();
    wrong["content"][0]["text"] = json!("other");
    let item = json!({"type":"response.output_item.done","output_index":1,"item":wrong});
    let part = json!({"type":"response.content_part.done","output_index":1,"item_id":"m","content_index":0,"part":{"type":"output_text","text":TEXT}});
    let mut rows = vec![
        case(
            "duplicate",
            vec![delta(), done(), done(), single.clone()],
            OK,
        ),
        case(
            "conflict",
            vec![
                delta(),
                done(),
                field_done("text", json!("other")),
                single.clone(),
            ],
            reject(3),
        ),
        case(
            "after-done",
            vec![done(), delta(), single.clone()],
            reject(2),
        ),
        case(
            "wrong-done",
            vec![delta(), field_done("text", json!("other")), single.clone()],
            reject(3),
        ),
        case(
            "item-conflict",
            vec![delta(), at(done(), 1, "m"), item, both()],
            reject(3),
        ),
        case(
            "part-agrees",
            vec![delta(), at(done(), 1, "m"), part.clone(), both()],
            OK,
        ),
        case(
            "part-conflict",
            vec![
                delta(),
                part,
                at(field_done("text", json!("other")), 1, "m"),
                both(),
            ],
            reject(3),
        ),
        case(
            "same-total-wrong-item",
            vec![delta(), done(), finish(json!([empty, second]))],
            reject(3),
        ),
        case(
            "same-total-wrong-part",
            vec![delta(), done(), finish(json!([parts]))],
            reject(3),
        ),
        case(
            "two-candidates",
            vec![
                delta(),
                done(),
                finish(json!([reasoning(), message(), empty_second])),
            ],
            reject(3),
        ),
        case(
            "aggregate-conflict",
            vec![delta(), at(done(), 1, "m"), stale],
            reject(3),
        ),
        case(
            "refused",
            vec![delta(), at(done(), 1, "m"), refused],
            reject(3),
        ),
        case(
            "call",
            vec![
                delta(),
                done(),
                json!({"type":"response.function_call_arguments.delta"}),
                single.clone(),
            ],
            reject(3),
        ),
        case(
            "incomplete",
            vec![delta(), at(done(), 1, "m"), incomplete],
            reject(3),
        ),
        case(
            "only-reasoning",
            vec![finish(json!([reasoning()]))],
            reject(1),
        ),
        case("no-final", vec![delta(), done()], ('I', 3)),
    ];
    for c in &mut rows {
        c.ordinary = match c.name {
            "only-reasoning" | "no-final" | "call" => 'I',
            "incomplete" => 'U',
            _ => 'Y',
        };
    }
    matrix("parts", rows).await;
}

#[tokio::test]
async fn z75_mixed_completion_cannot_move_between_matching_candidates() {
    let mut empty = message();
    empty["id"] = json!("m2");
    empty["content"][0]["text"] = json!("");
    let mut alternate = message();
    alternate["id"] = json!("m3");
    alternate["content"][0]["text"] = json!(&TEXT[3..]);
    let mut first = message();
    first["content"][0]["text"] = json!(&TEXT[..3]);
    let split = finish(json!([first, alternate]));
    let prefix = field_done("text", json!(&TEXT[..3]));
    let suffix = field_done("text", json!(&TEXT[3..]));
    let mut anonymous = both();
    for row in anonymous["response"]["output"].as_array_mut().unwrap() {
        row.as_object_mut().unwrap().remove("id");
    }
    let mut legacy = message();
    legacy.as_object_mut().unwrap().remove("id");
    let item = json!({"type":"response.output_item.done","item":legacy});
    let mut index_one = item.clone();
    index_one["output_index"] = json!(1);
    let selected = field_done("output_index", json!(1));
    matrix(
        "candidates",
        vec![
            case("no-ids-no-done", vec![delta(), anonymous.clone()], OK),
            case(
                "no-ids-with-done",
                vec![delta(), done(), anonymous.clone()],
                reject(3),
            ),
            case(
                "no-ids-with-index",
                vec![delta(), selected.clone(), anonymous.clone()],
                OK,
            ),
            case(
                "item-also-defaults",
                vec![delta(), selected, item, anonymous.clone()],
                reject(4),
            ),
            case(
                "located-item",
                vec![delta(), done(), index_one, anonymous],
                reject(4),
            ),
            case(
                "first-matches",
                vec![delta(), done(), finish(json!([message(), empty]))],
                OK,
            ),
            case(
                "aggregate-not-a-part",
                vec![delta(), done(), split.clone()],
                reject(3),
            ),
            case(
                "first-part-only",
                vec![delta(), prefix.clone(), split.clone()],
                OK,
            ),
            case(
                "two-located",
                vec![
                    delta(),
                    at(prefix, 0, "m"),
                    at(suffix.clone(), 1, "m3"),
                    split.clone(),
                ],
                OK,
            ),
            case("second-not-first", vec![delta(), suffix, split], reject(3)),
        ],
    )
    .await;
}

#[tokio::test]
async fn z75_content_kind_and_independent_reasoning_ownership_stay_strict() {
    let mut cases = vec![];
    for kind in ["response.content_part.added", "response.content_part.done"] {
        for (label, i, id, ty, want) in [
            ("visible", 1, "m", "output_text", OK),
            ("not-message-content", 1, "m", "reasoning_text", reject(1)),
            ("not-reason-content", 0, "r", "reasoning_text", reject(1)),
        ] {
            let frame = at(json!({"type":kind,"part":{"type":ty,"text":TEXT}}), i, id);
            cases.push(case(label, vec![frame, at(done(), 1, "m"), both()], want));
        }
    }
    for kind in [
        "response.reasoning_text.delta",
        "response.reasoning_text.done",
    ] {
        for (i, id, want) in [(0, "r", OK), (1, "m", reject(3)), (2, "r", reject(3))] {
            let frame = json!({"type":kind,"output_index":i,"item_id":id});
            cases.push(case("separate", vec![frame, delta(), both()], want));
        }
    }
    matrix("kinds", cases).await;
}
