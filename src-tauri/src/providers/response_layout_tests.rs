//! Synthetic comparisons only. No request dumps; the candidate is never a transport option.
use super::*;
use crate::runtime::admission_view;
use CacheMode::{Auto, Off, Passthrough};

const MODES: [(CacheMode, bool); 4] = [
    (Auto, false),
    (Passthrough, false),
    (Off, false),
    (Passthrough, true),
];

fn history(reminder: &str, prompt: &str) -> Value {
    let mut raw = source();
    let mut last = raw["messages"][0].take();
    last["content"][0]["text"] = json!(prompt);
    raw["messages"] = json!([
        {"role":"user","content":"first"},
        {"role":"assistant","content":"answer"},
        {"role":"system","content":[]},
        {"role":"system","content":[{"type":"text","text":reminder,"cache_control":{"type":"ephemeral"}}]},
        last,
        {"role":"system","content":"tail"}
    ]);
    raw
}

fn render(request: &BoundRequest, source: &Value) -> Result<Value> {
    let tools = source["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| Tool {
            name: t["name"].as_str().unwrap(),
            description: t["description"].as_str().unwrap_or_default(),
            schema: t["input_schema"].clone(),
        })
        .collect::<Vec<_>>();
    request.cli_body(source, &tools)
}

fn bind(
    store: &Store,
    owner: (Uuid, Area),
    mode: (CacheMode, bool),
    session: Uuid,
    prompt: &str,
) -> BoundRequest {
    save(
        store,
        V1Response,
        &ModelSettings {
            cache_mode: mode.0,
            explicit_cache: mode.1,
            ..Default::default()
        },
    );
    let mut request = BoundRequest::prepare(store, owner, ModelRole::Normal, prompt).unwrap();
    request.bind_session(session);
    request
}

const SHORT: &str = "Follow the developer instructions.";

// Retain only the number and positions of system blocks. The other rows, tool
// definitions and images must come from the admitted, filtered view, never raw.
struct Order {
    top: usize,
    rows: Vec<Option<usize>>,
}

fn count(content: &Value) -> usize {
    content
        .as_array()
        .map_or(usize::from(!content.is_null()), Vec::len)
}

fn admit(request: &BoundRequest, raw: Value, ids: Option<&[String]>) -> Option<(Order, Value)> {
    let order = Order {
        top: count(&raw["system"]),
        rows: raw["messages"]
            .as_array()?
            .iter()
            .map(|row| (row["role"] == "system").then(|| count(&row["content"])))
            .collect(),
    };
    let view = admission_view(raw)?;
    request.accepts_cli(&view, ids).then_some((order, view))
}

#[derive(Clone, Copy)]
enum Scope {
    Main,
    Child,
    Internal,
    NativeSearch,
}

// A counterfactual shape, not a second relay. Reuse the actual protocol
// converter even for a single CLI row: one row can expand into several items.
fn candidate(request: &BoundRequest, order: &Order, clean: &Value, scope: Scope) -> Result<Value> {
    let mut body = render(request, clean)?;
    if request.protocol() != V1Response
        || request.identity().2 != ModelRole::Normal
        || !matches!(scope, Scope::Main)
    {
        return Ok(body);
    }
    let parts = match &clean["system"] {
        Value::String(text) => vec![json!({"type":"text","text":text})],
        Value::Array(parts) => parts.clone(),
        Value::Null => vec![],
        _ => return Err(Failure::Configuration),
    };
    let mut blocks = parts.as_slice();
    let mut developer = |n: usize| -> Result<Option<Value>> {
        let (chunk, rest) = blocks.split_at_checked(n).ok_or(Failure::Configuration)?;
        blocks = rest;
        if !chunk
            .iter()
            .any(|v| v["text"].as_str().is_some_and(|s| !s.trim().is_empty()))
        {
            return Ok(None);
        }
        let section = render(
            request,
            &json!({"system":chunk,"max_tokens":clean["max_tokens"],"messages":[]}),
        )?;
        let content = section
            .get("instructions")
            .unwrap_or(&section["input"][0]["content"]);
        if content.is_null() {
            return Err(Failure::Configuration);
        }
        Ok(Some(json!({"role":"developer","content":content})))
    };
    let mut input = vec![];
    let top = developer(order.top)?;
    let has_top = top.is_some();
    input.extend(top);
    let mut history = clean["messages"]
        .as_array()
        .ok_or(Failure::Configuration)?
        .iter();
    for step in &order.rows {
        if let Some(n) = step {
            input.extend(developer(*n)?);
        } else {
            let row = history.next().ok_or(Failure::Configuration)?;
            let mut group = render(
                request,
                &json!({"max_tokens":clean["max_tokens"],"messages":[row]}),
            )?;
            input.append(
                group["input"]
                    .as_array_mut()
                    .ok_or(Failure::Configuration)?,
            );
        }
    }
    if history.next().is_some() || !blocks.is_empty() {
        return Err(Failure::Configuration);
    }
    let map = body.as_object_mut().unwrap();
    if !has_top {
        map.remove("prompt_cache_key");
        map.remove("prompt_cache_options");
    }
    if input.iter().any(|v| v["role"] == "developer") {
        map.insert("instructions".into(), json!(SHORT));
    } else {
        map.remove("instructions");
    }
    map.insert("input".into(), Value::Array(input));
    Ok(body)
}

