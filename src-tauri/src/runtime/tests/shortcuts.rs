//! Actual disposable CLI pipes, fresh registries and loopback side requests, never a paid endpoint.
use super::{
    fifo::{input, saved, target},
    *,
};
use crate::{
    providers::shortcuts::{Binding, Kind, Shortcuts},
    storage::{PolicyChange, Protocol, ProviderEdit},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
};

/// Read the fixture's observed stdin, including across process restarts.
fn log(store: &Store, key: Key) -> Vec<String> {
    fs::read_to_string(profile(store, key).join("received.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|s| {
            serde_json::from_str::<Value>(s).unwrap()["text"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// Interrupt either between steps or after a write, then verify only the explicitly reviewed step can run again.
fn restart(in_flight: bool) {
    let (tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let marker = profile(&store, key).join("interrupt-step");
    if in_flight {
        fs::write(&marker, []).unwrap();
    } else {
        locked(&locked(&r.registry).slots[&key]).cut = Some(checkpoints::Cut::Settled);
    }
    let mut plan = input(&store, t, "step-one\nstep-two\nstep-three");
    plan.workflow = true;
    let first = r.submit_text(&store, plan.clone()).unwrap();
    let q = saved(&store, t, |q| {
        q.items[0]["flowDone"] == 1 && (!in_flight || q.items[0]["phase"] == "written")
    });
    assert!(q.results.is_empty());
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0]["itemId"], first.item_id.to_string());
    if in_flight {
        let deadline = Instant::now() + Duration::from_secs(4);
        while log(&store, key).len() < 2 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(q.items[0]["modelRole"], "taskFlow");
        r.submit_text(&store, input(&store, t, "next")).unwrap();
    }
    r.shutdown();
    drop(r);
    drop(startup);
    drop(store);
    if in_flight {
        fs::remove_file(&marker).unwrap();
    }
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let view = startup.view(&store, key.0, key.1).unwrap();
    assert_eq!(view.queue.items[0].flow_done, Some(1));
    assert!(view.queue.paused.is_some());
    let mut version = view.queue.version;
    if in_flight {
        let execution_id = view.queue.items[0].execution_id.unwrap();
        assert!(
            r.change_queue(&store, t, QueueAction::Resume { version })
                .is_err()
        );
        assert!(
            r.change_queue(
                &store,
                t,
                QueueAction::RetryStep {
                    version,
                    execution_id: Uuid::new_v4()
                }
            )
            .is_err()
        );
        r.change_queue(
            &store,
            t,
            QueueAction::RetryStep {
                version,
                execution_id,
            },
        )
        .unwrap();
        assert!(
            r.change_queue(
                &store,
                t,
                QueueAction::RetryStep {
                    version,
                    execution_id
                }
            )
            .is_err()
        );
        version += 1;
    }
    r.change_queue(&store, t, QueueAction::Resume { version })
        .unwrap();
    let q = saved(&store, t, |q| q.items.is_empty());
    assert_eq!(q.results.len(), if in_flight { 2 } else { 1 });
    assert_eq!(q.results[0]["itemId"], first.item_id.to_string());
    assert_eq!(q.results[0]["status"], "succeeded");
    assert_eq!(
        q.submissions[0]["attempts"].as_array().unwrap().len(),
        if in_flight { 4 } else { 3 }
    );
    let history = store.history(key.0, key.1).unwrap();
    let prompts: Vec<_> = history
        .iter()
        .filter(|r| r.role == "user")
        .map(|r| r.segments[0].text.as_str())
        .collect();
    assert_eq!(prompts[0], "step-one\nstep-two\nstep-three");
    assert_eq!(prompts.len(), q.results.len());
    let projected = json!(history);
    let parts: Vec<_> = projected
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["requestTrace"].get("task"))
        .filter(|t| t["itemId"] == first.item_id.to_string())
        .collect();
    assert_eq!(parts.len(), 3);
    assert!(
        parts
            .iter()
            .all(|p| p["anchorId"] == first.execution.unwrap().execution_id.to_string())
    );
    assert_eq!(parts.last().unwrap()["phase"], "succeeded");
    assert!(
        parts.windows(2).all(
            |p| p[0]["viewRevision"].as_u64().unwrap() < p[1]["viewRevision"].as_u64().unwrap()
        )
    );
    let observed = log(&store, key);
    if in_flight {
        assert_eq!(
            observed,
            ["step-one", "step-two", "step-two", "step-three", "next"]
        );
    } else {
        assert_eq!(observed, ["step-one", "step-two", "step-three"]);
    }
    println!(
        "restart during step={in_flight}, stdin={observed:?}, queue results={}",
        q.results.len()
    );
    r.shutdown();
}

/// A durable cursor wins over a lost display notification; never replay a completed step.
#[test]
fn resume_workflow() {
    restart(false);
    restart(true);
}

/// Changing the kind under a submission ID or hiding a direct command on a later line is rejected.
#[test]
fn plan_guards() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (p.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let row = store.provider_rows().unwrap().remove(0);
    let revision = store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                protocol: row.protocol,
                models: vec!["fixture".into(), "flow-only".into()],
                base_url: row.base_url,
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap()[0]
        .revision;
    let choices =
        serde_json::from_value(json!({"normal":{"providerId":row.id,"modelId":"fixture"},
        "taskFlow":{"providerId":row.id,"modelId":"flow-only"},"compaction":null}))
        .unwrap();
    store
        .choose_models(key.0, key.1, &choices, revision)
        .unwrap();
    let mut plan = input(&store, t, "A\n/compact");
    plan.workflow = true;
    assert!(r.submit_text(&store, plan.clone()).is_err());
    plan.text = "A\nB".into();
    assert!(r.submit_text(&store, plan.clone()).is_err());
    plan.model_id = "flow-only".into();
    let first = r.submit_text(&store, plan.clone()).unwrap();
    plan.workflow = false;
    assert!(r.submit_text(&store, plan).is_err());
    let q = saved(&store, t, |q| {
        q.submissions[0]["controls"][0]["state"] == "pending"
    });
    let request = r
        .take_request(key, t.generation, first.execution.unwrap().execution_id)
        .unwrap();
    assert_eq!(request.identity().4, "flow-only");
    assert_eq!(q.head, Some(first.item_id));
    assert_eq!(q.items[0]["flowDone"], 0);
    assert!(q.results.is_empty());
    assert_eq!(log(&store, key), ["A"]);
    r.shutdown();
}

/// A confirmed stop keeps completed progress, blocks later work and invalidates the old stop token.
#[tokio::test]
async fn stop_and_resume_one_step() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let marker = profile(&store, key).join("interrupt-step");
    fs::write(&marker, []).unwrap();
    let mut plan = input(&store, t, "step-one\nstep-two\nstep-three");
    plan.workflow = true;
    let receipt = r.submit_text(&store, plan).unwrap();
    let q = saved(&store, t, |q| {
        q.items[0]["flowDone"] == 1 && q.items[0]["phase"] == "written"
    });
    let owner: Execution = serde_json::from_value(q.submissions[0]["execution"].clone()).unwrap();
    assert_eq!(r.stop_execution(receipt.execution.unwrap()).await, None);
    r.submit_text(&store, input(&store, t, "next")).unwrap();
    assert_eq!(r.stop_execution(owner).await, Some(TurnOutcome::Cancelled));
    let q = saved(&store, t, |q| q.paused.as_deref() == Some("stopped"));
    assert!(q.results.is_empty());
    assert_eq!(q.items.len(), 2);
    assert_eq!(q.items[0]["flowDone"], 1);
    fs::remove_file(marker).unwrap();
    r.change_queue(&store, t, QueueAction::Resume { version: q.version })
        .unwrap();
    let q = saved(&store, t, |q| q.results.len() == 2);
    assert_eq!(q.results[0]["itemId"], receipt.item_id.to_string());
    assert_eq!(
        log(&store, key),
        ["step-one", "step-two", "step-two", "step-three", "next"]
    );
    r.shutdown();
}

/// Drive both areas above the local trigger. A missing boundary must pause, not settle or loop.
#[test]
fn scoped_compaction() {
    for boundary in [true, false] {
        let (_tmp, store, [p, _], startup) = setup();
        let id = p.project_id;
        let r = controlled(fixture, 5);
        r.open(&store, &startup, id);
        let key = (id, Area::Main);
        let other = (id, Area::Parallel);
        let main = target(&r, &store, key);
        let parallel = target(&r, &store, other);
        let row = store.provider_rows().unwrap().remove(0);
        store
            .change_catalog(
                row.id,
                row.revision,
                crate::storage::CatalogAction::Save {
                    model_id: "fixture".into(),
                    enabled: true,
                    settings: crate::storage::ModelSettings {
                        context_length: 160_000,
                        ..Default::default()
                    },
                },
            )
            .unwrap();
        store
            .change_policy(id, key.1, PolicyChange::AutoCompact(true))
            .unwrap();
        if boundary {
            fs::write(profile(&store, key).join("auto-boundary"), []).unwrap();
        }
        for t in [main, parallel] {
            r.submit_text(&store, input(&store, t, "high-usage"))
                .unwrap();
            saved(&store, t, |q| q.results.len() == 1);
            assert_eq!(
                wait(&r, (id, t.chat_area), Status::Idle).context_tokens,
                Some(128000)
            );
            // The footer uses the last streamed usage, not the context estimate or sum of partials.
            let rows = store.history(id, t.chat_area).unwrap();
            assert_eq!(rows.len(), 2);
            assert_eq!(
                rows[1].usage,
                Some(crate::providers::Usage {
                    input: Some(250000),
                    ..Default::default()
                })
            );
            r.submit_text(&store, input(&store, t, "next")).unwrap();
        }
        saved(&store, parallel, |q| q.results.len() == 2);
        assert_eq!(log(&store, other), ["high-usage", "next"]);
        let q = saved(&store, main, |q| q.results.len() == 2 || q.paused.is_some());
        assert_eq!(q.submissions[1]["attempts"][0]["compaction"], true);
        let queue = json!(startup.view(&store, key.0, key.1).unwrap().queue);
        let batch = &queue["batch"];
        assert_eq!(batch["total"], 1);
        assert_eq!(batch["rows"][0]["title"], "next");
        assert_eq!(batch["rows"][0]["number"], 1);
        assert_eq!(batch["completed"], usize::from(boundary));
        assert_eq!(
            batch["phase"],
            if boundary { "succeeded" } else { "paused" }
        );
        if boundary {
            assert_eq!(log(&store, key), ["high-usage", "/compact", "next"]);
            assert_eq!(q.results.len(), 2);
        } else {
            assert_eq!(q.paused.as_deref(), Some("failed"));
            assert_eq!(q.items[0]["text"], "next");
            assert_eq!(q.results.len(), 1);
            assert_eq!(log(&store, key), ["high-usage", "/compact"]);
        }
        println!(
            "boundary={boundary}, main={:?}, parallel={:?}",
            log(&store, key),
            log(&store, other)
        );
        r.shutdown();
    }
}

/// A held maintenance request must not buffer the other area's ordinary response.
#[tokio::test]
async fn z48_peer_stream_and_explicit_resume() {
    streaming::compaction::dual_area().await;
}

/// Inspect exactly one standalone model POST per action, including prefix and prompt; reject URL-only results.
#[tokio::test]
async fn isolated_images_and_agent() {
    let (_tmp, store, [p, _], _startup) = setup();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/gateway/v1", listener.local_addr().unwrap());
    let provider_id = Uuid::new_v4();
    let rows = store
        .write_provider(
            ProviderEdit {
                id: provider_id,
                name: "images".into(),
                protocol: Protocol::OpenaiCompatible,
                models: vec!["fixture".into()],
                base_url: Some(url),
                enabled: Some(true),
                revision: None,
            },
            true,
            None,
        )
        .unwrap();
    let png = STANDARD.encode(super::attachments::pixel(42));
    let data = png.clone();
    let server = thread::spawn(move || {
        for (i, expected) in [
            "images/generations",
            "images/generations",
            "chat/completions",
        ]
        .into_iter()
        .enumerate()
        {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0 && headers.len() < 16384);
            }
            assert!(headers.starts_with(&format!("POST /gateway/v1/{expected} HTTP/1.1")));
            let len = headers
                .to_lowercase()
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            let mut bytes = vec![0; len];
            reader.read_exact(&mut bytes).unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["model"], "fixture");
            assert!(body["tools"].is_null());
            let response=if i==2 {
                assert_eq!(body["messages"].as_array().unwrap().len(),1); assert_eq!(body["messages"][0]["content"],"only this");
                json!({"choices":[{"message":{"role":"assistant","content":"independent"},"finish_reason":"stop"}]})
            } else {
                assert_eq!(body["prompt"],"only this"); assert_eq!(body["n"],1);
                if i==0 {json!({"data":[{"b64_json":data}]})} else {json!({"data":[{"url":"https://invalid.example/never-fetch"}]})}
            }.to_string();
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
        }
    });
    let service = Shortcuts::default();
    let session = store.session(p.project_id, Area::Main).unwrap();
    let q = session.queue().unwrap();
    let mut binding = Binding {
        project_id: p.project_id,
        chat_area: Area::Main,
        queue_id: q.queue_id,
        request_id: Uuid::new_v4(),
        revision: rows[0].revision,
        provider_id,
        model_id: "fixture".into(),
        kind: Kind::Image,
    };
    let run = |b| service.run(&store, b, "only this".into());
    assert!(
        run(Binding {
            chat_area: Area::Parallel,
            ..binding.clone()
        })
        .await
        .is_err()
    );
    let out = run(binding.clone()).await.unwrap();
    assert_eq!(out.binding.request_id, binding.request_id);
    assert_eq!(out.content, format!("data:image/png;base64,{png}"));
    assert!(run(binding.clone()).await.is_err());
    binding.request_id = Uuid::new_v4();
    assert!(run(binding.clone()).await.is_err());
    binding.request_id = Uuid::new_v4();
    binding.kind = Kind::Agent;
    assert_eq!(run(binding).await.unwrap().content, "independent");
    server.join().unwrap();
    assert_eq!(session.queue().unwrap().version, q.version);
}

