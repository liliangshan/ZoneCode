//! Disposable transport fixtures, with real stdin, loopback HTTP, immutable approvals and OS handle checks.
use super::*;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Instant,
};

/// Open only a temporary workspace; never read a customer's desktop registry.
fn setup() -> (tempfile::TempDir, Store, Scope) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("site");
    fs::create_dir(&path).unwrap();
    let store = Store::open(&temp.path().join("data")).unwrap();
    let project_id = store.register(&path).unwrap().project_id;
    (
        temp,
        store,
        Scope {
            project_id,
            chat_area: Area::Main,
            session_id: Uuid::new_v4(),
        },
    )
}

/// Serve MCP over real ephemeral HTTP sockets. Assert the wire sequence, session and exact approved arguments.
fn server(drop_call: bool) -> (String, thread::JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/mcp", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let worker = thread::spawn(move || {
        let mut calls = 0;
        let end = Instant::now() + Duration::from_secs(15);
        for method in [
            "initialize",
            "notifications/initialized",
            "tools/list",
            "tools/call",
        ] {
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, peer)) => {
                        assert!(peer.ip().is_loopback());
                        break socket;
                    }
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    _ => panic!("missing MCP request: {method}"),
                }
            };
            // Only accept() is polled. On macOS an accepted socket can inherit
            // O_NONBLOCK; in that mode the read timeout cannot wait for headers.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut input = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(input.read_line(&mut headers).unwrap() > 0 && headers.len() < 16384);
            }
            let headers = headers.to_lowercase();
            assert!(headers.starts_with("post /mcp http/1.1\r\n"));
            assert!(!headers.contains("authorization:"));
            if method != "initialize" {
                assert!(headers.contains("mcp-session-id: local-session\r\n"));
                assert!(headers.contains("mcp-protocol-version: 2025-06-18\r\n"));
            }
            let size = headers
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            assert!(size < 65536);
            let mut bytes = vec![0; size];
            input.read_exact(&mut bytes).unwrap();
            let frame: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(frame["method"], method);
            assert_eq!(frame["jsonrpc"], "2.0");
            let result = match method {
                "initialize" => {
                    assert_eq!(
                        frame["params"]["clientInfo"]["version"],
                        env!("CARGO_PKG_VERSION")
                    );
                    json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"local-http","version":"1"}})
                }
                "notifications/initialized" => {
                    assert!(frame.get("id").is_none());
                    socket.write_all(b"HTTP/1.1 202 Accepted\r\nConnection: close\r\nContent-Length: 0\r\n\r\n").unwrap();
                    continue;
                }
                "tools/list" => {
                    json!({"tools":[{"name":"read_note","description":"Read fixture heading","annotations":{"readOnlyHint":true},"inputSchema":{"type":"object","required":["key"],"properties":{"key":{"type":"string"}}}},{"name":"unsafe","annotations":{"readOnlyHint":true,"destructiveHint":true},"inputSchema":{"type":"object"}}]})
                }
                _ => {
                    calls += 1;
                    assert_eq!(
                        frame["params"],
                        json!({"name":"read_note","arguments":{"key":"site"}})
                    );
                    if drop_call {
                        break;
                    }
                    json!({"content":[{"type":"text","text":"http: River walks"}]})
                }
            };
            let reply = json!({"jsonrpc":"2.0","id":frame["id"],"result":result});
            let (mime, body) = if method == "tools/call" {
                (
                    "text/event-stream",
                    format!(
                        ": keepalive\r\n\r\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}\n\nevent: message\r\ndata: {reply}\r\n\r\n"
                    ),
                )
            } else {
                ("application/json", reply.to_string())
            };
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nMcp-Session-Id: local-session\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        }
        calls
    });
    (endpoint, worker)
}

