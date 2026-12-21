//! Pin the last read at the actual input cap. Earlier protocol errors must win
//! even if the same body chunk also contains the first out-of-budget byte.
use super::*;
const LIMIT: usize = 16 * 1024 * 1024;

async fn at_limit(peer: &Peer, suffix: &[u8], split: bool) -> Result<()> {
    let p = OpenaiCompatible;
    let bound = BoundRequest::prepare(
        &peer.store,
        (peer.project, Area::Main),
        ModelRole::Compaction,
        "sample",
    )
    .unwrap();
    let c = cases(p, false).remove(0);
    let mut out = vec![];
    let mut progress = ResponseProgress::default();
    let mut posts = 0;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let source =
        json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":"sample"}]});
    let mut run = Box::pin(RELAY_READ.scope(
        tx,
        bound.relay_checked(
            source,
            &mut out,
            &mut progress,
            || panic!(),
            |event| {
                if matches!(event, RequestSignal::Sending) {
                    posts += 1;
                }
                Ok(())
            },
        ),
    ));
    let mut socket = tokio::select! {s=peer.post(p)=>s, _=&mut run=>panic!("missing POST")};
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/event-stream\r\nConnection: keep-alive\r\n\r\n",
        LIMIT - 1 + suffix.len()
    );
    socket.write_all(header.as_bytes()).await.unwrap();
    let mut prefix = c.bytes;
    prefix.resize(LIMIT - 1, b' ');
    let mut last_read = 0;
    let mut pump = async |part: &[u8], until: usize| {
        let write = socket.write_all(part);
        let observe = async {
            while last_read < until {
                tokio::select! {biased;
                    _=&mut run=>panic!("finished before limit"),
                    event=rx.recv()=>if let RelayRead::Chunk(at)=event.unwrap(){last_read=at;},
                }
            }
            assert_eq!(last_read, until);
        };
        let (sent, ()) = tokio::join!(write, observe);
        sent.unwrap();
    };
    pump(&prefix, LIMIT - 1).await;
    let mut cuts = vec![];
    let result = 'send: {
        for part in suffix.chunks(if split { 1 } else { suffix.len() }) {
            socket.write_all(part).await.unwrap();
            loop {
                tokio::select! {biased;
                    got=&mut run=>break 'send got,
                    event=rx.recv()=>if let RelayRead::Chunk(n)=event.unwrap(){cuts.push(n);break;},
                }
            }
        }
        (&mut run).await
    };
    drop(run);
    while let Ok(RelayRead::Chunk(n)) = rx.try_recv() {
        cuts.push(n);
    }
    assert_eq!(posts, 1);
    assert_eq!(
        cuts[0],
        if split {
            LIMIT
        } else {
            LIMIT - 1 + suffix.len()
        }
    );
    assert_eq!(progress.started(), result.is_ok());
    assert_eq!(progress.headers_complete(), result.is_ok());
    assert_eq!(out.is_empty(), result.is_err());
    if result.is_ok() {
        let wire = std::str::from_utf8(&out).unwrap();
        assert_eq!(wire.matches(TEXT).count(), 1);
        Decoder::verify_summary(wire.split_once("\r\n\r\n").unwrap().1.as_bytes(), TEXT).unwrap();
    }
    eprintln!(
        "Z63 limit split={split} reads={cuts:?} result={:?}",
        result.as_ref().err()
    );
    result.map(|calls| assert!(calls.is_empty()))
}

#[tokio::test]
async fn z63_first_bad_byte_precedes_size_failure_across_splits() {
    let peer = Peer::new(OpenaiCompatible).await;
    let mut missed = 0;
    for (suffix, expected) in [
        (b" ".as_slice(), Ok(())),
        (b" x", Err(Failure::TooLarge)),
        (b"x ", Err(Failure::Upstream)),
    ] {
        for split in [false, true].into_iter().take(suffix.len()) {
            let got = timeout(Duration::from_secs(6), at_limit(&peer, suffix, split))
                .await
                .unwrap();
            missed += usize::from(got != expected);
        }
    }
    assert_eq!(missed, 0);
}
