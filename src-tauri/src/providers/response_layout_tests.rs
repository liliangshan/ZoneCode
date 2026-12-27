//! Synthetic CLI histories through the production admission and wire layout. No request dumps.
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

fn render(request: &BoundRequest, layout: InstructionLayout, source: &Value) -> Result<Value> {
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
    request.cli_body(source, &tools, layout)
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

fn admit(
    request: &BoundRequest,
    raw: Value,
    ids: Option<&[String]>,
) -> Option<(InstructionLayout, Value)> {
    admission_view(request, raw, ids, false)
}

fn wire(request: &BoundRequest, raw: Value) -> Value {
    let (layout, view) = admit(request, raw, None).unwrap();
    render(request, layout, &view).unwrap()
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
        &body["metadata"],
        &body["user"],
        &body["prompt_cache_key"],
        &body["prompt_cache_options"],
        &body["input"].as_array().unwrap()[..n],
    ))
    .unwrap()
}

#[test]
fn responses_session_identity_uses_only_the_bound_turn() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let project = project(&tmp, &store);
    let mut source = source();
    source["metadata"] = json!({
        "session_id":"untrusted",
        "user_id":json!({"device_id":"device", "account_uuid":"account", "session_id":"foreign"}).to_string(),
        "extra":"unrelated"
    });
    let main = Uuid::new_v4();
    let parallel = Uuid::new_v4();
    for (area, session) in [(Area::Main, main), (Area::Parallel, parallel)] {
        for mode in MODES.into_iter().chain([(Off, true)]) {
            let mut request = bind(&store, (project, area), mode, session, "hello");
            for model in ["gpt-6-astra", "gpt-astra-last", "custom/responses-alias"] {
                request.target.model = model.into();
                let sent = wire(&request, source.clone());
                assert_eq!(sent["model"], model);
                assert_eq!(sent["store"], false);
                assert_eq!(sent.get("prompt_cache_key").is_some(), mode.1);
                assert_eq!(sent.get("prompt_cache_options").is_some(), mode.1);
                if mode == (Off, false) {
                    assert!(sent.get("user").is_none() && sent.get("metadata").is_none());
                } else {
                    let user = json!({"session_id": session}).to_string();
                    assert_eq!(sent["user"], user);
                    assert_eq!(
                        sent["metadata"],
                        json!({"session_id":session,"user_id":user})
                    );
                }
            }
        }
    }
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
            let raw = history(notice, prompt);
            assert!(!request.accepts_cli(&raw, None));
            let body = wire(&request, raw.clone());
            assert_eq!(
                roles(&body),
                [
                    "developer",
                    "user",
                    "assistant",
                    "developer",
                    "user",
                    "developer"
                ]
            );
            assert_eq!(body["instructions"], SHORT);
            for (i, wanted) in [
                (0, "fixed"),
                (1, "first"),
                (2, "answer"),
                (3, notice),
                (4, prompt),
                (5, "tail"),
            ] {
                let content = &body["input"][i]["content"];
                assert_eq!(content.as_array().unwrap().len(), 1);
                assert_eq!(
                    content[0]["type"],
                    if i == 2 { "output_text" } else { "input_text" }
                );
                assert_eq!(content[0]["text"], wanted);
            }
            for (sent, original) in [
                (&body["tools"][0], &raw["tools"][0]),
                (&body["input"][0]["content"][0], &raw["system"][0]),
                (
                    &body["input"][3]["content"][0],
                    &raw["messages"][3]["content"][0],
                ),
                (
                    &body["input"][4]["content"][0],
                    &raw["messages"][4]["content"][0],
                ),
            ] {
                assert_eq!(
                    sent.get("cache_control"),
                    pass.then_some(&original["cache_control"])
                );
            }
            assert_eq!(
                body.to_string().matches("\"cache_control\"").count(),
                if pass { 4 } else { 0 }
            );
            let mut fields = vec!["input", "instructions", "max_output_tokens"];
            if mode.0 != Off {
                fields.push("metadata");
            }
            fields.push("model");
            if mode.1 {
                assert_eq!(body["prompt_cache_key"], session.to_string());
                assert_eq!(
                    body["prompt_cache_options"],
                    json!({"mode":"explicit","ttl":"30m"})
                );
                fields.extend(["prompt_cache_key", "prompt_cache_options"]);
            }
            fields.extend(["reasoning", "store", "stream", "temperature", "tools"]);
            if mode.0 != Off {
                fields.push("user");
            }
            assert!(
                body.as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .eq(fields)
            );
            let pair = (prefix(&body, 3), prefix(&body, 4));
            if let Some((before, through)) = &fixed {
                assert!(*before == pair.0);
                assert_eq!(*through == pair.1, turn == 1);
            } else {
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
        let empty = wire(&request, raw.clone());
        assert_eq!(roles(&empty), ["assistant", "user"]);
        raw["messages"][1]["content"] = json!("middle");
        let middle = wire(&request, raw.clone());
        assert_eq!(roles(&middle), ["assistant", "developer", "user"]);
        // Only nonblank top-level instructions create a prefix and make a key eligible.
        for body in [&empty, &middle] {
            for field in ["instructions", "prompt_cache_key", "prompt_cache_options"] {
                assert!(body.get(field).is_none());
            }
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
        let (layout, view) = admit(&request, raw, None).unwrap();
        assert!(render(&request, layout, &view).is_err());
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
        let (layout, mut clean) = admit(&request, raw.clone(), None).unwrap();
        images::refresh(&mut clean, None);
        // Substitute only the post-admission outcome of the URL rewrite. No object I/O.
        for i in [0, 2] {
            clean["messages"][3]["content"][i]["source"] = linked(i);
        }
        let body = render(&request, layout, &clean).unwrap();
        let last = &body["input"][4];
        assert_eq!(
            roles(&body),
            [
                "developer",
                "user",
                "assistant",
                "developer",
                "user",
                "developer"
            ]
        );
        assert!(
            last["content"][0]["image_url"] == linked(0)["url"]
                && last["content"][1]["type"] == "input_text"
                && last["content"][2]["image_url"] == linked(2)["url"]
        );
        assert!(body["tools"].as_array().unwrap().len() == 1 && body["tools"][0]["name"] == "read");
        assert_eq!(
            body["tools"][0].get("cache_control").is_some(),
            mode == (Passthrough, false)
        );
        assert!(!body.to_string().contains("base64"));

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
        let (layout, mut clean) = admit(&request, raw, Some(&ids)).unwrap();
        images::refresh(&mut clean, None);
        clean["messages"][3]["content"][0]["content"][1]["source"] = linked(3);
        let tools = body["tools"].clone();
        let body = render(&request, layout, &clean).unwrap();
        assert!(
            roles(&body)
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
                body["input"][2 + n]["call_id"] == *id && body["input"][5 + n]["call_id"] == *id
            );
        }
        assert!(body["input"][7]["content"][0]["image_url"] == linked(3)["url"]);
        assert_eq!(body["input"][5]["output"], "result");
        assert_eq!(body["input"][6]["output"], "done");
        assert!(!body.to_string().contains("base64") && body["tools"] == tools);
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
            for child in [false, true] {
                let (layout, clean) =
                    admission_view(&request, history("reminder", last), None, child).unwrap();
                let actual = render(&request, layout, &clean).unwrap();
                let ordered = p == V1Response && role == ModelRole::Normal && !child;
                assert_eq!(layout == InstructionLayout::Developer, ordered);
                assert_eq!(
                    layout == InstructionLayout::ChatCompletions,
                    p == OpenaiCompatible && role == ModelRole::Normal && !child
                );
                match p {
                    V1Response if ordered => assert_eq!(actual["instructions"], SHORT),
                    V1Response => {
                        assert_eq!(actual["instructions"], "fixed\nreminder\ntail");
                        assert_eq!(roles(&actual), ["user", "assistant", "user"]);
                    }
                    Anthropic => assert!(
                        actual["system"] == clean["system"]
                            && actual["messages"] == clean["messages"]
                    ),
                    OpenaiCompatible => {
                        assert_eq!(actual["messages"][0]["role"], "system");
                        assert_eq!(
                            actual["messages"][0]["cache_control"]["prompt_cache_breakpoint"]["mode"],
                            "explicit"
                        );
                    }
                }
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
        let key = sid.filter(|id| !id.is_nil()).map(|id| id.to_string());
        let body = wire(&request, source());
        assert_eq!(body["instructions"], SHORT);
        assert_eq!(body["prompt_cache_key"].as_str(), key.as_deref());
        assert_eq!(body.get("prompt_cache_options").is_some(), key.is_some());
        assert_eq!(body.get("user").is_some(), key.is_some());
        assert_eq!(body.get("metadata").is_some(), key.is_some());
        for kind in ["title", "schema", "search"] {
            let mut internal = history("note", "hello");
            match kind {
                "title" => internal["system"] = json!("Generate a concise, sentence-case title"),
                "schema" => internal["output_config"] = json!({"format":{"type":"json_schema"}}),
                _ => {
                    internal["tools"] = json!([{"type":"web_search_20250305","name":"web_search","input_schema":{}}])
                }
            }
            let sent = wire(&request, internal);
            assert!(
                sent["instructions"]
                    .as_str()
                    .unwrap()
                    .ends_with("\nnote\ntail")
            );
            assert_eq!(roles(&sent), ["user", "assistant", "user"]);
            assert_eq!(sent.get("prompt_cache_key"), body.get("prompt_cache_key"));
            assert!(sent.get("metadata").is_none() && sent.get("user").is_none());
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
        let body = wire(&request, raw);
        for i in [0, 1] {
            assert_eq!(body["input"][i]["content"][0]["text"], label);
        }
    }
}

#[test]
fn z49_tool_round_appends_to_the_complete_previous_input() {
    let (tmp, store) = imported("http://127.0.0.1:1/v1");
    let owner = (project(&tmp, &store), Area::Main);
    let session = Uuid::new_v4();
    let ids = ["call-1".to_owned()];
    for mode in MODES {
        let request = bind(&store, owner, mode, session, "hello");
        let pass = mode == (Passthrough, false);
        let mut raw = source();
        raw["system"]
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"type":"text","text":"prefix"}));
        raw["messages"] = json!([
            {"role":"user","content":[{"type":"text","text":"context"},{"type":"text","text":"hello"}]},
            {"role":"system","content":[{"type":"text","text":"environment","cache_control":{"type":"ephemeral"}}]}
        ]);
        let first = wire(&request, raw.clone());
        assert_eq!(roles(&first), ["developer", "user", "developer"]);
        let input = &first["input"];
        assert_eq!(
            input[0]["content"].as_array().unwrap().len(),
            if pass { 2 } else { 1 }
        );
        assert_eq!(
            input[0]["content"][0]["text"],
            if pass { "prefix" } else { "prefix\nfixed" }
        );
        assert_eq!(
            input[1]["content"],
            json!([{"type":"input_text","text":"context"},{"type":"input_text","text":"hello"}])
        );
        assert_eq!(input[2]["content"][0].get("cache_control").is_some(), pass);
        raw["messages"].as_array_mut().unwrap().extend([
            json!({"role":"assistant","content":[{"type":"thinking"},{"type":"tool_use","id":ids[0],"name":"read","input":{}}]}),
            json!({"role":"user","content":[{"type":"tool_result","tool_use_id":ids[0],"content":"ok"}]}),
            json!({"role":"system","content":[{"type":"text","text":"catalog update"},{"type":"tool_addition","tool":{"name":"not-granted"}}]}),
        ]);
        let (layout, view) = admit(&request, raw.clone(), Some(&ids)).unwrap();
        let next = render(&request, layout, &view).unwrap();
        assert!(prefix(&first, 3) == prefix(&next, 3));
        assert_eq!(
            roles(&next),
            [
                "developer",
                "user",
                "developer",
                "function_call",
                "function_call_output",
                "developer"
            ]
        );
        assert_eq!(
            next["input"][5]["content"],
            json!([{"type":"input_text","text":"catalog update"}])
        );
        assert!(!next.to_string().contains("not-granted"));
        assert!(admission_view(&request, raw.clone(), Some(&ids), true).is_none());
        raw["messages"][4]["content"][0] = json!({"type":"tool_addition"});
        assert!(admit(&request, raw, Some(&ids)).is_none());
    }
}

#[path = "system_slot_tests.rs"]
mod slots;
