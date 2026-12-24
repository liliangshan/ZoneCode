//! Real CLI, local Messages fixture and disposable private stores only.
use super::{
    controls::installed::upstream,
    fifo::{input, saved, target},
    streaming::read_request,
    *,
};
use crate::storage::{PolicyChange, Protocol, ProviderEdit};
use std::net::TcpListener;
mod cc_flow;

pub(super) fn local(store: &Store) -> TcpListener {
    local_with(store, Protocol::Anthropic)
}

pub(super) fn local_with(store: &Store, protocol: Protocol) -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                models: row.models,
                protocol,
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

/// Check the real Read payload, not a filename or a model's claim that an image was read.
#[tokio::test]
#[ignore = "uses the pinned CLI with a disposable PNG and a loopback model"]
async fn installed_read_image() {
    let (_temp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let file = p.path.join("test-image.png");
    fs::write(&file, attachments::pixel(42)).unwrap();
    let listener = local(&store);
    let worker = thread::spawn(move || {
        let (socket, _) = read_request(&listener);
        upstream(socket, 0, Some(("Read", json!({"file_path":file}))), "");
        let (socket, _) = read_request(&listener);
        upstream(socket, 1, None, "Read completed");
    });
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(crate::storage::Permission::BypassPermissions),
        )
        .unwrap();
    let r = Runtimes::default();
    r.configure(environment::stage_fixture(&store).unwrap().program);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let t = target(&r, &store, key);
    let owner = r
        .submit_text(&store, input(&store, t, "read the local PNG"))
        .unwrap()
        .execution
        .unwrap();
    let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
    let content = packets
        .iter()
        .find_map(|p| match &p.event {
            Output::ToolResult {
                id,
                failed: false,
                content,
                ..
            } if id == "toolu_site_0" => Some(content),
            _ => None,
        })
        .expect("no successful Read result");
    let parts = content.as_array().expect("Read must return typed blocks");
    assert!(parts.iter().any(|b| {
        b["type"] == "image"
            && b["source"]["type"] == "base64"
            && b["source"]["media_type"] == "image/png"
            && b["source"]["data"]
                .as_str()
                .is_some_and(|s| s.starts_with("iVBORw0KGgo"))
    }));
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    worker.join().unwrap();
    r.shutdown();
}

