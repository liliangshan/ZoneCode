use super::super::{
    http::tests::{Answer, Seen, answer_with, json_reply, serve},
    result::{Output, render},
    snapshot::{Check, Snapshot},
    stdio::tests::{group, members, service},
};
use super::*;
use std::{collections::BTreeMap, sync::Arc};

const LIMIT: Duration = Duration::from_secs(10);

fn hello(version: &str) -> Value {
    json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"s","version":"2"}})
}

fn remote(
    script: impl Fn(&Seen) -> Answer + Send + Sync + 'static,
) -> (Client, Arc<Mutex<Vec<Seen>>>) {
    let (address, log) = serve(script);
    let headers = BTreeMap::from([("Authorization".to_owned(), "Bearer abc".to_owned())]);
    let http = Http::new(&address, &headers).unwrap();
    (Client::new(Transport::Remote(Box::new(http))), log)
}

#[tokio::test]
async fn local_and_remote_services_share_one_conversation() {
    let connection = service("tools");
    let id = group(&connection);
    let mut local = Client::new(Transport::Local(connection));
    local.connect(LIMIT).await.unwrap();
    let first = Snapshot::capture(&local, "db", LIMIT).await.unwrap();
    assert_eq!(
        (&*first.protocol, &*first.server),
        ("2025-03-26", "fixture 1")
    );
    let listed: Vec<_> = first
        .tools
        .iter()
        .map(|t| (&*t.name, t.read_only))
        .collect();
    assert_eq!(
        listed,
        [
            ("read", true),
            ("write", false),
            ("twice", false),
            ("broken", false)
        ]
    );
    let usable: Vec<_> = first.tools.iter().map(|t| t.problem.is_none()).collect();
    assert_eq!(usable, [true, true, false, false]);
    assert_eq!(first.check(&first, "write"), Check::Same);
    local.close().await.unwrap();
    assert_eq!(members(id), 0);

    let (mut client, log) = remote(|r| {
        json_reply(
            &r.body["id"],
            match (&r.body["method"], &r.body["params"]["cursor"]) {
                (m, _) if m == "initialize" => hello("2025-11-25"),
                (_, Value::Null) => json!({"tools":[{"name":"a"}],"nextCursor":"2"}),
                _ => json!({"tools":[{"name":"b"}],"nextCursor":""}),
            },
        )
    });
    client.connect(LIMIT).await.unwrap();
    assert_eq!(client.tools(LIMIT).await.unwrap().len(), 2);
    assert_eq!((&*client.protocol, &*client.server), ("2025-11-25", "s 2"));
    // Only the handshake and the list. No tool was called.
    let log = log.lock().unwrap();
    let methods: Vec<_> = log.iter().map(|r| r.body["method"].clone()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/list"
        ]
    );
    assert!(
        log[3]
            .headers
            .contains("mcp-protocol-version: 2025-11-25\r\n")
    );
}

#[tokio::test]
async fn unusable_services_are_named_for_what_they_are() {
    let mut local = Client::new(Transport::Local(service("modern")));
    assert_eq!(local.connect(LIMIT).await, Err(Issue::Version));
    assert!(local.diagnostic().contains("use 2026-07-28"));
    local.close().await.unwrap();

    let error = |code: i64, text: &'static str| {
        move |r: &Seen| {
            answer_with(
                "400 Bad Request",
                "content-type: application/json\r\n",
                &json!({"jsonrpc":"2.0","id":r.body["id"],"error":{"code":code,"message":text}})
                    .to_string(),
            )
        }
    };
    for (code, issue) in [
        (-32022, Issue::Version),
        (-32020, Issue::Version),
        (-32601, Issue::Version),
        (-32000, Issue::Refused),
    ] {
        let (mut client, _) = remote(error(code, "bad token abc"));
        assert_eq!(client.connect(LIMIT).await, Err(issue), "{code}");
        assert_eq!(client.diagnostic(), "bad token [redacted]");
    }
    let mut bare = hello("2025-06-18");
    bare["capabilities"] = json!({});
    for (init, issue) in [
        (hello("2026-07-28"), Issue::Version),
        (json!({}), Issue::Protocol),
        (bare, Issue::NoTools),
    ] {
        let (mut client, _) = remote(move |r| json_reply(&r.body["id"], init.clone()));
        assert_eq!(client.connect(LIMIT).await, Err(issue));
    }
}

#[tokio::test]
async fn incomplete_lists_are_errors() {
    for (page, issue) in [
        (json!({"tools":[]}), Issue::NoTools),
        (json!({}), Issue::Protocol),
        (
            json!({"tools":[{"name":"a"}],"nextCursor":"same"}),
            Issue::Protocol,
        ),
        (
            json!({"tools":[{"name":"a"}],"nextCursor":1}),
            Issue::Protocol,
        ),
        (
            json!({"tools":vec![json!({"name":"a"}); TOOLS + 1]}),
            Issue::Protocol,
        ),
    ] {
        let (client, _) = remote(move |r| json_reply(&r.body["id"], page.clone()));
        assert_eq!(client.tools(LIMIT).await, Err(issue));
    }
}

