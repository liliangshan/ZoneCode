//! Two independent queue heads per pair, never a retry with a different layout.
use super::*;
use crate::runtime::presentation::State as RequestState;
use crate::storage::{CacheMode, CatalogAction, ModelSettings};
use CacheMode::{Auto, Off, Passthrough};
use Protocol::*;

const PARENT: &str = "toolu_site_0";
const CHILD: &str = "toolu_site_1";
const LAST: &str = "toolu_site_3";

fn request(step: usize, padded: bool) -> Value {
    let mut raw = match step {
        0 => body(json!("A")),
        1 => body(json!("child")),
        2 => result(CHILD),
        3 => result(PARENT),
        4 => result(LAST),
        _ => unreachable!(),
    };
    let hint = json!({"type":"ephemeral"});
    match step {
        0 => (),
        1 => raw["system"] = Value::Null,
        2 => raw["system"] = json!([]),
        3 => {
            raw["system"] = json!([{"type":"text","text":"base","cache_control":hint}]);
            let last = raw["messages"][0].take();
            raw["messages"] = json!([
                {"role":"assistant","content":"prior"},
                {"role":"system","content":[{"type":"text","text":"middle","cache_control":hint}]},
                last, {"role":"system","content":"tail"}
            ]);
        }
        4 => raw["system"] = json!("  end\n"),
        _ => unreachable!(),
    }
    if padded {
        let rows = raw["messages"].as_array_mut().unwrap();
        let slot = json!({"role":"system","content":[]});
        rows.insert(0, slot.clone());
        if step != 0 {
            rows.push(slot);
        }
    }
    raw
}

fn invalid() -> Vec<Value> {
    let empty = json!({"role":"system","content":[]});
    let user = json!({"role":"user","content":"A"});
    let mut bad = vec![];
    for rows in [
        json!([empty]),
        json!([empty, empty]),
        json!([user,{"role":"assistant","content":"A"},empty]),
        json!([user,{"role":"user","content":"other"},empty]),
        json!([empty,{"role":"system","content":"A"}]),
        json!([user,{"role":"user","content":[{"type":"tool_result","tool_use_id":"other"}]},empty]),
    ] {
        let mut input = request(0, true);
        input["messages"] = rows;
        bad.push(input);
    }
    for content in [
        Value::Null,
        json!([{"type":"image"}]),
        json!([{"type":"tool_result"}]),
        json!([{"type":"text","text":false}]),
        json!([{"type":"text","text":"valid"},{"type":"text"}]),
    ] {
        let mut input = request(0, true);
        input["messages"]
            .as_array_mut()
            .unwrap()
            .push(json!({"role":"system","content":content}));
        bad.push(input);
    }
    let mut top = request(0, true);
    top["system"] = json!({});
    bad.push(top);
    bad
}

fn reply(mut socket: TcpStream, p: Protocol, step: usize, reject: bool) {
    if reject && step == 4 {
        socket
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        return;
    }
    let call = match step {
        0 => Some((
            PARENT,
            "Agent",
            json!({"prompt":"child","description":"local"}),
        )),
        1 => Some((CHILD, "Read", json!({}))),
        3 => Some((LAST, "Read", json!({}))),
        _ => None,
    };
    match p {
        Anthropic => upstream(socket, step, call.map(|(_, name, args)| (name, args)), "ok"),
        OpenaiCompatible => {
            let choice = if let Some((id, name, args)) = call {
                json!({"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"})
            } else {
                json!({"delta":{"content":"ok"},"finish_reason":"stop"})
            };
            let data = json!({"choices":[choice]});
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {data}\n\ndata: [DONE]\n\n").unwrap();
        }
        V1Response => {
            let output = if let Some((id, name, args)) = call {
                json!([{"type":"function_call","call_id":id,"name":name,"arguments":args.to_string()}])
            } else {
                json!([{"type":"message","content":[{"type":"output_text","text":"ok"}]}])
            };
            response(&mut socket, output);
        }
    }
}

