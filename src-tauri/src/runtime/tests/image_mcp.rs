//! Exercise the installed CLI's SDK bridge in both permission modes. All requests
//! use loopback fixtures, temporary profiles and a disposable project.
use super::{controls::installed::upstream, fifo::input, streaming::read_request, *};
use crate::{
    providers::images::{self, EDIT, GENERATE, PREFIX},
    storage::{
        Permission::{AcceptEdits, BypassPermissions},
        PolicyChange, Protocol, ProviderEdit,
        images::{Auth, Config, Edit, KeyAction, Source},
    },
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

mod delivery;
mod paid_callbacks;
mod scoped_calls;

const INFO: &str = "openapi_image_generation_info";

pub(super) fn bind(
    stream: &mut stream::Stream,
    store: &Store,
    calls: Vec<crate::providers::Call>,
    enabled: bool,
) {
    use crate::providers::{Answer, RequestSignal};
    let request = Uuid::new_v4();
    let answer = Answer {
        calls,
        ..Default::default()
    };
    stream.observe_request(stream.owner, request, None, false, RequestSignal::Sending);
    stream.bind_calls(request, &answer.calls, store, enabled, None);
    stream.observe_request(
        stream.owner,
        request,
        None,
        false,
        RequestSignal::Completed(&answer),
    );
}

#[test]
fn z14_identical_image_grants_across_requests() {
    let (_tmp, store, [p, _], _) = setup();
    let mut stream = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    stream.full_access = true;
    let args = json!({"prompt":"local fixture","size":"512x512"});
    let name = format!("{PREFIX}{GENERATE}");
    let grant = |key: &str| {
        vec![crate::providers::Call {
            id: key.to_owned(),
            name: name.clone(),
            arguments: args.clone(),
        }]
    };
    bind(&mut stream, &store, grant("a"), true);
    assert!(stream.consume_image_call(&name, &args, Some("a")));
    bind(&mut stream, &store, grant("b"), true);
    let ambiguous = stream.consume_image_call(&name, &args, None);
    let current = stream.consume_image_call(&name, &args, Some("b"));
    println!("z14 no_id_accepted={ambiguous} exact_current_accepted={current}");
    assert_eq!((ambiguous, current), (false, true));
    let mut other = super::stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    other.image_history = std::mem::take(&mut stream.image_history);
    other.full_access = true;
    bind(&mut other, &store, grant("c"), true);
    assert!(!other.consume_image_call(&name, &args, None));
    assert!(other.consume_scoped_image(&name, &args, None, true, false));
    bind(&mut other, &store, grant("retired"), true);
    bind(&mut other, &store, grant("replacement"), true);
    assert!(!other.consume_image_call(&name, &args, None));
    assert!(other.consume_image_call(&name, &args, Some("replacement")));
}

#[test]
fn billable_grants_are_exact_single_use_and_scoped_to_one_answer() {
    use crate::providers::Call;
    let (_tmp, store, [p, _], _) = setup();
    let mut stream = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    let args = json!({"prompt":"test","size":"512x512"});
    let generate = format!("{PREFIX}{GENERATE}");
    let edit = format!("{PREFIX}{EDIT}");
    let pair = |ids: [&str; 2]| {
        ids.map(|id| Call {
            id: id.into(),
            name: generate.clone(),
            arguments: args.clone(),
        })
        .into()
    };
    bind(&mut stream, &store, pair(["manual", "other"]), true);
    assert!(!stream.consume_image_call(&generate, &args, Some("manual")));
    stream.full_access = true;
    bind(&mut stream, &store, pair(["disabled", "off"]), false);
    assert!(!stream.consume_image_call(&generate, &args, Some("disabled")));
    bind(&mut stream, &store, pair(["one", "two"]), true);
    assert!(!stream.consume_image_call(&generate, &args, None));
    assert!(!stream.consume_image_call(&generate, &args, Some("foreign")));
    assert!(!stream.consume_image_call(&generate, &json!({}), Some("one")));
    assert!(!stream.consume_image_call(&edit, &args, Some("one")));
    assert!(stream.consume_image_call(&generate, &args, Some("one")));
    assert!(!stream.consume_image_call(&generate, &args, Some("one")));
    assert!(!stream.consume_image_call(&generate, &args, None));
    bind(&mut stream, &store, pair(["one", "two"]), true);
    assert!(!stream.consume_image_call(&generate, &args, Some("one")));
    let edited = json!({"prompt":"test","image":"source.png","size":"512x512"});
    bind(
        &mut stream,
        &store,
        vec![Call {
            id: "three".into(),
            name: edit.clone(),
            arguments: edited.clone(),
        }],
        true,
    );
    assert!(!stream.consume_image_call(&generate, &args, Some("two")));
    assert!(stream.consume_image_call(&edit, &edited, None));
    assert!(!stream.consume_image_call(&edit, &edited, None));
}

#[tokio::test]
async fn automatic_controls_skip_wait_state_and_durable_prompts() {
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(BypassPermissions),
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
                    base_url: "https://fixture.invalid/v1".into(),
                    model_id: "local-image".into(),
                    auth_mode: Auth::None,
                    ..Default::default()
                },
            },
            Some(None),
        )
        .unwrap();
    let runtime = controlled(fixture, 5);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&runtime, &store, key);
    let owner = runtime
        .submit_confirmed(&store, input(&store, target, "hold"))
        .await
        .unwrap()
        .execution
        .unwrap();
    let slot = locked(&runtime.registry).slots[&key].clone();
    let mut area = locked(&slot);
    area.image_binding = images::Binding::current(&store, key.0, key.1);
    let before = area.read_queue(&store).unwrap();
    for name in [INFO, GENERATE, EDIT] {
        let full = format!("{PREFIX}{name}");
        let args = json!({"prompt":"test"});
        let stream = area.stream.as_mut().unwrap();
        bind(
            stream,
            &store,
            vec![crate::providers::Call {
                id: name.into(),
                name: full.clone(),
                arguments: args.clone(),
            }],
            true,
        );
        stream.push(Output::Tool {
            segment: 0,
            id: name.into(),
            name: full.clone(),
            input: Some(args.clone()),
        });
        let request = json!({"type":"control_request","request_id":name,"request":{"subtype":"can_use_tool","tool_use_id":name,"tool_name":full,"input":args}});
        area.receive_control(&request).unwrap();
        area.receive_control(&request).unwrap();
        let stream = area.stream.as_ref().unwrap();
        assert!(stream.has_reply_in_flight() && stream.wait_kind().is_none());
        let frame = json!({"type":"control_response","response":{"request_id":name}});
        assert!(area.may_write_control(owner, &frame));
        if name == EDIT {
            area.flow_closing = true;
            let mut queued = frame.clone();
            queued["response"]["response"] = json!({"behavior":"allow"});
            assert!(area.prepare_control_write(owner, &mut queued));
            assert_eq!(queued["response"]["response"]["behavior"], "deny");
            assert!(
                !area
                    .stream
                    .as_ref()
                    .unwrap()
                    .image_grants
                    .contains_key(name)
            );
            area.flow_closing = false;
        }
        area.control_written(owner, &frame).unwrap();
        assert!(!area.may_write_control(owner, &frame));
    }
    let stream = area.stream.as_ref().unwrap();
    assert!(
        !stream
            .events
            .iter()
            .any(|p| matches!(p.event, Output::Permission { .. } | Output::Closed { .. }))
    );
    let after = area.read_queue(&store).unwrap();
    assert_eq!(before.version, after.version);
    assert_eq!(before.submissions, after.submissions);
    drop(area);
    runtime.shutdown();
}

