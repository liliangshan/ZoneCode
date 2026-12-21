//! Two real, permission-gated edits of a disposable Field Notes copy. The loopback service
//! supplies deterministic tool calls only; it cannot write the website or claim browser success.
use super::super::streaming::read_request;
use super::*;
use crate::storage::{Protocol, ProviderEdit};
use std::net::TcpListener;

const ORIGINAL: &str = include_str!("../../../../../tests/fixtures/website/index.html");
const DRAWER: &str = include_str!("../../../../../tests/demo/drawer.txt");
const INITIAL: &str = "把手机版顶部导航改成从右侧打开的抽屉，桌面版别动。";
const FOLLOW_UP: &str = "间距再小一点。";
const SAVED: &str =
    "已修改 index.html，手机导航改为右侧抽屉。请从右侧「浏览器预览」打开页面，桌面布局尚未验证。";
const TIGHTENED: &str = "已将手机抽屉的间距从 16 px 调至 8 px。文件已保存，页面效果尚未验证。";

/// Build literal, narrowly scoped Edit arguments from the fixed fixture. Never accept a path or patch from IPC.
fn replacements() -> [(String, String); 2] {
    let start = ORIGINAL.find("    @media (max-width: 640px)").unwrap();
    let stop = ORIGINAL.find("  </script>").unwrap();
    let old = ORIGINAL[start..stop].to_owned();
    assert!(old.contains("button[aria-expanded=true] + nav"));
    let css = include_str!("../../../../../tests/preview-probe/drawer.css");
    let new=old.replace("  </style>", &format!("{css}  </style>"))
        .replace("        <a href=\"#trails\">", "        <button id=\"dismiss\" type=\"button\">Close menu</button>\n        <a href=\"#trails\">")
        .replace("    menu.addEventListener('click', () => setOpen(menu.getAttribute('aria-expanded') !== 'true'));",DRAWER.trim_end());
    assert_eq!(new.matches("    gap: 16px;").count(), 1);
    [
        (old, new),
        ("    gap: 16px;".into(), "    gap: 8px;".into()),
    ]
}

/// Verify the request chain and its tool receipts before releasing the next scripted response.
fn serve(listener: TcpListener, file: PathBuf) {
    let edits = replacements();
    for n in 0..5 {
        let (socket, body) = read_request(&listener);
        let messages = body["messages"].as_array().unwrap();
        let last = &messages.last().unwrap()["content"];
        match n {
            0 => assert!(last.to_string().contains(INITIAL)),
            3 => {
                assert!(last.to_string().contains(FOLLOW_UP));
                assert!(!last.to_string().contains(INITIAL));
                let history = &messages[..messages.len() - 1];
                assert!(
                    history
                        .iter()
                        .any(|v| v["role"] == "user" && v.to_string().contains(INITIAL))
                );
                assert!(
                    history
                        .iter()
                        .any(|v| v["role"] == "assistant" && v.to_string().contains(SAVED))
                );
            }
            _ => {
                let result = last
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| {
                        p["type"] == "tool_result"
                            && p["tool_use_id"] == format!("toolu_site_{}", n - 1)
                    })
                    .unwrap();
                assert_ne!(result["is_error"], true, "tool failed in fixture round {n}");
                if n == 1 {
                    assert!(result.to_string().contains("Weekend walks"));
                }
            }
        }
        let tool = match n {
            0 => Some(("Read", json!({"file_path":file}))),
            1 | 3 => {
                let (old, new) = &edits[usize::from(n == 3)];
                Some((
                    "Edit",
                    json!({"file_path":file,"old_string":old,"new_string":new}),
                ))
            }
            _ => None,
        };
        installed::upstream(socket, n, tool, if n == 2 { SAVED } else { TIGHTENED });
    }
}

