//! Exercise the CLI's own tool selection and permission decisions, not a fake shell.
use super::*;
use crate::storage::{Permission, PolicyChange};

#[tokio::test]
#[ignore = "private CLI and an isolated loopback model; commands touch only a disposable project"]
async fn installed_default_tools() {
    use crate::runtime::tests::controls::installed::upstream;
    let (_tmp, store, [project, other], _) = setup();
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
    fs::write(project.path.join("test-source.txt"), "sample-river-123\n").unwrap();
    // Simple printf redirection can be pre-approved in acceptEdits. An unlisted
    // local script exercises a real permission request without external effects.
    fs::write(project.path.join("check.sh"), "#!/bin/sh\ncase $1 in\n  deny) printf 'should-not-run' > denied-marker.txt ;;\n  allow) printf 'approved' > approved-marker.txt ;;\n  direct) printf 'automatic' > automatic-marker.txt; printf 'shell-ok' ;;\n  *) exit 1 ;;\nesac\n").unwrap();
    const DENIED: &str = "bash ./check.sh deny";
    const ALLOWED: &str = "bash ./check.sh allow";
    let probe = std::env::var_os("ZONECODE_TEST_DEV_TOOLS").is_some();
    let direct = if probe {
        "bash ./check.sh direct && node --version && npm --version && git --version && cargo --version && printf ' dev-tools-ok'"
    } else {
        "bash ./check.sh direct"
    };
    let worker = thread::spawn(move || {
        for n in 0..10 {
            let (socket, body) = read_request(&listener);
            let names = body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["name"].as_str().unwrap())
                .collect::<Vec<_>>();
            if n == 0 {
                println!("native tools: {names:?}");
            }
            assert!(!names.iter().any(|name| matches!(
                *name,
                "Agent" | "SendMessage" | "ListAgents"
            ) || name.starts_with("mcp__")));
            if !names.contains(&"Bash") {
                upstream(socket, n, None, "missing Bash");
                return false;
            }
            if n % 2 == 1 {
                let last = &body["messages"].as_array().unwrap().last().unwrap()["content"];
                let result = last
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["tool_use_id"] == format!("toolu_site_{}", n - 1))
                    .unwrap();
                assert_eq!(result["is_error"] == true, n == 1);
                if n == 5 {
                    assert!(result["content"].to_string().contains("shell-ok"));
                    if probe {
                        assert!(result["content"].to_string().contains("dev-tools-ok"));
                    }
                }
                if n == 7 {
                    assert!(result["content"].to_string().contains("test-source.txt"));
                }
                if n == 9 {
                    assert!(result["content"].to_string().contains("sample-river-123"));
                }
                upstream(socket, n, None, "checked");
                continue;
            }
            let (name, args) = match n {
                0 => ("Bash", json!({"command":DENIED})),
                2 => ("Bash", json!({"command":ALLOWED})),
                4 => ("Bash", json!({"command":direct})),
                // The 2.1.345 CLI delegates file search to Bash; 2.1.141
                // advertises Glob and Grep. These are scripted model choices,
                // not a fallback or tool-name substitution in production.
                6 if names.contains(&"Glob") => ("Glob", json!({"pattern":"*.txt"})),
                6 => (
                    "Bash",
                    json!({"command":"find . -maxdepth 1 -name '*.txt'"}),
                ),
                8 if names.contains(&"Grep") => (
                    "Grep",
                    json!({"pattern":"sample-river-123","glob":"*.txt","output_mode":"content"}),
                ),
                8 => (
                    "Bash",
                    json!({"command":"grep sample-river-123 test-source.txt"}),
                ),
                _ => unreachable!(),
            };
            assert!(names.contains(&name), "missing {name}");
            upstream(socket, n, Some((name, args)), "");
        }
        true
    });
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::AcceptEdits),
        )
        .unwrap();
    let runtime = isolated_runtime(&store);
    runtime.open(&store, &store.recover_open().unwrap(), key.0);
    let target = fifo::target(&runtime, &store, key);
    let pid = wait(&runtime, key, Status::Idle).pid;
    for (i, prompt) in [
        "decline a command",
        "approve a command",
        "run a command",
        "find files",
        "search files",
    ]
    .iter()
    .enumerate()
    {
        if i == 2 {
            store
                .change_policy(
                    key.0,
                    key.1,
                    PolicyChange::PermissionMode(Permission::BypassPermissions),
                )
                .unwrap();
        }
        let owner = runtime
            .submit_text(&store, fifo::input(&store, target, prompt))
            .unwrap()
            .execution
            .unwrap();
        let initial = until(&runtime, owner, |e| {
            matches!(e, Output::Permission { .. } | Output::Terminal { .. })
        })
        .await;
        if i < 2 {
            let Output::Permission {
                request_id,
                name,
                input,
            } = &initial.last().unwrap().event
            else {
                panic!(
                    "expected a Bash permission prompt, got {:?} / {}",
                    initial.last().unwrap().event,
                    visible(&initial)
                );
            };
            assert_eq!(name, "Bash");
            assert_eq!(input["command"], if i == 0 { DENIED } else { ALLOWED });
            assert!(!project.path.join("approved-marker.txt").exists());
            runtime
                .answer_confirmed(
                    owner,
                    request_id,
                    if i == 0 {
                        ControlDecision::Deny
                    } else {
                        ControlDecision::Allow
                    },
                )
                .await
                .unwrap();
        } else {
            assert!(matches!(
                initial.last().unwrap().event,
                Output::Terminal { .. }
            ));
        }
        let packets = until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert_eq!(visible(&packets), "checked");
        assert_eq!(wait(&runtime, key, Status::Idle).pid, pid);
        assert!(!project.path.join("denied-marker.txt").exists());
    }
    assert!(worker.join().unwrap());
    for (name, expected) in [
        ("approved-marker.txt", "approved"),
        ("automatic-marker.txt", "automatic"),
    ] {
        assert_eq!(
            fs::read_to_string(project.path.join(name)).unwrap(),
            expected
        );
        assert!(!other.path.join(name).exists());
    }
    runtime.shutdown();
}
