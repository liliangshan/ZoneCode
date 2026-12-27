//! Exercise real queue bindings and dispatch. Only the CLI input and the upstream are synthetic.
use super::*;
use crate::providers::{Failure as ProviderFailure, ModelRole};
use crate::runtime::presentation::{Origin, State as RequestState};
use crate::runtime::relay::{SummaryAttempt, SummaryStage};
use crate::storage::PolicyChange;
use Protocol::*;
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

const PROTOCOLS: [Protocol; 3] = [Anthropic, OpenaiCompatible, V1Response];
const SUMMARY: &str = "fixture-摘要";
const PROMPT: &str = "CRITICAL: Respond with TEXT ONLY. Do NOT call any tools. <summary>";
const OK: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";

fn body(prompt: &str) -> Value {
    json!({"stream":true,"max_tokens":256,"tools":[{"name":"Read","input_schema":{"type":"object"}}],
        "messages":[{"role":"user","content":PROMPT},{"role":"assistant","content":"prior"},{"role":"user","content":prompt}]})
}

fn parts(protocol: Protocol, text: &str) -> (String, String) {
    let data = |v: Value| format!("data: {v}\r\n\r\n");
    let (first, last) = match protocol {
        Anthropic => (
            data(json!({"type":"message_start","message":{"id":"native","content":[]}}))
                + &data(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                )
                + &data(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
                ),
            data(json!({"type":"content_block_stop","index":0}))
                + &data(json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}}))
                + &data(json!({"type":"message_stop"})),
        ),
        OpenaiCompatible => (
            data(json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]})),
            data(json!({"choices":[],"usage":{"completion_tokens":3}})) + "data: [DONE]\r\n\r\n",
        ),
        V1Response => (
            data(json!({"type":"response.output_text.delta","delta":text})),
            data(
                json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":text}]}]}}),
            ),
        ),
    };
    (format!("{OK}\u{feff}{first}"), last)
}

// Observe actual socket writes, not just the value of the relay's `started` flag.
struct Wire<'a> {
    slot: &'a Mutex<Instance>,
    bytes: Vec<u8>,
    before: usize,
}
impl AsyncRead for Wire<'_> {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Poll::Pending
    }
}
impl AsyncWrite for Wire<'_> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let complete = locked(self.slot)
            .stream
            .as_ref()
            .unwrap()
            .trace
            .requests
            .last()
            .is_some_and(|r| r.state == RequestState::Completed);
        if !complete {
            self.before += bytes.len();
        }
        self.bytes.extend_from_slice(bytes);
        Poll::Ready(Ok(bytes.len()))
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

type AreaSlot = Arc<Mutex<Instance>>;
struct Held {
    r: Runtimes,
    store: Store,
    slot: AreaSlot,
    owner: Execution,
    listener: tokio::net::TcpListener,
    protocol: Protocol,
    _tmp: tempfile::TempDir,
}
impl Drop for Held {
    fn drop(&mut self) {
        self.r.shutdown();
    }
}

impl Held {
    async fn new(protocol: Protocol, auto: bool) -> Self {
        Self::open(protocol, auto, None).await
    }