fn verify_post(wire: &mut Value, p: Protocol, mode: (CacheMode, bool), step: usize, session: Uuid) {
    let key = if p == V1Response { "input" } else { "messages" };
    let rows = wire[key].as_array().unwrap();
    let ordered = p == V1Response && matches!(step, 0 | 3 | 4);
    assert_eq!(rows.iter().any(|v| v["role"] == "developer"), ordered);
    if ordered {
        assert_eq!(wire["instructions"], "Follow the developer instructions.");
    }
    let names: Vec<_> = wire["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            if p == OpenaiCompatible {
                &t["function"]["name"]
            } else {
                &t["name"]
            }
        })
        .map(|s| s.as_str().unwrap())
        .collect();
    if matches!(step, 1 | 2) {
        assert!(names == ["Read"]);
    } else {
        assert!(names.contains(&"Agent"));
    }
    let last = if ordered && step == 3 {
        &rows[3]
    } else {
        rows.last().unwrap()
    };
    if ordered && step == 0 {
        assert_eq!(
            last,
            &json!({"role":"user","content":[{"type":"input_text","text":"A"}]})
        );
    } else if step < 2 {
        assert!(last["role"] == "user" && last["content"] == if step == 0 { "A" } else { "child" });
    } else {
        let id = match p {
            Anthropic => &last["content"][0]["tool_use_id"],
            OpenaiCompatible => &last["tool_call_id"],
            V1Response => &last["call_id"],
        };
        assert!(id == [CHILD, PARENT, LAST][step - 2]);
    }
    let pass = mode == (Passthrough, false);
    if matches!(step, 0 | 4) {
        let value = match p {
            Anthropic => &wire["system"],
            V1Response => developer_text(&rows[0]),
            _ => {
                assert_eq!(rows[0]["role"], "system");
                &rows[0]["content"]
            }
        };
        assert_chat_identity(value, if step == 0 { "" } else { "  end\n\n\n" });
    }
    if step == 2 {
        match p {
            Anthropic => assert!(wire["system"] == json!([]) && rows.len() == 1),
            V1Response if !pass => assert!(rows.len() == 1 && wire.get("instructions").is_none()),
            _ => assert!(
                rows.len() == 2
                    && rows[0]["role"] == "system"
                    && rows[0]["content"] == if pass { json!([]) } else { json!("") }
            ),
        }
    }
    if step == 3 {
        if p == V1Response {
            assert_eq!(rows[0]["role"], "developer");
            let top = rows[0]["content"].as_array().unwrap();
            if pass {
                assert_eq!(top.len(), 2);
                assert_eq!(
                    top[0],
                    json!({"type":"input_text","text":"base","cache_control":{"type":"ephemeral"}})
                );
                assert_chat_identity(&top[1]["text"], "");
                assert!(top[1].get("cache_control").is_none());
            } else {
                assert_chat_identity(developer_text(&rows[0]), "base\n");
            }
            assert_eq!(rows[1]["role"], "assistant");
            assert_eq!(developer_text(&rows[2]), "middle");
            assert_eq!(rows[2]["content"][0].get("cache_control").is_some(), pass);
            assert_eq!(rows[3]["type"], "function_call_output");
            assert_eq!(developer_text(&rows[4]), "tail");
        } else if p == Anthropic || pass {
            let blocks = if p == Anthropic {
                &wire["system"]
            } else {
                &rows[0]["content"]
            };
            assert_eq!(blocks.as_array().unwrap().len(), 4);
            assert_chat_identity(&blocks[3]["text"], "");
            assert!(blocks[3].get("cache_control").is_none());
            assert_eq!(blocks[3]["type"], "text");
            for (i, text) in ["base", "middle", "tail"].iter().enumerate() {
                assert!(blocks[i]["text"] == *text);
                assert_eq!(
                    blocks[i].get("cache_control").is_some(),
                    i < 2 && mode.0 != Off
                );
            }
        } else {
            assert_chat_identity(&rows[0]["content"], "base\nmiddle\ntail\n");
        }
    }
    // Independent roots have different sessions. Verify the original values on
    // the actual socket before normalizing them for the padded-history comparison.
    let routed = ordered && (mode.1 || mode.0 != Off);
    assert_eq!(wire.get("metadata").is_some(), routed);
    assert_eq!(wire.get("user").is_some(), routed);
    if routed {
        let user = json!({"session_id":session}).to_string();
        assert!(wire["user"] == user);
        assert!(wire["metadata"] == json!({"session_id":session,"user_id":user}));
    }
    // A main turn now has a stable, nonempty prefix even if the CLI supplied none.
    let keyed = p != Anthropic && mode.1 && matches!(step, 0 | 3 | 4);
    assert_eq!(wire.get("prompt_cache_key").is_some(), keyed);
    assert_eq!(wire.get("prompt_cache_options").is_some(), keyed);
    if keyed {
        assert!(wire["prompt_cache_key"] == json!(session));
        assert!(wire["prompt_cache_options"] == json!({"mode":"explicit","ttl":"30m"}));
        if p == OpenaiCompatible {
            assert!(rows[0]["cache_control"]["prompt_cache_breakpoint"]["mode"] == "explicit");
        }
        // Independent roots have different session IDs. Compare only after proving each binding.
        wire["prompt_cache_key"] = json!("session");
    }
    if routed {
        wire["user"] = json!("user");
        wire["metadata"] = json!({"session_id":"session","user_id":"user"});
    }
}

