//! Third-party tools as the model and the CLI see them. Saved lists only: no service exists.
use super::{
    controls::installed::upstream,
    streaming::{read_request, until},
    *,
};
use crate::{
    mcp::{
        manage::{Draft, Services, Setting},
        service::{self, Entry},
        snapshot::tests::{item, snapshot},
    },
    storage::{Permission, PolicyChange},
};
use serde_json::value::RawValue;

mod acceptance;

fn save(store: &Store, project: Uuid, label: &str, tools: Vec<Value>) {
    let revision = service::load(store, project).unwrap().1;
    let entry = Entry {
        label,
        // Starting this would fail the test through a visible file, see below.
        content: RawValue::from_string(r#"{"command":"node","args":["./start.js"]}"#.into())
            .unwrap(),
        preset: None,
        snapshot: &snapshot(tools),
    };
    service::put(store, project, &revision, entry, false).unwrap();
}

fn off(store: &Store, project: Uuid, label: &str, tools: &[&str]) {
    let revision = service::load(store, project).unwrap().1;
    let tools = tools.iter().map(ToString::to_string).collect();
    service::set_state(store, project, &revision, label, true, tools, vec![]).unwrap();
}

fn external(body: &Value) -> Vec<String> {
    body["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str()?.strip_prefix(crate::mcp::PREFIX))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_external_server_is_registered_only_with_a_tool_source() {
    let names = |on| -> Vec<String> {
        let value: Value = serde_json::from_str(&super::super::external_mcp::servers(on)).unwrap();
        let servers = value["mcpServers"].as_object().unwrap();
        servers.keys().cloned().collect()
    };
    assert_eq!(
        names(false),
        [
            "llsccaiBrowser",
            "llsccaiHttp",
            "llsccaiImage",
            "llsccaiTask",
            "llsccaiWakeup"
        ]
    );
    assert_eq!(
        names(true),
        [
            "llsccaiBrowser",
            "llsccaiHttp",
            "llsccaiImage",
            "llsccaiTask",
            "llsccaiWakeup",
            "zonecodeMcp"
        ]
    );
}

/// Every kind of message through the real CLI: complete definitions, a switched-off tool, a new
/// service, a model that is too small, and a workflow message.
#[tokio::test]
#[ignore = "private CLI and loopback only; no MCP service is started"]
async fn installed_cli_offers_the_saved_tools_per_turn() {
    let (tmp, store, [p, other], _) = setup();
    let key = (p.project_id, Area::Main);
    assert_eq!(store.unlock_vault(false), "ready");
    let listener = toolbar::local(&store);
    let long = "Reads rows. ".repeat(500);
    let mut query = item("query", json!({"id":{"type":"integer","minimum":1}}));
    query["description"] = json!(long);
    save(&store, key.0, "db", vec![query, item("write", json!({}))]);
    let (send, requests) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        for n in 0..8 {
            let (socket, body) = read_request(&listener);
            send.send(body).unwrap();
            upstream(socket, n, None, "done");
        }
    });
    let mut runtime = isolated_runtime(&store);
    runtime.external = true;
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let turn = async |text: &str| {
        let target = fifo::target(&runtime, &store, key);
        let run = runtime
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap();
        let packets = until(&runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
        wait(&runtime, key, Status::Idle);
        let body = requests.recv_timeout(Duration::from_secs(5)).unwrap();
        (packets, body)
    };
    let (_, body) = turn("first").await;
    assert_eq!(external(&body), ["db__query", "db__write"]);
    let tools = body["tools"].as_array().unwrap();
    let query = &tools[tools.len() - 2];
    assert_eq!(query["description"], json!(long));
    assert_eq!(query["input_schema"]["properties"]["id"]["minimum"], 1);
    assert!(!body.to_string().contains("start.js"));

    // Switched off: gone from the very next request, although the CLI still offers it.
    off(&store, key.0, "db", &["write"]);
    let (_, body) = turn("second").await;
    assert_eq!(external(&body), ["db__query"]);

    // Added while idle: announced to the running CLI, no restart.
    save(&store, key.0, "alpha", vec![item("one", json!({}))]);
    runtime.refresh_tools(&store, key.0);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, body) = turn("third").await;
    assert_eq!(external(&body), ["alpha__one", "db__query"]);

    // The definitions no longer fit a smaller model, which has to search for them. If even that
    // does not fit, nothing is offered and the user is told.
    let resize = |context_length| {
        let row = store.provider_rows().unwrap().remove(0);
        let action = crate::storage::CatalogAction::Save {
            model_id: "fixture".into(),
            enabled: true,
            settings: crate::storage::ModelSettings {
                context_length,
                ..Default::default()
            },
        };
        store.change_catalog(row.id, row.revision, action).unwrap();
    };
    let omitted = |p: &stream::Packet| matches!(p.event, Output::ToolsOmitted);
    resize(5_000);
    let (packets, body) = turn("small").await;
    assert_eq!(external(&body), ["call_tool", "find_tools"]);
    assert!(!packets.iter().any(|p| omitted(p)));
    resize(2_000);
    let (packets, body) = turn("tiny").await;
    assert!(external(&body).is_empty());
    assert_eq!(packets.iter().filter(|p| omitted(p)).count(), 1);
    resize(1_000_000);

    // Workflow steps have the same tools.
    let target = fifo::target(&runtime, &store, key);
    let done = fifo::saved(&store, target, |_| true).results.len();
    let mut plan = fifo::input(&store, target, "first-local-step\nsecond-local-step");
    plan.workflow = true;
    runtime.submit_text(&store, plan).unwrap();
    for _ in 0..2 {
        let body = requests.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(external(&body), ["alpha__one", "db__query"]);
    }
    fifo::saved(&store, target, |q| {
        q.head.is_none() && q.results.len() > done
    });
    wait(&runtime, key, Status::Idle);

    // Another project has its own list, and a damaged file offers nothing.
    assert!(
        service::load(&store, other.project_id)
            .unwrap()
            .0
            .servers
            .is_empty()
    );
    fs::write(p.path.join(".LLSOAI/zonecode-mcp/servers.enc"), "damaged").unwrap();
    let (packets, body) = turn("fourth").await;
    assert!(external(&body).is_empty());
    assert!(packets.iter().any(|p| matches!(
        p.event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    )));
    worker.join().unwrap();
    runtime.shutdown();
    drop(tmp);
}