pub(super) fn failed_completion(scope: images::Scope) -> images::Completion {
    let task_id = Uuid::new_v4();
    images::Completion {
        result: images::ImageResult {
            scope,
            task_id,
            status: "failed".into(),
            model: "fixture".into(),
            size: "512x512".into(),
            error: Some("IMAGE_DOWNLOAD_FAILED".into()),
            images: vec![],
        },
        prompt: format!(
            "[image-generation-result]\n{}",
            json!({"taskId":task_id,"status":"failed"})
        ),
    }
}

#[tokio::test]
async fn image_delivery_waits_for_its_chat_and_never_replays_history() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let runtime = controlled(fixture, 8);
    let key = (p.project_id, Area::Main);
    runtime.open(&store, &startup, key.0);
    let original = fifo::target(&runtime, &store, key);
    let event = failed_completion(images::Scope::current(&store, key.0, key.1).unwrap());
    runtime
        .change_conversation(&store, &mut startup, original, None)
        .unwrap();
    let other = fifo::target(&runtime, &store, key);
    assert!(!runtime.deliver_image(&store, &event).unwrap());
    assert!(store.history(key.0, key.1).unwrap().is_empty());
    runtime
        .change_conversation(&store, &mut startup, other, Some(original.queue_id))
        .unwrap();
    let t = fifo::target(&runtime, &store, key);
    let owner = runtime
        .submit_text(&store, input(&store, t, "hold"))
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, t, |q| q.items[0]["phase"] == "written");
    assert!(!runtime.deliver_image(&store, &event).unwrap());
    assert!(store.history(key.0, key.1).unwrap().is_empty());
    assert_eq!(
        runtime.stop_execution(owner).await,
        Some(TurnOutcome::Cancelled)
    );
    wait(&runtime, key, Status::Idle);
    assert!(runtime.deliver_image(&store, &event).unwrap());
    let q = fifo::saved(&store, t, |q| q.results.len() == 2);
    assert!(runtime.deliver_image(&store, &event).unwrap());
    let view = startup.view(&store, key.0, key.1).unwrap();
    let batch = &json!(view.queue)["batch"];
    assert_eq!(batch["total"], 1);
    assert_eq!(batch["completed"], 0);
    assert_eq!(batch["rows"][0]["title"], "hold");
    assert_eq!(batch["rows"][0]["state"], "cancelled");
    let results: Vec<_> = view
        .messages
        .iter()
        .filter(|row| row.image_result.is_some())
        .collect();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].id, event.result.message_id());
    assert_eq!(results[0].role, "user");
    let log = fs::read_to_string(profile(&store, key).join("received.jsonl")).unwrap();
    let frames: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1]["text"], event.prompt);
    assert!(store.history(key.0, Area::Parallel).unwrap().is_empty());
    let stale = failed_completion(event.result.scope);
    runtime
        .reset_context(&store, &mut startup, t, q.version)
        .unwrap();
    ready(&runtime, key);
    assert!(runtime.deliver_image(&store, &stale).is_err());
    assert_eq!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .submissions
            .len(),
        2
    );
    runtime.shutdown();
}

