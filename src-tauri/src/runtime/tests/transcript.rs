//! A conversation goes on after a restart, however its last task ended.
use super::{controls::installed::upstream, streaming::read_request, *};
use crate::storage::{Permission, PolicyChange};

#[test]
fn only_a_readable_file_of_this_folder_and_task_counts() {
    use super::super::transcript::{readable, with_execution};
    let tmp = tempfile::tempdir().unwrap();
    let (profile, cwd) = (tmp.path(), Path::new("/work/site"));
    let folder = profile.join("projects/-work-site");
    fs::create_dir_all(&folder).unwrap();
    let [session, empty, elsewhere, task] = [(); 4].map(|()| Uuid::new_v4());
    let row = |cwd: &str| json!({"type":"user","uuid":task,"cwd":cwd}).to_string();
    let write =
        |id: Uuid, text: String| fs::write(folder.join(format!("{id}.jsonl")), text).unwrap();
    // The last line was cut off by a crash.
    write(
        session,
        format!(
            "{}\n{}\n{{\"type\":\"assi",
            json!({"type":"last-prompt"}),
            row("/work/site")
        ),
    );
    write(empty, format!("{}\n", json!({"type":"last-prompt"})));
    write(elsewhere, row("/work/other"));
    assert!(readable(profile, cwd, session));
    for other in [empty, elsewhere, Uuid::new_v4()] {
        assert!(!readable(profile, cwd, other));
    }
    assert_eq!(with_execution(profile, cwd, task), Some(session));
    assert_eq!(with_execution(profile, cwd, Uuid::new_v4()), None);
}

/// A completed local tool followed by a slow model response is still stoppable. Never
/// replay the stopped prompt, discard an already queued item, or wait for a second send.
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; isolated CLI, synthetic project and loopback only"]
async fn installed_cli_stop_advances_ordinary_queue() {
    use std::io::Write;
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let listener = toolbar::local(&store);
    let (ready, gate) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        for round in 0..2 {
            let n = round * 3;
            let (socket, _) = read_request(&listener);
            upstream(
                socket,
                n,
                Some(("Bash", json!({"command":"echo completed-tool"}))),
                "",
            );
            let (mut socket, body) = read_request(&listener);
            assert!(
                body["messages"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .to_string()
                    .contains("completed-tool")
            );
            if round == 0 {
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
                streaming::event(
                    &mut socket,
                    json!({"type":"message_start","message":{"id":"msg_partial","model":"fixture","role":"assistant","type":"message","content":[],"usage":{"input_tokens":13,"output_tokens":0},"stop_reason":null}}),
                );
                streaming::event(
                    &mut socket,
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                );
                streaming::event(
                    &mut socket,
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"unfinished"}}),
                );
            }
            ready.send(round).unwrap();
            let (next, body) = read_request(&listener);
            let last = body["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .to_string();
            assert!(last.contains(if round == 0 {
                "queued-follow-up"
            } else {
                "new-follow-up"
            }));
            upstream(next, n + 2, None, "follow-up completed");
        }
        listener.set_nonblocking(true).unwrap();
        listener
    });
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let runtime = Runtimes::default();
    runtime.configure(Some(environment::Program::fixture(&tools)));
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&runtime, &store, key);
    let pid = wait(&runtime, key, Status::Idle).pid;
    let submit = |text| {
        runtime
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
    };
    for round in 0..2 {
        let owner = submit("stop-this-request").execution.unwrap();
        assert_eq!(gate.recv_timeout(Duration::from_secs(20)).unwrap(), round);
        if round == 0 {
            streaming::until(
                &runtime,
                owner,
                |e| matches!(e,Output::Text{delta,..} if delta=="unfinished"),
            )
            .await;
            assert!(submit("queued-follow-up").execution.is_none());
        }
        let result = runtime.stop_execution(owner).await;
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert_eq!(
            result,
            Some(TurnOutcome::Cancelled),
            "round {round}, paused={:?}, head={}",
            q.paused,
            q.head.is_some()
        );
        assert_eq!(q.results[round * 2]["status"], "cancelled");
        assert!(q.paused.is_none());
        if round == 1 {
            assert!(q.items.is_empty());
            assert!(submit("new-follow-up").execution.is_some());
        }
        let done = fifo::saved(&store, target, |q| q.results.len() == round * 2 + 2);
        assert!(done.items.is_empty() && done.paused.is_none());
        assert_eq!(done.results[round * 2 + 1]["status"], "succeeded");
        assert_eq!(wait(&runtime, key, Status::Idle).pid, pid);
    }
    let listener = worker.join().unwrap();
    assert!(listener.accept().is_err());
    assert!(runtime.shutdown());
}

