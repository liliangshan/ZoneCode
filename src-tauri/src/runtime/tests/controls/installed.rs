//! Opt-in integration: the installed CLI operates on one disposable website copy. An in-process
//! loopback script supplies the tool calls. This is not an evaluation of an external model.
use super::super::streaming::{event, read_request};
use super::*;
use crate::storage::{Protocol, ProviderEdit};
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
};

const SITE: &str = include_str!("../../../../../tests/fixtures/website/index.html");
const ORIGINAL: &str = "<h1>Weekend walks</h1>";
const REVISED: &str = "<h1>River walks</h1>";

/// Send one complete streaming turn, never granting tool permissions on behalf of the CLI.
pub(in crate::runtime::tests) fn upstream(
    mut socket: TcpStream,
    n: usize,
    tool: Option<(&str, Value)>,
    text: &str,
) {
    socket
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    event(
        &mut socket,
        json!({"type":"message_start","message":{"id":format!("msg_site_{n}"),"type":"message","model":"fixture","role":"assistant","content":[],"usage":{"input_tokens":11,"output_tokens":0},"stop_reason":null}}),
    );
    let reason = if let Some((name, input)) = tool {
        event(
            &mut socket,
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":format!("toolu_site_{n}"),"name":name,"input":{}}}),
        );
        event(
            &mut socket,
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        );
        "tool_use"
    } else {
        event(
            &mut socket,
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        );
        event(
            &mut socket,
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
        );
        "end_turn"
    };
    event(&mut socket, json!({"type":"content_block_stop","index":0}));
    event(
        &mut socket,
        json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":{"output_tokens":6}}),
    );
    event(&mut socket, json!({"type":"message_stop"}));
}

/// Check every continuation's tool ID and result. The response script never writes the website itself.
fn serve(listener: TcpListener, file: PathBuf) {
    for n in 0..5 {
        let (socket, body) = read_request(&listener);
        let tools = body["tools"].as_array().expect("CLI did not supply tools");
        for required in [
            "AskUserQuestion",
            "Read",
            "Edit",
            "Write",
            "Bash",
            "Glob",
            "Grep",
        ] {
            assert!(
                tools.iter().any(|t| t["name"] == required),
                "missing {required}"
            );
        }
        assert!(!tools.iter().any(|t| matches!(
            t["name"].as_str(),
            Some("Agent" | "SendMessage" | "ListAgents")
        )));
        let messages = body["messages"].as_array().unwrap();
        let last = &messages.last().unwrap()["content"];
        if (1..=3).contains(&n) {
            let result = last
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["tool_use_id"] == format!("toolu_site_{}", n - 1))
                .expect("tool response not bound to previous turn");
            assert_ne!(result["is_error"], true, "tool {n} failed");
            if n == 1 {
                assert!(result.to_string().contains("River walks"));
            }
            if n == 2 {
                assert!(result.to_string().contains("Weekend walks"));
            }
            if n == 3 {
                assert_eq!(
                    fs::read_to_string(&file).unwrap(),
                    SITE.replace(ORIGINAL, REVISED)
                );
            }
        }
        let tool = match n {
            0 => Some((
                "AskUserQuestion",
                json!({"questions":[{"question":"Choose a heading","header":"Heading","multiSelect":false,"options":[{"label":"River walks","description":"Use the river title"},{"label":"Weekend walks","description":"Keep the current title"}]}]}),
            )),
            1 => Some(("Read", json!({"file_path":file}))),
            2 => Some((
                "Edit",
                json!({"file_path":file,"old_string":ORIGINAL,"new_string":REVISED}),
            )),
            3 => None,
            _ => {
                assert!(last.to_string().contains("Which heading"));
                assert!(
                    messages[..messages.len() - 1]
                        .iter()
                        .any(|m| m["role"] == "assistant"
                            && m.to_string().contains("Updated heading"))
                );
                None
            }
        };
        upstream(
            socket,
            n,
            tool,
            if n == 3 {
                "Updated heading"
            } else {
                "River walks"
            },
        );
    }
}

