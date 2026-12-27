//! Isolated controller fixtures. One loopback WebSocket is shared by the per-project
//! registrations, with the test driver (not the release build) providing the transport.
use super::reconnect::Wire;
use super::*;
use crate::remote::{Action, Office, link::Link, registration::Registration};
use std::{collections::HashSet, sync::Arc};

struct ProjectHost {
    reg: Registration,
    socket: Uuid,
    targets: [QueueTarget; 2],
}

struct Hub {
    wire: Wire,
    link: Option<Arc<Link>>,
    office: Office,
    runtime: Runtimes,
    store: Store,
    projects: Vec<ProjectHost>,
    _tmp: tempfile::TempDir,
}

impl Hub {
    async fn connect() -> Self {
        let port = std::env::var("ZONECODE_OFFICE_TEST_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let (tmp, store, projects, startup) = setup();
        let ids: Vec<_> = projects.iter().map(|p| p.project_id).collect();
        let office = Office::isolated_registration(port);
        let mut view = office
            .act(
                &store,
                office.snapshot().await.revision(),
                Action::Refresh {},
            )
            .await;
        // Creating a grant changes the account revision. Pin all registrations only
        // after the last grant, and reconcile all before the first status is sent.
        for &project_id in &ids {
            view = office
                .act(
                    &store,
                    view.revision(),
                    Action::Authorize {
                        project_id,
                        name: "a".into(),
                    },
                )
                .await;
        }
        let runtime = controlled(fixture, 12);
        let mut projects = Vec::new();
        for id in ids {
            runtime.open(&store, &startup, id);
            projects.push(ProjectHost {
                reg: office.registration(&store, id).await.unwrap(),
                socket: Uuid::nil(),
                targets: [Area::Main, Area::Parallel]
                    .map(|area| target(&runtime, &store, (id, area))),
            });
        }
        let mut hub = Self {
            wire: Wire::connect(),
            link: None,
            office,
            runtime,
            store,
            projects,
            _tmp: tmp,
        };
        hub.open().await;
        hub
    }

    async fn open(&mut self) {
        let link = self.wire.dial(&self.office, false).await;
        for p in &mut self.projects {
            p.socket = self.wire.mount(&link, &p.reg);
        }
        self.link = Some(link);
    }

    fn close(&mut self) {
        for p in &mut self.projects {
            p.reg
                .release_viewers(&self.store, &self.runtime, p.socket)
                .unwrap();
        }
        assert_eq!(self.exchange(json!({"type":"close"}))["closed"], true);
    }

    fn exchange(&mut self, msg: Value) -> Value {
        serde_json::from_slice(&self.wire.exchange(&msg)).unwrap()
    }

    fn target(&self, lane: usize) -> QueueTarget {
        self.projects[lane / 2].targets[lane % 2]
    }

    fn probe(&mut self, lane: usize) -> Value {
        let t = self.target(lane);
        let p = &mut self.projects[lane / 2];
        p.reg
            .status(p.socket, &self.store, &self.runtime, t, true)
            .unwrap()
    }

    fn status(&mut self, lane: usize) -> Value {
        let t = self.target(lane);
        let status = self.probe(lane);
        let p = &mut self.projects[lane / 2];
        let raw = self
            .wire
            .exchange(&json!({"type":"status","lane":lane,"body":status}));
        assert_eq!(p.reg.registered(p.socket, &raw), Ok(t.chat_area));
        status
    }

    async fn request(&mut self, lane: usize, queue: Value) -> Value {
        let raw = self
            .wire
            .exchange(&json!({"type":"request","lane":lane,"queue":queue}));
        let p = &mut self.projects[lane / 2];
        let reply = p
            .reg
            .handle(p.socket, &self.office, &self.store, &self.runtime, &raw)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(reply["code"], "");
        reply
    }

    fn deliver(&mut self, reply: &Value) {
        let result = self.exchange(reply.clone());
        assert_eq!(result["requestId"], reply["requestId"]);
        assert_eq!(result["code"], "");
        assert_eq!(result["queue"], reply["queue"]);
    }

    async fn call(&mut self, lane: usize, queue: Value) -> Value {
        let reply = self.request(lane, queue).await;
        self.deliver(&reply);
        reply["queue"].clone()
    }

    async fn read(&mut self, lane: usize) -> Value {
        self.call(lane, json!({"op":"read"})).await["snapshot"].clone()
    }
}

#[tokio::test]
#[ignore = "requires npm run test:remote-hub -- --case=routes"]
async fn controller_hub_routes() {
    let mut hub = Hub::connect().await;
    let mut queues = Vec::new();
    for lane in 0..4 {
        hub.status(lane);
        let snapshot = hub.read(lane).await;
        let id = snapshot["queueId"].as_str().unwrap().to_owned();
        assert!(!queues.contains(&id));
        queues.push(id);
    }
    let mut items = HashSet::new();
    let mut runs = HashSet::new();
    for area in 0..2 {
        let mut held = Vec::new();
        for lane in [area, area + 2] {
            let text = format!("hub-{lane}");
            let id = Uuid::new_v4();
            let reply = hub
                .request(
                    lane,
                    json!({"op":"submit", "queueId":queues[lane],
                "submissionId":id,"draftRevision":1,"prompt":text}),
                )
                .await;
            let item = reply["queue"]["receipt"]["itemId"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(items.insert(item.clone()));
            assert_eq!(reply["queue"]["receipt"]["submissionId"], json!(id));
            held.push((lane, reply, item, text, id));
        }
        for (lane, reply, item, text, id) in held.into_iter().rev() {
            hub.deliver(&reply);
            let t = hub.target(lane);
            let q = saved(&hub.store, t, |q| q.results.len() == 1);
            assert!(q.items.is_empty() && q.head.is_none());
            assert_eq!(q.submissions.len(), 1);
            let submission = &q.submissions[0];
            let exec: Execution = serde_json::from_value(submission["execution"].clone()).unwrap();
            assert_eq!(
                (exec.project_id, exec.chat_area),
                (t.project_id, t.chat_area)
            );
            assert!(runs.insert(exec.execution_id));
            assert_eq!(submission["clientSubmission"], json!(id));
            assert_eq!(submission["itemId"], item);
            assert_eq!(q.results[0]["itemId"], item);
            assert_eq!(q.results[0]["executionId"], json!(exec.execution_id));
            assert_eq!(q.results[0]["status"], "succeeded");
            assert_eq!(received(&hub.runtime, &hub.store, t), [text]);
            let log = fs::read_to_string(
                profile(&hub.store, (t.project_id, t.chat_area)).join("received.jsonl"),
            )
            .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(log.trim()).unwrap()["executionId"],
                json!(exec.execution_id)
            );
            hub.exchange(json!({"type":"verified","lane":lane,"itemId":item,"runId":exec.execution_id,
                "saved":q.submissions.len(), "inputs":log.lines().count(), "terminal":q.results.len()}));
        }
    }
    hub.close();
    for p in &hub.projects {
        report_controller_inputs(&hub.store, p.targets[0].project_id);
    }
    hub.runtime.shutdown();
}

// Generate intermediate probes locally, without sending them. Only the explicit
// sequence checkpoints travel on the socket. These are deliberately chosen
// test inputs, not evidence of a connection-level sequence allocator.
fn checkpoint(hub: &mut Hub, lane: usize, seq: u64) -> Value {
    for _ in 0..seq {
        let status = hub.probe(lane);
        if status["seq"] == seq {
            return status;
        }
    }
    panic!("missed status checkpoint");
}

/// D04 on a real connection. A is closed and opened again while two of its requests are on their way and B's viewer is in
/// the middle of an edit. The first status of the new opening counts; whatever is late for the old one does not.
#[tokio::test]
#[ignore = "requires npm run test:remote-hub -- --case=remount"]
async fn controller_hub_remount() {
    use crate::remote::Issue;
    let mut hub = Hub::connect().await;
    let link = hub.link.clone().unwrap();
    let mut old_ack = Vec::new();
    for (lane, seq) in [(1, 86), (0, 87), (3, 102), (2, 103)] {
        let status = checkpoint(&mut hub, lane, seq);
        let raw = hub
            .wire
            .exchange(&json!({"type":"status","lane":lane,"body":status}));
        let p = &mut hub.projects[lane / 2];
        assert_eq!(
            p.reg.registered(p.socket, &raw),
            Ok(p.targets[lane % 2].chat_area)
        );
        if lane == 0 {
            old_ack = raw;
        }
    }
    let kept = hub.projects[1].socket;
    let snap = hub.read(2).await;
    let queue = &snap["queueId"];
    hub.call(
        2,
        json!({"op":"pause","queueId":queue,"queueVersion":snap["version"]}),
    )
    .await;
    let waiting = hub
        .call(
            2,
            json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"fixture-waiting"}),
        )
        .await;
    let item = &waiting["receipt"]["itemId"];
    hub.call(
        2,
        json!({"op":"begin","queueId":queue,"itemId":item,"itemRevision":1}),
    )
    .await;

    // One request to A is answered but not sent yet, another one has only arrived.
    hub.read(0).await;
    let held = hub.request(0, json!({"op":"read"})).await;
    let unread = hub
        .wire
        .exchange(&json!({"type":"request","lane":1,"queue":{"op":"read"}}));
    let p = &mut hub.projects[0];
    let old = p.socket;
    let detach = p.reg.detach(old).unwrap();
    p.reg
        .release_viewers(&hub.store, &hub.runtime, old)
        .unwrap();
    let raw = hub.wire.exchange(detach.frame());
    assert_eq!(detach.answered(&raw).as_deref(), Ok(""));
    p.socket = hub.wire.mount(&link, &p.reg);
    assert_ne!(p.socket, old);
    assert_eq!(p.reg.registered(p.socket, &old_ack), Err(Issue::Stale));
    assert_eq!(p.reg.attached(p.socket, &raw), Err(Issue::Stale));
    let late = p
        .reg
        .handle(p.socket, &hub.office, &hub.store, &hub.runtime, &unread)
        .await;
    assert_eq!(late.err(), Some(Issue::Stale));

    let first = hub.status(0);
    assert_eq!(
        (&first["seq"], &first["mountId"]),
        (&json!(104), &json!("2"))
    );
    hub.exchange(json!({"type":"late","body":held}));
    hub.status(1);
    let snap = hub.read(0).await;
    hub.call(
        0,
        json!({"op":"pause","queueId":snap["queueId"],"queueVersion":snap["version"]}),
    )
    .await;

    assert_eq!(hub.projects[1].socket, kept);
    hub.status(2);
    let edited = hub
        .call(
            2,
            json!({"op":"save","queueId":queue,"itemId":item,"itemRevision":2,"prompt":"fixture-edited"}),
        )
        .await;
    assert_eq!(edited["itemRevision"], 3);
    hub.call(
        2,
        json!({"op":"remove","queueId":queue,"itemId":item,"itemRevision":3}),
    )
    .await;
    hub.exchange(json!({"type":"editChecked","lane":2,"itemId":item}));
    hub.close();
    for p in &hub.projects {
        for t in p.targets {
            let q = hub
                .store
                .session(t.project_id, t.chat_area)
                .unwrap()
                .queue()
                .unwrap();
            assert!(q.items.is_empty() && q.results.is_empty());
        }
        report_controller_inputs(&hub.store, p.targets[0].project_id);
    }
    hub.runtime.shutdown();
}
