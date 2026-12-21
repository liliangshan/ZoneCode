//! Hold a verified summary at its first byte while the other area's ordinary
//! turn streams. The two requests use the same local provider listener.
use super::*;
use tokio::io::AsyncReadExt;

async fn peer(h: &Held, padded: bool) {
    let key = (h.owner.project_id, Area::Parallel);
    let t = fifo::target(&h.r, &h.store, key);
    let other =
        h.r.submit_confirmed(&h.store, fifo::input(&h.store, t, "hold"))
            .await
            .unwrap()
            .execution
            .unwrap();
    let slot = locked(&h.r.registry).slots[&key].clone();
    fifo::saved(&h.store, t, |q| q.items[0]["phase"] == "written");
    assert_eq!(
        locked(&slot).request.as_ref().unwrap().identity().2,
        ModelRole::Normal
    );
    let mut request = body("hold");
    if padded {
        request = crossed::request("hold");
        let rows = request["messages"].as_array_mut().unwrap();
        let slot = json!({"role":"system","content":[]});
        rows.insert(0, slot.clone());
        rows.insert(3, slot.clone());
        rows.push(slot);
    }
    let (mut downstream, mut client) = tokio::io::duplex(8192);
    let mut run = Box::pin(relay::dispatch(
        &mut downstream,
        Arc::downgrade(&slot),
        other,
        request,
    ));
    let mut socket = tokio::select! {
        s=async { if padded { crossed::post(h, "hold").await } else { h.upstream().await } }=>s,
        _=&mut run=>panic!("no peer POST"),
    };
    let (text, terminal) = parts(h.protocol, SUMMARY);
    socket.write_all(text.as_bytes()).unwrap();
    let mut bytes = Vec::new();
    while occurrences(&bytes, SUMMARY.as_bytes()) == 0 {
        let mut buf = [0; 1024];
        let n = tokio::select! {
            n=client.read(&mut buf)=>n.unwrap(),
            _=&mut run=>panic!("ordinary relay did not stream"),
        };
        assert!(n > 0 && bytes.len() < 8192);
        bytes.extend_from_slice(&buf[..n]);
    }
    assert!(bytes.starts_with(HEADER));
    assert_eq!(
        locked(&slot).stream.as_ref().unwrap().trace.requests[0].state,
        RequestState::Open
    );
    h.check_attempt(SummaryStage::Delivery, Some(200), None);
    socket.write_all(terminal.as_bytes()).unwrap();
    assert!(run.await);
    drop(downstream);
    client.read_to_end(&mut bytes).await.unwrap();
    assert_eq!(occurrences(&bytes, b"HTTP/1.1"), 1);
    assert_eq!(occurrences(&bytes, SUMMARY.as_bytes()), 1);
    assert_eq!(occurrences(&bytes, b"\"type\":\"message_stop\""), 1);
    let area = locked(&slot);
    assert_eq!(area.flushed[0], 1);
    let stream = area.stream.as_ref().unwrap();
    assert!(stream.summary.is_none() && stream.relay_issue.is_none());
    assert_eq!(stream.trace.requests[0].state, RequestState::Completed);
}

#[tokio::test]
async fn z65_other_area_streams_during_held_first_write() {
    for p in PROTOCOLS {
        let h = Held::new(p, true).await;
        let gate = Gate::default();
        let mut script = Script::new(&h.slot, &gate, 0, Action::Cancel);
        timeout(
            LIMIT,
            drive(&h, &mut script, &gate, Action::Cancel, async || {
                peer(&h, false).await
            }),
        )
        .await
        .unwrap();
        assert!(valid(&script));
        h.check_attempt(
            SummaryStage::Delivery,
            Some(200),
            Some(ProviderFailure::Cancelled),
        );
        let q = h.terminal(Some(boundary()));
        assert!(q.results.is_empty() && q.pending_reports.is_empty());
        assert!(q.paused.as_deref() == Some("failed") && q.items[0]["state"] == "waiting");
        let attempts = q.submissions[0]["attempts"].as_array().unwrap();
        assert!(attempts.len() == 1 && attempts[0]["status"] == "failed");
        assert_eq!(locked(&h.slot).flushed[0], 1);
        h.no_extra_post().await;
        eprintln!("Z65 peer {p:?} pending=1 first_delta_before_end=1 posts=1+1 attempts=1 extra=0");
    }
}

