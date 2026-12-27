//! Drive the real relay with a held CLI. Complete each POST before sending the next.
use super::*;
use crate::runtime::presentation::Origin;
use crate::runtime::tests::{controls::installed::upstream, fifo, toolbar};

fn body(content: Value) -> Value {
    let tools = [
        "Agent",
        "Read",
        "Write",
        "Edit",
        "Bash",
        "NotebookEdit",
        "mcp__llsccaiImage__openapi_generate_image",
        "mcp__llsccaiTask__update_llsccai_task_workflow",
    ]
    .map(|name| json!({"name":name,"input_schema":{"type":"object"}}));
    json!({"stream":true,"max_tokens":2048,"tools":tools,"messages":[{"role":"user","content":content}]})
}
fn result(id: &str) -> Value {
    body(json!([{"type":"tool_result","tool_use_id":id,"content":"ok"}]))
}

async fn dispatch(slot: &Arc<Mutex<Instance>>, owner: Execution, body: Value) -> bool {
    let (mut out, _peer) = tokio::io::duplex(65536);
    tokio::time::timeout(
        Duration::from_secs(6),
        relay::dispatch(&mut out, Arc::downgrade(slot), owner, body),
    )
    .await
    .unwrap()
}

fn siblings(socket: &mut TcpStream, equal: bool) {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    event(
        socket,
        json!({"type":"message_start","message":{"id":"parent","usage":{"input_tokens":10}}}),
    );
    for (index, prompt) in ["child-a", if equal { "child-a" } else { "child-b" }]
        .iter()
        .enumerate()
    {
        event(
            socket,
            json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","id":format!("agent-{index}"),"name":"Agent","input":{}}}),
        );
        event(
            socket,
            json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":json!({"prompt":prompt,"description":"local"}).to_string()}}),
        );
        event(socket, json!({"type":"content_block_stop","index":index}));
    }
    event(
        socket,
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":4}}),
    );
    event(socket, json!({"type":"message_stop"}));
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Route {
    Unique,
    Collision,
    EqualPrompts,
    EqualChildren,
}
async fn run(case: Route) {
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    store
        .change_policy(key.0, key.1, PolicyChange::Subagents(true))
        .unwrap();
    let listener = toolbar::local(&store);
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&r, &store, key);
    let owner = r
        .submit_confirmed(&store, fifo::input(&store, target, "hold"))
        .await
        .unwrap()
        .execution
        .unwrap();
    let slot = locked(&r.registry).slots[&key].clone();
    fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
    let before = locked(&slot).read_queue(&store).unwrap();
    let frames = locked(&slot).flushed;
    // Unexpected requests, including the original bug, get a finite response instead of hanging the test.
    let (stop, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut count = 0;
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            let (mut socket, request) = match listener.accept() {
                Ok((socket, peer)) => {
                    assert!(peer.ip().is_loopback());
                    read_post(socket, "messages")
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2));
                    continue;
                }
                Err(e) => panic!("loopback: {e}"),
            };
            let names: Vec<_> = request["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["name"].as_str().unwrap())
                .collect();
            if count == 0 {
                assert!(names.contains(&"Agent"));
                if matches!(case, Route::EqualPrompts | Route::EqualChildren) {
                    siblings(&mut socket, case == Route::EqualPrompts);
                } else {
                    upstream(
                        socket,
                        0,
                        Some(("Agent", json!({"prompt":"child-a","description":"local"}))),
                        "",
                    );
                }
            } else if count == 1 || (count == 2 && case == Route::EqualChildren) {
                assert_eq!(names, ["Read"]);
                upstream(
                    socket,
                    usize::from(case != Route::Collision),
                    Some(("Read", json!({"file_path":"fixture.txt"}))),
                    "",
                );
            } else {
                if case == Route::Unique && count == 2 {
                    assert_eq!(names, ["Read"]);
                }
                upstream(socket, count, None, "ok");
            }
            count += 1;
        }
        count
    });
    assert!(dispatch(&slot, owner, body(json!("hold"))).await);
    let mut expected = 1;
    if case != Route::EqualPrompts {
        assert!(dispatch(&slot, owner, body(json!("child-a"))).await);
        expected += 1;
        if case == Route::EqualChildren {
            assert!(dispatch(&slot, owner, body(json!("child-b"))).await);
            expected += 1;
        }
    }
    let candidate = match case {
        Route::EqualPrompts => body(json!("child-a")),
        Route::Collision => result("toolu_site_0"),
        _ => result("toolu_site_1"),
    };
    let original = locked(&slot).request.clone().unwrap();
    let mut stale = owner;
    stale.generation += 1;
    assert!(!dispatch(&slot, stale, candidate.clone()).await);
    if case == Route::Unique {
        let mut malformed = candidate.clone();
        malformed["messages"][0]["content"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"tool_result","tool_use_id":false}));
        assert!(!dispatch(&slot, owner, malformed).await);
    }
    let accepted = dispatch(&slot, owner, candidate.clone()).await;
    if case == Route::Unique {
        assert!(!dispatch(&slot, owner, candidate).await);
        assert!(dispatch(&slot, owner, result("toolu_site_0")).await);
        expected += 2;
    }
    stop.send(()).unwrap();
    let http = server.join().unwrap();
    let area = locked(&slot);
    let origins = area
        .stream
        .as_ref()
        .unwrap()
        .trace
        .requests
        .iter()
        .map(|r| r.origin)
        .collect::<Vec<_>>();
    println!(
        "route={case:?} accepted={accepted} http={http} frames={frames:?} origins={origins:?}"
    );
    assert_eq!(accepted, case == Route::Unique);
    assert_eq!(http, expected);
    assert_eq!(origins.len(), expected);
    if case == Route::Unique {
        assert_eq!(
            origins,
            [Origin::Main, Origin::Child, Origin::Child, Origin::Main]
        );
    } else {
        assert!(Arc::ptr_eq(&original, area.request.as_ref().unwrap()));
        assert!(origins[1..].iter().all(|origin| *origin == Origin::Child));
    }
    assert_eq!(area.read_queue(&store).unwrap().version, before.version);
    assert_eq!(frames, area.flushed);
    drop(area);
    r.shutdown();
}
#[tokio::test]
async fn z14_child_tail_same_id() {
    collision_at_tail(false).await;
}
#[tokio::test]
async fn z16_ambiguous_paid_callback_and_close_at_child_tail() {
    collision_at_tail(true).await;
}
async fn collision_at_tail(cross: bool) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    store
        .change_policy(key.0, key.1, PolicyChange::Subagents(true))
        .unwrap();
    let listener = toolbar::local(&store);
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&r, &store, key);
    // The cross case sends a permission reply on stdin. The plain `hold`
    // fixture exits on control_response, racing the child tail with EOF.
    let prompt = if cross { "scope:image-mcp" } else { "hold" };
    let owner = r
        .submit_confirmed(&store, fifo::input(&store, target, prompt))
        .await
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
    let slot = locked(&r.registry).slots[&key].clone();
    let (stop, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut n = 0;
        while matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            match listener.accept() {
                Ok((socket, peer)) => {
                    assert!(peer.ip().is_loopback());
                    let (socket, _) = read_post(socket, "messages");
                    match n {
                        0 => upstream(
                            socket,
                            0,
                            Some(("Agent", json!({"prompt":"child-a","description":"local"}))),
                            "",
                        ),
                        1 => upstream(
                            socket,
                            0,
                            Some(("Read", json!({"file_path":"fixture.txt"}))),
                            "",
                        ),
                        _ => upstream(socket, n, None, "ok"),
                    }
                    n += 1;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(2))
                }
                Err(e) => panic!("loopback {e}"),
            }
        }
        n
    });
    assert!(dispatch(&slot, owner, body(json!(prompt))).await);
    let (mut out, peer) = tokio::io::duplex(1);
    let child = async {
        let accepted = relay::dispatch(
            &mut out,
            Arc::downgrade(&slot),
            owner,
            body(json!("child-a")),
        )
        .await;
        drop(out);
        accepted
    };
    let early = async {
        let mut reader = tokio::io::BufReader::new(peer);
        let mut line = String::new();
        while !line.contains("content_block_stop") {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        }
        let forwarded = dispatch(&slot, owner, result("toolu_site_0")).await;
        if cross {
            // Keep the real child pipe blocked; simulate two verified image
            // answers in the same stream without making extra HTTP requests.
            use crate::providers::{
                Call,
                images::{GENERATE, PREFIX},
            };
            let full = format!("{PREFIX}{GENERATE}");
            let args = json!({"prompt":"fixture","size":"512x512"});
            {
                let mut area = locked(&slot);
                let stream = area.stream.as_mut().unwrap();
                stream.full_access = true;
                for id in ["paid-old", "paid-new"] {
                    crate::runtime::tests::image_mcp::bind(
                        stream,
                        &store,
                        vec![Call {
                            id: id.into(),
                            name: full.clone(),
                            arguments: args.clone(),
                        }],
                        true,
                    );
                }
                assert!(stream.image_grants.contains_key("paid-new"));
                assert!(!stream.consume_image_call(&full, &args, None));
            }
            let plan = r
                .begin_close(&store, key.0, crate::storage::CloseKind::Close)
                .unwrap();
            let before = locked(&slot).flushed[2];
            locked(&slot).apply(&json!({"type":"control_request","request_id":"permission-cross","request":{"subtype":"can_use_tool","tool_use_id":"paid-new","tool_name":full,"input":args}})).unwrap();
            let deadline = Instant::now() + Duration::from_secs(4);
            while locked(&slot).stream.as_ref().unwrap().has_reply_in_flight() {
                assert!(Instant::now() < deadline);
                tokio::task::yield_now().await;
            }
            r.cancel_close(&store, key.0, plan.intent.token).unwrap();
            let area = locked(&slot);
            let stream = area.stream.as_ref().unwrap();
            assert_eq!(area.flushed[2], before + 1);
            assert!(
                stream.image_spent.is_empty()
                    && stream.wait_kind().is_none()
                    && !stream.image_grants.contains_key("paid-new")
            );
        }
        let mut tail = String::new();
        reader.read_to_string(&mut tail).await.unwrap();
        assert!(tail.contains("message_stop"));
        forwarded
    };
    let (accepted, forwarded) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(child, early)
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    let http = server.join().unwrap();
    let origins = locked(&slot)
        .stream
        .as_ref()
        .unwrap()
        .trace
        .requests
        .iter()
        .map(|r| r.origin)
        .collect::<Vec<_>>();
    println!(
        "z14 child accepted={accepted} early_forwarded={forwarded} http={http} origins={origins:?}"
    );
    if cross {
        let area = locked(&slot);
        assert!(area.matches(owner) && area.process.is_some() && area.state.failure.is_none());
    }
    r.shutdown();
    assert!(accepted && !forwarded && http == 2);
}

