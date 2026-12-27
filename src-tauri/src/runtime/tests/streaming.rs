//! The same admission, streams and interrupt code is used for synthetic children and the installed CLI.
use super::*;
use crate::storage::{Protocol, ProviderEdit};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

pub(super) mod compaction;
#[cfg(unix)]
mod default_tools;
mod relay_write;
mod request_trace;

/// Bind the execution handle before a quick child can emit a terminal frame.
fn submit(runtime: &Runtimes, store: &Store, key: Key, text: &str) -> Execution {
    let state = wait(runtime, key, Status::Idle);
    let execution_id = claim(store, key, text);
    assert!(runtime.accept_claim(store, key, state.generation, execution_id));
    Execution {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        execution_id,
    }
}

/// Read an ordered, gap-free projection, waiting for a specific event rather than sleeping for model output.
pub(super) async fn until(
    runtime: &Runtimes,
    owner: Execution,
    check: impl Fn(&Output) -> bool,
) -> Vec<Arc<Packet>> {
    let (mut history, mut events) = runtime.observe(owner).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while !history.iter().any(|packet| check(&packet.event)) {
        assert!(
            !history
                .iter()
                .any(|p| matches!(p.event, Output::Terminal { .. })),
            "unexpected terminal: {history:?}"
        );
        history.push(
            tokio::time::timeout_at(deadline, events.recv())
                .await
                .expect("CLI event timed out")
                .unwrap(),
        );
    }
    for (i, packet) in history.iter().enumerate() {
        assert_eq!(packet.owner, owner);
        assert_eq!(packet.sequence, i as u64 + 1);
    }
    history
}

