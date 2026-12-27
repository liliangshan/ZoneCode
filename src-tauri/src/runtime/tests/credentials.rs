//! Disposable profiles and loopback only; no real credential values or provider connections.
use super::{controls::installed::upstream, streaming::read_request, *};
use crate::runtime::credentials;
use crate::{
    http_tool::{self, CREATE_NAME, LIST, LIST_NAME},
    providers::{Answer, Call, ModelRole, RequestSignal},
    storage::{
        Permission, PolicyChange,
        credentials::{Fields, Inject, Input},
    },
};

mod fetch;
mod fill;

const ID: &str = "toolu_site_0";

fn seed(store: &Store, project: Uuid, id: &str, secret: &str) {
    let fields = Fields {
        id: id.into(),
        name: "Searchable label".into(),
        description: "fixture notes".into(),
        url_prefix: "https://example.invalid:8443/admin/".into(),
        inject: Inject::Header,
        key: Some("Authorization".into()),
    };
    let rev = store.credential_list(project).unwrap().revision;
    store
        .edit_credentials(project, rev, |rows| {
            rows.create(rev, fields, Input::Text(secret.to_owned().into()))
        })
        .unwrap();
}

fn args() -> Value {
    json!({"domain":"EXAMPLE.invalid","search":"fixture notes"})
}

fn callback(id: &str, rpc: u32) -> Value {
    json!({"type":"control_request","request_id":format!("rpc-{rpc}"),"request":{
        "subtype":"mcp_message","server_name":http_tool::SERVER,"message":{"method":"tools/call","id":rpc,
        "params":{"name":LIST,"arguments":args(),"_meta":{"claudecode/toolUseId":id}}}}})
}

fn control(key: &str) -> Value {
    json!({"type":"control_request","request_id":key,"request":{"subtype":"can_use_tool",
        "tool_use_id":ID,"tool_name":LIST_NAME,"input":args()}})
}

struct Scene {
    r: Runtimes,
    slot: Arc<Mutex<Instance>>,
    store: Store,
    owner: Execution,
    home: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.r.shutdown();
    }
}

async fn stage(full: bool) -> Scene {
    let (tmp, store, [p, _], _) = setup();
    assert_eq!(store.unlock_vault(false), "ready");
    let key = (p.project_id, Area::Main);
    seed(&store, key.0, "entry", "fixture-value");
    let mode = if full {
        Permission::BypassPermissions
    } else {
        Permission::AcceptEdits
    };
    store
        .change_policy(key.0, key.1, PolicyChange::PermissionMode(mode))
        .unwrap();
    let listener = toolbar::local(&store);
    let r = controlled(fixture, 5);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&r, &store, key);
    let slot = locked(&r.registry).slots[&key].clone();
    let home = store.session(key.0, key.1).unwrap().cli_profile().unwrap();
    let pipe = relay::Relay::start(&mut Command::new("node"), &slot, target.generation).unwrap();
    locked(&slot).relay = Some(pipe);
    let prompt = "scope:image-mcp";
    let owner = r
        .submit_confirmed(&store, fifo::input(&store, target, prompt))
        .await
        .unwrap()
        .execution
        .unwrap();
    fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
    let script = thread::spawn(move || {
        let (socket, body) = read_request(&listener);
        assert_eq!(body["tools"][0]["name"], LIST_NAME);
        upstream(socket, 0, Some((LIST_NAME, args())), "");
    });
    let body = json!({"stream":true,"max_tokens":2048,"messages":[{"role":"user","content":prompt}],
        "tools":[{"name":LIST_NAME,"input_schema":{"type":"object"}}]});
    let (mut out, _peer) = tokio::io::duplex(65536);
    assert!(relay::dispatch(&mut out, Arc::downgrade(&slot), owner, body).await);
    script.join().unwrap();
    locked(&slot)
        .apply(
            &json!({"type":"assistant","message":{"id":"msg_site_0","content":[
        {"type":"tool_use","id":ID,"name":LIST_NAME,"input":args()}]}}),
        )
        .unwrap();
    Scene {
        r,
        slot,
        store,
        owner,
        home,
        _tmp: tmp,
    }
}

fn denied(area: &mut Instance, event: &Value) {
    let result = area.invoke_http(event).expect("must refuse synchronously");
    assert!(result["isError"] == true && !result.to_string().contains("fixture-value"));
}

