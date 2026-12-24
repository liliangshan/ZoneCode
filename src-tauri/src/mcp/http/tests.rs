//! Real loopback sockets. Each test scripts its own answers and inspects what was sent.
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::Arc,
    thread,
    time::Instant,
};

pub(in crate::mcp) struct Seen {
    pub verb: String,
    pub headers: String,
    pub body: Value,
}

/// Raw bytes to write. `hold` then keeps the socket open for that long.
pub(in crate::mcp) struct Answer {
    pub raw: String,
    pub hold: Duration,
}

pub(in crate::mcp) fn answer_with(status: &str, headers: &str, body: &str) -> Answer {
    Answer {
        raw: format!(
            "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n{headers}\r\n{body}",
            body.len()
        ),
        hold: Duration::ZERO,
    }
}

pub(in crate::mcp) fn json_reply(id: &Value, result: Value) -> Answer {
    answer_with(
        "200 OK",
        "content-type: application/json\r\n",
        &json!({"jsonrpc":"2.0","id":id,"result":result}).to_string(),
    )
}

/// Notifications, answers and session ends are accepted without a script.
pub(in crate::mcp) fn serve(
    script: impl Fn(&Seen) -> Answer + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/mcp", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let (script, seen) = (Arc::new(script), log.clone());
    thread::spawn(move || {
        for socket in listener.incoming() {
            let (mut socket, script, seen) = (socket.unwrap(), script.clone(), seen.clone());
            thread::spawn(move || {
                let mut input = BufReader::new(socket.try_clone().unwrap());
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    if input.read_line(&mut headers).unwrap_or(0) == 0 {
                        return;
                    }
                }
                let headers = headers.to_lowercase();
                let size = headers
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: ")?.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0; size];
                input.read_exact(&mut body).unwrap();
                let request = Seen {
                    verb: headers.split(' ').next().unwrap().into(),
                    headers,
                    body: serde_json::from_slice(&body).unwrap_or_default(),
                };
                let scripted = request.body["method"].is_string() && !request.body["id"].is_null();
                let answer = if scripted {
                    script(&request)
                } else {
                    answer_with("202 Accepted", "", "")
                };
                seen.lock().unwrap().push(request);
                let _ = socket.write_all(answer.raw.as_bytes());
                thread::sleep(answer.hold);
            });
        }
    });
    (address, log)
}

fn fields(items: &[(&str, &str)]) -> BTreeMap<String, String> {
    items
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

async fn ask(http: &Http, method: &str) -> Result<Reply, Issue> {
    http.request(http.reserve(), method, json!({})).await
}

#[test]
fn addresses_and_headers_are_checked_before_any_connection() {
    for good in [
        "https://mcp.fixture.invalid/v1/mcp",
        "http://127.0.0.1:3000/mcp",
        "http://[::1]:3000/",
    ] {
        assert!(Http::new(good, &fields(&[("Authorization", "Bearer x")])).is_ok());
    }
    for bad in [
        "",
        "mcp",
        "http://mcp.fixture.invalid/",
        "http://localhost:3000/",
        "http://127.0.0.1.fixture.invalid/",
        "https://user:pass@fixture.invalid/",
        "https://fixture.invalid/?token=x",
        "https://fixture.invalid/#x",
        "https://fixture.invalid/a b",
        "file:///etc/hosts",
    ] {
        assert_eq!(
            Http::new(bad, &fields(&[])).err(),
            Some(Issue::Invalid),
            "{bad}"
        );
    }
    for bad in [
        ("Host", "other"),
        ("content-length", "1"),
        ("Mcp-Session-Id", "x"),
        ("bad name", "x"),
        ("X-Token", "a\r\nX-Other: b"),
    ] {
        assert!(Http::new("https://fixture.invalid/", &fields(&[bad])).is_err());
    }
    let twice = fields(&[("X-Token", "a"), ("x-token", "b")]);
    assert!(Http::new("https://fixture.invalid/", &twice).is_err());
}

#[tokio::test]
async fn sessions_and_configured_headers_accompany_every_request() {
    let (address, log) = serve(|r| {
        let mut answer = json_reply(&r.body["id"], json!({"method":r.body["method"]}));
        if r.body["method"] == "initialize" {
            answer.raw = answer
                .raw
                .replacen("\r\n", "\r\nmcp-session-id: session-1\r\n", 1);
        }
        answer
    });
    let http = Http::new(&address, &fields(&[("X-Api-Key", "k-1")])).unwrap();
    assert!(ask(&http, "initialize").await.is_ok());
    http.set_version("2025-06-18");
    assert_eq!(
        ask(&http, "tools/list").await,
        Ok(Reply::Result(json!({"method":"tools/list"})))
    );
    http.notify("notifications/initialized", json!({}))
        .await
        .unwrap();
    http.close().await;
    http.close().await;
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 4);
    assert!(!log[0].headers.contains("mcp-session-id"));
    for (i, seen) in log.iter().enumerate() {
        assert!(seen.headers.contains("x-api-key: k-1\r\n"));
        if i > 0 {
            assert!(seen.headers.contains("mcp-session-id: session-1\r\n"));
            assert!(
                seen.headers
                    .contains("mcp-protocol-version: 2025-06-18\r\n")
            );
        }
    }
    assert_eq!(log[3].verb, "delete");
}

