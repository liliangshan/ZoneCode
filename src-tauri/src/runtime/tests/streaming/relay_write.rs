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

/// Whether a file may be written is up to the CLI. Only what the list of changes can really show
/// and undo is captured.
#[test]
fn writes_without_a_snapshot_still_reach_the_cli() {
    let (_tmp, store, [project, other], _) = setup();
    let mut stream = stream::Stream::new((project.project_id, Area::Main), 1, Uuid::new_v4());
    let call = |id: &str, path: &Path| crate::providers::Call {
        id: id.to_string(),
        name: "Write".into(),
        arguments: json!({"file_path":path,"content":PLAN}),
    };
    let done = |stream: &mut stream::Stream, id: &str, failed: bool| {
        let from = stream.events.len();
        stream.push(Output::ToolResult {
            segment: 0,
            id: id.into(),
            failed,
            content: Value::Null,
        });
        stream.observe_files(from, &store);
    };
    let same = project.path.join("same.md");
    fs::write(&same, PLAN).unwrap();
    let mut targets = vec![
        other.path.join("outside.md"),
        project.path.join(".env"),
        project.path.join("../other.md"),
        project.path.join("nested/absent.md"),
        same,
        "relative.md".into(),
    ];
    #[cfg(unix)]
    {
        let link = project.path.join("link");
        std::os::unix::fs::symlink(&other.path, &link).unwrap();
        targets.push(link.join("linked.md"));
    }
    for (n, path) in targets.iter().enumerate() {
        let id = format!("free-{n}");
        assert_eq!(stream.prepare_writes(&[call(&id, path)], &store), Ok(()));
        if path.is_absolute() && path.parent().unwrap().exists() {
            fs::write(path, PLAN).unwrap();
        }
        done(&mut stream, &id, false);
    }
    // Invalid arguments are the CLI's to report, and two writes to one file are not recorded.
    let mut odd = call("odd", &project.path);
    odd.arguments = json!({"file_path":7});
    let twice = project.path.join("twice.md");
    let batch = [odd, call("one", &twice), call("two", &twice)];
    assert_eq!(stream.prepare_writes(&batch, &store), Ok(()));
    fs::write(&twice, PLAN).unwrap();
    done(&mut stream, "one", false);
    done(&mut stream, "two", false);
    assert!(store.file_changes(project.project_id).unwrap().is_empty());

    let path = project.path.join("plan.md");
    assert!(stream.prepare_writes(&[call("bad", &path)], &store).is_ok());
    // The same ID again could settle the wrong call.
    assert!(
        stream
            .prepare_writes(&[call("bad", &path)], &store)
            .is_err()
    );
    let many: Vec<_> = (0..12)
        .map(|n| call(&format!("many-{n}"), &project.path.join(format!("{n}.md"))))
        .collect();
    assert_eq!(stream.prepare_writes(&many, &store), Ok(()));
    done(&mut stream, "many-1", true);
    fs::write(project.path.join("0.md"), PLAN).unwrap();
    done(&mut stream, "many-0", false);
    assert_eq!(store.file_changes(project.project_id).unwrap().len(), 1);
}

