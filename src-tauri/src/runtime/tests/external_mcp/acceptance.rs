//! The whole path at once: real CLI, private Node.js, a scripted model on loopback and a
//! service that keeps its own books. Only those books decide how often something was sent.
use super::*;
use crate::storage::Protocol;
use std::{
    io::Write,
    net::TcpStream,
    sync::mpsc::{Receiver, Sender, channel},
};
use streaming::{event, read_route};

/// Text, or a call of the saved tool with this key.
enum Reply {
    Text(&'static str),
    Call(&'static str),
    /// Any of our tools with any arguments.
    Use(&'static str, Value),
    /// The host's own workflow tools.
    Flow(&'static str, Value),
}

fn answer(mut socket: TcpStream, protocol: Protocol, n: usize, reply: &Reply) {
    if protocol == Protocol::Anthropic {
        let name = format!("{}db__read_note", crate::mcp::PREFIX);
        return match reply {
            Reply::Text(text) => upstream(socket, n, None, text),
            Reply::Call(key) => upstream(socket, n, Some((&name, json!({ "key": key }))), ""),
            Reply::Use(tool, input) | Reply::Flow(tool, input) => {
                let ours = matches!(reply, Reply::Use(..));
                let prefix = if ours {
                    crate::mcp::PREFIX
                } else {
                    task_mcp::PREFIX
                };
                let name = format!("{prefix}{tool}");
                upstream(socket, n, Some((&name, input.clone())), "");
            }
        };
    }
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let id = format!("call_{n}");
    let name = format!("{}db__read_note", crate::mcp::PREFIX);
    let (name, input) = match reply {
        Reply::Use(tool, input) => (format!("{}{tool}", crate::mcp::PREFIX), input.clone()),
        Reply::Call(key) => (name, json!({ "key": key })),
        Reply::Text(_) | Reply::Flow(..) => (name, Value::Null),
    };
    if protocol == Protocol::OpenaiCompatible {
        let choice = match reply {
            Reply::Text(text) => json!({"delta":{"content":text},"finish_reason":"stop"}),
            _ => json!({"delta":{"tool_calls":[{"index":0,"id":id,"type":"function",
                "function":{"name":name,"arguments":input.to_string()}}]},
                "finish_reason":"tool_calls"}),
        };
        let chunk = json!({"choices":[{"index":0,"delta":choice["delta"],
            "finish_reason":choice["finish_reason"]}]});
        let usage = json!({"choices":[],"usage":{"prompt_tokens":9,"completion_tokens":3,"total_tokens":12}});
        write!(socket, "data: {chunk}\n\ndata: {usage}\n\ndata: [DONE]\n\n").unwrap();
        return;
    }
    let output = match reply {
        Reply::Text(text) => {
            event(
                &mut socket,
                json!({"type":"response.output_text.delta","delta":text}),
            );
            json!([{"type":"message","content":[{"type":"output_text","text":text}]}])
        }
        _ => json!([{"type":"function_call","call_id":id,"name":name,
            "arguments":input.to_string()}]),
    };
    event(
        &mut socket,
        json!({"type":"response.completed","response":{"status":"completed","output":output,
            "usage":{"input_tokens":9,"output_tokens":3,"total_tokens":12}}}),
    );
}

struct Desk {
    tmp: tempfile::TempDir,
    store: Store,
    startup: Startup,
    root: PathBuf,
    project: Uuid,
    runtime: Runtimes,
    log: PathBuf,
    bodies: Receiver<Value>,
    replies: Sender<Reply>,
}

impl Desk {
    /// One saved service, which has therefore been started and stopped once already.
    async fn new(protocol: Protocol, mode: Permission) -> Self {
        Self::with(protocol, mode, 0).await
    }

    async fn with(protocol: Protocol, mode: Permission, extra: usize) -> Self {
        let (tmp, store, [p, _], _) = setup();
        let project = p.project_id;
        assert_eq!(store.unlock_vault(false), "ready");
        for area in [Area::Main, Area::Parallel] {
            store
                .change_policy(project, area, PolicyChange::PermissionMode(mode))
                .unwrap();
        }
        let listener = toolbar::local_with(&store, protocol);
        let mut runtime = isolated_runtime(&store);
        runtime.external = true;
        let log = tmp.path().join("calls");
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fixtures/mcp-stdio.mjs"
        );
        let program = runtime.program().unwrap();
        save_service(
            &store,
            project,
            program,
            json!([script, log, extra.to_string()]),
        )
        .await;
        let (send, bodies) = channel();
        let (replies, script) = channel::<Reply>();
        // Ends with the test: the next request or reply finds its channel closed.
        thread::spawn(move || {
            let route = match protocol {
                Protocol::Anthropic => "messages",
                Protocol::OpenaiCompatible => "chat/completions",
                Protocol::V1Response => "responses",
            };
            for n in 0.. {
                let (socket, body) = read_route(&listener, route);
                if send.send(body).is_err() {
                    return;
                }
                let Ok(reply) = script.recv() else { return };
                answer(socket, protocol, n, &reply);
            }
        });
        let startup = store.recover_open().unwrap();
        runtime.open(&store, &startup, project);
        let desk = Self {
            root: p.path.clone(),
            tmp,
            store,
            startup,
            project,
            runtime,
            log,
            bodies,
            replies,
        };
        assert_eq!(desk.books(), (1, 0));
        desk
    }

    /// Processes started and requests received, as the service wrote them down.
    fn books(&self) -> (usize, usize) {
        let starts = lines_of(&self.tmp.path().join("calls.starts"));
        (starts, lines(&self.log).len())
    }

    fn submit(&self, area: Area, text: &str) -> Execution {
        let target = fifo::target(&self.runtime, &self.store, (self.project, area));
        let input = fifo::input(&self.store, target, text);
        let receipt = self.runtime.submit_text(&self.store, input).unwrap();
        receipt.execution.unwrap()
    }

    fn body(&self) -> Value {
        self.bodies.recv_timeout(Duration::from_secs(15)).unwrap()
    }

    fn reply(&self, reply: Reply) {
        self.replies.send(reply).unwrap();
    }

    /// Wait for the end of a turn. No third-party call may have asked for anything.
    async fn end(&self, run: Execution) -> TurnOutcome {
        let packets = until(&self.runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(
            !packets
                .iter()
                .any(|p| matches!(p.event, Output::Permission { .. } | Output::Question { .. }))
        );
        wait(&self.runtime, (self.project, run.chat_area), Status::Idle);
        let Output::Terminal { outcome } = packets.last().unwrap().event else {
            panic!()
        };
        outcome
    }

    async fn chat(&self, area: Area, text: &str) -> Value {
        let run = self.submit(area, text);
        let body = self.body();
        self.reply(Reply::Text("fine"));
        assert_eq!(self.end(run).await, TurnOutcome::Succeeded);
        body
    }

    /// One call and the request that carries its result.
    async fn call(&self, key: &'static str, between: impl FnOnce(&Self)) -> String {
        let run = self.submit(Area::Main, key);
        assert!(self.body().to_string().contains("db__read_note"));
        between(self);
        self.reply(Reply::Call(key));
        let body = self.body().to_string();
        self.reply(Reply::Text("done"));
        assert_eq!(self.end(run).await, TurnOutcome::Succeeded);
        body
    }

    fn switch(&self, on: bool) {
        let revision = service::load(&self.store, self.project).unwrap().1;
        service::set_state(
            &self.store,
            self.project,
            &revision,
            "db",
            on,
            vec![],
            vec![],
        )
        .unwrap();
        self.runtime.refresh_tools(&self.store, self.project);
    }

    fn alive(&self) -> bool {
        let starts = fs::read_to_string(self.tmp.path().join("calls.starts")).unwrap();
        starts.lines().any(|pid| {
            let probe = Command::new("/bin/kill")
                .args(["-0", pid])
                .stderr(std::process::Stdio::null())
                .status();
            probe.unwrap().success()
        })
    }
}

const TITLE: &str = "JS call 1: River walks";

/// Listing and plain chat start nothing. One call works, and the next message still knows it.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_every_protocol_calls_once_and_continues() {
    for (protocol, mode) in [
        (Protocol::Anthropic, Permission::AcceptEdits),
        (Protocol::OpenaiCompatible, Permission::BypassPermissions),
        (Protocol::V1Response, Permission::AcceptEdits),
    ] {
        let mut desk = Desk::new(protocol, mode).await;
        let body = desk.chat(Area::Main, "hello").await;
        // Listed to the model, but nothing was started for it.
        assert!(body["tools"].to_string().contains("db__read_note"));
        assert_eq!(desk.books(), (1, 0));
        assert!(desk.call("site", |_| {}).await.contains(TITLE));
        assert_eq!(desk.books(), (2, 1));
        let body = desk.chat(Area::Main, "what was it").await;
        assert!(body.to_string().contains(TITLE));
        assert_eq!((desk.books(), recorded(&desk.root)), ((2, 1), 0));
        // Kept for the next call, which needs no new process.
        assert!(desk.alive());
        let row = desk.runtime.tool_instances(desk.project).remove(0);
        assert_eq!((row.label.as_str(), row.area), ("db", Area::Main));
        assert!(row.idle.is_some() && row.memory.unwrap() > 1_000_000);
        assert!(desk.call("site", |_| {}).await.contains("JS call 2"));
        assert_eq!(desk.books(), (2, 2));

        // A reset conversation does not inherit it, nor does a closed project keep it.
        let key = (desk.project, Area::Main);
        let target = fifo::target(&desk.runtime, &desk.store, key);
        let version = fifo::saved(&desk.store, target, |_| true).version;
        desk.runtime
            .reset_context(&desk.store, &mut desk.startup, target, version)
            .unwrap();
        soon(|| !desk.alive());
        wait(&desk.runtime, key, Status::Idle);
        assert!(desk.call("site", |_| {}).await.contains(TITLE));
        assert_eq!((desk.books(), desk.alive()), ((3, 3), true));
        let kind = crate::storage::CloseKind::Close;
        let plan = desk
            .runtime
            .begin_close(&desk.store, desk.project, kind)
            .unwrap();
        desk.runtime
            .finish_close(
                &desk.store,
                &mut desk.startup,
                desk.project,
                plan.intent.token,
            )
            .unwrap();
        soon(|| !desk.alive());
        desk.runtime.shutdown();
    }
}

/// Both access modes: switched off, crashed, stuck, stopped, another area, and quitting.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_faults_send_at_most_once_without_a_dialog() {
    use crate::mcp::receipts::UNKNOWN;
    for mode in [Permission::AcceptEdits, Permission::BypassPermissions] {
        let desk = Desk::new(Protocol::Anthropic, mode).await;

        // Switched off between the request to the model and its answer.
        let body = desk.call("site", |desk| desk.switch(false)).await;
        assert!(body.contains("Not run."), "{body}");
        assert_eq!((desk.books(), recorded(&desk.root)), ((1, 0), 0));
        desk.switch(true);

        // The service ends after taking the request.
        let body = desk.call("crash", |_| {}).await;
        assert!(body.contains(UNKNOWN));
        assert_eq!((desk.books(), recorded(&desk.root)), ((2, 1), 1));

        // Stuck: the other area works, and the stop button does too.
        let stuck = desk.submit(Area::Main, "hold");
        desk.body();
        desk.reply(Reply::Call("hold"));
        soon(|| desk.books() == (3, 2));
        desk.chat(Area::Parallel, "meanwhile").await;
        let began = Instant::now();
        assert!(desk.runtime.stop_execution(stuck).await.is_some());
        assert!(began.elapsed() < Duration::from_secs(3));
        desk.end(stuck).await;
        soon(|| !desk.alive());

        // Quitting in the middle of a call takes its service along.
        desk.submit(Area::Main, "again");
        assert!(desk.body().to_string().contains(UNKNOWN));
        desk.reply(Reply::Call("hold"));
        soon(|| desk.books() == (4, 3));
        let began = Instant::now();
        desk.runtime.shutdown();
        assert!(began.elapsed() < Duration::from_secs(10));
        assert!(!desk.alive());
        assert_eq!((desk.books(), recorded(&desk.root)), ((4, 3), 3));
        // The CLI did not go on with the turn: no further request reached the model.
        assert!(desk.bodies.try_recv().is_err());
    }
}

/// 121 tools in one service. The model searches, and only what it has seen can be called.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_too_many_tools_are_searched_first() {
    use stream::CallState::{NotRun, Open};
    for (protocol, mode) in [
        (Protocol::Anthropic, Permission::AcceptEdits),
        (Protocol::V1Response, Permission::BypassPermissions),
    ] {
        let mut desk = Desk::with(protocol, mode, 120).await;
        let ours = |body: &Value| -> Vec<Value> {
            let tools = body["tools"].as_array().unwrap().iter();
            tools
                .filter(|t| t["name"].as_str().is_some_and(crate::mcp::owns))
                .cloned()
                .collect()
        };
        let wrapped = |key: &str| json!({"tool_name":"db__read_note","arguments":{"key":key}});
        // Each step: what the model does, and what the next request has to contain.
        let steps = [
            ("call_tool", wrapped("site"), "Search with find_tools first"),
            (
                "db__read_note",
                json!({"key":"site"}),
                "Search with find_tools first",
            ),
            (
                "call_tool",
                json!({"tool_name":"db__gone","arguments":{}}),
                "There is no such tool",
            ),
            (
                "find_tools",
                json!({"query":"read the note"}),
                "db__read_note",
            ),
            ("call_tool", wrapped("site"), TITLE),
            // Known now, so the short way is fine as well. Text for a number is converted.
            (
                "db__read_note",
                json!({"key":"site","limit":"5"}),
                "JS call 2",
            ),
            (
                "call_tool",
                json!({"tool_name":"db__read_note","arguments":{}}),
                "arguments are not valid",
            ),
            (
                "call_tool",
                json!({"tool_name":"db__extra_7","arguments":{}}),
                "Search with find_tools first",
            ),
        ];
        let count = steps.len();
        let run = desk.submit(Area::Main, "read the title");
        let first = ours(&desk.body());
        assert_eq!(first.len(), 2);
        assert!(first[1].to_string().contains("db (121)"), "{}", first[1]);
        for (tool, input, expected) in steps {
            desk.reply(Reply::Use(tool, input));
            let body = desk.body();
            // The definitions never change, whatever was searched or called.
            assert_eq!(ours(&body), first);
            let rows = body.get("messages").or(body.get("input")).unwrap();
            let last = rows.as_array().unwrap().last().unwrap().to_string();
            assert!(last.contains(expected), "{tool}: {last}");
        }
        desk.reply(Reply::Text("done"));
        assert_eq!(desk.end(run).await, TurnOutcome::Succeeded);
        assert_eq!((desk.books(), recorded(&desk.root)), ((2, 2), 0));

        // The chat names the real tool, and a search is no call of a service.
        let packets = until(&desk.runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
        let cards: Vec<_> = packets
            .iter()
            .filter_map(|p| match &p.event {
                Output::External {
                    service,
                    tool,
                    state,
                    ..
                } => {
                    assert_eq!(service, "db");
                    Some((tool.clone(), *state))
                }
                _ => None,
            })
            .collect();
        let refused = |tool: &str| [(tool.to_owned(), Open), (tool.to_owned(), NotRun)];
        assert_eq!(
            cards[..4],
            [refused("read_note"), refused("read_note")].concat()
        );
        assert_eq!(
            cards[cards.len() - 4..],
            [refused("read_note"), refused("extra_7")].concat()
        );
        assert_eq!(
            cards.iter().filter(|(_, state)| *state == NotRun).count(),
            4
        );
        assert_eq!(count, 8);

        // Still known with the next message, but not after a reset.
        let run = desk.submit(Area::Main, "again");
        assert_eq!(ours(&desk.body()), first);
        desk.reply(Reply::Use("call_tool", wrapped("site")));
        assert!(desk.body().to_string().contains("JS call 3"));
        desk.reply(Reply::Text("done"));
        desk.end(run).await;
        let key = (desk.project, Area::Main);
        let target = fifo::target(&desk.runtime, &desk.store, key);
        let version = fifo::saved(&desk.store, target, |_| true).version;
        desk.runtime
            .reset_context(&desk.store, &mut desk.startup, target, version)
            .unwrap();
        wait(&desk.runtime, key, Status::Idle);
        let run = desk.submit(Area::Main, "after the reset");
        desk.body();
        desk.reply(Reply::Use("call_tool", wrapped("site")));
        assert!(
            desk.body()
                .to_string()
                .contains("Search with find_tools first")
        );
        desk.reply(Reply::Text("done"));
        desk.end(run).await;
        assert_eq!(desk.books(), (2, 3));
        desk.runtime.shutdown();
    }
}

/// Screenshots of about 1.2 MB each. The conversation, the next message and the compaction all
/// stay below the relay's limit, and afterwards there is room again.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_many_screenshots_leave_the_conversation_usable() {
    for protocol in [
        Protocol::Anthropic,
        Protocol::OpenaiCompatible,
        Protocol::V1Response,
    ] {
        let desk = Desk::new(protocol, Permission::AcceptEdits).await;
        let pictures = |body: &Value| {
            let text = body.to_string();
            assert!(text.len() < 7 * 1024 * 1024, "{}", text.len());
            // The CLI saved a copy, but its path stays on this computer.
            assert!(!text.contains("Image: source") && !text.contains("tool-results"));
            // The CLI turns noise into a smaller JPEG. This is its signature in Base64.
            text.matches("/9j/4AAQSkZJRg").count()
        };
        let run = desk.submit(Area::Main, "take screenshots");
        assert_eq!(pictures(&desk.body()), 0);
        let mut seen = Vec::new();
        for n in 1..=10 {
            desk.reply(Reply::Call("shot"));
            let body = desk.body();
            assert!(body.to_string().contains(&format!("shot {n}")));
            seen.push(pictures(&body));
        }
        assert_eq!(seen, [1, 2, 3, 4, 5, 6, 7, 8, 8, 8]);
        desk.reply(Reply::Text("done"));
        assert_eq!(desk.end(run).await, TurnOutcome::Succeeded);

        // The same images again with the next message, and with the request for a summary.
        let body = desk.chat(Area::Main, "what did you see").await;
        assert_eq!(pictures(&body), 8);
        assert!(body.to_string().contains("reached their total size"));
        let run = desk.submit(Area::Main, "/compact");
        pictures(&desk.body());
        desk.reply(Reply::Text(
            "<analysis>three screenshots</analysis><summary>Three screenshots were taken.</summary>",
        ));
        assert_eq!(desk.end(run).await, TurnOutcome::Succeeded);

        let body = desk.call("shot", |_| {}).await;
        assert!(body.contains("shot 11"));
        assert_eq!(body.matches("/9j/4AAQSkZJRg").count(), 1);
        assert_eq!(desk.books(), (2, 11));
        desk.runtime.shutdown();
    }
}

/// A workflow goes on by itself only if it is certain what its third-party calls did.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_workflow_waits_when_a_result_is_unknown() {
    let id = |n: usize| ["check-notes", "write-notes"][n];
    let plan = || {
        let task = |n: usize| json!({"id":id(n),"title":format!("Step {n}"),"description":"local","status":"pending"});
        Reply::Flow(
            task_mcp::CREATE,
            json!({"workflow":{"title":"Notes","summary":"local","tasks":[task(0),task(1)]},
                "originalUserPrompt":"local","planningDocumentPath":""}),
        )
    };
    let report = |n: usize| {
        let row = json!({"taskId":id(n),"status":"completed"});
        Reply::Flow(task_mcp::UPDATE, json!({"updates":[row]}))
    };
    let begin = async || {
        let desk = Desk::with(Protocol::Anthropic, Permission::AcceptEdits, 1).await;
        let target = fifo::target(&desk.runtime, &desk.store, (desk.project, Area::Main));
        let mut input = fifo::input(&desk.store, target, "@llsccai-task local notes");
        input.workflow = true;
        desk.runtime.submit_text(&desk.store, input).unwrap();
        assert!(desk.body().to_string().contains("db__extra_0"));
        desk.reply(plan());
        desk.body();
        desk.reply(Reply::Text("planned"));
        (desk, target)
    };
    // One step: calls, then an answer. Returns what the model saw after the last call.
    let step = |desk: &Desk, calls: Vec<Reply>| {
        let mut seen = desk.body().to_string();
        assert!(seen.contains("db__extra_0"));
        for call in calls {
            desk.reply(call);
            seen = desk.body().to_string();
        }
        desk.reply(Reply::Text("end of step"));
        seen
    };
    let write = || Reply::Use("db__extra_0", json!({"key":"site"}));