#[test]
fn image_claim_interruption_does_not_write_or_retry() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let runtime = controlled(fixture, 8);
    runtime.open(&store, &startup, key.0);
    ready(&runtime, key);
    let event = failed_completion(images::Scope::current(&store, key.0, key.1).unwrap());
    locked(&locked(&runtime.registry).slots[&key]).cut = Some(checkpoints::Cut::Claimed);
    assert!(runtime.deliver_image(&store, &event).is_err());
    runtime.shutdown();
    let again = controlled(fixture, 8);
    let startup = store.recover_open().unwrap();
    again.open(&store, &startup, key.0);
    ready(&again, key);
    assert!(again.deliver_image(&store, &event).unwrap());
    let view = startup.view(&store, key.0, key.1).unwrap();
    assert!(view.messages.is_empty());
    assert_eq!(view.queue.items[0].state, "unknown");
    assert!(
        !view.queue.items[0]
            .text
            .contains("[image-generation-result]")
    );
    assert!(!profile(&store, key).join("received.jsonl").exists());
    again.shutdown();
}

fn serve_model(local: TcpListener) {
    for n in 0..13 {
        if matches!(n, 4 | 10 | 12) {
            let (socket, body) = read_request(&local);
            let last = body["messages"].as_array().unwrap().last().unwrap();
            assert_eq!(last["role"], "user");
            let text = last["content"]
                .as_str()
                .or_else(|| {
                    last["content"]
                        .as_array()?
                        .iter()
                        .filter_map(|v| v["text"].as_str())
                        .find(|s| s.starts_with("[image-generation-result]"))
                })
                .unwrap();
            let result: Value =
                serde_json::from_str(text.strip_prefix("[image-generation-result]\n").unwrap())
                    .unwrap();
            assert_eq!(
                result["notificationId"],
                format!("image-result-{}", result["taskId"].as_str().unwrap())
            );
            assert_eq!(
                result["operation"],
                if n == 12 { "edit" } else { "generate" }
            );
            assert_eq!(result["status"], "succeeded");
            assert_eq!(result["images"][0]["mimeType"], "image/png");
            assert!(
                result["images"][0]["path"]
                    .as_str()
                    .unwrap()
                    .starts_with(".LLSOAI/openapi-image-generation/images/")
            );
            assert!(
                !text.contains("iVBOR")
                    && !text.contains("source.png")
                    && !text.contains("local shape")
            );
            upstream(socket, 100 + n, None, "RESULT_RECEIVED");
        }
        let (socket, body) = read_request(&local);
        let tools = body["tools"].as_array().unwrap();
        let count = tools
            .iter()
            .filter(|t| t["name"].as_str().is_some_and(|v| v.starts_with(PREFIX)))
            .count();
        assert_eq!(count, if n == 0 || n == 12 { 0 } else { 6 });
        let last = body["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string();
        if matches!(n, 2 | 5) {
            assert!(last.contains("local-image") && last.contains("maxFiles"));
        }
        if matches!(n, 3 | 9 | 11) {
            assert!(
                last.contains("taskId") && !last.contains("IMAGE_"),
                "missing task receipt at {n}: {last}"
            );
        }
        if n == 7 {
            assert!(!last.contains("taskId"));
        }
        let call = match n {
            1 | 4 => Some((INFO, json!({}))),
            2 | 6 | 8 => {
                let tool = format!("{PREFIX}{GENERATE}");
                let schema = &tools.iter().find(|t| t["name"] == tool).unwrap()["input_schema"];
                assert_eq!(
                    schema["properties"]["output_format"]["enum"],
                    json!(["png"])
                );
                assert!(schema["properties"].get("frame_count").is_none());
                Some((
                    GENERATE,
                    json!({"prompt":"local shape","size":"512x512","output_format":"png"}),
                ))
            }
            10 => Some((
                EDIT,
                json!({"image":"source.png","prompt":"new shape","size":"512x512","output_format":"png"}),
            )),
            _ => None,
        };
        if let Some((name, args)) = call {
            upstream(socket, n, Some((&format!("{PREFIX}{name}"), args)), "");
        } else {
            upstream(socket, n, None, "OK");
        }
    }
}

pub(super) fn picture(pictures: &TcpListener, edit: bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut socket = loop {
        match pictures.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => panic!("missing image request: {e}"),
        }
    };
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut r = BufReader::new(&socket);
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    let route = if edit { "edits" } else { "generations" };
    assert_eq!(line, format!("POST /v1/images/{route} HTTP/1.1\r\n"));
    let mut len = 0;
    loop {
        line.clear();
        assert_ne!(r.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
            len = n.trim().parse().unwrap();
        }
    }
    let mut raw = vec![0; len];
    r.read_exact(&mut raw).unwrap();
    let mut expected = json!({"model":"local-image","prompt":"local shape","size":"512x512","output_format":"png"});
    if edit {
        expected["prompt"] = json!("new shape");
        expected["n"] = json!(1);
        expected["images"] = json!([{"image_url":format!("data:image/png;base64,{}",STANDARD.encode(attachments::pixel(42)))}]);
    }
    assert_eq!(serde_json::from_slice::<Value>(&raw).unwrap(), expected);
    let body = json!({"data":[{"b64_json":STANDARD.encode(attachments::pixel(80))}]}).to_string();
    write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
}