#[tokio::test]
async fn p18_full_access_still_requires_exact_main_grant_and_current_scope() {
    let scene = stage(true).await;
    let mut area = locked(&scene.slot);
    assert!(area.stream.as_ref().unwrap().events.iter().any(|p| matches!(&p.event,
        Output::External { service, tool, read_only:true, .. } if service == "ZoneCode" && tool == LIST)));
    for (key, value) in [
        ("projectId", json!(Uuid::new_v4())),
        ("generation", json!(999)),
        ("executionId", json!(Uuid::new_v4())),
        ("queueId", json!(Uuid::new_v4())),
        ("chatArea", json!("parallel")),
        ("modelRequestId", json!(Uuid::new_v4())),
        ("parent_tool_use_id", json!("other")),
        ("session_id", json!(Uuid::new_v4())),
    ] {
        let mut wrong = callback(ID, 1);
        wrong["request"][key] = value;
        denied(&mut area, &wrong);
    }
    for name in [
        "credential_create",
        "credential_update",
        "http_fetch",
        "credential_list_extra",
    ] {
        let mut wrong = callback(ID, 2);
        wrong["request"]["message"]["params"]["name"] = name.into();
        denied(&mut area, &wrong);
    }
    let mut changed = callback(ID, 3);
    changed["request"]["message"]["params"]["arguments"] = json!({});
    denied(&mut area, &changed);
    denied(&mut area, &callback("another", 4));
    area.state.context_generation += 1;
    denied(&mut area, &callback(ID, 5));
    area.state.context_generation -= 1;
    let result = area.invoke_http(&callback(ID, 6)).unwrap();
    assert!(result["isError"] == false && !result.to_string().contains("fixture-value"));
    let text = result["content"][0]["text"].as_str().unwrap();
    let view: Value = serde_json::from_str(text).unwrap();
    let row = &view["rows"][0];
    assert!(
        row["id"] == "entry"
            && row["enabled"] == true
            && row["key"] == "Authorization"
            && row["source"] == "user"
            && row["revision"].is_string()
    );
    for key in ["value", "projectId", "identity", "authority", "parent"] {
        assert!(row.get(key).is_none());
    }
    denied(&mut area, &callback(ID, 7));
}

#[tokio::test]
async fn p18_filters_can_only_narrow_the_current_project() {
    let scene = stage(true).await;
    let mut area = locked(&scene.slot);
    let claim = area
        .credential_claim(scene.owner, ModelRole::Normal)
        .unwrap();
    let claim = credentials::filter(&mut vec![json!({"name": LIST_NAME})], Some(claim)).unwrap();
    for (i, (input, expected)) in [
        (json!({}), 1),
        (json!({"domain":"example.invalid"}), 1),
        (json!({"domain":"invalid"}), 0),
        (
            json!({"domain":"child.example.invalid","search":"entry"}),
            0,
        ),
        (json!({"domain":"example.invalid","search":"EnTrY"}), 1),
        (json!({"search":"SEARCHABLE"}), 1),
        (json!({"search":"fixture-value"}), 0),
        (json!({"search":"Authorization"}), 0),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("filter-{i}");
        let request = Uuid::new_v4();
        let stream = area.stream.as_mut().unwrap();
        let answer = Answer {
            calls: vec![Call {
                id: id.clone(),
                name: LIST_NAME.into(),
                arguments: input.clone(),
            }],
            ..Default::default()
        };
        stream.observe_request(scene.owner, request, None, false, RequestSignal::Sending);
        stream.bind_calls(request, &answer.calls, &scene.store, false, Some(&claim));
        stream.observe_request(
            scene.owner,
            request,
            None,
            false,
            RequestSignal::Completed(&answer),
        );
        let mut event = callback(&id, 1);
        event["request"]["message"]["params"]["arguments"] = input;
        let response = area.invoke_http(&event).unwrap();
        let content = response["content"][0]["text"].as_str().unwrap();
        let view: Value = serde_json::from_str(content).unwrap();
        assert_eq!(view["rows"].as_array().unwrap().len(), expected);
        assert!(!content.contains("fixture-value"));
    }
}

