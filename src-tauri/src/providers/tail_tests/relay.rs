//! A loopback peer advances only on actual reqwest body reads. No socket-write assumptions.
use super::*;
use std::{
    pin::Pin,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener as Listener, TcpStream},
    sync::mpsc,
    time::timeout,
};

#[path = "limit.rs"]
mod limit;
#[path = "lines.rs"]
mod lines;
#[path = "responses.rs"]
mod responses;
#[path = "search.rs"]
mod search;

struct Peer {
    _tmp: tempfile::TempDir,
    store: Store,
    project: Uuid,
    listener: Listener,
}
impl Peer {
    async fn new(p: Protocol) -> Self {
        let listener = Listener::bind("127.0.0.1:0").await.unwrap();
        let (tmp, store) = imported(&format!("http://{}/v1", listener.local_addr().unwrap()));
        let row = store
            .provider_rows()
            .unwrap()
            .into_iter()
            .find(|r| r.protocol == p)
            .unwrap();
        store
            .choose_default(row.id, "local/one", row.revision)
            .unwrap();
        let path = tmp.path().join("root");
        fs::create_dir(&path).unwrap();
        let project = store.register(&path).unwrap().project_id;
        Self {
            _tmp: tmp,
            store,
            project,
            listener,
        }
    }
    async fn post(&self, p: Protocol) -> TcpStream {
        let (socket, addr) = self.listener.accept().await.unwrap();
        assert!(addr.ip().is_loopback());
        socket.set_nodelay(true).unwrap();
        let mut reader = tokio::io::BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let path = match p {
            Anthropic => "messages",
            OpenaiCompatible => "chat/completions",
            V1Response => "responses",
        };
        assert!(line.starts_with(&format!("POST /v1/{path} HTTP/")));
        let mut length = None;
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            let header = line.to_ascii_lowercase();
            if let Some(n) = header.strip_prefix("content-length:") {
                length = Some(n.trim().parse::<usize>().unwrap());
            }
            assert!(!header.starts_with("authorization:") && !header.starts_with("x-api-key:"));
        }
        let n = length.unwrap();
        assert!((1..65536).contains(&n));
        reader.read_exact(&mut vec![0; n]).await.unwrap();
        reader.into_inner()
    }
}