#[tokio::test]
#[ignore = "uses the private pinned CLI and local model"]
async fn installed_toolbar() {
    let (_temp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let listener = local(&store);
    let worker = thread::spawn(move || {
        for n in 0..11 {
            let (socket, body) = read_request(&listener);
            let names = body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["name"].as_str().unwrap())
                .collect::<Vec<_>>();
            let last = body["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .to_string();
            println!("{n} tools={names:?}");
            let task = names.iter().find(|v| v.starts_with(task_mcp::PREFIX));
            assert_eq!(task.is_some(), n < 6);
            if n == 7 {
                let agent = body["tools"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["name"] == "Agent")
                    .unwrap();
                assert!(
                    agent["input_schema"]["properties"]
                        .get("run_in_background")
                        .is_none()
                );
            }
            assert_eq!(names.contains(&"Agent"), matches!(n, 7 | 9));
            match n {
                0 => upstream(
                    socket,
                    n,
                    Some((
                        task.unwrap(),
                        json!({"workflow":{"title":"Verify","summary":"Two steps","tasks":[{"id":"A-1","title":"One","description":"Check one","status":"pending"},{"id":"B-2","title":"Two","description":"Check two","status":"pending"}]},"originalUserPrompt":"local plan","planningDocumentPath":""}),
                    )),
                    "",
                ),
                2 | 4 => {
                    let id = if n == 2 { "A-1" } else { "B-2" };
                    assert!(last.contains(id));
                    upstream(
                        socket,
                        n,
                        Some((
                            task.unwrap(),
                            json!({"updates":[{"taskId":id,"status":"completed"}]}),
                        )),
                        "",
                    );
                }
                1 | 3 | 5 => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, "recorded");
                }
                7 => upstream(
                    socket,
                    n,
                    Some((
                        "Agent",
                        json!({"description":"Check local example","prompt":"Return the local example result","subagent_type":"general-purpose"}),
                    )),
                    "",
                ),
                8 => {
                    assert!(last.contains("local example result"));
                    upstream(socket, n, None, "CHILD_RESULT");
                }
                9 => {
                    assert!(last.contains("CHILD_RESULT"));
                    upstream(socket, n, None, "Parent completed");
                }
                _ => upstream(socket, n, None, "ordinary"),
            }
        }
    });
    let r = isolated_runtime(&store);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let state = wait(&r, key, Status::Idle);
    let t = target(&r, &store, key);
    let mut flow = input(&store, t, "@llsccai-task local plan");
    flow.workflow = true;
    r.submit_text(&store, flow).unwrap();
    // Each committed handoff has its own bounded wait, independent of planning time.
    for n in 1..=2 {
        let step = saved(&store, t, |q| {
            q.paused.is_some()
                || q.submissions[0]["attempts"]
                    .as_array()
                    .is_some_and(|a| a.len() >= n)
        });
        assert!(step.paused.is_none());
        assert!(step.results.is_empty());
    }
    let q = saved(&store, t, |q| q.paused.is_some() || !q.results.is_empty());
    assert!(q.items.is_empty(), "did not settle: {:?}", q.paused);
    assert_eq!(q.results.len(), 1);
    assert_eq!(q.submissions[0]["attempts"].as_array().unwrap().len(), 3);
    let batch = &json!(q)["displayBatch"];
    assert_eq!(batch["rows"].as_array().unwrap().len(), 1);
    assert_eq!(batch["rows"][0]["resultPreview"], "recorded");
    assert_eq!(
        batch["rows"][0]["terminalRef"]["executionId"],
        q.results[0]["executionId"]
    );
    let rows = store.history(key.0, key.1).unwrap();
    let traces: Vec<_> = rows
        .iter()
        .filter_map(|r| r.request_trace.as_ref())
        .collect();
    assert_eq!(traces.len(), 3);
    assert!(traces[..2].iter().all(|r| r.final_segments.is_empty()));
    assert_eq!(traces[2].final_segments.len(), 1);
    assert_eq!(rows.iter().filter(|r| r.role == "user").count(), 1);
    assert!(traces.iter().all(|trace| {
        trace
            .task
            .as_ref()
            .is_some_and(|t| t.anchor_id == traces[0].execution_id)
    }));
    assert!(
        traces[..2]
            .iter()
            .all(|trace| trace.task.as_ref().unwrap().phase == presentation::Phase::BetweenSteps)
    );
    assert_eq!(
        traces[2].task.as_ref().unwrap().phase,
        presentation::Phase::Succeeded
    );
    let labels = ["用户", "助手", "完成", "失败", "取消", "未知"].map(str::to_owned);
    let md = history_markdown(
        &store,
        &store.recover_open().unwrap(),
        key.0,
        key.1,
        &labels,
    )
    .unwrap();
    assert_eq!(md.matches("## 助手").count(), 1);
    assert_eq!(md.matches("## 用户").count(), 1);
    assert_eq!(md.matches("recorded").count(), 3);
    assert!(!md.contains("CC task flow · ") && !md.contains("taskId") && !md.contains("mcp__"));
    let raw = fs::read_to_string(
        profile(&store, key)
            .parent()
            .unwrap()
            .join("messages.jsonl"),
    )
    .unwrap();
    assert!(
        !raw.contains("CC task flow · ")
            && !raw.contains("originalUserPrompt")
            && !raw.contains("planningDocumentPath")
    );
    for enabled in [false, true, false] {
        store
            .change_policy(key.0, key.1, PolicyChange::Subagents(enabled))
            .unwrap();
        let owner = r
            .submit_text(&store, input(&store, t, "local followup"))
            .unwrap()
            .execution
            .unwrap();
        let history = streaming::until(&r, owner, |e| {
            matches!(e, Output::Permission { .. } | Output::Terminal { .. })
        })
        .await;
        if let Output::Permission {
            request_id, name, ..
        } = &history.last().unwrap().event
        {
            assert_eq!(name, "Agent");
            r.answer_confirmed(owner, request_id, ControlDecision::Allow)
                .await
                .unwrap();
        }
        let end = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(
            matches!(
                end.last().unwrap().event,
                Output::Terminal {
                    outcome: TurnOutcome::Succeeded
                }
            ),
            "{:?}",
            end.last()
        );
        if enabled {
            let rows = store.history(key.0, key.1).unwrap();
            let trace = rows
                .iter()
                .filter_map(|r| r.request_trace.as_ref())
                .find(|t| t.execution_id == owner.execution_id)
                .unwrap();
            assert_eq!(trace.requests.len(), 3);
            assert_eq!(
                trace.requests[1].origin,
                crate::runtime::presentation::Origin::Child
            );
            let terminal = end.last().unwrap().activity.unwrap();
            assert!(!terminal.counting);
            assert_eq!(terminal.owner, owner);
            assert!(terminal.last_model_response_at_ms.is_some());
            assert!(end.iter().all(|packet| packet.model_request_id
                != Some(trace.requests[1].model_request_id)
                || packet.activity.is_none()));
            assert!(end.iter().any(
                |packet| matches!(&packet.event, Output::Tool{name,input:None,..} if name=="Agent")
                    && packet.activity.is_some()
            ));
            assert!(trace.requests[1].parent_call_id.is_some());
            assert!(trace.requests.iter().all(|r| r.usage.is_some()));
            assert_eq!(
                trace
                    .spans
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect::<String>(),
                "Parent completed"
            );
            assert_eq!(trace.final_segments.len(), 1);
            assert_eq!(
                trace.spans.last().unwrap().model_request_id,
                Some(trace.requests[2].model_request_id)
            );
        }
        assert_eq!(wait(&r, key, Status::Idle).pid, state.pid);
    }
    worker.join().unwrap();
}