#[tokio::test]
async fn p18_no_prompt_denial_withdrawal_and_changed_version_never_release_data() {
    for reason in ["missing", "denied", "withdrawn", "edited", "allowed"] {
        let scene = stage(false).await;
        let r = &scene.r;
        if reason != "missing" {
            let mut mismatch = control("different");
            mismatch["request"]["input"] = json!({});
            locked(&scene.slot).apply(&mismatch).unwrap();
            locked(&scene.slot).apply(&control("permission")).unwrap();
            locked(&scene.slot).apply(&control("duplicate")).unwrap();
            assert_eq!(
                locked(&scene.slot)
                    .stream
                    .as_ref()
                    .unwrap()
                    .events
                    .iter()
                    .filter(|p| matches!(p.event, Output::Permission { .. }))
                    .count(),
                1
            );
            if reason == "withdrawn" {
                locked(&scene.slot)
                    .apply(&json!({"type":"control_cancel_request","request_id":"permission"}))
                    .unwrap();
            } else {
                if reason == "edited" {
                    seed(&scene.store, scene.owner.project_id, "new-item", "other");
                }
                let decision = if reason == "denied" {
                    ControlDecision::Deny
                } else {
                    ControlDecision::Allow
                };
                assert!(
                    r.answer_confirmed(scene.owner, "permission", decision)
                        .await
                        .is_some()
                );
            }
            assert!(
                r.answer_confirmed(scene.owner, "permission", ControlDecision::Allow)
                    .await
                    .is_none()
            );
        }
        let mut area = locked(&scene.slot);
        let result = area.invoke_http(&callback(ID, 1)).unwrap();
        assert_eq!(result["isError"], reason != "allowed", "{reason}");
        if reason == "edited" {
            assert!(result.to_string().contains("staleRevision"));
        }
        denied(&mut area, &callback(ID, 2));
    }
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET points to copied CLI and node binaries; loopback only"]
async fn installed_project_credential_list() {
    let (tmp, store, [p, other], _) = setup();
    let key = (p.project_id, Area::Main);
    assert_eq!(store.unlock_vault(false), "ready");
    let marker = Uuid::new_v4().to_string();
    seed(&store, key.0, "approved-entry", &marker);
    seed(&store, other.project_id, "foreign-entry", &marker);
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let listener = toolbar::local(&store);
    let model = thread::spawn(move || {
        for n in [0, 2, 4] {
            let (socket, body) = read_request(&listener);
            let offered = body["tools"].as_array().unwrap();
            assert!(offered.iter().any(|t| t["name"] == LIST_NAME));
            assert!(
                !offered
                    .iter()
                    .any(|t| t["name"].as_str().is_some_and(|name| name
                        .starts_with(http_tool::PREFIX)
                        && name != LIST_NAME
                        && name != CREATE_NAME
                        && name != http_tool::UPDATE_NAME
                        && name != http_tool::NAME))
            );
            assert!(!body.to_string().contains(&marker));
            upstream(socket, n, Some((LIST_NAME, args())), "");
            let (socket, body) = read_request(&listener);
            assert!(!body.to_string().contains(&marker));
            let last = body["messages"].as_array().unwrap().last().unwrap();
            let result = last["content"]
                .as_array()
                .unwrap()
                .iter()
                .find(|part| part["tool_use_id"] == format!("toolu_site_{n}"))
                .unwrap();
            let text = result["content"].to_string();
            assert!(!text.contains("foreign-entry"));
            assert_eq!(
                text.contains("approved-entry"),
                n != 2,
                "unexpected projection at turn {n}"
            );
            upstream(socket, n + 1, None, "done");
        }
    });
    let r = Runtimes::default();
    r.configure(Some(environment::Program::fixture(&tools)));
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::AcceptEdits),
        )
        .unwrap();
    r.open(&store, &store.recover_open().unwrap(), key.0);
    for (index, text) in ["list", "decline", "list again"].into_iter().enumerate() {
        if index == 2 {
            store
                .change_policy(
                    key.0,
                    key.1,
                    PolicyChange::PermissionMode(Permission::BypassPermissions),
                )
                .unwrap();
        }
        let target = fifo::target(&r, &store, key);
        let owner = r
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap();
        let first = streaming::until(&r, owner, |e| {
            matches!(e, Output::Permission { .. } | Output::Terminal { .. })
        })
        .await;
        let prompt = first.iter().find_map(|p| match &p.event {
            Output::Permission {
                request_id,
                name,
                input,
            } if name == LIST_NAME && input == &args() => Some(request_id),
            _ => None,
        });
        assert_eq!(
            prompt.is_some(),
            index != 2,
            "credential prompt mismatch at turn {index}"
        );
        if let Some(id) = prompt {
            let decision = if index == 0 {
                ControlDecision::Allow
            } else {
                ControlDecision::Deny
            };
            assert!(r.answer_confirmed(owner, id, decision).await.is_some());
        }
        let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(
            packets.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
        assert!(packets.iter().any(|p| matches!(&p.event,Output::External{service,tool,read_only:true,..} if service=="ZoneCode" && tool==LIST)));
        wait(&r, key, Status::Idle);
    }
    model.join().unwrap();
    r.shutdown();
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET, private CLI, synthetic model and disposable workflow"]
async fn installed_project_credential_roles() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    assert_eq!(store.unlock_vault(false), "ready");
    seed(&store, key.0, "step-entry", "only-in-vault");
    store
        .change_policy(key.0, key.1, PolicyChange::Subagents(true))
        .unwrap();
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let listener = toolbar::local(&store);
    let model = thread::spawn(move || {
        for n in 0..9 {
            let (socket, body) = read_request(&listener);
            let listed = body["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["name"] == LIST_NAME));
            assert_eq!(
                listed,
                matches!(n, 0 | 2 | 6 | 7),
                "wrong credential offer on request {n}"
            );
            let can_create = body["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["name"] == CREATE_NAME));
            assert_eq!(can_create, listed, "wrong fill offer on request {n}");
            let can_update = body["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["name"] == http_tool::UPDATE_NAME));
            assert_eq!(can_update, listed, "wrong update offer on request {n}");
            assert!(!body.to_string().contains("only-in-vault"));
            let last = body["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .to_string();
            match n {
                0 => upstream(
                    socket,
                    n,
                    Some((
                        "Agent",
                        json!({"description":"check","prompt":"Read the local fixture","subagent_type":"general-purpose"}),
                    )),
                    "",
                ),
                1 => {
                    assert!(last.contains("Read the local fixture"));
                    assert!(
                        body["tools"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|t| t["name"] == http_tool::NAME)
                    );
                    upstream(socket, n, None, "child ready");
                }
                2 => upstream(socket, n, None, "ready"),
                3 => {
                    assert!(last.contains("<summary>"));
                    upstream(socket, n, None, "<summary>Ready.</summary>");
                }
                4 => upstream(
                    socket,
                    n,
                    Some((
                        &format!("{}{}", task_mcp::PREFIX, task_mcp::CREATE),
                        json!({
                    "workflow":{"title":"Check","summary":"Only metadata","tasks":[{"id":"A","title":"List","description":"Metadata only","status":"pending"}]},
                    "planningDocumentPath":"","originalUserPrompt":"local check"}),
                    )),
                    "",
                ),
                5 => upstream(socket, n, None, "planned"),
                6 => {
                    assert!(last.contains("taskId"));
                    upstream(socket, n, Some((LIST_NAME, args())), "");
                }
                7 => {
                    assert!(last.contains("step-entry"));
                    upstream(
                        socket,
                        n,
                        Some((
                            &format!("{}{}", task_mcp::PREFIX, task_mcp::UPDATE),
                            json!({"updates":[{"taskId":"A","status":"completed"}]}),
                        )),
                        "",
                    );
                }
                _ => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, "finished");
                }
            }
        }
    });
    let r = Runtimes::default();
    r.configure(Some(environment::Program::fixture(&tools)));
    r.open(&store, &store.recover_open().unwrap(), key.0);
    for text in ["delegate", "/compact"] {
        let target = fifo::target(&r, &store, key);
        let owner = r
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap();
        let history = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(
            history.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
        wait(&r, key, Status::Idle);
    }
    let target = fifo::target(&r, &store, key);
    let mut flow = fifo::input(&store, target, "@llsccai-task local check");
    flow.workflow = true;
    let submitted = r.submit_text(&store, flow).unwrap();
    let q = fifo::saved(&store, target, |q| {
        q.paused.is_some()
            || q.results
                .iter()
                .any(|row| row["itemId"] == json!(submitted.item_id))
    });
    assert!(q.paused.is_none() && q.items.is_empty());
    model.join().unwrap();
    r.shutdown();
}

#[tokio::test]
async fn p13_roles_phases_and_unoffered_tools_fail_at_each_boundary() {
    let scene = stage(true).await;
    let mut area = locked(&scene.slot);
    let owner = scene.owner;
    let offered = area.credential_claim(owner, ModelRole::Normal).unwrap();
    assert!(
        area.credential_claim(owner, ModelRole::Compaction)
            .is_none()
    );
    assert!(area.credential_claim(owner, ModelRole::TaskFlow).is_none());
    let names = || {
        vec![
            json!({"name":http_tool::NAME}),
            json!({"name":LIST_NAME}),
            json!({"name":"mcp__llsccaiHttp__credential_create"}),
            json!({"name":"mcp__llsccaiHttp__credential_update"}),
        ]
    };
    let mut tools = names();
    assert!(credentials::filter(&mut tools, Some(offered.clone())).is_some());
    assert_eq!(tools.len(), 4);
    assert_eq!(tools[2]["name"], CREATE_NAME);
    assert_eq!(tools[3]["name"], http_tool::UPDATE_NAME);
    let mut tools = names();
    assert!(credentials::filter(&mut tools, None).is_none());
    assert_eq!(tools, [json!({"name":http_tool::NAME})]);
    assert!(credentials::filter(&mut tools, Some(offered.clone())).is_none());
    let change = |area: &mut Instance, key: &str, value: Value| {
        area.queue.as_mut().unwrap().items[0][key] = value
    };
    change(&mut area, "autoCompacting", json!(true));
    assert!(area.credential_claim(owner, ModelRole::Normal).is_none());
    denied(&mut area, &callback(ID, 1));
    change(&mut area, "autoCompacting", json!(false));
    change(&mut area, "taskFlow", json!(true));
    change(&mut area, "modelRole", json!("taskFlow"));
    change(&mut area, "flowDone", json!(0));
    assert!(area.credential_claim(owner, ModelRole::TaskFlow).is_none());
    denied(&mut area, &callback(ID, 2));
    change(&mut area, "stepPrompt", json!("CC task flow · 1/1"));
    change(
        &mut area,
        "plan",
        json!({"title":"test","summary":"","tasks":[{"id":"one","title":"step","description":"","status":"in_progress"}]}),
    );
    change(
        &mut area,
        "flowAttempt",
        json!({"executionId":owner.execution_id,"stepId":"one","initial":"in_progress"}),
    );
    assert!(area.credential_claim(owner, ModelRole::TaskFlow).is_some());
    assert!(!area.current_credential_claim(&offered));
    change(
        &mut area,
        "flowAttempt",
        json!({"executionId":owner.execution_id,"stepId":"one","observed":"completed"}),
    );
    assert!(area.credential_claim(owner, ModelRole::TaskFlow).is_none());
    let stream = area.stream.as_mut().unwrap();
    let main = stream.trace.latest_main().unwrap();
    let child = Call {
        id: "child".into(),
        name: LIST_NAME.into(),
        arguments: args(),
    };
    stream.http.bind(
        Uuid::new_v4(),
        Some((ID.into(), main)),
        &[child],
        Some(&offered),
    );
    assert!(stream.http.credential("child").is_none());
    let request = Uuid::new_v4();
    let answer = Answer {
        calls: vec![Call {
            id: "unoffered".into(),
            name: LIST_NAME.into(),
            arguments: args(),
        }],
        ..Default::default()
    };
    stream.observe_request(owner, request, None, false, RequestSignal::Sending);
    stream.bind_calls(request, &answer.calls, &scene.store, false, None);
    stream.observe_request(
        owner,
        request,
        None,
        false,
        RequestSignal::Completed(&answer),
    );
    assert!(stream.http.credential("unoffered").is_none());
    denied(&mut area, &callback("unoffered", 3));
}

#[tokio::test]
async fn p14_plain_http_list_and_user_fill_are_declared() {
    let definitions = http_tool::definitions();
    let tools = definitions.as_array().unwrap();
    assert_eq!(tools.len(), 4);
    assert_eq!(tools[3]["name"], http_tool::UPDATE);
    let update = &tools[3]["inputSchema"];
    assert_eq!(update["required"], json!(["id", "revision"]));
    assert_eq!(update["additionalProperties"], false);
    assert_eq!(update["properties"].as_object().unwrap().len(), 6);
    for key in [
        "id",
        "revision",
        "name",
        "description",
        "urlPrefix",
        "reference",
    ] {
        assert_eq!(update["properties"][key]["type"], "string");
    }
    assert_eq!(tools[2]["name"], http_tool::CREATE);
    assert_eq!(
        tools[2]["inputSchema"]["properties"]["reference"]["type"],
        "string"
    );
    assert!(
        !tools[2]["inputSchema"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|key| key == "reference")
    );
    for key in ["value", "source", "prefix", "projectId"] {
        assert!(tools[2]["inputSchema"]["properties"].get(key).is_none());
    }
    assert_eq!(tools[0]["name"], http_tool::FETCH);
    assert_eq!(
        tools[0]["inputSchema"]["properties"]["credential"]["type"],
        "string"
    );
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["url"]));
    assert_eq!(tools[1]["name"], LIST);
    assert_eq!(tools[1]["inputSchema"]["additionalProperties"], false);
    for invalid in [
        json!({"projectId":"foreign"}),
        json!({"value":"x"}),
        json!({"domain":null}),
        json!({"search":[]}),
        json!({"prefix":"x"}),
        json!({"source":"user"}),
        json!({"domain":"example.invalid/path"}),
        json!({"domain":"example.invalid:8443"}),
        json!({"domain":"example.invalid."}),
    ] {
        assert!(!credentials::valid(&invalid));
    }
    let scene = stage(true).await;
    let mut area = locked(&scene.slot);
    for method in ["GET", "HEAD"] {
        let mut event = callback("child", 1);
        let params = &mut event["request"]["message"]["params"];
        params["name"] = http_tool::FETCH.into();
        params["arguments"] = json!({"url":"https://example.invalid/","options":{"method":method},"credential":"entry"});
        let result = area.invoke_http(&event).unwrap();
        assert!(result.to_string().contains(credentials::DENIED));
    }
    let stream = area.stream.as_mut().unwrap();
    assert!(stream.take_http(ID, LIST_NAME, &args()).is_none());
    stream.finish_delivery(stream.trace.latest_main().unwrap(), false);
    denied(&mut area, &callback(ID, 2));
}

/// Intercept the original input worker's channel between reservation, write admission and
/// acknowledgement. No test-only timing hooks in the runtime, no sleeps or synthetic grants.
#[tokio::test]
async fn p18_early_callback_waits_for_flush_and_checkpoint_once() {
    use crate::storage::tests::{Fault, inject};
    use std::sync::mpsc;
    for outcome in [
        "allow",
        "cancel-rpc",
        "cancel-control",
        "cancel-request",
        "failed-write",
        "failed-checkpoint",
        "close",
        "changed-frame",
    ] {
        let scene = stage(false).await;
        let (tx, rx) = mpsc::sync_channel(8);
        let saved = {
            let mut area = locked(&scene.slot);
            area.apply(&control("approval")).unwrap();
            std::mem::replace(&mut area.process.as_mut().unwrap().input, tx)
        };
        let receipt = scene
            .r
            .reserve_checked_answer(scene.owner, "approval", ControlDecision::Allow, None)
            .unwrap();
        let (mut frame, owner) = rx.try_recv().unwrap();
        assert_eq!(owner, Some(scene.owner));
        let mut area = locked(&scene.slot);
        if outcome == "changed-frame" {
            frame["response"]["response"]["updatedInput"] = json!({});
        }
        assert!(area.prepare_control_write(scene.owner, &mut frame));
        if outcome == "changed-frame" {
            assert_eq!(frame["response"]["response"]["behavior"], "deny");
        } else {
            assert!(area.invoke_http(&callback(ID, 1)).is_none());
            denied(&mut area, &callback(ID, 2));
            assert!(rx.try_recv().is_err());
        }
        match outcome {
            "cancel-rpc" => area.apply(&json!({"type":"control_request","request_id":"cancel","request":{
                "subtype":"mcp_message","server_name":http_tool::SERVER,"message":{"method":"notifications/cancelled","params":{"requestId":1}}}})).unwrap(),
            "allow" => {
                let calls=&mut area.stream.as_mut().unwrap().http;
                calls.withdraw(&json!(1),Some(crate::browser_tool::SERVER));
                calls.withdraw(&json!("approval"),Some(http_tool::SERVER));
                calls.withdraw(&json!("rpc-1"),Some(http_tool::SERVER));
            }
            "cancel-request" => area.apply(&json!({"type":"control_cancel_request","request_id":"rpc-1"})).unwrap(),
            "cancel-control" => area.apply(&json!({"type":"control_cancel_request","request_id":"approval"})).unwrap(),
            "close" => area.flow_closing = true,
            _=>{}
        }
        if outcome == "cancel-rpc" {
            assert!(
                rx.try_recv().unwrap().0["response"]["response"]
                    .get("mcp_response")
                    .is_none()
            );
        }
        match outcome {
            "failed-write" => area.receive(scene.owner.generation, Err(Failure::Exited)),
            "failed-checkpoint" => inject("queue.json", Fault::Replace, || {
                assert!(area.control_written(scene.owner, &frame).is_err());
                area.fail(Failure::Preparation);
            }),
            _ => area.control_written(scene.owner, &frame).unwrap(),
        }
        if matches!(outcome, "allow" | "close") {
            let result = rx.try_recv().unwrap().0;
            assert_eq!(result["response"]["request_id"], "rpc-1");
            let rpc = &result["response"]["response"]["mcp_response"];
            assert_eq!(rpc["id"], 1);
            assert_eq!(rpc["result"]["isError"], outcome != "allow");
        }
        assert!(rx.try_recv().is_err(), "unexpected result for {outcome}");
        if outcome == "close" {
            // A cancelled close must never restore a previously rejected permission.
            area.flow_closing = false;
        }
        denied(&mut area, &callback(ID, 3));
        if let Some(process) = &mut area.process {
            process.input = saved;
        }
        drop(receipt);
        assert!(!scene.home.join("sdk-results.jsonl").exists());
    }
}

#[tokio::test]
async fn p18_no_reuse_across_turns_and_no_grant_after_stop() {
    let scene = stage(true).await;
    let mut area = locked(&scene.slot);
    let claim = area
        .credential_claim(scene.owner, ModelRole::Normal)
        .unwrap();
    let claim = credentials::filter(&mut vec![json!({"name": LIST_NAME})], Some(claim)).unwrap();
    let calls = &mut area.stream.as_mut().unwrap().http;
    let mut later = crate::runtime::http_mcp::Calls::default();
    later.credential_ids = std::mem::take(&mut calls.credential_ids);
    let repeated = Call {
        id: ID.into(),
        name: LIST_NAME.into(),
        arguments: args(),
    };
    later.bind(Uuid::new_v4(), None, &[repeated], Some(&claim));
    assert!(later.credential(ID).is_none());
    area.interrupt_once().unwrap();
    assert!(area.stream.as_ref().unwrap().http.credential(ID).is_none());
    denied(&mut area, &callback(ID, 1));
}

#[test]
fn p18_archive_omits_only_credential_pairs_in_all_three_wire_shapes() {
    let marker = Uuid::new_v4().to_string();
    for name in [LIST_NAME, CREATE_NAME, http_tool::UPDATE_NAME] {
        for mut body in [
            json!({"messages":[{"role":"assistant","content":[{"type":"tool_use","id":"a","name":name,"input":{"search":marker}}]},
           {"role":"user","content":[{"type":"tool_result","tool_use_id":"a","content":[{"type":"text","text":marker}]},
           {"type":"tool_result","tool_use_id":"b","content":"keep"}]}]}),
            json!({"messages":[{"role":"assistant","tool_calls":[{"id":"a","function":{"name":name,"arguments":marker}}]},
           {"role":"tool","tool_call_id":"a","content":marker},{"role":"tool","tool_call_id":"b","content":"keep"}]}),
            json!({"input":[{"type":"function_call","call_id":"a","name":name,"arguments":marker},
           {"type":"function_call_output","call_id":"a","output":marker},{"type":"function_call_output","call_id":"b","output":"keep"}]}),
        ] {
            credentials::omit_from_copy(&mut body);
            assert!(!body.to_string().contains(&marker));
            assert!(body.to_string().contains("keep"));
        }
    }
}