async fn save_service(store: &Store, project: Uuid, program: environment::Program, args: Value) {
    let draft = Draft {
        label: "db".into(),
        content: json!({"command":"node","args":args}).to_string(),
        preset: None,
        replace: false,
    };
    let setting = Setting {
        program: Some(program),
    };
    let services = Services::default();
    let id = Uuid::new_v4();
    services
        .save(store, &setting, project, id, "", draft, &|_| {})
        .await
        .unwrap();
}

fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn soon(check: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    while !check() {
        assert!(Instant::now() < end, "condition not reached");
        thread::sleep(Duration::from_millis(5));
    }
}

/// One turn in which the model has just called one tool of a saved service with `{"id":5}`.
/// Callbacks enter through the real pipe parser and answers cross the fixture CLI's pipe.
#[cfg(target_os = "macos")]
struct Scene {
    tmp: tempfile::TempDir,
    store: Store,
    startup: Startup,
    root: PathBuf,
    r: Runtimes,
    slot: Arc<Mutex<Instance>>,
    owner: Execution,
    home: PathBuf,
    full: String,
}

#[cfg(target_os = "macos")]
const CALL: &str = "toolu_site_0";

#[cfg(target_os = "macos")]
impl Scene {
    fn apply(&self, frame: &Value) {
        locked(&self.slot).apply(frame).unwrap()
    }

    fn calls(&self) -> Vec<Value> {
        lines(&self.tmp.path().join("starts.calls"))
    }

