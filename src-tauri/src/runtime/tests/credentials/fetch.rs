//! Credential transport exercises the real grant, approval, private store, worker and TCP client.
use super::*;
use crate::http_tool::{FETCH, NAME};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::mpsc,
    time::Duration,
};

mod recovery;
mod references;

struct Site {
    scene: Scene,
    listener: TcpListener,
    base: String,
    count: usize,
    serial: u32,
}

fn answer(status: u16, headers: &str, body: &[u8]) -> Vec<u8> {
    let mut bytes = format!(
        "HTTP/1.1 {status} synthetic\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend(body);
    bytes
}

fn success() -> Vec<u8> {
    answer(
        200,
        "Content-Type: application/json\r\n",
        br#"{"orders":[1,2]}"#,
    )
}

fn read_wire(mut socket: &std::net::TcpStream) -> String {
    // Darwin can inherit O_NONBLOCK from the polling listener; the accepted stream uses a deadline.
    socket.set_nonblocking(false).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut data = Vec::new();
    let mut need = None;
    loop {
        let mut buf = [0; 16384];
        let n = socket.read(&mut buf).unwrap();
        assert_ne!(n, 0);
        data.extend_from_slice(&buf[..n]);
        if need.is_none()
            && let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n")
        {
            let head = String::from_utf8_lossy(&data[..i]).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|s| s.strip_prefix("content-length: "))
                .map(|s| s.parse::<usize>().unwrap())
                .unwrap_or(0);
            need = Some(i + 4 + len);
        }
        if need == Some(data.len()) {
            return String::from_utf8(data).unwrap();
        }
    }
}

impl Site {
    async fn new(full: bool) -> Self {
        let scene = stage(full).await;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        Self {
            scene,
            listener,
            base,
            count: 0,
            serial: 0,
        }
    }

    fn revision(&self) -> Uuid {
        self.scene
            .store
            .credential_list(self.scene.owner.project_id)
            .unwrap()
            .revision
    }

    fn save(&self, id: &str, path: &str, key: Option<&str>, raw: &str, object: bool) {
        let fields = Fields {
            id: id.into(),
            name: format!("local {id}"),
            description: String::new(),
            url_prefix: format!("{}{path}", self.base),
            inject: if key.is_some() {
                Inject::Header
            } else {
                Inject::Body
            },
            key: key.map(str::to_owned),
        };
        let value = if object {
            Input::Json(raw.to_owned().into())
        } else {
            Input::Text(raw.to_owned().into())
        };
        let rev = self.revision();
        self.scene
            .store
            .edit_credentials(self.scene.owner.project_id, rev, |rows| {
                rows.create(rev, fields, value)
            })
            .unwrap();
    }

    fn args(&self, credential: &str, options: Value) -> Value {
        json!({"credential":credential,"url":format!("{}/api/orders?q=1#client",self.base),"options":options})
    }

    fn bind(&mut self, args: &Value) -> (String, Value) {
        self.serial += 1;
        let id = format!("fetch-{}", self.serial);
        let scene = &self.scene;
        let mut area = locked(&scene.slot);
        let claim = area
            .credential_claim(scene.owner, ModelRole::Normal)
            .unwrap();
        let mut tools =
            vec![json!({"name":NAME,"input_schema":http_tool::definitions()[0]["inputSchema"]})];
        let claim = credentials::filter(&mut tools, Some(claim)).unwrap();
        let stream = area.stream.as_mut().unwrap();
        let request = Uuid::new_v4();
        let answer = Answer {
            calls: vec![Call {
                id: id.clone(),
                name: NAME.into(),
                arguments: args.clone(),
            }],
            ..Default::default()
        };
        stream.observe_request(scene.owner, request, None, false, RequestSignal::Sending);
        stream.bind_calls(request, &answer.calls, &scene.store, false, Some(&claim));
        stream.observe_request(
            scene.owner,
            request,
            None,
            false,
            RequestSignal::Completed(&answer),
        );
        let mut event = callback(&id, self.serial);
        let params = &mut event["request"]["message"]["params"];
        params["name"] = FETCH.into();
        params["arguments"] = args.clone();
        (id, event)
    }