    async fn open(protocol: Protocol, auto: bool, listener_command: Option<&mut Command>) -> Self {
        let (tmp, store, [project, _], _) = setup();
        let key = (project.project_id, Area::Main);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let row = store.provider_rows().unwrap().remove(0);
        store
            .write_provider(
                ProviderEdit {
                    id: row.id,
                    name: row.name,
                    models: row.models,
                    protocol,
                    base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                    enabled: Some(true),
                    revision: Some(row.revision),
                },
                false,
                None,
            )
            .unwrap();
        store
            .change_policy(key.0, key.1, PolicyChange::AutoCompact(true))
            .unwrap();
        let r = controlled(fixture, 5);
        r.open(&store, &store.recover_open().unwrap(), key.0);
        let target = fifo::target(&r, &store, key);
        fs::write(profile(&store, key).join("hold-compact"), []).unwrap();
        let slot = locked(&r.registry).slots[&key].clone();
        let mut unused = Command::new("unused");
        let relay = relay::Relay::start(
            listener_command.unwrap_or(&mut unused),
            &slot,
            target.generation,
        )
        .unwrap();
        locked(&slot).relay = Some(relay);
        // A tool definition was shown before. The summary will not contain it.
        let program = environment::Program::fixture(tmp.path());
        let external =
            crate::runtime::external_mcp::External::new(Arc::default(), r.manager.clone(), program);
        external
            .found
            .lock()
            .unwrap()
            .insert("tool".into(), "saved".into());
        locked(&slot).external = Some(external);
        if auto {
            locked(&slot).state.context_tokens = Some(1_000_000);
        }
        let receipt = r
            .submit_confirmed(
                &store,
                fifo::input(&store, target, if auto { "next" } else { "/compact" }),
            )
            .await
            .unwrap();
        let owner = receipt.execution.unwrap();
        until(&r, owner, |e| matches!(e, Output::Compacting)).await;
        let shown = locked(&slot).external.as_ref().unwrap().found.clone();
        assert!(shown.lock().unwrap().is_empty());
        let q = fifo::saved(&store, target, |q| q.items[0]["phase"] == "written");
        assert_eq!(q.items[0]["autoCompacting"] == true, auto);
        assert_eq!(q.items[0]["directOnly"] == true, !auto);
        assert_eq!(q.items[0]["executionId"], json!(owner.execution_id));
        assert_eq!(locked(&slot).flushed[0], 1);
        assert_eq!(
            locked(&slot).request.as_ref().unwrap().identity().2,
            ModelRole::Compaction
        );
        Self {
            r,
            store,
            slot,
            owner,
            listener,
            protocol,
            _tmp: tmp,
        }
    }

    fn terminal(&self, boundary: Option<Value>) -> Queue {
        let mut area = locked(&self.slot);
        let session = area.process.as_ref().unwrap().session;
        if let Some(mut event) = boundary {
            event["session_id"] = json!(session);
            event["executionId"] = json!(self.owner.execution_id);
            area.apply(&event).unwrap();
        }
        let result = json!({"type":"result","uuid":Uuid::new_v4(),"executionId":self.owner.execution_id,"session_id":session,"subtype":"success","is_error":false});
        area.apply(&result).unwrap();
        area.apply(&result).unwrap();
        area.read_queue(&self.store).unwrap()
    }

    async fn upstream(&self) -> TcpStream {
        let (socket, peer) = self.listener.accept().await.unwrap();
        assert!(peer.ip().is_loopback());
        let route = match self.protocol {
            Anthropic => "messages",
            OpenaiCompatible => "chat/completions",
            V1Response => "responses",
        };
        tokio::task::spawn_blocking(move || read_post(socket.into_std().unwrap(), route).0)
            .await
            .unwrap()
    }

    async fn no_extra_post(&self) {
        tokio::select! {biased;
            _ = self.listener.accept() => panic!("unexpected upstream connection"),
            _ = std::future::ready(()) => (),
        }
    }

    fn check_attempt(
        &self,
        stage: SummaryStage,
        status: Option<u16>,
        failure: Option<ProviderFailure>,
    ) {
        let area = locked(&self.slot);
        let stream = area.stream.as_ref().unwrap();
        assert_eq!(
            stream.summary,
            Some(SummaryAttempt {
                protocol: self.protocol,
                sent: stage != SummaryStage::Local,
                status,
                stage,
                failure
            })
        );
        assert_eq!(stream.relay_issue.is_some(), failure.is_some());
        assert!(stream.task_calls.is_empty() && stream.image_grants.is_empty());
    }

    async fn exchange(&self, reply: Option<String>) -> (String, usize) {
        let mut wire = Wire {
            slot: &self.slot,
            bytes: vec![],
            before: 0,
        };
        let mut source = body(PROMPT);
        if reply.is_none() {
            source["max_tokens"] = json!(0);
        }
        let sent = usize::from(reply.is_some());
        let written = locked(&self.slot).flushed[0];
        let send = async {
            if let Some(reply) = reply {
                let mut socket = self.upstream().await;
                socket.write_all(reply.as_bytes()).unwrap();
            }
        };
        let run = async {
            assert!(
                relay::dispatch(
                    &mut wire,
                    Arc::downgrade(&self.slot),
                    self.owner,
                    source.clone()
                )
                .await
            );
            let n = wire.bytes.len();
            assert!(
                !relay::dispatch(&mut wire, Arc::downgrade(&self.slot), self.owner, source).await
            );
            assert_eq!(wire.bytes.len(), n);
        };
        tokio::time::timeout(Duration::from_secs(6), async {
            tokio::join!(send, run);
        })
        .await
        .unwrap();
        self.no_extra_post().await;
        let area = locked(&self.slot);
        let trace = &area.stream.as_ref().unwrap().trace;
        assert_eq!(trace.requests.len(), sent);
        assert!(
            trace
                .requests
                .iter()
                .all(|r| r.origin == Origin::Compaction)
        );
        assert!(area.request.is_none() && area.continuation.is_none());
        assert_eq!(area.flushed[0], written);
        (String::from_utf8(wire.bytes).unwrap(), wire.before)
    }
}