fn roles(body: &Value) -> Vec<&str> {
    body["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            row["role"]
                .as_str()
                .or_else(|| row["type"].as_str())
                .unwrap()
        })
        .collect()
}

// Compare bytes only in memory. This is an ordered semantic projection, not a
// guess about any provider's tokenizer, cache key derivation or billing.
fn prefix(body: &Value, n: usize) -> Vec<u8> {
    serde_json::to_vec(&(
        &body["instructions"],
        &body["tools"],
        &body["prompt_cache_key"],
        &body["prompt_cache_options"],
        &body["input"].as_array().unwrap()[..n],
    ))
    .unwrap()
}

#[test]
fn z49_order_breakpoints_and_shared_prefix() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let session = Uuid::new_v4();
    for mode in MODES {
        let pass = mode == (Passthrough, false);
        let mut fixed = None;
        for (turn, (notice, prompt)) in [
            ("notice-A", "one"),
            ("notice-A", "two"),
            ("notice-B", "two"),
        ]
        .into_iter()
        .enumerate()
        {
            let request = bind(&store, owner, mode, session, prompt);
            let (order, view) = admit(&request, history(notice, prompt), None).unwrap();
            let actual = render(&request, &view).unwrap();
            let trial = candidate(&request, &order, &view, Scope::Main).unwrap();
            let expected = if pass {
                vec!["system", "user", "assistant", "user"]
            } else {
                vec!["user", "assistant", "user"]
            };
            assert!(roles(&actual) == expected);
            assert!(
                roles(&trial)
                    == [
                        "developer",
                        "user",
                        "assistant",
                        "developer",
                        "user",
                        "developer"
                    ]
            );
            assert!(trial["instructions"] == SHORT);
            for (i, wanted) in [(0, "fixed"), (3, notice), (4, prompt), (5, "tail")] {
                let content = &trial["input"][i]["content"];
                assert!(if pass {
                    content[0]["type"] == "input_text" && content[0]["text"] == wanted
                } else {
                    content == wanted
                });
            }
            assert!(actual["tools"] == trial["tools"]);
            if pass {
                for (index, source) in [
                    (0, &view["system"][0]),
                    (3, &view["system"][1]),
                    (4, &view["messages"][2]["content"][0]),
                ] {
                    assert!(
                        trial["input"][index]["content"][0]["cache_control"]
                            == source["cache_control"]
                    );
                }
            }
            for body in [&actual, &trial] {
                assert_eq!(body["tools"][0].get("cache_control").is_some(), pass);
                if pass {
                    assert!(body["tools"][0]["cache_control"] == view["tools"][0]["cache_control"]);
                }
                assert_eq!(
                    body.to_string().matches("\"cache_control\"").count(),
                    if pass { 4 } else { 0 }
                );
                if mode.1 {
                    assert!(body["prompt_cache_key"] == session.to_string());
                    assert!(body["prompt_cache_options"] == json!({"mode":"explicit","ttl":"30m"}));
                } else {
                    assert!(
                        body.get("prompt_cache_key").is_none()
                            && body.get("prompt_cache_options").is_none()
                    );
                }
            }
            let pair = (
                prefix(&actual, 2 + usize::from(pass)),
                prefix(&trial, 3),
                prefix(&trial, 4),
            );
            if let Some((a, b, c)) = &fixed {
                assert_eq!(*a == pair.0, turn == 1);
                assert!(*b == pair.1);
                assert_eq!(*c == pair.2, turn == 1);
            } else {
                // Field order of this serializer, not an ordering guarantee by the gateway.
                for (name, body, instructions) in
                    [("current", &actual, !pass), ("trial", &trial, true)]
                {
                    let mut fields = vec!["input"];
                    if instructions {
                        fields.push("instructions");
                    }
                    fields.extend(["max_output_tokens", "model"]);
                    if mode.1 {
                        fields.extend(["prompt_cache_key", "prompt_cache_options"]);
                    }
                    fields.extend(["reasoning", "store", "stream", "temperature", "tools"]);
                    assert!(
                        body.as_object()
                            .unwrap()
                            .keys()
                            .map(String::as_str)
                            .eq(fields.iter().copied())
                    );
                    eprintln!("mode={mode:?} {name}_fields={}", fields.join(","));
                }
                fixed = Some(pair);
            }
        }
    }
}