#[tokio::test]
async fn z65_error_itself_can_wait_without_restarting_the_response() {
    for at in [0, 9, HEADER.len(), HEADER.len() + 12] {
        let h = Held::new(Anthropic, false).await;
        let gate = Gate::default();
        let mut script = Script::new(&h.slot, &gate, at, Action::Cancel);
        timeout(
            LIMIT,
            drive(&h, &mut script, &gate, Action::Cancel, async || {
                gate.error_wait.store(true, SeqCst);
            }),
        )
        .await
        .unwrap();
        assert!(valid(&script));
        let partial = (1..HEADER.len()).contains(&at);
        assert_eq!(gate.resume.load(SeqCst), !partial);
        if !partial {
            assert!(script.pending >= 2);
        }
        h.check_attempt(
            SummaryStage::Delivery,
            Some(200),
            Some(ProviderFailure::Cancelled),
        );
        h.no_extra_post().await;
        eprintln!(
            "Z65 error-wait at={at} resumed={} accepted={} errors={}",
            !partial,
            script.wire.bytes.len(),
            occurrences(&script.wire.bytes, b"invalid_request_error")
        );
    }
}

#[tokio::test]
async fn z65_converted_short_writes_and_late_header_boundary() {
    for p in [OpenaiCompatible, V1Response] {
        for (at, action) in [
            (0, Action::Zero),
            (9, Action::Cancel),
            (HEADER.len() - 1, Action::ReadEof),
            (HEADER.len(), Action::Cancel),
            (HEADER.len() + 12, Action::Broken),
            (HEADER.len() + 12, Action::Resume),
        ] {
            assert!(check(p, at, action).await);
        }
    }
}

#[tokio::test]
async fn z65_last_byte_and_early_boundary_are_not_interchangeable() {
    let (first, last) = parts(Anthropic, SUMMARY);
    let payload = first
        .strip_prefix(OK)
        .unwrap()
        .strip_prefix('\u{feff}')
        .unwrap()
        .to_owned()
        + &last;
    let last_byte = HEADER.len() + payload.len() - 1;
    assert!(check(Anthropic, last_byte, Action::Cancel).await);
    for fresh in [false, true] {
        let h = Held::new(Anthropic, false).await;
        let gate = Gate::default();
        let mut script = Script::new(&h.slot, &gate, last_byte, Action::Resume);
        timeout(
            LIMIT,
            drive(&h, &mut script, &gate, Action::Resume, async || {
                let mut area = locked(&h.slot);
                let mut marker = boundary();
                marker["session_id"] = json!(area.process.as_ref().unwrap().session);
                marker["executionId"] = json!(h.owner.execution_id);
                area.apply(&marker).unwrap();
                assert!(
                    !area
                        .stream
                        .as_ref()
                        .unwrap()
                        .events
                        .iter()
                        .any(|p| matches!(p.event, Output::Compacted { .. }))
                );
            }),
        )
        .await
        .unwrap();
        assert!(valid(&script));
        assert_eq!(script.wire.bytes.len(), last_byte + 1);
        assert!(&script.wire.bytes[HEADER.len()..] == payload.as_bytes());
        let q = h.terminal(fresh.then(boundary));
        assert_eq!(q.results.len(), 1);
        assert_eq!(
            q.results[0]["status"],
            if fresh { "succeeded" } else { "failed" }
        );
        assert_eq!(locked(&h.slot).state.context_tokens == Some(1200), fresh);
        h.no_extra_post().await;
        eprintln!(
            "Z65 last at={last_byte} written={} fresh={fresh} success={fresh}",
            script.wire.bytes.len()
        );
    }
}