async fn collect(p: Protocol, mode: (CacheMode, bool), padded: bool) -> Vec<Value> {
    let (_tmp, store, [project, _], _) = setup();
    let key = (project.project_id, Area::Main);
    store
        .change_policy(key.0, key.1, PolicyChange::Subagents(true))
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    let rows = store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                protocol: p,
                models: row.models,
                base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    store
        .change_catalog(
            row.id,
            rows[0].revision,
            CatalogAction::Save {
                model_id: "fixture".into(),
                enabled: true,
                settings: ModelSettings {
                    cache_mode: mode.0,
                    explicit_cache: mode.1,
                    ..Default::default()
                },
            },
        )
        .unwrap();
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let t = fifo::target(&r, &store, key);
    let receipt = r
        .submit_confirmed(&store, fifo::input(&store, t, "A"))
        .await
        .unwrap();
    let owner = receipt.execution.unwrap();
    until(&r, owner, |e| matches!(e, Output::Question { .. })).await;
    let slot = locked(&r.registry).slots[&key].clone();
    let before = fifo::saved(&store, t, |q| {
        q.items[0]["phase"] == "written" && q.submissions[0]["controls"].is_array()
    });
    let s = store.session(key.0, key.1).unwrap();
    assert!(
        before.queue_id == t.queue_id
            && before.head == Some(receipt.item_id)
            && !s.queue_pending().unwrap()
    );
    assert!(
        before.items[0]["executionId"] == json!(owner.execution_id)
            && before.items[0]["submissionId"] == json!(receipt.submission_id)
    );
    let session = locked(&slot).process.as_ref().unwrap().session;
    let frames = locked(&slot).flushed;
    assert_eq!(frames[0], 1);
    let route = match p {
        Anthropic => "messages",
        OpenaiCompatible => "chat/completions",
        V1Response => "responses",
    };
    let reject = mode.1 || mode.0 == Off;
    let mut posts = vec![];
    let server = async {
        loop {
            let (socket, peer) = listener.accept().await.unwrap();
            assert!(peer.ip().is_loopback());
            let (socket, mut wire, routed_session) = tokio::task::spawn_blocking(move || {
                read_post_and_session(socket.into_std().unwrap(), route)
            })
            .await
            .unwrap();
            let step = posts.len();
            assert!(step < 5);
            let routed = p != Anthropic && matches!(step, 0 | 3 | 4) && (mode.1 || mode.0 != Off);
            assert_eq!(routed_session, routed.then_some(session));
            verify_post(&mut wire, p, mode, step, session);
            posts.push(wire);
            reply(socket, p, step, reject);
        }
    };
    let run = async {
        let grant = locked(&slot).request.clone().unwrap();
        for bad in invalid() {
            assert!(!dispatch(&slot, owner, bad).await);
        }
        {
            let area = locked(&slot);
            assert!(Arc::ptr_eq(&grant, area.request.as_ref().unwrap()));
            assert!(area.stream.as_ref().unwrap().trace.requests.is_empty());
        }
        for step in 0..5 {
            let input = request(step, padded);
            if step == 2 {
                let stale = Execution {
                    generation: owner.generation + 1,
                    ..owner
                };
                assert!(!dispatch(&slot, stale, input.clone()).await);
                let mut wrong = input.clone();
                let i = usize::from(padded);
                wrong["messages"][i]["content"][0]["tool_use_id"] = json!("other");
                assert!(!dispatch(&slot, owner, wrong).await);
            }
            assert!(dispatch(&slot, owner, input.clone()).await);
            assert!(!dispatch(&slot, owner, input).await);
            let area = locked(&slot);
            let trace = &area.stream.as_ref().unwrap().trace.requests;
            assert_eq!(trace.len(), step + 1);
            let child = matches!(step, 1 | 2);
            assert_eq!(
                trace[step].origin,
                if child { Origin::Child } else { Origin::Main }
            );
            assert_eq!(
                trace[step].parent_call_id.as_deref(),
                child.then_some(PARENT)
            );
            assert!(trace[step].execution_id == owner.execution_id);
            assert_eq!(
                trace[step].state,
                if step == 4 && reject {
                    RequestState::Failed
                } else {
                    RequestState::Completed
                }
            );
        }
    };
    tokio::select! {biased; _=server=>unreachable!(),_=run=>()}
    assert_eq!(posts.len(), 5);
    {
        let area = locked(&slot);
        assert_eq!(
            area.stream.as_ref().unwrap().relay_issue.as_deref(),
            reject.then_some("ZC_HTTP_400")
        );
        assert!(area.request.is_none() && area.flushed == frames);
        let pending = area.read_queue(&store).unwrap();
        assert!(
            pending.results.is_empty()
                && pending.fingerprint().unwrap() == before.fingerprint().unwrap()
        );
    }
    assert!(r.answer_execution(
        owner,
        "answer-A",
        ControlDecision::Answer {
            answers: HashMap::from([("继续？".into(), "是".into())])
        }
    ));
    let events = until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
    let Output::Terminal { outcome, .. } = events.last().unwrap().event else {
        panic!("missing terminal");
    };
    let q = s.request_queue().unwrap();
    if reject {
        // Agent is not classified read-only. HTTP 400 fails this request but the
        // earlier call still requires review of the original execution.
        assert_eq!(outcome, TurnOutcome::Unknown);
        assert!(q.results.is_empty() && q.head == Some(receipt.item_id));
        assert!(
            q.items[0]["executionId"] == json!(owner.execution_id)
                && q.items[0]["state"] == "unknown"
                && q.paused.as_deref() == Some("unknown")
        );
    } else {
        assert_eq!(outcome, TurnOutcome::Succeeded);
        assert!(
            q.results.len() == 1
                && q.results[0]["executionId"] == json!(owner.execution_id)
                && q.results[0]["status"] == outcome.name()
        );
    }
    assert!(q.pending_reports.is_empty() && !s.queue_pending().unwrap());
    assert_eq!(locked(&slot).flushed[0], 1);
    let log = fs::read_to_string(profile(&store, key).join("received.jsonl")).unwrap();
    assert!(
        log.lines().count() == 1
            && serde_json::from_str::<Value>(&log).unwrap()["executionId"]
                == json!(owner.execution_id)
    );
    r.shutdown();
    tokio::select! {biased; _=listener.accept()=>panic!("unexpected POST"),_=std::future::ready(())=>()}
    posts
}