fn rejection(wire: &str) -> bool {
    wire.starts_with("HTTP/1.1 422 ")
        && wire.matches("HTTP/1.1").count() == 1
        && wire.matches("invalid_request_error").count() == 1
        && !wire.contains("event:")
        && !wire.contains(SUMMARY)
        && !wire.contains(PROMPT)
}

#[tokio::test]
async fn z48_manual_and_threshold_reject_before_success() {
    let mut missed = 0;
    for p in PROTOCOLS {
        for auto in [false, true] {
            for blank in [true, false] {
                let h = Held::new(p, auto).await;
                let (first, last) = parts(p, if blank { " \t\u{3000}" } else { SUMMARY });
                let (wire, _) = h
                    .exchange(Some(if blank { first + &last } else { first }))
                    .await;
                let ok = rejection(&wire);
                h.check_attempt(
                    SummaryStage::Response,
                    Some(200),
                    Some(if blank {
                        ProviderFailure::Upstream
                    } else {
                        ProviderFailure::Invalid
                    }),
                );
                let area = locked(&h.slot);
                let s = area.stream.as_ref().unwrap();
                let state = s.trace.requests[0].state;
                eprintln!(
                    "{p:?} auto={auto} blank={blank} rejected={ok} state={state:?} success_prefix={}",
                    wire.starts_with("HTTP/1.1 200")
                );
                missed +=
                    usize::from(!ok || state == RequestState::Completed || s.relay_issue.is_none());
            }
        }
    }
    assert_eq!(missed, 0);
}

#[tokio::test]
async fn z48_first_byte_after_validation() {
    let mut early = 0;
    for p in PROTOCOLS {
        for auto in [false, true] {
            let h = Held::new(p, auto).await;
            let (first, last) = parts(p, SUMMARY);
            let (wire, before) = h.exchange(Some(first + &last)).await;
            eprintln!(
                "{p:?} auto={auto} before={before} complete_bytes={}",
                wire.len()
            );
            assert!(wire.starts_with("HTTP/1.1 200 OK\r\n"));
            assert_eq!(wire.matches(SUMMARY).count(), 1);
            assert_eq!(wire.matches("\"type\":\"message_stop\"").count(), 1);
            assert_eq!(wire.matches("HTTP/1.1").count(), 1);
            h.check_attempt(SummaryStage::Boundary, Some(200), None);
            assert_eq!(
                locked(&h.slot).stream.as_ref().unwrap().trace.requests[0].state,
                RequestState::Completed
            );
            if auto {
                let q = h.terminal(None);
                assert_eq!(q.paused.as_deref(), Some("failed"));
                assert_eq!(q.items[0]["state"], "waiting");
                assert!(q.results.is_empty());
                assert_eq!(q.submissions[0]["attempts"][0]["status"], "failed");
                assert_eq!(locked(&h.slot).flushed[0], 1);
                h.check_attempt(
                    SummaryStage::Boundary,
                    Some(200),
                    Some(ProviderFailure::Invalid),
                );
            }
            early += usize::from(before > 0);
        }
    }
    assert_eq!(early, 0);
}

