//! Drive the original reader, not apply(): a decoded frame can wait while the
//! leader exits, even though an unrelated process still holds stdout open.
use super::*;
use crate::providers::{Answer, Call, RequestSignal};

struct Run {
    tree: Tree,
    runtime: Arc<Runtimes>,
    store: Store,
    owner: Execution,
    tail: Uuid,
    _dir: tempfile::TempDir,
}

fn expect_byte(lease: &mut TcpStream, expected: u8) {
    let mut b = [0];
    lease.read_exact(&mut b).unwrap();
    assert_eq!(b, [expected]);
}

fn terminal(subtype: &str) -> Value {
    json!({"type":"result","uuid":Uuid::new_v4(),"subtype":subtype,"is_error":subtype!="success"})
}

fn user(parts: &[Value]) -> Value {
    json!({"type":"user","message":{"role":"user","content":parts}})
}

fn marker() -> Value {
    user(&[json!({"type":"text","text":"[Request interrupted by user]"})])
}

impl Run {
    fn start() -> Self {
        let (dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let runtime = Arc::new(controlled(separate, 8));
        let mut tree = Tree::start(&runtime, &store, &startup, key);
        let t = fifo::target(&runtime, &store, key);
        let submit = |text| {
            runtime
                .submit_text(&store, fifo::input(&store, t, text))
                .unwrap()
        };
        let owner = submit("hold").execution.unwrap();
        expect_byte(&mut tree.leader, b'U');
        fifo::saved(&store, t, |q| q.items[0]["phase"] == "written");
        let tail = submit("next");
        assert!(tail.execution.is_none());
        let q = store
            .session(key.0, key.1)
            .unwrap()
            .request_queue()
            .unwrap();
        assert_eq!(q.items.len(), 2);
        assert_eq!(q.items[0]["executionId"], json!(owner.execution_id));
        assert_eq!(q.items[0]["phase"], "written");
        assert!(q.results.is_empty() && locked(&tree.slot).matches(owner));
        Self {
            tree,
            runtime,
            store,
            owner,
            tail: tail.item_id,
            _dir: dir,
        }
    }

    fn send(&mut self, frames: &[Value]) {
        writeln!(self.tree.leader, "{}", json!(frames)).unwrap();
        expect_byte(&mut self.tree.leader, b'B');
    }

    fn park(&mut self, kind: &'static str, frames: &[Value]) -> mpsc::Sender<()> {
        let release = pause_reader(&self.tree, kind);
        self.send(frames);
        assert!(until(Instant::now() + START, || locked(&self.tree.slot)
            .read_gate
            .is_none()));
        release
    }

    fn exit(&mut self) -> Instant {
        self.tree.leader.write_all(b"X").unwrap();
        let limit = Instant::now() + START;
        assert!(until(limit, || ended(&mut self.tree.leader)));
        assert!(until(limit, || locked(&self.tree.slot).draining()));
        ping(&mut self.tree.holder);
        let mut slot = locked(&self.tree.slot);
        let seen = slot.exit_seen.unwrap();
        assert!(slot.owns_turn(self.owner) && !slot.matches(self.owner));
        assert!(slot.request.is_none() && !slot.state.execution_ready);
        assert!(!slot.owns_callback(&json!({"executionId":self.owner.execution_id})));
        assert!(slot.stream.as_ref().unwrap().outcome.is_none());
        let mut stale = terminal("cancelled");
        stale["session_id"] = json!(slot.process.as_ref().unwrap().session);
        slot.receive(self.owner.generation + 1, Ok(stale));
        assert!(slot.owns_turn(self.owner) && seen.elapsed() < process::EXIT_DRAIN);
        seen
    }

    fn queue(&self) -> Queue {
        let (project, area) = self.tree.key;
        self.store
            .session(project, area)
            .unwrap()
            .request_queue()
            .unwrap()
    }

    // Invalidate the slot separately from the execution. Releasing the holder
    // and reaping the original handle must never settle the same turn again.
    fn finish(&mut self, seen: Instant, expected: TurnOutcome, stopped: bool) {
        assert!(until(seen + Duration::from_millis(900), || {
            locked(&self.tree.slot).state.status == Status::Failed
        }));
        let q = self.queue();
        let fingerprint = q.fingerprint().unwrap();
        let (outcome, flushed, terminals, interrupted) = {
            let slot = locked(&self.tree.slot);
            assert!(slot.failed_process.is_some() && slot.process.is_none());
            let s = slot.stream.as_ref().unwrap();
            let terminals: Vec<_> = s
                .events
                .iter()
                .filter_map(|packet| {
                    assert_eq!(packet.owner, self.owner);
                    match packet.event {
                        Output::Terminal { outcome } => Some(outcome),
                        Output::Question { .. } | Output::Permission { .. } => {
                            panic!("late control")
                        }
                        _ => None,
                    }
                })
                .collect();
            (slot.state.outcome, slot.flushed, terminals, s.interrupted)
        };
        ping(&mut self.tree.holder);
        self.tree
            .holder
            .shutdown(std::net::Shutdown::Write)
            .unwrap();
        self.tree.gone(Instant::now(), RETIRE);
        assert!(self.runtime.shutdown());
        assert!(locked(&self.runtime.registry).reap_retry.is_empty());
        assert!(locked(&self.tree.slot).failed_process.is_none());
        assert!(self.queue().fingerprint().unwrap() == fingerprint);
        eprintln!(
            "Z54 outcome={outcome:?} interrupted={interrupted} flushed={flushed:?} results={} terminals={}",
            q.results.len(),
            terminals.len()
        );
        assert_eq!(flushed, [1, 1 + usize::from(stopped), 0]); // includes initialize
        assert_eq!(outcome, Some(expected));
        assert_eq!(terminals, [expected]);
        let tail = q.items.last().unwrap();
        assert_eq!(tail["itemId"], json!(self.tail));
        assert!(tail["state"] == "waiting" && tail["executionId"].is_null());
        assert!(q.paused.is_some() && q.pending_reports.is_empty());
        if expected == TurnOutcome::Unknown {
            assert!(q.results.is_empty() && q.items.len() == 2 && q.items[0]["state"] == "unknown");
            assert_eq!(q.items[0]["executionId"], json!(self.owner.execution_id));
        } else {
            assert!(q.head.is_none() && q.items.len() == 1 && q.results.len() == 1);
            assert_eq!(q.results[0]["executionId"], json!(self.owner.execution_id));
            assert_eq!(q.results[0]["status"], expected.name());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    Before,
    Buffered,
    Late,
    NoAck,
    NoMarker,
    Foreign,
    Lost,
}

async fn stop(case: Stop, expected: TurnOutcome) {
    let mut run = Run::start();
    let ack = case != Stop::NoAck;
    let observed = {
        let runtime = Arc::clone(&run.runtime);
        let mut stopping = std::pin::pin!(runtime.stop_execution(run.owner));
        tokio::select! { biased;
            _ = &mut stopping => panic!("stop returned before acknowledgement"),
            _ = std::future::ready(()) => (),
        }
        expect_byte(&mut run.tree.leader, b'I');
        if ack {
            run.tree.leader.write_all(b"A").unwrap();
            assert!(until(Instant::now() + START, || locked(&run.tree.slot)
                .interrupt
                .is_some_and(|(_, ok)| ok)));
        }
        // Keep the same stop future subscribed while driving the reader.
        let mut first = marker();
        if case == Stop::NoMarker || case == Stop::Lost {
            first = user(&[]);
        } else if case == Stop::Foreign {
            first["message"]["generation"] = json!(run.owner.generation + 1);
        }
        let end = terminal("error_during_execution");
        let mut frames = vec![first];
        if case == Stop::Lost {
            frames.push(json!({"type":"error"}));
        }
        let release = if case == Stop::Before {
            run.park("user", &frames).send(()).unwrap();
            assert!(until(Instant::now() + START, || locked(&run.tree.slot)
                .stream
                .as_ref()
                .unwrap()
                .interrupted));
            run.park("result", &[end.clone(), end])
        } else {
            frames.extend([end.clone(), end]);
            run.park("user", &frames)
        };
        assert_eq!(locked(&run.tree.slot).interrupt.unwrap().1, ack);
        let seen = run.exit();
        if case == Stop::Late {
            run.tree.status(Status::Failed);
            assert!(seen.elapsed() >= process::EXIT_DRAIN);
        }
        release.send(()).unwrap();
        let outcome = stopping.await;
        eprintln!(
            "Z54 {case:?} ack={ack} stop={outcome:?} after_exit_ms={}",
            seen.elapsed().as_millis()
        );
        (seen, outcome)
    };
    run.finish(observed.0, expected, true);
    assert_eq!(observed.1, Some(expected));
    let slot = locked(&run.tree.slot);
    assert_eq!(
        slot.stream.as_ref().unwrap().interrupted,
        matches!(case, Stop::Before | Stop::Buffered | Stop::NoAck)
    );
}

#[tokio::test]
async fn z54_marker_before_exit() {
    stop(Stop::Before, TurnOutcome::Cancelled).await;
}
#[tokio::test]
async fn z54_ack_then_buffered_marker() {
    stop(Stop::Buffered, TurnOutcome::Cancelled).await;
}
#[tokio::test]
async fn z54_missing_ack_is_not_consent() {
    stop(Stop::NoAck, TurnOutcome::Failed).await;
}
#[tokio::test]
async fn z54_missing_or_foreign_marker_and_transport_loss() {
    stop(Stop::NoMarker, TurnOutcome::Failed).await;
    stop(Stop::Foreign, TurnOutcome::Failed).await;
    stop(Stop::Lost, TurnOutcome::Unknown).await;
}
#[tokio::test]
async fn z54_late_marker_and_result_cannot_replace_review() {
    stop(Stop::Late, TurnOutcome::Unknown).await;
}
#[test]
fn z54_without_stop_only_explicit_cancellation_wins() {
    for (subtype, expected) in [
        ("error_during_execution", TurnOutcome::Failed),
        ("cancelled", TurnOutcome::Cancelled),
        ("interrupted", TurnOutcome::Cancelled),
    ] {
        let mut run = Run::start();
        let release = run.park("user", &[marker(), terminal(subtype)]);
        let seen = run.exit();
        release.send(()).unwrap();
        run.finish(seen, expected, false);
        assert!(!locked(&run.tree.slot).stream.as_ref().unwrap().interrupted);
    }
}

fn tools(standalone: bool) {
    let mut run = Run::start();
    let request = Uuid::new_v4();
    let msg = request.to_string();
    let root = locked(&run.tree.slot).state.cwd.clone().unwrap();
    let answer = Answer {
        calls: ["saved", "failed", "foreign", "single"]
            .into_iter()
            .map(|id| Call {
                id: id.into(),
                name: "Write".into(),
                arguments: json!({"file_path":root.join(format!("{id}.md")),"content":"fixture"}),
            })
            .collect(),
        ..Default::default()
    };
    {
        let mut slot = locked(&run.tree.slot);
        let s = slot.stream.as_mut().unwrap();
        s.observe_request(run.owner, request, None, false, RequestSignal::Sending);
        s.observe_request(
            run.owner,
            request,
            None,
            false,
            RequestSignal::Response(&msg),
        );
        s.prepare_writes(&answer.calls, &run.store).unwrap();
        s.bind_calls(request, &answer.calls, &run.store, false, None);
        s.observe_request(
            run.owner,
            request,
            None,
            false,
            RequestSignal::Completed(&answer),
        );
    }
    let echo: Vec<_> = answer
        .calls
        .iter()
        .map(|c| json!({"type":"tool_use","id":c.id,"name":c.name,"input":c.arguments}))
        .collect();
    run.send(&[json!({"type":"assistant","message":{"id":msg,"content":echo}})]);
    assert!(until(Instant::now() + START, || {
        locked(&run.tree.slot)
            .stream
            .as_ref()
            .unwrap()
            .events
            .iter()
            .filter(|p| {
                matches!(p.event, Output::Tool { input: Some(_), .. })
                    && p.model_request_id == Some(request)
            })
            .count()
            == 4
    }));
    for c in &answer.calls {
        fs::write(root.join(format!("{}.md", c.id)), "fixture").unwrap();
    }
    let result = |id: &str, failed: bool| json!({"type":"tool_result","tool_use_id":id,"is_error":failed,"content":"ok","modelRequestId":request});
    let single = result("single", false);
    let mut wrong_model = result("foreign", false);
    wrong_model["modelRequestId"] = json!(Uuid::new_v4());
    let mut child = result("saved", true);
    child["parent_tool_use_id"] = json!("other");
    let mut crossed = result("foreign", false);
    crossed["executionId"] = json!(Uuid::new_v4());
    let mut bad_session = user(&[result("foreign", false)]);
    bad_session["session_id"] = json!(Uuid::new_v4());
    let mut bad_queue = user(&[result("foreign", false)]);
    bad_queue["message"]["queueId"] = json!(Uuid::new_v4());
    let mut frames = vec![
        bad_session,
        bad_queue,
        user(&[
            child,
            wrong_model,
            crossed,
            result("saved", false),
            result("failed", true),
        ]),
    ];
    if standalone {
        frames.insert(0, single.clone());
    } else {
        frames.push(single.clone());
    }
    let end = terminal("success");
    frames.extend([
        user(&[single, result("saved",true), result("failed",false)]),
        json!({"type":"control_request","request_id":"denied","request":{"subtype":"can_use_tool","tool_name":"Read","input":{}}}),
        json!({"type":"control_request","request_id":"mcp","request":{"subtype":"mcp_message","server_name":"llsccaiTask","message":{"id":1,"method":"tools/list"}}}),
        end.clone(), end, user(&[result("foreign",false)]),
    ]);
    let release = run.park(if standalone { "tool_result" } else { "user" }, &frames);
    assert!(
        run.store
            .file_changes(run.owner.project_id)
            .unwrap()
            .is_empty()
    );
    let seen = run.exit();
    release.send(()).unwrap();
    run.finish(seen, TurnOutcome::Succeeded, false);
    let packets = locked(&run.tree.slot)
        .stream
        .as_ref()
        .unwrap()
        .events
        .clone();
    let results: Vec<_> = packets
        .iter()
        .filter_map(|p| match &p.event {
            Output::ToolResult { id, failed, .. } => {
                assert_eq!(p.model_request_id, Some(request));
                Some((id.as_str(), *failed))
            }
            _ => None,
        })
        .collect();
    let files = run.store.file_changes(run.owner.project_id).unwrap();
    eprintln!(
        "Z54 standalone={standalone} receipts={} files={}",
        results.len(),
        files.len()
    );
    assert_eq!(results.len(), 3);
    assert!(
        results.contains(&("saved", false))
            && results.contains(&("failed", true))
            && results.contains(&("single", false))
    );
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "saved.md");
    assert_eq!(files[0].chat_area, Some(run.owner.chat_area));
    assert!(
        run.store
            .file_change(run.owner.project_id, files[0].id)
            .unwrap()
            .can_undo
    );
}

#[test]
fn z54_buffered_user_preserves_verified_capture() {
    tools(false);
}
#[test]
fn z54_buffered_standalone_and_mixed_tool_results() {
    tools(true);
}

#[tokio::test]
async fn z69_close_again_after_acknowledged_stop_and_drain() {
    for has_result in [true, false] {
        let mut run = Run::start();
        let r = Arc::clone(&run.runtime);
        let id = run.tree.key.0;
        let mut stopping = Box::pin(r.stop_execution(run.owner));
        tokio::select! { biased;
            _ = &mut stopping => panic!("missing stop acknowledgement"),
            _ = std::future::ready(()) => (),
        }
        expect_byte(&mut run.tree.leader, b'I');
        run.tree.leader.write_all(b"A").unwrap();
        assert!(until(Instant::now() + START, || locked(&run.tree.slot)
            .interrupt
            .is_some_and(|(_, ack)| ack)));
        let mut frames = vec![marker()];
        if has_result {
            frames.extend([terminal("error_during_execution"), terminal("success")]);
        }
        let release = run.park("user", &frames);
        let seen = run.exit();
        release.send(()).unwrap();
        let expected = if has_result {
            TurnOutcome::Cancelled
        } else {
            TurnOutcome::Unknown
        };
        assert_eq!(stopping.await, Some(expected));
        run.tree.status(Status::Failed);
        let before = run.queue().fingerprint().unwrap();
        let mut old = None;
        for _ in 0..2 {
            let plan = r.begin_close(&run.store, id, CloseKind::Close).unwrap();
            if let Some(token) = old.replace(plan.intent.token) {
                assert_ne!(token, plan.intent.token);
                assert!(r.cancel_close(&run.store, id, token).is_err());
            }
            r.cancel_close(&run.store, id, plan.intent.token).unwrap();
            assert!(run.queue().fingerprint().unwrap() == before);
            assert_eq!(locked(&run.tree.slot).flushed, [1, 2, 0]);
        }
        run.finish(seen, expected, true);
        eprintln!("Z69 drain result={has_result} outcome={expected:?} closes=2 interrupt=1 tail=0");
    }
}