/// The commands and files that used to stop a task or ask in spite of full access.
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set, which is copied; disposable folders and loopback only"]
async fn installed_full_access_does_not_ask_or_block() {
    use crate::runtime::tests::controls::installed::upstream;
    let (tmp, store, [p, other], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let trash = tmp.path().canonicalize().unwrap().join("trash");
    fs::create_dir(&trash).unwrap();
    fs::write(trash.join("old.txt"), "old").unwrap();
    let clear = json!({"command":format!("cd '{}' && rm -rf ./*", trash.display())});
    let files = [
        other.path.join("outside.md"),
        p.path.join(".env"),
        p.path.join("new/folder/plan.md"),
        p.path.join("plan.md"),
    ];
    let restricted = other.path.join("restricted.md");
    let mut steps = vec![("Bash", clear.clone())];
    for path in &files {
        steps.push(("Write", json!({"file_path":path,"content":PLAN})));
    }
    // The restricted turn: both are declined.
    let write = json!({"file_path":restricted,"content":PLAN});
    let listener = toolbar::local(&store);
    let model = thread::spawn(move || {
        let mut n = 0;
        for turn in [steps, vec![("Bash", clear), ("Write", write)]] {
            for step in turn.into_iter().map(Some).chain([None]) {
                let (socket, _) = read_request(&listener);
                upstream(socket, n, step, "done");
                n += 1;
            }
        }
    });
    let policy = |mode| {
        store
            .change_policy(key.0, key.1, PolicyChange::PermissionMode(mode))
            .unwrap()
    };
    policy(Permission::BypassPermissions);
    let runtime = Runtimes::default();
    runtime.configure(Some(environment::Program::fixture(&tools)));
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    wait(&runtime, key, Status::Idle);
    let submit = |text: &str| {
        let target = fifo::target(&runtime, &store, key);
        let input = fifo::input(&store, target, text);
        let receipt = runtime.submit_text(&store, input).unwrap();
        receipt.execution.unwrap()
    };
    let succeeded = |e: &Output| {
        matches!(
            e,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        )
    };
    let owner = submit("full access");
    let packets = until(&runtime, owner, |e| {
        matches!(e, Output::Permission { .. } | Output::Terminal { .. })
    })
    .await;
    assert!(succeeded(&packets.last().unwrap().event), "{packets:?}");
    let failed = packets
        .iter()
        .any(|p| matches!(p.event, Output::ToolResult { failed: true, .. }));
    assert!(!failed, "{packets:?}");
    assert!(!trash.join("old.txt").exists());
    for path in &files {
        assert_eq!(fs::read_to_string(path).unwrap(), PLAN, "{path:?}");
    }
    let changes = store.file_changes(key.0).unwrap();
    assert_eq!(changes.len(), 1);
    wait(&runtime, key, Status::Idle);

    fs::write(trash.join("kept.txt"), "kept").unwrap();
    policy(Permission::AcceptEdits);
    let owner = submit("restricted");
    let mut asked = Vec::new();
    loop {
        let known = asked.len();
        let packets = until(&runtime, owner, |e| match e {
            Output::Permission { request_id, .. } => !asked[..known].contains(request_id),
            e => matches!(e, Output::Terminal { .. }),
        })
        .await;
        let last = packets.last().unwrap();
        let Output::Permission { request_id, .. } = &last.event else {
            assert!(succeeded(&last.event), "{packets:?}");
            break;
        };
        runtime
            .answer_confirmed(owner, request_id, ControlDecision::Deny)
            .await
            .unwrap();
        asked.push(request_id.clone());
    }
    assert_eq!(asked.len(), 2);
    assert!(trash.join("kept.txt").exists() && !restricted.exists());
    model.join().unwrap();
    runtime.shutdown();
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
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let listener = setup_route(&store);
    let worker = thread::spawn(move || {
        for i in 0..4 {
            let (mut socket, body) = read_route(&listener, "responses");
            assert!(
                body["input"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .rfind(|item| item["role"] != "developer")
                    .unwrap()
                    .to_string()
                    .contains(&format!("failure-{i}"))
            );
            match i {
                0 => response(&mut socket,json!([{"type":"function_call","name":"NotDeclared","call_id":"call_0","arguments":"{}"}])),
                1 => response(&mut socket,json!([{"type":"function_call","name":"Write","call_id":"call_1","arguments":"{broken"}])),
                2 => socket.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 15\r\nConnection: close\r\n\r\nPRIVATE_FIXTURE").unwrap(),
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
        let expected = if i == 3 {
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
        let first = body["input"].as_array().unwrap();
        let session = body["metadata"]["session_id"].as_str().unwrap();
        assert!(Uuid::parse_str(session).is_ok());
        assert!(body["user"] == json!({"session_id":session}).to_string());
        assert!(body["metadata"]["user_id"] == body["user"]);
        assert!(body.get("prompt_cache_key").is_none());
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
        let (mut next, follow_up) = read_route(&listener, "responses");
        for field in ["user", "metadata", "instructions", "tools"] {
            assert!(
                follow_up[field] == body[field],
                "changed {field} on tool result"
            );
        }
        let history = follow_up["input"].as_array().unwrap();
        assert!(
            history.starts_with(first),
            "changed the earlier model input"
        );
        assert!(follow_up.get("prompt_cache_key").is_none());
        assert!(
            history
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
