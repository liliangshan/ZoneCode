//! Real child processes from one local script. Each test owns and ends its own process group.
use super::*;
use std::path::Path;

pub(in crate::mcp) fn service(mode: &str) -> Connection {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/mcp-service.py");
    let mut cmd = Command::new("/usr/bin/python3");
    cmd.arg("-I")
        .arg(script)
        .arg(mode)
        .env_clear()
        .env("DB_PASSWORD", "p\"1")
        .env("DB_PORT", "3306")
        .stderr(std::process::Stdio::piped());
    let fields = [
        ("DB_PASSWORD".to_owned(), "p\"1".to_owned()),
        ("DB_PORT".to_owned(), "3306".to_owned()),
    ];
    let secrets = crate::mcp::launch::secrets(fields.iter().map(|(k, v)| (k, v)));
    Connection::start(cmd, secrets).unwrap()
}

async fn ask(c: &Connection, method: &str) -> Result<Reply, Issue> {
    let mut pending = c.request(method, json!({})).unwrap();
    tokio::time::timeout(Duration::from_secs(10), pending.reply())
        .await
        .expect("no reply")
}

pub(in crate::mcp) fn members(group: u32) -> usize {
    let out = Command::new("/bin/ps")
        .args(["-axo", "pgid="])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter(|row| row.trim() == group.to_string())
        .count()
}

pub(in crate::mcp) fn group(c: &Connection) -> u32 {
    locked(&c.process).as_ref().unwrap().id()
}

#[tokio::test]
async fn replies_follow_their_ids_and_errors_keep_their_text() {
    let c = service("");
    let mut first = c.request("hold", json!({})).unwrap();
    assert_eq!(ask(&c, "release").await, Ok(Reply::Result(json!("second"))));
    assert_eq!(first.reply().await, Ok(Reply::Result(json!("first"))));
    assert_eq!(ask(&c, "batch").await, Ok(Reply::Result(json!("batched"))));
    assert_eq!(
        ask(&c, "fail").await,
        Ok(Reply::Error {
            code: -32602,
            message: "missing table".into()
        })
    );
    assert_eq!(ask(&c, "odd").await, Err(Issue::Protocol));
    // A malformed reply concerns one request. The connection is still in step.
    assert!(matches!(ask(&c, "seen").await, Ok(Reply::Result(_))));
    c.notify("notifications/initialized", json!({})).unwrap();
    let Ok(Reply::Result(seen)) = ask(&c, "seen").await else {
        panic!("connection lost")
    };
    let note = &seen.as_array().unwrap()[seen.as_array().unwrap().len() - 2];
    assert_eq!(note["method"], "notifications/initialized");
    assert!(note.get("id").is_none());
    c.close(Duration::from_secs(2)).unwrap();
    assert_eq!(c.request("seen", json!({})).err(), Some(Issue::Closed));
    assert_eq!(c.notify("seen", json!({})), Err(Issue::Closed));
}

#[tokio::test]
async fn idle_output_is_answered_logged_and_redacted() {
    let c = service("chatty");
    let until = Instant::now() + Duration::from_secs(10);
    let seen = loop {
        let Ok(Reply::Result(seen)) = ask(&c, "seen").await else {
            panic!("connection lost")
        };
        if seen.as_array().unwrap().iter().any(|f| f["id"] == 7) {
            break seen;
        }
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let answer = |id: Value| {
        seen.as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id && f.get("method").is_none())
            .unwrap()
            .clone()
    };
    assert_eq!(answer(json!("ping-1"))["result"], json!({}));
    assert_eq!(answer(json!(7))["error"]["code"], -32601);
    assert!(c.take_tools_changed() && !c.take_tools_changed());
    let text = c.diagnostic();
    assert!(text.contains("starting up, not JSON"), "{text}");
    assert!(text.contains("warning password=[redacted]"), "{text}");
    assert!(text.contains("connecting with [redacted] to port 3306"));
    assert!(!text.contains("p\"1") && !text.contains('\u{1b}'));
    c.close(Duration::from_secs(2)).unwrap();
}

#[tokio::test]
async fn broken_or_endless_output_ends_only_that_connection() {
    for (method, expected) in [
        ("exit", Issue::Exited),
        ("oversize", Issue::Protocol),
        ("flood", Issue::Protocol),
    ] {
        let c = service("");
        let id = group(&c);
        let mut other = c.request("hold", json!({})).unwrap();
        assert_eq!(ask(&c, method).await, Err(expected), "{method}");
        assert_eq!(other.reply().await, Err(expected));
        assert_eq!(c.ended(), Some(expected));
        c.close(Duration::from_millis(300)).unwrap();
        assert_eq!(members(id), 0, "{method}");
    }
}

