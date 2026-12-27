//! One real Responses listener and runtime: after rejecting a maintenance
//! attempt, the other area's ordinary request must stream its own history.
use super::*;
use tokio::io::AsyncReadExt;

pub(super) fn request(last: &str) -> Value {
    let mut b = body(last);
    b["system"] = json!("base");
    let history = b["messages"].as_array_mut().unwrap();
    history.insert(1, json!({"role":"system", "content":"middle"}));
    history.push(json!({"role":"system", "content":"tail"}));
    b
}

pub(super) async fn post(h: &Held, last: &'static str) -> TcpStream {
    let (socket, addr) = h.listener.accept().await.unwrap();
    assert!(addr.ip().is_loopback());
    let (socket, b) =
        tokio::task::spawn_blocking(move || read_post(socket.into_std().unwrap(), "responses"))
            .await
            .unwrap();
    let input = b["input"].as_array().unwrap();
    if last == PROMPT {
        assert_eq!(b["instructions"], "base\nmiddle\ntail");
        assert_eq!(input.len(), 3);
        assert!(input[0]["role"] == "user" && input[0]["content"] == PROMPT);
        assert!(input[1]["role"] == "assistant" && input[1]["content"] == "prior");
        assert!(input[2]["role"] == "user" && input[2]["content"] == last);
    } else {
        assert_eq!(last, "hold");
        assert_eq!(b["instructions"], "Follow the developer instructions.");
        assert_eq!(input.len(), 6);
        assert_chat_identity(developer_text(&input[0]), "base\n\n");
        assert_eq!(developer_text(&input[2]), "middle");
        assert_eq!(developer_text(&input[5]), "tail");
        for (i, role, text) in [
            (1, "user", PROMPT),
            (3, "assistant", "prior"),
            (4, "user", last),
        ] {
            assert_eq!(input[i]["role"], role);
            assert_eq!(input[i]["content"][0]["text"], text);
        }
    }
    socket
}

async fn crossed(blank: bool) {
    let h = Held::new(V1Response, true).await;
    let mut wire = Wire {
        slot: &h.slot,
        bytes: vec![],
        before: 0,
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let serve = async {
        let mut socket = post(&h, PROMPT).await;
        let (first, last) = parts(V1Response, if blank { "　" } else { SUMMARY });
        socket.write_all(OK.as_bytes()).unwrap();
        let body = &first.as_bytes()[OK.len()..];
        // Wait for the decoder to acknowledge EF and then EF BB. Two socket
        // writes alone do not prove that the decoder saw two separate chunks.
        for (i, byte) in body[..2].iter().enumerate() {
            socket.write_all(&[*byte]).unwrap();
            assert_eq!(rx.recv().await, Some(i + 1));
        }
        socket.write_all(&body[2..]).unwrap();
        if blank {
            socket.write_all(last.as_bytes()).unwrap();
        }
    };
    let run = crate::providers::SSE_PREFIX.scope(
        tx,
        relay::dispatch(&mut wire, Arc::downgrade(&h.slot), h.owner, request(PROMPT)),
    );
    let ((), handled) = tokio::join!(serve, run);
    assert!(handled && rejection(std::str::from_utf8(&wire.bytes).unwrap()));
    h.check_attempt(
        SummaryStage::Response,
        Some(200),
        Some(if blank {
            ProviderFailure::Upstream
        } else {
            ProviderFailure::Invalid
        }),
    );
    let len = wire.bytes.len();
    assert!(!relay::dispatch(&mut wire, Arc::downgrade(&h.slot), h.owner, request(PROMPT)).await);
    assert_eq!(wire.bytes.len(), len);
    h.no_extra_post().await;
    // Drive the normal reader including protocol failure, rather than
    // assuming that a truncated transport accepts a successful CLI result.
    let q = {
        let mut area = locked(&h.slot);
        let session = area.process.as_ref().unwrap().session;
        let event = json!({"type":"result", "uuid":Uuid::new_v4(), "session_id":session,
            "executionId":h.owner.execution_id,"subtype":"success","is_error":false});
        area.receive(h.owner.generation, Ok(event.clone()));
        area.receive(h.owner.generation, Ok(event));
        let q = area.read_queue(&h.store).unwrap();
        assert!(q.results.is_empty() && q.pending_reports.is_empty());
        if blank {
            assert!(q.paused.as_deref() == Some("failed") && q.items[0]["state"] == "waiting");
            let attempts = q.submissions[0]["attempts"].as_array().unwrap();
            assert!(attempts.len() == 1 && attempts[0]["status"] == "failed");
        } else {
            assert_eq!(area.state.failure, Some(Failure::Protocol));
            assert_eq!(area.state.outcome, Some(TurnOutcome::Unknown));
            assert!(q.paused.as_deref() == Some("unknown") && q.items[0]["state"] == "unknown");
            assert!(q.items[0]["executionId"] == json!(h.owner.execution_id));
        }
        q
    };
    let key = (h.owner.project_id, Area::Parallel);
    let t = fifo::target(&h.r, &h.store, key);
    let other =
        h.r.submit_confirmed(&h.store, fifo::input(&h.store, t, "hold"))
            .await
            .unwrap()
            .execution
            .unwrap();
    let peer = locked(&h.r.registry).slots[&key].clone();
    fifo::saved(&h.store, t, |q| q.items[0]["phase"] == "written");
    let (mut out, mut cli) = tokio::io::duplex(8192);
    let mut peer_run = std::pin::pin!(relay::dispatch(
        &mut out,
        Arc::downgrade(&peer),
        other,
        request("hold")
    ));
    let mut socket =
        tokio::select! {s=post(&h,"hold")=>s, _=&mut peer_run=>panic!("missing ordinary POST")};
    let (text, end) = parts(V1Response, SUMMARY);
    socket.write_all(text.as_bytes()).unwrap();
    let mut seen = vec![];
    while !seen.windows(SUMMARY.len()).any(|p| p == SUMMARY.as_bytes()) {
        let mut buf = [0; 1024];
        let n = tokio::select! {n=cli.read(&mut buf)=>n.unwrap(), _=&mut peer_run=>panic!("missing first delta")};
        assert!(n > 0 && seen.len() < 8192);
        seen.extend_from_slice(&buf[..n]);
    }
    assert_eq!(
        locked(&peer).stream.as_ref().unwrap().trace.requests[0].state,
        RequestState::Open
    );
    socket.write_all(end.as_bytes()).unwrap();
    assert!(peer_run.await);
    h.no_extra_post().await;
    for slot in [&h.slot, &peer] {
        let area = locked(slot);
        let stream = area.stream.as_ref().unwrap();
        assert_eq!(stream.trace.requests.len(), 1);
        assert_eq!(area.flushed[0], 1);
        assert_eq!(stream.summary.is_some(), Arc::ptr_eq(slot, &h.slot));
    }
    assert_eq!(
        locked(&peer).stream.as_ref().unwrap().trace.requests[0].state,
        RequestState::Completed
    );
    assert!(
        h.store
            .session(key.0, Area::Main)
            .unwrap()
            .queue()
            .unwrap()
            .fingerprint()
            .unwrap()
            == q.fingerprint().unwrap()
    );
}

#[tokio::test]
async fn z53_split_prefix_rejected_summary_then_ordinary_peer() {
    for blank in [true, false] {
        tokio::time::timeout(Duration::from_secs(6), crossed(blank))
            .await
            .unwrap();
    }
}