#[tokio::test]
async fn timeouts_ask_the_service_to_stop_except_during_the_handshake() {
    let (client, log) = remote(|_| Answer {
        raw: String::new(),
        hold: Duration::from_secs(2),
    });
    let short = Duration::from_millis(150);
    for method in ["initialize", "tools/call"] {
        assert_eq!(
            client.request(method, json!({}), short).await,
            Err(Issue::Timeout)
        );
    }
    let cancelled: Vec<_> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.body["method"] == "notifications/cancelled")
        .map(|r| r.body["params"]["requestId"].clone())
        .collect();
    assert_eq!(cancelled, [2]);

    let local = Client::new(Transport::Local(service("")));
    assert_eq!(
        local.request("hold", json!({}), short).await,
        Err(Issue::Timeout)
    );
    let Ok(Reply::Result(seen)) = local.request("seen", json!({}), LIMIT).await else {
        panic!("connection lost")
    };
    assert_eq!(seen[1]["method"], "notifications/cancelled");
    assert_eq!(seen[1]["params"]["requestId"], seen[0]["id"]);
    local.close().await.unwrap();
}

async fn call(client: &Client, name: &str, arguments: Value) -> Result<Output, Issue> {
    let params = json!({"name":name,"arguments":arguments});
    render(client.request("tools/call", params, LIMIT).await?)
}

#[tokio::test]
async fn calls_return_text_errors_or_a_clear_loss() {
    let mut client = Client::new(Transport::Local(service("tools")));
    client.connect(LIMIT).await.unwrap();
    let done = call(&client, "read", json!({"id":5})).await.unwrap();
    assert_eq!((&*done.text, done.failed), ("got {\"id\": 5}", false));
    let failed = call(&client, "write", json!({})).await.unwrap();
    assert_eq!(failed.text, "Tool execution failed.\ngot {}");
    let refused = call(&client, "refuse", json!({})).await.unwrap();
    assert_eq!(refused.text, "Tool execution failed.\nunknown table");
    // The request was written, so whoever called must treat the outcome as unknown.
    assert_eq!(call(&client, "crash", json!({})).await, Err(Issue::Exited));
    client.close().await.unwrap();
}

/// Entries that would grow if a start left something behind.
#[cfg(target_os = "macos")]
fn footprint(temp: &std::path::Path, home: &std::path::Path) -> [usize; 5] {
    let count = |path: &std::path::Path| std::fs::read_dir(path).map_or(0, Iterator::count);
    let rows = |args: &[&str]| {
        let out = std::process::Command::new("/bin/ps").args(args).output();
        String::from_utf8(out.unwrap().stdout).unwrap()
    };
    let me = std::process::id().to_string();
    let children = rows(&["-axo", "ppid=,comm="]);
    let children = children
        .lines()
        .filter(|row| row.split_whitespace().next() == Some(&me) && !row.ends_with("ps"))
        .count();
    let threads = rows(&["-M", "-p", &me]).lines().count();
    let files = count(std::path::Path::new("/dev/fd"));
    [
        children,
        threads,
        files,
        count(temp),
        count(&home.join("bin")),
    ]
}

/// Runs in a process of its own: other tests would change every number measured here.
#[cfg(target_os = "macos")]
#[test]
fn fifty_starts_leave_nothing_behind() {
    use super::super::launch::{Host, Runner, Service, command, secrets};
    use crate::runtime::environment::Program;
    use std::{fs, os::unix::fs::PermissionsExt};

    const CHILD: &str = "ZONECODE_TEST_CYCLES";
    let Some(root) = std::env::var_os(CHILD).map(std::path::PathBuf::from) else {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for dir in ["tools", "project", "home", "temp"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        // Stands in for the private Node.js so the whole launch path is used.
        let node = root.join("tools/node");
        fs::write(&node, "#!/bin/sh\nexec /usr/bin/python3 -I \"$@\"\n").unwrap();
        fs::set_permissions(&node, fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("mcp::client::tests::fifty_starts_leave_nothing_behind")
            .env(CHILD, &root)
            .env("TMPDIR", root.join("temp"))
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("cycles: 50"),
            "{text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        print!("{text}");
        return;
    };
    let program = Program::fixture(&root.join("tools"));
    let (home, temp) = (root.join("home"), root.join("temp"));
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures/mcp-service.py")
        .to_str()
        .unwrap()
        .to_owned();
    let (args, env) = ([script, "tools".into()], BTreeMap::new());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let cycle = || {
        let cmd = command(
            &Service {
                runner: &Runner::Node,
                args: &args,
                env: &env,
                cwd: &root.join("project"),
                logs: &root.join("logs"),
            },
            &Host {
                program: Some(&program),
                home: &home,
                refresh: false,
            },
        )
        .unwrap();
        runtime.block_on(async {
            let connection = Connection::start(cmd, secrets(env.iter())).unwrap();
            let id = group(&connection);
            let mut client = Client::new(Transport::Local(connection));
            client.connect(LIMIT).await.unwrap();
            let tools = Snapshot::capture(&client, "db", LIMIT).await.unwrap();
            assert_eq!(tools.tools.len(), 4);
            assert!(call(&client, "read", json!({})).await.is_ok());
            client.close().await.unwrap();
            assert_eq!(members(id), 0);
        });
    };
    let settled = || {
        // Reader threads end just after the pipes close.
        std::thread::sleep(Duration::from_millis(300));
        footprint(&temp, &home)
    };
    for _ in 0..3 {
        cycle();
    }
    let before = settled();
    for _ in 0..50 {
        cycle();
    }
    let after = settled();
    assert_eq!(before[0], 0);
    assert!(
        before.iter().zip(after).all(|(old, new)| new <= *old),
        "{before:?} -> {after:?}"
    );
    println!("cycles: 50, processes/threads/files/temp/bin {before:?} -> {after:?}");
}