#[tokio::test]
#[ignore = "requires the pinned private CLI, Node and npm; loopback only"]
async fn installed_image_server() {
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    fs::write(p.path.join("source.png"), attachments::pixel(42)).unwrap();
    let local = TcpListener::bind("127.0.0.1:0").unwrap();
    let pictures = TcpListener::bind("127.0.0.1:0").unwrap();
    pictures.set_nonblocking(true).unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                models: row.models,
                protocol: Protocol::Anthropic,
                base_url: Some(format!("http://{}/v1", local.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    let cfg = Config {
        enabled: true,
        source: Source::Custom,
        base_url: format!("http://{}/v1", pictures.local_addr().unwrap()),
        model_id: "local-image".into(),
        auth_mode: Auth::None,
        ..Default::default()
    };
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(BypassPermissions),
        )
        .unwrap();
    let model = thread::spawn(move || serve_model(local));
    let runtime = isolated_runtime(&store);
    let notifications = images::subscribe(&store);
    let mut startup = store.recover_open().unwrap();
    runtime.open(&store, &startup, key.0);
    let state = wait(&runtime, key, Status::Idle);
    let scope = images::Scope::current(&store, key.0, key.1).unwrap();
    let t = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: scope.queue_id,
    };
    let mut ver = Uuid::nil();
    let mut sent = 0;
    for (i, text) in [
        "ordinary message",
        "check settings and generate a local shape",
        "check image settings with restricted access",
        "decline a generation with restricted access",
        "allow a generation with restricted access",
        "edit a local shape with full access again",
        "regular follow-up",
    ]
    .iter()
    .enumerate()
    {
        if i == 2 || i == 5 {
            let mode = if i == 2 {
                AcceptEdits
            } else {
                BypassPermissions
            };
            store
                .change_policy(key.0, key.1, PolicyChange::PermissionMode(mode))
                .unwrap();
        }
        if i == 1 || i == 6 {
            let mut c = cfg.clone();
            c.enabled = i == 1;
            ver = store
                .edit_images(
                    Edit {
                        expected_revision: ver,
                        config: c,
                        catalog_revision: None,
                        key_action: KeyAction::Keep,
                    },
                    Some(None),
                )
                .unwrap()
                .revision;
        }
        let owner = runtime
            .submit_text(&store, input(&store, t, text))
            .unwrap()
            .execution
            .unwrap();
        let restricted = (2..=4).contains(&i);
        let first = streaming::until(&runtime, owner, |e| {
            matches!(e, Output::Permission { .. } | Output::Terminal { .. })
        })
        .await;
        if restricted {
            let expected = if i == 2 { INFO } else { GENERATE };
            let Output::Permission {
                request_id, name, ..
            } = &first.last().unwrap().event
            else {
                panic!("missing restricted prompt at turn {i}: {first:?}")
            };
            assert_eq!(name, &format!("{PREFIX}{expected}"));
            assert_eq!(images::list(&store, scope).unwrap().len(), sent);
            let decision = if i == 3 {
                ControlDecision::Deny
            } else {
                ControlDecision::Allow
            };
            runtime
                .answer_confirmed(owner, request_id, decision)
                .await
                .unwrap();
        } else {
            assert!(
                matches!(first.last().unwrap().event, Output::Terminal { .. }),
                "unexpected prompt in full access: {first:?}"
            );
        }
        let packets =
            streaming::until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert_eq!(
            packets
                .iter()
                .filter(|p| matches!(p.event, Output::Permission { .. } | Output::Closed { .. }))
                .count(),
            if restricted { 2 } else { 0 }
        );
        assert!(
            matches!(
                packets.last().unwrap().event,
                Output::Terminal {
                    outcome: TurnOutcome::Succeeded
                }
            ),
            "turn {i}: {packets:?}"
        );
        assert_eq!(wait(&runtime, key, Status::Idle).pid, state.pid);
        if matches!(i, 1 | 4 | 5) {
            sent += 1;
            picture(&pictures, i == 5);
            let event = notifications.recv_timeout(Duration::from_secs(8)).unwrap();
            assert!(event.identity().0 == scope);
            assert!(runtime.deliver_image(&store, &event).unwrap());
            let saved = fifo::saved(&store, t, |q| q.results.len() == i + 1 + sent);
            assert_eq!(saved.results.last().unwrap()["status"], "succeeded");
            assert!(runtime.deliver_image(&store, &event).unwrap());
            let rows = store.history(key.0, key.1).unwrap();
            let count = rows.iter().filter(|row| row.image_result.is_some()).count();
            assert_eq!(count, sent);
            assert_eq!(
                rows[rows.len() - 2].id,
                format!("image-result-{}", event.identity().1)
            );
            assert_eq!(rows[rows.len() - 2].role, "user");
            assert_eq!(rows.last().unwrap().segments[0].text, "RESULT_RECEIVED");
            let transcript = json!(rows).to_string();
            assert!(
                !transcript.contains("[image-generation-result]")
                    && !transcript.contains("iVBORw0")
            );
        }
        assert_eq!(images::list(&store, scope).unwrap().len(), sent);
    }
    model.join().unwrap();
    let switched = runtime
        .change_conversation(&store, &mut startup, t, None)
        .unwrap();
    wait(&runtime, key, Status::Idle);
    assert!(store.history(key.0, key.1).unwrap().is_empty());
    runtime
        .change_conversation(
            &store,
            &mut startup,
            QueueTarget {
                queue_id: switched.conversation_id.unwrap(),
                generation: switched.generation,
                ..t
            },
            Some(scope.queue_id),
        )
        .unwrap();
    wait(&runtime, key, Status::Idle);
    let restored = store.history(key.0, key.1).unwrap();
    assert_eq!(
        restored.iter().filter(|m| m.image_result.is_some()).count(),
        3
    );
    let saved = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(saved.submissions.len(), 10);
    assert!(saved.items.is_empty());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let tasks = images::list(&store, scope).unwrap();
        assert_eq!(tasks.len(), 3);
        if tasks.iter().all(|t| t.status != "running") {
            assert!(tasks.iter().all(|t| t.status == "succeeded"));
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        pictures.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(
        images::list(
            &store,
            images::Scope::current(&store, key.0, Area::Parallel).unwrap()
        )
        .unwrap()
        .is_empty()
    );
    runtime.shutdown();
}