#[test]
fn z49_empty_slots_assistant_first_and_invalid_history() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    for mode in MODES {
        let request = bind(&store, owner, mode, Uuid::new_v4(), "hello");
        let mut raw = source();
        raw["system"] = Value::Null;
        raw["messages"] = json!([{"role":"assistant","content":"prior"},{"role":"system","content":[]},
            {"role":"system","content":"　"},{"role":"user","content":"hello"},{"role":"system","content":[]}]);
        let (order, view) = admit(&request, raw.clone(), None).unwrap();
        let actual = render(&request, &view).unwrap();
        let trial = candidate(&request, &order, &view, Scope::Main).unwrap();
        assert!(roles(&trial) == ["assistant", "user"]);
        for body in [&actual, &trial] {
            assert!(
                body.get("instructions").is_none()
                    && body.get("prompt_cache_key").is_none()
                    && body.get("prompt_cache_options").is_none()
            );
        }
        raw["messages"][1]["content"] = json!("middle");
        let (order, view) = admit(&request, raw.clone(), None).unwrap();
        let actual = render(&request, &view).unwrap();
        let trial = candidate(&request, &order, &view, Scope::Main).unwrap();
        assert!(roles(&trial) == ["assistant", "developer", "user"]);
        // A reminder alone can populate today's flattened system prefix. It
        // isn't an original top-level instruction in the trial layout.
        for field in ["prompt_cache_key", "prompt_cache_options"] {
            assert_eq!(actual.get(field).is_some(), mode.1);
            assert!(trial.get(field).is_none());
        }
        for bad in [
            json!([{"type":"tool_result"}]),
            json!([{"type":"image"}]),
            json!([{"type":"text","text":false}]),
            Value::Null,
        ] {
            let mut invalid = raw.clone();
            invalid["messages"][1]["content"] = bad;
            assert!(admit(&request, invalid, None).is_none());
        }
        for last in [
            json!({"role":"assistant","content":"hello"}),
            json!({"role":"user","content":"other"}),
            json!({"role":"system","content":"hello"}),
        ] {
            let mut invalid = raw.clone();
            invalid["messages"][3] = last;
            assert!(admit(&request, invalid, None).is_none());
        }
        raw["system"] = json!([{"type":"image"}]);
        let (order, view) = admit(&request, raw, None).unwrap();
        assert!(
            render(&request, &view).is_err()
                && candidate(&request, &order, &view, Scope::Main).is_err()
        );
    }
}

