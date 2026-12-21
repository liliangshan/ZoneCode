//! Real loopback POST and GET sockets, no external provider, DNS or credential lookup.
use super::*;
use crate::{public_https, storage::Protocol};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};
use url::Url;
use zeroize::Zeroizing;

const CDN: &str = "https://cdn.example.invalid/result.png?sig=one%2Btwo%2Fthree&expires=123";

#[test]
fn public_result_urls_are_narrow_and_dns_is_pinned() {
    let base = Url::parse("https://gateway.example.invalid/v1/images/generations").unwrap();
    let selected = media::destination(CDN, &base, None).unwrap();
    assert_ne!(base.origin(), selected.origin());
    assert_eq!(selected.as_str(), CDN);
    for bad in [
        "http://cdn.example.invalid/1.png",
        "https://127.0.0.1/a",
        "https://[::1]/b",
        "https://user:password@cdn.example.invalid/1",
        "https://cdn.example.invalid:8081/a",
        "https://cdn.example.invalid/a#ref",
        "https://images.local/a",
        "https://metadata.internal/a",
        "file:///tmp/1.png",
        "https://cdn.example.invalid/a?echo=fixture%2Dvalue",
    ] {
        assert_eq!(
            media::destination(bad, &base, Some(b"fixture-value")).unwrap_err(),
            "IMAGE_DOWNLOAD_BLOCKED"
        );
    }
    let builder = reqwest::Client::builder;
    let host = selected.domain().unwrap();
    let safe = "1.1.1.1:443".parse().unwrap();
    assert!(public_https::pin(builder(), host, &[safe]).is_ok());
    assert!(public_https::pin(builder(), host, &[]).is_err());
    for ip in [
        "127.0.0.1:443",
        "169.254.169.254:443",
        "10.1.2.3:443",
        "[::ffff:127.0.0.1]:443",
        "[fd00::2]:443",
    ] {
        assert!(matches!(
            public_https::pin(builder(), host, &[safe, ip.parse().unwrap()]),
            Err(public_https::Issue::Blocked)
        ));
    }
}

fn png() -> Vec<u8> {
    let mut raw = Vec::new();
    let mut encoder = png::Encoder::new(&mut raw, 1024, 1536);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&vec![32; 1024 * 1536]).unwrap();
    writer.finish().unwrap();
    raw
}

/// One connection per server. Any replay would be queued and is rejected below.
fn reply(
    listener: TcpListener,
    post: bool,
    status: u16,
    data: Vec<u8>,
    format: Option<&'static str>,
) -> thread::JoinHandle<TcpListener> {
    thread::spawn(move || {
        let (mut socket, peer) = listener.accept().unwrap();
        assert!(peer.ip().is_loopback());
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert!(reader.read_line(&mut headers).unwrap() > 0 && headers.len() < 16384);
        }
        let lower = headers.to_ascii_lowercase();
        if post {
            assert!(headers.starts_with("POST /v1/images/generations HTTP/1.1\r\n"));
            assert!(lower.contains("authorization: bearer fixture-value"));
            let len = lower
                .lines()
                .find_map(|h| h.strip_prefix("content-length: "))
                .unwrap()
                .parse::<usize>()
                .unwrap();
            assert!(len < 4096);
            let mut buf = vec![0; len];
            reader.read_exact(&mut buf).unwrap();
            let body: Value = serde_json::from_slice(&buf).unwrap();
            assert_eq!(body["size"], "1024x1536");
            assert_eq!(body.get("output_format").and_then(Value::as_str), format);
        } else {
            assert!(
                headers
                    .starts_with("GET /result.png?sig=one%2Btwo%2Fthree&expires=123 HTTP/1.1\r\n")
            );
            for field in [
                "authorization:",
                "cookie:",
                "x-api-key:",
                "referer:",
                "fixture-value",
            ] {
                assert!(!lower.contains(field));
            }
        }
        let redirect = if status == 302 {
            "Location: http://127.0.0.1/blocked\r\n"
        } else {
            ""
        };
        let mime = if post {
            "application/json"
        } else {
            "image/png"
        };
        write!(socket,"HTTP/1.1 {status} Test\r\nContent-Type: {mime}\r\nConnection: close\r\n{redirect}Content-Length: {}\r\n\r\n",data.len()).unwrap();
        socket.write_all(&data).unwrap();
        listener
    })
}

