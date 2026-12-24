//! Opt-in, ordered acceptance: the installed standalone CLI must finish a normal turn before any MCP setup.
#![cfg(target_os = "macos")]
use super::{
    fifo::{input, saved},
    streaming::{event, read_request},
    *,
};
use crate::{
    mcp::manage::{Draft, Services, Setting},
    storage::{Protocol, ProviderEdit},
};
use std::{io::Write, net::TcpListener};

/// Run the production launcher with a PATH containing only system directories, not Homebrew or npm.
fn without_node(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = launch::command(plan)?;
    assert!(!Path::new("/usr/bin/node").exists() && !Path::new("/bin/node").exists());
    assert!(
        !Path::new(cmd.get_program())
            .file_name()
            .is_some_and(|n| n == "node")
    );
    cmd.env("PATH", "/usr/bin:/bin");
    Ok(cmd)
}

/// Use a local scripted model and disposable roots. The chat needs no Node; the service uses the private one.
#[tokio::test]
#[ignore = "requires installed standalone CLI and system Python; loopback only"]
async fn chat_before_tools_without_node() {
    let (_temp, store, [project, _], _) = setup();
    let key = (project.project_id, Area::Main);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                models: row.models,
                protocol: Protocol::Anthropic,
                base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    let model = thread::spawn(move || {
        let (mut socket, body) = read_request(&listener);
        assert!(body["messages"].to_string().contains("ordinary greeting"));
        assert!(!body["tools"].to_string().contains("read_note"));
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        event(
            &mut socket,
            json!({"type":"message_start","message":{"id":"msg_greeting","type":"message","role":"assistant","model":"fixture","content":[],"usage":{"input_tokens":9,"output_tokens":0},"stop_reason":null}}),
        );
        event(
            &mut socket,
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        );
        event(
            &mut socket,
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello from the local fixture"}}),
        );
        event(&mut socket, json!({"type":"content_block_stop","index":0}));
        event(
            &mut socket,
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":6}}),
        );
        event(&mut socket, json!({"type":"message_stop"}));
    });
    let inspection = environment::stage_fixture(&store).unwrap();
    let installed = || fs::read_dir(store.runtime_root()).unwrap().count();
    let before = installed();
    assert!(inspection.tools.iter().all(|t| t.ready));
    let runtime = controlled(without_node, 20);
    let program = inspection.program.clone();
    runtime.configure(inspection.program);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let state = wait(&runtime, key, Status::Idle);
    assert!(state.execution_ready);
    let session = store.session(key.0, key.1).unwrap();
    let target = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: session.queue().unwrap().queue_id,
    };
    let owner = runtime
        .submit_text(&store, input(&store, target, "ordinary greeting"))
        .unwrap()
        .execution
        .unwrap();
    let packets = streaming::until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
    assert!(packets.iter().any(|p|matches!(&p.event,Output::Text{delta,..} if delta.contains("Hello from the local fixture"))));
    let done = saved(&store, target, |q| q.results.len() == 1);
    assert_eq!(done.results[0]["status"], "succeeded");
    model.join().unwrap();
    println!(
        "Standalone CLI {:?}: PATH=/usr/bin:/bin, ordinary chat succeeded before connecting MCP",
        inspection.tools[0].package.version
    );
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/mcp-stdio.mjs"
    );
    let services = Services::default();
    let setting = Setting { program };
    let draft = Draft {
        label: "notes".into(),
        content: json!({"command":"node","args":[script]}).to_string(),
        preset: None,
        replace: false,
    };
    services
        .save(&store, &setting, key.0, Uuid::new_v4(), "", draft, &|_| {})
        .await
        .unwrap();
    let list = services.list(&store, key.0).unwrap();
    assert_eq!((&*list.rows[0].label, list.rows[0].tools), ("notes", 1));
    assert_eq!(installed(), before);
    assert_eq!(session.queue().unwrap().version, done.version);
    assert_eq!(wait(&runtime, key, Status::Idle).pid, state.pid);
    runtime.shutdown();
}
