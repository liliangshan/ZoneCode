//! A real, already written compaction owns one POST even while its HTTP trailer is pending.
use super::*;
use crate::providers::{RELAY_READ, RelayRead};
use tokio::io::AsyncWriteExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Cancel,
    Error,
    Complete,
    OverLimit,
}

async fn dispatch(p: Protocol, end: End) -> bool {
    let h = Held::new(p, end != End::Complete).await;
    let mut wire = Wire {
        slot: &h.slot,
        bytes: vec![],
        before: 0,
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (first, last) = parts(p, SUMMARY);
    let prefix = first.strip_prefix(OK).unwrap().to_owned() + &last;
    let (read, early, handled) = tokio::time::timeout(Duration::from_secs(6),async {
        let mut run = Box::pin(RELAY_READ.scope(tx,relay::dispatch(&mut wire,Arc::downgrade(&h.slot), h.owner, body(PROMPT))));
        let post = tokio::select! {
            s=h.upstream()=>s,
            _=&mut run=>panic!("missing upstream"),
        };
        post.set_nonblocking(true).unwrap();
        let mut peer=tokio::net::TcpStream::from_std(post).unwrap();
        let header=format!("HTTP/1.1 200 OK\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked\r\nContent-Type: text/event-stream\r\n\r\n{:x}\r\n{prefix}\r\n",prefix.len());
        peer.write_all(header.as_bytes()).await.unwrap();
        let mut read=0;
        loop {
            tokio::select! {biased;
                handled=&mut run=>{
                    while let Ok(ev)=rx.try_recv() {if let RelayRead::Chunk(n)=ev {read=n;}}
                    return (read,true,handled);
                }
                ev=rx.recv()=>match ev.unwrap() {
                    RelayRead::Chunk(n)=>read=n,
                    RelayRead::Terminal(n)=>{assert_eq!(n,prefix.len());break;},
                    RelayRead::End(_)=>panic!("unterminated HTTP entity"),
                }
            }
        }
        assert_eq!(read,prefix.len());
        h.check_attempt(SummaryStage::Response,Some(200),None);
        assert_eq!(locked(&h.slot).stream.as_ref().unwrap().trace.requests[0].state,RequestState::Open);
        let send=async {
            match end {
                End::Cancel=>locked(&h.slot).stream.as_ref().unwrap().cancel.send(true).unwrap(),
                End::Complete=>peer.write_all(b"7\r\n: ok\n\n \r\n0\r\n\r\n").await.unwrap(),
                End::Error=>peer.write_all(b"6\r\ndata: \r\n").await.unwrap(),
                End::OverLimit=>{
                    let n=16*1024*1024+1-prefix.len();
                    peer.write_all(format!("{n:x}\r\n").as_bytes()).await.unwrap();
                    let spaces=[b' ';16384];
                    let mut left=n;
                    while left>0 {
                        let count=left.min(spaces.len());
                        if peer.write_all(&spaces[..count]).await.is_err(){break;}
                        left-=count;
                    }
                }
            }
        };
        let (_,handled)=tokio::join!(send,&mut run);
        while let Ok(ev)=rx.try_recv() {if let RelayRead::Chunk(n)=ev {read=n;}}
        (read,false,handled)
    }).await.expect("relay must not wait for TCP close");
    assert!(handled && read >= prefix.len());
    let len = wire.bytes.len();
    assert!(!relay::dispatch(&mut wire, Arc::downgrade(&h.slot), h.owner, body(PROMPT)).await);
    assert_eq!(wire.bytes.len(), len);
    h.no_extra_post().await;
    let text = std::str::from_utf8(&wire.bytes).unwrap();
    let success = text.starts_with("HTTP/1.1 200 ");
    eprintln!("Z63 dispatch {p:?} {end:?} early={early} read={read} success={success} posts=1");
    if early {
        return false;
    }
    let expected = match end {
        End::Complete => None,
        End::Cancel => Some(ProviderFailure::Cancelled),
        End::Error => Some(ProviderFailure::Upstream),
        End::OverLimit => Some(ProviderFailure::TooLarge),
    };
    if let Some(failure) = expected {
        assert!(rejection(text) && !success);
        h.check_attempt(SummaryStage::Response, Some(200), Some(failure));
    } else {
        h.check_attempt(SummaryStage::Boundary, Some(200), None);
        assert!(success && wire.before == 0);
        assert_eq!(text.matches(SUMMARY).count(), 1);
        assert_eq!(text.matches("\"type\":\"message_stop\"").count(), 1);
    }
    if end == End::OverLimit {
        assert_eq!(read, 16 * 1024 * 1024 + 1);
    }
    let area = locked(&h.slot);
    let stream = area.stream.as_ref().unwrap();
    assert_eq!(stream.trace.requests.len(), 1);
    assert_eq!(
        stream.trace.requests[0].state == RequestState::Completed,
        success
    );
    assert_eq!(area.flushed[0], 1);
    assert!(area.request.is_none() && area.continuation.is_none());
    true
}

#[tokio::test]
async fn z63_terminal_before_cancel_or_tail_keeps_one_claim() {
    let mut missed = 0;
    for p in PROTOCOLS {
        for end in [End::Complete, End::Cancel, End::Error] {
            missed += usize::from(!dispatch(p, end).await);
        }
    }
    assert_eq!(missed, 0);
}

#[tokio::test]
async fn z63_post_terminal_bytes_count_toward_the_upstream_limit() {
    assert!(dispatch(Anthropic, End::OverLimit).await);
}