struct Output<'a> {
    complete: &'a AtomicUsize,
    before: usize,
    bytes: Vec<u8>,
}
impl AsyncWrite for Output<'_> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        part: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        if self.complete.load(SeqCst) == 0 {
            self.before += part.len();
        }
        self.bytes.extend_from_slice(part);
        Poll::Ready(Ok(part.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
enum Mode {
    Whole,
    Boundary,
    Cuts,
    Bytes,
    Chunked,
    Framed,
    Short,
    Open,
    Early,
    Normal,
}

#[derive(Default)]
struct Reads {
    chunks: usize,
    read: usize,
    terminal: Option<usize>,
    eof: Option<usize>,
}
impl Reads {
    fn observe(&mut self, event: RelayRead) {
        match event {
            RelayRead::Chunk(n) => {
                assert!(n > self.read);
                self.read = n;
                self.chunks += 1;
            }
            RelayRead::Terminal(n) => {
                assert!(self.terminal.replace(n).is_none());
            }
            RelayRead::End(n) => {
                assert!(self.eof.replace(n).is_none());
            }
        }
    }
}

fn cuts(c: &Case, mode: Mode) -> Vec<usize> {
    let n = c.bytes.len();
    let s = c.split;
    let mut ends = match mode {
        Mode::Bytes => (1..=n).collect(),
        Mode::Boundary | Mode::Chunked | Mode::Framed => vec![s, n],
        Mode::Cuts => vec![
            1,
            2,
            3,
            s - 4,
            s - 3,
            s - 2,
            s - 1,
            s,
            s + 1,
            s + 2,
            n - 2,
            n - 1,
            n,
        ],
        _ => vec![n],
    };
    ends.retain(|i| *i <= n);
    ends.sort_unstable();
    ends.dedup();
    ends
}

async fn run(peer: &Peer, p: Protocol, c: &Case, mode: Mode) -> (Result<()>, Reads) {
    let compact = mode != Mode::Normal;
    let role = if compact {
        ModelRole::Compaction
    } else {
        ModelRole::Normal
    };
    let bound =
        BoundRequest::prepare(&peer.store, (peer.project, Area::Main), role, "sample").unwrap();
    assert_eq!(bound.target.protocol, p);
    let source =
        json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":"sample"}]});
    let mut reads = Reads::default();
    let mut progress = ResponseProgress::default();
    let complete = AtomicUsize::new(0);
    let mut out = Output {
        complete: &complete,
        before: 0,
        bytes: Vec::new(),
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut posts = 0;
    let transfer = RELAY_READ.scope(
        tx,
        bound.relay_checked(
            source,
            &mut out,
            &mut progress,
            || panic!(),
            |signal| {
                match signal {
                    RequestSignal::Sending => posts += 1,
                    RequestSignal::Completed(a) => {
                        complete.fetch_add(1, SeqCst);
                        assert!(a.text == TEXT && a.calls.is_empty());
                        if p == OpenaiCompatible {
                            assert_eq!(a.usage.output, Some(7));
                        }
                    }
                    RequestSignal::SummaryStatus(200) if compact => (),
                    RequestSignal::Prepared(_)
                    | RequestSignal::TimedOut
                    | RequestSignal::Response(_) => (),
                    _ => panic!("unexpected signal"),
                }
                Ok(())
            },
        ),
    );
    let mut transfer = Box::pin(transfer);
    let mut socket = tokio::select! {
        s=peer.post(p)=>s,
        _=&mut transfer=>panic!("no POST"),
    };
    let len = c.bytes.len();
    let header = match mode {
        Mode::Chunked | Mode::Framed | Mode::Open | Mode::Early | Mode::Normal => {
            "Transfer-Encoding: chunked".to_string()
        }
        _ => format!("Content-Length: {}", len + usize::from(mode == Mode::Short)),
    };
    let chunked = header.starts_with("Transfer");
    let mut packet=format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: keep-alive\r\n{header}\r\n\r\n").into_bytes();
    let mut sent = 0;
    let result = 'send: {
        for end in cuts(c, mode) {
            let first = sent;
            sent = end;
            if chunked {
                packet.extend(format!("{:x}\r\n", end - first).as_bytes());
            }
            packet.extend(&c.bytes[first..end]);
            if chunked {
                packet.extend(b"\r\n");
            }
            if mode == Mode::Framed && end < len {
                // Send *all* bytes before polling the relay, as distinct HTTP chunks.
                continue;
            }
            if mode == Mode::Framed {
                packet.extend(b"0\r\n\r\n");
            }
            socket.write_all(&packet).await.unwrap();
            packet.clear();
            while reads.read < end {
                tokio::select! {biased;
                    result=&mut transfer=>break 'send result,
                    event=rx.recv()=>reads.observe(event.unwrap()),
                }
            }
            assert_eq!(reads.read, end);
        }
        if mode == Mode::Chunked {
            socket.write_all(b"0\r\n\r\n").await.unwrap();
        }
        if mode == Mode::Short {
            socket.shutdown().await.unwrap();
        }
        // Keep the server socket live even for a completed Content-Length or chunked body.
        (&mut transfer).await
    };
    drop(transfer);
    while let Ok(event) = rx.try_recv() {
        reads.observe(event);
    }
    assert_eq!(posts, 1);
    tokio::select! {biased;
        _=peer.listener.accept()=>panic!("second POST"),
        _=std::future::ready(())=>(),
    }
    if mode == Mode::Framed {
        assert_eq!(sent, len);
        assert_eq!(reads.terminal, Some(c.split));
    } else {
        assert_eq!(reads.read, sent);
    }
    if mode == Mode::Whole {
        assert_eq!(reads.chunks, 1);
    }
    if mode == Mode::Bytes {
        assert_eq!(reads.chunks, reads.read);
    }
    if compact {
        assert_eq!(out.before, 0);
    }
    assert_eq!(complete.load(SeqCst), usize::from(result.is_ok()));
    if result.is_ok() {
        assert!(progress.headers_complete() && out.bytes.starts_with(b"HTTP/1.1 200 OK\r\n"));
        let wire = std::str::from_utf8(&out.bytes).unwrap();
        let (_, body) = wire.split_once("\r\n\r\n").unwrap();
        assert_eq!(body.matches(TEXT).count(), 1);
        assert_eq!(body.matches("\"type\":\"message_stop\"").count(), 1);
        assert!(!body.starts_with('\u{feff}'));
        Decoder::verify_summary(body.as_bytes(), TEXT).unwrap();
    } else {
        assert!(out.bytes.is_empty() && !progress.started());
    }
    (result.map(|calls| assert!(calls.is_empty())), reads)
}

async fn exchange(peer: &Peer, p: Protocol, c: &Case, mode: Mode) -> (Result<()>, Reads) {
    timeout(Duration::from_secs(4), run(peer, p, c, mode))
        .await
        .expect("relay exceeded fixture deadline")
}

#[tokio::test]
async fn z63_relay_verified_read_boundaries() {
    let mut failed = 0;
    for p in PROTOCOLS {
        let peer = Peer::new(p).await;
        for crlf in [false, true] {
            let (mut count, mut wrong, mut early, mut eof, mut bytes) = (0, 0, 0, 0, 0);
            for c in cases(p, crlf) {
                for mode in [Mode::Whole, Mode::Boundary, Mode::Cuts, Mode::Bytes] {
                    let (got, r) = exchange(&peer, p, &c, mode).await;
                    count += 1;
                    if mode == Mode::Bytes {
                        bytes += r.chunks;
                    }
                    eof += usize::from(r.eof.is_some());
                    if got.is_ok() && r.read < c.bytes.len() {
                        early += 1;
                    }
                    if got != c.expected || got.is_ok() && r.eof != Some(c.bytes.len()) {
                        wrong += 1;
                    }
                    if c.name == "error" && !crlf && matches!(mode, Mode::Whole | Mode::Boundary) {
                        eprintln!(
                            "Z63 {p:?} {mode:?} error_tail result={got:?} read={}/{} chunks={} terminal={:?} end={:?}",
                            r.read,
                            c.bytes.len(),
                            r.chunks,
                            r.terminal,
                            r.eof
                        );
                    }
                }
            }
            eprintln!(
                "Z63 relay {p:?} crlf_bom={crlf} posts={count} byte_reads={bytes} wrong={wrong} unread_success={early} http_end={eof}"
            );
            failed += wrong;
        }
    }
    assert_eq!(failed, 0);
}

#[tokio::test]
async fn z63_both_http_chunks_already_sent() {
    let mut missed = 0;
    for p in PROTOCOLS {
        let peer = Peer::new(p).await;
        for c in cases(p, true)
            .into_iter()
            .filter(|c| matches!(c.name, "space" | "error" | "duplicate" | "comments"))
        {
            let (got, r) = exchange(&peer, p, &c, Mode::Framed).await;
            eprintln!(
                "Z63 sent {p:?} {} got={got:?} read={}/{} chunks={} terminal={:?} end={:?}",
                c.name,
                r.read,
                c.bytes.len(),
                r.chunks,
                r.terminal,
                r.eof
            );
            missed += usize::from(
                got != c.expected
                    || r.chunks != 2
                    || r.read != c.bytes.len()
                    || (got.is_ok() && r.eof != Some(r.read)),
            );
        }
    }
    assert_eq!(missed, 0);
}

#[tokio::test]
async fn z63_impossible_stop_does_not_wait_for_a_marker_or_close() {
    let mut wrong = 0;
    for p in [Anthropic, OpenaiCompatible] {
        let peer = Peer::new(p).await;
        let (prefix, _) = stream_parts(p);
        let reason = if p == Anthropic { "end_turn" } else { "stop" };
        let tools = if p == Anthropic {
            "tool_use"
        } else {
            "tool_calls"
        };
        for (name, bytes) in [
            ("no-text", prefix.replace(TEXT, "　")),
            ("tools-stop", prefix.replace(reason, tools)),
        ] {
            let c = Case {
                name,
                split: bytes.len(),
                bytes: bytes.into_bytes(),
                expected: Err(Failure::Upstream),
            };
            let (got, r) = RELAY_TIMEOUT
                .scope(
                    Duration::from_millis(350),
                    exchange(&peer, p, &c, Mode::Early),
                )
                .await;
            eprintln!("Z63 early {p:?} {name} got={got:?} end={:?}", r.eof);
            wrong += usize::from(got != c.expected || r.terminal.is_some() || r.eof.is_some());
        }
    }
    assert_eq!(wrong, 0);
}

#[tokio::test]
async fn z63_relay_framing_and_open_body() {
    let mut failed = 0;
    for p in PROTOCOLS {
        let peer = Peer::new(p).await;
        let cases = cases(p, true);
        for (name, mode, want) in [
            ("space", Mode::Chunked, Ok(())),
            ("error", Mode::Chunked, Err(Failure::Upstream)),
            ("plain", Mode::Short, Err(Failure::Network)),
            ("plain", Mode::Open, Err(Failure::Network)),
            ("no-terminal", Mode::Open, Err(Failure::Network)),
            ("blank", Mode::Early, Err(Failure::Upstream)),
            ("error", Mode::Early, Err(Failure::Upstream)),
            ("plain", Mode::Normal, Ok(())),
        ] {
            let c = cases.iter().find(|c| c.name == name).unwrap();
            let start = std::time::Instant::now();
            let (got, r) = RELAY_TIMEOUT
                .scope(Duration::from_millis(350), exchange(&peer, p, c, mode))
                .await;
            let elapsed = start.elapsed();
            let ok = got == want
                && match mode {
                    Mode::Chunked if got.is_ok() => r.eof == Some(c.bytes.len()),
                    Mode::Open => elapsed >= Duration::from_millis(350) && r.eof.is_none(),
                    Mode::Early | Mode::Normal => {
                        r.eof.is_none() && elapsed < Duration::from_millis(350)
                    }
                    _ => true,
                };
            eprintln!(
                "Z63 framing {p:?} {name} {mode:?} got={got:?} ms={} read={}/{} eof={} ok={ok}",
                elapsed.as_millis(),
                r.read,
                c.bytes.len(),
                r.eof.is_some()
            );
            failed += usize::from(!ok);
        }
    }
    assert_eq!(failed, 0);
}

async fn plain_turn(peer: &Peer, sent: &AtomicUsize) -> Result<()> {
    let key = (peer.project, Area::Main);
    let bound = BoundRequest::prepare(&peer.store, key, ModelRole::Normal, "sample").unwrap();
    let source =
        json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":"sample"}]});
    let mut progress = ResponseProgress::default();
    let observe = |signal: RequestSignal<'_>| {
        if matches!(signal, RequestSignal::Sending) {
            sent.fetch_add(1, SeqCst);
        }
        Ok(())
    };
    let mut out = tokio::io::sink();
    bound
        .relay_checked(source, &mut out, &mut progress, || panic!(), observe)
        .await
        .map(|_| ())
}

/// A long answer used to be cut off after a fixed total time, even while it was still arriving.
#[tokio::test]
async fn long_answers_end_only_when_the_provider_goes_silent() {
    let idle = Duration::from_millis(400);
    for p in PROTOCOLS {
        for silent in [false, true] {
            let peer = Peer::new(p).await;
            let cases = cases(p, false);
            let bytes = &cases.iter().find(|c| c.name == "plain").unwrap().bytes;
            let sent = AtomicUsize::new(0);
            let start = std::time::Instant::now();
            let serve = async {
                let mut socket = peer.post(p).await;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
                socket.write_all(head.as_bytes()).await.unwrap();
                for (n, part) in bytes.chunks(bytes.len().div_ceil(10)).enumerate() {
                    if silent && n == 3 {
                        tokio::time::sleep(idle * 3).await;
                        break;
                    }
                    tokio::time::sleep(idle / 4).await;
                    // The relay may stop at the protocol terminal, before the last bytes.
                    let _ = socket.write_all(part).await;
                }
            };
            let (got, ()) = RELAY_IDLE
                .scope(idle, async {
                    tokio::join!(plain_turn(&peer, &sent), serve)
                })
                .await;
            let want = if silent {
                Err(Failure::Network)
            } else {
                Ok(())
            };
            assert_eq!(got, want, "{p:?} silent={silent}");
            assert!(silent || start.elapsed() > idle * 2);
            assert_eq!(sent.load(SeqCst), 1);
        }
    }
}

/// Only a request that never left this computer may be tried again.
#[tokio::test]
async fn a_failed_connection_is_retried_but_a_sent_request_is_not() {
    let p = Anthropic;
    let cases = cases(p, false);
    let bytes = &cases.iter().find(|c| c.name == "plain").unwrap().bytes;
    let mut peer = Peer::new(p).await;
    let addr = peer.listener.local_addr().unwrap();
    // Hold another port in the meantime: the original one refuses connections at first.
    peer.listener = Listener::bind("127.0.0.1:0").await.unwrap();
    let sent = AtomicUsize::new(0);
    let late = async {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let listener = Listener::bind(addr).await.unwrap();
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 65536];
        assert!(socket.read(&mut request).await.unwrap() > 0);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(bytes).await.unwrap();
        let _ = socket.read(&mut request).await;
    };
    let (got, ()) = tokio::join!(plain_turn(&peer, &sent), late);
    assert_eq!(got, Ok(()));
    assert_eq!(sent.load(SeqCst), 1);

    let peer = Peer::new(p).await;
    let accepted = AtomicUsize::new(0);
    let dropping = async {
        loop {
            drop(peer.post(p).await);
            accepted.fetch_add(1, SeqCst);
        }
    };
    let got = tokio::select! {
        got = plain_turn(&peer, &sent) => got,
        _ = dropping => unreachable!(),
    };
    assert_eq!(got, Err(Failure::Network));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(accepted.load(SeqCst), 1);
}