#[tokio::test]
async fn failures_are_told_apart_and_never_retried() {
    let (address, log) = serve(|r| match r.body["method"].as_str().unwrap() {
        "initialize" => {
            let mut a = json_reply(&r.body["id"], json!({}));
            a.raw = a.raw.replacen("\r\n", "\r\nmcp-session-id: s\r\n", 1);
            a
        }
        "401" => answer_with("401 Unauthorized", "", "no"),
        "403" => answer_with("403 Forbidden", "", "no"),
        "404" => answer_with("404 Not Found", "", "no"),
        "302" => answer_with("302 Found", "location: https://fixture.invalid/\r\n", ""),
        "500" => answer_with("500 Internal Server Error", "", "trace"),
        "400" => answer_with(
            "400 Bad Request",
            "content-type: application/json\r\n",
            r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32022,"message":"use 2026-07-28"}}"#,
        ),
        "html" => answer_with("200 OK", "content-type: text/html\r\n", "<p>login</p>"),
        "session" => {
            let mut a = json_reply(&r.body["id"], json!({}));
            a.raw = a.raw.replacen("\r\n", "\r\nmcp-session-id: other\r\n", 1);
            a
        }
        "other" => json_reply(&json!(9999), json!({})),
        "cut" => Answer {
            raw: "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 90\r\n\r\n{"
                .into(),
            hold: Duration::ZERO,
        },
        _ => Answer {
            raw: String::new(),
            hold: Duration::ZERO,
        },
    });
    let mut http = Http::new(&address, &fields(&[])).unwrap();
    // No session yet: a wrong address, not an expired session.
    assert_eq!(ask(&http, "404").await, Err(Issue::Status));
    ask(&http, "initialize").await.unwrap();
    for (method, issue) in [
        ("401", Issue::Denied),
        ("403", Issue::Denied),
        ("404", Issue::SessionExpired),
        ("302", Issue::Status),
        ("500", Issue::Status),
        ("html", Issue::Protocol),
        ("session", Issue::Protocol),
        ("other", Issue::Protocol),
        ("cut", Issue::Exited),
        ("closed", Issue::Exited),
    ] {
        assert_eq!(ask(&http, method).await, Err(issue), "{method}");
    }
    assert!(matches!(
        ask(&http, "400").await,
        Ok(Reply::Error { code: -32022, .. })
    ));
    assert_eq!(log.lock().unwrap().len(), 13);

    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let gone = Http::new(&format!("http://{port}/"), &fields(&[])).unwrap();
    assert_eq!(ask(&gone, "x").await, Err(Issue::Offline));

    let (address, _) = serve(|_| Answer {
        raw: String::new(),
        hold: Duration::from_secs(5),
    });
    http = Http::new(&address, &fields(&[])).unwrap();
    http.first = Duration::from_millis(200);
    let started = Instant::now();
    assert_eq!(ask(&http, "slow").await, Err(Issue::Timeout));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn event_streams_end_at_the_reply_and_answer_pings() {
    let (address, log) = serve(|r| {
        let id = &r.body["id"];
        let reply = json!({"jsonrpc":"2.0","id":id,"result":"完成"}).to_string();
        let (head, tail) = reply.split_at(reply.find(',').unwrap() + 1);
        let events = match r.body["method"].as_str().unwrap() {
            "stream" => format!(
                ": hello\r\n\r\nevent: message\r\ndata: {}\r\n\r\ndata: {}\n\ndata:{}\n\ndata: {{\"jsonrpc\":\"2.0\",\"id\":77,\"result\":1}}\n\nid: 1\ndata: {head}\ndata: {tail}\n\n",
                json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"}),
                json!({"jsonrpc":"2.0","id":"p","method":"ping"}),
                json!({"jsonrpc":"2.0","id":"q","method":"sampling/createMessage"}),
            ),
            "flood" => format!(
                "data: {}\n\n",
                json!({"method":"x","params":"x".repeat(FRAME)})
            ),
            _ => "data: {}\n\n".into(),
        };
        // The stream stays open after "stream", as real servers may leave it.
        let hold = if r.body["method"] == "stream" { 3 } else { 0 };
        Answer {
            raw: format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream; charset=utf-8\r\nconnection: close\r\n\r\n{events}"
            ),
            hold: Duration::from_secs(hold),
        }
    });
    let http = Http::new(&address, &fields(&[])).unwrap();
    let started = Instant::now();
    assert_eq!(ask(&http, "stream").await, Ok(Reply::Result(json!("完成"))));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(http.take_tools_changed() && !http.take_tools_changed());
    {
        let log = log.lock().unwrap();
        let answer = |id: &str| {
            let found = log.iter().find(|r| r.body["id"] == id).unwrap();
            found.body.clone()
        };
        assert_eq!(answer("p")["result"], json!({}));
        assert_eq!(answer("q")["error"]["code"], -32601);
    }
    assert_eq!(ask(&http, "flood").await, Err(Issue::Protocol));
    assert_eq!(ask(&http, "ended").await, Err(Issue::Exited));
}