#[tokio::test]
async fn successful_posts_retrieve_external_signed_png_with_and_without_format() {
    for format in [Some("png"), None] {
        let (_tmp, store, scope) = setup();
        let png = png();
        let api = TcpListener::bind("127.0.0.1:0").unwrap();
        let cdn = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", api.local_addr().unwrap());
        let destination = cdn.local_addr().unwrap();
        let item = if format.is_some() {
            json!({"url":CDN})
        } else {
            json!({"b64_json":"", "url":CDN})
        };
        let upstream = reply(
            api,
            true,
            200,
            json!({"data":[item]}).to_string().into_bytes(),
            format,
        );
        let file = reply(cdn, false, 200, png.clone(), format);
        let mut task = task(scope, format);
        let out = scope.output(&store, true).unwrap().unwrap();
        let mut input: Input = serde_json::from_value(
            json!({"prompt":"fixture","size":"1024x1536","output_format":format}),
        )
        .unwrap();
        let connection = connection(endpoint);
        let body = payload(&store, scope, &connection.config, &mut input).unwrap();
        media::TEST_CDN
            .scope(
                destination,
                media::request(connection, body, &out, &mut task),
            )
            .await
            .unwrap();
        assert_eq!(task.images.len(), 1);
        assert_eq!(task.images[0].format, "png");
        task.status = "succeeded".into();
        task.save(&out, true).unwrap();
        let stored = list(&store, scope).unwrap().pop().unwrap();
        assert_eq!(
            original(&store, scope, stored.task_id, stored.images[0].id)
                .unwrap()
                .1,
            png
        );
        let record = serde_json::to_string(&stored).unwrap();
        for marker in ["cdn.example.invalid", "sig=", "fixture-value", "b64_json"] {
            assert!(!record.contains(marker));
        }
        for socket in [upstream.join().unwrap(), file.join().unwrap()] {
            socket.set_nonblocking(true).unwrap();
            assert_eq!(
                socket.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
}

fn task(scope: Scope, format: Option<&str>) -> Task {
    Task {
        task_id: Uuid::new_v4(),
        scope,
        created_at: 1,
        operation: "generate".into(),
        model: "fixture".into(),
        prompt: "fixture".into(),
        size: "1024x1536".into(),
        output_format: format.map(str::to_owned),
        frame_count: None,
        frame_duration_ms: None,
        status: "running".into(),
        error: None,
        images: vec![],
    }
}
fn connection(base: String) -> Connection {
    Connection {
        config: custom(),
        base,
        key: Some(Zeroizing::new(b"fixture-value".to_vec())),
        protocol: Protocol::V1Response,
    }
}

#[tokio::test]
async fn failures_are_classified_without_post_replay_or_url_disclosure() {
    let (_tmp, store, scope) = setup();
    let out = scope.output(&store, true).unwrap().unwrap();
    for (item, get_status, expected) in [
        (json!({}), None, "IMAGE_RESPONSE_INVALID"),
        (
            json!({"b64_json":"not base64"}),
            None,
            "IMAGE_BASE64_INVALID",
        ),
        (
            json!({"url":"http://cdn.example.invalid/image"}),
            None,
            "IMAGE_DOWNLOAD_BLOCKED",
        ),
        (json!({"url":CDN}), Some(302), "IMAGE_DOWNLOAD_BLOCKED"),
        (json!({"url":CDN}), Some(403), "IMAGE_DOWNLOAD_FAILED"),
        (json!({"url":CDN}), Some(200), "IMAGE_RESULT_INVALID"),
        (
            json!({"b64_json":STANDARD.encode(b"<svg/>")}),
            None,
            "IMAGE_FORMAT_MISMATCH",
        ),
    ] {
        let api = TcpListener::bind("127.0.0.1:0").unwrap();
        let cdn = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", api.local_addr().unwrap());
        let destination = cdn.local_addr().unwrap();
        let upstream = reply(
            api,
            true,
            200,
            json!({"data":[item]}).to_string().into_bytes(),
            Some("png"),
        );
        let file = get_status.map(|code| {
            reply(
                cdn,
                false,
                code,
                b"<html>not an image</html>".to_vec(),
                None,
            )
        });
        let mut task = task(scope, Some("png"));
        let body = json!({"size":"1024x1536","output_format":"png"});
        let result = media::TEST_CDN
            .scope(
                destination,
                media::request(connection(endpoint), body, &out, &mut task),
            )
            .await;
        assert_eq!(result.unwrap_err(), expected);
        assert!(task.images.is_empty());
        let socket = upstream.join().unwrap();
        socket.set_nonblocking(true).unwrap();
        assert_eq!(
            socket.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        if let Some(file) = file {
            file.join().unwrap();
        }
    }
}