/// Keep the CLI's display mode and declared betas together on native Messages only.
#[tokio::test]
async fn cli_thinking_display_and_betas_reach_only_anthropic() {
    const BETA: &str = "thinking-display-updates-2026-08-18";
    for p in PROTOCOLS {
        for (display, declared) in [
            ("updates", true),
            ("updates", false),
            ("summarized", false),
            ("omitted", true),
        ] {
            let peer = Peer::new(p).await;
            let key = (peer.project, Area::Main);
            let bound =
                BoundRequest::prepare(&peer.store, key, ModelRole::Normal, "sample").unwrap();
            let mut source = json!({"stream":true,"max_tokens":256,
                "thinking":{"type":"adaptive","display":display},
                "messages":[{"role":"user","content":"sample"}]});
            if declared {
                source["betas"] = json!(["effort-2025-11-24", BETA]);
            }
            let mut progress = ResponseProgress::default();
            let mut out = tokio::io::sink();
            let run = bound.relay_checked(source, &mut out, &mut progress, || panic!(), |_| Ok(()));
            let serve = async {
                let (mut socket, _) = peer.listener.accept().await.unwrap();
                let mut data = Vec::new();
                let (head, body) = loop {
                    let mut part = [0; 4096];
                    let n = socket.read(&mut part).await.unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&part[..n]);
                    let text = String::from_utf8(data.clone()).unwrap();
                    if let Some((head, body)) = text.split_once("\r\n\r\n")
                        && let Ok(body) = serde_json::from_str::<Value>(body)
                    {
                        break (head.to_ascii_lowercase(), body);
                    }
                };
                socket
                    .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                    .await
                    .unwrap();
                (head, body)
            };
            let (got, (head, body)) = tokio::join!(run, serve);
            assert_eq!(got.map(|_| ()), Err(Failure::Http(400)));
            assert!(body.get("betas").is_none());
            let expected = format!("anthropic-beta: effort-2025-11-24,{BETA}");
            let native = p == Anthropic;
            assert_eq!(head.lines().any(|l| l == expected), native && declared);
            assert_eq!(head.contains("anthropic-beta"), native && declared);
            if native {
                assert_eq!(body["thinking"]["type"], "adaptive");
                assert_eq!(body["thinking"]["display"], display);
            } else {
                assert!(body["thinking"].get("display").is_none());
            }
        }
    }
}

