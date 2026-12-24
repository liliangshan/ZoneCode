//! Private CLI + loopback Responses. No desktop session, provider key or chat history is reused.
use super::*;
use crate::storage::{Permission, PolicyChange};

mod ownership;

const PLAN: &str = "# 三步流程\n\n1. 回复 1\n2. 回复 2\n3. 回复 3\n";

fn setup_route(store: &Store) -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                models: row.models,
                protocol: Protocol::V1Response,
                base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    listener
}

fn response(socket: &mut TcpStream, output: Value) {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    event(
        socket,
        json!({"type":"response.completed","response":{"status":"completed","output":output,"usage":{"input_tokens":30,"output_tokens":10}}}),
    );
}

#[test]
fn z08_write_preflight_cannot_skip_reused_id_review() {
    let (_tmp, store, [project, _], _startup) = setup();
    let mut stream = stream::Stream::new((project.project_id, Area::Main), 1, Uuid::new_v4());
    stream.ingest(&json!({"type":"assistant","message":{"id":"first","content":[{"type":"tool_use","id":"shared","name":"Read","input":{}}]}}),false).unwrap();
    stream.ingest(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"shared","content":"done"}]}}),false).unwrap();
    let call = crate::providers::Call {
        id: "shared".into(),
        name: "Write".into(),
        arguments: json!({"file_path":project.path.join("blocked.md"),"content":"test"}),
    };
    assert!(stream.prepare_writes(&[call], &store).is_err());
    assert!(stream.flow_review);
    assert!(stream.task_calls.is_empty() && stream.image_grants.is_empty());
    assert!(!project.path.join("blocked.md").exists());
}

#[test]
fn writes_require_a_checked_project_target_and_matching_result() {
    let (_tmp, store, [project, other], _) = setup();
    let mut stream = stream::Stream::new((project.project_id, Area::Main), 1, Uuid::new_v4());
    let call = |id: &str, path: &Path| crate::providers::Call {
        id: id.to_string(),
        name: "Write".into(),
        arguments: json!({"file_path":path,"content":PLAN}),
    };
    let path = project.path.join("plan.md");
    for bad in [
        other.path.join("outside.md"),
        project.path.join(".env"),
        project.path.join("../other.md"),
        project.path.join("nested/absent.md"),
    ] {
        assert_eq!(
            stream.prepare_writes(&[call("ok", &path), call("bad", &bad)], &store),
            Err(crate::providers::Failure::WriteTarget)
        );
        assert!(!bad.exists());
    }
    #[cfg(unix)]
    {
        let link = project.path.join("link");
        std::os::unix::fs::symlink(&other.path, &link).unwrap();
        assert!(
            stream
                .prepare_writes(&[call("link", &link.join("outside.md"))], &store)
                .is_err()
        );
    }
    assert!(stream.prepare_writes(&[call("ok", &path)], &store).is_ok());
    assert!(stream.prepare_writes(&[call("ok", &path)], &store).is_err());
    assert!(!path.exists());
    fs::write(&path, PLAN).unwrap();
    stream.push(Output::ToolResult {
        segment: 0,
        id: "ok".into(),
        failed: true,
        content: Value::Null,
    });
    stream.observe_files(0, &store);
    assert!(store.file_changes(project.project_id).unwrap().is_empty());
}

/// A tool that no longer exists is reported back to the model, which can still finish the turn.
#[tokio::test]
#[ignore = "private CLI and loopback only; no MCP service is configured"]
async fn installed_unknown_mcp_tool_continues_the_turn() {
    use crate::runtime::tests::controls::installed::upstream;
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let listener = crate::runtime::tests::toolbar::local(&store);
    let worker = thread::spawn(move || {
        let (socket, _) = read_request(&listener);
        let name = format!("{}db__gone", crate::mcp::PREFIX);
        upstream(socket, 0, Some((&name, json!({"id":"1"}))), "");
        let (socket, body) = read_request(&listener);
        let last = body["messages"].as_array().unwrap().last().unwrap();
        let result = last["content"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["tool_use_id"] == "toolu_site_0")
            .unwrap();
        assert_eq!(result["is_error"], true);
        upstream(socket, 1, None, "used another way");
    });
    let runtime = isolated_runtime(&store);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&runtime, &store, key);
    let run = runtime
        .submit_text(&store, fifo::input(&store, target, "find a row"))
        .unwrap()
        .execution
        .unwrap();
    let packets = until(&runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    assert!(visible(&packets).contains("used another way"));
    assert!(
        !packets
            .iter()
            .any(|p| matches!(p.event, Output::Permission { .. }))
    );
    worker.join().unwrap();
    runtime.shutdown();
}

