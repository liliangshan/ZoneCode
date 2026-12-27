//! Real sockets of this computer only. The encrypted cases need certificates and run with the controller in
//! `tests/remote-owner`.
use super::*;
use crate::remote::{
    Route,
    protocol::FrameBudgetSnapshot,
    scheduler::{Ask, Scheduler, Times},
};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::Instant,
};
use tokio_tungstenite::accept_async;
use uuid::Uuid;

mod scale;

type Peer = WebSocketStream<TcpStream>;
const LIMIT: Duration = Duration::from_secs(5);

const fn quick() -> Limits {
    Limits {
        address: Duration::from_millis(500),
        tls: Duration::from_millis(500),
        answer: Duration::from_millis(400),
        greeting: Duration::from_millis(400),
        silence: Duration::from_secs(10),
        write: Duration::from_millis(300),
    }
}

async fn door() -> (TcpListener, Endpoint) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let endpoint = Endpoint::new(&format!("http://{address}/workspace/api/v1"));
    (listener, endpoint.unwrap())
}

async fn open(limits: Limits) -> (Socket, Peer) {
    let (listener, endpoint) = door().await;
    let mut headers = HeaderMap::new();
    headers.insert("x-host-id", "host-a".parse().unwrap());
    let (socket, peer) = tokio::join!(connect_once(&endpoint, headers, limits), async {
        let stream = listener.accept().await.unwrap().0;
        accept_async(stream).await.unwrap()
    });
    let Ok(socket) = socket else {
        panic!("expected a connection");
    };
    (socket, peer)
}