/// Allow only the expected edit against the exact preceding bytes. A tool ACK is not a terminal result.
async fn turn(
    r: &Runtimes,
    store: &Store,
    t: QueueTarget,
    file: &Path,
    prompt: &str,
    prior: &str,
    edit: &(String, String),
) -> Execution {
    let owner = r
        .submit_confirmed(store, input(store, t, prompt))
        .await
        .unwrap()
        .execution
        .unwrap();
    let (history, mut live) = r.observe(owner).unwrap();
    let mut replay = history.into_iter();
    let mut observed = false;
    let mut granted = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let packet = match replay.next() {
            Some(p) => p,
            None => tokio::time::timeout_at(deadline, live.recv())
                .await
                .expect("missing CLI result")
                .unwrap(),
        };
        assert_eq!(packet.owner, owner);
        match &packet.event {
            Output::Tool {
                name,
                input: Some(args),
                ..
            } if name == "Edit" => {
                assert!(!observed);
                assert_eq!(args["file_path"], json!(file));
                assert_eq!(args["old_string"], edit.0);
                assert_eq!(args["new_string"], edit.1);
                assert_ne!(args["replace_all"], true);
                observed = true;
            }
            Output::Permission {
                request_id,
                name,
                input: args,
            } => {
                assert_eq!(args["file_path"], json!(file));
                assert!(matches!(name.as_str(), "Read" | "Edit"));
                if name == "Edit" {
                    assert!(!granted);
                    assert_eq!(args["old_string"], edit.0);
                    assert_eq!(args["new_string"], edit.1);
                    assert_ne!(args["replace_all"], true);
                    assert_eq!(fs::read_to_string(file).unwrap(), prior);
                    granted = true;
                }
                respond(r, owner, request_id, Allow, Resolution::Allowed).await;
            }
            Output::Terminal { outcome } => {
                assert_eq!(*outcome, TurnOutcome::Succeeded);
                break;
            }
            Output::Question { .. } => panic!("unexpected question"),
            _ => {}
        }
    }
    assert!(observed, "missing the expected Edit call");
    owner
}

/// Emit only the fixture page and wait for the driver to finish both browsers. An ordinary
/// opt-in cargo test has no driver and runs the two CLI turns without a stdin rendezvous.
fn checkpoint(stage: &str, html: &str) {
    use std::io::Write;
    if std::env::var_os("ZONECODE_DEMO_EVIDENCE").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return;
    }
    println!("ZC_PAGE {}", json!({"stage":stage,"html":html}));
    std::io::stdout().flush().unwrap();
    let mut confirmation = String::new();
    std::io::stdin().read_line(&mut confirmation).unwrap();
    assert_eq!(confirmation.trim(), stage, "browser verification stopped");
}

