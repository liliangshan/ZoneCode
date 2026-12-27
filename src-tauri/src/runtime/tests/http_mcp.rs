//! The built-in http_fetch, which stands in for the CLI's WebFetch, and WebSearch.
use super::{controls::installed::upstream, image_mcp::bind, streaming::read_request, *};
use crate::{
    http_tool::NAME,
    providers::Call,
    storage::{Permission, PolicyChange},
};
use std::io::{Read, Write};

fn call(id: &str, input: &Value) -> Call {
    Call {
        id: id.into(),
        name: NAME.into(),
        arguments: input.clone(),
    }
}

#[test]
fn only_an_unused_call_of_the_current_answer_may_send() {
    let (_tmp, store, [p, _], _) = setup();
    let mut s = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    let input = json!({"url":"https://example.com"});
    bind(
        &mut s,
        &store,
        vec![call("a", &input), call("b", &input)],
        false,
    );
    assert_eq!(s.take_http("other", NAME, &input), None);
    assert_eq!(
        s.take_http("a", NAME, &json!({"url":"https://example.org"})),
        None
    );
    assert_eq!(s.take_http("a", crate::browser_tool::PREFIX, &input), None);
    assert_eq!(s.take_http("a", NAME, &input), Some(false));
    assert_eq!(s.take_http("a", NAME, &input), None);
    // The next answer replaces what the previous one left open, and an ID never works twice.
    bind(
        &mut s,
        &store,
        vec![call("a", &input), call("c", &input)],
        false,
    );
    assert_eq!(s.take_http("b", NAME, &input), None);
    assert_eq!(s.take_http("a", NAME, &input), None);
    s.finish(TurnOutcome::Cancelled);
    assert_eq!(s.take_http("c", NAME, &input), None);
}

fn result<'a>(body: &'a Value, id: &str) -> &'a Value {
    let last = &body["messages"].as_array().unwrap().last().unwrap()["content"];
    let rows = last.as_array().unwrap();
    rows.iter().find(|v| v["tool_use_id"] == id).unwrap()
}

fn names(body: &Value) -> Vec<&str> {
    let tools = body["tools"].as_array().unwrap().iter();
    tools.map(|v| v["name"].as_str().unwrap()).collect()
}