    fn file(&self) -> PathBuf {
        self.scene
            ._tmp
            .path()
            .join("data/credential-receipts")
            .join(format!("{}.json", self.scene.owner.project_id))
    }

    fn evidence(&self) -> Value {
        serde_json::from_slice(&fs::read(self.file()).unwrap()).unwrap()
    }

    /// The mock accepts a real connection, checks the pre-send barrier before answering, and
    /// captures exactly what would have reached the original CLI's input pipe.
    fn exchange(&mut self, args: Value, answer: Option<Vec<u8>>) -> (Value, String) {
        let (id, event) = self.bind(&args);
        self.invoke(&id, &event, answer)
    }

    fn invoke(&mut self, id: &str, event: &Value, answer: Option<Vec<u8>>) -> (Value, String) {
        let revision = self.revision();
        let (tx, rx) = mpsc::sync_channel(4);
        let (old, immediate) = {
            let mut area = locked(&self.scene.slot);
            let old = std::mem::replace(&mut area.process.as_mut().unwrap().input, tx);
            (old, area.invoke_http(event))
        };
        let mut wire = String::new();
        let started = Instant::now();
        let mut response = answer;
        let result = immediate.unwrap_or_else(|| {
            loop {
                if let Ok((mut socket, _)) = self.listener.accept() {
                    self.count += 1;
                    let Some(bytes) = response.take() else {
                        panic!("extra request or forbidden connection");
                    };
                    wire = read_wire(&socket);
                    let evidence = self.evidence();
                    let row = evidence
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|row| row["call"] == id)
                        .unwrap();
                    assert_eq!(row["stage"], "unknown");
                    assert_eq!(row.as_object().unwrap().len(), 7);
                    assert!(!row.to_string().contains("orders"));
                    let _ = socket.write_all(&bytes);
                }
                if let Ok((frame, owner)) = rx.recv_timeout(Duration::from_millis(2)) {
                    assert_eq!(owner, Some(self.scene.owner));
                    assert_eq!(frame["response"]["request_id"], event["request_id"]);
                    let rpc = &frame["response"]["response"]["mcp_response"];
                    assert_eq!(rpc["id"], event["request"]["message"]["id"]);
                    break rpc["result"].clone();
                }
                assert!(
                    started.elapsed() < Duration::from_secs(10),
                    "no reply for {id}"
                );
            }
        });
        let mut area = locked(&self.scene.slot);
        area.process.as_mut().unwrap().input = old;
        denied(&mut area, event);
        assert!(self.listener.accept().is_err());
        assert!(
            response.is_none(),
            "expected a connection for {id}: {result}"
        );
        assert_eq!(self.revision(), revision);
        let text = result["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        if parsed["stage"] == "received" {
            let stream = area.stream.as_mut().unwrap();
            let stage = if parsed["responseWithheld"] == true {
                "withheld"
            } else {
                "undelivered"
            };
            assert!(
                self.evidence()
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["call"] == id && r["stage"] == stage)
            );
            let body = |s: &str| json!({"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":[{"type":"text","text":s}]}]}]});
            stream.settle_fetches(&body("placeholder"));
            assert!(stream.http.fetches.contains_key(id));
            stream.settle_fetches(&body(text));
            assert!(!stream.http.fetches.contains_key(id));
            assert!(
                !self
                    .evidence()
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["call"] == id)
            );
        }
        (parsed, wire)
    }

    fn refuse(&mut self, args: Value) {
        let before = self.count;
        let (result, wire) = self.exchange(args, None);
        assert!(result["error"].is_string() && result["retryAutomatic"] == false);
        assert!(wire.is_empty());
        assert_eq!(self.count, before);
    }
}

