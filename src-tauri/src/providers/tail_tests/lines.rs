//! One entity, three observations: decoder, real HTTP reads and an independent
//! receiver which treats even a single CR as a line break. No tool is executed.
use super::*;

#[derive(Default)]
struct Observed {
    events: usize,
    stops: usize,
    extra: usize,
    text: String,
}

fn downstream(body: &[u8]) -> Observed {
    let mut seen = Observed::default();
    // Normalize in the opposite direction from the production byte parser.
    let lines = String::from_utf8_lossy(body)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut fields = Vec::new();
    for line in lines.split_terminator('\n') {
        if line.is_empty() && !fields.is_empty() {
            let data = fields.join("\n");
            fields.clear();
            seen.events += 1;
            let event: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            match event["type"].as_str() {
                Some("message_stop") => seen.stops += 1,
                Some("content_block_delta") => {
                    seen.text.push_str(event["delta"]["text"].as_str().unwrap())
                }
                Some(
                    "message_start"
                    | "content_block_start"
                    | "content_block_stop"
                    | "message_delta",
                ) => (),
                _ => seen.extra += 1,
            }
        } else if let Some(value) = line.strip_prefix("data:") {
            fields.push(value.trim_start_matches(' '));
        }
    }
    seen
}

struct Sample {
    name: &'static str,
    raw: Vec<u8>,
    terminal: usize,
    normal: Result<()>,
    summary: Result<()>,
}

fn samples() -> Vec<Sample> {
    let (first, last) = stream_parts(Anthropic);
    let first = format!("\u{feff}: 注释\ncustom: note\n\nevent: message_start\n{first}").replacen(
        "data: {",
        "data: {\ndata: ",
        1,
    );
    let mut rows = Vec::new();
    let mut add = |name, prefix: String, suffix: &str, normal, summary| {
        rows.push(Sample {
            name,
            terminal: prefix.len(),
            raw: (prefix + suffix).into_bytes(),
            normal,
            summary,
        });
    };
    let full = first.clone() + &last;
    let crlf = full.replace('\n', "\r\n");
    let bad = Err(Failure::Upstream);
    let cut = Err(Failure::Invalid);
    add("lf", full.clone(), NOTE, Ok(()), Ok(()));
    add("crlf", crlf.clone(), ": 尾\r\n\r\n \t", Ok(()), Ok(()));
    add(
        "mixed",
        first.clone() + &last.replace('\n', "\r\n"),
        "\n: ok\r\n",
        Ok(()),
        Ok(()),
    );
    add("prefix", format!("\u{feff}\r: note\n{full}"), "", bad, bad);
    for (name, field) in [
        ("comment", ": note"),
        ("unknown", "extension: value"),
        ("event", "event: message"),
    ] {
        let note = format!("{field}\rdata: {{\"type\":\"ping\"}}\r\n\r\n");
        add(name, first.clone() + &note + &last, "", bad, bad);
    }
    add(
        "data",
        full.replacen("data: {", "data: {\r ", 1),
        "",
        bad,
        bad,
    );
    add("double", crlf.replacen("\r\n", "\r\r\n", 1), "", bad, bad);
    add(
        "before-stop",
        first.clone() + ": note\r \n" + &last,
        "",
        bad,
        bad,
    );
    add("end-of-field", first.clone() + ": open\r", "", cut, cut);
    add("end-of-event", crlf[..crlf.len() - 1].into(), "", cut, cut);
    add(
        "tail-note",
        full.clone(),
        ": note\rdata: {\"type\":\"ping\"}\n\n",
        Ok(()),
        bad,
    );
    add("tail-space", full.clone(), " \t\r \n", Ok(()), bad);
    add("tail-cr", full.clone(), "\r", Ok(()), cut);
    add("tail-truncated", full.clone(), " \t\r", Ok(()), cut);
    add("tail-comment-eof", full.clone(), ": note\r", Ok(()), cut);
    add("second-stop", full, &last, Ok(()), bad);
    rows
}

fn expected_bytes(case: &Sample, compact: bool) -> &[u8] {
    let end = if compact {
        case.raw.len()
    } else {
        case.terminal
    };
    case.raw[..end].strip_prefix(b"\xef\xbb\xbf").unwrap()
}