#[tokio::test]
async fn z11_parent_child_collision() {
    run(Route::Collision).await;
}
#[tokio::test]
async fn z11_unique_child_then_parent() {
    run(Route::Unique).await;
}
#[tokio::test]
async fn z11_sibling_ambiguity() {
    run(Route::EqualPrompts).await;
    run(Route::EqualChildren).await;
}

/// The child's provider has completed, but the last SDK bytes are still blocked.
/// A newer main answer must not inherit that child's continuation.
#[tokio::test]
async fn z11_late_child_cannot_rejoin_a_new_main_answer() {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt};
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    store
        .change_policy(key.0, key.1, PolicyChange::Subagents(true))
        .unwrap();
    let listener = toolbar::local(&store);
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&r, &store, key);
    let owner = r
        .submit_confirmed(&store, fifo::input(&store, target, "hold"))
        .await
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
    let slot = locked(&r.registry).slots[&key].clone();
    let server = thread::spawn(move || {
        for n in 0..3 {
            let (socket, _) = read_request(&listener);
            let tool = if n == 0 {
                ("Agent", json!({"prompt":"child-a","description":"local"}))
            } else {
                ("Read", json!({"file_path":"fixture.txt"}))
            };
            upstream(socket, n, Some(tool), "");
        }
        listener
    });
    assert!(dispatch(&slot, owner, body(json!("hold"))).await);
    let (mut out, peer) = tokio::io::duplex(1);
    let child = async {
        let accepted = relay::dispatch(
            &mut out,
            Arc::downgrade(&slot),
            owner,
            body(json!("child-a")),
        )
        .await;
        drop(out);
        accepted
    };
    let advance = async {
        let mut reader = tokio::io::BufReader::new(peer);
        let mut line = String::new();
        while !line.contains("content_block_stop") {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        }
        assert!(dispatch(&slot, owner, result("toolu_site_0")).await);
        let mut tail = String::new();
        reader.read_to_string(&mut tail).await.unwrap();
        assert!(tail.contains("message_stop"));
    };
    let (accepted, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(child, advance)
    })
    .await
    .unwrap();
    assert!(accepted);
    let listener = server.join().unwrap();
    // No fourth connection may even be attempted; an erroneous forward fails locally.
    drop(listener);
    let late = dispatch(&slot, owner, result("toolu_site_1")).await;
    let area = locked(&slot);
    let stream = area.stream.as_ref().unwrap();
    println!(
        "late child forwarded={late}, requests={} frames={:?}",
        stream.trace.requests.len(),
        area.flushed
    );
    assert!(!late);
    assert_eq!(stream.trace.requests.len(), 3);
    assert_eq!(area.continuation.as_deref().unwrap(), ["toolu_site_2"]);
    drop(area);
    r.shutdown();
}