#[tokio::test]
async fn z48_summary_does_not_supply_a_cli_boundary() {
    let valid = json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"pre_tokens":180000,"post_tokens":1200}});
    let mut false_success = 0;
    for boundary in [
        None,
        Some(json!({"type":"system","subtype":"compact_boundary"})),
        Some(json!({"type":"stream_event","event":valid})),
        Some(valid.clone()),
    ] {
        let ok = boundary.as_ref() == Some(&valid);
        let h = Held::new(Anthropic, false).await;
        let (first, last) = parts(Anthropic, SUMMARY);
        let (wire, _) = h.exchange(Some(first + &last)).await;
        assert!(wire.starts_with("HTTP/1.1 200"));
        let q = h.terminal(boundary);
        assert_eq!(q.results.len(), 1);
        if ok {
            assert_eq!(q.results[0]["status"], "succeeded");
            assert_eq!(locked(&h.slot).state.context_tokens, Some(1200));
        } else if q.results[0]["status"] != "failed" || q.paused.as_deref() != Some("failed") {
            false_success += 1;
        }
    }
    assert_eq!(false_success, 0);
}

#[tokio::test]
async fn z48_call_or_transient_refusal_is_not_a_summary() {
    let mut accepted = 0;
    for p in PROTOCOLS {
        for call in [true, false] {
            let h = Held::new(p, false).await;
            let (mut first, mut last) = parts(p, SUMMARY);
            match p {
                Anthropic => {
                    let block = if call {
                        json!({"type":"tool_use","name":"Read","id":"c1","input":{}})
                    } else {
                        json!({"type":"refusal"})
                    };
                    let start =
                        json!({"type":"content_block_start","index":1,"content_block":block});
                    let stop = json!({"type":"content_block_stop","index":1});
                    last = last.replacen(
                        "\r\n\r\n",
                        &format!("\r\n\r\ndata: {start}\n\ndata: {stop}\n\n"),
                        1,
                    );
                    if call {
                        last = last.replace("end_turn", "tool_use");
                    }
                }
                OpenaiCompatible => {
                    let mut delta = if call {
                        json!({"function_call":{"name":"Read","arguments":"{}"}})
                    } else {
                        json!({"refusal":"denied"})
                    };
                    delta["content"] = json!(SUMMARY);
                    let value = json!({"choices":[{"delta":delta,"finish_reason":"stop"}]});
                    first = format!("{OK}data: {value}\n\n");
                }
                V1Response => {
                    let frame = if call {
                        json!({"type":"response.output_item.added","item":{"type":"web_search_call"}})
                    } else {
                        json!({"type":"response.refusal.delta","delta":"denied"})
                    };
                    first.push_str(&format!("data: {frame}\n\n"));
                }
            }
            let (wire, _) = h.exchange(Some(first + &last)).await;
            let rejected = rejection(&wire);
            h.check_attempt(
                SummaryStage::Response,
                Some(200),
                Some(ProviderFailure::Upstream),
            );
            let area = locked(&h.slot);
            eprintln!(
                "{p:?} call={call} rejected={rejected} continuation={}",
                area.continuation.is_some()
            );
            accepted +=
                usize::from(!rejected || area.continuation.is_some() || area.request.is_some());
        }
    }
    assert_eq!(accepted, 0);
}

