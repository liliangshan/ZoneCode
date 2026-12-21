//! Real SDK tool calls use a disposable project and a local, scripted Messages endpoint.
use super::*;
use std::collections::HashSet;
mod guards;

#[test]
#[ignore = "private CLI and a single synthetic image at an isolated loopback endpoint"]
fn installed_cc_paid_call_never_repeats() {
    use crate::{
        providers::images::{self, GENERATE, PREFIX},
        storage::{
            Permission,
            images::{Auth, Config, Edit, KeyAction, Source},
        },
    };
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let model = local(&store);
    let pictures = TcpListener::bind("127.0.0.1:0").unwrap();
    pictures.set_nonblocking(true).unwrap();
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let config = Config {
        enabled: true,
        source: Source::Custom,
        base_url: format!("http://{}/v1", pictures.local_addr().unwrap()),
        model_id: "local-image".into(),
        auth_mode: Auth::None,
        ..Default::default()
    };
    store
        .edit_images(
            Edit {
                expected_revision: Uuid::nil(),
                config,
                catalog_revision: None,
                key_action: KeyAction::Keep,
            },
            Some(None),
        )
        .unwrap();
    let worker = thread::spawn(move || {
        for n in 0..4 {
            let (socket, body) = read_request(&model);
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
                        &format!("{}{}", task_mcp::PREFIX, task_mcp::CREATE),
                        proposal(""),
                    )),
                    "",
                ),
                1 => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, "planned");
                }
                2 => {
                    assert!(last.contains(IDS[0]));
                    upstream(
                        socket,
                        n,
                        Some((
                            &format!("{PREFIX}{GENERATE}"),
                            json!({"prompt":"local shape","size":"512x512","output_format":"png"}),
                        )),
                        "",
                    );
                }
                _ => {
                    assert!(last.contains("taskId"));
                    upstream(socket, n, None, "image accepted");
                }
            }
        }
        model
    });
    let r = isolated_runtime(&store);
    let startup = store.recover_open().unwrap();
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let notices = store.activity.subscribe();
    store.activity.configure(true, false, false);
    let mut req = input(&store, t, "@llsccai-task local image fixture");
    req.workflow = true;
    r.submit_text(&store, req).unwrap();
    saved(&store, t, |q| {
        q.items[0]["continuation"]["reason"] == "advance"
    });
    saved(&store, t, |q| q.items[0]["displayTurn"] == 2);
    image_mcp::picture(&pictures, false);
    let held = saved(&store, t, |q| q.paused.is_some());
    let model = worker.join().unwrap();
    model.set_nonblocking(true).unwrap();
    assert_eq!(held.items[0]["state"], "unknown");
    assert_eq!(held.items[0]["physicalOutcome"], "succeeded");
    assert_eq!(held.items[0]["flowDone"], 0);
    assert!(held.results.is_empty());
    let scope = images::Scope::current(&store, key.0, key.1).unwrap();
    thread::sleep(Duration::from_millis(4200));
    assert_eq!(images::list(&store, scope).unwrap().len(), 1);
    for listener in [&model, &pictures] {
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(q.version, held.version);
    let events = notices.try_iter().map(|n| n.kind).collect::<Vec<_>>();
    assert_eq!(events, [crate::storage::activity::Kind::Unknown]);
    let counts = flushed(&r, key);
    assert_eq!(counts[0], 2);
    println!(
        "image requests=1, extra model requests=0, held for explicit review, notices={events:?}, frames={counts:?}"
    );
    r.shutdown();
}

const IDS: [&str; 3] = ["reply-one", "reply-two", "reply-three"];
fn proposal(path: &str) -> Value {
    let tasks=IDS.iter().enumerate().map(|(i,id)|json!({"id":id,"title":format!("回复 {}",i+1),"description":"只回复对应数字","status":"pending"})).collect::<Vec<_>>();
    json!({"workflow":{"title":"三步回复测试","summary":"按顺序回复数字","tasks":tasks},"planningDocumentPath":path,"originalUserPrompt":"三步回复测试"})
}
fn completion(id: &str) -> Value {
    json!({"updates":[{"taskId":id,"status":"completed"}]})
}

fn flushed(runtime: &Runtimes, key: Key) -> [usize; 3] {
    let slot = locked(&runtime.registry).slots[&key].clone();
    locked(&slot).flushed
}