fn pure<'a>(
    compact: bool,
    chunks: impl IntoIterator<Item = &'a [u8]>,
) -> (Result<()>, Vec<u8>, usize) {
    let mut d = if compact {
        Decoder::summary_stream(Anthropic)
    } else {
        Decoder::new(Anthropic)
    };
    let mut bytes = vec![];
    let mut pending = 0;
    let mut stops = 0;
    let mut visible = String::new();
    for chunk in chunks {
        match d.feed_wire(chunk, &mut |text| visible.push_str(text)) {
            Err(e) => return (Err(e), bytes, pending),
            Ok((done, slices)) => {
                for s in slices {
                    bytes.extend_from_slice(s);
                }
                pending += usize::from(bytes.ends_with(b"\r"));
                stops += usize::from(done);
                if done && !compact {
                    break;
                }
            }
        }
    }
    let result = d.finish(&[]).map(|answer| {
        assert!(visible == TEXT && answer.text == TEXT && answer.calls.is_empty());
        assert_eq!(stops, 1);
    });
    (result, bytes, pending)
}

#[test]
fn z73_native_all_cuts_and_independent_receiver() {
    let mut failures = 0;
    for compact in [false, true] {
        let (mut total, mut wrong, mut divergent, mut pending, mut extra, mut changed) =
            (0, 0, 0, 0, 0, 0);
        for case in samples() {
            let expected = if compact { case.summary } else { case.normal };
            let input = &case.raw[..];
            let whole = pure(compact, [input]);
            let reference = whole.0;
            let mut check = |(result, wire, held): (Result<()>, Vec<u8>, usize)| {
                total += 1;
                wrong += usize::from(result != expected);
                divergent += usize::from(result != reference);
                pending += usize::from(held != 0);
                if result.is_ok() {
                    let seen = downstream(&wire);
                    extra += usize::from(
                        seen.events != 6 || seen.extra != 0 || seen.stops != 1 || seen.text != TEXT,
                    );
                    changed += usize::from(wire != expected_bytes(&case, compact));
                }
            };
            check(whole);
            check(pure(compact, input.chunks(1)));
            for i in 0..=input.len() {
                let (a, b) = input.split_at(i);
                check(pure(compact, [a, &[], b]));
            }
        }
        eprintln!(
            "Z73 cuts compact={compact} total={total} wrong={wrong} divergent={divergent} pending={pending} extra={extra} changed={changed}"
        );
        failures += wrong + divergent + pending + extra + changed;
    }
    assert_eq!(failures, 0);
}

#[test]
fn z73_summary_recheck_shares_the_native_boundary() {
    let wrong = samples()
        .into_iter()
        .filter(|case| Decoder::verify_summary(expected_bytes(case, true), TEXT) != case.summary)
        .count();
    eprintln!("Z73 recheck wrong={wrong}");
    assert_eq!(wrong, 0);
}

#[derive(Default)]
struct Metrics {
    posts: usize,
    wrong: usize,
    exposed: usize,
    early: usize,
    unchecked: usize,
    extra: usize,
    success: usize,
    bytes: usize,
    eof: usize,
    events: usize,
    terminals: usize,
    rejected: usize,
    truncated: usize,
    reads: usize,
}

// Count accepted bytes before advancing the upstream. `RELAY_READ` is sent
// synchronously, and the writer never suspends: the transfer is polled first.
struct Sink<'a> {
    output: Output<'a>,
    pending: &'a AtomicUsize,
}
impl AsyncWrite for Sink<'_> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        part: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.output).poll_write(cx, part);
        self.pending
            .store(usize::from(self.output.bytes.ends_with(b"\r")), SeqCst);
        result
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