    let (desk, target) = begin().await;
    // Declared read-only, and a call that was refused: nothing can have changed, so the
    // unfinished step is simply tried again.
    step(&desk, vec![Reply::Call("site")]);
    let seen = step(&desk, vec![Reply::Use("db__read_note", json!({}))]);
    assert!(seen.contains("arguments are not valid"));
    // A write with a result, and the step reported as done: on to the next one.
    step(&desk, vec![write(), report(0)]);
    assert_eq!(desk.books(), (2, 2));
    // The service ends during a write. Even a step reported as done waits for the user.
    let crash = Reply::Use("db__extra_0", json!({"key":"crash"}));
    let seen = step(&desk, vec![crash, report(1)]);
    assert!(seen.contains(crate::mcp::receipts::UNKNOWN));
    let held = fifo::saved(&desk.store, target, |q| q.paused.is_some());
    assert_eq!(held.items[0]["flowDone"], 1);
    assert_eq!((desk.books(), recorded(&desk.root)), ((2, 3), 1));
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(desk.bodies.try_recv().is_err());
    desk.runtime.shutdown();

    // A write was sent and answered, but the step was not finished. Trying it again by itself
    // could write twice.
    let (desk, target) = begin().await;
    step(&desk, vec![write()]);
    let held = fifo::saved(&desk.store, target, |q| q.paused.is_some());
    assert_eq!(held.items[0]["flowDone"], 0);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(desk.bodies.try_recv().is_err());
    assert_eq!((desk.books(), recorded(&desk.root)), ((2, 1), 0));
    desk.runtime.shutdown();
}