#[test]
#[ignore = "pinned CLI, private profile and loopback Messages fixture only"]
fn installed_no_progress_budget() {
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let listener = local(&store);
    let worker = thread::spawn(move || {
        for n in 0..8 {
            let (socket, body) = read_request(&listener);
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
                        &format!("{}{}", task_mcp::PREFIX, task_mcp::CREATE),
                        proposal(""),
                    )),
                    "",
                ),
                1 => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, "planned");
                }
                2 => {
                    assert!(last.contains(IDS[0]));
                    upstream(
                        socket,
                        n,
                        Some((
                            &format!("{}{}", task_mcp::PREFIX, task_mcp::UPDATE),
                            completion(IDS[0]),
                        )),
                        "",
                    );
                }
                3 => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, "1");
                }
                _ => {
                    assert!(last.contains(IDS[1]));
                    upstream(socket, n, None, "no update");
                }
            }
        }
        listener
    });
    let runtime = isolated_runtime(&store);
    let startup = store.recover_open().unwrap();
    runtime.open(&store, &startup, key.0);
    let t = target(&runtime, &store, key);
    let mut req = input(&store, t, "@llsccai-task isolated budget check");
    req.workflow = true;
    runtime.submit_text(&store, req).unwrap();
    let mut previous = None;
    for turn in 1..=6 {
        let q = saved(&store, t, |q| {
            q.paused.is_some()
                || q.submissions[0]["attempts"]
                    .as_array()
                    .is_some_and(|a| a.len() >= turn)
        });
        assert_eq!(q.submissions[0]["attempts"].as_array().unwrap().len(), turn);
        assert!(q.results.is_empty());
        let now = Instant::now();
        if let Some(then) = previous {
            assert!(now.duration_since(then) >= Duration::from_millis(3900));
        }
        previous = Some(now);
        if turn >= 3 {
            let a = &q.submissions[0]["attempts"][turn - 1];
            assert_eq!(a["stepId"], IDS[1]);
            assert_eq!(a["retriesUsed"], turn - 3);
            assert_eq!(q.items[0]["flowDone"], 1);
        }
    }
    let listener = worker.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(q.paused.as_deref(), Some("noProgress"));
    assert_eq!(q.submissions.len(), 1);
    let counts = flushed(&runtime, key);
    assert_eq!(counts[0], 6);
    let list = json!(
        store
            .list_task_history(key.0, Uuid::new_v4(), None)
            .unwrap()
    );
    assert_eq!(list["rows"], json!([]));
    startup.view(&store, key.0, key.1).unwrap();
    thread::sleep(Duration::from_millis(4300));
    assert_eq!(flushed(&runtime, key), counts);
    assert_eq!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .version,
        q.version
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    println!(
        "budget flushed={counts:?}, http=8, CREATE=1, UPDATE=1, submissions=1, executions=6, results=0, retries=0/1/2/3, version={}, read delta=0, extra HTTP=0",
        q.version
    );
    runtime.shutdown();
}