/// Answer one attempt with exactly these bytes and return the request. The connection stays open as long as its stream.
async fn answered(listener: &TcpListener, answer: &[&str]) -> (String, TcpStream) {
    let mut stream = listener.accept().await.unwrap().0;
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(stream.read_u8().await.unwrap());
    }
    for part in answer {
        stream.write_all(part.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    (String::from_utf8(request).unwrap(), stream)
}

async fn next(socket: &mut Socket) -> Incoming {
    timeout(LIMIT, socket.next()).await.unwrap()
}

async fn lost(socket: &mut Socket) -> Loss {
    loop {
        if let Incoming::Lost(loss) = next(socket).await {
            return loss;
        }
    }
}

/// The address of the connection comes from the same fixed prefix as every request, and always with encryption.
#[test]
fn addresses_come_from_the_fixed_services() {
    for (base, url) in [
        (Route::Cn.base(), Some("wss://work.hlwidc.com/workspace/ws")),
        (
            Route::Global.base(),
            Some("wss://www.zhineng.dev/workspace/ws"),
        ),
        (
            "http://127.0.0.1:1/workspace/api/v1",
            Some("ws://127.0.0.1:1/workspace/ws"),
        ),
        ("http://work.hlwidc.com/workspace/api/v1", None),
        ("https://work.hlwidc.com/workspace", None),
        ("file:///workspace/api/v1", None),
        ("workspace/api/v1", None),
    ] {
        let endpoint = Endpoint::new(base);
        assert_eq!(endpoint.as_ref().map(|e| e.url.as_str()), url, "{base}");
    }
}

/// A refusal before the connection opens keeps its status and, if it came along, its code. The identity goes to nobody
/// else: a redirect is only another refusal.
#[tokio::test]
async fn refused_attempts_keep_their_reason() {
    let (elsewhere, other) = door().await;
    let moved = format!("302 Found\r\nLocation: {}", other.url);
    let json = r#"{"code":"INSTANCE_IN_USE","message":"-"}"#;
    let sized = format!("Content-Length: {}\r\n\r\n", json.len());
    let chunked = format!(
        "Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{json}\r\n0\r\n\r\n",
        json.len()
    );
    for (head, rest, status, code) in [
        (
            "409 Conflict",
            vec![format!("{sized}{json}")],
            409,
            "INSTANCE_IN_USE",
        ),
        ("409 Conflict", vec![chunked], 409, "INSTANCE_IN_USE"),
        ("403 Forbidden", vec![sized, json.into()], 403, ""),
        (
            "503 Unavailable",
            vec!["Content-Length: 6\r\n\r\n<html>".into()],
            503,
            "",
        ),
        (&moved, vec!["Content-Length: 0\r\n\r\n".into()], 302, ""),
    ] {
        let (listener, endpoint) = door().await;
        let first = format!("HTTP/1.1 {head}\r\n{}", rest[0]);
        let parts: Vec<_> = std::iter::once(first.as_str())
            .chain(rest[1..].iter().map(String::as_str))
            .collect();
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer fixture".parse().unwrap());
        let (got, (request, _)) = tokio::join!(
            connect_once(&endpoint, headers, quick()),
            answered(&listener, &parts)
        );
        let code = code.to_owned();
        assert_eq!(got.err(), Some(Loss::Refused { status, code }), "{head}");
        let request = request.to_ascii_lowercase();
        assert!(request.starts_with("get /workspace/ws http/1.1\r\n"));
        for name in ["authorization: bearer fixture", "upgrade: websocket"] {
            assert!(request.contains(&format!("{name}\r\n")), "{name}");
        }
        assert!(!request.contains("origin:"));
    }
    let visit = timeout(Duration::from_millis(100), elsewhere.accept()).await;
    assert!(visit.is_err());
}

/// Whatever is not a WebSocket of the service counts as no connection, and each step has its own end.
#[tokio::test]
async fn unusable_answers_are_given_up_in_time() {
    let wrong = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: AAAAAAAAAAAAAAAAAAAAAAAAAAA=\r\n\r\n";
    // The last one takes the request, keeps the connection open and says nothing.
    for answer in [&[wrong][..], &["not http at all\r\n\r\n"], &[]] {
        let (listener, endpoint) = door().await;
        let begun = Instant::now();
        let (got, _open) = tokio::join!(
            connect_once(&endpoint, HeaderMap::new(), quick()),
            answered(&listener, answer)
        );
        assert_eq!(got.err(), Some(Loss::Unreachable), "{answer:?}");
        assert!(begun.elapsed() < LIMIT);
    }
    let (listener, endpoint) = door().await;
    drop(listener);
    let got = connect_once(&endpoint, HeaderMap::new(), quick()).await;
    assert_eq!(got.err(), Some(Loss::Unreachable));
}

/// Messages keep their order, a Ping is answered without anybody asking for it, and only a numbered answer counts.
#[tokio::test]
async fn messages_and_answers_arrive_in_order() {
    let (mut socket, mut peer) = open(quick()).await;
    for message in [
        Message::Ping(b"30 seconds".to_vec().into()),
        Message::text("one"),
        Message::Pong(b"stray".to_vec().into()),
        Message::text("two"),
    ] {
        peer.send(message).await.unwrap();
    }
    for expected in ["one", "two"] {
        let Incoming::Frame(text) = next(&mut socket).await else {
            panic!("expected {expected}");
        };
        assert_eq!(text.as_str(), expected);
    }
    let answer = timeout(LIMIT, peer.next()).await.unwrap();
    assert_eq!(
        answer.unwrap().unwrap(),
        Message::Pong(b"30 seconds".to_vec().into())
    );
    socket.ask(0x0102_0304);
    let question = timeout(LIMIT, peer.next()).await.unwrap();
    assert_eq!(
        question.unwrap().unwrap(),
        Message::Ping(vec![1, 2, 3, 4].into())
    );
    peer.flush().await.unwrap();
    let Incoming::Answer(number) = next(&mut socket).await else {
        panic!("expected the answer");
    };
    assert_eq!(number, 0x0102_0304);
    // The end arrives after everything that was sent before it, and nothing follows it.
    peer.send(Message::text("last")).await.unwrap();
    peer.close(None).await.unwrap();
    assert!(matches!(next(&mut socket).await, Incoming::Frame(text) if text.as_str() == "last"));
    for _ in 0..2 {
        assert_eq!(lost(&mut socket).await, Loss::Closed);
    }
}

/// On a slow network many frames wait for the writer. It takes the most important one first, however long the others have
/// been waiting. Frames of one kind keep their order.
#[tokio::test]
async fn the_most_important_frame_goes_first() {
    let plan = Arc::new(Scheduler::default());
    let count = json!({"windowMs":60000,"limit":240,"remaining":240,"nextAvailableInMs":0,"fullyReleasedInMs":0});
    plan.resume("login", FrameBudgetSnapshot::read(count), Times::default());
    let (exit, mut lines) = lines();
    let soon = Instant::now() + LIMIT;
    let asks = [
        ("news", Ask::News(Uuid::new_v4())),
        ("read", Ask::read("viewer")),
        ("write", Ask::Write),
        ("registration", Ask::Registration(soon)),
        ("control", Ask::Control),
    ];
    for n in [1, 2] {
        for (name, ask) in asks {
            let turn = plan.now(ask).unwrap();
            assert!(exit.say(turn, move || Some(json!([name, n]))).await);
        }
    }
    for (name, _) in asks.iter().rev() {
        for n in [1, 2] {
            let decide = timeout(LIMIT, lines.next()).await.unwrap().unwrap();
            assert_eq!(decide(), Some(json!([name, n])));
        }
    }
}

/// The writer asks for a frame only when it can take it. If the frame is not wanted any more by then, its place is free for
/// others. One that is written has used it.
#[tokio::test]
async fn only_a_written_frame_uses_its_place() {
    let plan = Arc::new(Scheduler::default());
    // There is room for a single frame.
    let count = json!({"windowMs":60000,"limit":240,"remaining":21,"nextAvailableInMs":59000,"fullyReleasedInMs":59000});
    plan.resume("login", FrameBudgetSnapshot::read(count), Times::default());
    let (exit, mut lines) = lines();
    for (frame, free) in [(None, true), (Some(json!("said")), false)] {
        let turn = plan.now(Ask::Control).unwrap();
        let said = frame.clone();
        assert!(exit.say(turn, move || said).await);
        let decide = timeout(LIMIT, lines.next()).await.unwrap().unwrap();
        assert!(plan.now(Ask::Control).is_none());
        assert_eq!(decide(), frame);
        assert_eq!(plan.now(Ask::Control).is_some(), free);
    }
}

/// The controller never sends binary data, and nothing longer than its own limit. Both end the connection.
#[tokio::test]
async fn foreign_and_oversized_messages_end_the_connection() {
    for (message, taken) in [
        (Message::text("x".repeat(MESSAGE)), true),
        (Message::text("x".repeat(MESSAGE + 1)), false),
        (Message::binary(vec![0]), false),
    ] {
        let (mut socket, mut peer) = open(quick()).await;
        let _ = peer.send(message).await;
        match next(&mut socket).await {
            Incoming::Frame(text) => assert!(taken && text.len() == MESSAGE),
            Incoming::Lost(loss) => assert!(!taken && loss == Loss::Broken),
            Incoming::Answer(_) => panic!("nobody asked"),
        }
    }
    // The reason arrives after everything that came before it, even if nobody has read any of that yet.
    let (mut socket, mut peer) = open(quick()).await;
    for _ in 0..BACKLOG {
        peer.send(Message::text("x")).await.unwrap();
    }
    peer.send(Message::binary(vec![0])).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..BACKLOG {
        assert!(matches!(next(&mut socket).await, Incoming::Frame(_)));
    }
    assert!(matches!(
        next(&mut socket).await,
        Incoming::Lost(Loss::Broken)
    ));
}

/// Every Ping of the controller proves the connection. Without one it is over after a while.
#[tokio::test]
async fn silence_ends_the_connection() {
    let limits = Limits {
        silence: Duration::from_millis(300),
        ..quick()
    };
    let (mut socket, mut peer) = open(limits).await;
    let begun = Instant::now();
    for _ in 0..6 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        peer.send(Message::Ping(Vec::new().into())).await.unwrap();
    }
    assert_eq!(lost(&mut socket).await, Loss::Silent);
    assert!(begun.elapsed() >= Duration::from_millis(900));
}