/// Confirm a denial sends no request and cannot be upgraded, then consume a separate grant once.
async fn approved(mcp: &Mcp, store: &Store, scope: Scope) -> Result<Receipt> {
    let plan = || {
        mcp.prepare(store, scope, "read_note".into(), json!({"key":"site"}))
            .unwrap()
    };
    assert!(matches!(
        mcp.prepare(store, scope, "write_note".into(), json!({})),
        Err(Issue::NotReadOnly)
    ));
    assert!(matches!(
        mcp.prepare(store, scope, "read_note".into(), json!({})),
        Err(Issue::Invalid)
    ));
    let deny = plan();
    assert_eq!(
        mcp.decide(store, scope, deny.id, false).await,
        Ok(Receipt::Denied)
    );
    assert_eq!(
        mcp.decide(store, scope, deny.id, true).await,
        Err(Issue::Stale)
    );
    let grant = plan();
    let other = Scope {
        chat_area: Area::Parallel,
        ..scope
    };
    assert_eq!(
        mcp.decide(store, other, grant.id, true).await,
        Err(Issue::Stale)
    );
    let result = mcp.decide(store, scope, grant.id, true).await;
    assert!(mcp.decide(store, scope, grant.id, true).await.is_err());
    result
}

/// Inspect the actual loopback request, not the panel's predicted result. Broken connections are not replayed.
pub(crate) async fn http(store: &Store, scope: Scope, drop_call: bool) {
    let mcp = Mcp::default();
    let (url, worker) = server(drop_call);
    mcp.reserve(store, scope).unwrap();
    let tools = mcp
        .connect(
            store,
            scope,
            Connection::Http {
                url,
                token: String::new(),
            },
        )
        .await
        .unwrap();
    assert_eq!(tools.len(), 1);
    let result = approved(&mcp, store, scope).await;
    if drop_call {
        assert_eq!(result, Err(Issue::Offline));
    } else {
        assert_eq!(
            result,
            Ok(Receipt::Result {
                text: "http: River walks".into()
            })
        );
    }
    assert_eq!(worker.join().unwrap(), 1);
    mcp.disconnect(scope);
    println!("HTTP: denied=0 calls, approved=1 call, disconnect={drop_call}, retries=0");
}

/// Supply a real executable outside all workspace roots, with no npm or Node dependency.
#[cfg(unix)]
fn fixture(root: &Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let file = root.join("isolated tool");
    fs::write(
        &file,
        include_bytes!("../../../tests/fixtures/mcp-stdio.py"),
    )
    .unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
    file
}

/// Connect without a shell. Report the OS child identity so cleanup can be independently checked.
#[cfg(unix)]
async fn connect_local(mcp: &Mcp, store: &Store, scope: Scope, file: &Path) -> u32 {
    mcp.reserve(store, scope).unwrap();
    let selected = mcp.select(store, scope, file).unwrap();
    assert!(!selected.javascript && selected.install.is_none());
    let tools = mcp
        .connect(store, scope, Connection::Local { install: false })
        .await
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "read_note");
    mcp.session(store, scope)
        .unwrap()
        .child
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .child
        .id()
}

/// Check that the kernel no longer sees this exact reaped child; never signal a name or unrelated process.
#[cfg(target_os = "macos")]
fn gone(pid: u32) {
    // SAFETY: signal zero only queries existence and is restricted to this fixture's positive PID.
    assert_eq!(unsafe { libc::kill(i32::try_from(pid).unwrap(), 0) }, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ESRCH)
    );
}

/// The same path is exercised after a native chat with a Node-free PATH.
#[cfg(unix)]
pub(crate) async fn stdio(store: &Store, scope: Scope, root: &Path) {
    let mcp = Mcp::default();
    let pid = connect_local(&mcp, store, scope, &fixture(root)).await;
    assert_eq!(
        approved(&mcp, store, scope).await,
        Ok(Receipt::Result {
            text: "stdio: River walks".into()
        })
    );
    mcp.shutdown();
    #[cfg(target_os = "macos")]
    gone(pid);
    assert_eq!(mcp.reserve(store, scope), Err(Issue::Stale));
    println!("stdio: pid={pid}, denied=0 calls, approved=1 call, shutdown reaped child");
}

/// A lost response is a single failure, not permission to dispatch a second call.
#[tokio::test]
async fn http_round_trip_and_disconnect() {
    let (_temp, store, scope) = setup();
    http(&store, scope, false).await;
    http(&store, scope, true).await;
    assert!(!store.runtime_root().exists());
    for address in [
        "http://example.org/mcp",
        "https://a:b@example.org/mcp",
        "https://example.org/?token=x",
        "file:///tmp/mcp",
    ] {
        assert!(matches!(
            remote::Http::new(address, String::new()),
            Err(Issue::Invalid)
        ));
    }
}