#[test]
#[ignore = "pinned private CLI and disposable loopback Messages endpoint only"]
fn installed_three_step_projection() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let path = "docs/test-three-steps.md";
    fs::create_dir_all(p.path.join("docs")).unwrap();
    let file = p.path.join(path);
    fs::write(&file,"# 三步回复测试\n仅建三个任务，每步回写精确 ID。\n1. reply-one 回复 1\n2. reply-two 回复 2\n3. reply-three 回复 3\n").unwrap();
    let listener = local(&store);
    let worker = thread::spawn(move || {
        for n in 0..9 {
            let (socket, body) = read_request(&listener);
            let last = body["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .to_string();
            let tool = body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|t| t["name"].as_str())
                .find(|s| s.starts_with(task_mcp::PREFIX))
                .unwrap();
            match n {
                0 => {
                    assert!(last.contains(path));
                    upstream(socket, n, Some(("Read", json!({"file_path":file}))), "");
                }
                1 => {
                    assert!(last.contains("reply-three"));
                    assert!(tool.ends_with(task_mcp::CREATE));
                    upstream(socket, n, Some((tool, proposal(path))), "");
                }
                2 => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, "计划已建立");
                }
                3 | 5 | 7 => {
                    let id = IDS[(n - 3) / 2];
                    assert!(
                        last.contains(id)
                            && last.contains(path)
                            && last.contains("Original request:")
                    );
                    assert!(tool.ends_with(task_mcp::UPDATE));
                    upstream(socket, n, Some((tool, completion(id))), "");
                }
                _ => {
                    assert!(last.contains("progress"));
                    upstream(socket, n, None, &((n - 2) / 2).to_string());
                }
            }
        }
        listener
    });
    let runtime = isolated_runtime(&store);
    let startup = store.recover_open().unwrap();
    runtime.open(&store, &startup, key.0);
    let t = target(&runtime, &store, key);
    let mut input = input(&store, t, &format!("@llsccai-task {path}"));
    input.workflow = true;
    let first = runtime.submit_text(&store, input).unwrap();
    let mut times = vec![];
    for done in 0..=3 {
        let q = saved(&store, t, |q| {
            q.paused.is_some()
                || q.submissions[0]["attempts"]
                    .as_array()
                    .is_some_and(|a| a.len() > done)
        });
        assert!(q.paused.is_none(), "unexpected pause: {:?}", q.paused);
        times.push(Instant::now());
        let a = &q.submissions[0]["attempts"][done];
        assert_eq!(a["flowDone"], done);
        if done > 0 {
            assert_eq!(a["stepId"], IDS[done - 1]);
            assert!(times[done].duration_since(times[done - 1]) >= Duration::from_millis(3900));
        }
        if done != 3 {
            assert_eq!(q.items[0]["itemId"], json!(first.item_id));
            assert!(q.results.is_empty());
        }
        println!(
            "confirmed {done}/3, physical turns={}, results={}",
            done + 1,
            q.results.len()
        );
    }
    let listener = worker.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    let turns = q.submissions[0]["attempts"].as_array().unwrap();
    assert_eq!(turns.len(), 4);
    assert_eq!(
        turns
            .iter()
            .map(|a| &a["executionId"])
            .collect::<HashSet<_>>()
            .len(),
        4
    );
    assert_eq!(
        (q.submissions.len(), q.results.len(), q.items.len()),
        (1, 1, 0)
    );
    let counts = flushed(&runtime, key);
    assert_eq!(counts[0], 4);
    println!(
        "projection flushed={counts:?}, http=9, Read=1, CREATE=1, UPDATE=3, submissions=1, executions=4, results=1, version={}",
        q.version
    );
    let view = json!(startup.view(&store, key.0, key.1).unwrap());
    assert_eq!(view["queue"]["batch"]["completed"], 1);
    assert_eq!(view["queue"]["batch"]["total"], 1);
    assert_eq!(view["queue"]["batch"]["rows"][0]["resultPreview"], "3");
    let query = Uuid::new_v4();
    let page = json!(store.list_task_history(key.0, query, None).unwrap());
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    let history = crate::storage::task_history::Target::History {
        snapshot_id: query,
        entry_id: serde_json::from_value(page["rows"][0]["entryId"].clone()).unwrap(),
    };
    let result = json!(
        store
            .read_task_detail(key.0, Uuid::new_v4(), history)
            .unwrap()
    );
    assert_eq!(result["detail"]["answer"], "3", "{result}");
    let middle = result["detail"]["replies"].as_array().unwrap();
    assert!(middle.ends_with(&[json!("1"), json!("2")]));
    assert!(!middle.contains(&json!("3")));
    println!("history: one entry, separate replies 1 + 2, final answer 3");
    let messages = view["messages"].as_array().unwrap();
    assert_eq!(messages.iter().filter(|m| m["role"] == "user").count(), 1);
    let replies = messages
        .iter()
        .filter(|m| m["role"] == "assistant")
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 4);
    for (n, m) in replies.iter().enumerate() {
        assert_eq!(
            m["requestTrace"]["task"]["anchorId"],
            json!(first.execution.unwrap().execution_id)
        );
        assert_eq!(
            m["requestTrace"]["finalSegments"].as_array().unwrap().len(),
            usize::from(n == 3)
        );
        if n > 0 {
            assert_eq!(m["segments"][0]["text"], n.to_string());
        }
    }
    assert_eq!(flushed(&runtime, key), counts);
    runtime.shutdown();
    drop(runtime);
    drop(startup);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    let runtime = isolated_runtime(&store);
    runtime.open(&store, &startup, key.0);
    ready(&runtime, key);
    // The CLI's init ACK precedes asynchronous discovery of the two SDK
    // servers. Start the read-only window at the actual pipe boundary.
    let init = flushed(&runtime, key);
    let deadline = Instant::now() + Duration::from_secs(10);
    let slot = locked(&runtime.registry).slots[&key].clone();
    loop {
        let (lists, totals) = {
            let area = locked(&slot);
            (area.sdk_lists_flushed, area.flushed)
        };
        assert_eq!(totals[0], 0, "restart must not replay a user frame");
        if lists == [true, true] {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "SDK lists not flushed: {lists:?}, totals={totals:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
    drop(slot);
    let before_read = flushed(&runtime, key);
    println!("init ACK={init:?}, both SDK lists flushed={before_read:?}");
    for area in [Area::Main, Area::Parallel, Area::Main] {
        startup.view(&store, key.0, area).unwrap();
    }
    assert_eq!(flushed(&runtime, key), before_read);
    assert_eq!(before_read[0], 0);
    println!("restart main handshake={before_read:?}, read delta=[0,0,0], extra HTTP=0");
    let after = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(after.version, q.version);
    assert_eq!(after.results, q.results);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    runtime.shutdown();
}
