//! Exercise the real stream reducer independently of SDK and provider timing.
use super::*;
use crate::providers::{Answer, BoundRequest, Call, ModelRole, RequestSignal, Usage};
use crate::runtime::presentation::{SavedTrace, State as RequestState};

const FINAL: &str = "答案\n```js\nlet n = 42;\n```\n解释";

fn response(socket: &mut TcpStream, protocol: Protocol, n: usize) {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let text = if n == 3 { FINAL } else { "检查文件" };
    let calls: &[(&str, &str)] = match n {
        1 => &[("c1", "Read")],
        2 => &[("c2", "Bash"), ("c3", "Read")],
        _ => &[],
    };
    let usage = match n {
        1 => {
            json!({"input_tokens":if protocol==Protocol::Anthropic {3000}else{26000},"cache_read_input_tokens":22000,"cache_creation_input_tokens":1000,"output_tokens":24})
        }
        2 => json!({"input_tokens":14}),
        _ => {
            json!({"input_tokens":22,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"output_tokens":4})
        }
    };
    match protocol {
        Protocol::Anthropic => {
            event(
                socket,
                json!({"type":"message_start","message":{"id":format!("native-{n}"),"usage":usage}}),
            );
            event(
                socket,
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            );
            event(
                socket,
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
            );
            event(socket, json!({"type":"content_block_stop","index":0}));
            for (i, (id, name)) in calls.iter().enumerate() {
                event(
                    socket,
                    json!({"type":"content_block_start","index":i+1,"content_block":{"type":"tool_use","id":id,"name":name,"input":{}}}),
                );
                event(
                    socket,
                    json!({"type":"content_block_delta","index":i+1,"delta":{"type":"input_json_delta","partial_json":"{}"}}),
                );
                event(socket, json!({"type":"content_block_stop","index":i+1}));
            }
            event(
                socket,
                json!({"type":"message_delta","delta":{"stop_reason":if calls.is_empty(){"end_turn"}else{"tool_use"}}}),
            );
            event(socket, json!({"type":"message_stop"}));
        }
        Protocol::OpenaiCompatible => {
            let tools:Vec<_>=calls.iter().enumerate().map(|(index,(id,name))|json!({"index":index,"id":id,"type":"function","function":{"name":name,"arguments":"{}"}})).collect();
            let chunk = json!({"choices":[{"index":0,"delta":{"content":text,"tool_calls":tools},"finish_reason":if calls.is_empty(){"stop"}else{"tool_calls"}}]});
            let stats = json!({"choices":[],"usage":usage});
            write!(socket, "data: {chunk}\n\ndata: {stats}\n\ndata: [DONE]\n\n").unwrap();
        }
        Protocol::V1Response => {
            let mut items =
                vec![json!({"type":"message","content":[{"type":"output_text","text":text}]})];
            items.extend(calls.iter().map(|(id,name)|json!({"type":"function_call","call_id":id,"name":name,"arguments":"{}"})));
            event(
                socket,
                json!({"type":"response.output_text.delta","delta":text}),
            );
            event(
                socket,
                json!({"type":"response.completed","response":{"status":"completed","output":items,"usage":usage}}),
            );
        }
    }
}

fn ingest(s: &mut stream::Stream, v: Value) {
    s.ingest(&v, false).unwrap();
}
fn success(text: &str) -> Value {
    json!({"type":"result","subtype":"success","is_error":false,"result":text,"usage":{"input_tokens":999999}})
}