/// Reconstruct text alone: aggregate assistant and result frames must not repeat a streamed prefix.
fn visible(events: &[Arc<Packet>]) -> String {
    events
        .iter()
        .filter_map(|p| match &p.event {
            Output::Text { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect()
}

/// Exercise tool fragments, two different control replies, usage, boundary and duplicated terminal via OS pipes.
#[tokio::test]
async fn events_and_original_controls() {
    let (_dir, store, [p, _], startup) = setup();
    let runtime = controlled(fixture, 5);
    runtime.open(&store, &startup, p.project_id);
    let owner = submit(
        &runtime,
        &store,
        (p.project_id, Area::Main),
        "stream-controls",
    );
    let first = until(&runtime, owner, |e| matches!(e, Output::Question { .. })).await;
    assert_eq!(visible(&first), "一二");
    assert!(
        first
            .iter()
            .any(|p| matches!(&p.event,Output::Thinking{delta,..} if delta=="分析"))
    );
    assert!(
        first.iter().any(
            |p| matches!(&p.event,Output::Tool{input:Some(input),..} if input["path"]=="sample")
        )
    );
    assert!(
        first
            .iter()
            .any(|p| matches!(&p.event,Output::ToolResult{id,failed:false,..} if id=="t1"))
    );
    assert!(
        !first
            .iter()
            .any(|p| matches!(p.event, Output::Terminal { .. }))
    );
    let answer = || ControlDecision::Answer {
        answers: HashMap::from([("选择".into(), "蓝色".into())]),
    };
    assert!(!runtime.answer_execution(
        Execution {
            generation: owner.generation + 1,
            ..owner
        },
        "question-1",
        answer()
    ));
    assert!(!runtime.answer_execution(owner, "question-1", ControlDecision::Allow));
    assert!(runtime.answer_execution(owner, "question-1", answer()));
    assert!(!runtime.answer_execution(owner, "question-1", answer()));
    until(&runtime, owner, |e| matches!(e, Output::Permission { .. })).await;
    assert!(!runtime.answer_execution(owner, "wrong", ControlDecision::Allow));
    assert!(runtime.answer_execution(owner, "access-1", ControlDecision::Deny));
    let events = until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
    assert_eq!(visible(&events), "一二三");
    assert!(events.iter().any(|p| matches!(
        p.event,
        Output::Usage {
            input: Some(11),
            output: Some(4),
            cached: Some(2),
            ..
        }
    )));
    assert!(events.iter().any(|p| matches!(p.event, Output::Compacting)));
    assert!(events.iter().any(|p| matches!(
        p.event,
        Output::Compacted {
            before: Some(90),
            after: Some(30)
        }
    )));
    assert!(matches!(
        events.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    runtime.persist_outcome(&store, owner).unwrap();
    runtime.persist_outcome(&store, owner).unwrap();
    assert_eq!(
        store
            .session(p.project_id, Area::Main)
            .unwrap()
            .queue()
            .unwrap()
            .results
            .len(),
        1
    );
    let new = submit(&runtime, &store, (p.project_id, Area::Main), "hold");
    assert_eq!(runtime.stop_execution(owner).await, None);
    assert!(!runtime.answer_execution(owner, "access-1", ControlDecision::Allow));
    assert_eq!(
        runtime.stop_execution(new).await,
        Some(TurnOutcome::Cancelled)
    );
}

/// An ACK, broken pipe, or tool result alone is never terminal proof. Natural completion wins a racing stop.
#[tokio::test]
async fn terminal_evidence_and_no_resend() {
    for (text, outcome) in [
        ("exit", TurnOutcome::Unknown),
        ("tool-exit", TurnOutcome::Unknown),
        ("ack-only", TurnOutcome::Unknown),
        ("disconnect", TurnOutcome::Unknown),
        ("error", TurnOutcome::Failed),
        ("finish", TurnOutcome::Succeeded),
        ("hold", TurnOutcome::Cancelled),
    ] {
        let (_dir, store, [project, _], startup) = setup();
        let runtime = controlled(fixture, 2);
        let key = (project.project_id, Area::Main);
        runtime.open(&store, &startup, key.0);
        let owner = submit(&runtime, &store, key, text);
        if !text.ends_with("exit") {
            let (first, second) =
                tokio::join!(runtime.stop_execution(owner), runtime.stop_execution(owner));
            assert_eq!((first, second), (Some(outcome), Some(outcome)), "{text}");
        }
        let packets = until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(packets.last().unwrap().event,Output::Terminal{outcome:x} if x==outcome));
        runtime.persist_outcome(&store, owner).unwrap();
        let queue = store.session(key.0, key.1).unwrap().queue().unwrap();
        if outcome == TurnOutcome::Unknown {
            assert_eq!(queue.items[0]["state"], "unknown");
            assert!(queue.results.is_empty());
            assert_eq!(
                runtime
                    .retry(&store, &startup, key.0, key.1, owner.generation)
                    .unwrap()
                    .generation,
                owner.generation
            );
        } else {
            assert_eq!(queue.results[0]["status"], outcome.name());
        }
        assert!(!runtime.accept_claim(&store, key, owner.generation, owner.execution_id));
        assert_eq!(
            fs::read_to_string(profile(&store, key).join("received.jsonl"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        println!("{text}: {outcome:?}, one input");
    }
}

/// Read one complete POST from the production relay. Assert that no private CLI key was forwarded.
pub(super) fn read_request(listener: &TcpListener) -> (TcpStream, Value) {
    read_route(listener, "messages")
}

pub(super) fn read_route(listener: &TcpListener, route: &str) -> (TcpStream, Value) {
    let (socket, peer) = listener.accept().unwrap();
    assert!(peer.ip().is_loopback());
    read_post(socket, route)
}

fn read_post(socket: TcpStream, route: &str) -> (TcpStream, Value) {
    let (socket, body, _) = read_post_and_session(socket, route);
    (socket, body)
}

/// Chat Completions carries its automatic routing identity only in the HTTP headers.
fn read_post_and_session(socket: TcpStream, route: &str) -> (TcpStream, Value, Option<Uuid>) {
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(12)))
        .unwrap();
    let mut reader = BufReader::new(&socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, format!("POST /v1/{route} HTTP/1.1\r\n"));
    let mut size = 0;
    let mut agents = vec![];
    let mut session_ids = vec![];
    let mut app_versions = vec![];
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        let header = line.to_ascii_lowercase();
        assert!(!header.starts_with("x-api-key:") && !header.starts_with("authorization:"));
        if route == "responses" {
            assert!(!header.starts_with("anthropic-") && !header.starts_with("x-claude-code-"));
            if let Some(agent) = header.strip_prefix("user-agent:") {
                agents.push(agent.trim().to_owned());
            }
        }
        if let Some(value) = header.strip_prefix("x-session-id:") {
            session_ids.push(value.trim().to_owned());
        }
        if let Some(value) = header.strip_prefix("x-zcode-app-version:") {
            app_versions.push(value.trim().to_owned());
        }
        if let Some(value) = header.strip_prefix("content-length: ") {
            size = value.trim().parse().unwrap();
        }
    }
    assert!((1..8 * 1024 * 1024).contains(&size));
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).unwrap();
    if route == "responses" {
        assert!(bytes.starts_with(br#"{"model":"fixture","input":"#));
        assert_eq!(agents.len(), 1);
        assert!(agents[0].ends_with(concat!("zonecode/", env!("CARGO_PKG_VERSION"))));
    }
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let session = match session_ids.as_slice() {
        [] => {
            assert!(app_versions.is_empty());
            None
        }
        [id] => {
            assert!(matches!(route, "responses" | "chat/completions"));
            assert_eq!(app_versions, [env!("CARGO_PKG_VERSION")]);
            let id = Uuid::parse_str(id).unwrap();
            assert!(!id.is_nil());
            Some(id)
        }
        _ => panic!("duplicate session header"),
    };
    if route == "responses" {
        assert_eq!(
            session_ids.first().map(String::as_str),
            body["metadata"]["session_id"].as_str()
        );
    } else if route == "chat/completions" {
        assert!(body.get("metadata").is_none() && body.get("user").is_none());
    }
    assert_eq!(body["model"], "fixture");
    assert_eq!(body["stream"], true);
    (socket, body, session)
}

/// At the upstream socket the entire native prefix must precede one desktop
/// instruction bound to the same model already checked by read_post.
fn assert_chat_identity(value: &Value, prefix: &str) {
    let rule = value.as_str().unwrap().strip_prefix(prefix).unwrap();
    assert!(rule.starts_with("[ZoneCode identity]\n"));
    assert_eq!(rule.matches("[ZoneCode identity]").count(), 1);
    assert!(rule.contains("ZoneCode desktop app") && rule.contains("Claude Code CLI"));
    assert!(rule.contains(concat!("ZoneCode ", env!("CARGO_PKG_VERSION"))));
    assert_eq!(rule.matches("[ZoneCode project data]").count(), 1);
    assert!(rule.ends_with("Configured model ID: \"fixture\""));
}

/// The short instructions must not hide a changing prefix in input[0].
fn developer_text(item: &Value) -> &Value {
    assert_eq!(item["role"], "developer");
    assert_eq!(item["content"].as_array().unwrap().len(), 1);
    assert_eq!(item["content"][0]["type"], "input_text");
    &item["content"][0]["text"]
}

/// Emit a single valid provider event and flush, so the client cannot wait for an aggregate reply.
pub(super) fn event(socket: &mut TcpStream, value: Value) {
    write!(
        socket,
        "event: {}\ndata: {value}\n\n",
        value["type"].as_str().unwrap()
    )
    .unwrap();
    socket.flush().unwrap();
}

/// Exercise the real CLI-to-Responses path twice. The upstream usage is a synthetic receipt,
/// not a claim that any production service has cached the conversation.
#[tokio::test]
#[ignore = "requires private CLI fixtures; uses only a loopback Responses endpoint"]
async fn installed_responses_cache() {
    use crate::storage::{CatalogAction, ModelSettings};
    let (_dir, store, [project, _], _) = setup();
    let key = (project.project_id, Area::Main);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    let rows = store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                protocol: Protocol::V1Response,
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
                    explicit_cache: true,
                    max_tokens: 2048,
                    ..Default::default()
                },
            },
        )
        .unwrap();
    let worker = thread::spawn(move || {
        let mut previous = None;
        for cached in [0, 70] {
            let (mut socket, mut body) = read_route(&listener, "responses");
            assert_eq!(body["instructions"], "Follow the developer instructions.");
            let instructions = developer_text(&body["input"][0]).as_str().unwrap();
            assert!(instructions.contains("[ZoneCode identity]"));
            assert_eq!(instructions.matches("[ZoneCode identity]").count(), 1);
            assert!(instructions.ends_with("Configured model ID: \"fixture\""));
            assert!(
                body["prompt_cache_key"]
                    .as_str()
                    .is_some_and(|s| Uuid::parse_str(s).is_ok())
            );
            assert_eq!(
                body["prompt_cache_options"],
                json!({"mode":"explicit","ttl":"30m"})
            );
            assert_eq!(body["max_output_tokens"], 2048);
            assert!(body["metadata"]["session_id"] == body["prompt_cache_key"]);
            assert!(body["user"] == json!({"session_id":body["prompt_cache_key"]}).to_string());
            assert!(body["metadata"]["user_id"] == body["user"]);
            let prefix = (
                body["prompt_cache_key"].take(),
                body["instructions"].take(),
                body["input"][0].take(),
                body["tools"].take(),
            );
            if let Some(first) = &previous {
                assert!(first == &prefix, "Responses prefix or session changed");
            }
            previous = Some(prefix);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
            event(
                &mut socket,
                json!({"type":"response.reasoning_summary_text.delta","delta":"summary"}),
            );
            event(
                &mut socket,
                json!({"type":"response.output_text.delta","delta":"OK"}),
            );
            event(
                &mut socket,
                json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"reasoning","summary":[{"type":"summary_text","text":"summary"}]},{"type":"message","content":[{"type":"output_text","text":"OK"}]}],"usage":{"input_tokens":100,"input_tokens_details":{"cached_tokens":cached},"cache_write_tokens":10,"output_tokens":4}}}),
            );
        }
    });
    let runtime = Runtimes::default();
    runtime.configure(environment::stage_fixture(&store).unwrap().program);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let state = wait(&runtime, key, Status::Idle);
    assert!(state.execution_ready);
    let target = fifo::target(&runtime, &store, key);
    for (text, cached) in [("first-local-message", 0), ("second-local-message", 70)] {
        let run = runtime
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap();
        let events = until(&runtime, run, |event| {
            matches!(event, Output::Terminal { .. })
        })
        .await;
        assert_eq!(
            wait(&runtime, key, Status::Idle).outcome,
            Some(TurnOutcome::Succeeded)
        );
        assert_eq!(visible(&events), "OK");
        assert!(events.iter().any(|p| {
            matches!(&p.event, Output::Thinking{delta,..} if delta=="summary")
                && p.activity
                    .is_some_and(|a| a.owner == run && a.activity_seq == 1)
        }));
        assert_eq!(events.last().unwrap().activity.unwrap().activity_seq, 2);
        assert_eq!(
            events
                .iter()
                .filter(|p| matches!(&p.event,Output::Thinking{delta,..} if delta=="summary"))
                .count(),
            1
        );
        let usage = events.iter().rev().find_map(|p| match p.event {
            Output::Usage {
                input,
                cached,
                cache_write,
                ..
            } => Some((input, cached, cache_write)),
            _ => None,
        });
        assert_eq!(usage, Some((Some(90 - cached), Some(cached), Some(10))));
        let final_parts = events
            .iter()
            .find_map(|p| match &p.event {
                Output::FinalParts { segments } => Some(segments),
                _ => None,
            })
            .expect("a confirmed single-request answer");
        assert_eq!(final_parts.len(), 1);
        let rows = store.history(key.0, key.1).unwrap();
        let reply = rows
            .iter()
            .find(|row| row.id == format!("cli-reply-{}", run.execution_id))
            .unwrap();
        let trace = reply
            .request_trace
            .as_ref()
            .expect("durable answer evidence");
        assert_eq!(&trace.final_segments, final_parts);
        assert_eq!(trace.requests.len(), 1);
        assert_eq!(trace.requests[0].usage, reply.usage);
        assert_eq!(trace.spans[0].text, "OK");
        assert_eq!(
            reply.usage,
            Some(crate::providers::Usage {
                input: Some(90 - cached),
                output: Some(4),
                cached: Some(cached),
                cache_write: Some(10),
            })
        );
        assert!(
            rows.iter()
                .all(|m| m.role == "assistant" || m.usage.is_none())
        );
    }
    worker.join().unwrap();
    runtime.shutdown();
}

