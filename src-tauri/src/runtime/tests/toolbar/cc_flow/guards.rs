//! A real process holds each input; only these tests supply the SDK grants and
//! terminal frames. Time is advanced at the native ticket boundary, not in JS.
use super::*;
use crate::providers::Call;
use QueueAction::*;

mod early;
mod projections;
mod recovery;
mod settlement;

struct Gated {
    r: Runtimes,
    store: Store,
    startup: Startup,
    key: Key,
    t: QueueTarget,
    id: Uuid,
    _dir: tempfile::TempDir,
}
impl Gated {
    fn new() -> Self {
        let g = Self::pending("@llsccai-task fixture-gated", true);
        assert!(g.tool(task_mcp::CREATE, proposal("")));
        assert!(g.view()["items"][0]["plan"].is_null());
        g.finish("success");
        assert_eq!(g.view()["items"][0]["flowDone"], 0);
        g
    }
    fn pending(text: &str, workflow: bool) -> Self {
        let (dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let t = target(&r, &store, key);
        let mut req = input(&store, t, text);
        req.workflow = workflow;
        let id = r.submit_text(&store, req).unwrap().item_id;
        let g = Self {
            r,
            store,
            startup,
            key,
            t,
            id,
            _dir: dir,
        };
        g.written(1);
        g
    }
    fn slot(&self) -> Arc<Mutex<Instance>> {
        locked(&self.r.registry).slots[&self.key].clone()
    }
    fn q(&self) -> Queue {
        self.store
            .session(self.key.0, self.key.1)
            .unwrap()
            .queue()
            .unwrap()
    }
    fn view(&self) -> Value {
        let mut q = self
            .startup
            .view(&self.store, self.key.0, self.key.1)
            .unwrap()
            .queue;
        self.r.overlay_flow_delay(self.key.0, self.key.1, &mut q);
        json!(q)
    }
    fn frames(&self) -> Vec<String> {
        fs::read_to_string(profile(&self.store, self.key).join("received.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|s| {
                serde_json::from_str::<Value>(s).unwrap()["text"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    }
    fn written(&self, n: usize) {
        saved(&self.store, self.t, |q| q.items[0]["phase"] == "written");
        let end = Instant::now() + Duration::from_secs(3);
        while self.frames().len() < n {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(self.frames().len(), n);
    }
    fn tool(&self, name: &str, args: Value) -> bool {
        let slot = self.slot();
        let mut area = locked(&slot);
        let id = Uuid::new_v4().to_string();
        let params = json!({"name":name,"arguments":args,"_meta":{"claudecode/toolUseId":id}});
        use crate::providers::{Answer, RequestSignal};
        let stream = area.stream.as_mut().unwrap();
        let request = Uuid::new_v4();
        let answer = Answer {
            calls: vec![Call {
                id,
                name: format!("{}{name}", task_mcp::PREFIX),
                arguments: args,
            }],
            ..Answer::default()
        };
        stream.observe_request(stream.owner, request, None, false, RequestSignal::Sending);
        stream.grant_tasks(request, &answer.calls).unwrap();
        stream.observe_request(
            stream.owner,
            request,
            None,
            false,
            RequestSignal::Completed(&answer),
        );
        stream.task_delivery = None;
        let mut stale = params.clone();
        stale["_meta"]["claudecode/toolUseId"] = json!("wrong-id");
        assert!(area.invoke_task_tool(&stale).is_err());
        let ok = area.invoke_task_tool(&params).is_ok();
        assert!(area.invoke_task_tool(&params).is_err());
        ok
    }
    fn finish(&self, kind: &str) {
        let slot = self.slot();
        let mut area = locked(&slot);
        let frame = json!({"type":"result","executionId":area.current,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session,"is_error":kind!="success","subtype":kind});
        area.apply(&frame).unwrap();
        // A duplicate after teardown is filtered by the actual reader.
        let generation = area.state.generation;
        if area.process.is_none() {
            area.receive(generation, Ok(frame));
        } else {
            area.apply(&frame).unwrap();
        }
    }
    fn epoch(&self) -> Uuid {
        serde_json::from_value(self.q().items[0]["continuation"]["epoch"].clone()).unwrap()
    }
    fn tick(&self, epoch: Uuid) {
        let slot = self.slot();
        let mut area = locked(&slot);
        let future = Instant::now() + Duration::from_secs(10);
        area.wake_flow(epoch, future).unwrap();
        area.wake_flow(epoch, future).unwrap();
    }
    fn next(&self, n: usize) {
        let epoch = self.epoch();
        let before = self.q().version;
        let slot = self.slot();
        {
            let mut area = locked(&slot);
            area.wake_flow(epoch, Instant::now()).unwrap();
            area.advance(&self.store).unwrap();
        }
        self.tick(Uuid::new_v4());
        assert_eq!(self.q().version, before);
        self.tick(epoch);
        self.written(n);
    }
    fn action(&self, a: QueueAction) -> bool {
        self.r.change_queue(&self.store, self.t, a).is_ok()
    }
    fn tail(&self) {
        self.r
            .submit_text(&self.store, input(&self.store, self.t, "tail"))
            .unwrap();
    }
    fn resume(&self, step: &str) -> QueueAction {
        let q = self.q();
        ResumeFlow {
            item_id: self.id,
            revision: q.items[0]["revision"].as_u64().unwrap(),
            step_id: Some(step.into()),
            version: q.version,
        }
    }
}

#[test]
fn z41_isolation_hides_only_the_live_countdown() {
    for poison_registry in [true, false] {
        let g = Gated::new();
        let before = g.q();
        let mut view = g.startup.view(&g.store, g.key.0, g.key.1).unwrap().queue;
        let stored = view.items[0].flow_status.clone().unwrap();
        g.r.overlay_flow_delay(g.key.0, g.key.1, &mut view);
        assert!(view.items[0].flow_status.as_ref().unwrap()["remainingMs"].is_u64());
        if poison_registry {
            crate::runtime::tests::poison::interrupt(&g.r.registry);
        } else {
            locked(&g.r.registry).seal();
        }
        assert!(g.r.states().is_empty());
        let fresh = g.view();
        g.r.overlay_flow_delay(g.key.0, g.key.1, &mut view);
        assert_eq!(fresh["items"][0]["flowStatus"], stored);
        assert_eq!(view.items[0].flow_status.as_ref(), Some(&stored));
        assert!(g.q().fingerprint().unwrap() == before.fingerprint().unwrap());
        assert_eq!(g.frames().len(), 1);
        assert!(g.r.shutdown());
    }
}

#[test]
fn z48_maintenance_keeps_the_pending_retry() {
    for success in [false, true] {
        let g = Gated::new();
        for n in 2..=3 {
            g.next(n);
            g.finish("success");
        }
        assert_eq!(g.q().items[0]["continuation"]["retriesUsed"], 1);
        g.store
            .change_policy(g.key.0, g.key.1, PolicyChange::AutoCompact(true))
            .unwrap();
        fs::write(profile(&g.store, g.key).join("hold-compact"), []).unwrap();
        locked(&g.slot()).state.context_tokens = Some(1_000_000);
        g.next(4);
        let q = g.q();
        assert_eq!(q.items[0]["autoCompacting"], true);
        assert!(q.items[0].get("flowAttempt").is_none());
        assert_eq!(q.items[0]["continuation"]["retriesUsed"], 1);
        if success {
            let slot = g.slot();
            let mut area = locked(&slot);
            let event = json!({"type":"system","subtype":"compact_boundary","executionId":area.current,"session_id":area.process.as_ref().unwrap().session,"compact_metadata":{"pre_tokens":170000,"post_tokens":1200}});
            area.apply(&event).unwrap();
        }
        g.finish("success");
        let saved = g.q();
        assert_eq!(saved.items[0]["flowDone"], 0);
        assert_eq!(saved.items[0]["continuation"]["retriesUsed"], 1);
        assert_eq!(saved.submissions[0]["attempts"][3]["compaction"], true);
        assert!(
            saved.submissions[0]["attempts"][3]
                .get("retriesUsed")
                .is_none()
        );
        assert_eq!(g.frames().len(), 4);
        if success {
            assert!(saved.paused.is_none());
            g.next(5);
        } else {
            assert_eq!(saved.paused.as_deref(), Some("failed"));
            g.tick(g.epoch());
            assert_eq!(g.frames().len(), 4);
            g.store
                .change_policy(g.key.0, g.key.1, PolicyChange::AutoCompact(false))
                .unwrap();
            assert!(g.action(g.resume(IDS[0])));
            g.written(5);
        }
        assert_eq!(g.q().items[0]["flowAttempt"]["retriesUsed"], 2);
        assert!(g.r.shutdown());
    }
}

#[test]
fn budget_wrong_id_tail_and_manual_resume() {
    let g = Gated::new();
    g.next(2);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
    g.finish("success");
    let epoch = g.epoch();
    g.tail();
    assert_eq!(epoch, g.epoch());
    assert_eq!(g.frames().len(), 2);
    for n in 0..4 {
        g.next(n + 3);
        let q = g.q();
        assert_eq!(q.items[0]["flowAttempt"]["retriesUsed"], n);
        assert!(g.frames().last().unwrap().contains("taskId: \"reply-two\""));
        if n != 1 {
            let update = if n == 2 {
                json!({"updates":[{"taskId":IDS[1],"status":"pending"}]})
            } else {
                completion("2")
            };
            assert!(!g.tool(task_mcp::UPDATE, update));
        }
        g.finish("success");
        let view = g.view();
        assert_eq!(view["items"][0]["flowDone"], 1);
        assert_eq!(view["batch"]["completed"], 0);
        assert_eq!(view["items"][0]["flowStatus"]["retriesUsed"], n);
        if n < 3 {
            assert!(
                view["items"][0]["flowStatus"]["remainingMs"]
                    .as_u64()
                    .is_some_and(|v| v > 0 && v <= 4000)
            );
        }
    }
    let q = g.q();
    assert!(q.results.is_empty());
    assert_eq!(q.items.len(), 2);
    assert_eq!(q.paused.as_deref(), Some("noProgress"));
    assert_eq!(q.submissions[0]["attempts"].as_array().unwrap().len(), 6);
    assert!(locked(&g.slot()).flow_ticket.is_none());
    g.tick(g.epoch());
    assert!(!g.action(Resume { version: q.version }));
    assert!(!g.action(g.resume("2")));
    let stale = g.resume(IDS[1]);
    g.tail();
    assert!(!g.action(stale));
    assert_eq!(g.frames().len(), 6);
    println!("1/3, attempts=6 (plan + first step + second step x4), tail writes=0");
    assert!(g.action(g.resume(IDS[1])));
    g.written(7);
    assert_eq!(g.q().items[0]["flowAttempt"]["retriesUsed"], 0);
    assert_eq!(g.q().items[0]["itemId"], json!(g.id));
    assert_eq!(g.frames()[6], g.frames()[5]);
}

#[test]
fn paused_clear_preserves_tail_and_cancels_the_only_ticket() {
    let g = Gated::new();
    g.tail();
    let epoch = g.epoch();
    assert!(g.action(Pause {
        version: g.q().version
    }));
    g.tick(epoch);
    let q = g.q();
    let revision = q.items[0]["revision"].as_u64().unwrap();
    assert!(!g.action(Remove {
        item_id: g.id,
        revision
    }));
    assert!(g.action(ClearFlow {
        item_id: g.id,
        revision,
        version: q.version
    }));
    g.tick(epoch);
    assert_eq!(g.frames().len(), 1);
    assert!(locked(&g.slot()).flow_ticket.is_none());
    let q = g.q();
    assert_eq!(q.items[0]["text"], "tail");
    assert_eq!(q.paused.as_deref(), Some("manual"));
}

#[test]
fn disconnect_after_proposal_does_not_commit_or_replay() {
    let g = Gated::new();
    g.next(2);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
    g.finish("success");
    g.next(3);
    g.tail();
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[1])));
    assert_eq!(
        g.view()["items"][0]["plan"]["tasks"][1]["status"],
        "pending"
    );
    locked(&g.slot()).receive(g.t.generation, Err(Failure::Exited));
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(q.items[0]["flowDone"], 1);
    assert_eq!(q.items[0]["plan"]["tasks"][1]["status"], "pending");
    assert!(q.results.is_empty());
    assert!(locked(&g.slot()).flow_ticket.is_none());
    assert!(!g.action(g.resume(IDS[1])));
    let execution_id = serde_json::from_value(q.items[0]["executionId"].clone()).unwrap();
    assert!(g.action(RetryStep {
        version: q.version,
        execution_id
    }));
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    assert_eq!(g.q().items[0]["flowDone"], 1);
    assert_eq!(g.frames().len(), 3);
}

#[test]
fn long_tool_cannot_be_timed_out_into_another_execution() {
    let g = Gated::new();
    let expired = g.epoch();
    g.next(2);
    g.tail();
    let slot = g.slot();
    locked(&slot).stream.as_mut().unwrap().push(Output::Tool {
        segment: 0,
        id: "write".into(),
        name: "Write".into(),
        input: None,
    });
    thread::sleep(Duration::from_millis(4100));
    g.tick(expired);
    assert_eq!(g.frames().len(), 2);
    assert_eq!(g.q().items[0]["state"], "running");
    locked(&slot)
        .stream
        .as_mut()
        .unwrap()
        .push(Output::ToolResult {
            segment: 0,
            id: "write".into(),
            failed: false,
            content: json!("ok"),
        });
    g.finish("success");
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(q.items[0]["physicalOutcome"], "succeeded");
    assert!(locked(&slot).flow_ticket.is_none());
    assert!(!g.action(Resume { version: q.version }));
    assert_eq!(g.frames().len(), 2);
}

#[test]
fn hold_rejected_cancelled_and_denied_attempts() {
    for kind in ["error_during_execution", "cancelled", "denied", "conflict"] {
        let g = Gated::new();
        g.next(2);
        let slot = g.slot();
        match kind {
            "denied" => locked(&slot).stream.as_mut().unwrap().push(Output::Closed {
                request_id: "permission".into(),
                resolution: Resolution::Denied,
            }),
            "conflict" => locked(&slot).stream.as_mut().unwrap().trace.conflict = true,
            _ => assert!(g.tool(task_mcp::UPDATE, completion(IDS[0]))),
        }
        g.finish(if matches!(kind, "denied" | "conflict") {
            "success"
        } else {
            kind
        });
        let q = g.q();
        assert!(
            q.paused.is_some(),
            "unconfirmed {kind} may not schedule another step"
        );
        assert!(locked(&slot).flow_ticket.is_none());
        assert!(q.results.is_empty());
        assert_eq!(q.items[0]["flowDone"], 0);
        assert_eq!(q.items[0]["plan"]["tasks"][0]["status"], "pending");
        assert_eq!(g.frames().len(), 2);
    }
}

#[test]
fn failed_commit_cannot_be_promoted_during_close() {
    use crate::storage::tests::{Fault, failing};
    let g = Gated::new();
    g.next(2);
    assert!(g.tool(task_mcp::UPDATE, completion(IDS[0])));
    let owner = g.q().items[0]["executionId"].clone();
    failing("queue.json", Fault::Replace, || {
        g.finish("success");
        if locked(&g.slot()).state.outcome == Some(TurnOutcome::Unknown) {
            Err(crate::storage::Error::DurabilityUncertain)
        } else {
            Ok(())
        }
    });
    let plan =
        g.r.begin_close(&g.store, g.key.0, crate::storage::CloseKind::Close)
            .unwrap();
    let q = g.q();
    assert_eq!(q.items[0]["flowDone"], 0);
    assert_eq!(q.items[0]["executionId"], owner);
    assert_eq!(q.items[0]["state"], "unknown");
    assert!(q.results.is_empty());
    assert!(locked(&g.slot()).flow_ticket.is_none());
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
    assert_eq!(g.frames().len(), 2);
}

#[test]
fn close_and_restart_do_not_restore_a_timer() {
    let g = Gated::new();
    let epoch = g.epoch();
    let plan =
        g.r.begin_close(&g.store, g.key.0, crate::storage::CloseKind::Close)
            .unwrap();
    g.tick(epoch);
    g.r.cancel_close(&g.store, g.key.0, plan.intent.token)
        .unwrap();
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    assert!(g.action(g.resume(IDS[0])));
    g.written(2);
    g.finish("success");
    let q = g.q();
    assert_eq!(q.items[0]["continuation"]["reason"], "retry");
    g.r.shutdown();
    let startup = g.store.recover_open().unwrap();
    let new = controlled(fixture, 5);
    new.open(&g.store, &startup, g.key.0);
    ready(&new, g.key);
    let view = startup.view(&g.store, g.key.0, g.key.1).unwrap();
    assert_eq!(view.queue.paused.as_deref(), Some("restarted"));
    assert!(
        locked(&locked(&new.registry).slots[&g.key])
            .flow_ticket
            .is_none()
    );
    assert_eq!(g.frames().len(), 2);
    new.shutdown();
}