#[tokio::test]
async fn selection_errors_are_scoped_to_the_original_call_and_never_connect() {
    for full in [false, true] {
        let mut site = Site::new(full).await;
        site.save("read", "/api/", Some("X-Key"), "fixture-value", false);
        site.save("other", "/else/", Some("X-Key"), "fixture-value", false);
        let rev = site.revision();
        site.scene
            .store
            .edit_credentials(site.scene.owner.project_id, rev, |rows| {
                rows.set_enabled(rev, "read", false)
            })
            .unwrap();
        for (id, expected) in [
            ("gone", "missing"),
            ("other", "scopeMismatch"),
            ("read", "disabled"),
            ("read", "locked"),
        ] {
            if expected == "locked" {
                site.scene.store.close_vault();
            }
            let args = site.args(id, json!({}));
            let (call, event) = site.bind(&args);
            let mut area = locked(&site.scene.slot);
            let mut wrong = event.clone();
            wrong["request"]["message"]["params"]["arguments"]["credential"] = "unbound".into();
            let rejected = area.invoke_http(&wrong).unwrap();
            assert!(rejected.to_string().contains(credentials::DENIED));
            if full {
                let result = area.invoke_http(&event).unwrap();
                let error: Value =
                    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
                assert_eq!(error["error"], expected);
                assert_eq!(error["stage"], "notSent");
                assert_eq!(error["retryAutomatic"], false);
                assert!(!error.to_string().contains("orders"));
            } else {
                let mut prompt = control(expected);
                prompt["request"]["tool_use_id"] = call.into();
                prompt["request"]["tool_name"] = NAME.into();
                prompt["request"]["input"] = args;
                let (tx, rx) = mpsc::sync_channel(1);
                let saved = std::mem::replace(&mut area.process.as_mut().unwrap().input, tx);
                area.apply(&prompt).unwrap();
                area.process.as_mut().unwrap().input = saved;
                let (reply, owner) = rx.try_recv().unwrap();
                assert_eq!(owner, Some(site.scene.owner));
                assert_eq!(
                    reply["response"]["response"],
                    json!({"behavior":"deny","message":expected})
                );
            }
            assert!(
                area.invoke_http(&event)
                    .unwrap()
                    .to_string()
                    .contains(credentials::DENIED)
            );
            assert!(!site.file().exists() && site.listener.accept().is_err());
        }
    }
}

