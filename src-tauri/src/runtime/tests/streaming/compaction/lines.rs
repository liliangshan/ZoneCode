//! Exercise the final error writer too. Its leading blank line must not
//! accidentally complete a truncated native terminal (or another open event).
use super::*;
use crate::providers::{RELAY_READ, RelayRead};

#[derive(Debug, Clone, Copy)]
enum End {
    Cancel,
    Invalid,
    Eof,
    Complete,
}

async fn exchange(compact: bool, end: End) -> bool {
    let h = Held::new(Anthropic, true).await;
    let (slot, owner, source) = if compact {
        (h.slot.clone(), h.owner, body(PROMPT))
    } else {
        let key = (h.owner.project_id, Area::Parallel);
        let t = fifo::target(&h.r, &h.store, key);
        let other =
            h.r.submit_confirmed(&h.store, fifo::input(&h.store, t, "hold"))
                .await
                .unwrap()
                .execution
                .unwrap();
        fifo::saved(&h.store, t, |q| q.items[0]["phase"] == "written");
        (
            locked(&h.r.registry).slots[&key].clone(),
            other,
            body("hold"),
        )
    };
    let mut wire = Wire {
        slot: &slot,
        bytes: vec![],
        before: 0,
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut run = Box::pin(RELAY_READ.scope(
        tx,
        relay::dispatch(&mut wire, Arc::downgrade(&slot), owner, source.clone()),
    ));
    let mut socket = tokio::select! {s=h.upstream()=>s,_=&mut run=>panic!("missing POST")};
    let (first, last) = parts(Anthropic, SUMMARY);
    let full = first.strip_prefix(OK).unwrap().to_owned() + &last;
    let prefix = &full[..full.len() - 1];
    assert!(prefix.ends_with('\r'));
    let packet = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/event-stream\r\n\r\n{:x}\r\n{prefix}\r\n",
        prefix.len()
    );
    socket.write_all(packet.as_bytes()).unwrap();
    loop {
        tokio::select! {biased;
            _=&mut run=>panic!("decided before LF or EOF"),
            event=rx.recv()=>match event.unwrap(){
                RelayRead::Chunk(n) if n==prefix.len()=>break,
                RelayRead::Chunk(_)=>(),
                _=>panic!("premature terminal"),
            }
        }
    }
    let expected = match end {
        End::Cancel => {
            locked(&slot)
                .stream
                .as_ref()
                .unwrap()
                .cancel
                .send(true)
                .unwrap();
            Some(ProviderFailure::Cancelled)
        }
        End::Invalid => {
            socket.write_all(b"3\r\nx\n\n\r\n0\r\n\r\n").unwrap();
            Some(ProviderFailure::Upstream)
        }
        End::Eof => {
            socket.write_all(b"0\r\n\r\n").unwrap();
            Some(ProviderFailure::Invalid)
        }
        End::Complete => {
            socket.write_all(b"1\r\n\n\r\n0\r\n\r\n").unwrap();
            None
        }
    };
    assert!(run.await);
    let len = wire.bytes.len();
    assert!(!relay::dispatch(&mut wire, Arc::downgrade(&slot), owner, source).await);
    assert_eq!(wire.bytes.len(), len);
    h.no_extra_post().await;
    let reply = std::str::from_utf8(&wire.bytes).unwrap();
    let (header, body) = reply.split_once("\r\n\r\n").unwrap();
    let success = header.starts_with("HTTP/1.1 200 ");
    let stops = body
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split("\n\n")
        .filter(|e| e.contains("\"type\":\"message_stop\""))
        .count();
    let errors = body.matches("invalid_request_error").count();
    let count = reply.matches("HTTP/1.1").count();
    let first = if success {
        body.split("\n\nevent: error").next().unwrap().len() + header.len() + 4
    } else {
        0
    };
    eprintln!(
        "Z73 dispatch compact={compact} end={end:?} status={count} success_bytes={first} stop={stops} errors={errors} posts=1"
    );
    let area = locked(&slot);
    let stream = area.stream.as_ref().unwrap();
    assert_eq!(area.flushed[0], 1);
    assert_eq!(stream.trace.requests.len(), 1);
    assert!(area.request.is_none() && area.continuation.is_none());
    let verified = stream.trace.requests[0].state == RequestState::Completed;
    let stage = stream.summary.as_ref().map(|a| (a.stage, a.failure));
    drop(area);
    let expected_stage = if expected.is_none() {
        SummaryStage::Boundary
    } else {
        SummaryStage::Response
    };
    if stage != compact.then_some((expected_stage, expected))
        || verified != expected.is_none()
        || count != 1
        || stops != usize::from(expected.is_none())
        || errors != usize::from(expected.is_some())
    {
        return false;
    }
    if let Some(reason) = expected {
        let code = match reason {
            ProviderFailure::Cancelled => "ZC_CANCELLED",
            ProviderFailure::Invalid => "ZC_INVALID_RESPONSE",
            _ => "ZC_UPSTREAM",
        };
        if body.matches(code).count() != 1 {
            return false;
        }
        if compact {
            return rejection(reply) && first == 0;
        }
        success
            && body.matches("event: error").count() == 1
            && body.matches(SUMMARY).count() == 1
            && !body.contains("message_stop")
    } else {
        success
            && body.as_bytes() == full.trim_start_matches('\u{feff}').as_bytes()
            && body.matches(SUMMARY).count() == 1
            && (wire.before == 0) == compact
    }
}

#[tokio::test]
async fn z73_cancel_eof_and_error_never_close_an_unverified_event() {
    let mut wrong = 0;
    for compact in [false, true] {
        for end in [End::Cancel, End::Invalid, End::Eof, End::Complete] {
            wrong += usize::from(
                !tokio::time::timeout(Duration::from_secs(6), exchange(compact, end))
                    .await
                    .unwrap(),
            );
        }
    }
    assert_eq!(wrong, 0);
}
