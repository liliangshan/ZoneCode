//! All tests use the existing JSON / fragmented SSE fixtures. A partial reply
//! may be visible before the decoder discovers it cannot be a terminal answer.
use super::*;

fn valid(p: Protocol, body: &Value, chunks: Option<&str>) -> bool {
    let mut d = decode::Decoder::new(p);
    if let Some(raw) = chunks {
        for b in raw.as_bytes().chunks(1) {
            if d.feed(b, &mut |_| {}).is_err() {
                return false;
            }
        }
    } else if d.full(body, &mut |_| {}).is_err() {
        return false;
    }
    d.finish(&[Tool {
        name: "lookup",
        description: "fixture",
        schema: json!({}),
    }])
    .is_ok()
}
fn wire(events: &[Value]) -> String {
    events.iter().map(|e| format!("data: {e}\n\n")).collect()
}
#[test]
fn z08_chat_missing_or_unexpected_calls() {
    let p = OpenaiCompatible;
    for (reason, calls, expected) in [
        ("tool_calls", false, false),
        ("stop", true, false),
        ("stop", false, true),
        ("tool_calls", true, true),
    ] {
        let mut body = full(p);
        let c = &mut body["choices"][0];
        c["finish_reason"] = json!(reason);
        if !calls {
            c["message"]["tool_calls"] = json!([]);
        }
        let mut delta = c["message"].clone();
        if calls {
            delta["tool_calls"][0]["index"] = json!(0);
        }
        let raw = wire(&[json!({"choices":[{"delta":delta,"finish_reason":reason}]})])
            + "data: [DONE]\n\n";
        assert_eq!(
            valid(p, &body, None),
            expected,
            "full {reason}, calls={calls}"
        );
        assert_eq!(
            valid(p, &Value::Null, Some(&raw)),
            expected,
            "stream {reason}, calls={calls}"
        );
    }
}
#[test]
fn z08_messages_stop_must_match_closed_blocks() {
    let p = Anthropic;
    let mut body = full(p);
    body["content"][1] = json!({"type":"text","text":"progress"});
    assert!(!valid(p, &body, None));
    let mut body = full(p);
    body["stop_reason"] = json!("end_turn");
    assert!(!valid(p, &body, None));
    let events: Vec<Value> = stream(p)
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    for case in [
        "missing",
        "unterminated",
        "mismatch",
        "conflict",
        "duplicate",
        "partial",
    ] {
        let mut broken = events.clone();
        match case {
            "missing" => broken.retain(|e| e["index"] != 1),
            "unterminated" => {
                broken.retain(|e| e["type"] != "content_block_stop" || e["index"] != 1)
            }
            "mismatch" => broken[9]["delta"]["stop_reason"] = json!("end_turn"),
            "conflict" => broken.insert(
                10,
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
            ),
            "duplicate" => broken.insert(6, events[5].clone()),
            _ => {
                broken.remove(7);
            }
        }
        assert!(!valid(p, &Value::Null, Some(&wire(&broken))), "{case}");
    }
}
#[test]
fn z08_responses_require_final_call_evidence() {
    let p = V1Response;
    let mut body = full(p);
    body["output"][1]["status"] = json!("incomplete");
    assert!(!valid(p, &body, None));
    for case in [
        "missing",
        "replaced",
        "failed",
        "unfinished",
        "changed_args",
    ] {
        let mut events: Vec<Value> = stream(p)
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let response = &mut events.last_mut().unwrap()["response"];
        match case {
            "missing" => {
                response["output"].as_array_mut().unwrap().pop();
            }
            "replaced" => response["output"][1]["call_id"] = json!("different"),
            "failed" => response["status"] = json!("failed"),
            "changed_args" => response["output"][1]["arguments"] = json!("{\"city\":\"杭州\"} "),
            _ => response["output"][1]["status"] = json!("in_progress"),
        }
        assert!(!valid(p, &Value::Null, Some(&wire(&events))), "{case}");
    }
}
#[test]
fn z08_complete_invalid_calls_are_rejected_not_lost() {
    for mut body in [full(Anthropic), full(V1Response)] {
        let (protocol, key, id) = if body.get("output").is_some() {
            (V1Response, "output", "call_id")
        } else {
            (Anthropic, "content", "id")
        };
        body[key][1][id] = json!(" ");
        let mut decoder = decode::Decoder::new(protocol);
        let reply = decoder
            .full(&body, &mut |_| {})
            .and_then(|_| decoder.finish(&[]));
        assert_eq!(reply, Err(Failure::ToolArguments));
    }
    let mut decoder = decode::Decoder::new(OpenaiCompatible);
    let raw = wire(&[
        json!({"choices":[{"delta":{"content":"progress"},"finish_reason":"stop"}]}),
        json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
    ]) + "data: [DONE]\n\n";
    let mut visible = String::new();
    assert_eq!(
        decoder.feed(raw.as_bytes(), &mut |s| visible.push_str(s)),
        Err(Failure::Upstream)
    );
    assert_eq!(visible, "progress");
}