async fn observe_wire(peer: &Peer, case: &Sample, mode: Mode, compact: bool, m: &mut Metrics) {
    let role = if compact {
        ModelRole::Compaction
    } else {
        ModelRole::Normal
    };
    let bound =
        BoundRequest::prepare(&peer.store, (peer.project, Area::Main), role, "sample").unwrap();
    let source =
        json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":"sample"}]});
    let complete = AtomicUsize::new(0);
    let pending = AtomicUsize::new(0);
    let mut sink = Sink {
        output: Output {
            complete: &complete,
            before: 0,
            bytes: vec![],
        },
        pending: &pending,
    };
    let mut progress = ResponseProgress::default();
    let mut reads = Reads::default();
    let mut posts = 0;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut transfer = Box::pin(RELAY_READ.scope(
        tx,
        bound.relay_checked(
            source,
            &mut sink,
            &mut progress,
            || panic!(),
            |signal| {
                match signal {
                    RequestSignal::Sending => posts += 1,
                    RequestSignal::Completed(a) => {
                        assert!(a.text == TEXT && a.calls.is_empty());
                        complete.fetch_add(1, SeqCst);
                    }
                    RequestSignal::Prepared(_)
                    | RequestSignal::Response("m1")
                    | RequestSignal::SummaryStatus(200) => (),
                    _ => panic!("unexpected signal"),
                }
                Ok(())
            },
        ),
    ));
    let mut socket = tokio::select! {s=peer.post(Anthropic)=>s,_=&mut transfer=>panic!("no POST")};
    let raw = &case.raw;
    let mut ends = match mode {
        Mode::Whole => vec![raw.len()],
        Mode::Bytes => (1..=raw.len()).collect(),
        Mode::Cuts => {
            let mut v = vec![1, 2, 3, 4, case.terminal - 1, case.terminal, raw.len()];
            v.extend(
                raw.iter()
                    .enumerate()
                    .filter(|(_, b)| **b == b'\r')
                    .map(|(i, _)| i + 1),
            );
            v.sort_unstable();
            v.dedup();
            v
        }
        _ => unreachable!(),
    };
    let mut packet=format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",raw.len()).into_bytes();
    let mut start = 0;
    let mut exposed = false;
    let result = 'send: {
        for end in ends.drain(..) {
            packet.extend_from_slice(&raw[start..end]);
            start = end;
            socket.write_all(&packet).await.unwrap();
            packet.clear();
            while reads.read < end {
                tokio::select! {biased;
                    got=&mut transfer=>break 'send got,
                    event=rx.recv()=>reads.observe(event.unwrap()),
                }
            }
            assert_eq!(reads.read, end);
            exposed |= pending.load(SeqCst) != 0;
        }
        (&mut transfer).await
    }
    .map(|calls| assert!(calls.is_empty()));
    drop(transfer);
    while let Ok(event) = rx.try_recv() {
        reads.observe(event);
    }
    assert_eq!(posts, 1);
    assert_eq!(reads.read, start);
    if mode == Mode::Bytes {
        assert_eq!(reads.chunks, reads.read);
    }
    if mode == Mode::Whole {
        assert_eq!(reads.chunks, 1);
    }
    assert_eq!(complete.load(SeqCst), usize::from(result.is_ok()));
    let out = sink.output;
    let body = if out.bytes.is_empty() {
        &[][..]
    } else {
        assert!(out.bytes.starts_with(b"HTTP/1.1 200 OK\r\n"));
        &out.bytes[out.bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..]
    };
    let expected = if compact { case.summary } else { case.normal };
    let seen = downstream(body);
    m.posts += posts;
    m.reads += reads.chunks;
    m.wrong += usize::from(result != expected);
    m.exposed += usize::from(exposed || pending.load(SeqCst) != 0);
    m.eof += usize::from(reads.eof.is_some());
    m.rejected += usize::from(result == Err(Failure::Upstream));
    m.truncated += usize::from(result == Err(Failure::Invalid));
    m.unchecked +=
        usize::from(compact && (out.before != 0 || result.is_err() && progress.started()));
    m.extra += usize::from(seen.extra > 0 || seen.stops != usize::from(result.is_ok()));
    if result.is_ok() {
        m.success += 1;
        m.bytes += out.bytes.len();
        m.events += seen.events;
        m.terminals += seen.stops;
        m.wrong += usize::from(
            body != expected_bytes(case, compact) || seen.events != 6 || seen.text != TEXT,
        );
        assert!(progress.headers_complete());
        if compact {
            assert_eq!(reads.eof, Some(raw.len()));
        } else {
            assert!(reads.eof.is_none());
        }
        if !compact && mode == Mode::Bytes {
            let first =
                downstream(&body[..out.before.saturating_sub(out.bytes.len() - body.len())]);
            m.early += usize::from(first.text == TEXT && first.stops == 0);
        }
    }
    if mode == Mode::Bytes && matches!(case.name, "crlf" | "comment" | "end-of-event" | "tail-cr") {
        eprintln!(
            "Z73 sample {} compact={compact} result={:?} body={} events={} stops={} pending={exposed}",
            case.name,
            result.err(),
            body.len(),
            seen.events,
            seen.stops
        );
    }
    tokio::select! {biased;_=peer.listener.accept()=>panic!("duplicate POST"),_=std::future::ready(())=>()}
}