/// Launch the installed binary with isolated profiles through the real launcher and a local synthetic model.
#[tokio::test]
#[ignore = "requires an installed Claude Code CLI; contacts only an ephemeral loopback fixture"]
async fn installed_stream_and_interrupt() {
    let (_dir, store, [project, _], _) = setup();
    let key = (project.project_id, Area::Main);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                protocol: Protocol::Anthropic,
                models: row.models,
                base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    let (go, gate) = mpsc::channel();
    let worker = thread::spawn(move || {
        // Compare the prefix at the upstream socket. Never log raw CLI context or tools.
        let mut first_prefix = None;
        for n in 0..2 {
            let (mut socket, mut body) = read_request(&listener);
            let system = body["system"].as_array().unwrap();
            assert_chat_identity(&system.last().unwrap()["text"], "");
            let ephemeral = |part: &Value| part["cache_control"]["type"] == "ephemeral";
            assert!(system.iter().any(ephemeral), "system cache hint lost");
            assert!(
                body["messages"].as_array().unwrap().iter().any(|row| {
                    row["content"]
                        .as_array()
                        .is_some_and(|parts| parts.iter().any(ephemeral))
                }),
                "message cache hint lost"
            );
            let prefix = (body["tools"].take(), body["system"].take());
            if let Some(first) = &first_prefix {
                assert!(
                    first == &prefix,
                    "CLI tools or system prefix changed between turns"
                );
            } else {
                first_prefix = Some(prefix);
            }
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
            event(
                &mut socket,
                json!({"type":"message_start","message":{"id":format!("msg_{n}"),"model":"fixture","role":"assistant","type":"message","content":[],"usage":{"input_tokens":13,"output_tokens":0},"stop_reason":null}}),
            );
            event(
                &mut socket,
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            );
            event(
                &mut socket,
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"第一段"}}),
            );
            if n == 1 {
                let mut b = [0];
                let result = socket.read(&mut b);
                assert!(
                    matches!(result, Ok(0))
                        || result.is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset)
                );
                break;
            }
            gate.recv_timeout(Duration::from_secs(12)).unwrap();
            event(
                &mut socket,
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"第二段"}}),
            );
            event(&mut socket, json!({"type":"content_block_stop","index":0}));
            event(
                &mut socket,
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":6}}),
            );
            event(&mut socket, json!({"type":"message_stop"}));
        }
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    });
    let runtime = Runtimes::default();
    let startup = store.recover_open().unwrap();
    let installation = environment::stage_fixture(&store).unwrap();
    println!(
        "private CLI {}; temporary profiles + loopback only",
        installation.tools[0].package.version
    );
    runtime.configure(installation.program);
    runtime.open(&store, &startup, key.0);
    let state = wait(&runtime, key, Status::Idle);
    let sibling = wait(&runtime, (key.0, Area::Parallel), Status::Idle);
    let provider = store.provider_rows().unwrap().remove(0);
    let input = |text: &str, id| TextSubmission {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .queue_id,
        submission_id: id,
        draft_revision: 1,
        revision: provider.revision,
        provider_id: provider.id,
        model_id: "fixture".into(),
        workflow: false,
        text: text.to_owned(),
        attachments: vec![],
    };
    let first_id = Uuid::new_v4();
    let owner = runtime
        .submit_text(&store, input("fixture-first", first_id))
        .unwrap()
        .execution
        .unwrap();
    assert_eq!(
        runtime
            .submit_text(&store, input("fixture-first", first_id))
            .unwrap()
            .execution,
        Some(owner)
    );
    let partial = until(&runtime, owner, |e| matches!(e, Output::Text { .. })).await;
    assert_eq!(visible(&partial), "第一段");
    assert!(
        partial
            .iter()
            .all(|p| !matches!(p.event, Output::Terminal { .. }))
    );
    go.send(()).unwrap();
    let packets = until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
    assert_eq!(visible(&packets), "第一段第二段");
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    assert_eq!(
        wait(&runtime, key, Status::Idle).outcome,
        Some(TurnOutcome::Succeeded)
    );
    assert_eq!(
        runtime
            .submit_text(&store, input("fixture-first", first_id))
            .unwrap()
            .execution,
        Some(owner)
    );
    let next = runtime
        .submit_text(&store, input("fixture-stop", Uuid::new_v4()))
        .unwrap()
        .execution
        .unwrap();
    until(&runtime, next, |e| matches!(e, Output::Text { .. })).await;
    assert_eq!(runtime.stop_execution(owner).await, None);
    assert_eq!(
        runtime.stop_execution(next).await,
        Some(TurnOutcome::Cancelled)
    );
    assert_eq!(
        wait(&runtime, key, Status::Idle).outcome,
        Some(TurnOutcome::Cancelled)
    );
    let saved = store.history(key.0, key.1).unwrap();
    assert!(
        saved
            .iter()
            .any(|m| m.role == "assistant" && m.segments.iter().any(|s| s.text == "第一段第二段"))
    );
    assert!(saved.iter().any(|m| m.outcome == Some("cancelled")));
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(q.results.len(), 2);
    assert_eq!(q.results[1]["status"], "cancelled");
    assert_eq!(wait(&runtime, key, Status::Idle).pid, state.pid);
    assert_eq!(
        wait(&runtime, (key.0, Area::Parallel), Status::Idle).pid,
        sibling.pid
    );
    worker.join().unwrap();
    // The upstream listener has closed. A real local command must not become another model request.
    let cost = input("/cost", Uuid::new_v4());
    let written = runtime
        .submit_confirmed(&store, cost.clone())
        .await
        .unwrap();
    assert_eq!(written.kind, ReceiptKind::Written);
    let packets = until(&runtime, written.execution.unwrap(), |e| {
        matches!(e, Output::Terminal { .. })
    })
    .await;
    let shown = visible(&packets);
    assert!(shown.contains(" cost"), "{shown}");
    assert_eq!(
        wait(&runtime, key, Status::Idle).outcome,
        Some(TurnOutcome::Succeeded)
    );
    assert_eq!(
        runtime.submit_confirmed(&store, cost).await.unwrap(),
        written
    );
    assert_eq!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .results
            .len(),
        3
    );
    println!(
        "native /cost: written, Total cost, succeeded; repeated ID returned the original receipt"
    );
    runtime.shutdown();
    assert!(runtime.states().is_empty());
    println!(
        "main {:?}, parallel {:?}; first delta before release, two deltas, succeeded; stale stop rejected, original interrupt confirmed, upstream closed; requests=2; live=0",
        state.pid, sibling.pid
    );
}
