//! Script the downstream at an actual accepted byte offset. No sleeps or assumed TCP splits.
use super::*;
use std::{
    io,
    sync::atomic::{AtomicBool, Ordering::SeqCst},
    task::Waker,
};
use tokio::{sync::Notify, time::timeout};

mod isolation;

const HEADER: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
const LINE: usize = b"HTTP/1.1 200 OK\r\n".len();
const LIMIT: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Cancel,
    Resume,
    Zero,
    Broken,
    ReadEof,
}

#[derive(Default)]
struct Gate {
    paused: Notify,
    resume: AtomicBool,
    wake: Mutex<Option<Waker>>,
    eof: AtomicBool,
    // The write side can stay blocked even after cancellation wins select!.
    error_wait: AtomicBool,
    error_paused: Notify,
}
impl Gate {
    fn release(&self) {
        self.resume.store(true, SeqCst);
        self.wake.lock().unwrap().take().unwrap().wake();
    }
}

struct Script<'a> {
    wire: Wire<'a>,
    gate: &'a Gate,
    at: usize,
    action: Action,
    stopped: bool,
    zero: usize,
    broken: usize,
    pending: usize,
    // Copy only the prefix accepted before the gate, for a bytewise comparison.
    prefix: Vec<u8>,
}
impl<'a> Script<'a> {
    fn new(slot: &'a AreaSlot, gate: &'a Gate, at: usize, action: Action) -> Self {
        Self {
            wire: Wire {
                slot,
                bytes: vec![],
                before: 0,
            },
            gate,
            at,
            action,
            stopped: false,
            zero: 0,
            broken: 0,
            pending: 0,
            prefix: vec![],
        }
    }
}
impl AsyncRead for Script<'_> {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.gate.eof.load(SeqCst) {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }
}
impl AsyncWrite for Script<'_> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        assert!(!bytes.is_empty());
        let written = self.wire.bytes.len();
        if written < self.at {
            // Multiple short writes, not a single successful write of the prefix.
            let n = (self.at - written).min(7).min(bytes.len());
            self.prefix.extend_from_slice(&bytes[..n]);
            return Pin::new(&mut self.wire).poll_write(cx, &bytes[..n]);
        }
        if !self.stopped {
            assert_eq!(written, self.at);
            self.stopped = true;
            assert_eq!(self.wire.before, 0);
        }
        if self.action == Action::Zero && self.zero == 0 {
            self.zero += 1;
            return Poll::Ready(Ok(0));
        }
        if self.action != Action::Zero && !self.gate.resume.load(SeqCst) {
            self.pending += 1;
            *self.gate.wake.lock().unwrap() = Some(cx.waker().clone());
            if self.gate.error_wait.load(SeqCst) {
                assert!(
                    bytes.starts_with(b"HTTP/1.1 422 ") || bytes.starts_with(b"\n\nevent: error")
                );
                self.gate.error_paused.notify_one();
            } else {
                self.gate.paused.notify_one();
            }
            return Poll::Pending;
        }
        if self.action == Action::Broken {
            self.broken += 1;
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        }
        // Both a resumed tail and an error response must survive more short writes.
        let n = bytes.len().min(11);
        Pin::new(&mut self.wire).poll_write(cx, &bytes[..n])
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn occurrences(bytes: &[u8], pat: &[u8]) -> usize {
    bytes.windows(pat.len()).filter(|s| *s == pat).count()
}

fn valid(script: &Script<'_>) -> bool {
    let bytes = &script.wire.bytes;
    let count = |pat: &[u8]| occurrences(bytes, pat);
    let at = script.at;
    assert!(script.stopped && bytes.starts_with(&script.prefix) && script.prefix.len() == at);
    assert!(script.prefix.starts_with(&HEADER[..at.min(HEADER.len())]));
    assert_eq!(script.zero, usize::from(script.action == Action::Zero));
    assert_eq!(script.pending > 0, script.action != Action::Zero);
    assert_eq!(script.broken > 0, script.action == Action::Broken);
    if count(b"HTTP/1.1") > 1 || count(b"invalid_request_error") > 1 || count(b"event: error") > 1 {
        return false;
    }
    if script.action == Action::Resume {
        return bytes.starts_with(HEADER)
            && script.wire.before == 0
            && count(b"invalid_request_error") == 0
            && count(SUMMARY.as_bytes()) == 1
            && count(b"\"type\":\"message_stop\"") == 1
            && (bytes.ends_with(b"\n\n") || bytes.ends_with(b"\r\n\r\n"));
    }
    if script.action == Action::Broken || at > 0 && at < HEADER.len() {
        return bytes == &script.prefix;
    }
    let code = if script.action == Action::Cancel {
        "ZC_CANCELLED"
    } else {
        "ZC_NETWORK"
    };
    if at == 0 {
        let Ok(wire) = std::str::from_utf8(bytes) else {
            return false;
        };
        let Some((header, body)) = wire.split_once("\r\n\r\n") else {
            return false;
        };
        return rejection(wire)
            && header.contains(&format!("Content-Length: {}", body.len()))
            && serde_json::from_str::<Value>(body).is_ok_and(|v| v["error"]["message"] == code);
    }
    let tail = &bytes[at..];
    bytes.starts_with(HEADER)
        && tail.starts_with(b"\n\nevent: error\ndata: ")
        && tail.ends_with(b"\n\n")
        && count(code.as_bytes()) == 1
        && count(b"invalid_request_error") == 1
}