/// Exercise the real runtime and limit consent to the exact generated edit and temporary file.
#[tokio::test]
#[ignore = "needs installed CLI; uses only isolated profiles, a local scripted service and a temporary site"]
async fn question_edit_and_follow_up() {
    let (_tmp, store, [project, _], _) = setup();
    let file = project.path.join("index.html");
    fs::write(&file, SITE).unwrap();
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
    let copy = file.clone();
    let worker = thread::spawn(move || serve(listener, copy));
    let r = Runtimes::default();
    let installation = environment::stage_fixture(&store).unwrap();
    println!(
        "Private CLI: {}; scripted loopback only",
        installation.tools[0].package.version
    );
    r.configure(installation.program);
    let key = (project.project_id, Area::Main);
    // Change the mode after a restricted launch. Questions must still reach the user.
    store
        .change_policy(
            key.0,
            key.1,
            crate::storage::PolicyChange::PermissionMode(crate::storage::Permission::AcceptEdits),
        )
        .unwrap();
    r.open(&store, &store.recover_open().unwrap(), key.0);
    let state = wait(&r, key, Status::Idle);
    store
        .change_policy(
            key.0,
            key.1,
            crate::storage::PolicyChange::PermissionMode(
                crate::storage::Permission::BypassPermissions,
            ),
        )
        .unwrap();
    assert!(state.execution_ready);
    let t = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .queue_id,
    };
    let a = r
        .submit_text(
            &store,
            input(
                &store,
                t,
                "Ask which heading to use, then update the test site's heading.",
            ),
        )
        .unwrap()
        .execution
        .unwrap();
    let (_, mut events) = r.observe(a).unwrap();
    let mut processed = 0;
    let mut asked = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    'turn: loop {
        let (history, _) = r.observe(a).unwrap();
        for packet in history.iter().skip(processed) {
            processed += 1;
            match &packet.event {
                Output::Question {
                    request_id,
                    questions,
                } => {
                    assert!(!asked && questions[0]["options"][0]["label"] == "River walks");
                    respond(
                        &r,
                        a,
                        request_id,
                        Respond {
                            replies: vec![reply(0, &[0], "")],
                        },
                        Resolution::Single,
                    )
                    .await;
                    asked = true;
                }
                Output::Permission { name, .. } => panic!("unexpected bypass prompt: {name}"),
                Output::Terminal { outcome } => {
                    let fault = r
                        .states()
                        .into_iter()
                        .find(|s| s.chat_area == Area::Main && s.project_id == key.0)
                        .and_then(|s| s.failure);
                    let kinds = history
                        .iter()
                        .map(|p| json!(p.event)["type"].clone())
                        .collect::<Vec<_>>();
                    assert_eq!(
                        *outcome,
                        TurnOutcome::Succeeded,
                        "asked={asked}, failure={fault:?}, events={kinds:?}"
                    );
                    break 'turn;
                }
                _ => {}
            }
        }
        tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("local control turn timed out")
            .unwrap();
    }
    // Routine edits may complete without a prompt under acceptEdits or full access.
    // A real question still requires the selected answer in both modes.
    assert!(asked);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        SITE.replace(ORIGINAL, REVISED)
    );
    let b = r
        .submit_text(&store, input(&store, t, "Which heading did you use?"))
        .unwrap()
        .execution
        .unwrap();
    assert_ne!(a.execution_id, b.execution_id);
    let packets = until(&r, b, |e| matches!(e, Output::Terminal { .. })).await;
    assert!(
        packets
            .iter()
            .any(|p| matches!(&p.event,Output::Text{delta,..} if delta.contains("River walks")))
    );
    assert_eq!(wait(&r, key, Status::Idle).pid, state.pid);
    assert!(
        saved(&store, t, |q| q.results.len() == 2)
            .results
            .iter()
            .all(|res| res["status"] == "succeeded")
    );
    worker.join().unwrap();
    let changes = store.file_changes(key.0).unwrap();
    assert_eq!(
        changes.len(),
        1,
        "the authorized Edit must produce one verified change"
    );
    assert_eq!(changes[0].path, "index.html");
    let change = store.file_change(key.0, changes[0].id).unwrap();
    assert!(change.can_undo);
    assert_eq!(change.before.as_deref(), Some(SITE));
    assert_eq!(change.after.unwrap(), SITE.replace(ORIGINAL, REVISED));
    store.undo_change(key.0, changes[0].id).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), SITE);
    println!("Inspector: verified the authorized edit and restored the original temporary website");
    println!(
        "Temporary site: Weekend walks -> River walks; follow-up retained prior answer; two executions, same CLI process"
    );
}