/// Overload is waited out and shown. A refusal, a lost answer and a stopped task end at once.
#[tokio::test]
async fn temporary_errors_are_sent_again_and_reported() {
    let p = Anthropic;
    let cases = cases(p, false);
    let good = &cases.iter().find(|c| c.name == "plain").unwrap().bytes;
    let run = async |answers: &[u16], compact: bool, stop_at: Option<u32>| {
        let peer = Peer::new(p).await;
        let key = (peer.project, Area::Main);
        let role = if compact {
            ModelRole::Compaction
        } else {
            ModelRole::Normal
        };
        let text = if compact { "/compact" } else { "sample" };
        let bound = BoundRequest::prepare(&peer.store, key, role, text).unwrap();
        let source =
            json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":text}]});
        let mut seen = Vec::new();
        let mut progress = ResponseProgress::default();
        let mut out = tokio::io::sink();
        let turn = bound.relay_checked(
            source,
            &mut out,
            &mut progress,
            || panic!(),
            |signal| {
                if let RequestSignal::Retry(retry) = signal {
                    seen.push((format!("{:?}", retry.state), retry.attempt, retry.status));
                    if stop_at == Some(retry.attempt) {
                        return Err(Failure::Cancelled);
                    }
                }
                Ok(())
            },
        );
        let served = AtomicUsize::new(0);
        let serve = async {
            loop {
                let mut socket = peer.post(p).await;
                let n = served.fetch_add(1, SeqCst);
                let code = answers.get(n).or(answers.last()).copied().unwrap();
                let body: &[u8] = if code == 200 { good } else { b"busy" };
                let head = format!(
                    "HTTP/1.1 {code} X\r\nContent-Type: text/event-stream\r\nRetry-After: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                let _ = socket.write_all(body).await;
            }
        };
        let got = tokio::select! { got = turn => got.map(|_| ()), () = serve => unreachable!() };
        (got, seen, served.load(SeqCst))
    };
    let row = |state: &str, attempt, status| (state.to_owned(), attempt, Some(status));
    let (got, seen, sent) = run(&[504, 429, 200], false, None).await;
    assert_eq!((got, sent), (Ok(()), 3));
    let expected = [
        row("Waiting", 1, 504),
        row("Waiting", 2, 429),
        row("Recovered", 2, 429),
    ];
    assert_eq!(seen, expected);
    let (got, seen, sent) = run(&[502], false, None).await;
    assert_eq!((got, sent), (Err(Failure::Http(502)), 11));
    assert_eq!(seen.len(), 11);
    assert_eq!(seen.last(), Some(&row("GaveUp", 10, 502)));
    let (got, seen, sent) = run(&[400], false, None).await;
    assert_eq!((got, seen.len(), sent), (Err(Failure::Http(400)), 0, 1));
    let (got, _, sent) = run(&[503], false, Some(2)).await;
    assert_eq!((got, sent), (Err(Failure::Cancelled), 2));
    let (got, seen, sent) = run(&[503], true, None).await;
    assert_eq!((got, seen.len(), sent), (Err(Failure::Http(503)), 0, 1));
}