fn boundary() -> Value {
    json!({"type":"system","subtype":"compact_boundary","compact_metadata":{"pre_tokens":180000,"post_tokens":1200}})
}

fn cancel(h: &Held) {
    locked(&h.slot)
        .stream
        .as_ref()
        .unwrap()
        .cancel
        .send(true)
        .unwrap();
}

async fn drive(
    h: &Held,
    script: &mut Script<'_>,
    gate: &Gate,
    action: Action,
    pause: impl AsyncFnOnce(),
) {
    let (first, last) = parts(h.protocol, SUMMARY);
    let partial_header = (1..HEADER.len()).contains(&script.at);
    let mut run = Box::pin(relay::dispatch(
        script,
        Arc::downgrade(&h.slot),
        h.owner,
        body(PROMPT),
    ));
    let mut socket = tokio::select! { s=h.upstream()=>s, _=&mut run=>panic!("no POST") };
    socket.write_all((first + &last).as_bytes()).unwrap();
    drop(socket);
    if action != Action::Zero {
        tokio::select! { ()=gate.paused.notified()=>(), _=&mut run=>panic!("write not stalled") }
        h.check_attempt(SummaryStage::Delivery, Some(200), None);
        assert_eq!(
            locked(&h.slot).stream.as_ref().unwrap().trace.requests[0].state,
            RequestState::Completed
        );
        pause().await;
        match action {
            Action::Cancel => cancel(h),
            Action::ReadEof => gate.eof.store(true, SeqCst),
            _ => (),
        }
        if gate.error_wait.load(SeqCst) {
            assert_eq!(action, Action::Cancel);
            if partial_header {
                assert!(run.await);
                return;
            }
            tokio::select! {
                ()=gate.error_paused.notified()=>(),
                _=&mut run=>panic!("no pending rejection"),
            }
            h.check_attempt(
                SummaryStage::Delivery,
                Some(200),
                Some(ProviderFailure::Cancelled),
            );
        }
        gate.release();
    }
    assert!(run.await);
}

async fn check(p: Protocol, at: usize, action: Action) -> bool {
    let h = Held::new(p, false).await;
    let gate = Gate::default();
    let mut script = Script::new(&h.slot, &gate, at, action);
    let s = h.store.session(h.owner.project_id, Area::Main).unwrap();
    let before = s.request_queue().unwrap().fingerprint().unwrap();
    timeout(LIMIT, drive(&h, &mut script, &gate, action, async || {}))
        .await
        .unwrap();
    let n = script.wire.bytes.len();
    assert!(!relay::dispatch(&mut script, Arc::downgrade(&h.slot), h.owner, body(PROMPT)).await);
    assert_eq!(script.wire.bytes.len(), n);
    h.no_extra_post().await;
    let failure = match action {
        Action::Resume => None,
        Action::Cancel => Some(ProviderFailure::Cancelled),
        _ => Some(ProviderFailure::Network),
    };
    let ok = valid(&script);
    let bytes = &script.wire.bytes;
    eprintln!(
        "Z65 {p:?} {action:?} at={at} got={n} pending={} zero={} broken={} status={} sse={} errors={} valid={ok}",
        script.pending,
        script.zero,
        script.broken,
        occurrences(bytes, b"HTTP/1.1"),
        occurrences(bytes, b"event: error"),
        occurrences(bytes, b"invalid_request_error")
    );
    h.check_attempt(
        if failure.is_some() {
            SummaryStage::Delivery
        } else {
            SummaryStage::Boundary
        },
        Some(200),
        failure,
    );
    assert!(
        s.request_queue().unwrap().fingerprint().unwrap() == before && !s.queue_pending().unwrap()
    );
    {
        let mut area = locked(&h.slot);
        assert_eq!(area.flushed[0], 1);
        assert!(area.continuation.is_none() && area.request.is_none());
        let stream = area.stream.as_ref().unwrap();
        assert_eq!(stream.trace.requests.len(), 1);
        let state = match failure {
            None => RequestState::Completed,
            Some(ProviderFailure::Cancelled) => RequestState::Failed,
            _ => RequestState::Incomplete,
        };
        assert_eq!(stream.trace.requests[0].state, state);
        assert_eq!(
            stream.summary.as_ref().unwrap().verified(),
            failure.is_none()
        );
        let session = area.process.as_ref().unwrap().session;
        let mut marker = boundary();
        marker["session_id"] = json!(session);
        marker["executionId"] = json!(h.owner.execution_id);
        area.apply(&marker).unwrap();
        let result = json!({"type":"result","uuid":Uuid::new_v4(),"session_id":session,"executionId":h.owner.execution_id,"subtype":"success","is_error":false});
        area.receive(h.owner.generation, Ok(result.clone()));
        area.receive(h.owner.generation, Ok(result));
        assert_eq!(
            area.state.outcome == Some(TurnOutcome::Succeeded),
            failure.is_none()
        );
        assert_eq!(area.state.context_tokens == Some(1200), failure.is_none());
    }
    let q = s.request_queue().unwrap();
    assert!(q.pending_reports.is_empty() && q.results.len() <= 1);
    assert_eq!(
        q.results.iter().any(|v| v["status"] == "succeeded"),
        failure.is_none()
    );
    ok
}