    fn ask(&self, tool: &str, call: &str, input: Value) -> Value {
        let id = Uuid::new_v4();
        let began = Instant::now();
        self.apply(
            &json!({"type":"control_request","request_id":id,"request":{"subtype":"mcp_message",
            "server_name":crate::mcp::SERVER,"message":{"method":"tools/call","id":id,"params":{
            "name":tool,"arguments":input,"_meta":{"claudecode/toolUseId":call}}}}}),
        );
        // Starting the service takes longer than this. The area is never held for it.
        assert!(began.elapsed() < Duration::from_millis(100));
        json!(id)
    }

    /// What the card says, oldest first.
    fn states(&self) -> Vec<stream::CallState> {
        let area = locked(&self.slot);
        let events = &area.stream.as_ref().unwrap().events;
        events
            .iter()
            .filter_map(|p| match &p.event {
                Output::External {
                    id, service, state, ..
                } => {
                    assert_eq!((id.as_str(), service.as_str()), (CALL, "db"));
                    Some(*state)
                }
                _ => None,
            })
            .collect()
    }

    fn recorded(&self) -> usize {
        recorded(&self.root)
    }
}

/// Calls without a known result, as the next run of the app would find them.
fn recorded(root: &Path) -> usize {
    fs::read(root.join(".LLSOAI/zonecode-mcp/calls.json")).map_or(0, |data| {
        let rows: Vec<Value> = serde_json::from_slice(&data).unwrap();
        rows.len()
    })
}

#[cfg(target_os = "macos")]
async fn stage(mode: Permission, tool: &str) -> Scene {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    assert_eq!(store.unlock_vault(false), "ready");
    store
        .change_policy(key.0, key.1, PolicyChange::PermissionMode(mode))
        .unwrap();
    // Python stands in for the private Node.js; the rest of the launch path is the real one.
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    fs::write(
        tools.join("node"),
        "#!/bin/sh\nexec /usr/bin/python3 -I \"$@\"\n",
    )
    .unwrap();
    fs::set_permissions(tools.join("node"), fs::Permissions::from_mode(0o700)).unwrap();
    let program = environment::Program::fixture(&tools);
    let starts = tmp.path().join("starts");
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/mcp-service.py"
    );
    let args = json!([script, "calls", starts]);
    save_service(&store, key.0, program.clone(), args).await;

    let model = toolbar::local(&store);
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let t = fifo::target(&r, &store, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let home = store.session(key.0, key.1).unwrap().cli_profile().unwrap();
    let bound = relay::Relay::start(&mut Command::new("node"), &slot, t.generation).unwrap();
    {
        let mut area = locked(&slot);
        area.relay = Some(bound);
        let catalog = crate::mcp::catalog::Catalog::load(&store, key.0, None, None);
        area.external = Some(super::super::external_mcp::External::new(
            catalog,
            r.manager.clone(),
            program,
        ));
    }
    let prompt = "scope:image-mcp";
    let owner = r
        .submit_confirmed(&store, fifo::input(&store, t, prompt))
        .await
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, t, |q| q.items[0]["phase"] == "written");
    let full = format!("{}db__{tool}", crate::mcp::PREFIX);
    let body = json!({"stream":true,"max_tokens":2048,"messages":[{"role":"user","content":prompt}],
        "tools":[{"name":full,"input_schema":{"type":"object"}}]});
    let name = full.clone();
    let server = thread::spawn(move || {
        let (socket, request) = read_request(&model);
        assert_eq!(request["tools"][0]["name"], name);
        // The model wrote a string where the definition asks for an integer.
        upstream(socket, 0, Some((&name, json!({"id":"5"}))), "");
    });
    let (mut out, _peer) = tokio::io::duplex(65536);
    assert!(relay::dispatch(&mut out, Arc::downgrade(&slot), owner, body).await);
    server.join().unwrap();
    let scene = Scene {
        root: p.path.clone(),
        tmp,
        store,
        startup,
        r,
        slot,
        owner,
        home,
        full,
    };
    scene.apply(
        &json!({"type":"assistant","message":{"id":"msg_site_0","content":[
        {"type":"tool_use","id":CALL,"name":scene.full,"input":{"id":5}}]}}),
    );
    scene
}