#[test]
fn z49_attachment_order_and_filtered_tool_results() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let image = |data: &str| json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":data}});
    let linked = |n| json!({"type":"url","url":format!("https://fixture.invalid/{n}")});
    for mode in MODES {
        let blocks = vec![
            image("YQ=="),
            json!({"type":"text","text":"hello"}),
            image("Yg=="),
        ];
        save(
            &store,
            V1Response,
            &ModelSettings {
                cache_mode: mode.0,
                explicit_cache: mode.1,
                ..Default::default()
            },
        );
        let mut request =
            BoundRequest::prepare_blocks(&store, owner, ModelRole::Normal, "hello", blocks.clone())
                .unwrap();
        request.bind_session(Uuid::new_v4());
        let mut raw = history("note", "hello");
        raw["tools"].as_array_mut().unwrap().insert(0,json!({"name":format!("{}{}",images::PREFIX,images::GENERATE),"input_schema":{"type":"object"}}));
        raw["messages"][4]["content"] = json!(blocks);
        for bad in [
            json!([blocks[2], blocks[1], blocks[0]]),
            json!([blocks[0], blocks[1]]),
            json!([blocks[0], blocks[1], image("Yw==")]),
        ] {
            let mut altered = raw.clone();
            altered["messages"][4]["content"] = bad;
            assert!(admit(&request, altered, None).is_none());
        }
        let (order, mut clean) = admit(&request, raw.clone(), None).unwrap();
        images::refresh(&mut clean, None);
        // Substitute only the post-admission outcome of the URL rewrite. No object I/O.
        for i in [0, 2] {
            clean["messages"][2]["content"][i]["source"] = linked(i);
        }
        let trial = candidate(&request, &order, &clean, Scope::Main).unwrap();
        let actual = render(&request, &clean).unwrap();
        let last = actual["input"].as_array().unwrap().last().unwrap();
        assert!(trial["input"][4] == *last);
        assert!(
            last["content"][0]["image_url"] == linked(0)["url"]
                && last["content"][1]["type"] == "input_text"
                && last["content"][2]["image_url"] == linked(2)["url"]
        );
        assert!(
            trial["tools"] == actual["tools"]
                && trial["tools"].as_array().unwrap().len() == 1
                && trial["tools"][0]["name"] == "read"
        );
        assert_eq!(
            trial["tools"][0].get("cache_control").is_some(),
            mode == (Passthrough, false)
        );
        assert!(!trial.to_string().contains("base64"));

        let ids = ["call-a".to_owned(), "call-b".to_owned()];
        raw["messages"][1]["content"] = json!([
            {"type":"tool_use","id":ids[0],"name":"read","input":{}},
            {"type":"tool_use","id":ids[1],"name":"read","input":{}}
        ]);
        let results = json!([
            {"type":"tool_result","tool_use_id":ids[0],"content":[{"type":"text","text":"result"},blocks[0]]},
            {"type":"tool_result","tool_use_id":ids[1],"content":"done"}
        ]);
        for bad in [
            json!([results[0]]),
            json!([results[0], results[0]]),
            json!([results[0], results[1], results[0]]),
            json!([results[0],{"type":"tool_result","tool_use_id":"foreign"}]),
        ] {
            raw["messages"][4]["content"] = bad;
            assert!(admit(&request, raw.clone(), Some(&ids)).is_none());
        }
        raw["messages"][4]["content"] = results;
        let (order, mut clean) = admit(&request, raw, Some(&ids)).unwrap();
        images::refresh(&mut clean, None);
        clean["messages"][2]["content"][0]["content"][1]["source"] = linked(3);
        let trial = candidate(&request, &order, &clean, Scope::Main).unwrap();
        let actual = render(&request, &clean).unwrap();
        assert!(
            roles(&trial)
                == [
                    "developer",
                    "user",
                    "function_call",
                    "function_call",
                    "developer",
                    "function_call_output",
                    "function_call_output",
                    "user",
                    "developer"
                ]
        );
        for (n, id) in ids.iter().enumerate() {
            assert!(
                trial["input"][2 + n]["call_id"] == *id && trial["input"][5 + n]["call_id"] == *id
            );
        }
        assert!(trial["input"][7]["content"][0]["image_url"] == linked(3)["url"]);
        let rows = |body: &Value| {
            body["input"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["role"] != "system" && r["role"] != "developer")
                .cloned()
                .collect::<Vec<_>>()
        };
        assert!(rows(&actual) == rows(&trial));
        assert!(!trial.to_string().contains("base64") && trial["tools"] == actual["tools"]);
    }
}