#[tokio::test]
async fn z66_three_protocol_posts_and_single_owner_with_or_without_slots() {
    let mut mismatches = 0;
    for p in [Anthropic, OpenaiCompatible, V1Response] {
        for mode in [
            (Auto, false),
            (Passthrough, false),
            (Off, false),
            (Passthrough, true),
        ] {
            let control = collect(p, mode, false).await;
            let padded = collect(p, mode, true).await;
            let key = if p == V1Response { "input" } else { "messages" };
            let counts = |posts: &[Value]| {
                posts
                    .iter()
                    .map(|v| v[key].as_array().unwrap().len())
                    .collect::<Vec<_>>()
            };
            let arrays =
                |posts: &[Value]| posts[..2].iter().filter(|v| v["system"].is_array()).count();
            let pass = mode == (Passthrough, false);
            let expected = match p {
                V1Response => [2, 1, 1 + usize::from(pass), 5, 2],
                OpenaiCompatible => [2, 1, 2, 3, 2],
                Anthropic => [1, 1, 1, 2, 1],
            };
            assert_eq!(counts(&control), expected);
            assert_eq!(control[0]["system"].is_string(), p == Anthropic);
            assert_eq!(control[0].get("system").is_some(), p == Anthropic);
            assert_eq!(control[0].get("instructions").is_some(), p == V1Response);
            assert!(control[1].get("system") == (p == Anthropic).then_some(&Value::Null));
            assert!(
                control[1..3]
                    .iter()
                    .all(|v| v.get("instructions").is_none())
            );
            assert_eq!(arrays(&control), 0);
            let diff: Vec<_> = control
                .iter()
                .zip(&padded)
                .enumerate()
                .filter_map(|(i, (a, b))| (a != b).then_some(i))
                .collect();
            eprintln!(
                "Z66 wire {p:?} {mode:?} rejected_per_claim={} invalid_posts=0 posts=5+5 frames=1+1 rows={:?}/{:?} missing_null_arrays={}/{} diff={diff:?}",
                invalid().len() + 2,
                counts(&control),
                counts(&padded),
                arrays(&control),
                arrays(&padded)
            );
            mismatches += diff.len();
        }
    }
    assert_eq!(mismatches, 0);
}