fn summary(p: Protocol, raw: &str) -> bool {
    let mut d = decode::Decoder::summary_stream(p);
    for byte in raw.as_bytes().chunks(1) {
        if d.feed(byte, &mut |_| {}).is_err() {
            return false;
        }
    }
    d.finish(&[Tool {
        name: "lookup",
        description: "",
        schema: json!({}),
    }])
    .is_ok()
}

fn native_text() -> String {
    wire(&[
        json!({"type":"message_start","message":{"id":"a"}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"abc"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}),
        json!({"type":"message_stop"}),
    ])
}

#[test]
fn z48_messages_and_actual_cli_bytes() {
    let raw = native_text();
    for reason in ["end_turn", "stop_sequence"] {
        let s = raw.replace("end_turn", reason);
        assert!(summary(Anthropic, &s));
        assert!(decode::Decoder::verify_summary(s.as_bytes(), "abc").is_ok());
    }
    let omit = |name: &str| {
        raw.split_inclusive("\n\n")
            .filter(|line| !line.contains(name))
            .collect::<String>()
    };
    for broken in [
        omit("message_delta"),
        omit("message_stop"),
        omit("content_block_stop"),
        omit("content_block_start"),
        raw.replace("abc", "　 "),
        raw.replace("end_turn", "max_tokens"),
        raw.replace("end_turn", "tool_use"),
        raw.replace("end_turn", "refusal"),
        raw.replace("text_delta", "input_json_delta"),
        raw.replace("\"text\"", "\"thinking\""),
        raw.replace("\"text\"", "\"server_tool_use\""),
        raw.replace("\"abc\"", "\"\""),
        ": heartbeat\n\n".into(),
        String::new(),
    ] {
        assert!(!summary(Anthropic, &broken));
        assert!(decode::Decoder::verify_summary(broken.as_bytes(), "abc").is_err());
    }
    for broken in [
        raw.replace("abc", "def"),
        raw.replacen("data:", "event: error\ndata:", 1),
        raw.clone() + &raw,
        raw.clone() + "data: {\"type\":\"error\"}\n\n",
    ] {
        assert!(decode::Decoder::verify_summary(broken.as_bytes(), "abc").is_err());
    }
    let call_only = stream(Anthropic)
        .lines()
        .filter(|l| !l.contains("\"index\":0"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let call_only = call_only.replace("\"index\":1", "\"index\":0");
    assert!(valid(Anthropic, &Value::Null, Some(&call_only)));
    assert!(!summary(Anthropic, &call_only));
    for p in PROTOCOLS {
        let mixed = stream(p);
        assert!(valid(p, &Value::Null, Some(&mixed)));
        assert!(!summary(p, &mixed));
    }
}

#[test]
fn z48_chat_stop_and_usage_trailer() {
    let done = "data: [DONE]\n\n";
    let usage = wire(&[json!({"choices":[],"usage":{"completion_tokens":3}})]);
    let frame = |delta: Value, reason: Value| {
        wire(&[json!({"choices":[{"delta":delta,"finish_reason":reason}]})])
    };
    let ok = frame(json!({"content":"abc"}), json!("stop"));
    for tail in [done.to_owned(), usage.clone() + done] {
        assert!(summary(OpenaiCompatible, &(ok.clone() + &tail)));
    }
    for raw in [
        ok.clone() + &usage,
        usage + done,
        done.into(),
        frame(json!({"content":"abc"}), Value::Null) + done,
        frame(json!({"content":"abc"}), json!("length")) + done,
        frame(json!({"content":"abc","refusal":"denied"}), json!("stop")) + done,
        frame(
            json!({"content":"abc","function_call":{"name":"lookup"}}),
            json!("stop"),
        ) + done,
        frame(json!({"reasoning_content":"abc"}), json!("stop")) + done,
        frame(json!({"content":"\n　"}), json!("stop")) + done,
        ok.clone() + &ok + done,
    ] {
        assert!(!summary(OpenaiCompatible, &raw));
    }
}

#[test]
fn z48_responses_final_and_intermediate_evidence() {
    let delta = wire(&[json!({"type":"response.output_text.delta","delta":"abc"})]);
    let final_item = json!({"type":"message","content":[{"type":"output_text","text":"abc"}]});
    let end = |item: Value| {
        wire(&[
            json!({"type":"response.completed","response":{"output":[item],"status":"completed"}}),
        ])
    };
    let complete = end(final_item.clone());
    assert!(summary(V1Response, &complete));
    assert!(summary(V1Response, &(delta.clone() + &complete)));
    let done = wire(&[
        json!({"type":"response.output_text.done","text":"abc"}),
        json!({"type":"response.output_item.done","item":final_item}),
    ]);
    assert!(summary(V1Response, &(delta.clone() + &done + &complete)));
    for raw in [
        delta.clone(),
        complete.replace("\"status\":\"completed\"", "\"status\":\"incomplete\""),
        end(json!({"type":"reasoning","summary":[{"type":"summary_text","text":"abc"}]})),
        end(
            json!({"type":"message","content":[{"type":"refusal"},{"type":"output_text","text":"abc"}]}),
        ),
        delta.clone() + &complete.replace("abc", "def"),
        delta.clone() + &complete.replace("abc", "abcd"),
        delta.clone() + &complete.replace("\"output\":", "\"output_text\":\"xyz\",\"output\":"),
        delta.clone() + &done.replace("abc", "def") + &complete,
        complete.replace("abc", "　"),
    ] {
        assert!(!summary(V1Response, &raw));
    }
    for event in [
        json!({"type":"response.incomplete"}),
        json!({"type":"response.refusal.delta"}),
        json!({"type":"response.output_item.added","item":{"type":"custom_tool_call"}}),
        json!({"type":"response.content_part.done","part":{"type":"refusal"}}),
        json!({"type":"response.output_text.done","text":"other"}),
        json!({"type":"response.function_call_arguments.delta","delta":"{}"}),
    ] {
        assert!(!summary(
            V1Response,
            &(delta.clone() + &wire(&[event]) + &complete)
        ));
    }
}

#[test]
fn z08_normal_and_invalid_controls() {
    for p in PROTOCOLS {
        assert!(valid(p, &full(p), None));
        assert!(valid(p, &Value::Null, Some(&stream(p))));
        let mut only = full(p);
        let list = match p {
            Anthropic => {
                only["content"].as_array_mut().unwrap().remove(0);
                &mut only["content"]
            }
            OpenaiCompatible => {
                only["choices"][0]["message"]["content"] = Value::Null;
                &mut only["choices"][0]["message"]["tool_calls"]
            }
            V1Response => {
                only["output"].as_array_mut().unwrap().remove(0);
                &mut only["output"]
            }
        };
        let same = list[0].clone();
        list.as_array_mut().unwrap().push(same);
        assert!(!valid(p, &only, None));
        let mut pure = full(p);
        let call = match p {
            Anthropic => {
                pure["content"].as_array_mut().unwrap().remove(0);
                &mut pure["content"][0]
            }
            OpenaiCompatible => {
                pure["choices"][0]["message"]["content"] = Value::Null;
                &mut pure["choices"][0]["message"]["tool_calls"][0]
            }
            V1Response => {
                pure["output"].as_array_mut().unwrap().remove(0);
                &mut pure["output"][0]
            }
        };
        let key = if p == V1Response { "call_id" } else { "id" };
        let prior = call[key].take();
        call[key] = json!(" ");
        assert!(!valid(p, &pure, None));
        match p {
            Anthropic => pure["content"][0][key] = prior,
            OpenaiCompatible => pure["choices"][0]["message"]["tool_calls"][0][key] = prior,
            V1Response => pure["output"][0][key] = prior,
        }
        assert!(valid(p, &pure, None));
    }
}
