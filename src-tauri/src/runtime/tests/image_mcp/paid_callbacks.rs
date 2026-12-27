//! SDK traffic enters through Instance::apply and responses cross the actual fixture pipe.
use super::*;
use crate::storage::activity::Kind;

fn rpc(params: &Value) -> Value {
    let id = Uuid::new_v4();
    json!({"type":"control_request","request_id":id,"request":{"subtype":"mcp_message","server_name":"llsccaiImage","message":{"method":"tools/call","id":id,"params":params}}})
}

fn callback(slot: &Mutex<Instance>, profile: &Path, frame: &Value) -> bool {
    locked(slot).apply(frame).unwrap();
    let id = &frame["request"]["message"]["id"];
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        let log = fs::read_to_string(profile.join("sdk-results.jsonl")).unwrap_or_default();
        if let Some(row) = log
            .lines()
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .find(|r| r["id"] == *id)
        {
            return !row["denied"].as_bool().unwrap();
        }
        assert!(Instant::now() < deadline, "missing MCP response");
        thread::sleep(Duration::from_millis(5));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FirstCall {
    Closing,
    UncertainGate,
    Withdrawn,
    Denied,
    Spent,
}

// Both calls belong to a single complete provider response. Use distinct IDs,
// but the same arguments, so the request ID alone cannot identify either one.
fn pair_response(mut socket: std::net::TcpStream, name: &str, input: &Value) {
    use crate::runtime::tests::streaming::event;
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    event(
        &mut socket,
        json!({"type":"message_start","message":{"id":"msg_site_0","usage":{"input_tokens":11}}}),
    );
    for index in 0..2 {
        event(
            &mut socket,
            json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","id":format!("toolu_site_{index}"),"name":name,"input":{}}}),
        );
        event(
            &mut socket,
            json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        );
        event(
            &mut socket,
            json!({"type":"content_block_stop","index":index}),
        );
    }
    event(
        &mut socket,
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":6}}),
    );
    event(&mut socket, json!({"type":"message_stop"}));
}

#[derive(Debug, Clone, Copy)]
enum Trial {
    Pair(FirstCall),
    Clean,
    Closing,
    CancelSync,
    Repeat,
    Foreign,
    Malformed,
    Retired,
    Lost,
    Withdrawn,
    WrongPermission,
    OldPermission,
}

async fn exercise(edit: bool, restricted: bool, trial: Trial) {
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let model = toolbar::local(&store);
    let pictures = TcpListener::bind("127.0.0.1:0").unwrap();
    pictures.set_nonblocking(true).unwrap();
    fs::write(p.path.join("source.png"), attachments::pixel(42)).unwrap();
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(if restricted {
                AcceptEdits
            } else {
                BypassPermissions
            }),
        )
        .unwrap();
    store
        .edit_images(
            Edit {
                expected_revision: Uuid::nil(),
                catalog_revision: None,
                key_action: KeyAction::Keep,
                config: Config {
                    enabled: true,
                    source: Source::Custom,
                    base_url: format!("http://{}/v1", pictures.local_addr().unwrap()),
                    model_id: "local-image".into(),
                    auth_mode: Auth::None,
                    ..Default::default()
                },
            },
            Some(None),
        )
        .unwrap();
    let r = controlled(fixture, 5);
    let startup = store.recover_open().unwrap();
    r.open(&store, &startup, key.0);
    let t = fifo::target(&r, &store, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let home = profile(&store, key);
    let bound = relay::Relay::start(&mut Command::new("node"), &slot, t.generation).unwrap();
    locked(&slot).relay = Some(bound);
    let prompt = "scope:image-mcp";
    let owner = r
        .submit_confirmed(&store, input(&store, t, prompt))
        .await
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, t, |q| q.items[0]["phase"] == "written");
    let scope = images::Scope::current(&store, key.0, key.1).unwrap();
    let completed = images::subscribe(&store);
    let name = if edit { EDIT } else { GENERATE };
    let full = format!("{PREFIX}{name}");
    let args = if edit {
        json!({"prompt":"new shape","size":"512x512","output_format":"png","image":"source.png"})
    } else {
        json!({"prompt":"local shape","size":"512x512","output_format":"png"})
    };
    let body = json!({"stream":true,"max_tokens":2048,"messages":[{"role":"user","content":prompt}],"tools":[{"name":full,"input_schema":{"type":"object"}}]});
    let expected = (full.clone(), args.clone());
    let server = thread::spawn(move || {
        let (socket, request) = read_request(&model);
        assert_eq!(request["tools"][0]["name"], expected.0);
        if matches!(trial, Trial::Pair(_)) {
            pair_response(socket, &expected.0, &expected.1);
        } else {
            upstream(socket, 0, Some((&expected.0, expected.1)), "");
        }
        model
    });
    let (mut out, _peer) = tokio::io::duplex(65536);
    assert!(
        tokio::time::timeout(
            Duration::from_secs(8),
            relay::dispatch(&mut out, Arc::downgrade(&slot), owner, body)
        )
        .await
        .unwrap()
    );
    let model = server.join().unwrap();
    model.set_nonblocking(true).unwrap();
    let id = "toolu_site_0";
    let params = json!({"name":name,"arguments":args,"_meta":{"claudecode/toolUseId":id}});
    let request = locked(&slot)
        .stream
        .as_ref()
        .unwrap()
        .trace
        .latest_main()
        .unwrap();
    if let Trial::Pair(first) = trial {
        let second = "toolu_site_1";
        let blocks =
            [id, second].map(|call| json!({"type":"tool_use","id":call,"name":full,"input":args}));
        locked(&slot)
            .apply(&json!({"type":"assistant","message":{"id":"msg_site_0","content":blocks}}))
            .unwrap();
        let permit = |key: &str, call: &str| json!({"type":"control_request","request_id":key,"request":{"subtype":"can_use_tool","tool_use_id":call,"tool_name":full,"input":args}});
        let ask = permit("first", id);
        let before = locked(&slot).flushed;
        match first {
            FirstCall::Closing | FirstCall::UncertainGate => {
                use crate::storage::{
                    CloseKind, Error,
                    tests::{Fault, inject},
                };
                let begin = || r.begin_close(&store, key.0, CloseKind::Close);
                let plan = if first == FirstCall::UncertainGate {
                    inject("projects", Fault::DirectoryTwice, || {
                        assert_eq!(begin().unwrap_err(), Error::DurabilityUncertain);
                    });
                    r.pending_close(key.0, CloseKind::Close).unwrap()
                } else {
                    begin().unwrap()
                };
                locked(&slot).apply(&ask).unwrap();
                locked(&slot).apply(&ask).unwrap();
                let deadline = Instant::now() + Duration::from_secs(4);
                while locked(&slot).stream.as_ref().unwrap().has_reply_in_flight() {
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(5));
                }
                assert_eq!(locked(&slot).flushed[2], before[2] + 1);
                r.cancel_close(&store, key.0, plan.intent.token).unwrap();
            }
            FirstCall::Withdrawn | FirstCall::Denied => {
                if first == FirstCall::Withdrawn {
                    // Keep the writer behind the same slot lock: withdrawal
                    // wins even when full access queued an automatic allow.
                    let mut area = locked(&slot);
                    area.apply(&ask).unwrap();
                    area.apply(&json!({"type":"control_cancel_request","request_id":"first"}))
                        .unwrap();
                    assert_eq!(area.flushed[2], before[2]);
                } else {
                    assert!(restricted);
                    locked(&slot).apply(&ask).unwrap();
                    assert!(
                        r.answer_confirmed(owner, "first", ControlDecision::Deny)
                            .await
                            .is_some()
                    );
                }
                assert!(
                    r.answer_confirmed(owner, "first", ControlDecision::Allow)
                        .await
                        .is_none()
                );
            }
            FirstCall::Spent => {
                if restricted {
                    locked(&slot).apply(&ask).unwrap();
                    assert!(
                        r.answer_confirmed(owner, "first", ControlDecision::Allow)
                            .await
                            .is_some()
                    );
                }
                assert!(callback(&slot, &home, &rpc(&params)));
                picture(&pictures, edit);
                completed.recv_timeout(Duration::from_secs(6)).unwrap();
            }
        }
        if restricted {
            locked(&slot).apply(&permit("second", second)).unwrap();
            // A foreign cancellation must not retire the live second prompt.
            locked(&slot).apply(&json!({"type":"control_cancel_request","request_id":"second","parent_tool_use_id":"child"})).unwrap();
            assert!(
                r.answer_confirmed(owner, "second", ControlDecision::Allow)
                    .await
                    .is_some()
            );
        }
        let spent = usize::from(first == FirstCall::Spent);
        let version = locked(&slot).read_queue(&store).unwrap().version;
        assert!(!callback(&slot, &home, &rpc(&params)));
        // Third-party names on the same pipe get an ordinary error, never an image grant or a CLI fault.
        let mut external = rpc(&params);
        external["request"]["server_name"] = json!(crate::mcp::SERVER);
        assert!(!callback(&slot, &home, &external));
        let mut listing = rpc(&json!({}));
        listing["request"]["server_name"] = json!(crate::mcp::SERVER);
        listing["request"]["message"]["method"] = json!("tools/list");
        assert!(callback(&slot, &home, &listing));
        let bare = json!({"name":name,"arguments":args});
        let mut late = rpc(&bare);
        late["modelRequestId"] = json!(request);
        let accepted = callback(&slot, &home, &late);
        let after_late = images::list(&store, scope).unwrap().len();
        let mut inner = rpc(&bare);
        inner["request"]["modelRequestId"] = json!(request);
        inner["executionId"] = json!(owner.execution_id);
        assert!(!callback(&slot, &home, &inner));
        let b = json!({"name":name,"arguments":args,"_meta":{"claudecode/toolUseId":second}});
        let exact = callback(&slot, &home, &rpc(&b));
        assert!(!callback(&slot, &home, &rpc(&b)));
        let tasks = images::list(&store, scope).unwrap().len();
        if tasks > spent {
            picture(&pictures, edit);
            completed.recv_timeout(Duration::from_secs(6)).unwrap();
        }
        let area = locked(&slot);
        let stream = area.stream.as_ref().unwrap();
        let grants = stream.image_spent.len();
        let frames = area.flushed;
        assert!(stream.wait_kind().is_none());
        assert_eq!(area.read_queue(&store).unwrap().version, version);
        assert_eq!(before[..2], frames[..2]);
        assert_eq!(stream.image_spent.contains(id), first == FirstCall::Spent);
        drop(area);
        for listener in [&model, &pictures] {
            assert_eq!(
                listener.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
        r.shutdown();
        println!(
            "z17 {first:?} edit={edit} restricted={restricted} late={accepted} late_images={} exact_b={exact} spent={grants} images={tasks} model=1 frames={frames:?}",
            after_late - spent
        );
        assert_eq!(
            (accepted, after_late, exact, grants, tasks),
            (false, spent, true, spent + 1, spent + 1)
        );
        return;
    }
    locked(&slot).apply(&json!({"type":"assistant","message":{"id":"msg_site_0","content":[{"type":"tool_use","id":id,"name":full,"input":args}]}})).unwrap();
    if restricted || matches!(trial, Trial::Closing | Trial::CancelSync) {
        let mut ask = json!({"type":"control_request","request_id":"approval","request":{"subtype":"can_use_tool","tool_use_id":id,"tool_name":full,"input":args}});
        if matches!(trial, Trial::WrongPermission) {
            ask["request"]["parent_tool_use_id"] = json!("child");
        }
        if matches!(trial, Trial::Closing | Trial::CancelSync) {
            let plan = r
                .begin_close(&store, key.0, crate::storage::CloseKind::Close)
                .unwrap();
            let before = locked(&slot).flushed;
            locked(&slot).apply(&ask).unwrap();
            locked(&slot).apply(&ask).unwrap();
            let deadline = Instant::now() + Duration::from_secs(4);
            while locked(&slot).stream.as_ref().unwrap().has_reply_in_flight() {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
            let after = locked(&slot).flushed;
            assert_eq!(after[2], before[2] + 1);
            if matches!(trial, Trial::CancelSync) {
                use crate::storage::tests::{Fault, inject};
                inject("projects", Fault::DirectoryTwice, || {
                    assert!(r.cancel_close(&store, key.0, plan.intent.token).is_err())
                });
                assert!(locked(&slot).flow_closing);
                assert!(!callback(&slot, &home, &rpc(&params)));
            }
            r.cancel_close(&store, key.0, plan.intent.token).unwrap();
            let peer = locked(&r.registry).slots[&(key.0, Area::Parallel)].clone();
            assert!(!locked(&peer).flow_closing);
            assert!(!locked(&slot).flow_closing);
            // The separate, deliberately denied MCP call writes its own reply.
            let mcp = usize::from(matches!(trial, Trial::CancelSync));
            assert_eq!(locked(&slot).flushed[2], after[2] + mcp);
            assert!(!callback(&slot, &home, &rpc(&params)));
            let a = locked(&slot);
            let s = a.stream.as_ref().unwrap();
            assert!(
                s.wait_kind().is_none()
                    && s.image_spent.is_empty()
                    && !s.image_grants.contains_key(id)
            );
            assert!(images::list(&store, scope).unwrap().is_empty());
            println!("z14 close edit={edit} restricted={restricted} replies=1 spent=0 image=0");
            drop(a);
            r.shutdown();
            return;
        }
        locked(&slot).apply(&ask).unwrap();
        assert!(!callback(&slot, &home, &rpc(&params)), "not yet approved");
        if matches!(trial, Trial::Withdrawn) {
            locked(&slot)
                .apply(&json!({"type":"control_cancel_request","request_id":"approval"}))
                .unwrap();
        }
        if matches!(trial, Trial::OldPermission) {
            locked(&slot).stream.as_mut().unwrap().observe_request(
                owner,
                Uuid::new_v4(),
                None,
                false,
                crate::providers::RequestSignal::Sending,
            );
        }
        let receipt = r
            .answer_confirmed(owner, "approval", ControlDecision::Allow)
            .await;
        assert_eq!(
            receipt.is_some(),
            !matches!(
                trial,
                Trial::WrongPermission | Trial::Withdrawn | Trial::OldPermission
            )
        );
    }
    if matches!(trial, Trial::Repeat) {
        // No extra provider request to establish the second, synthetic grant.
        assert!(callback(&slot, &home, &rpc(&params)));
        picture(&pictures, edit);
        completed.recv_timeout(Duration::from_secs(6)).unwrap();
        let second = "second-call";
        {
            let mut area = locked(&slot);
            let stream = area.stream.as_mut().unwrap();
            let next = Uuid::new_v4();
            use crate::providers::{Answer, Call, RequestSignal};
            let answer = Answer {
                calls: vec![Call {
                    id: second.into(),
                    name: full.clone(),
                    arguments: args.clone(),
                }],
                ..Default::default()
            };
            stream.observe_request(owner, next, None, false, RequestSignal::Sending);
            stream.observe_request(
                owner,
                next,
                None,
                false,
                RequestSignal::Response("second-message"),
            );
            stream.bind_calls(next, &answer.calls, &store, true, None);
            stream.observe_request(owner, next, None, false, RequestSignal::Completed(&answer));
            area.apply(&json!({"type":"assistant","message":{"id":"second-message","content":[{"type":"tool_use","id":second,"name":full,"input":args}]}})).unwrap();
        }
        if restricted {
            locked(&slot).apply(&json!({"type":"control_request","request_id":"second-approval","request":{"subtype":"can_use_tool","tool_use_id":second,"tool_name":full,"input":args}})).unwrap();
            assert!(
                r.answer_confirmed(owner, "second-approval", ControlDecision::Allow)
                    .await
                    .is_some()
            );
        }
        let mut bare = rpc(&json!({"name":name,"arguments":args}));
        assert!(!callback(&slot, &home, &bare));
        bare["modelRequestId"] = json!(request);
        assert!(!callback(&slot, &home, &bare));
        assert_eq!(locked(&slot).stream.as_ref().unwrap().image_spent.len(), 1);
        assert_eq!(images::list(&store, scope).unwrap().len(), 1);
        let current = json!({"name":name,"arguments":args,"_meta":{"claudecode/toolUseId":second}});
        assert!(callback(&slot, &home, &rpc(&current)));
        assert!(!callback(&slot, &home, &rpc(&current)));
        picture(&pictures, edit);
        completed.recv_timeout(Duration::from_secs(6)).unwrap();
        assert_eq!(images::list(&store, scope).unwrap().len(), 2);
        assert_eq!(locked(&slot).stream.as_ref().unwrap().image_spent.len(), 2);
        assert_eq!(
            model.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert_eq!(
            pictures.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        println!(
            "z14 repeat edit={edit} restricted={restricted} grants=2 late=0 images=2 model=1 duplicate=0"
        );
        r.shutdown();
        return;
    }
    let spent = || locked(&slot).stream.as_ref().unwrap().image_spent.len();
    let before = locked(&slot).read_queue(&store).unwrap();
    assert!(callback(
        &slot,
        &home,
        &rpc(&json!({"name":INFO,"arguments":{}}))
    ));
    let mut wrong = params.clone();
    wrong["arguments"]["size"] = json!("768x768");
    assert!(!callback(&slot, &home, &rpc(&wrong)));
    wrong = params.clone();
    wrong["_meta"]["claudecode/toolUseId"] = json!("other");
    assert!(!callback(&slot, &home, &rpc(&wrong)));
    let expect_one = matches!(trial, Trial::Clean | Trial::Malformed | Trial::Foreign);
    let mut unexpected = 0;
    match trial {
        Trial::Foreign => {
            for field in [
                "parent_tool_use_id",
                "executionId",
                "generation",
                "modelRequestId",
                "queueId",
                "projectId",
                "chatArea",
            ] {
                for inner in [false, true] {
                    let mut foreign = rpc(&params);
                    let target = if inner {
                        &mut foreign["request"]
                    } else {
                        &mut foreign
                    };
                    target[field] = if field == "generation" {
                        json!(t.generation + 1)
                    } else {
                        json!(Uuid::new_v4())
                    };
                    unexpected += usize::from(callback(&slot, &home, &foreign));
                }
            }
        }
        Trial::Malformed => {
            for meta in [
                Value::Null,
                json!([]),
                json!({"claudecode/toolUseId":false}),
                json!({"claudecode/toolUseId":null}),
                json!({"claudecode/toolUseId":" "}),
            ] {
                let mut bad = params.clone();
                bad["_meta"] = meta;
                unexpected += usize::from(callback(&slot, &home, &rpc(&bad)));
            }
        }
        Trial::Lost => {
            locked(&slot).apply(&json!({"type":"error"})).unwrap();
        }
        Trial::Retired => {
            let mut area = locked(&slot);
            area.stream.as_mut().unwrap().observe_request(
                owner,
                Uuid::new_v4(),
                None,
                false,
                crate::providers::RequestSignal::Sending,
            );
        }
        Trial::Clean
        | Trial::Repeat
        | Trial::Withdrawn
        | Trial::WrongPermission
        | Trial::OldPermission => {}
        Trial::Closing | Trial::CancelSync | Trial::Pair(_) => unreachable!(),
    }
    let invalid_spent = spent();
    let mut valid = rpc(&params);
    valid["executionId"] = json!(owner.execution_id);
    valid["modelRequestId"] = json!(request);
    if edit {
        valid["request"]["message"]["params"]
            .as_object_mut()
            .unwrap()
            .remove("_meta");
    }
    let accepted = callback(&slot, &home, &valid);
    let duplicate = callback(&slot, &home, &rpc(&params));
    let tasks = images::list(&store, scope).unwrap().len();
    if tasks > 0 {
        picture(&pictures, edit);
        assert!(
            completed
                .recv_timeout(Duration::from_secs(6))
                .unwrap()
                .identity()
                .0
                == scope
        );
    }
    println!(
        "{trial:?} edit={edit} restricted={restricted} invalid_grants={invalid_spent} accepted={accepted} replay={duplicate} spent={} image={tasks} model=1 frames={:?}",
        spent(),
        locked(&slot).flushed
    );
    assert_eq!(unexpected, 0);
    assert_eq!(invalid_spent, 0);
    assert_eq!(accepted, expect_one);
    assert!(!duplicate);
    assert_eq!(spent(), usize::from(expect_one));
    assert_eq!(tasks, usize::from(expect_one));
    assert_eq!(
        locked(&slot).read_queue(&store).unwrap().version,
        before.version
    );
    if expect_one {
        let notices = store.activity.subscribe();
        store.activity.configure(true, false, false);
        let mut area = locked(&slot);
        area.apply(&json!({"type":"error"})).unwrap();
        let frame = json!({"type":"result","uuid":Uuid::new_v4(),"executionId":owner.execution_id,"session_id":area.process.as_ref().unwrap().session,"is_error":true,"subtype":"cancelled"});
        area.apply(&frame).unwrap();
        area.apply(&frame).unwrap();
        drop(area);
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert_eq!(q.head, before.head);
        assert_eq!(q.items[0]["state"], "unknown");
        assert!(q.results.is_empty() && q.paused.is_some());
        assert_eq!(
            notices.try_iter().map(|n| n.kind).collect::<Vec<_>>(),
            [Kind::Unknown]
        );
    }
    for listener in [&model, &pictures] {
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    r.shutdown();
}

#[tokio::test]
async fn z18_uncertain_close_then_same_request_callback() {
    for edit in [false, true] {
        for restricted in [false, true] {
            exercise(edit, restricted, Trial::Pair(FirstCall::UncertainGate)).await;
        }
    }
}

#[tokio::test]
async fn z17_close_then_same_request_callback() {
    for edit in [false, true] {
        for restricted in [false, true] {
            exercise(edit, restricted, Trial::Pair(FirstCall::Closing)).await;
        }
    }
}

#[tokio::test]
async fn z17_withdraw_before_automatic_write() {
    for edit in [false, true] {
        exercise(edit, false, Trial::Pair(FirstCall::Withdrawn)).await;
    }
}

#[tokio::test]
async fn z17_denied_withdrawn_and_spent_callbacks() {
    for edit in [false, true] {
        for first in [FirstCall::Denied, FirstCall::Withdrawn, FirstCall::Spent] {
            exercise(edit, true, Trial::Pair(first)).await;
        }
        exercise(edit, false, Trial::Pair(FirstCall::Spent)).await;
    }
}

#[tokio::test]
async fn z14_close_permission() {
    for edit in [false, true] {
        for restricted in [false, true] {
            exercise(edit, restricted, Trial::Closing).await;
        }
    }
}
#[tokio::test]
async fn z14_repeated_input_callback_pipe() {
    for edit in [false, true] {
        for restricted in [false, true] {
            exercise(edit, restricted, Trial::Repeat).await;
        }
    }
}

#[tokio::test]
async fn z11_foreign_callback_never_spends() {
    for edit in [false, true] {
        for restricted in [false, true] {
            exercise(edit, restricted, Trial::Foreign).await;
        }
    }
}
#[tokio::test]
async fn z11_bad_id_is_not_legacy() {
    exercise(true, true, Trial::Malformed).await;
}
#[tokio::test]
async fn z11_real_admission_then_lost_cancel() {
    exercise(false, false, Trial::Clean).await;
}
#[tokio::test]
async fn z11_retired_image_grant() {
    exercise(false, true, Trial::Retired).await;
}
#[tokio::test]
async fn z11_lost_image_grant() {
    exercise(true, false, Trial::Lost).await;
}
#[tokio::test]
async fn z11_foreign_permission_is_not_consent() {
    exercise(false, true, Trial::WrongPermission).await;
}
#[tokio::test]
async fn z11_retired_permission_is_not_consent() {
    exercise(true, true, Trial::OldPermission).await;
}
#[tokio::test]
async fn z11_withdrawn_permission_is_not_consent() {
    exercise(false, true, Trial::Withdrawn).await;
}

#[tokio::test]
async fn z16_close_permission_and_cancel_sync() {
    exercise(false, true, Trial::CancelSync).await;
}