/// The upstream model is selected by the native claim, not by the CLI's default label.
#[tokio::test]
async fn desktop_identity_reaches_the_bound_model_without_changing_the_user_turn() {
    let (_tmp, store, [project, _], _) = setup();
    let key = (project.project_id, Area::Parallel);
    let listener = setup_route(&store);
    listener.set_nonblocking(true).unwrap();
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&r, &store, key);
    let owner = r
        .submit_confirmed(&store, fifo::input(&store, target, "hold"))
        .await
        .unwrap()
        .execution
        .unwrap();
    let slot = locked(&r.registry).slots[&key].clone();
    fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
    let mut input = body(json!("hold"));
    input["model"] = json!("claude-opus-4-7[1m]");
    input["system"] = json!([{"type":"text","text":"CLI default: claude-opus-4-7[1m]","cache_control":{"type":"ephemeral"}}]);
    let receive = async {
        let (socket, peer) = listener.accept().await.unwrap();
        assert!(peer.ip().is_loopback());
        let (mut socket, wire) =
            tokio::task::spawn_blocking(move || read_post(socket.into_std().unwrap(), "responses"))
                .await
                .unwrap();
        response(
            &mut socket,
            json!([{"type":"message","content":[{"type":"output_text","text":"ok"}]}]),
        );
        wire
    };
    let (accepted, wire) = tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(dispatch(&slot, owner, input), receive)
    })
    .await
    .unwrap();
    r.shutdown();
    assert!(accepted && wire["model"] == "fixture");
    assert_eq!(wire["instructions"], "Follow the developer instructions.");
    assert_eq!(wire["input"].as_array().unwrap().len(), 2);
    assert_eq!(
        wire["input"][1],
        json!({"role":"user","content":[{"type":"input_text","text":"hold"}]})
    );
    let text = developer_text(&wire["input"][0]).as_str().unwrap();
    assert!(text.starts_with("CLI default: claude-opus-4-7[1m]"));
    assert_eq!(text.matches("[ZoneCode identity]").count(), 1);
    assert!(text.contains(concat!("ZoneCode ", env!("CARGO_PKG_VERSION"))));
    assert!(text.contains("Configured model ID: \"fixture\""));
}