#[tokio::test]
async fn request_trace_three_protocols_three_posts_scoped_stats_and_replay() {
    for protocol in [
        Protocol::Anthropic,
        Protocol::OpenaiCompatible,
        Protocol::V1Response,
    ] {
        let (_dir, store, [project, _], _) = setup();
        let key = (project.project_id, Area::Main);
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
        let worker = std::thread::spawn(move || {
            for n in 1..=3 {
                let (mut socket, _) = match protocol {
                    Protocol::Anthropic => read_request(&listener),
                    Protocol::OpenaiCompatible => read_route(&listener, "chat/completions"),
                    Protocol::V1Response => read_route(&listener, "responses"),
                };
                response(&mut socket, protocol, n);
            }
            listener
        });
        let req = BoundRequest::prepare(&store, key, ModelRole::Normal, "check").unwrap();
        let mut s = stream::Stream::new(key, 1, Uuid::new_v4());
        let owner = s.owner;
        let mut messages = vec![];
        for n in 1..=3 {
            let input = json!({"stream":true,"max_tokens":2048,"tools":[{"name":"Read","input_schema":{"type":"object"}},{"name":"Bash","input_schema":{"type":"object"}}],"messages":[{"role":"user","content":"check"}]});
            let request = Uuid::new_v4();
            let mut bytes = vec![];
            req.relay_checked(
                input,
                &mut bytes,
                &mut Default::default(),
                || panic!(),
                |signal| {
                    s.observe_request(owner, request, None, false, signal);
                    Ok(())
                },
            )
            .await
            .unwrap();
            let wire = String::from_utf8(bytes).unwrap();
            let events: Vec<Value> = wire
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let msg = events[0]["message"]["id"].as_str().unwrap().to_string();
            assert_eq!(s.trace.message(&msg), Some(request));
            messages.push(msg.clone());
            for _ in 0..2 {
                for frame in &events {
                    ingest(&mut s, json!({"type":"stream_event","event":frame}));
                }
                ingest(
                    &mut s,
                    json!({"type":"assistant","message":{"id":msg,"content":[{"type":"text","text":if n==3 {FINAL}else{"检查文件"}}]}}),
                );
            }
            for call in match n {
                1 => vec!["c1", "c1"],
                2 => vec!["c3", "c2", "c3"],
                _ => vec![],
            } {
                ingest(
                    &mut s,
                    json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":call,"content":"ok"}]}}),
                );
            }
        }
        let completed = s.trace.requests[1].completed_at_ms.unwrap();
        let late = json!({"type":"assistant","message":{"id":messages[1],"content":[],"usage":{"input_tokens":777,"output_tokens":9}}});
        ingest(&mut s, late.clone());
        ingest(&mut s, late);
        ingest(&mut s, success(FINAL));
        ingest(&mut s, success(FINAL));
        let body = visible(&s.events);
        assert_eq!(body, format!("检查文件检查文件{FINAL}"));
        assert_eq!(s.trace.requests.len(), 3);
        let rows = &s.trace.requests;
        assert_eq!(
            rows[0].usage,
            Some(Usage {
                input: Some(3000),
                cached: Some(22000),
                cache_write: Some(1000),
                output: Some(24)
            })
        );
        assert_eq!(rows[1].usage_revision, 2);
        assert_eq!(rows[1].completed_at_ms, Some(completed));
        assert!(rows.iter().all(|row| row.completed_at_ms.is_some()));
        assert_eq!(
            rows[1].usage,
            Some(Usage {
                input: Some(14),
                cached: None,
                cache_write: None,
                output: Some(9)
            })
        );
        assert_eq!(rows[2].usage.as_ref().unwrap().cached, Some(0));
        assert_eq!(s.context_tokens, Some(26));
        let mut tools = vec![];
        let mut results = vec![];
        for packet in &s.events {
            match &packet.event {
                Output::Tool {
                    id, input: None, ..
                } => tools.push(id.as_str()),
                Output::ToolResult { id, .. } => results.push(id.as_str()),
                _ => continue,
            }
            assert_eq!(
                packet.model_request_id,
                Some(rows[usize::from(tools.len() > 1)].model_request_id)
            );
        }
        assert_eq!(tools, ["c1", "c2", "c3"]);
        assert_eq!(results, ["c1", "c3", "c2"]);
        assert_eq!(s.final_parts(), [5]);
        let trace = json!(s.trace.saved(&s.events, s.final_parts(), &body).unwrap());
        assert!(!trace.to_string().contains("检查文件"));
        let id = format!("cli-reply-{}", owner.execution_id);
        let loaded = SavedTrace::restore(trace.clone(), &id, &body, true).unwrap();
        assert_eq!(loaded.final_segments, [5]);
        assert_eq!(loaded.requests[1].completed_at_ms, Some(completed));
        let mut legacy = trace.clone();
        legacy["requests"][1]
            .as_object_mut()
            .unwrap()
            .remove("completedAtMs");
        let legacy = SavedTrace::restore(legacy, &id, &body, true).unwrap();
        assert_eq!(legacy.requests[1].completed_at_ms, None);
        assert_eq!(legacy.final_segments, [5]);
        assert_eq!(json!(loaded)["spans"][2]["text"], FINAL);
        assert!(
            SavedTrace::restore(trace.clone(), &id, &body, false)
                .unwrap()
                .final_segments
                .is_empty()
        );
        assert!(SavedTrace::restore(trace, &id, "bad", true).is_none());
        let listener = worker.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

fn record(
    s: &mut stream::Stream,
    msg: &str,
    answer: &str,
    parent: Option<&str>,
    tool: Option<&str>,
) -> Uuid {
    let id = Uuid::new_v4();
    let response = Answer {
        text: answer.into(),
        calls: tool
            .into_iter()
            .map(|id| Call {
                id: id.into(),
                name: "Read".into(),
                arguments: json!({}),
            })
            .collect(),
        usage: Usage {
            input: Some(12),
            ..Default::default()
        },
    };
    for signal in [
        RequestSignal::Sending,
        RequestSignal::Response(msg),
        RequestSignal::Completed(&response),
    ] {
        s.observe_request(s.owner, id, parent, false, signal);
    }
    id
}

#[test]
fn request_trace_final_needs_exclusive_success_and_same_source() {
    for scenario in [
        "failed",
        "cut",
        "tools",
        "conflict",
        "empty",
        "cancel",
        "reuse",
        "late",
        "partial",
        "only-result",
        "ok",
    ] {
        let mut s = journal();
        record(&mut s, "a", "准备", None, Some("tool"));
        ingest(
            &mut s,
            json!({"type":"assistant","message":{"id":"a","content":[{"type":"text","text":"准备"}]}}),
        );
        let msg = if scenario == "reuse" { "a" } else { "b" };
        let id = record(
            &mut s,
            msg,
            FINAL,
            None,
            (scenario == "tools").then_some("c2"),
        );
        let other = Execution {
            generation: 3,
            ..s.owner
        };
        s.observe_request(other, Uuid::new_v4(), None, false, RequestSignal::Sending);
        assert_eq!(s.trace.requests.len(), 2);
        if !matches!(scenario, "empty" | "only-result" | "late") {
            let content = if scenario == "partial" {
                json!([{"type":"text","text":"答案"}])
            } else {
                json!([{"type":"text","text":"答案\n"},{"type":"text","text":"```js\nlet n = 42;\n```\n"},{"type":"text","text":"解释"}])
            };
            ingest(
                &mut s,
                json!({"type":"assistant","message":{"id":msg,"content":content}}),
            );
        }
        match scenario {
            "failed" | "cut" => {
                s.fail_request(id, scenario == "cut");
                assert_ne!(s.trace.requests[1].state, RequestState::Completed);
            }
            "cancel" => s.interrupted = true,
            "late" => ingest(
                &mut s,
                json!({"type":"assistant","executionId":Uuid::new_v4(),"message":{"id":"b","content":[{"type":"text","text":FINAL}]}}),
            ),
            _ => {}
        }
        ingest(
            &mut s,
            success(match scenario {
                "empty" | "late" => "",
                "conflict" => "不同答案",
                _ => FINAL,
            }),
        );
        match scenario {
            "ok" => assert_eq!(s.final_parts(), [1, 2, 3]),
            "partial" | "only-result" => {
                assert!(!s.final_parts().is_empty());
                assert_eq!(visible(&s.events), format!("准备{FINAL}"));
            }
            _ => assert!(s.final_parts().is_empty(), "{scenario}"),
        }
    }
}

#[test]
fn z08_reused_tool_id_preserves_blocks_without_borrowing_results() {
    let mut s = journal();
    let mut requests = Vec::new();
    for msg in ["main-one", "main-two"] {
        let req = record(&mut s, msg, "", None, Some("c1"));
        requests.push(req);
        ingest(&mut s, json!({"type":"message_start","message":{"id":msg}}));
        for _ in 0..2 {
            ingest(
                &mut s,
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"c1","name":"Read","input":{}}}),
            );
            for text in ["{", "}"] {
                ingest(
                    &mut s,
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":text}}),
                );
            }
            ingest(&mut s, json!({"type":"content_block_stop","index":0}));
        }
        ingest(
            &mut s,
            json!({"type":"assistant","message":{"id":msg,"content":[{"type":"tool_use","name":"Read","id":"c1","input":{}}]}}),
        );
        ingest(
            &mut s,
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c1","content":"ok"}]}}),
        );
    }
    let calls: Vec<_> = s
        .events
        .iter()
        .filter_map(|p| match p.event {
            Output::Tool {
                segment,
                input: None,
                ..
            } => Some((segment, p.model_request_id)),
            _ => None,
        })
        .collect();
    assert_eq!(calls, [(0, Some(requests[0])), (1, Some(requests[1]))]);
    assert_eq!(
        s.events
            .iter()
            .filter(|p| matches!(p.event, Output::Tool { input: Some(_), .. }))
            .count(),
        2
    );
    assert_eq!(
        s.events
            .iter()
            .filter(|p| matches!(p.event, Output::ToolResult { .. }))
            .count(),
        1
    );
    assert_eq!(s.trace.call("c1"), None);
    assert!(!s.flow_review);
    // The first result cannot count as completion of the second block.
    record(&mut s, "last", "end", None, None);
    ingest(
        &mut s,
        json!({"type":"assistant","message":{"id":"last","content":[{"type":"text","text":"end"}]}}),
    );
    ingest(&mut s, success("end"));
    assert!(s.final_parts().is_empty());
    assert!(visible(&s.events).contains("end"));
    println!(
        "reused id: distinct main requests=2 blocks=2 argument patches=2 bound results=1 ambiguous dropped=1"
    );
}

