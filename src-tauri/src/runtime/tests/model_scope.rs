//! Two live, held process slots and disposable loopback upstreams. No user credentials or real model calls.
use super::*;
use crate::{
    providers::{BoundRequest, Failure as ModelFailure, ModelRole},
    storage::{
        AreaPolicy, Effort, ModelChoices, Permission, PolicyChange, ProviderEdit, ProviderRow,
    },
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::mpsc,
};
use tokio::sync::{oneshot, watch};

/// Capture one POST and withhold its response until the test permits completion.
fn upstream(
    listener: TcpListener,
    protocol: &str,
) -> (
    oneshot::Receiver<(String, Value)>,
    mpsc::Sender<()>,
    thread::JoinHandle<()>,
) {
    let (observed, received) = oneshot::channel();
    let (release, gate) = mpsc::channel();
    let response = match protocol {
        "anthropic" => json!({"type":"message","role":"assistant","content":[{"type":"text","text":"OK"}],"stop_reason":"end_turn"}),
        "openai-compatible" => json!({"choices":[{"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}),
        "v1-response" => json!({"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"OK"}]}]}),
        _ => panic!("unsupported fixture"),
    }.to_string();
    let worker = thread::spawn(move || {
        let (mut stream, peer) = listener.accept().unwrap();
        assert!(peer.ip().is_loopback());
        stream
            .set_read_timeout(Some(Duration::from_secs(8)))
            .unwrap();
        let mut reader = BufReader::new(&stream);
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.to_lowercase().strip_prefix("content-length: ") {
                length = n.trim().parse().unwrap();
            }
        }
        assert!((1..65536).contains(&length));
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        observed
            .send((first, serde_json::from_slice(&body).unwrap()))
            .unwrap();
        gate.recv_timeout(Duration::from_secs(10)).unwrap();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
    });
    (received, release, worker)
}

/// Import three enabled providers with overlapping model names into an isolated application directory.
fn catalog(store: &Store, dir: &Path, endpoints: &[TcpListener; 3]) -> Vec<ProviderRow> {
    let entries = ["anthropic", "openai-compatible", "v1-response"].into_iter().zip(endpoints).map(|(protocol, listener)| {
        json!({"id":protocol,"name":protocol,"apiType":protocol,"baseUrl":format!("http://{}/v1",listener.local_addr().unwrap()),
            "models":[{"modelId":"shared"},{"modelId":"flow"},{"modelId":"next"}]})
    }).collect::<Vec<_>>();
    let source = dir.join("export.json");
    let data = json!({"version":1,"providers":entries,"currentModel":{"providerId":"anthropic","modelId":"shared"}}).to_string();
    fs::write(&source, &data).unwrap();
    let preview = store.preview_export(&source).unwrap();
    store.import_export(&preview, preview.token).unwrap();
    assert_eq!(fs::read_to_string(source).unwrap(), data);
    store.provider_rows().unwrap()
}

/// Make a choice using the same provider/name pair representation as the desktop picker.
fn choice(normal: &ProviderRow, name: &str, flow: Option<&ProviderRow>) -> ModelChoices {
    serde_json::from_value(json!({"normal":{"providerId":normal.id,"modelId":name},
        "taskFlow":flow.map(|p| json!({"providerId":p.id,"modelId":"flow"})),"compaction":null}))
    .unwrap()
}

/// Keep the cancellation sender alive through the real native HTTP request.
async fn send(request: BoundRequest) {
    let (_sender, cancel) = watch::channel(false);
    let reply = tokio::time::timeout(
        Duration::from_secs(10),
        request.send(&[], false, 32, cancel, |_| {}),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(reply.text, "OK");
}

/// Wait for the socket to observe a real request rather than assuming spawn or queue acceptance implies delivery.
async fn observed(rx: oneshot::Receiver<(String, Value)>, route: &str) -> Value {
    let (first, body) = tokio::time::timeout(Duration::from_secs(6), rx)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first, format!("POST /v1/{route} HTTP/1.1\r\n"));
    assert!(body.get("permissionMode").is_none() && body.get("autoCompact").is_none());
    body
}

/// Verify inheritance, cold reload, an in-flight edit, cross-area isolation and rejection of disabled targets.
#[tokio::test]
async fn independent_native_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let store = Store::open(&root).unwrap();
    let [a, b] = ["first", "second"].map(|dir| {
        let path = tmp.path().join(dir).join("website");
        fs::create_dir_all(&path).unwrap();
        store.register(&path).unwrap().project_id
    });
    let main = (a, Area::Main);
    let parallel = (a, Area::Parallel);
    let other = (b, Area::Main);
    assert!(matches!(
        BoundRequest::prepare(&store, main, ModelRole::Normal, "unavailable"),
        Err(ModelFailure::Configuration)
    ));
    let sockets = std::array::from_fn(|_| TcpListener::bind("127.0.0.1:0").unwrap());
    let rows = catalog(&store, tmp.path(), &sockets);
    let [first, second, third] = &sockets;
    let revision = rows[0].revision;
    let initial = BoundRequest::prepare(&store, other, ModelRole::TaskFlow, "not sent").unwrap();
    assert_eq!(
        initial.identity(),
        (b, Area::Main, ModelRole::TaskFlow, rows[0].id, "shared")
    );
    assert_eq!(initial.policy(), AreaPolicy::default());
    let left = choice(&rows[0], "shared", Some(&rows[1]));
    let right = choice(&rows[1], "shared", Some(&rows[2]));
    store.choose_models(a, main.1, &left, revision).unwrap();
    store
        .choose_models(a, parallel.1, &right, revision)
        .unwrap();
    for change in [
        PolicyChange::ReasoningEffort(Effort::Xhigh),
        PolicyChange::PermissionMode(Permission::BypassPermissions),
        PolicyChange::AutoCompact(true),
    ] {
        store.change_policy(a, main.1, change).unwrap();
    }
    store
        .change_policy(a, parallel.1, PolicyChange::ReasoningEffort(Effort::Low))
        .unwrap();
    drop(store);
    let store = Store::open(&root).unwrap();
    let startup = store.recover_open().unwrap();
    let left_view = startup.view(&store, a, main.1).unwrap();
    let right_view = startup.view(&store, a, parallel.1).unwrap();
    assert_eq!(left_view.selection.as_ref(), Some(&left));
    assert_eq!(right_view.selection.as_ref(), Some(&right));
    assert_eq!(
        left_view.policy,
        Some(AreaPolicy {
            reasoning_effort: Effort::Xhigh,
            permission_mode: Permission::BypassPermissions,
            auto_compact: true,
            subagents: false,
        })
    );
    assert_eq!(
        right_view.policy,
        Some(AreaPolicy {
            reasoning_effort: Effort::Low,
            ..Default::default()
        })
    );
    let runtime = controlled(fixture, 15);
    runtime.open(&store, &startup, a);
    let m = wait(&runtime, main, Status::Idle);
    let p = wait(&runtime, parallel, Status::Idle);
    assert_ne!(m.pid, p.pid);
    let execution = claim(&store, main, "scope:main");
    assert!(runtime.accept_claim(&store, main, m.generation, execution));
    assert!(
        runtime
            .take_request(main, m.generation + 1, execution)
            .is_none()
    );
    assert!(
        runtime
            .take_request(parallel, p.generation, execution)
            .is_none()
    );
    let frozen = runtime.take_request(main, m.generation, execution).unwrap();
    assert!(
        runtime
            .take_request(main, m.generation, execution)
            .is_none()
    );
    assert_eq!(Some(frozen.policy()), left_view.policy);
    let (rx, release, worker) = upstream(first.try_clone().unwrap(), "anthropic");
    let flight = tokio::spawn(send(frozen));
    let old = observed(rx, "messages").await;
    assert_eq!(old["model"], "shared");
    assert_eq!(old["messages"][0]["content"], "scope:main");
    assert_eq!(old["output_config"]["effort"], "max");
    store
        .choose_models(
            a,
            main.1,
            &choice(&rows[1], "next", Some(&rows[0])),
            revision,
        )
        .unwrap();
    store
        .change_policy(a, main.1, PolicyChange::ReasoningEffort(Effort::High))
        .unwrap();
    store
        .change_policy(a, main.1, PolicyChange::AutoCompact(false))
        .unwrap();
    let exec = claim(&store, parallel, "scope:parallel-flow");
    let session = store.session(a, parallel.1).unwrap();
    let mut queue = session.queue().unwrap();
    queue.version += 1;
    queue.items[0]["modelRole"] = json!("taskFlow");
    session.save_queue(&queue).unwrap();
    assert!(runtime.accept_claim(&store, parallel, p.generation, exec));
    let peer = runtime.take_request(parallel, p.generation, exec).unwrap();
    assert_eq!(
        peer.identity(),
        (a, parallel.1, ModelRole::TaskFlow, rows[2].id, "flow")
    );
    assert_eq!(Some(peer.policy()), right_view.policy);
    let (rx, finish, listener) = upstream(third.try_clone().unwrap(), "v1-response");
    let task = tokio::spawn(send(peer));
    let body = observed(rx, "responses").await;
    assert_eq!(body["input"], "scope:parallel-flow");
    assert_eq!(body["model"], "flow");
    assert_eq!(body["reasoning"]["effort"], "low");
    finish.send(()).unwrap();
    task.await.unwrap();
    listener.join().unwrap();
    assert!(!flight.is_finished());
    assert_eq!(wait(&runtime, main, Status::Running).pid, m.pid);
    assert_eq!(wait(&runtime, parallel, Status::Running).pid, p.pid);
    release.send(()).unwrap();
    flight.await.unwrap();
    worker.join().unwrap();
    println!(
        "held main PID {:?}: shared/max; parallel PID {:?}: flow/low; both unchanged",
        m.pid, p.pid
    );
    runtime.shutdown();
    for (owner, name, level, prompt) in [
        (main, "next", "high", "main-next"),
        (parallel, "shared", "low", "parallel-normal"),
    ] {
        let next = BoundRequest::prepare(&store, owner, ModelRole::Normal, prompt).unwrap();
        assert_eq!(next.identity().3, rows[1].id);
        let (rx, finish, listener) = upstream(second.try_clone().unwrap(), "openai-compatible");
        let task = tokio::spawn(send(next));
        let body = observed(rx, "chat/completions").await;
        assert_eq!(body["model"], name);
        assert_eq!(body["reasoning_effort"], level);
        assert_eq!(body["messages"][0]["content"], prompt);
        finish.send(()).unwrap();
        task.await.unwrap();
        listener.join().unwrap();
    }
    assert_eq!(
        BoundRequest::prepare(&store, main, ModelRole::Compaction, "not sent")
            .unwrap()
            .identity()
            .4,
        "next"
    );
    assert_eq!(
        BoundRequest::prepare(&store, other, ModelRole::Normal, "not sent")
            .unwrap()
            .identity()
            .3,
        rows[0].id
    );
    assert_eq!(
        store.provider_rows().unwrap()[0].default_model.as_deref(),
        Some("shared")
    );
    let disable = |p: &ProviderRow| ProviderEdit {
        id: p.id,
        name: p.name.clone(),
        protocol: p.protocol,
        models: p.models.clone(),
        base_url: p.base_url.clone(),
        enabled: Some(false),
        revision: Some(p.revision),
    };
    let updated = store
        .write_provider(disable(&rows[2]), false, None)
        .unwrap();
    assert!(matches!(
        BoundRequest::prepare(&store, parallel, ModelRole::TaskFlow, "not sent"),
        Err(ModelFailure::Configuration)
    ));
    assert!(BoundRequest::prepare(&store, parallel, ModelRole::Normal, "not sent").is_ok());
    store
        .write_provider(disable(&updated[1]), false, None)
        .unwrap();
    assert!(matches!(
        BoundRequest::prepare(&store, parallel, ModelRole::Normal, "not sent"),
        Err(ModelFailure::Configuration)
    ));
    assert!(matches!(
        BoundRequest::prepare(&store, main, ModelRole::Normal, "unavailable"),
        Err(ModelFailure::Configuration)
    ));
    assert!(BoundRequest::prepare(&store, other, ModelRole::Normal, "not sent").is_ok());
    for endpoint in sockets {
        endpoint.set_nonblocking(true).unwrap();
        assert_eq!(
            endpoint.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    println!(
        "cold restore and defaults verified; next main=next/high; parallel=shared/low; unexpected requests=0"
    );
}

/// Reject type confusion, new fields and invalid values before changing any project data.
#[test]
fn closed_policy_schema() {
    for field in [
        json!({"field":"permissionMode","value":"unknown"}),
        json!({"field":"autoCompact","value":"true"}),
        json!({"field":"reasoningEffort","value":"max"}),
        json!({"field":"autoCompact","value":true,"projectId":"other"}),
    ] {
        assert!(serde_json::from_value::<PolicyChange>(field).is_err());
    }
    let valid = json!({"field":"permissionMode","value":"acceptEdits"});
    assert!(matches!(
        serde_json::from_value::<PolicyChange>(valid),
        Ok(PolicyChange::PermissionMode(Permission::AcceptEdits))
    ));
}
