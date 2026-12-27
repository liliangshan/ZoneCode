use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// Answer one connection per entry and return the requests as they were sent.
async fn serve(listener: TcpListener, answers: Vec<Vec<u8>>) -> Vec<String> {
    let mut seen = Vec::new();
    for answer in answers {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut data = Vec::new();
        loop {
            let mut part = [0; 4096];
            let n = socket.read(&mut part).await.unwrap();
            data.extend_from_slice(&part[..n]);
            let text = String::from_utf8_lossy(&data).to_ascii_lowercase();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length: "));
                if body.len() >= length.map_or(0, |n| n.parse().unwrap()) {
                    break;
                }
            }
            assert!(n > 0);
        }
        // The reader may stop at its limit.
        let _ = socket.write_all(&answer).await;
        seen.push(String::from_utf8(data).unwrap());
    }
    seen
}

fn answer(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

async fn local() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    (listener, base)
}

fn parsed(result: &Value) -> Value {
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

async fn code(args: Value) -> String {
    let result = run(&args).await;
    assert_eq!(result["isError"], true);
    parsed(&result)["error"].as_str().unwrap().to_owned()
}

#[test]
fn pages_become_readable_text() {
    let page = html::text(
        "<!doctype html><html><head><title> One &amp;\n two </title><style>p{color:red}</style></head>\
         <body><script>if (a < b) document.write('<p>no</p>')</script><!-- no --><h1>Head</h1>\
         <p>First <b>bold</b>, a&amp;b<p hidden>secret<p>Second<br>line\
         <ul><li>x<li>y</ul><div style='color:red; display : none !important'>no<div>no</div></div>\
         <table><tr><td>1<td>2<tr><td>3</table><pre>  keep\n   this</pre><img alt='A cat'></span>\
         <svg/><textarea><b>raw</b></textarea></body></html>",
    );
    assert_eq!(page.title, "One & two");
    assert_eq!(
        page.text,
        "Head\nFirst bold, a&b\nSecond\nline\n- x\n- y\n1 2\n3\n  keep\n   this\nA cat<b>raw</b>"
    );
    // Deep nesting with stray end tags stays linear.
    let deep = "<div></b>".repeat(200_000);
    assert_eq!(html::text(&deep).text, "");
}

#[tokio::test]
async fn a_page_json_binary_and_an_error_status() {
    let (listener, base) = local().await;
    let gbk = encoding_rs::GBK
        .encode("<meta charset=gbk><p>中文页面</p>")
        .0;
    let answers = vec![
        answer("200 OK", "Content-Type: text/html\r\n", &gbk),
        answer(
            "404 Not Found",
            "Content-Type: application/json\r\nX-A: 1\r\nX-A: 2\r\n",
            b"{\"a\":1}",
        ),
        answer("200 OK", "Content-Type: image/png\r\n", &[0, 255]),
        answer(
            "200 OK",
            "Content-Type: text/plain\r\n",
            &vec![b'x'; RESPONSE_LIMIT + 1],
        ),
    ];
    let served = tokio::spawn(serve(listener, answers));
    let page = parsed(&run(&json!({"url":format!("{base}/a?b=1")})).await);
    assert_eq!(
        (&page["body"], &page["bodyFormat"]),
        (&json!("中文页面"), &json!("html-text"))
    );
    let post =
        json!({"url":base,"options":{"method":"post","headers":{"X-Test":"yes"},"body":"{}"}});
    let result = run(&post).await;
    assert_eq!(result["isError"], false);
    let row = parsed(&result);
    assert_eq!((&row["status"], &row["ok"]), (&json!(404), &json!(false)));
    assert_eq!(
        (&row["body"], &row["headers"]["x-a"]),
        (&json!("{\"a\":1}"), &json!("1, 2"))
    );
    let binary = parsed(&run(&json!({"url":base})).await);
    assert_eq!(
        (&binary["body"], &binary["encoding"]),
        (&json!("AP8="), &json!("base64"))
    );
    let long = parsed(&run(&json!({"url":base})).await);
    assert_eq!(
        (&long["bytes"], &long["truncated"]),
        (&json!(RESPONSE_LIMIT), &json!(true))
    );
    let seen = served.await.unwrap();
    assert!(seen[0].starts_with("GET /a?b=1 HTTP/1.1\r\n") && !seen[0].contains("cookie"));
    assert!(
        seen[1].starts_with("POST / ")
            && seen[1].contains("x-test: yes")
            && seen[1].ends_with("{}")
    );
}

#[tokio::test]
async fn redirects_drop_secrets_and_stop_where_they_must() {
    let moved = |to: &str| answer("302 Found", &format!("Location: {to}\r\n"), b"");
    let secret = json!({"Authorization":"Bearer secret","X-Own":"secret"});
    // Same origin keeps the headers and turns POST into GET. Another origin gets neither.
    let ((a, first), (b, second)) = (local().await, local().await);
    let one = tokio::spawn(serve(a, vec![moved("/next"), moved(&second)]));
    let two = tokio::spawn(serve(b, vec![answer("200 OK", "", b"end")]));
    let args = json!({"url":first,"options":{"method":"POST","headers":secret,"body":"private"}});
    let row = parsed(&run(&args).await);
    assert_eq!(
        (&row["body"], &row["redirectCount"]),
        (&json!("end"), &json!(2))
    );
    assert_eq!(row["url"], format!("{second}/"));
    let (one, two) = (one.await.unwrap(), two.await.unwrap());
    assert!(
        one[1].starts_with("GET /next") && one[1].contains("X-Own") || one[1].contains("x-own")
    );
    assert!(!one[1].contains("private"));
    assert!(!two[0].contains("secret") && !two[0].contains("private"));

    for (method, status, to, stopped, count) in [
        (
            "DELETE",
            "302 Found",
            second.as_str(),
            "cross_origin_method",
            0,
        ),
        (
            "GET",
            "307 Temporary Redirect",
            "/next",
            "unsupported_status",
            0,
        ),
        (
            "GET",
            "302 Found",
            "http://169.254.169.254/latest",
            "unsafe_target",
            0,
        ),
        ("GET", "302 Found", "file:///etc/passwd", "unsafe_target", 0),
        ("GET", "302 Found", "/loop", "limit", 5),
    ] {
        let (listener, base) = local().await;
        let step = answer(status, &format!("Location: {to}\r\n"), b"");
        let served = tokio::spawn(serve(listener, vec![step; count + 1]));
        let args = json!({"url":base,"options":{"method":method}});
        let row = parsed(&run(&args).await);
        assert_eq!(row["redirectStopped"], stopped);
        assert_eq!(row["redirectCount"], count);
        served.await.unwrap();
    }
}

#[test]
fn p17_authentication_prefix_options_are_not_request_fields() {
    let url = "https://example.com/admin/";
    for key in ["prefix", "scheme", "authPrefix", "authScheme", "token_type"] {
        for mut args in [json!({"url":url}), json!({"url":url,"credential":"admin"})] {
            args[key] = json!("unexpected");
            assert!(parse(&args).is_err());
        }
        let mut args = json!({"url":url,"options":{}});
        args["options"][key] = json!("unexpected");
        assert!(parse(&args).is_err());
    }
}

#[tokio::test]
async fn invalid_requests_are_refused_without_repeating_them() {
    let url = "http://127.0.0.1:9";
    for (args, expected) in [
        (json!({}), "HTTP_INVALID_ARGUMENTS"),
        (json!({"url":url,"extra":1}), "HTTP_INVALID_ARGUMENTS"),
        (json!({"url":"file:///etc/passwd"}), "HTTP_INVALID_URL"),
        (
            json!({"url":"http://user:pass@example.com"}),
            "HTTP_INVALID_URL",
        ),
        (
            json!({"url":"http://169.254.169.254"}),
            "HTTP_METADATA_ADDRESS_BLOCKED",
        ),
        (
            json!({"url":"http://[::ffff:169.254.169.254]"}),
            "HTTP_METADATA_ADDRESS_BLOCKED",
        ),
        (
            json!({"url":"http://metadata.google.internal."}),
            "HTTP_METADATA_ADDRESS_BLOCKED",
        ),
        (
            json!({"url":url,"options":{"method":"TRACE"}}),
            "HTTP_INVALID_METHOD",
        ),
        (
            json!({"url":url,"options":{"body":"x"}}),
            "HTTP_BODY_NOT_ALLOWED",
        ),
        (
            json!({"url":url,"options":{"method":"POST","body":{}}}),
            "HTTP_BODY_MUST_BE_STRING",
        ),
        (
            json!({"url":url,"options":{"headers":{"Host":"x"}}}),
            "HTTP_TRANSPORT_HEADER_NOT_ALLOWED",
        ),
        (
            json!({"url":url,"options":{"headers":{"X":"a\nb"}}}),
            "HTTP_INVALID_HEADERS",
        ),
        (json!({"url":url}), "HTTP_NETWORK_ERROR"),
    ] {
        assert_eq!(code(args.clone()).await, expected, "{args}");
    }
    assert!(!changes(&json!({"url":url})));
    assert!(changes(&json!({"url":url,"options":{"method":"delete"}})));
}