#[test]
fn z08_ambiguous_effect_cannot_take_a_late_success() {
    let mut s = journal();
    for name in ["Read", "Write"] {
        record(&mut s, name, "", None, Some("same"));
        ingest(
            &mut s,
            json!({"type":"assistant","message":{"id":name,"content":[{"type":"tool_use","name":name,"id":"same","input":{}}]}}),
        );
    }
    ingest(
        &mut s,
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"same","content":"late"}]}}),
    );
    assert!(
        !s.events
            .iter()
            .any(|p| matches!(p.event, Output::ToolResult { .. }))
    );
    assert!(s.flow_review);
}

#[test]
fn request_trace_child_calls_and_message_collisions_do_not_rebind() {
    let mut s = journal();
    let parent = record(&mut s, "a", "", None, Some("agent"));
    record(&mut s, "a", "child", Some("agent"), Some("agent"));
    assert_eq!(s.trace.message("a"), Some(parent));
    assert_eq!(s.trace.call("agent"), Some(parent));
    assert_eq!(s.trace.requests[1].parent_call_id.as_deref(), Some("agent"));
    ingest(
        &mut s,
        json!({"type":"result","parent_tool_use_id":"agent","is_error":false,"subtype":"success","result":"child"}),
    );
    assert!(visible(&s.events).is_empty());
    record(&mut s, "a", "", None, Some("agent"));
    assert_eq!(s.trace.message("a"), None);
    assert_eq!(s.trace.call("agent"), None);
    let row = &mut s.trace.requests[1];
    assert!(!row.merge(
        1,
        &Usage {
            input: Some(999),
            ..Default::default()
        }
    ));
    assert!(!row.merge(
        2,
        &Usage {
            input: Some(u64::MAX),
            ..Default::default()
        }
    ));
    assert_eq!(row.usage.as_ref().unwrap().input, Some(12));
}

