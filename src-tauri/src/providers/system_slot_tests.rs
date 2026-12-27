//! Compare production layouts with and without empty transcript slots.
use super::*;

fn slots(mut raw: Value) -> Value {
    let rows = raw["messages"].as_array_mut().unwrap();
    let empty = json!({"role":"system","content":[]});
    rows.insert(0, empty.clone());
    rows.insert(rows.len() - 1, empty.clone());
    rows.push(empty);
    raw
}

fn each_mode(mut check: impl FnMut(Protocol, (CacheMode, bool), &Store, (Uuid, Area), Uuid)) {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let session = Uuid::new_v4();
    for p in PROTOCOLS {
        for mode in MODES {
            save(
                &store,
                p,
                &ModelSettings {
                    cache_mode: mode.0,
                    explicit_cache: mode.1,
                    ..Default::default()
                },
            );
            check(p, mode, &store, owner, session);
        }
    }
}

#[test]
fn z66_empty_arrays_preserve_the_original_system_field_and_wire() {
    let mut failures = 0;
    each_mode(|p, mode, store, owner, session| {
        let mut request = BoundRequest::prepare(store, owner, ModelRole::Normal, "hello").unwrap();
        request.bind_session(session);
        let mut changed = [0; 7];
        let mut changed_view = 0;
        let mut added = 0;
        let mut added_field = 0;
        for (i, top) in [
            None,
            Some(Value::Null),
            Some(json!([])),
            Some(json!("  base\n")),
            Some(json!("")),
            Some(source()["system"].take()),
            Some(json!([{"type":"text","text":"","cache_control":{"type":"ephemeral"}}])),
        ]
        .into_iter()
        .enumerate()
        {
            let mut raw = source();
            raw.as_object_mut().unwrap().remove("system");
            if let Some(top) = top {
                raw["system"] = top;
            }
            let (layout, original) = admit(&request, raw.clone(), None).unwrap();
            assert!(original == raw);
            let control = render(&request, layout, &original).unwrap();
            let key = if p == V1Response { "input" } else { "messages" };
            let count = |body: &Value| body[key].as_array().unwrap().len();
            let row = match p {
                V1Response => matches!(i, 3 | 5),
                OpenaiCompatible => !raw["system"].is_null(),
                Anthropic => false,
            };
            assert_eq!(count(&control), 1 + usize::from(row));
            if row {
                assert_eq!(
                    control[key][0]["role"],
                    if p == V1Response {
                        "developer"
                    } else {
                        "system"
                    }
                );
            }
            if p == Anthropic {
                let mut expected = raw.get("system").cloned();
                if mode.0 == Off
                    && let Some(Value::Array(parts)) = &mut expected
                {
                    for part in parts {
                        part.as_object_mut().unwrap().remove("cache_control");
                    }
                }
                assert!(control.get("system") == expected.as_ref());
            }
            assert_eq!(
                control.get("instructions").is_some(),
                p == V1Response && matches!(i, 3 | 5)
            );
            let keyed = p != Anthropic && mode.1 && matches!(i, 3 | 5);
            assert_eq!(control.get("prompt_cache_key").is_some(), keyed);
            assert_eq!(control.get("prompt_cache_options").is_some(), keyed);
            if keyed {
                assert!(control["prompt_cache_key"] == json!(session));
            }
            let mut one = raw.clone();
            one["messages"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!({"role":"system","content":[]}));
            for input in [one, slots(raw)] {
                let (layout, view) = admit(&request, input, None).unwrap();
                assert!(view["messages"] == original["messages"]);
                changed_view += usize::from(view != original);
                let wire = render(&request, layout, &view).unwrap();
                added += count(&wire).saturating_sub(count(&control));
                added_field += usize::from(i < 2 && wire["system"].is_array());
                changed[i] += usize::from(wire != control);
            }
        }
        eprintln!(
            "Z66 {p:?} {mode:?} pairs=14 view_diff={changed_view} wire_diff={changed:?} added_rows={added} new_arrays={added_field}"
        );
        failures += changed_view + changed.iter().sum::<usize>();
    });
    assert_eq!(failures, 0);
}