#[tokio::test]
#[ignore = "private CLI and loopback only; reject before delivering any tool"]
async fn installed_relay_failures() {
    let (_tmp, store, [p, other], _) = setup();
    let key = (p.project_id, Area::Main);
    let outside = other.path.join("never.md");
    let path = outside.clone();
    let listener = setup_route(&store);
    let worker = thread::spawn(move || {
        for i in 0..5 {
            let (mut socket, body) = read_route(&listener, "responses");
            assert!(
                body["input"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .to_string()
                    .contains(&format!("failure-{i}"))
            );
            match i {
                0 => response(&mut socket,json!([{"type":"function_call","name":"NotDeclared","call_id":"call_0","arguments":"{}"}])),
                1 => response(&mut socket,json!([{"type":"function_call","name":"Write","call_id":"call_1","arguments":"{broken"}])),
                2 => response(&mut socket,json!([{"type":"function_call","name":"Write","call_id":"call_2","arguments":json!({"file_path":path,"content":"never"}).to_string()}])),
                3 => socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 15\r\nConnection: close\r\n\r\nPRIVATE_FIXTURE").unwrap(),
                _ => socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.created\"}\n\n").unwrap(),
            }
        }
        listener
    });
    let runtime = isolated_runtime(&store);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&runtime, &store, key);
    for (i, code) in [
        "ZC_TOOL_UNAVAILABLE",
        "ZC_TOOL_ARGUMENTS",
        "ZC_WRITE_TARGET",
        "ZC_HTTP_400",
        "ZC_INVALID_RESPONSE",
    ]
    .iter()
    .enumerate()
    {
        let run = runtime
            .submit_text(&store, fifo::input(&store, target, &format!("failure-{i}")))
            .unwrap()
            .execution
            .unwrap();
        let packets = until(&runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
        let expected = if i == 4 {
            TurnOutcome::Unknown
        } else {
            TurnOutcome::Failed
        };
        assert!(
            matches!(packets.last().unwrap().event,Output::Terminal{outcome} if outcome==expected),
            "case {i}: {:?}",
            packets.last()
        );
        assert!(
            visible(&packets).is_empty(),
            "synthetic text leaked on case {i}"
        );
        assert!(
            !packets
                .iter()
                .any(|p| matches!(p.event, Output::Tool { .. } | Output::Usage { .. }))
        );
        assert_eq!(
            packets
                .iter()
                .filter(|p| matches!(&p.event,Output::RelayIssue{code:got} if got==code))
                .count(),
            1
        );
        let rows = store.history(key.0, key.1).unwrap();
        assert_eq!(rows.len(), 2 * (i + 1));
        assert_eq!(rows.last().unwrap().segments.last().unwrap().text, *code);
        assert!(!json!(rows).to_string().contains("PRIVATE_FIXTURE"));
        let queue = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert_eq!(queue.paused.as_deref(), Some(expected.name()));
        if expected == TurnOutcome::Failed {
            assert!(queue.head.is_none());
            runtime
                .change_queue(
                    &store,
                    target,
                    QueueAction::Resume {
                        version: queue.version,
                    },
                )
                .unwrap();
        } else {
            assert!(queue.head.is_some());
        }
    }
    assert!(!outside.exists());
    let listener = worker.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    runtime.shutdown();
}

#[tokio::test]
#[ignore = "uses the private CLI with temporary files and a loopback Responses endpoint"]
async fn installed_write_markdown() {
    let (_tmp, store, [project, _], _) = setup();
    let key = (project.project_id, Area::Main);
    let file = project.path.join("three-steps.md");
    let path = file.clone();
    let listener = setup_route(&store);
    let worker = thread::spawn(move || {
        let (mut socket, body) = read_route(&listener, "responses");
        let tools = body["tools"].as_array().unwrap();
        let declared = tools.iter().any(|t| t["name"] == "Write");
        assert!(tools.iter().any(|t| t["name"] == "Bash"));
        assert!(
            !tools
                .iter()
                .any(|t| t["name"].as_str().unwrap().starts_with(task_mcp::PREFIX))
        );
        let args = json!({"file_path":path,"content":PLAN});
        response(
            &mut socket,
            json!([{"type":"function_call","name":"Write","call_id":"call_plan","arguments":args.to_string()}]),
        );
        drop(socket);
        if !declared {
            return false;
        }
        let (mut next, body) = read_route(&listener, "responses");
        assert!(
            body["input"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["type"] == "function_call_output" && i["call_id"] == "call_plan")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), PLAN);
        response(
            &mut next,
            json!([{"type":"message","content":[{"type":"output_text","text":"Plan saved"}]}]),
        );
        true
    });
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let runtime = isolated_runtime(&store);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&runtime, &store, key);
    let run = runtime
        .submit_text(
            &store,
            fifo::input(
                &store,
                target,
                "Create a Markdown file with three numbered steps.",
            ),
        )
        .unwrap()
        .execution
        .unwrap();
    let packets = until(&runtime, run, |e| {
        matches!(e, Output::Terminal { .. } | Output::Permission { .. })
    })
    .await;
    let declared = worker.join().unwrap();
    assert!(
        declared,
        "Write missing; terminal={:?}, text={}",
        packets.last().unwrap().event,
        visible(&packets)
    );
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    assert_eq!(visible(&packets), "Plan saved");
    let changes = store.file_changes(key.0).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, "added");
    assert_eq!(changes[0].chat_area, Some(Area::Main));
    store.undo_change(key.0, changes[0].id).unwrap();
    assert!(!file.exists());
    runtime.shutdown();
}