async fn matrix(action: Action, cuts: &[usize]) {
    let mut missed = 0;
    for &at in cuts {
        missed += usize::from(!check(Anthropic, at, action).await);
    }
    assert_eq!(missed, 0);
}
const CUTS: &[usize] = &[
    0,
    1,
    9,
    LINE,
    HEADER.len() - 1,
    HEADER.len(),
    HEADER.len() + 12,
];

#[tokio::test]
async fn z65_pending_then_cancel() {
    matrix(Action::Cancel, CUTS).await;
}
#[tokio::test]
async fn z65_zero_then_writable() {
    matrix(Action::Zero, CUTS).await;
}
#[tokio::test]
async fn z65_pending_then_disconnect() {
    matrix(Action::Broken, CUTS).await;
}
#[tokio::test]
async fn z65_peer_eof_then_writable() {
    matrix(Action::ReadEof, CUTS).await;
}
#[tokio::test]
async fn z65_resumed_short_writes_finish_exactly_once() {
    matrix(Action::Resume, CUTS).await;
}

#[tokio::test]
async fn local_disconnect_during_stop_needs_cli_confirmation() {
    for action in [Action::ReadEof, Action::Broken] {
        for confirmed in [false, true] {
            let h = Held::new(Anthropic, false).await;
            let gate = Gate::default();
            let mut script = Script::new(&h.slot, &gate, HEADER.len(), action);
            let run = drive(&h, &mut script, &gate, action, async || {
                locked(&h.slot).interrupt = Some((Uuid::new_v4(), confirmed));
            });
            timeout(LIMIT, run).await.unwrap();
            assert_eq!(script.wire.bytes, HEADER);
            let mut area = locked(&h.slot);
            let session = area.process.as_ref().unwrap().session;
            let stream = area.stream.as_mut().unwrap();
            assert!(stream.interrupted_relay && !stream.transport_lost && !stream.rejected);
            assert!(stream.relay_issue.is_none());
            assert_eq!(stream.trace.requests[0].state, RequestState::Incomplete);
            stream.interrupted = true;
            area.apply(&json!({"type":"result", "uuid":Uuid::new_v4(), "session_id":session,
                "executionId":h.owner.execution_id, "subtype":"error_during_execution", "is_error":true}))
                .unwrap();
            let expected = if confirmed {
                TurnOutcome::Cancelled
            } else {
                TurnOutcome::Unknown
            };
            assert_eq!(area.state.outcome, Some(expected));
        }
    }
}

#[tokio::test]
async fn z65_partial_delivery_cannot_certify_a_cli_result() {
    let mut accepted = 0;
    for at in [0, 9, HEADER.len(), HEADER.len() + 12] {
        let h = Held::new(Anthropic, false).await;
        let gate = Gate::default();
        let mut script = Script::new(&h.slot, &gate, at, Action::ReadEof);
        timeout(LIMIT,drive(&h,&mut script,&gate,Action::ReadEof,async || {
            let q=h.terminal(Some(boundary()));
            let success=q.results.iter().any(|row|row["status"]=="succeeded");
            let area=locked(&h.slot);
            let emitted=area.stream.as_ref().unwrap().events.iter().any(|packet|matches!(packet.event,Output::Compacted{..}));
            let applied=area.state.context_tokens==Some(1200);
            eprintln!("Z65 pending-terminal at={at} emitted={emitted} success={success} context_changed={applied}");
            accepted+=usize::from(emitted || success || applied);
        })).await.unwrap();
        h.no_extra_post().await;
        assert_eq!(locked(&h.slot).flushed[0], 1);
    }
    assert_eq!(accepted, 0);
}