#[test]
fn z49_excluded_routes_and_session_keys() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let session = Uuid::new_v4();
    for p in PROTOCOLS {
        for role in [
            ModelRole::Normal,
            ModelRole::Compaction,
            ModelRole::TaskFlow,
        ] {
            save(
                &store,
                p,
                &ModelSettings {
                    explicit_cache: true,
                    cache_mode: Passthrough,
                    ..Default::default()
                },
            );
            let prompt = if role == ModelRole::Compaction {
                "/compact"
            } else {
                "hello"
            };
            let mut request = BoundRequest::prepare(&store, owner, role, prompt).unwrap();
            request.bind_session(session);
            let last = if role == ModelRole::Compaction {
                "CRITICAL: Respond with TEXT ONLY. Do NOT call any tools. <summary>"
            } else {
                prompt
            };
            let (order, clean) = admit(&request, history("reminder", last), None).unwrap();
            let actual = render(&request, &clean).unwrap();
            if p == V1Response {
                assert!(
                    actual["instructions"] == "fixed\nreminder\ntail"
                        && actual["input"][0]["role"] == "user"
                );
            }
            if p == Anthropic {
                assert!(
                    actual["system"] == clean["system"] && actual["messages"] == clean["messages"]
                );
            }
            if p == OpenaiCompatible {
                assert!(
                    actual["messages"][0]["role"] == "system"
                        && actual["messages"][0]["cache_control"]["prompt_cache_breakpoint"]["mode"]
                            == "explicit"
                );
            }
            for scope in [
                Scope::Main,
                Scope::Child,
                Scope::Internal,
                Scope::NativeSearch,
            ] {
                let trial = candidate(&request, &order, &clean, scope).unwrap();
                let changed =
                    p == V1Response && role == ModelRole::Normal && matches!(scope, Scope::Main);
                assert_eq!(actual != trial, changed);
            }
        }
    }
    save(
        &store,
        V1Response,
        &ModelSettings {
            explicit_cache: true,
            ..Default::default()
        },
    );
    for sid in [None, Some(Uuid::nil()), Some(session), Some(Uuid::new_v4())] {
        let mut request = BoundRequest::prepare(&store, owner, ModelRole::Normal, "hello").unwrap();
        if let Some(id) = sid {
            request.bind_session(id);
        }
        let (order, clean) = admit(&request, source(), None).unwrap();
        let key = sid.filter(|id| !id.is_nil()).map(|id| id.to_string());
        for body in [
            render(&request, &clean).unwrap(),
            candidate(&request, &order, &clean, Scope::Main).unwrap(),
        ] {
            assert!(body["prompt_cache_key"].as_str() == key.as_deref());
            assert_eq!(body.get("prompt_cache_options").is_some(), key.is_some());
        }
    }
}

#[test]
fn z49_no_billing_marker_rewrite() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let request = bind(&store, owner, (Auto, false), Uuid::new_v4(), "hello");
    for value in ["alpha", "beta"] {
        let mut raw = history("middle", "hello");
        let label = format!("x-anthropic-billing-header: cc_version=fixture; cch={value};");
        raw["system"][0]["text"] = json!(label);
        raw["messages"][0]["content"] = json!(label);
        let (order, view) = admit(&request, raw, None).unwrap();
        let actual = render(&request, &view).unwrap();
        let trial = candidate(&request, &order, &view, Scope::Main).unwrap();
        assert!(actual["instructions"].as_str().unwrap().starts_with(&label));
        assert!(
            actual["input"][0]["content"] == label
                && trial["input"][1]["content"] == label
                && trial["input"][0]["content"] == label
        );
    }
}

#[test]
fn z49_baseline_reminder_changes_the_existing_prefix() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let session = Uuid::new_v4();
    for mode in MODES {
        let request = bind(&store, owner, mode, session, "hello");
        let mut current = vec![];
        for reminder in ["notice-A", "notice-B"] {
            let raw = history(reminder, "hello");
            assert!(!request.accepts_cli(&raw, None));
            assert!(matches!(
                render(&request, &raw),
                Err(Failure::Configuration)
            ));
            let view = admission_view(raw).unwrap();
            assert!(request.accepts_cli(&view, None));
            assert_eq!(view["messages"].as_array().unwrap().len(), 3);
            let wire = render(&request, &view).unwrap();
            let pass = mode == (Passthrough, false);
            if pass {
                assert!(wire["instructions"].is_null() && wire["input"][0]["role"] == "system");
                assert!(wire["input"][0]["content"][1]["text"] == reminder);
            } else {
                assert!(wire["instructions"] == format!("fixed\n{reminder}\ntail"));
                assert!(wire["input"][0]["role"] == "user");
            }
            assert_eq!(wire.get("prompt_cache_key").is_some(), mode.1);
            current.push(if pass {
                wire["input"][0].clone()
            } else {
                wire["instructions"].clone()
            });
        }
        assert!(current[0] != current[1]);
        eprintln!("mode={mode:?} raw_admit=false normalized_admit=true same_prefix=false posts=0");
    }
}

#[path = "system_slot_tests.rs"]
mod slots;