/// A goodbye reaches the other side at once. Neither it nor an unread message holds up the end for long, and a dropped
/// connection leaves nothing open behind it.
#[tokio::test]
async fn the_end_is_prompt_and_complete() {
    let (socket, mut peer) = open(quick()).await;
    let begun = Instant::now();
    let ((), goodbye) = tokio::join!(socket.close(LIMIT), async {
        let goodbye = timeout(LIMIT, peer.next()).await.unwrap();
        let _ = peer.flush().await;
        goodbye
    });
    assert!(goodbye.unwrap().unwrap().is_close());
    assert!(begun.elapsed() < LIMIT);
    // Nobody answers this one.
    let (socket, peer) = open(quick()).await;
    let begun = Instant::now();
    socket.close(Duration::from_millis(150)).await;
    assert!((150..2000).contains(&begun.elapsed().as_millis()));
    let mut stream = peer.into_inner();
    let mut rest = Vec::new();
    let _ = timeout(LIMIT, stream.read_to_end(&mut rest)).await.unwrap();
    // Nobody takes these. The reader gives up instead of holding the connection for ever.
    let (mut socket, mut peer) = open(quick()).await;
    for n in 0..BACKLOG + 2 {
        let _ = peer.send(Message::text(n.to_string())).await;
    }
    timeout(LIMIT, async {
        while peer.next().await.is_some_and(|m| m.is_ok()) {}
    })
    .await
    .unwrap();
    let Incoming::Frame(first) = next(&mut socket).await else {
        panic!("expected the first message");
    };
    assert_eq!(first.as_str(), "0");
    assert_eq!(lost(&mut socket).await, Loss::Closed);
    let (socket, mut peer) = open(quick()).await;
    drop(socket);
    let end = timeout(LIMIT, peer.next()).await.unwrap();
    assert!(end.is_none_or(|m| m.is_err()));
}