// The same complete entity in each run. Confirm each split at the read callback,
// and hold EOF after the marker so a premature success cannot hide in a TCP merge.
async fn split_with_peer(protocol: Protocol, split: bool, action: Action, joint: bool) {
    use crate::providers::{RELAY_READ, RelayRead};
    let h = Held::new(protocol, true).await;
    let gate = Gate::default();
    let at = if action == Action::Cancel { 0 } else { 9 };
    let mut script = Script::new(&h.slot, &gate, at, action);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (first, last) = parts(h.protocol, SUMMARY);
    let prefix = first.strip_prefix(OK).unwrap();
    // Bind a real completion to the visible message after the reasoning item.
    // Keep the unlocated delta and the native path's exact same summary.
    let last = if joint && protocol == V1Response {
        let done = json!({"type":"response.output_text.done","item_id":"m","output_index":1,"content_index":0,"text":SUMMARY});
        let terminal = json!({"type":"response.completed","response":{"status":"completed","output":[
            {"type":"reasoning","id":"r","summary":[]},
            {"type":"message","id":"m","content":[{"type":"output_text","text":SUMMARY}]}]}});
        format!("data: {done}\r\n\r\ndata: {terminal}\r\n\r\n")
    } else {
        last
    };
    let entity = format!("{prefix}{last}: end\r\n\r\n");
    let marker = prefix.len() + last.len();
    let cuts = if split && joint {
        vec![
            1,
            prefix.len() - 1,
            prefix.len(),
            marker - 1,
            marker,
            entity.len() - 1,
            entity.len(),
        ]
    } else if split {
        vec![1, prefix.len(), marker - 1, marker, entity.len()]
    } else {
        vec![entity.len()]
    };
    let mut run = Box::pin(RELAY_READ.scope(
        tx,
        relay::dispatch(&mut script, Arc::downgrade(&h.slot), h.owner, body(PROMPT)),
    ));
    let mut socket = tokio::select! { s=h.upstream()=>s, _=&mut run=>panic!("no POST") };
    socket.write_all(OK.as_bytes()).unwrap();
    let mut start = 0;
    let mut terminal = false;
    for end in cuts {
        socket.write_all(&entity.as_bytes()[start..end]).unwrap();
        let mut read = start;
        while read < end || (end >= marker && !terminal) {
            tokio::select! {
                _=&mut run=>panic!("finished before HTTP end"),
                ()=gate.paused.notified()=>panic!("delivery before HTTP end"),
                event=rx.recv()=>match event.unwrap() {
                    RelayRead::Chunk(n)=>{assert!(n > read && n <= end); read=n;},
                    RelayRead::Terminal(n)=>{assert!(n >= marker); terminal=true;},
                    RelayRead::End(_)=>panic!("unexpected end"),
                }
            }
        }
        start = end;
    }
    // Before EOF the gate cannot be reached. Script::poll_write checks the
    // accepted prefix and zero early bytes before notifying this waiter.
    h.check_attempt(SummaryStage::Response, Some(200), None);
    drop(socket);
    tokio::select! { ()=gate.paused.notified()=>(), _=&mut run=>panic!("first write not held") }
    assert!(
        std::iter::from_fn(|| rx.try_recv().ok())
            .any(|e| matches!(e, RelayRead::End(n) if n == entity.len()))
    );
    peer(&h, protocol == V1Response).await;
    if action == Action::Cancel {
        cancel(&h);
    }
    gate.release();
    assert!(run.await);
    assert!(valid(&script));
    let (stage, failure) = if action == Action::Cancel {
        (SummaryStage::Delivery, Some(ProviderFailure::Cancelled))
    } else {
        (SummaryStage::Boundary, None)
    };
    h.check_attempt(stage, Some(200), failure);
    let written = script.wire.bytes.len();
    assert!(!relay::dispatch(&mut script, Arc::downgrade(&h.slot), h.owner, body(PROMPT)).await);
    assert_eq!(script.wire.bytes.len(), written);
    assert_eq!(locked(&h.slot).flushed[0], 1);
    h.no_extra_post().await;
    if joint {
        // A cancelled trace is never Completed: Wire.before then counts the
        // entire 422, not a successful prefix. Check the actual gate separately.
        if action == Action::Cancel {
            assert_eq!(script.wire.before, written);
            assert!(script.wire.bytes.starts_with(b"HTTP/1.1 422 "));
            assert_eq!(occurrences(&script.wire.bytes, HEADER), 0);
        } else {
            assert_eq!(script.wire.before, 0);
        }
        assert_eq!(
            occurrences(&script.wire.bytes, SUMMARY.as_bytes()),
            usize::from(action == Action::Resume)
        );
        eprintln!(
            "Z77 summary {protocol:?} split={split} {action:?} at={at} bytes={written} early=0 posts=1+1 peer_first=1 replay=0"
        );
    } else {
        eprintln!(
            "Z69 split={split} {action:?} at={at} size={} early=0 posts=1+1 peer_first=1",
            entity.len()
        );
    }
}

#[tokio::test]
async fn z77_native_and_located_summary_share_delivery_and_peer_boundaries() {
    for protocol in [Anthropic, V1Response] {
        for split in [false, true] {
            for action in [Action::Cancel, Action::Resume] {
                timeout(LIMIT, split_with_peer(protocol, split, action, true))
                    .await
                    .unwrap();
            }
        }
    }
}

#[tokio::test]
async fn z69_split_trailer_first_write_and_padded_peer() {
    for split in [false, true] {
        for action in [Action::Cancel, Action::Resume] {
            timeout(LIMIT, split_with_peer(V1Response, split, action, false))
                .await
                .unwrap();
        }
    }
}