#[cfg(target_os = "macos")]
async fn callbacks(mode: Permission) {
    let scene = stage(mode, "read").await;
    let id = CALL;
    let apply = |frame: &Value| scene.apply(frame);
    let calls = || scene.calls();
    let Scene {
        r,
        slot,
        owner,
        home,
        full,
        ..
    } = &scene;
    let owner = *owner;

    let permit = |request: &str, call: &str, input: Value| {
        apply(
            &json!({"type":"control_request","request_id":request,"request":{
            "subtype":"can_use_tool","tool_use_id":call,"tool_name":full,"input":input}}),
        );
        let log = home.join("sdk-permissions.jsonl");
        soon(|| lines(&log).iter().any(|row| row["id"] == request));
        let row = lines(&log).into_iter().find(|row| row["id"] == request);
        row.unwrap()["behavior"].as_str().unwrap().to_owned()
    };
    assert_eq!(permit("other-input", id, json!({"id":6})), "deny");
    assert_eq!(
        permit("other-call", "toolu_unknown", json!({"id":5})),
        "deny"
    );
    assert_eq!(permit("exact", id, json!({"id":5})), "allow");
    assert_eq!(permit("before-conversion", id, json!({"id":"5"})), "allow");

    let call = |tool: &str, call: &str, input: Value| scene.ask(tool, call, input);
    let results = home.join("sdk-results.jsonl");
    let result = |id: &Value| lines(&results).into_iter().find(|row| row["id"] == *id);
    let refused = |id: Value| {
        soon(|| result(&id).is_some());
        result(&id).unwrap()["denied"] == true
    };
    assert!(refused(call("db__read", id, json!({"id":6}))));
    assert!(refused(call("db__write", id, json!({"id":5}))));
    assert!(refused(call("db__read", "toolu_unknown", json!({"id":5}))));
    assert!(calls().is_empty());

    // Block the input worker and fill its queue. The answer has to wait, not break the CLI.
    let (release, gate) = std::sync::mpsc::channel();
    {
        let mut area = locked(slot);
        area.write_gate = Some(gate);
        let input = area.process.as_ref().unwrap().input.clone();
        let blocker = json!({"type":"control_request","request_id":"none"});
        input.try_send((blocker, Some(owner))).unwrap();
    }
    soon(|| locked(slot).write_gate.is_none());
    let filler = json!({"type":"control_response","response":{"request_id":"none"}});
    let input = locked(slot).process.as_ref().unwrap().input.clone();
    while input.try_send((filler.clone(), Some(owner))).is_ok() {}
    drop(input);
    let first = Uuid::new_v4();
    apply(
        &json!({"type":"control_request","request_id":first,"request":{"subtype":"mcp_message",
        "server_name":crate::mcp::SERVER,"message":{"method":"tools/call","id":first,"params":{
        "name":"db__read","arguments":{"id":5},"_meta":{"claudecode/toolUseId":id}}}}}),
    );
    soon(|| calls().len() == 1);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(result(&json!(first)).is_none());
    assert_eq!(locked(slot).state.status, Status::Running);
    release.send(()).unwrap();
    soon(|| result(&json!(first)).is_some());
    assert_eq!(result(&json!(first)).unwrap()["denied"], false);

    // A late result belongs to its own process and turn, and to nobody after a stop.
    let late = |id: &str| {
        json!({"type":"control_response","response":{"subtype":"success","request_id":id,
            "response":{"mcp_response":{"jsonrpc":"2.0","id":id,"result":{"content":[]}}}}})
    };
    let deliver = super::super::external_mcp::deliver;
    let to = |owner, id: &str| {
        let state = stream::CallState::Open;
        deliver(Arc::downgrade(slot), owner, late(id), id.into(), state)
    };
    let mut foreign = owner;
    foreign.execution_id = Uuid::new_v4();
    to(foreign, "other-turn").await;
    let mut foreign = owner;
    foreign.generation += 1;
    to(foreign, "other-process").await;
    let stop = Some((Uuid::new_v4(), false));
    locked(slot).interrupt = stop;
    to(owner, "stopped").await;
    locked(slot).interrupt = None;
    to(owner, "current").await;
    soon(|| result(&json!("current")).is_some());
    for id in ["other-turn", "other-process", "stopped"] {
        assert!(result(&json!(id)).is_none(), "{id}");
    }

    // Neither a repeated callback nor a repeated permission request can run it again.
    assert!(refused(call("db__read", id, json!({"id":5}))));
    assert_eq!(permit("again", id, json!({"id":5})), "deny");
    assert_eq!(calls(), [json!(["read", {"id":5}])]);
    // The real result was delivered. It counts as unknown until the CLI goes on with it.
    use stream::CallState::{NotRun, Open};
    assert_eq!(scene.states(), [Open, NotRun, NotRun, Open]);
    assert_eq!(scene.recorded(), 1);
    let area = locked(slot);
    let stream = area.stream.as_ref().unwrap();
    assert!(stream.wait_kind().is_none() && area.state.waiting_for.is_none());
    assert!(
        !stream
            .events
            .iter()
            .any(|p| matches!(p.event, Output::Permission { .. } | Output::Question { .. }))
    );
    drop(area);
    r.shutdown();
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn restricted_access_runs_only_the_exact_call_without_a_dialog() {
    callbacks(Permission::AcceptEdits).await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn full_access_applies_the_same_checks() {
    callbacks(Permission::BypassPermissions).await;
}

/// Every way to end a call early. Nothing is sent afterwards, and the card and the record agree.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn an_ended_call_is_either_not_run_or_unknown() {
    use stream::CallState::{NotRun, Open, Unknown};
    let sent = async || {
        let scene = stage(Permission::AcceptEdits, "hold").await;
        let id = scene.ask("db__hold", CALL, json!({"id":5}));
        soon(|| scene.calls().len() == 1);
        assert_eq!(scene.recorded(), 1);
        (scene, id)
    };
    let lost = |scene: &Scene| {
        assert_eq!(scene.states(), [Open, Open, Unknown]);
        assert_eq!((scene.calls().len(), scene.recorded()), (1, 1));
        // The history keeps the names and the outcome, never the arguments.
        let slot = locked(&scene.slot);
        let head = json!({"itemId":Uuid::new_v4(),"displayAnchor":Uuid::new_v4(),"displayTurn":1});
        let stream = slot.stream.as_ref().unwrap();
        let task = presentation::TaskDelta::capture(stream, Uuid::new_v4(), &head).unwrap();
        let tools = json!(task.tools);
        assert_eq!(tools[0]["status"], "unknown");
        assert_eq!(tools[0]["external"], json!({"service":"db","tool":"hold"}));
        assert!(tools[0].get("input").is_none());
    };

    // Stopped while the service was still starting.
    let scene = stage(Permission::AcceptEdits, "hold").await;
    fs::write(scene.root.join("slow"), "").unwrap();
    scene.ask("db__hold", CALL, json!({"id":5}));
    soon(|| lines_of(&scene.tmp.path().join("starts")) == 2);
    locked(&scene.slot).interrupt_once().unwrap();
    assert_eq!(scene.states(), [Open, Open, NotRun]);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!((scene.calls().len(), scene.recorded()), (0, 0));
    scene.r.shutdown();

    // The stop button.
    let (scene, _) = sent().await;
    let began = Instant::now();
    assert!(scene.r.stop_execution(scene.owner).await.is_some());
    assert!(began.elapsed() < Duration::from_secs(3));
    lost(&scene);
    let last = |scene: &Scene| {
        let area = locked(&scene.slot);
        let event = &area.stream.as_ref().unwrap().events.last().unwrap().event;
        matches!(event, Output::Terminal { .. })
    };
    assert!(last(&scene));
    scene.r.shutdown();

    // The CLI withdraws one call, by either of its names. The turn itself goes on.
    for by_request in [false, true] {
        let (scene, id) = sent().await;
        let notice = |id: &Value| {
            if by_request {
                scene.apply(&json!({"type":"control_cancel_request","request_id":id}));
            } else {
                scene.apply(
                    &json!({"type":"control_request","request_id":Uuid::new_v4(),
                    "request":{"subtype":"mcp_message","server_name":crate::mcp::SERVER,
                    "message":{"method":"notifications/cancelled","params":{"requestId":id}}}}),
                );
            }
        };
        notice(&json!(Uuid::new_v4()));
        assert_eq!(scene.states(), [Open, Open]);
        notice(&id);
        lost(&scene);
        assert_eq!(locked(&scene.slot).state.status, Status::Running);
        scene.r.shutdown();
    }

    // The CLI ends by itself.
    let (scene, _) = sent().await;
    let pid = locked(&scene.slot).state.pid.unwrap();
    let killed = Command::new("/bin/kill")
        .args(["-9", &pid.to_string()])
        .status();
    assert!(killed.unwrap().success());
    soon(|| scene.states().len() == 3);
    lost(&scene);
    scene.r.shutdown();

    // The project is closed.
    let (mut scene, _) = sent().await;
    let id = scene.owner.project_id;
    let plan = scene
        .r
        .begin_close(&scene.store, id, crate::storage::CloseKind::Close)
        .unwrap();
    let Scene {
        r, store, startup, ..
    } = &mut scene;
    r.finish_close(store, startup, id, plan.intent.token)
        .unwrap();
    lost(&scene);
    scene.r.shutdown();
}

/// Five projects with both areas open, every service enabled, lists read and chats running.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn ten_areas_with_enabled_services_start_nothing_until_a_call() {
    let (tmp, store, [first, second], _) = setup();
    assert_eq!(store.unlock_vault(false), "ready");
    let mut projects = vec![first, second];
    for name in ["third", "fourth", "fifth"] {
        let cwd = tmp.path().join(name).join("website");
        fs::create_dir_all(&cwd).unwrap();
        projects.push(store.register(&cwd).unwrap());
    }
    let marker = tmp.path().join("started");
    for p in &projects {
        save(&store, p.project_id, "db", vec![item("query", json!({}))]);
        // What the saved configuration would run. It would leave a trace.
        let script = format!("require('fs').writeFileSync({:?}, '')", marker);
        fs::write(p.path.join("start.js"), script).unwrap();
    }
    let mut r = controlled(fixture, 10);
    r.external = true;
    let startup = store.recover_open().unwrap();
    for p in &projects {
        r.open(&store, &startup, p.project_id);
        for area in [Area::Main, Area::Parallel] {
            let key = (p.project_id, area);
            wait(&r, key, Status::Idle);
            let slot = locked(&r.registry).slots[&key].clone();
            let catalog = crate::mcp::catalog::Catalog::load(&store, key.0, None, None);
            let program = environment::Program::fixture(tmp.path());
            let external =
                super::super::external_mcp::External::new(catalog, r.manager.clone(), program);
            let mut area = locked(&slot);
            area.external = Some(external);
            // The saved tool and the two for searching.
            assert_eq!(area.listed_tools().as_array().unwrap().len(), 3);
        }
        r.refresh_tools(&store, p.project_id);
    }
    for p in &projects {
        for area in [Area::Main, Area::Parallel] {
            let target = fifo::target(&r, &store, (p.project_id, area));
            let input = fifo::input(&store, target, "C");
            r.submit_text(&store, input).unwrap();
            fifo::saved(&store, target, |q| q.results.len() == 1);
        }
        assert!(r.tool_instances(p.project_id).is_empty());
    }
    assert_eq!(r.states().len(), 10);
    assert!(!marker.exists());
    assert!(r.shutdown());
}