#[tokio::test]
async fn only_an_unwritten_request_can_be_withdrawn() {
    let c = service("deaf");
    // Larger than any pipe buffer: the writer starts this one and then blocks.
    let first = c.request("big", json!("x".repeat(1024 * 1024))).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while first.phase.load(SeqCst) == QUEUED {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let second = c.request("next", json!({})).unwrap();
    assert!(!first.withdraw());
    assert!(second.withdraw() && second.withdraw());
    let mut held = Vec::new();
    let busy = loop {
        match c.request("next", json!({})) {
            Ok(pending) => held.push(pending),
            Err(issue) => break issue,
        }
    };
    assert_eq!(busy, Issue::Busy);
    assert_eq!(locked(&c.shared.state).waiting.len(), held.len() + 2);
    drop((first, second, held));
    assert!(locked(&c.shared.state).waiting.is_empty());
    let (id, started) = (group(&c), Instant::now());
    c.close(Duration::from_millis(300)).unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(members(id), 0);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn closing_escalates_until_the_whole_group_is_gone() {
    for (mode, processes, least, most) in [
        ("", 1, 0, 900),
        ("term", 1, 1000, 1900),
        ("stubborn", 2, 2000, 4000),
    ] {
        let c = service(mode);
        let id = group(&c);
        assert!(ask(&c, "seen").await.is_ok());
        assert_eq!(members(id), processes, "{mode}");
        let started = Instant::now();
        c.close(Duration::from_secs(1)).unwrap();
        let took = started.elapsed().as_millis();
        assert!((least..most).contains(&took), "{mode}: {took} ms");
        assert_eq!(members(id), 0, "{mode}");
        c.close(Duration::from_secs(1)).unwrap();
    }
    let dropped = service("stubborn");
    let id = group(&dropped);
    assert!(ask(&dropped, "seen").await.is_ok());
    drop(dropped);
    assert_eq!(members(id), 0);
}

#[test]
fn a_shortened_log_never_shows_part_of_a_secret() {
    let secret = "S".repeat(40);
    let mut tail = Tail::default();
    for i in 0..4000 {
        tail.push(format!("{i} token {secret} 中文\n").as_bytes());
        let text = tail.redacted(std::slice::from_ref(&secret));
        if i % 97 == 0 {
            assert!(!text.contains("SS"), "{i}");
        }
        assert!(text.len() <= DIAGNOSTIC);
    }
}

/// Downloads one public package into a disposable npm cache. It never connects to a host.
#[tokio::test]
#[ignore = "requires ZONECODE_TEST_SET, an installed private tool set, and network access"]
async fn a_saved_npx_command_runs_with_the_private_tools() {
    use crate::mcp::launch::{Host, Runner, Service, command, secrets};
    let set = crate::mcp::launch::tests::ToolSet::copied();
    let before = set.state();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (cwd, home, logs) = (root.join("project"), root.join("home"), root.join("logs"));
    for dir in [&cwd, &home, &logs] {
        std::fs::create_dir(dir).unwrap();
    }
    let args = ["-y", "@liangshanli/mcp-server-ssh@1.0.0"].map(str::to_owned);
    let env = [
        ("SSH_HOST", "127.0.0.1"),
        ("SSH_USERNAME", "fixture"),
        ("SSH_PASSWORD", "fixture-password"),
        (
            "SSH_HOST_FINGERPRINT",
            "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .into();
    let cmd = command(
        &Service {
            runner: &Runner::Npx,
            args: &args,
            env: &env,
            cwd: &cwd,
            logs: &logs,
        },
        &Host {
            program: Some(&set.program),
            home: &home,
            refresh: false,
        },
    )
    .unwrap();
    let c = Connection::start(cmd, secrets(env.iter())).unwrap();
    let id = group(&c);
    let mut hello = c
        .request(
            "initialize",
            json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}),
        )
        .unwrap();
    let hello = tokio::time::timeout(Duration::from_secs(100), hello.reply()).await;
    assert!(
        matches!(hello, Ok(Ok(Reply::Result(_)))),
        "{hello:?}\n{}",
        c.diagnostic()
    );
    c.notify("notifications/initialized", json!({})).unwrap();
    let Ok(Reply::Result(list)) = ask(&c, "tools/list").await else {
        panic!("{}", c.diagnostic())
    };
    assert!(!list["tools"].as_array().unwrap().is_empty());
    let processes = members(id);
    c.close(Duration::from_secs(2)).unwrap();
    assert_eq!(members(id), 0);
    println!(
        "{} tools, {processes} processes",
        list["tools"].as_array().unwrap().len()
    );
    // Installing this package builds a native module with the private npm.
    assert_eq!(set.state(), before);
}