#[tokio::test]
async fn p04_p05_p06_exact_selection_and_scoped_verbatim_headers() {
    let mut site = Site::new(true).await;
    for (id, path, value) in [
        ("admin", "/api/", "abc123"),
        ("second", "/api/", "Bearer abc456"),
        ("other", "/user/", "third"),
    ] {
        site.save(id, path, Some("Authorization"), value, false);
    }
    for id in ["other", "missing", ""] {
        site.refuse(site.args(id, json!({})));
    }
    for bad in [
        "/api",
        "/api-other/",
        "/Api/",
        "/api/../api/orders",
        "/api/%2E%2E/api/",
        "/api/%252f",
        "/api//x",
        "/api/\\x",
        "/api/%5c",
        "/api/%2f",
    ] {
        site.refuse(json!({"url":format!("{}{bad}",site.base),"credential":"admin"}));
    }
    for base in [
        site.base.replace("http:", "https:"),
        site.base.replace("127.0.0.1", "localhost"),
        site.base.replace("127.0.0.1", "127.1"),
        "http://127.0.0.1:1".into(),
    ] {
        site.refuse(json!({"url":format!("{base}/api/"),"credential":"admin"}));
    }
    for (id, expected) in [("admin", "abc123"), ("second", "Bearer abc456")] {
        let (parsed,wire) = site.exchange(site.args(id,json!({"headers":{"AUTHORIZATION":"wrong","Authorization":"also wrong","X-Page":"1"}})),Some(success()));
        assert!(wire.starts_with("GET /api/orders?q=1 HTTP/1.1\r\n"));
        assert_eq!(
            wire.lines()
                .filter_map(|s| s.strip_prefix("authorization: "))
                .collect::<Vec<_>>(),
            [expected]
        );
        assert!(!wire.contains("wrong") && !wire.contains("cookie:") && wire.contains("x-page: 1"));
        assert_eq!(parsed["body"], r#"{"orders":[1,2]}"#);
    }
    site.save(
        "cookie",
        "/api/",
        Some("Cookie"),
        "sid=local; flag=1",
        false,
    );
    let (_, wire) = site.exchange(site.args("cookie", json!({})), Some(success()));
    assert!(wire.contains("cookie: sid=local; flag=1\r\n"));
    site.refuse(site.args("admin", json!({"headers":{"Cookie":"sid=other"}})));
    assert_eq!(site.count, 3);
}

#[tokio::test]
async fn body_format_after_reopen_and_replacement() {
    let mut site = Site::new(true).await;
    for (id, object) in [("text", false), ("json", true)] {
        site.save(id, "/api/", None, r#"{"initial":true}"#, object);
    }
    let store = &site.scene.store;
    let project = site.scene.owner.project_id;
    let list = store.credential_list(project).unwrap();
    let rows = json!(list.rows);
    assert!(!rows.to_string().contains("initial"));
    assert!(rows[0].get("bodyFormat").is_none());
    assert_eq!(rows[1]["bodyFormat"], "text");
    assert_eq!(rows[2]["bodyFormat"], "json");
    let raw = " {\"changed\":true} \n";
    store
        .edit_credentials(project, list.revision, |book| {
            book.edit(
                list.revision,
                "text",
                list.rows[1].fields.clone(),
                Some(Input::Text(raw.to_owned().into())),
            )
        })
        .unwrap();
    let (_, wire) = site.exchange(site.args("text", json!({"method":"POST"})), Some(success()));
    assert_eq!(wire.split_once("\r\n\r\n").unwrap().1, raw);
    site.refuse(site.args("text", json!({"method":"POST","body":"{}"})));
}

#[tokio::test]
async fn p06_p17_body_merge_preserves_raw_leaves_and_never_infers_a_scheme() {
    let mut site = Site::new(true).await;
    let raw = " {\"json-looking\":true} \n";
    let object =
        r#"{"account":{"user":"Alice","pass":"abc@xyz"},"number":123456789012345678901234}"#;
    site.save("object", "/api/", None, object, true);
    site.save("text", "/api/", None, raw, false);
    let (result, wire) = site.exchange(
        site.args(
            "object",
            json!({"method":"post","body":r#"{"account":{"old":true},"page":3}"#}),
        ),
        Some(answer(
            200,
            "Content-Type: application/json\r\n",
            br#"{"data":["Alice","abc%40xyz","YWJjQHh5eg=="],"count":3}"#,
        )),
    );
    assert!(wire.contains("content-type: application/json\r\n"));
    assert_eq!(
        wire.split_once("\r\n\r\n").unwrap().1,
        r#"{"account":{"user":"Alice","pass":"abc@xyz"},"number":123456789012345678901234,"page":3}"#
    );
    let body: Value = serde_json::from_str(result["body"].as_str().unwrap()).unwrap();
    assert_eq!(
        body,
        json!({"data":["[redacted]","[redacted]","[redacted]"],"count":3})
    );
    for (id, expected) in [("text", raw), ("object", object)] {
        let (_, wire) = site.exchange(site.args(id, json!({"method":"PATCH"})), Some(success()));
        assert_eq!(wire.split_once("\r\n\r\n").unwrap().1, expected);
    }
    for body in [
        "[]",
        "null",
        "x",
        r#"{"a":1,"a":2}"#,
        r#"{"a":[{"k":1,"\u006b":2}]}"#,
    ] {
        site.refuse(site.args("object", json!({"method":"POST","body":body})));
    }
    for headers in [
        json!({"content-type":"text/plain"}),
        json!({"Content-Type":"application/json;charset=gbk"}),
        json!({"Content-Type":"application/json","CONTENT-TYPE":"text/html"}),
        json!({"Content-Encoding":"gzip"}),
        json!({"Host":"wrong"}),
        json!({"Proxy-Connection":"keep-alive"}),
    ] {
        site.refuse(site.args("object", json!({"method":"PUT","headers":headers})));
    }
    site.refuse(site.args("text", json!({"method":"POST","body":"{}"})));
    for field in [
        "authPrefix",
        "scheme",
        "prefix",
        "token_type",
        "authScheme",
        "value",
    ] {
        let mut args = site.args("object", json!({"method":"POST"}));
        args[field] = "Basic".into();
        site.refuse(args);
        site.refuse(site.args("object", json!({"method":"POST",field:"Basic"})));
    }
    assert_eq!(site.count, 3);
}

#[tokio::test]
async fn p20_after_injection_limits_are_byte_exact_and_no_get_or_head_body() {
    let mut site = Site::new(true).await;
    site.save("body", "/api/", None, r#"{"x":"密"}"#, true);
    site.save("header", "/api/", Some("X-Auth"), "bare-value", false);
    for method in ["GET", "HEAD", "CONNECT", "TRACE"] {
        site.refuse(site.args("body", json!({"method":method})));
    }
    let space = 32768 - "X-Auth".len() - "bare-value".len() - "X-Test".len();
    let headers = |len| json!({"headers":{"X-Test":"a".repeat(len)}});
    site.refuse(site.args("header", headers(space + 1)));
    let (_, wire) = site.exchange(site.args("header", headers(space)), Some(success()));
    assert!(wire.contains(&format!("x-test: {}\r\n", "a".repeat(space))));
    assert!(wire.contains("x-auth: bare-value\r\n"));
    let space = 1024 * 1024 - r#"{"p":"","x":"密"}"#.len();
    let body = |len| json!({"method":"POST","body":json!({"p":"a".repeat(len)}).to_string()});
    site.refuse(site.args("body", body(space + 1)));
    let (_, wire) = site.exchange(site.args("body", body(space)), Some(success()));
    let actual = wire.split_once("\r\n\r\n").unwrap().1;
    assert_eq!(actual.len(), 1024 * 1024);
    assert!(actual.ends_with(r#"","x":"密"}"#));
    assert_eq!(site.count, 2);
}

#[tokio::test]
async fn preference_cookie_keeps_orders_and_hides_cookie_echoes() {
    let mut site = Site::new(true).await;
    site.save("demo", "/api/", Some("Authorization"), "local-demo", false);
    let args = site.args("demo", json!({}));
    let (normal, _) = site.exchange(args.clone(), Some(success()));
    let headers = "Content-Type: application/json\r\nSet-Cookie: theme=dark; Path=/\r\n";
    let (with_cookie, _) = site.exchange(
        args.clone(),
        Some(answer(200, headers, br#"{"orders":[1,2]}"#)),
    );
    assert_eq!(normal["body"], with_cookie["body"]);
    assert!(
        with_cookie.get("responseWithheld").is_none() && !with_cookie.to_string().contains("dark")
    );
    let (echo, _) = site.exchange(
        args.clone(),
        Some(answer(
            200,
            headers,
            br#"{"orders":[1,2],"echo":"dark","copy":"ZGFyaw=="}"#,
        )),
    );
    assert!(echo["body"].as_str().unwrap().contains("[redacted]"));
    assert!(!echo.to_string().contains("dark") && !echo.to_string().contains("ZGFyaw"));
    let (login, _) = site.exchange(
        args,
        Some(answer(
            200,
            headers,
            br#"{"token":"issued","orders":[1,2]}"#,
        )),
    );
    assert!(login["responseWithheld"] == true && login.get("body").is_none());
}

#[tokio::test]
async fn p10_errors_chunks_binary_and_incomplete_responses_never_escape_raw() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let mut site = Site::new(true).await;
    let bare = "test-phrase/9+\"marker";
    let value = format!("Bearer {bare}");
    site.save("auth", "/api/", Some("Authorization"), &value, false);
    let args = site.args("auth", json!({}));
    let headers = "Content-Type: application/json; extra=private-marker\r\nX-ID: private-marker\r\nSet-Cookie: sid=private-marker\r\nWWW-Authenticate: private-marker\r\nRetry-After: 30\r\nDate: Sun, 06 Nov 1994 08:49:37 GMT\r\n";
    let fields = json!({"count":4,"data":[value,bare,format!("prefix-{}-end",STANDARD.encode(bare)),STANDARD.encode(&value),
        "test-phrase%2f9%2B%22marker", "Bearer+test-phrase%2F9%2B%22marker",serde_json::to_string(bare).unwrap(),
        "ghp_01234567891234567890"],"nested":{"password":"private-marker","session_id":"private-marker","X-Api-Key":["private-marker"]}});
    for status in [200, 401, 403, 500] {
        let mut chunked = format!(
            "HTTP/1.1 {status} private-marker\r\n{headers}Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        );
        for ch in fields.to_string().chars() {
            chunked.push_str(&format!("1\r\n{ch}\r\n"));
        }
        chunked.push_str("0\r\n\r\n");
        let (result, _) = site.exchange(args.clone(), Some(chunked.into_bytes()));
        assert_eq!(result["status"], status);
        assert!(!result.to_string().contains("marker"));
        assert_eq!(
            result["headers"],
            json!({"content-type":"application/json","retry-after":"30","date":"Sun, 06 Nov 1994 08:49:37 GMT"})
        );
        let body: Value = serde_json::from_str(result["body"].as_str().unwrap()).unwrap();
        assert_eq!(body["count"], 4);
        assert_eq!(body["data"], json!(vec!["[redacted]"; 8]));
        assert!(
            body["nested"]
                .as_object()
                .unwrap()
                .values()
                .all(|v| v == "[redacted]")
        );
    }
    for (kind,raw) in [("application/json",b"{\"data\":\"marker".to_vec()),("application/json",br#"{"data":1,"data":"marker"}"#.to_vec()),
        ("application/json",br#"{"ok":true,"data":{"access_token":"marker","refreshToken":"marker","other":"marker"}}"#.to_vec()),
        ("application/json",br#"{"unfamiliar":"marker"}"#.to_vec()),("text/html",b"<html>marker</html>".to_vec()),
        ("text/plain",b"marker".to_vec()),("application/pdf",b"%PDF-marker".to_vec()),("application/json",vec![b'x';2*1024*1024+1])] {
        let (result,_) = site.exchange(args.clone(),Some(answer(200,&format!("Content-Type: {kind}\r\n"),&raw)));
        assert_eq!(result["responseWithheld"],true);
        assert!(result.get("body").is_none() && result.get("encoding").is_none());
        if kind == "application/pdf" { assert_eq!(result["bytes"],raw.len()); }
    }
    let truncated = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{\"data\":1}";
    let (result, _) = site.exchange(args.clone(), Some(truncated.to_vec()));
    assert_eq!(result["responseWithheld"], true);
    let (result, _) = site.exchange(args, Some(Vec::new()));
    assert_eq!(result["stage"], "unknown");
    assert_eq!(site.evidence()[0]["stage"], "unknown");
    assert!(
        locked(&site.scene.slot)
            .stream
            .as_ref()
            .unwrap()
            .flow_review
    );
    assert_eq!(site.count, 14);
}

#[tokio::test]
async fn p05_p21_all_redirects_stop_after_one_request_even_on_same_origin() {
    let mut site = Site::new(true).await;
    site.save("auth", "/api/", Some("X-Id"), "synthetic-only", false);
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    other.set_nonblocking(true).unwrap();
    for status in [301, 302, 303, 307, 308] {
        for base in [
            site.base.clone(),
            format!("http://{}", other.local_addr().unwrap()),
        ] {
            let before = site.count;
            let headers =
                format!("Location: {base}/api/hidden-marker\r\nSet-Cookie: k=hidden-marker\r\n");
            let (result, _) = site.exchange(
                site.args("auth", json!({})),
                Some(answer(status, &headers, b"hidden-marker")),
            );
            assert_eq!(result["redirectStopped"], "credential");
            assert!(!result.to_string().contains("marker"));
            assert_eq!(site.count, before + 1);
            assert!(other.accept().is_err());
        }
    }
}

#[tokio::test]
async fn p14_p17_no_grant_no_confirmation_or_no_receipt_means_no_connection() {
    let mut site = Site::new(false).await;
    site.save("read", "/api/", Some("X-Secret"), "fixture-only", false);
    let input = site.args("read", json!({"method":"POST","body":"business-data"}));
    site.refuse(input.clone());
    for op in ["reject", "accept", "changed", "write-error"] {
        let (id, event) = site.bind(&input);
        let mut prompt = control(op);
        prompt["request"]["tool_use_id"] = id.clone().into();
        prompt["request"]["tool_name"] = NAME.into();
        prompt["request"]["input"] = input.clone();
        let scene = &site.scene;
        {
            let mut area = locked(&scene.slot);
            area.apply(&prompt).unwrap();
            let stream = area.stream.as_ref().unwrap();
            assert!(stream.events.iter().any(|p| matches!(&p.event,
                Output::Permission {request_id,name,input} if request_id==op && name==NAME && input == &json!({"credentialName":"local read","method":"POST","target":format!("{}/api/orders?q=1",site.base)}))));
            let mut changed = event.clone();
            changed["request"]["message"]["params"]["arguments"]["options"]["body"] =
                "changed".into();
            denied(&mut area, &changed);
        }
        let decision = if op == "reject" {
            ControlDecision::Deny
        } else {
            ControlDecision::Allow
        };
        assert!(
            scene
                .r
                .answer_confirmed(scene.owner, op, decision)
                .await
                .is_some()
        );
        if op == "accept" {
            // A change to a different credential does not change this identity or permission.
            seed(&scene.store, scene.owner.project_id, "unrelated", "other");
        }
        if op == "changed" {
            let rev = site.revision();
            scene
                .store
                .edit_credentials(scene.owner.project_id, rev, |rows| {
                    rows.set_enabled(rev, "read", false)
                })
                .unwrap();
            let rev = site.revision();
            scene
                .store
                .edit_credentials(scene.owner.project_id, rev, |rows| {
                    rows.set_enabled(rev, "read", true)
                })
                .unwrap();
        }
        if op == "write-error" {
            assert_eq!(site.evidence(), json!([]));
            fs::write(site.file(), b"corrupt fixture").unwrap();
        }
        let (result, _) = site.invoke(&id, &event, (op == "accept").then(success));
        if op == "accept" {
            assert_eq!(result["status"], 200);
        } else {
            assert!(result["error"].is_string());
        }
    }
    assert_eq!(site.count, 1);
    assert_eq!(fs::read(site.file()).unwrap(), b"corrupt fixture");
}

#[tokio::test]
async fn p04_p21_plain_offer_and_permission_downgrade_never_authorize_project_http() {
    let mut tools =
        vec![json!({"name":NAME,"input_schema":http_tool::definitions()[0]["inputSchema"]})];
    assert!(credentials::filter(&mut tools, None).is_none());
    assert!(
        tools[0]["input_schema"]["properties"]
            .get("credential")
            .is_none()
    );
    let mut site = Site::new(true).await;
    site.save("only", "/api/", Some("X-Key"), "fixture", false);
    let input = site.args("only", json!({}));
    let (id, event) = site.bind(&input);
    let mut child = event.clone();
    child["parent_tool_use_id"] = "child".into();
    assert!(
        locked(&site.scene.slot)
            .invoke_http(&child)
            .unwrap()
            .to_string()
            .contains(credentials::DENIED)
    );
    site.scene
        .store
        .change_policy(
            site.scene.owner.project_id,
            Area::Main,
            PolicyChange::PermissionMode(Permission::AcceptEdits),
        )
        .unwrap();
    let (result, _) = site.invoke(&id, &event, None);
    assert_eq!(result["stage"], "notSent");
    assert!(!site.file().exists());
    assert_eq!(site.count, 0);
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET with private CLI and node copies; synthetic loopback servers only"]
async fn installed_project_credential_fetch() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    assert_eq!(store.unlock_vault(false), "ready");
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let pages = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!(
        "http://localhost:{}/api/",
        pages.local_addr().unwrap().port()
    );
    let marker = Uuid::new_v4().to_string();
    let fields = Fields {
        id: "local".into(),
        name: "Local orders".into(),
        description: String::new(),
        url_prefix: base.clone(),
        inject: Inject::Header,
        key: Some("Authorization".into()),
    };
    store
        .edit_credentials(key.0, Uuid::nil(), |rows| {
            rows.create(Uuid::nil(), fields, Input::Text(marker.clone().into()))
        })
        .unwrap();
    let expected = marker.clone();
    let reader = thread::spawn(move || {
        for _ in 0..2 {
            let (mut socket, _) = pages.accept().unwrap();
            let wire = read_wire(&socket);
            assert!(wire.contains(&format!("authorization: {expected}\r\n")));
            let content = json!({"count":42,"echo":expected,"password":"hidden-raw-response"});
            socket
                .write_all(&answer(
                    200,
                    "Content-Type: application/json\r\n",
                    content.to_string().as_bytes(),
                ))
                .unwrap();
        }
        pages.set_nonblocking(true).unwrap();
        pages
    });
    let listener = toolbar::local(&store);
    let target_url = format!("{base}orders");
    let url = target_url.clone();
    let model = thread::spawn(move || {
        for n in [0, 2] {
            let (socket, body) = read_request(&listener);
            let offered = body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == NAME)
                .unwrap();
            assert!(offered["input_schema"]["properties"]["credential"].is_object());
            upstream(
                socket,
                n,
                Some((NAME, json!({"url":url,"credential":"local"}))),
                "",
            );
            let (socket, body) = read_request(&listener);
            let sent = body.to_string();
            assert!(!sent.contains(&marker) && !sent.contains("hidden-raw-response"));
            let last = body["messages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .to_string();
            assert!(
                last.contains("42") && last.contains("[redacted]"),
                "missing cleaned business data"
            );
            upstream(socket, n + 1, None, "done");
        }
    });
    let r = Runtimes::default();
    r.configure(Some(environment::Program::fixture(&tools)));
    r.open(&store, &store.recover_open().unwrap(), key.0);
    for full in [false, true] {
        let mode = if full {
            Permission::BypassPermissions
        } else {
            Permission::AcceptEdits
        };
        store
            .change_policy(key.0, key.1, PolicyChange::PermissionMode(mode))
            .unwrap();
        let target = fifo::target(&r, &store, key);
        let owner = r
            .submit_text(&store, fifo::input(&store, target, "check local orders"))
            .unwrap()
            .execution
            .unwrap();
        let first = streaming::until(&r, owner, |e| {
            matches!(e, Output::Permission { .. } | Output::Terminal { .. })
        })
        .await;
        if let Output::Permission {
            request_id,
            name,
            input,
        } = &first.last().unwrap().event
        {
            assert!(!full);
            assert_eq!(name, NAME);
            assert_eq!(
                input,
                &json!({"credentialName":"Local orders","method":"GET","target":target_url})
            );
            r.answer_confirmed(owner, request_id, ControlDecision::Allow)
                .await
                .unwrap();
        } else {
            assert!(full);
        }
        let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(
            packets.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
        wait(&r, key, Status::Idle);
        let bytes = fs::read(
            tmp.path()
                .join(format!("data/credential-receipts/{}.json", key.0)),
        )
        .unwrap();
        assert_eq!(bytes, b"[]");
    }
    model.join().unwrap();
    assert!(reader.join().unwrap().accept().is_err());
    r.shutdown();
}

#[test]
fn p14_archives_remove_only_the_private_http_pair() {
    let private = json!({"url":"https://example.invalid/private-marker","credential":"entry"});
    let plain = json!({"url":"https://example.invalid/plain"});
    for mut body in [
        json!({"messages":[{"content":[{"type":"tool_use","id":"a","name":NAME,"input":private},{"type":"tool_use","id":"b","name":NAME,"input":plain}]},
            {"content":[{"type":"tool_result","tool_use_id":"a","content":"private-answer"},{"type":"tool_result","tool_use_id":"b","content":"keep"}]}]}),
        json!({"messages":[{"tool_calls":[{"id":"a","function":{"name":NAME,"arguments":private.to_string()}},{"id":"b","function":{"name":NAME,"arguments":plain.to_string()}}]},
            {"role":"tool","tool_call_id":"a","content":"private-answer"},{"role":"tool","tool_call_id":"b","content":"keep"}]}),
        json!({"input":[{"type":"function_call","call_id":"a","name":NAME,"arguments":private.to_string()},
            {"type":"function_call","call_id":"b","name":NAME,"arguments":plain.to_string()},
            {"type":"function_call_output","call_id":"a","output":"private-answer"},{"type":"function_call_output","call_id":"b","output":"keep"}]}),
    ] {
        credentials::omit_from_copy(&mut body);
        let text = body.to_string();
        assert!(!text.contains("private-") && text.contains("plain") && text.contains("keep"));
    }
}
