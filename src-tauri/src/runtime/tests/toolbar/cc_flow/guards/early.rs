//! Loopback provider + a one-byte downstream pipe: the relay cannot finish
//! writing message_stop before the independent reader consumes the first tool.
use super::*;
use crate::providers::{BoundRequest, ModelRole};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

async fn exercise(update: bool, break_tail: bool, consume: bool, reuse: bool) {
    let g = if update {
        let g = Gated::new();
        g.next(2);
        g
    } else {
        Gated::pending("@llsccai-task fixture-gated", true)
    };
    let name = if update {
        task_mcp::UPDATE
    } else {
        task_mcp::CREATE
    };
    let args = if update {
        completion(IDS[0])
    } else {
        proposal("")
    };
    let tool = format!("{}{name}", task_mcp::PREFIX);
    let listener = local(&g.store);
    let prompt = g.frames().pop().unwrap();
    let slot = g.slot();
    let owner = {
        let mut area = locked(&slot);
        area.request = Some(Arc::new(
            BoundRequest::prepare(&g.store, g.key, ModelRole::TaskFlow, &prompt).unwrap(),
        ));
        area.stream.as_ref().unwrap().owner
    };
    let body = json!({"stream":true,"max_tokens":2048,"tools":[{"name":tool,"input_schema":{"type":"object"}}],"messages":[{"role":"user","content":prompt}]});
    let params =
        json!({"name":name,"arguments":args,"_meta":{"claudecode/toolUseId":"toolu_site_0"}});
    let server = thread::spawn(move || {
        let (socket, body) = read_request(&listener);
        assert_eq!(body["tools"][0]["name"], tool);
        upstream(socket, 0, Some((&tool, args)), "");
        listener
    });
    let (mut writer, reader) = tokio::io::duplex(1);
    let weak = Arc::downgrade(&slot);
    let relay =
        async move { crate::runtime::relay::dispatch(&mut writer, weak, owner, body).await };
    let sdk = async {
        let mut reader = BufReader::new(reader);
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).await.unwrap() > 0);
            if line.contains("content_block_stop") {
                break;
            }
        }
        let mut wrong = params.clone();
        wrong["arguments"] = json!({});
        let accepted = {
            let mut area = locked(&slot);
            assert!(area.invoke_task_tool(&wrong).is_err());
            let accepted = consume && area.invoke_task_tool(&params).is_ok();
            if consume {
                assert!(area.invoke_task_tool(&params).is_err());
            }
            accepted
        };
        if !break_tail {
            let mut tail = String::new();
            reader.read_to_string(&mut tail).await.unwrap();
            assert!(tail.contains("message_stop"));
            return (accepted, Some(reader));
        }
        (accepted, None)
    };
    let (sent, (accepted, _reader)) =
        tokio::time::timeout(Duration::from_secs(8), async { tokio::join!(relay, sdk) })
            .await
            .expect("relay barrier timeout");
    let listener = server.join().unwrap();
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    println!(
        "early update={update} break_tail={break_tail} consume={consume} accepted={accepted} http=1 frames={:?}",
        flushed(&g.r, g.key)
    );
    assert!(sent);
    assert_eq!(accepted, consume);
    assert!(locked(&slot).invoke_task_tool(&params).is_err());
    assert_eq!(g.q().items[0]["flowDone"], 0);
    if reuse {
        use crate::providers::RequestSignal;
        assert!(accepted);
        let mut area = locked(&slot);
        let stream = area.stream.as_mut().unwrap();
        let second = Uuid::new_v4();
        stream.observe_request(owner, second, None, false, RequestSignal::Sending);
        let same = Call {
            id: "toolu_site_0".into(),
            name: format!("{}{name}", task_mcp::PREFIX),
            arguments: params["arguments"].clone(),
        };
        assert!(stream.grant_tasks(second, &[same]).is_err());
        assert!(area.invoke_task_tool(&params).is_err());
        drop(area);
        g.finish("success");
        assert_eq!(g.q().items[0]["state"], "unknown");
        assert_eq!(g.q().items[0]["flowDone"], 0);
        assert!(locked(&slot).flow_ticket.is_none());
    } else if break_tail {
        let mut area = locked(&slot);
        assert!(area.stream.as_ref().unwrap().transport_lost);
        area.fail(Failure::Protocol);
        drop(area);
        assert_eq!(g.q().items[0]["state"], "unknown");
        assert!(locked(&slot).flow_ticket.is_none());
    } else {
        g.finish("success");
        assert_eq!(g.q().items[0]["flowDone"], usize::from(update));
        assert!(g.q().items[0]["plan"].is_object());
    }
    assert!(g.q().results.is_empty());
    assert_eq!(g.frames().len(), 1 + usize::from(update));
    g.r.shutdown();
}
#[test]
fn z08_reused_task_id_and_foreign_grants_are_denied() {
    use crate::providers::{Answer, RequestSignal};
    let g = Gated::pending("@llsccai-task fixture-gated", true);
    let slot = g.slot();
    let mut area = locked(&slot);
    let answer = Answer {
        calls: vec![Call {
            id: "shared-id".into(),
            name: format!("{}{}", task_mcp::PREFIX, task_mcp::CREATE),
            arguments: proposal(""),
        }],
        ..Answer::default()
    };
    let params = json!({"name":task_mcp::CREATE,"arguments":proposal(""),"_meta":{"claudecode/toolUseId":"shared-id"}});
    let first = Uuid::new_v4();
    let s = area.stream.as_mut().unwrap();
    for (parent, compact) in [(Some("parent"), false), (None, true)] {
        let r = Uuid::new_v4();
        s.observe_request(s.owner, r, parent, compact, RequestSignal::Sending);
        assert!(s.grant_tasks(r, &answer.calls).is_err());
        assert!(s.task_calls.is_empty());
    }
    s.observe_request(s.owner, first, None, false, RequestSignal::Sending);
    s.grant_tasks(first, &answer.calls).unwrap();
    s.observe_request(
        s.owner,
        first,
        None,
        false,
        RequestSignal::Completed(&answer),
    );
    let mut wrong = params.clone();
    let generation = area.state.generation;
    area.state.generation += 1;
    assert!(area.invoke_task_tool(&params).is_err());
    area.state.generation = generation;
    wrong["_meta"]["claudecode/toolUseId"] = json!(42);
    assert!(area.invoke_task_tool(&wrong).is_err());
    assert!(area.invoke_task_tool(&params).is_ok());
    let s = area.stream.as_mut().unwrap();
    s.finish_delivery(first, true);
    assert!(s.task_calls.is_empty());
    let second = Uuid::new_v4();
    s.observe_request(s.owner, second, None, false, RequestSignal::Sending);
    assert!(s.grant_tasks(second, &answer.calls).is_err());
    assert!(s.flow_review);
    assert!(area.invoke_task_tool(&params).is_err());
    drop(area);
    g.finish("success");
    assert_eq!(g.q().items[0]["state"], "unknown");
    assert!(g.q().results.is_empty());
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

/// A definite stop-reason contradiction is not network loss. Even an SDK
/// success after the rejection must not promote the visible progress message.
#[tokio::test]
async fn z08_malformed_stop_once_and_prior_effect_needs_review() {
    use crate::runtime::tests::streaming::event;
    use std::io::Write;
    for effect in [false, true] {
        let g = Gated::pending("hold", false);
        let slot = g.slot();
        let listener = local(&g.store);
        let prompt = g.frames().pop().unwrap();
        let owner = {
            let mut area = locked(&slot);
            area.request = Some(Arc::new(
                BoundRequest::prepare(&g.store, g.key, ModelRole::Normal, &prompt).unwrap(),
            ));
            let stream = area.stream.as_mut().unwrap();
            stream.flow_effect = effect;
            stream.owner
        };
        let body =
            json!({"stream":true,"max_tokens":2048,"messages":[{"role":"user","content":prompt}]});
        let server = thread::spawn(move || {
            let (mut socket, _) = read_request(&listener);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
            for e in [
                json!({"type":"message_start","message":{"id":"bad-stop"}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":"progress"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
                json!({"type":"message_stop"}),
            ] {
                event(&mut socket, e);
            }
            listener
        });
        let (mut writer, mut reader) = tokio::io::duplex(8192);
        let counts = flushed(&g.r, g.key);
        let before = g.q().version;
        let sent = tokio::time::timeout(
            Duration::from_secs(8),
            crate::runtime::relay::dispatch(&mut writer, Arc::downgrade(&slot), owner, body),
        )
        .await
        .unwrap();
        assert!(sent);
        drop(writer);
        let mut response = String::new();
        reader.read_to_string(&mut response).await.unwrap();
        assert!(!response.contains("end_turn"));
        let listener = server.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        g.finish("success");
        let q = g.q();
        let packets = g.r.observe(owner).unwrap().0;
        assert_eq!(
            packets
                .iter()
                .filter(
                    |p| matches!(&p.event,Output::RelayIssue{code} if code=="ZC_TOOL_ARGUMENTS")
                )
                .count(),
            1
        );
        assert!(
            !packets
                .iter()
                .any(|p| matches!(p.event, Output::FinalParts { .. } | Output::Tool { .. }))
        );
        assert_eq!(q.version, before + 1);
        assert_eq!(flushed(&g.r, g.key), counts);
        println!(
            "bad stop effect={effect} frames={counts:?} delta=0 http=1 tools=0 issues=1 version_delta=1 pause={:?}",
            q.paused
        );
        if effect {
            assert_eq!(
                q.items.first().map(|i| &i["state"]),
                Some(&json!("unknown"))
            );
            assert!(q.results.is_empty());
        } else {
            assert_eq!(q.results[0]["status"], "failed");
        }
        g.r.shutdown();
    }
}

#[tokio::test]
async fn z10_early_callback_and_reused_id() {
    exercise(true, false, true, true).await;
}

#[tokio::test]
async fn z08_early_creation() {
    exercise(false, false, true, false).await;
}
#[tokio::test]
async fn z08_early_step() {
    exercise(true, false, true, false).await;
}
#[tokio::test]
async fn z08_early_disconnect() {
    for consume in [false, true] {
        exercise(true, true, consume, false).await;
    }
}