/// A real CLI, a scripted model and one local page: full access, a permission dialog, a subagent
/// and WebSearch.
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set, which is copied; loopback only"]
async fn installed_cli_reads_pages_and_searches() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let listener = toolbar::local(&store);
    let pages = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/page", pages.local_addr().unwrap());
    let reader = thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..3 {
            let (mut socket, _) = pages.accept().unwrap();
            let mut data = [0; 4096];
            let n = socket.read(&mut data).unwrap();
            let line = String::from_utf8_lossy(&data[..n]);
            seen.push(line.lines().next().unwrap().to_owned());
            let body = "<title>Walks</title><script>no()</script><p>River walks</p>";
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        seen
    });
    let get = json!({"url":url});
    let model = thread::spawn(move || {
        let readable = |body: &Value, n: usize| {
            let row = result(body, &format!("toolu_site_{n}"));
            assert_ne!(row["is_error"], true, "{row}");
            let text = row["content"].to_string();
            assert!(
                text.contains("River walks") && !text.contains("no()"),
                "{text}"
            );
        };
        let mut n = 0;
        let mut turn = |tool: Option<(&str, Value)>, text: &str, check: &dyn Fn(&Value)| {
            let (socket, body) = read_request(&listener);
            check(&body);
            upstream(socket, n, tool, text);
            n += 1;
        };
        let offered = |body: &Value| {
            let names = names(body);
            assert!(
                names.contains(&NAME) && names.contains(&"WebSearch"),
                "{names:?}"
            );
            assert!(!names.contains(&"WebFetch"), "{names:?}");
        };
        // 0-1 full access, 2-3 after a permission.
        for at in [0, 2] {
            turn(Some((NAME, get.clone())), "", &offered);
            turn(None, "read", &|body| readable(body, at));
        }
        // 4-9 a subagent reads, but may not change anything.
        let task = json!({"description":"read","prompt":"read the page","subagent_type":"general-purpose"});
        turn(Some(("Agent", task)), "", &offered);
        let post = json!({"url":get["url"],"options":{"method":"POST","body":"x"}});
        turn(Some((NAME, post)), "", &offered);
        turn(Some((NAME, get.clone())), "", &|body| {
            let row = result(body, "toolu_site_5");
            assert_eq!(row["is_error"], true);
            assert!(row.to_string().contains("HTTP_SUBAGENT_READ_ONLY"), "{row}");
        });
        turn(None, "child done", &|body| readable(body, 6));
        turn(None, "read", &|body| {
            assert!(
                result(body, "toolu_site_4")
                    .to_string()
                    .contains("child done")
            );
        });
        // 9-11 the CLI asks for the search itself.
        turn(
            Some(("WebSearch", json!({"query":"river walks"}))),
            "",
            &offered,
        );
        turn(None, "Two walks.", &|body| {
            assert!(
                body["tools"][0]["type"]
                    .as_str()
                    .unwrap()
                    .starts_with("web_search_")
            );
            assert!(body["messages"].to_string().contains("river walks"));
        });
        turn(None, "read", &|body| {
            let row = result(body, "toolu_site_9");
            assert!(row.to_string().contains("Two walks."), "{row}");
        });
    });
    let policy = |change| store.change_policy(key.0, key.1, change).unwrap();
    policy(PolicyChange::Subagents(true));
    policy(PolicyChange::PermissionMode(Permission::BypassPermissions));
    let runtime = Runtimes::default();
    runtime.configure(Some(environment::Program::fixture(&tools)));
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    wait(&runtime, key, Status::Idle);
    for (i, text) in ["read", "ask first", "delegate", "search"]
        .iter()
        .enumerate()
    {
        if i == 1 || i == 2 {
            policy(PolicyChange::PermissionMode(if i == 1 {
                Permission::AcceptEdits
            } else {
                Permission::BypassPermissions
            }));
        }
        let target = fifo::target(&runtime, &store, key);
        let owner = runtime
            .submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap();
        let first = streaming::until(&runtime, owner, |e| {
            matches!(e, Output::Permission { .. } | Output::Terminal { .. })
        })
        .await;
        if i == 1 {
            let Output::Permission {
                request_id, name, ..
            } = &first.last().unwrap().event
            else {
                panic!("no permission dialog: {first:?}");
            };
            assert_eq!(name, NAME);
            runtime
                .answer_confirmed(owner, request_id, ControlDecision::Allow)
                .await
                .unwrap();
        }
        let packets =
            streaming::until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        let done = matches!(
            packets.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        );
        assert!(done, "turn {i}: {packets:?}");
        let card = packets.iter().any(|p| {
            matches!(&p.event,
            Output::External { service, tool, .. } if service == "ZoneCode" && tool == "http_fetch")
        });
        assert_eq!(card, i < 2);
        wait(&runtime, key, Status::Idle);
    }
    model.join().unwrap();
    let seen = reader.join().unwrap();
    assert!(
        seen.iter().all(|line| line == "GET /page HTTP/1.1"),
        "{seen:?}"
    );
    runtime.shutdown();
}

/// The CLI waits for its one request while the service is overloaded, and then goes on normally.
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set, which is copied; loopback only"]
async fn installed_cli_waits_for_an_overloaded_service() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let listener = toolbar::local(&store);
    let model = thread::spawn(move || {
        for n in 0..4 {
            let (mut socket, _) = read_request(&listener);
            match n {
                0 => upstream(
                    socket,
                    n,
                    Some(("Bash", json!({"command":"echo once >> count"}))),
                    "",
                ),
                3 => upstream(socket, n, None, "done"),
                _ => write!(
                    socket,
                    "HTTP/1.1 504 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap(),
            }
        }
    });
    let change = PolicyChange::PermissionMode(Permission::BypassPermissions);
    store.change_policy(key.0, key.1, change).unwrap();
    let runtime = Runtimes::default();
    runtime.configure(Some(environment::Program::fixture(&tools)));
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    wait(&runtime, key, Status::Idle);
    let target = fifo::target(&runtime, &store, key);
    let input = fifo::input(&store, target, "work");
    let owner = runtime
        .submit_text(&store, input)
        .unwrap()
        .execution
        .unwrap();
    let packets = streaming::until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    let shown: Vec<_> = packets
        .iter()
        .filter(|p| matches!(p.event, Output::Retry { .. }))
        .map(|p| json!(p.event))
        .map(|e| {
            (
                e["state"].clone(),
                e["attempt"].clone(),
                e["status"].clone(),
            )
        })
        .collect();
    let row = |state: &str, attempt: u32| (json!(state), json!(attempt), json!(504));
    assert_eq!(
        shown,
        [row("waiting", 1), row("waiting", 2), row("recovered", 2)]
    );
    // The tool before it did not run again.
    assert_eq!(fs::read_to_string(p.path.join("count")).unwrap(), "once\n");
    model.join().unwrap();
    runtime.shutdown();
}