/// Follow a two-step workflow through the installed CLI, with an actual native summary between
/// steps. Lower only the local test trigger so the disposable service needs no huge transcript.
#[tokio::test]
#[ignore = "requires installed Claude Code; uses only disposable profiles and a loopback model"]
async fn installed_workflow_and_compaction() {
    let (_tmp, store, [project, _], _) = setup();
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
    store
        .change_policy(key.0, key.1, PolicyChange::AutoCompact(true))
        .unwrap();
    let worker = thread::spawn(move || {
        for (index, (needle, reply)) in [
            ("first-local-step", "Ready to summarize."),
            (
                "<summary>",
                "<summary>First local step completed.</summary>",
            ),
            ("second-local-step", "Done."),
        ]
        .iter()
        .enumerate()
        {
            let (socket, body) = streaming::read_request(&listener);
            let last = body["messages"].as_array().unwrap().last().unwrap();
            assert!(last.to_string().contains(needle));
            println!("local request {}: {needle}", index + 1);
            super::controls::installed::upstream(socket, index, None, reply);
        }
    });
    let r = Runtimes::default();
    let installation = environment::stage_fixture(&store).unwrap();
    println!("private CLI {}", installation.tools[0].package.version);
    r.configure(installation.program);
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let state = wait(&r, key, Status::Idle);
    assert!(state.execution_ready);
    let t = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .queue_id,
    };
    let row = store.provider_rows().unwrap().remove(0);
    store
        .change_catalog(
            row.id,
            row.revision,
            crate::storage::CatalogAction::Save {
                model_id: "fixture".into(),
                enabled: true,
                settings: crate::storage::ModelSettings {
                    context_length: 12,
                    ..Default::default()
                },
            },
        )
        .unwrap();
    let mut plan = input(&store, t, "first-local-step\nsecond-local-step");
    plan.workflow = true;
    let receipt = r.submit_text(&store, plan).unwrap();
    let q = saved(&store, t, |q| !q.results.is_empty() || q.paused.is_some());
    assert_eq!(
        q.paused, None,
        "attempts={:?}",
        q.submissions[0]["attempts"]
    );
    assert_eq!(q.results.len(), 1);
    assert_eq!(q.results[0]["itemId"], receipt.item_id.to_string());
    assert_eq!(q.results[0]["status"], "succeeded");
    let attempts = q.submissions[0]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 3);
    assert_eq!(attempts[1]["compaction"], true);
    let history = store.history(key.0, key.1).unwrap();
    assert_eq!(history.iter().filter(|row| row.role == "user").count(), 1);
    assert!(
        !json!(history)
            .to_string()
            .contains("First local step completed.")
    );
    let markdown = history_markdown(
        &store,
        &store.recover_open().unwrap(),
        key.0,
        key.1,
        &[
            "User",
            "Assistant",
            "Success",
            "Failed",
            "Cancelled",
            "Unknown",
        ]
        .map(str::to_owned),
    )
    .unwrap();
    assert_eq!(markdown.matches("## Assistant").count(), 1);
    assert_eq!(markdown.matches("Ready to summarize.").count(), 1);
    assert_eq!(markdown.matches("Done.").count(), 1);
    assert!(!markdown.contains("/compact") && !markdown.contains("<summary>"));
    assert!(attempts[0]["lastModelResponseAtMs"].is_u64());
    assert_eq!(
        attempts[1]["lastModelResponseAtMs"],
        attempts[0]["lastModelResponseAtMs"]
    );
    assert!(attempts.windows(2).all(
        |pair| pair[0]["elapsedMs"].as_u64().unwrap() <= pair[1]["elapsedMs"].as_u64().unwrap()
    ));
    assert_eq!(q.results[0]["elapsedMs"], attempts[2]["elapsedMs"]);
    assert_eq!(
        q.results[0]["lastModelResponseAtMs"],
        attempts[2]["lastModelResponseAtMs"]
    );
    assert!(q.results[0]["completedAtMs"].is_u64());
    assert!(
        attempts
            .iter()
            .all(|item| item.get("completedAtMs").is_none())
    );
    assert_eq!(wait(&r, key, Status::Idle).pid, state.pid);
    worker.join().unwrap();
    r.shutdown();
}