// The response head must have been consumed by this exact relay future.
// The upstream deliberately withholds the terminal until the caller releases it.
async fn hold_response(
    h: &Held,
    mut run: Pin<&mut impl Future<Output = bool>>,
    first: &str,
) -> TcpStream {
    let mut socket = tokio::select! {
        sock = h.upstream() => sock,
        _ = &mut run => panic!("relay ended before POST"),
    };
    socket.write_all(first.as_bytes()).unwrap();
    std::future::poll_fn(|cx| {
        assert!(run.as_mut().poll(cx).is_pending());
        let area = locked(&h.slot);
        if area
            .stream
            .as_ref()
            .unwrap()
            .summary
            .as_ref()
            .unwrap()
            .stage
            == SummaryStage::Response
        {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    socket
}

#[tokio::test]
async fn z48_disconnect_and_cancellation_discard_held_bytes() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    for cancel in [false, true] {
        let h = Held::new(V1Response, true).await;
        let (mut socket, mut cli) = tokio::io::duplex(8192);
        let mut bytes = vec![];
        tokio::time::timeout(Duration::from_secs(6), async {
            let mut run = std::pin::pin!(relay::dispatch(
                &mut socket,
                Arc::downgrade(&h.slot),
                h.owner,
                body(PROMPT)
            ));
            let _gate = hold_response(&h, run.as_mut(), &parts(V1Response, SUMMARY).0).await;
            if cancel {
                locked(&h.slot)
                    .stream
                    .as_ref()
                    .unwrap()
                    .cancel
                    .send(true)
                    .unwrap();
            } else {
                cli.shutdown().await.unwrap();
            }
            assert!(run.await);
        })
        .await
        .unwrap();
        drop(socket);
        cli.read_to_end(&mut bytes).await.unwrap();
        let wire = std::str::from_utf8(&bytes).unwrap();
        assert!(rejection(wire));
        let failure = if cancel {
            ProviderFailure::Cancelled
        } else {
            ProviderFailure::Network
        };
        h.check_attempt(SummaryStage::Response, Some(200), Some(failure));
        assert_eq!(
            locked(&h.slot).stream.as_ref().unwrap().transport_lost,
            !cancel
        );
        h.no_extra_post().await;
    }
}

#[tokio::test]
async fn z48_transport_loss_before_headers_and_oversize() {
    for large in [false, true] {
        let h = Held::new(Anthropic, false).await;
        let mut wire = Wire {
            slot: &h.slot,
            bytes: vec![],
            before: 0,
        };
        let server = async {
            let socket = h.upstream().await;
            if large {
                let mut socket = tokio::net::TcpStream::from_std({
                    socket.set_nonblocking(true).unwrap();
                    socket
                })
                .unwrap();
                use tokio::io::AsyncWriteExt;
                socket.write_all(OK.as_bytes()).await.unwrap();
                let chunk = ": heartbeat\n\n".repeat(4096);
                for _ in 0..=(16 * 1024 * 1024 / chunk.len()) {
                    if socket.write_all(chunk.as_bytes()).await.is_err() {
                        break;
                    }
                }
            }
        };
        let (_, handled) = tokio::time::timeout(Duration::from_secs(6), async {
            tokio::join!(
                server,
                relay::dispatch(&mut wire, Arc::downgrade(&h.slot), h.owner, body(PROMPT))
            )
        })
        .await
        .unwrap();
        assert!(handled && rejection(std::str::from_utf8(&wire.bytes).unwrap()));
        if large {
            h.check_attempt(
                SummaryStage::Response,
                Some(200),
                Some(ProviderFailure::TooLarge),
            );
        } else {
            h.check_attempt(SummaryStage::Sending, None, Some(ProviderFailure::Network));
        }
        assert!(locked(&h.slot).stream.as_ref().unwrap().transport_lost);
        h.no_extra_post().await;
    }
}

pub(in crate::runtime::tests) async fn dual_area() {
    use tokio::io::AsyncReadExt;
    for p in PROTOCOLS {
        let mut h = Held::new(p, true).await;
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
        assert_eq!(
            locked(&peer).request.as_ref().unwrap().identity().2,
            ModelRole::Normal
        );
        let mut wire = Wire {
            slot: &h.slot,
            bytes: vec![],
            before: 0,
        };
        tokio::time::timeout(Duration::from_secs(6),async {
            let (first,last) = parts(p,"　");
            // Chat's first frame already seals the blank text with finish_reason=stop.
            // Hold its last delimiter byte, not a response already proven invalid.
            let (partial, rest) = if p == OpenaiCompatible {
                first.split_at(first.len() - 1)
            } else {
                (first.as_str(), "")
            };
            let mut run = std::pin::pin!(relay::dispatch(&mut wire,Arc::downgrade(&h.slot),h.owner,body(PROMPT)));
            let mut held = hold_response(&h,run.as_mut(),partial).await;
            let (mut out,mut cli) = tokio::io::duplex(8192);
            let mut peer_run = std::pin::pin!(relay::dispatch(&mut out,Arc::downgrade(&peer),other,body("hold")));
            let mut socket = tokio::select! { s=h.upstream()=>s, _=&mut peer_run=>panic!("ordinary request did not bind") };
            let (text,terminal) = parts(p,SUMMARY);
            socket.write_all(text.as_bytes()).unwrap();
            let mut visible = vec![];
            loop {
                let mut buf = [0;1024];
                let n = tokio::select! { n=cli.read(&mut buf)=>n.unwrap(), _=&mut peer_run=>panic!("ordinary relay stalled until termination") };
                assert!(n>0);
                visible.extend_from_slice(&buf[..n]);
                if visible.windows(SUMMARY.len()).any(|b|b==SUMMARY.as_bytes()) {break;}
            }
            assert_eq!(locked(&peer).stream.as_ref().unwrap().trace.requests[0].state,RequestState::Open);
            socket.write_all(terminal.as_bytes()).unwrap();
            assert!(peer_run.await);
            assert!(locked(&peer).stream.as_ref().unwrap().summary.is_none());
            held.write_all(format!("{rest}{last}").as_bytes()).unwrap();
            assert!(run.await);
        }).await.unwrap();
        assert!(rejection(std::str::from_utf8(&wire.bytes).unwrap()));
        assert!(!relay::dispatch(&mut wire, Arc::downgrade(&h.slot), h.owner, body(PROMPT)).await);
        h.no_extra_post().await;
        let q = h.terminal(None);
        assert_eq!(q.paused.as_deref(), Some("failed"));
        assert_eq!(q.submissions[0]["attempts"].as_array().unwrap().len(), 1);
        assert_eq!(locked(&h.slot).flushed[0], 1);
        let target = fifo::target(&h.r, &h.store, (key.0, Area::Main));
        h.r.change_queue(&h.store, target, QueueAction::Resume { version: q.version })
            .unwrap();
        let next = fifo::saved(&h.store, target, |q| q.items[0]["phase"] == "written");
        let new: Execution =
            serde_json::from_value(next.submissions[0]["execution"].clone()).unwrap();
        assert_ne!(h.owner, new);
        h.owner = new;
        until(&h.r, new, |e| matches!(e, Output::Compacting)).await;
        let (first, last) = parts(p, SUMMARY);
        let (wire, before) = h.exchange(Some(first + &last)).await;
        assert_eq!(before, 0);
        assert!(wire.starts_with("HTTP/1.1 200"));
        assert_eq!(locked(&h.slot).flushed[0], 2);
        assert_eq!(locked(&peer).flushed[0], 1);
        eprintln!("{p:?} main=1 duplicate=0 peer_before_terminal=1 explicit=1");
    }
}

/// The whole path, with the headers and fields a real CLI 2.1.352 sends: its private listener, admission
/// and the provider request. Every piece had passed on its own while real requests still failed.
#[tokio::test]
async fn a_real_cli_request_reaches_anthropic_recognizable() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const BETAS: &str = "claude-code-20250219,interleaved-thinking-2025-05-14,context-management-2025-06-27,\
        per-turn-control-2026-07-01,mid-conversation-tool-changes-2026-07-01,thinking-token-count-2026-05-13,\
        advanced-tool-use-2025-11-20,effort-2025-11-24,thinking-display-updates-2026-08-18";
    let mut cmd = Command::new("unused");
    let h = Held::open(Anthropic, false, Some(&mut cmd)).await;
    let field = |name: &str| {
        let found = cmd.get_envs().find(|(k, _)| *k == name);
        found.unwrap().1.unwrap().to_str().unwrap()
    };
    let addr = field("ANTHROPIC_BASE_URL").strip_prefix("http://").unwrap();
    let token = field("ANTHROPIC_API_KEY");
    let mut source = body(PROMPT);
    source["thinking"] = json!({"type":"adaptive","display":"updates"});
    source["output_config"] = json!({"effort":"medium"});
    source["metadata"] = json!({"user_id":"{\"session_id\":\"local\"}","other":"x"});
    source["temperature"] = 1.into();
    let payload = source.to_string();
    let post = format!(
        "POST /v1/messages?beta=true HTTP/1.1\r\nAccept: application/json\r\n\
         User-Agent: claude-cli/2.1.352 (external, sdk-cli)\r\nX-Stainless-Lang: js\r\n\
         X-Claude-Code-Session-Id: private-session\r\nanthropic-beta: {BETAS}\r\n\
         anthropic-version: 2023-06-01\r\nx-api-key: {token}\r\nx-app: cli\r\n\
         Content-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    let mut cli = tokio::net::TcpStream::connect(addr).await.unwrap();
    cli.write_all(post.as_bytes()).await.unwrap();
    let (head, sent) = tokio::time::timeout(Duration::from_secs(6), async {
        let (mut socket, _) = h.listener.accept().await.unwrap();
        let mut data = Vec::new();
        loop {
            let mut part = [0; 4096];
            let n = socket.read(&mut part).await.unwrap();
            assert!(n > 0);
            data.extend_from_slice(&part[..n]);
            if let Some((head, body)) = std::str::from_utf8(&data).unwrap().split_once("\r\n\r\n")
                && let Ok(body) = serde_json::from_str::<Value>(body)
            {
                return (head.to_owned(), body);
            }
        }
    })
    .await
    .unwrap();
    let header = |name: &str| {
        let mut found = head
            .lines()
            .skip(1)
            .filter_map(|l| l.split_once(": "))
            .filter(|(k, _)| k.eq_ignore_ascii_case(name));
        let value = found.next().map(|(_, v)| v.to_owned());
        assert!(found.next().is_none(), "duplicate {name}");
        value
    };
    assert_eq!(header("anthropic-beta").as_deref(), Some(BETAS));
    let agent = header("user-agent").unwrap();
    assert!(agent.starts_with("claude-cli/2.1.352 (external, sdk-cli) zonecode/"));
    assert_eq!(header("accept").as_deref(), Some("application/json"));
    assert_eq!(header("anthropic-version").as_deref(), Some("2023-06-01"));
    assert!(!head.contains(token) && !head.contains("private-session"));
    assert_eq!(sent["thinking"], source["thinking"]);
    assert_eq!(
        sent["metadata"],
        json!({"user_id":"{\"session_id\":\"local\"}"})
    );
    for private in ["betas", "cliAgent", "temperature", "top_p"] {
        assert!(sent.get(private).is_none(), "{private}");
    }
}

#[tokio::test]
async fn z48_real_listener_consumes_one_attempt() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut cmd = Command::new("unused");
    let h = Held::open(Anthropic, false, Some(&mut cmd)).await;
    let field = |name: &str| {
        cmd.get_envs()
            .find(|(k, _)| *k == name)
            .unwrap()
            .1
            .unwrap()
            .to_str()
            .unwrap()
    };
    let addr = field("ANTHROPIC_BASE_URL").strip_prefix("http://").unwrap();
    let token = field("ANTHROPIC_API_KEY");
    let send = |prompt| async move {
        let mut cli = tokio::net::TcpStream::connect(addr).await.unwrap();
        let payload = body(prompt).to_string();
        let post = format!(
            "POST /v1/messages HTTP/1.1\r\nx-api-key: {token}\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        );
        cli.write_all(post.as_bytes()).await.unwrap();
        let mut reply = String::new();
        cli.read_to_string(&mut reply).await.unwrap();
        assert!(rejection(&reply));
        reply
    };
    tokio::time::timeout(Duration::from_secs(6), async {
        assert!(send("unbound").await.contains("ZC_LOCAL_REQUEST_REJECTED"));
        h.no_extra_post().await;
        let mut first = std::pin::pin!(send(PROMPT));
        let mut socket = tokio::select! {
            s=h.upstream()=>s,
            _=&mut first=>panic!("failed before upstream"),
        };
        let (prefix, end) = parts(Anthropic, "　");
        socket.write_all(prefix.as_bytes()).unwrap();
        assert!(send(PROMPT).await.contains("ZC_LOCAL_REQUEST_REJECTED"));
        socket.write_all(end.as_bytes()).unwrap();
        assert!(first.await.contains("ZC_UPSTREAM"));
        assert!(send(PROMPT).await.contains("ZC_LOCAL_REQUEST_REJECTED"));
    })
    .await
    .unwrap();
    h.check_attempt(
        SummaryStage::Response,
        Some(200),
        Some(ProviderFailure::Upstream),
    );
    h.no_extra_post().await;
    assert_eq!(
        locked(&h.slot)
            .stream
            .as_ref()
            .unwrap()
            .trace
            .requests
            .len(),
        1
    );
}

#[tokio::test]
async fn z48_early_boundary_cannot_validate_a_later_summary() {
    for dispatch in [false, true] {
        let h = Held::new(Anthropic, false).await;
        {
            let mut area = locked(&h.slot);
            let event = json!({"type":"system","subtype":"compact_boundary","executionId":h.owner.execution_id,"session_id":area.process.as_ref().unwrap().session,"compact_metadata":{"pre_tokens":180000,"post_tokens":1200}});
            area.apply(&event).unwrap();
        }
        if dispatch {
            let (first, last) = parts(Anthropic, SUMMARY);
            let (wire, _) = h.exchange(Some(first + &last)).await;
            assert!(wire.starts_with("HTTP/1.1 200"));
        }
        let q = h.terminal(None);
        assert_eq!(q.results[0]["status"], "failed");
        assert_eq!(q.paused.as_deref(), Some("failed"));
    }
}

#[tokio::test]
async fn z48_local_and_http_rejection() {
    for status in [None, Some(429)] {
        let h = Held::new(Anthropic, false).await;
        let (wire, _) = h
            .exchange(
                status.map(|s| format!("HTTP/1.1 {s} Error\r\nConnection: close\r\n\r\n{SUMMARY}")),
            )
            .await;
        assert!(rejection(&wire));
        assert!(wire.contains(if status.is_some() {
            "ZC_HTTP_429"
        } else {
            "ZC_CONFIGURATION"
        }));
        if let Some(status) = status {
            h.check_attempt(
                SummaryStage::Response,
                Some(status),
                Some(ProviderFailure::Http(status)),
            );
        } else {
            h.check_attempt(
                SummaryStage::Local,
                None,
                Some(ProviderFailure::Configuration),
            );
        }
        let q = h.terminal(None);
        assert_eq!(q.results[0]["status"], "failed");
        let packets = h.r.observe(h.owner).unwrap().0;
        assert_eq!(
            packets
                .iter()
                .filter(|p| matches!(p.event, Output::RelayIssue { .. }))
                .count(),
            1
        );
        assert!(!packets.iter().any(|p| matches!(
            p.event,
            Output::Text { .. } | Output::Tool { .. } | Output::Usage { .. }
        )));
        let history = json!(h.store.history(h.owner.project_id, Area::Main).unwrap()).to_string();
        assert!(!history.contains(SUMMARY) && !history.contains(PROMPT));
        // The project keeps the conversation from before the summary, and the reason why there is none.
        let copies = copies(&h, usize::from(status.is_some()) * 2 + 1).await;
        let session = locked(&h.slot).process.as_ref().map(|p| p.session);
        let session = session.unwrap().to_string();
        assert!(copies.iter().all(|(path, _)| path.contains(&session)));
        let find = |part: &str| copies.iter().find(|(path, _)| path.contains(part));
        if status.is_some() {
            assert!(find("/compact-").unwrap().1.to_string().contains(PROMPT));
            let detail = |path: &str| path.contains("-429-") && !path.contains(".request.");
            let detail = &copies.iter().find(|(path, _)| detail(path)).unwrap().1;
            assert_eq!(detail["response"], SUMMARY);
            assert_eq!(detail["compaction"], true);
            assert!(find(".request.json").is_some());
        } else {
            let detail = &find("-configuration-").unwrap().1;
            assert!(detail["request"].is_null());
        }
    }
}

/// Copies are written beside the task, so wait for them. The names start with `chat/` or `error/`.
async fn copies(h: &Held, count: usize) -> Vec<(String, Value)> {
    fn walk(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                walk(&entry.path(), found);
            } else if entry.path().extension().is_some_and(|ext| ext == "json") {
                found.push(entry.path());
            }
        }
    }
    let projects = h.store.list_projects().unwrap();
    let project = projects
        .into_iter()
        .find(|p| p.project_id == h.owner.project_id);
    let root = project.unwrap().path;
    let base = root.join(".LLSOAI/zonecode");
    for _ in 0..200 {
        let mut found = vec![];
        walk(&base, &mut found);
        if found.len() >= count {
            assert_eq!(found.len(), count, "{found:?}");
            let read = |path: std::path::PathBuf| {
                let text = fs::read_to_string(&path).unwrap();
                let name = path.strip_prefix(&base).unwrap().to_str().unwrap();
                (
                    name.replace('\\', "/"),
                    serde_json::from_str(&text).unwrap(),
                )
            };
            return found.into_iter().map(read).collect();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no copies in {base:?}");
}

mod crossed;
mod delivery;
mod lines;
mod responses;
mod trailing;