/// Every restart is a new app run over the same saved data, with a real CLI.
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set, which is copied; loopback only"]
async fn installed_cli_goes_on_after_failed_interrupted_and_lost_tasks() {
    resume_scenario(false).await;
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set, which is copied; loopback only"]
async fn installed_cli_force_continue() {
    resume_scenario(true).await;
}

async fn resume_scenario(force: bool) {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let listener = toolbar::local(&store);
    let (send, bodies) = std::sync::mpsc::channel();
    let model = thread::spawn(move || {
        let command = |text: &str| Some(("Bash", json!({"command":text})));
        let count = if force { 4 } else { 7 };
        for n in 0..count {
            let (mut socket, body) = read_request(&listener);
            send.send(body).unwrap();
            match n {
                0 => upstream(socket, n, command("echo first-output"), ""),
                1 => {
                    use std::io::Write;
                    let head = b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    socket.write_all(head).unwrap();
                }
                2 => upstream(socket, n, command("touch started && sleep 60"), ""),
                _ => upstream(socket, n, None, "fine"),
            }
        }
    });
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let open = || {
        let runtime = Runtimes::default();
        runtime.configure(Some(environment::Program::fixture(&tools)));
        runtime.open(&store, &store.recover_open().unwrap(), key.0);
        let state = wait(&runtime, key, Status::Idle);
        (runtime, state)
    };
    let submit = |runtime: &Runtimes, text: &str| {
        let target = fifo::target(runtime, &store, key);
        let input = fifo::input(&store, target, text);
        let receipt = runtime.submit_text(&store, input).unwrap();
        receipt.execution
    };
    let next = || bodies.recv_timeout(Duration::from_secs(15)).unwrap();
    let ended = async |runtime: &Runtimes, owner| {
        let packets =
            streaming::until(runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        let Output::Terminal { outcome } = packets.last().unwrap().event else {
            unreachable!()
        };
        outcome
    };
    // Every tool call in the request has its result right after it, as Anthropic requires.
    let valid = |body: &Value| {
        let rows = body["messages"].as_array().unwrap();
        for (n, row) in rows.iter().enumerate() {
            for part in row["content"].as_array().into_iter().flatten() {
                if part["type"] == "tool_use" {
                    let results = rows[n + 1]["content"].as_array().unwrap();
                    assert!(
                        results.iter().any(|r| r["tool_use_id"] == part["id"]),
                        "{body}"
                    );
                }
            }
        }
    };
    let session = || {
        let queue = store.session(key.0, key.1).unwrap().queue().unwrap();
        queue.continuation.map(|c| c.session)
    };

    // Skip the task without a known result, as the user does, and keep the queue going.
    let review = |runtime: &Runtimes| {
        let target = fifo::target(runtime, &store, key);
        let queue = fifo::saved(&store, target, |_| true);
        assert_eq!(queue.items[0]["state"], "unknown");
        let action = QueueAction::Review {
            version: queue.version,
            execution_id: serde_json::from_value(queue.items[0]["executionId"].clone()).unwrap(),
            keep_paused: false,
        };
        runtime.change_queue(&store, target, action).unwrap();
    };

    // The very first task ran a command, then lost its model.
    let (runtime, _) = open();
    let owner = submit(&runtime, "first-prompt");
    assert_eq!(ended(&runtime, owner.unwrap()).await, TurnOutcome::Unknown);
    next();
    next();
    let first = session().unwrap();
    let broken = owner.unwrap();
    if !force {
        runtime.shutdown();
    }

    // The button continues on the existing CLI; the legacy case starts a new process.
    let (runtime, state) = if force {
        let state = wait(&runtime, key, Status::Idle);
        (runtime, state)
    } else {
        open()
    };
    assert!(!state.context_lost);
    if force {
        let target = fifo::target(&runtime, &store, key);
        let held = fifo::saved(&store, target, |_| true);
        let action = || QueueAction::ForceContinue {
            version: held.version,
            item_id: held.head.unwrap(),
            revision: held.items[0]["revision"].as_u64().unwrap(),
            execution_id: broken.execution_id,
            language: FollowUpLanguage::En,
        };
        runtime.change_queue(&store, target, action()).unwrap();
        assert!(runtime.change_queue(&store, target, action()).is_err());
    } else {
        review(&runtime);
        submit(&runtime, "second-prompt");
    }
    let body = next();
    if force {
        let messages = &body["messages"];
        let last = messages.as_array().unwrap().last().unwrap();
        assert_eq!(last["role"], "user");
        assert_eq!(messages.to_string().matches("first-prompt").count(), 1);
        assert_eq!(last["content"].to_string().matches("Continue").count(), 1);
        assert!(!last["content"].to_string().contains("继续"));
    }
    assert!(body.to_string().contains("first-prompt") && body.to_string().contains("first-output"));
    valid(&body);
    let end = Instant::now() + Duration::from_secs(10);
    while !p.path.join("started").exists() {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(20));
    }
    // Starting a tool is not evidence that the CLI has flushed its JSONL file.
    // Interrupt after this exact user message is durable, not on an arbitrary timer.
    let queue = store.session(key.0, key.1).unwrap().queue().unwrap();
    let execution = super::super::transcript::latest_execution(&queue).unwrap();
    let folder = profile(&store, key);
    while super::super::transcript::with_execution(&folder, &p.path, execution) != Some(first) {
        assert!(Instant::now() < end, "CLI did not save the active message");
        thread::sleep(Duration::from_millis(20));
    }
    runtime.shutdown();
    assert_eq!(session(), Some(first));

    // Data of an older version: the session is found again by the ID of the last task.
    let edit = |change: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let path = profile(&store, key).parent().unwrap().join("queue.json");
        let mut row: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        change(row.as_object_mut().unwrap());
        fs::write(&path, row.to_string()).unwrap();
    };
    // The legacy case predates durable continuations. The button always writes one.
    if !force {
        edit(&|row| assert!(row.remove("continuation").is_some()));
    }
    let (runtime, state) = open();
    assert!(!state.context_lost);
    // Nothing was sent again by the start itself.
    assert!(bodies.recv_timeout(Duration::from_millis(500)).is_err());
    review(&runtime);
    let owner = submit(&runtime, "third-prompt");
    let body = next();
    let text = body.to_string();
    for part in [
        "first-prompt",
        "first-output",
        if force { "Continue" } else { "second-prompt" },
        "third-prompt",
    ] {
        assert!(text.contains(part), "missing fixture marker: {part}");
    }
    valid(&body);
    assert_eq!(
        ended(&runtime, owner.unwrap()).await,
        TurnOutcome::Succeeded
    );
    assert_eq!(session(), Some(first));
    wait(&runtime, key, Status::Idle);
    runtime.shutdown();
    if force {
        model.join().unwrap();
        return;
    }

    // The file is gone: say so, start anew and go on from there next time.
    let mut removed = 0;
    for folder in fs::read_dir(profile(&store, key).join("projects")).unwrap() {
        let file = folder.unwrap().path().join(format!("{first}.jsonl"));
        removed += usize::from(fs::remove_file(file).is_ok());
    }
    assert_eq!(removed, 1);
    let (runtime, state) = open();
    assert!(state.context_lost && state.context_tokens.is_none());
    let owner = submit(&runtime, "fourth-prompt");
    assert!(!next().to_string().contains("first-prompt"));
    assert_eq!(
        ended(&runtime, owner.unwrap()).await,
        TurnOutcome::Succeeded
    );
    assert!(!wait(&runtime, key, Status::Idle).context_lost);
    assert_ne!(session(), Some(first));
    runtime.shutdown();
    let (runtime, state) = open();
    assert!(!state.context_lost);
    let owner = submit(&runtime, "fifth-prompt");
    assert!(next().to_string().contains("fourth-prompt"));
    assert_eq!(
        ended(&runtime, owner.unwrap()).await,
        TurnOutcome::Succeeded
    );

    // A reset still starts from nothing.
    wait(&runtime, key, Status::Idle);
    let target = fifo::target(&runtime, &store, key);
    let version = fifo::saved(&store, target, |_| true).version;
    let mut startup = store.recover_open().unwrap();
    runtime
        .reset_context(&store, &mut startup, target, version)
        .unwrap();
    assert!(!wait(&runtime, key, Status::Idle).context_lost);
    submit(&runtime, "sixth-prompt");
    let text = next().to_string();
    assert!(text.contains("sixth-prompt") && !text.contains("fifth-prompt"));
    model.join().unwrap();
    runtime.shutdown();
}