#[test]
fn request_trace_unbound_and_colliding_ids_preserve_text_without_claiming_it() {
    let mut s = journal();
    let first = record(&mut s, "same", "first", None, None);
    ingest(
        &mut s,
        json!({"type":"assistant","message":{"id":"same","content":[{"type":"text","text":"first"}]}}),
    );
    ingest(
        &mut s,
        json!({"type":"assistant","message":{"content":[{"type":"text","text":"missing"}]}}),
    );
    record(&mut s, "same", "second", None, None);
    ingest(
        &mut s,
        json!({"type":"assistant","message":{"id":"same","content":[{"type":"text","text":"second"}]}}),
    );
    ingest(&mut s, success("second"));
    assert_eq!(visible(&s.events), "firstmissingsecond");
    let ids: Vec<_> = s
        .events
        .iter()
        .filter(|p| matches!(p.event, Output::Text { .. }))
        .map(|p| p.model_request_id)
        .collect();
    assert_eq!(ids, [Some(first), None, None]);
    assert!(s.final_parts().is_empty());
}

#[test]
fn task_projection_never_persists_calls_or_promotes_uncommitted_text() {
    use crate::runtime::presentation::{Phase, TaskDelta};
    let (_dir, store, [project, _], _startup) = setup();
    let mut q = store
        .session(project.project_id, Area::Main)
        .unwrap()
        .queue()
        .unwrap();
    let mut s = journal();
    let exec = s.owner.execution_id;
    let item = Uuid::new_v4();
    q.submissions.push(json!({"queueId":q.queue_id,"itemId":item,"displayAnchor":exec,"execution":{"executionId":exec}}));
    let head = json!({"itemId":item,"displayAnchor":exec,"displayTurn":1});
    record(&mut s, "msg-1", "进度", None, Some("PRIVATE_call"));
    ingest(
        &mut s,
        json!({"type":"assistant","message":{"id":"msg-1","content":[{"type":"text","text":"进度"},{"type":"tool_use","id":"PRIVATE_call","name":"Read","input":{"file_path":"/PRIVATE_secret"}}]}}),
    );
    ingest(
        &mut s,
        json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"PRIVATE_call","content":"PRIVATE_output","is_error":true}]}}),
    );
    record(&mut s, "msg-2", "终稿", None, None);
    ingest(
        &mut s,
        json!({"type":"assistant","message":{"id":"msg-2","content":[{"type":"thinking","thinking":"先核对目录"},{"type":"text","text":"终稿"}]}}),
    );
    ingest(&mut s, success("终稿"));
    let body = visible(&s.events);
    let mut trace = s.trace.saved(&s.events, s.final_parts(), &body).unwrap();
    trace.task = Some(TaskDelta::capture(&s, q.queue_id, &head).unwrap());
    let mut raw = json!(trace);
    assert!(!raw.to_string().contains("PRIVATE"));
    assert_eq!(raw["task"]["tools"][0]["status"], "failed");
    // Displayed thinking is kept beside the reply, never in the text that details and reports read.
    assert_eq!(raw["task"]["thinking"].as_array().unwrap().len(), 1);
    assert_eq!(raw["task"]["thinking"][0]["text"], "先核对目录");
    assert!(!body.contains("先核对目录") && !raw["spans"].to_string().contains("先核对"));
    let id = format!("cli-reply-{exec}");
    raw["task"]["phase"] = json!("succeeded");
    let mut restored = SavedTrace::restore(raw.clone(), &id, &body, false).unwrap();
    assert!(restored.final_segments.is_empty());
    let task = restored.task.as_mut().unwrap();
    assert!(task.verify(&q, exec));
    assert_eq!(task.phase, Phase::Review);
    q.results
        .push(json!({"executionId":exec,"itemId":item,"status":"succeeded"}));
    assert!(task.verify(&q, exec));
    assert_eq!(task.phase, Phase::Succeeded);
    assert!(!task.verify(&q, Uuid::new_v4()));
    // Matching forged aliases in both files still cannot redirect this turn to a different first claim.
    let foreign = Uuid::new_v4();
    task.anchor_id = foreign;
    q.submissions[0]["displayAnchor"] = json!(foreign);
    assert!(!task.verify(&q, exec));
    task.anchor_id = exec;
    q.submissions[0]["displayAnchor"] = json!(exec);
    q.submissions[0]["attempts"] = json!([{"executionId":exec,"status":"succeeded"}]);
    task.view_revision = 2_999_999;
    assert!(!task.verify(&q, exec));
    let mut bad = raw.clone();
    bad["task"]["tools"][0]["input"] = json!({"raw":"PRIVATE"});
    assert!(SavedTrace::restore(bad, &id, &body, true).is_none());
    let mut bad = raw.clone();
    bad["task"]["thinking"][0]["segment"] = bad["task"]["tools"][0]["segment"].clone();
    assert!(SavedTrace::restore(bad, &id, &body, true).is_none());
    // Records written before this field existed stay readable.
    let mut old = raw.clone();
    old["task"].as_object_mut().unwrap().remove("thinking");
    assert!(SavedTrace::restore(old, &id, &body, true).is_some());
    let mut bad = raw.clone();
    bad["spans"][0]["end"] = json!(1);
    assert!(SavedTrace::restore(bad, &id, &body, true).is_none());
    raw["format"] = json!(99);
    assert!(SavedTrace::restore(raw, &id, &body, true).is_none());
}

fn journal() -> stream::Stream {
    stream::Stream::new((Uuid::new_v4(), Area::Main), 1, Uuid::new_v4())
}

#[test]
fn request_trace_never_appends_a_conflicting_terminal_snapshot() {
    let mut s = journal();
    for text in ["检查文件", "检查文件", "答案"] {
        let msg = Uuid::new_v4();
        s.ingest(&json!({"type":"assistant","message":{"id":msg,"content":[{"type":"text","text":text}]}}),false).unwrap();
    }
    s.ingest(
        &json!({"type":"result","is_error":false,"subtype":"success","result":"不同答案"}),
        false,
    )
    .unwrap();
    assert_eq!(visible(&s.events), "检查文件检查文件答案");
}