fn lines_of(path: &Path) -> usize {
    fs::read_to_string(path).unwrap_or_default().lines().count()
}

/// After a stop, and after the app has gone away in the middle of a call, the real CLI's own
/// account of the call never reaches the model.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_cli_never_calls_a_lost_result_rejected() {
    use crate::mcp::receipts::UNKNOWN;
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    assert_eq!(store.unlock_vault(false), "ready");
    let listener = toolbar::local(&store);
    let mut runtime = isolated_runtime(&store);
    runtime.external = true;
    let log = tmp.path().join("calls");
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/mcp-stdio.mjs"
    );
    let program = runtime.program().unwrap();
    save_service(&store, key.0, program.clone(), json!([script, log])).await;
    let (send, requests) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        let name = format!("{}db__read_note", crate::mcp::PREFIX);
        // Turn 1 is stopped, turn 2 succeeds, turn 3 loses the app, turn 4 follows a restart.
        for (n, key) in [
            (0, Some("hold")),
            (1, Some("site")),
            (2, None),
            (3, Some("hold")),
            (4, None),
        ] {
            let (socket, body) = read_request(&listener);
            send.send(body).unwrap();
            let call = key.map(|key| (name.as_str(), json!({ "key": key })));
            upstream(socket, n, call, "done");
        }
    });
    let next = || requests.recv_timeout(Duration::from_secs(10)).unwrap();
    let result = |body: &Value, n: usize| -> Value {
        let id = format!("toolu_site_{n}");
        let messages = body["messages"].as_array().unwrap();
        let mut parts = messages
            .iter()
            .filter_map(|m| m["content"].as_array())
            .flatten();
        let part = parts
            .find(|p| p["tool_use_id"] == id)
            .unwrap_or_else(|| panic!("{id} is missing in {}", body["messages"]));
        json!({"content":part["content"],"is_error":part["is_error"]})
    };
    let lost = json!({"content":[{"type":"text","text":UNKNOWN}],"is_error":true});
    let submit = |runtime: &Runtimes, text: &str| {
        let target = fifo::target(runtime, &store, key);
        let input = fifo::input(&store, target, text);
        runtime.submit_text(&store, input).unwrap().execution
    };

    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let run = submit(&runtime, "one").unwrap();
    next();
    soon(|| lines(&log).len() == 1);
    assert!(runtime.stop_execution(run).await.is_some());
    wait(&runtime, key, Status::Idle);
    assert_eq!(recorded(&p.path), 1);

    let run = submit(&runtime, "two").unwrap();
    let body = next();
    assert_eq!(result(&body, 0), lost);
    assert!(
        !body["system"]
            .to_string()
            .contains("missing from the history")
    );
    until(&runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
    let body = next();
    assert_eq!(result(&body, 0), lost);
    assert!(result(&body, 1).to_string().contains("River walks"));
    // Only the lost call is left on record.
    assert_eq!(recorded(&p.path), 1);
    wait(&runtime, key, Status::Idle);

    let run = submit(&runtime, "three").unwrap();
    let body = next();
    assert_eq!(result(&body, 0), lost);
    assert!(result(&body, 1).to_string().contains("River walks"));
    soon(|| lines(&log).len() == 3);
    runtime.shutdown();
    drop(runtime);

    // Another run of the app: the user reviews the interrupted message and goes on.
    let recovered = store.recover_open().unwrap();
    let mut runtime = Runtimes::default();
    runtime.configure(Some(program));
    runtime.external = true;
    runtime.open(&store, &recovered, key.0);
    let target = fifo::target(&runtime, &store, key);
    let held = fifo::saved(&store, target, |q| q.paused.is_some());
    runtime
        .change_queue(
            &store,
            target,
            QueueAction::Review {
                version: held.version,
                execution_id: run.execution_id,
                keep_paused: false,
            },
        )
        .unwrap();
    submit(&runtime, "four");
    let body = next();
    assert_eq!(result(&body, 0), lost);
    // The CLI may have ended before it wrote the third call down. Then the note replaces it.
    let written = body["messages"].to_string().contains("toolu_site_3");
    let noted = body["system"]
        .to_string()
        .contains("missing from the history");
    assert_ne!(written, noted);
    if written {
        assert_eq!(result(&body, 3), lost);
    }
    assert!(result(&body, 1).to_string().contains("River walks"));
    worker.join().unwrap();
    wait(&runtime, key, Status::Idle);
    // Nothing was ever sent again.
    assert_eq!(lines(&log).len(), 3);
    runtime.shutdown();
}