#[test]
fn z66_text_is_not_a_slot_and_invalid_history_still_fails() {
    each_mode(|p, mode, store, owner, session| {
        let mut request = BoundRequest::prepare(store, owner, ModelRole::Normal, "hello").unwrap();
        request.bind_session(session);
        let mut raw = history("  note\n", "hello");
        raw["messages"][2] = json!({"role":"system","content":[{"type":"text","text":"","cache_control":{"type":"ephemeral"}}]});
        raw["messages"]
            .as_array_mut()
            .unwrap()
            .insert(2, json!({"role":"system","content":"　"}));
        let (layout, view) = admit(&request, raw.clone(), None).unwrap();
        let (_, padded) = admit(&request, slots(raw.clone()), None).unwrap();
        assert!(view == padded);
        let parts = view["system"].as_array().unwrap();
        if p == V1Response {
            assert_eq!(view, raw);
        } else {
            assert_eq!(parts.len(), 5);
            assert_eq!(parts[0], raw["system"][0]);
            assert_eq!(parts[1]["text"], "　");
            assert_eq!(parts[2], raw["messages"][3]["content"][0]);
            assert_eq!(parts[3], raw["messages"][4]["content"][0]);
            assert_eq!(parts[4]["text"], "tail");
        }
        let wire = render(&request, layout, &padded).unwrap();
        assert!(wire == render(&request, layout, &view).unwrap());
        let flat = "fixed\n　\n\n  note\n\ntail";
        let pass = mode == (Passthrough, false);
        let key = if p == V1Response { "input" } else { "messages" };
        let rows = wire[key].as_array().unwrap();
        if p == V1Response {
            assert_eq!(wire["instructions"], SHORT);
            assert_eq!(
                roles(&wire),
                [
                    "developer",
                    "user",
                    "assistant",
                    "developer",
                    "developer",
                    "user",
                    "developer"
                ]
            );
            for (i, wanted) in [(0, "fixed"), (3, ""), (4, "  note\n"), (6, "tail")] {
                let part = &rows[i]["content"][0];
                assert_eq!(part["type"], "input_text");
                assert_eq!(part["text"], wanted);
                assert_eq!(part.get("cache_control").is_some(), pass && i != 6);
            }
        } else {
            assert!(!rows.iter().any(|row| row["role"] == "developer"));
            if p == Anthropic || pass {
                let blocks = if p == Anthropic {
                    &wire["system"]
                } else {
                    &rows[0]["content"]
                };
                assert_eq!(blocks.as_array().unwrap().len(), parts.len());
                for (index, part) in parts.iter().enumerate() {
                    assert_eq!(blocks[index]["text"], part["text"]);
                    assert_eq!(
                        blocks[index].get("cache_control").is_some(),
                        mode.0 != Off && matches!(index, 0 | 2 | 3)
                    );
                }
            } else {
                assert!(rows[0]["content"] == flat && rows.len() == 4);
            }
        }
        if p != Anthropic && mode.1 {
            assert!(wire["prompt_cache_key"] == json!(session));
            assert!(wire["prompt_cache_options"] == json!({"mode":"explicit","ttl":"30m"}));
            if p == OpenaiCompatible {
                assert!(rows[0]["cache_control"]["prompt_cache_breakpoint"]["mode"] == "explicit");
            }
        }
        for top in [json!(false), json!({}), json!(3)] {
            let mut illegal = slots(source());
            illegal["system"] = top;
            assert!(admit(&request, illegal, None).is_none());
        }
        for text in ["", "　", "\t"] {
            let mut explicit = slots(source());
            explicit["system"] = Value::Null;
            explicit["messages"][1]["content"] = json!(text);
            let (_, normalized) = admit(&request, explicit, None).unwrap();
            if p == V1Response {
                assert!(normalized["system"].is_null());
                assert_eq!(normalized["messages"][0]["content"], text);
            } else {
                assert_eq!(normalized["system"], json!([{"type":"text","text":text}]));
            }
        }
    });
}

#[test]
fn z66_slots_keep_bound_images_and_tool_results_in_order() {
    let mut changed = 0;
    each_mode(|p, _, store, owner, session| {
        let image = |data: &str| json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":data}});
        let blocks = vec![
            image("YQ=="),
            json!({"type":"text","text":"hello"}),
            image("Yg=="),
        ];
        let mut request =
            BoundRequest::prepare_blocks(store, owner, ModelRole::Normal, "hello", blocks.clone())
                .unwrap();
        request.bind_session(session);
        let mut raw = source();
        raw.as_object_mut().unwrap().remove("system");
        raw["messages"][0]["content"] = json!(blocks);
        let ids = ["first".to_owned(), "second".to_owned()];
        for tools in [false, true] {
            let expected = tools.then_some(ids.as_slice());
            if tools {
                raw["messages"] = json!([
                    {"role":"assistant","content":ids.each_ref().map(|id|json!({"type":"tool_use","id":id,"name":"read","input":{}}))},
                    {"role":"user","content":ids.each_ref().map(|id|json!({"type":"tool_result","tool_use_id":id,"content":"ok"}))}
                ]);
            }
            let padded = slots(raw.clone());
            let (_, original) = admit(&request, raw.clone(), expected).unwrap();
            let (layout, view) = admit(&request, padded.clone(), expected).unwrap();
            assert!(view["messages"] == raw["messages"] && view["tools"] == raw["tools"]);
            let wire = render(&request, layout, &view).unwrap();
            changed += usize::from(wire != render(&request, layout, &original).unwrap());
            let rows = wire[if p == V1Response { "input" } else { "messages" }]
                .as_array()
                .unwrap();
            let last = rows.last().unwrap();
            if tools {
                for (i, id) in ids.iter().enumerate() {
                    let n = rows.len();
                    let (call, result) = match p {
                        Anthropic => (
                            &rows[0]["content"][i]["id"],
                            &last["content"][i]["tool_use_id"],
                        ),
                        OpenaiCompatible => (
                            &rows[n - 3]["tool_calls"][i]["id"],
                            &rows[n - 2 + i]["tool_call_id"],
                        ),
                        V1Response => (&rows[n - 4 + i]["call_id"], &rows[n - 2 + i]["call_id"]),
                    };
                    assert!(call == id.as_str() && result == call);
                }
            } else {
                let parts = &last["content"];
                assert!(parts.as_array().unwrap().len() == 3 && parts[1]["text"] == "hello");
                for i in [0, 2] {
                    let src = &blocks[i]["source"];
                    let url = format!("data:image/png;base64,{}", src["data"].as_str().unwrap());
                    assert!(match p {
                        Anthropic => &parts[i]["source"] == src,
                        OpenaiCompatible => parts[i]["image_url"]["url"] == url,
                        V1Response => parts[i]["image_url"] == url,
                    });
                }
            }
            let mut bad = padded;
            let n = bad["messages"].as_array().unwrap().len();
            let tail = bad["messages"][n - 2]["content"].as_array_mut().unwrap();
            if tools {
                tail[1] = tail[0].clone();
            } else {
                tail.swap(0, 2);
            }
            assert!(admit(&request, bad, expected).is_none());
        }
    });
    eprintln!("Z66 images_and_tools pairs=24 changed={changed} mismatched_tail_admitted=0");
    assert_eq!(changed, 0);
}
