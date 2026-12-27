//! The built-in browser as the model uses it: a real CLI, the installed Chromium and a scripted model.
use super::{controls::installed::upstream, streaming::read_request, *};
use crate::{
    browser_tool::PREFIX,
    storage::{Permission, PolicyChange},
};
use std::{
    io::{Read, Write},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

#[cfg(target_os = "macos")]
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set and ZONECODE_TEST_BROWSER the Chromium program; both are copied; loopback only"]
async fn installed_cli_uses_the_browser() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let chromium = PathBuf::from(std::env::var_os("ZONECODE_TEST_BROWSER").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    // A clone takes no space, and the files are checked like the originals.
    let installed = chromium
        .ancestors()
        .find(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("chromium-"))
        })
        .unwrap();
    let root = store.runtime_root();
    fs::create_dir_all(&root).unwrap();
    let cloned = Command::new("/bin/cp")
        .arg("-cRp")
        .args([
            installed,
            root.join(installed.file_name().unwrap()).as_path(),
        ])
        .status()
        .unwrap();
    assert!(cloned.success());
    let listener = toolbar::local(&store);
    fs::write(p.path.join("own.txt"), "own").unwrap();
    let secret = tmp.path().join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    let pages = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", pages.local_addr().unwrap());
    thread::spawn(move || {
        for socket in pages.incoming() {
            let mut socket = socket.unwrap();
            let _ = socket.read(&mut [0; 4096]);
            let body = "<title>Walks</title><p>River walks</p><input type=file onchange='document.title=this.files[0].name'>";
            let _ = write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let model = thread::spawn(move || {
        let name = |tool: &str| format!("{PREFIX}{tool}");
        let mut n = 0;
        let mut turn = |tool: Option<(&str, Value)>, expected: &[&str]| {
            let (socket, body) = read_request(&listener);
            let last = body["messages"].as_array().unwrap().last().unwrap()["content"].to_string();
            for text in expected {
                let short: String = last.chars().take(2000).collect();
                assert!(last.contains(text), "{n}: {text} is not in {short}");
            }
            if n == 0 {
                let tools = body["tools"].as_array().unwrap();
                let own = |v: &&Value| v["name"].as_str().unwrap().starts_with(PREFIX);
                assert_eq!(tools.iter().filter(own).count(), 10);
            }
            let text = if tool.is_none() { "done" } else { "" };
            upstream(socket, n, tool, text);
            n += 1;
        };
        turn(Some((&name("browser_open"), json!({"url":url}))), &[]);
        turn(
            Some((&name("browser_get_source"), json!({}))),
            &["Title: Walks"],
        );
        turn(
            Some((&name("browser_screenshot"), json!({}))),
            &["<p>River walks</p>"],
        );
        // The picture itself arrives, and no path of this computer.
        turn(None, &["image/jpeg", "/9j/"]);
        // After a permission in the next turn.
        turn(Some((&name("browser_get_content"), json!({}))), &[]);
        turn(None, &["River walks"]);
        // Full access again: a file of the project goes at once, any other one waits for the user.
        let upload = name("browser_upload");
        turn(Some((&upload, json!({"paths":["own.txt"]}))), &[]);
        turn(
            Some((&upload, json!({"paths":[secret]}))),
            &["Title: own.txt"],
        );
        turn(None, &["Title: secret.txt"]);
        turn(Some((&upload, json!({"paths":[secret]}))), &[]);
        turn(None, &["Declined"]);
        // The setting takes effect at once.
        turn(Some((&upload, json!({"paths":[secret]}))), &[]);
        turn(None, &["Title: secret.txt"]);
    });
    let policy = |change| store.change_policy(key.0, key.1, change).unwrap();
    policy(PolicyChange::PermissionMode(Permission::BypassPermissions));
    let runtime = Runtimes::default();
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../node_modules/playwright-core");
    let browsers = runtime.browsers();
    browsers.connect(
        store.clone(),
        core.canonicalize().unwrap(),
        tmp.path().join("downloads"),
    );
    let opened = Arc::new(AtomicUsize::new(0));
    let count = opened.clone();
    browsers.on_open(move |project, area| {
        assert_eq!((project, area), key);
        count.fetch_add(1, Ordering::SeqCst);
    });
    runtime.configure(Some(environment::Program::fixture(&tools)));
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    wait(&runtime, key, Status::Idle);
    for (i, text) in [
        "look at the page",
        "ask first",
        "outside",
        "refused",
        "allowed",
    ]
    .iter()
    .enumerate()
    {
        if i == 1 {
            policy(PolicyChange::PermissionMode(Permission::AcceptEdits));
        }
        if i == 2 {
            policy(PolicyChange::PermissionMode(Permission::BypassPermissions));
        }
        if i == 4 {
            let saved = serde_json::from_value(json!({
                "schemaVersion":1,"theme":"dark","language":null,"size":"normal","uiFont":"system","chatFont":"inherit",
                "startup":true,"finished":true,"question":true,"authorization":true,"browserUpload":"allow"
            }));
            store.save_preferences(&saved.unwrap()).unwrap();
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
        if (1..4).contains(&i) {
            let Output::Permission { request_id, .. } = &first.last().unwrap().event else {
                panic!("no permission dialog: {first:?}");
            };
            let decision = if i == 3 {
                ControlDecision::Deny
            } else {
                ControlDecision::Allow
            };
            runtime
                .answer_confirmed(owner, request_id, decision)
                .await
                .unwrap();
        }
        assert!(
            i != 4 || matches!(first.last().unwrap().event, Output::Terminal { .. }),
            "asked although all uploads are allowed"
        );
        let packets =
            streaming::until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(
            matches!(
                packets.last().unwrap().event,
                Output::Terminal {
                    outcome: TurnOutcome::Succeeded
                }
            ),
            "turn {i}: {packets:?}"
        );
        let cards = packets.iter().filter(|p| {
            matches!(&p.event, Output::External { service, tool, .. } if service == "ZoneCode" && tool.starts_with("browser_"))
        });
        assert!(cards.count() >= if i == 0 { 3 } else { 1 });
        wait(&runtime, key, Status::Idle);
    }
    model.join().unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    runtime.shutdown();
}