/// On every request the real relay must admit by the normalized last turn,
/// then send only the current Responses layout and the owner's allowed tools.
#[tokio::test]
async fn z49_responses_ownership_and_no_layout_retry() {
    use crate::runtime::presentation::State as RequestState;
    let reminders = |mut input: Value| {
        let last = input["messages"][0].take();
        input["system"] = json!("base");
        input["messages"] = json!([
            {"role":"assistant","content":"prior"}, {"role":"system","content":"middle"},
            last, {"role":"system","content":[]}, {"role":"system","content":"tail"}
        ]);
        input
    };
    for collision in [false, true] {
        let (_tmp, store, [project, _], _) = setup();
        let key = (project.project_id, Area::Main);
        store
            .change_policy(key.0, key.1, PolicyChange::Subagents(true))
            .unwrap();
        let listener = setup_route(&store);
        listener.set_nonblocking(true).unwrap();
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let r = controlled(fixture, 5);
        r.open(&store, &store.recover_open().unwrap(), key.0);
        let target = fifo::target(&r, &store, key);
        let receipt = r
            .submit_confirmed(&store, fifo::input(&store, target, "hold"))
            .await
            .unwrap();
        let owner = receipt.execution.unwrap();
        let slot = locked(&r.registry).slots[&key].clone();
        let before = fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
        assert!(before.queue_id == target.queue_id && before.head == Some(receipt.item_id));
        assert!(before.items[0]["executionId"] == json!(owner.execution_id));
        assert!(before.items[0]["submissionId"] == json!(receipt.submission_id));
        assert!(
            !store
                .session(key.0, key.1)
                .unwrap()
                .queue_pending()
                .unwrap()
        );
        let frames = locked(&slot).flushed;
        assert_eq!(frames[0], 1);
        let child_id = if collision { "parent" } else { "child" };
        let mut posts = 0;
        let server = async {
            let mut first = None;
            loop {
                let (socket, peer) = listener.accept().await.unwrap();
                assert!(peer.ip().is_loopback());
                posts += 1;
                let (mut socket, wire) = tokio::task::spawn_blocking(move || {
                    read_post(socket.into_std().unwrap(), "responses")
                })
                .await
                .unwrap();
                let input = wire["input"].as_array().unwrap();
                let turn = if matches!(posts, 2 | 3) {
                    assert_eq!(wire["instructions"], "base\nmiddle\ntail");
                    assert_eq!(input.len(), 2);
                    assert_eq!(input[0], json!({"role":"assistant","content":"prior"}));
                    &input[1]
                } else {
                    assert_eq!(wire["instructions"], "Follow the developer instructions.");
                    assert_chat_identity(developer_text(&input[0]), "base\n\n");
                    assert_eq!(
                        input[1],
                        json!({"role":"assistant","content":[{"type":"output_text","text":"prior"}]})
                    );
                    assert_eq!(developer_text(&input[2]), "middle");
                    assert_eq!(developer_text(&input[4]), "tail");
                    if posts == 1 {
                        assert_eq!(input.len(), 5);
                        first = Some(wire.clone());
                        &input[3]
                    } else {
                        // The tool round appends to the entire original input, including
                        // the first request's trailing developer notice.
                        let previous = first.as_ref().unwrap();
                        assert_eq!(input.len(), 8);
                        assert_eq!(&input[..5], previous["input"].as_array().unwrap());
                        assert_eq!(wire["tools"], previous["tools"]);
                        assert_eq!(input[5]["type"], "function_call");
                        assert_eq!(input[5]["call_id"], "parent");
                        assert_eq!(developer_text(&input[7]), "catalog update");
                        assert!(!wire.to_string().contains("not-granted"));
                        &input[6]
                    }
                };
                let tools = wire["tools"].as_array().unwrap();
                if matches!(posts, 2 | 3) {
                    assert!(tools.len() == 1 && tools[0]["name"] == "Read");
                } else {
                    assert!(tools.iter().any(|tool| tool["name"] == "Agent"));
                    assert!(
                        tools
                            .iter()
                            .all(|tool| !tool["name"].as_str().unwrap().starts_with("mcp__"))
                    );
                }
                match posts {
                    1 => {
                        assert!(
                            turn["role"] == "user"
                                && turn["content"] == json!([{"type":"input_text","text":"hold"}])
                        );
                        response(
                            &mut socket,
                            json!([{"type":"function_call","name":"Agent","call_id":"parent","arguments":json!({"prompt":"child-a","description":"local"}).to_string()}]),
                        );
                    }
                    2 => {
                        assert!(turn["role"] == "user" && turn["content"] == "child-a");
                        response(
                            &mut socket,
                            json!([{"type":"function_call","name":"Read","call_id":child_id,"arguments":"{}"}]),
                        );
                    }
                    3 if !collision => {
                        assert!(
                            turn["type"] == "function_call_output" && turn["call_id"] == child_id
                        );
                        response(
                            &mut socket,
                            json!([{"type":"message","content":[{"type":"output_text","text":"ok"}]}]),
                        );
                    }
                    4 if !collision => {
                        assert!(
                            turn["type"] == "function_call_output" && turn["call_id"] == "parent"
                        );
                        socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                    }
                    _ => panic!("unexpected Responses request"),
                }
            }
        };
        let run = async {
            let main = reminders(body(json!("hold")));
            let mut invalid = main.clone();
            invalid["messages"][4]["content"] = json!([{"type":"image"}]);
            assert!(!dispatch(&slot, owner, invalid).await);
            assert!(!dispatch(&slot, owner, reminders(body(json!("wrong")))).await);
            assert!(
                locked(&slot)
                    .stream
                    .as_ref()
                    .unwrap()
                    .trace
                    .requests
                    .is_empty()
            );
            assert!(dispatch(&slot, owner, main.clone()).await);
            assert!(dispatch(&slot, owner, reminders(body(json!("child-a")))).await);
            let child = reminders(result(child_id));
            let stale = Execution {
                generation: owner.generation + 1,
                ..owner
            };
            assert!(!dispatch(&slot, stale, child.clone()).await);
            assert!(!dispatch(&slot, owner, reminders(result("foreign"))).await);
            let grant = locked(&slot).request.clone().unwrap();
            assert_eq!(dispatch(&slot, owner, child.clone()).await, !collision);
            if collision {
                assert!(Arc::ptr_eq(&grant, locked(&slot).request.as_ref().unwrap()));
            } else {
                assert!(!dispatch(&slot, owner, child).await);
                let mut last = main;
                last["messages"].as_array_mut().unwrap().extend([
                    json!({"role":"assistant","content":[{"type":"tool_use","name":"Agent","id":"parent","input":{"prompt":"child-a","description":"local"}}]}),
                    result("parent")["messages"][0].take(),
                    json!({"role":"system","content":[{"type":"text","text":"catalog update"},{"type":"tool_addition","tool":{"name":"not-granted"}}]}),
                ]);
                assert!(dispatch(&slot, owner, last.clone()).await);
                assert_eq!(
                    locked(&slot)
                        .stream
                        .as_ref()
                        .unwrap()
                        .relay_issue
                        .as_deref(),
                    Some("ZC_HTTP_400")
                );
                assert!(!dispatch(&slot, owner, last).await);
            }
        };
        tokio::select! { biased;
            _ = server => unreachable!(),
            _ = run => (),
        }
        let area = locked(&slot);
        let stream = area.stream.as_ref().unwrap();
        let trace = &stream.trace.requests;
        let expected = if collision { 2 } else { 4 };
        assert_eq!(posts, expected);
        assert_eq!(trace.len(), posts);
        for (i, entry) in trace.iter().enumerate() {
            let child = matches!(i, 1 | 2);
            assert!(entry.execution_id == owner.execution_id);
            assert_eq!(
                entry.origin,
                if child { Origin::Child } else { Origin::Main }
            );
            assert_eq!(entry.parent_call_id.as_deref(), child.then_some("parent"));
            assert_eq!(
                entry.state,
                if i == 3 {
                    RequestState::Failed
                } else {
                    RequestState::Completed
                }
            );
        }
        assert!(collision || area.request.is_none());
        assert_eq!(area.flushed, frames);
        let after = area.read_queue(&store).unwrap();
        assert!(
            after.version == before.version
                && after.fingerprint().unwrap() == before.fingerprint().unwrap()
        );
        assert!(after.results.is_empty());
        eprintln!("collision={collision} posts={posts} frames={frames:?} queue_delta=0");
        drop(area);
        r.shutdown();
    }
}

mod slots;