/// The same client against servers with certificates of the adapter. Each step names the server and, if this process may
/// trust it, the root behind it. Without one, only the public roots of the application count.
#[tokio::test]
#[ignore = "requires npm run test:connection with the local controller module"]
async fn controller_certificates() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let port = std::env::var("ZONECODE_FRAME_PORT").unwrap();
    let pipe = TcpStream::connect(format!("127.0.0.1:{port}")).await;
    let (read, mut write) = pipe.unwrap().into_split();
    let mut steps = BufReader::new(read).lines();
    while let Some(line) = steps.next_line().await.unwrap() {
        let step: serde_json::Value = serde_json::from_str(&line).unwrap();
        let url = format!("wss://127.0.0.1:{}/workspace/ws", step["port"]);
        let endpoint = match serde_json::from_value::<Option<Vec<u8>>>(step["root"].clone()) {
            Ok(Some(root)) => {
                let mut roots = RootCertStore::empty();
                roots.add(root.into()).unwrap();
                Endpoint::trusting(&url, client(roots))
            }
            _ => Endpoint {
                url: Url::parse(&url).unwrap(),
                tls: trusted(),
            },
        };
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer fixture".parse().unwrap());
        let answer = match connect_once(&endpoint, headers, Limits::default()).await {
            Ok(mut socket) => match next(&mut socket).await {
                Incoming::Frame(text) => text.to_string(),
                other => format!("{other:?}"),
            },
            Err(loss) => format!("{loss:?}"),
        };
        let answer = serde_json::json!({"answer":answer});
        write
            .write_all(format!("{answer}\n").as_bytes())
            .await
            .unwrap();
    }
}