/// The real CLI, the private Node.js and a small JS service, once per access mode.
#[tokio::test]
#[ignore = "private CLI and Node.js with loopback only"]
async fn installed_cli_runs_a_saved_tool_in_both_access_modes() {
    for mode in [Permission::AcceptEdits, Permission::BypassPermissions] {
        let (tmp, store, [p, _], _) = setup();
        let key = (p.project_id, Area::Main);
        assert_eq!(store.unlock_vault(false), "ready");
        store
            .change_policy(key.0, key.1, PolicyChange::PermissionMode(mode))
            .unwrap();
        let listener = toolbar::local(&store);
        let mut runtime = isolated_runtime(&store);
        runtime.external = true;
        let log = tmp.path().join("calls");
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../tests/fixtures/mcp-stdio.mjs"
        );
        let program = runtime.program().unwrap();
        save_service(&store, key.0, program, json!([script, log])).await;
        let saved = store.clone();
        let detail = move || {
            let area = saved.session(key.0, key.1).unwrap();
            json!(area.tool_call("toolu_site_0").unwrap())
        };
        let during = detail.clone();
        let worker = thread::spawn(move || {
            let (socket, body) = read_request(&listener);
            assert_eq!(external(&body), ["db__read_note"]);
            let name = format!("{}db__read_note", crate::mcp::PREFIX);
            let input = json!({"key":"site","limit":"5"});
            upstream(socket, 0, Some((&name, input)), "");
            let (socket, body) = read_request(&listener);
            let last = body["messages"].as_array().unwrap().last().unwrap();
            let result = last["content"]
                .as_array()
                .unwrap()
                .iter()
                .find(|part| part["tool_use_id"] == "toolu_site_0")
                .unwrap();
            assert_ne!(result["is_error"], true, "{result}");
            assert!(result.to_string().contains("JS call 1: River walks"));
            // The window can already show the call while the reply is still being written.
            soon(|| during()["content"].to_string().contains("River walks"));
            upstream(socket, 1, None, "the title is River walks");
        });
        runtime.open(&store, &store.recover_open().unwrap(), key.0);
        let target = fifo::target(&runtime, &store, key);
        let run = runtime
            .submit_text(&store, fifo::input(&store, target, "read the title"))
            .unwrap()
            .execution
            .unwrap();
        let packets = until(&runtime, run, |e| matches!(e, Output::Terminal { .. })).await;
        worker.join().unwrap();
        assert!(matches!(
            packets.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
        assert!(
            !packets
                .iter()
                .any(|p| matches!(p.event, Output::Permission { .. } | Output::Question { .. }))
        );
        // Exactly one call, with the converted number.
        let sent = lines(&log);
        assert_eq!(sent.len(), 1, "{mode:?}");
        assert_eq!(sent[0]["name"], "read_note");
        assert_eq!(sent[0]["arguments"], json!({"key":"site","limit":5}));
        assert_eq!(detail()["input"]["key"], "site");
        assert_eq!(detail()["failed"], false);
        runtime.shutdown();
    }
}

/// The CLI keeps a copy of every returned image. Only those of ended sessions go away.
#[cfg(unix)]
#[test]
fn only_our_images_of_earlier_sessions_are_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let (old, current) = (Uuid::new_v4(), Uuid::new_v4());
    let profile = tmp.path().join("profile");
    let folder = |session: Uuid| profile.join(format!("projects/work/{session}/tool-results"));
    let outside = tmp.path().join("outside");
    for dir in [
        &folder(old),
        &folder(current),
        &outside.join("tool-results"),
    ] {
        fs::create_dir_all(dir).unwrap();
        for name in [
            "mcp-zonecodeMcp-blob-1.png",
            "mcp-other-blob-1.png",
            "a.txt",
        ] {
            fs::write(dir.join(name), "x").unwrap();
        }
    }
    std::os::unix::fs::symlink(&outside, profile.join("projects/work/linked")).unwrap();
    crate::runtime::external_mcp::discard_images(&profile, current);
    let count = |dir: PathBuf| fs::read_dir(dir).unwrap().count();
    assert_eq!(count(folder(old)), 2);
    assert!(!folder(old).join("mcp-zonecodeMcp-blob-1.png").exists());
    assert_eq!(count(folder(current)), 3);
    assert_eq!(count(outside.join("tool-results")), 3);
}