// A complete heartbeat must reach the ordinary reader even if the next
// event has not begun. An incomplete tool event must *not* reach it.
async fn tool_round(peer: &Peer, valid: bool) -> bool {
    let bound = BoundRequest::prepare(
        &peer.store,
        (peer.project, Area::Main),
        ModelRole::Normal,
        "sample",
    )
    .unwrap();
    let source = json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":"sample"}],
        "tools":[{"name":"lookup","input_schema":{"type":"object"}}]});
    let input = stream(Anthropic);
    let note = input.find("\r\n").unwrap();
    let open = input.find("\"tool_use\"").unwrap();
    let start = input[..open].rfind("data:").unwrap();
    let line = open + input[open..].find('\r').unwrap();
    let mut data = input.as_bytes().to_owned();
    if !valid {
        data[line + 1] = b'x';
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (mut out, mut reader) = tokio::io::duplex(8192);
    let mut progress = ResponseProgress::default();
    let (mut sent, mut complete) = (0, 0);
    let mut run = Box::pin(RELAY_READ.scope(
        tx,
        bound.relay_checked(
            source,
            &mut out,
            &mut progress,
            || panic!(),
            |signal| {
                match signal {
                    RequestSignal::Prepared(_) => (),
                    RequestSignal::Sending => sent += 1,
                    RequestSignal::Completed(answer) => {
                        complete += 1;
                        assert_eq!(answer.calls.len(), 1);
                    }
                    _ => panic!("unexpected signal"),
                }
                Ok(())
            },
        ),
    ));
    let mut socket = tokio::select! {s=peer.post(Anthropic)=>s,_=&mut run=>panic!("missing POST")};
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/event-stream\r\n\r\n",
        data.len()
    );
    socket.write_all(header.as_bytes()).await.unwrap();
    let mut wire = Vec::new();
    let mut heartbeat = false;
    let mut previous = 0;
    for end in [note + 1, note + 2, line + 1] {
        socket.write_all(&data[previous..end]).await.unwrap();
        previous = end;
        loop {
            tokio::select! {biased;
                _=&mut run=>panic!("premature completion"),
                event=rx.recv()=>match event.unwrap(){
                    RelayRead::Chunk(n) if n==end=>break,
                    RelayRead::Chunk(_)=>(),
                    _=>panic!("premature terminal"),
                }
            }
        }
        loop {
            tokio::select! {biased;
                n=reader.read_buf(&mut wire)=>assert_ne!(n.unwrap(),0),
                _=std::future::ready(())=>break,
            }
        }
        let offset = wire.windows(4).position(|s| s == b"\r\n\r\n").unwrap() + 4;
        let body = &wire[offset..];
        if end == note + 1 {
            assert!(!body.ends_with(b"\r"));
        }
        if end == note + 2 {
            heartbeat = body == &data[..end];
        }
        if end == line + 1 {
            assert!(body == &data[..start]);
        }
    }
    socket.write_all(&data[previous..]).await.unwrap();
    let result = run.await;
    drop(out);
    reader.read_to_end(&mut wire).await.unwrap();
    let body = &wire[wire.windows(4).position(|s| s == b"\r\n\r\n").unwrap() + 4..];
    assert_eq!((sent, complete), (1, usize::from(valid)));
    if valid {
        assert!(body == data);
        let calls = result.unwrap();
        let ids = [calls[0].id.clone()];
        let next = |id: &str| json!({"stream":true,"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}]});
        assert!(bound.accepts_cli(&next(&ids[0]), Some(&ids)));
        assert!(!bound.accepts_cli(&next("other"), Some(&ids)));
    } else {
        assert!(matches!(result, Err(Failure::Upstream)));
        assert!(body == &data[..start]);
    }
    eprintln!(
        "Z73 tools valid={valid} heartbeat={heartbeat} early_tool_bytes=0 body={} completed={complete} posts={sent}",
        body.len()
    );
    heartbeat
}

#[tokio::test]
async fn z73_complete_heartbeat_and_unfinished_tool_use_different_boundaries() {
    let peer = Peer::new(Anthropic).await;
    let mut beats = 0;
    for valid in [true, false] {
        beats += usize::from(
            timeout(Duration::from_secs(4), tool_round(&peer, valid))
                .await
                .unwrap(),
        );
    }
    assert_eq!(beats, 2);
}

#[tokio::test]
async fn z73_loopback_native_wire_and_http_end() {
    let peer = Peer::new(Anthropic).await;
    let mut failed = 0;
    for compact in [false, true] {
        let mut m = Metrics::default();
        for c in samples() {
            for mode in [Mode::Whole, Mode::Cuts, Mode::Bytes] {
                timeout(
                    Duration::from_secs(4),
                    observe_wire(&peer, &c, mode, compact, &mut m),
                )
                .await
                .unwrap();
            }
        }
        eprintln!(
            "Z73 relay compact={compact} posts={} reads={} ok={} reject={} cut={} eof={} bytes={} events={} terminal={} early={} wrong={} pending={} extra={} unchecked={}",
            m.posts,
            m.reads,
            m.success,
            m.rejected,
            m.truncated,
            m.eof,
            m.bytes,
            m.events,
            m.terminals,
            m.early,
            m.wrong,
            m.exposed,
            m.extra,
            m.unchecked
        );
        failed += m.wrong + m.exposed + m.extra + m.unchecked;
        if !compact {
            failed += m
                .early
                .abs_diff(samples().iter().filter(|c| c.normal.is_ok()).count());
        }
    }
    assert_eq!(failed, 0);
}