#[test]
fn no_tool_means_paused_and_versioned_clear_only() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 8);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let mut flow = input(&store, t, "@llsccai-task local work");
    flow.workflow = true;
    let receipt = r.submit_text(&store, flow).unwrap();
    let q = saved(&store, t, |q| q.paused.is_some());
    assert_eq!(q.paused.as_deref(), Some("failed"));
    // A missing planning call is not a transport failure. Preserve the physical
    // outcome while pausing the logical task without spending a retry.
    assert_eq!(q.submissions[0]["attempts"][0]["status"], "succeeded");
    assert_eq!(
        q.submissions[0]["attempts"][0]["disposition"],
        "creationFailed"
    );
    assert_eq!(q.items[0]["flowDone"], 0);
    assert!(q.results.is_empty());
    let clear = |version| QueueAction::ClearFlow {
        version,
        item_id: receipt.item_id,
        revision: q.items[0]["revision"].as_u64().unwrap(),
    };
    assert!(r.change_queue(&store, t, clear(q.version - 1)).is_err());
    r.change_queue(&store, t, clear(q.version)).unwrap();
    let q = saved(&store, t, |q| q.items.is_empty());
    assert!(q.paused.is_none());
    assert!(q.results.is_empty());
    r.shutdown();
}
#[test]
fn subagents_are_not_an_inherited_grant() {
    let (_tmp, store, [p, b], _) = setup();
    let enabled = |id, area| {
        store
            .request_settings(id, area, |prefs, _| Ok(prefs.policy()?.subagents))
            .unwrap()
    };
    assert!(!enabled(p.project_id, Area::Main));
    store
        .change_policy(p.project_id, Area::Main, PolicyChange::Subagents(true))
        .unwrap();
    store
        .change_policy(p.project_id, Area::Main, PolicyChange::AutoCompact(true))
        .unwrap();
    assert!(enabled(p.project_id, Area::Main));
    assert!(!enabled(p.project_id, Area::Parallel));
    assert!(!enabled(b.project_id, Area::Main));
}