/// Exercise the production queue, process, relay, journal and preview evidence. Only sanitized
/// fixture versions and public history are sent to the browser verifier, never a profile or real path.
#[tokio::test]
#[ignore = "requires an installed Claude Code CLI and two isolated loopback-driven edits"]
async fn mobile_drawer_follow_up() {
    let (_root, store, [site, peer], _) = setup();
    let file = site.path.join("index.html");
    fs::write(&file, ORIGINAL).unwrap();
    fs::write(peer.path.join("index.html"), ORIGINAL).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                models: row.models,
                protocol: Protocol::Anthropic,
                base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    let copy = file.clone();
    let worker = thread::spawn(move || serve(listener, copy));
    let cli = environment::stage_fixture(&store).unwrap();
    let r = Runtimes::default();
    r.configure(cli.program);
    let startup = store.recover_open().unwrap();
    let key = (site.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let state = wait(&r, key, Status::Idle);
    assert!(state.execution_ready && state.pid.is_some());
    let queue = store.session(key.0, key.1).unwrap();
    let t = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        queue_id: queue.queue().unwrap().queue_id,
        generation: state.generation,
    };
    let edits = replacements();
    checkpoint("before", ORIGINAL);
    let mut prior = ORIGINAL.to_owned();
    let mut executions = vec![];
    assert!(!store.preview_entry_changed(key.0, "index.html"));
    for (i, prompt) in [INITIAL, FOLLOW_UP].into_iter().enumerate() {
        let (old, new) = &edits[i];
        assert_eq!(prior.matches(old.as_str()).count(), 1);
        let execution = turn(&r, &store, t, &file, prompt, &prior, &edits[i]).await;
        assert_eq!(wait(&r, key, Status::Idle).pid, state.pid);
        assert_eq!(execution.generation, state.generation);
        let actual = fs::read_to_string(&file).unwrap();
        assert_eq!(actual, prior.replacen(old, new, 1));
        let changes = store.file_changes(key.0).unwrap();
        assert_eq!(changes.len(), i + 1);
        assert_eq!(changes[0].path, "index.html");
        assert_eq!(changes[0].chat_area, Some(Area::Main));
        let change = store.file_change(key.0, changes[0].id).unwrap();
        assert_eq!(change.before.as_ref(), Some(&prior));
        assert_eq!(change.after.as_ref(), Some(&actual));
        assert!(store.preview_entry_changed(key.0, "index.html"));
        let (_, bytes) = store.preview_asset(key.0, "index.html").unwrap();
        assert_eq!(bytes, actual.as_bytes());
        checkpoint(if i == 0 { "drawer" } else { "compact" }, &actual);
        prior = actual;
        executions.push(execution.execution_id);
    }
    worker.join().unwrap();
    assert_ne!(executions[0], executions[1]);
    let q = queue.queue().unwrap();
    assert!(q.items.is_empty() && q.head.is_none());
    assert_eq!(q.results.len(), 2);
    for (result, id) in q.results.iter().zip(executions) {
        assert_eq!(result["executionId"], id.to_string());
        assert_eq!(result["status"], "succeeded");
    }
    assert_eq!(
        fs::read_to_string(peer.path.join("index.html")).unwrap(),
        ORIGINAL
    );
    assert!(!store.preview_entry_changed(peer.project_id, "index.html"));
    assert!(!store.preview_entry_changed(key.0, "missing.html"));
    let transcript = startup.view(&store, key.0, key.1).unwrap().messages;
    let public: Vec<_> = transcript
        .iter()
        .map(|m| {
            m.segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>()
        })
        .collect();
    assert_eq!(public, [INITIAL, SAVED, FOLLOW_UP, TIGHTENED]);
    // Inject only the failing launcher, not its classification. Use the real journal and file.
    use crate::preview::{Issue, launch_entry};
    let unavailable = || Err(Issue::Unavailable);
    let failure = launch_entry(&store, key.0, "index.html", unavailable).unwrap_err();
    assert_eq!(failure, Issue::EditedUnverified);
    assert_eq!(fs::read_to_string(&file).unwrap(), prior);
    assert_eq!(queue.queue().unwrap().version, q.version);
    assert_eq!(
        launch_entry(&store, peer.project_id, "index.html", unavailable),
        Err(Issue::Unavailable)
    );
    assert_eq!(
        launch_entry(&store, key.0, "missing.html", unavailable),
        Err(Issue::Unavailable)
    );
    assert_eq!(
        launch_entry(&store, key.0, "index.html", || Err(Issue::Stale)),
        Err(Issue::Stale)
    );
    fs::write(&file, "external save").unwrap();
    assert_eq!(
        launch_entry(&store, key.0, "index.html", unavailable),
        Err(Issue::Unavailable)
    );
    r.shutdown();
    if std::env::var_os("ZONECODE_DEMO_EVIDENCE").as_deref() == Some(std::ffi::OsStr::new("1")) {
        println!(
            "ZC_DEMO {}",
            json!({
                "cli":cli.tools[0].package.version,"transport":"scripted-loopback","turns":q.results.len(),
                "sameProcess":true,"priorAnswerSeen":true,"peerUnchanged":true,
                "previewFailure":failure,"fileRetained":true,"queueUnchanged":true,"messages":public
            })
        );
    }
}