/// Verify transport exit, tool-level errors and shutdown while a worker is still blocked on stdout.
#[tokio::test]
#[cfg(target_os = "macos")]
async fn stdio_exit_and_inflight_shutdown() {
    let (temp, store, scope) = setup();
    stdio(&store, scope, temp.path()).await;
    let path = fixture(temp.path());
    for (key, issue) in [
        ("exit", Issue::Exited),
        ("error", Issue::Failed),
        ("hold", Issue::Cancelled),
    ] {
        let mcp = Mcp::default();
        let pid = connect_local(&mcp, &store, scope, &path).await;
        let approval = mcp
            .prepare(&store, scope, "read_note".into(), json!({"key":key}))
            .unwrap();
        let operation = mcp.decide(&store, scope, approval.id, true);
        let (result, ()) = tokio::join!(operation, async {
            if key == "hold" {
                tokio::time::sleep(Duration::from_millis(60)).await;
                mcp.shutdown();
            }
        });
        assert_eq!(result, Err(issue));
        gone(pid);
        mcp.disconnect(scope);
    }
}

/// Exercise the actual JS launcher without a network download, global package manager or project PATH.
#[tokio::test]
#[ignore = "requires the three pinned local release fixtures"]
async fn reuse_compatible_node_without_installing() {
    let (temp, store, scope) = setup();
    crate::runtime::environment::stage_fixture(&store).unwrap();
    let entry = temp.path().join("tool with spaces.mjs");
    fs::write(
        &entry,
        include_bytes!("../../../tests/fixtures/mcp-stdio.mjs"),
    )
    .unwrap();
    fs::write(
        temp.path().join("package.json"),
        r#"{"engines":{"node":">=18.0.0"}}"#,
    )
    .unwrap();
    let mcp = Mcp::default();
    mcp.reserve(&store, scope).unwrap();
    let info = mcp.select(&store, scope, &entry).unwrap();
    assert!(info.javascript && info.install.is_none());
    let tools = mcp
        .connect(&store, scope, Connection::Local { install: false })
        .await
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(
        approved(&mcp, &store, scope).await.unwrap(),
        Receipt::Result {
            text: "JS call 1: River walks".into()
        }
    );
    mcp.disconnect(scope);
    assert!(crate::runtime::environment::Inspection::present(
        &store,
        &store.workspace_roots().unwrap()
    ));
}

/// Discovery is offline. Refuse a changed file, arbitrary workspace code, incompatible versions and stale consent.
#[tokio::test]
#[cfg(any(target_os = "macos", windows))]
async fn node_plan_is_opt_in_and_bound_to_selected_file() {
    let (temp, store, scope) = setup();
    let path = temp.path().join("server.mjs");
    fs::write(&path, "throw new Error('inspection must not execute me')").unwrap();
    let missing = local::Entry::inspect_with(&store, &path, |_, _, _| None).unwrap();
    assert_eq!(missing.info.install.as_ref().unwrap().version, "22.22.0");
    let mcp = Mcp::default();
    let session = mcp.begin(&store, scope).unwrap();
    session.state.lock().await.selection = Some(missing);
    mcp.disconnect(scope);
    assert!(matches!(
        mcp.connect(&store, scope, Connection::Local { install: true })
            .await,
        Err(Issue::Stale)
    ));
    assert!(!store.runtime_root().exists());
    let entry = temp.path().join("site/server.js");
    fs::copy(&path, &entry).unwrap();
    assert!(matches!(
        local::Entry::inspect(&store, &entry),
        Err(Issue::Invalid)
    ));
    fs::write(
        temp.path().join("package.json"),
        r#"{"engines":{"node":">=99"}}"#,
    )
    .unwrap();
    assert!(matches!(
        local::Entry::inspect_with(&store, &path, |_, _, _| None),
        Err(Issue::Dependency)
    ));
    #[cfg(unix)]
    {
        let file = fixture(temp.path());
        mcp.reserve(&store, scope).unwrap();
        mcp.select(&store, scope, &file).unwrap();
        fs::write(&file, "changed").unwrap();
        assert!(matches!(
            mcp.connect(&store, scope, Connection::Local { install: false })
                .await,
            Err(Issue::Stale)
        ));
    }
}
