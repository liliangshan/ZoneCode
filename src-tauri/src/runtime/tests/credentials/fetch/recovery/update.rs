//! P03/P16: two real CLI conversations, one project credential, loopback only.
use super::*;
use crate::http_tool::UPDATE_NAME;

fn prior(body: &Value, n: usize) -> Value {
    let parts = body["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_array()
        .unwrap();
    let part = parts
        .iter()
        .find(|p| p["tool_use_id"] == format!("toolu_site_{n}"))
        .expect("wrong call identity");
    assert_ne!(part["is_error"], true, "failed call {n}");
    let raw = part["content"]
        .as_str()
        .or_else(|| part["content"][0]["text"].as_str())
        .unwrap();
    serde_json::from_str(raw).expect("expected sanitized JSON")
}
fn token(v: &Value) -> Uuid {
    let raw = v
        .as_str()
        .unwrap()
        .strip_prefix("[credential:")
        .unwrap()
        .strip_suffix(']')
        .unwrap();
    Uuid::parse_str(raw).unwrap()
}
fn serve(model: TcpListener, prefix: String, markers: Vec<String>) -> Uuid {
    let login = || {
        (
            NAME,
            json!({"url":format!("{prefix}login"),"credential":"user-chosen","options":{"method":"POST"}}),
        )
    };
    let fetch = || {
        (
            NAME,
            json!({"url":format!("{prefix}orders"),"credential":"auto-cli"}),
        )
    };
    let mut old = None;
    let mut revision = Value::Null;
    for n in 0..12 {
        let (socket, body) = read_request(&model);
        assert!(
            markers.iter().all(|s| !body.to_string().contains(s)),
            "synthetic marker in model input"
        );
        assert!(
            body["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == UPDATE_NAME)
        );
        let call = match n {
            0 => Some(login()),
            1 => {
                let view = prior(&body, 0);
                let refs = &view["references"];
                old = Some(token(&refs["refresh_token"]));
                Some((
                    CREATE_NAME,
                    json!({"id":"auto-cli","name":"Orders","description":"Local","reference":token(&refs["access_token"]),
                    "urlPrefix":format!("{prefix}orders"),"inject":"header","key":"Authorization"}),
                ))
            }
            2 => {
                revision = prior(&body, 1)["revision"].clone();
                assert!(revision.is_string());
                Some(fetch())
            }
            3 => {
                assert_eq!(prior(&body, 2)["status"], 200);
                None
            }
            4 => {
                assert!(!body.to_string().contains(&old.unwrap().to_string()));
                Some((LIST_NAME, json!({"search":"auto-cli"})))
            }
            5 => {
                let listed = prior(&body, 4);
                let row = &listed["rows"][0];
                assert_eq!(row["revision"], revision);
                assert_eq!(row["source"], "automatic");
                Some((
                    UPDATE_NAME,
                    json!({"id":"auto-cli","name":"Revised","revision":revision}),
                ))
            }
            6 | 8 | 10 => {
                let saved = prior(&body, n - 1);
                assert_eq!(saved["source"], "automatic");
                assert_ne!(saved["revision"], revision);
                assert!(saved["revision"].is_string());
                revision = saved["revision"].clone();
                if n == 6 { Some(login()) } else { Some(fetch()) }
            }
            7 | 9 => {
                let view = prior(&body, n - 1);
                let reference = token(&view["references"]["access_token"]);
                assert_ne!(Some(reference), old);
                Some((
                    UPDATE_NAME,
                    json!({"id":"auto-cli","reference":reference,"revision":revision}),
                ))
            }
            11 => {
                assert_eq!(prior(&body, 10)["status"], 401);
                None
            }
            _ => unreachable!(),
        };
        upstream(socket, n, call, "checked");
    }
    old.unwrap()
}

async fn confirm(r: &Runtimes, owner: Execution, seen: &mut Vec<String>, expected: &str) -> Value {
    let fresh = |event: &Output| matches!(event,Output::Permission{request_id,..} if !seen.contains(request_id));
    let packets = streaming::until(r, owner, fresh).await;
    let packet = packets.iter().find(|p| fresh(&p.event)).unwrap();
    let Output::Permission {
        request_id,
        name,
        input,
    } = &packet.event
    else {
        unreachable!()
    };
    assert_eq!(name, expected);
    assert!(!input.to_string().contains("reference"));
    seen.push(request_id.clone());
    r.answer_confirmed(owner, request_id, ControlDecision::Allow)
        .await
        .unwrap();
    input.clone()
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; two private CLI conversations, synthetic loopback model and login"]
async fn installed_project_credential_update() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let tools = tools(tmp.path());
    let server = listener();
    let prefix = format!("http://{}/api/", server.local_addr().unwrap());
    assert_eq!(store.unlock_vault(false), "ready");
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::AcceptEdits),
        )
        .unwrap();
    let values = [
        Uuid::new_v4().to_string(),
        format!("Bearer {}", Uuid::new_v4()),
        Uuid::new_v4().to_string(),
    ];
    let password = Uuid::new_v4().to_string();
    let secondary = Uuid::new_v4().to_string();
    let markers = values
        .iter()
        .map(|s| s.strip_prefix("Bearer ").unwrap_or(s))
        .chain([password.as_str(), secondary.as_str()])
        .flat_map(|s| [s.to_owned(), STANDARD.encode(s)])
        .collect::<Vec<_>>();
    let mut parent = fields(&prefix);
    parent.inject = Inject::Body;
    parent.key = None;
    store
        .edit_credentials(key.0, Uuid::nil(), |rows| {
            rows.create(
                Uuid::nil(),
                parent,
                Input::Json(json!({"password":password}).to_string().into()),
            )
        })
        .unwrap();
    let model = toolbar::local(&store);
    let scan = markers.clone();
    let base = prefix.clone();
    let script = thread::spawn(move || serve(model, base, scan));
    let r = launch(&tools, &store, key.0);
    let original = fifo::target(&r, &store, key);
    let mut approvals = 0;
    let mut requests = 0;
    for session in 0..2 {
        if session == 1 {
            r.change_conversation(&store, &mut startup, original, None)
                .unwrap();
            let current = fifo::target(&r, &store, key);
            assert_ne!(current.queue_id, original.queue_id);
            assert_ne!(current.generation, original.generation);
        }
        let owner = submit(
            &r,
            &store,
            key.0,
            "check the authorized local project service",
        );
        let mut seen = Vec::new();
        let calls: &[&str] = if session == 0 {
            &[NAME, CREATE_NAME, NAME]
        } else {
            &[
                LIST_NAME,
                UPDATE_NAME,
                NAME,
                UPDATE_NAME,
                NAME,
                UPDATE_NAME,
                NAME,
            ]
        };
        for (step, &expected) in calls.iter().enumerate() {
            let approval = confirm(&r, owner, &mut seen, expected).await;
            approvals += 1;
            if expected == UPDATE_NAME {
                assert_eq!(approval["id"], "auto-cli");
                assert_eq!(approval["name"], "Revised");
                assert_eq!(approval["replace"], step != 1);
                assert_eq!(approval["target"], format!("{prefix}orders"));
                assert_eq!(
                    approval["credentialName"],
                    if step == 1 { "Orders" } else { "Revised" }
                );
                assert!(approval.get("revision").is_none());
            }
            if expected != NAME {
                continue;
            }
            let mut socket = accept(&server);
            let wire = read_wire(&socket);
            let (status, body) = match requests {
                0 | 2 => {
                    assert!(
                        wire.starts_with("POST /api/login ")
                            && wire.ends_with(&json!({"password":password}).to_string())
                    );
                    (
                        200,
                        json!({"access_token":values[requests/2],"token_type":"Bearer","refresh_token":secondary}),
                    )
                }
                1 | 3 | 4 => {
                    let index = match requests {
                        1 => 0,
                        3 => 1,
                        _ => 2,
                    };
                    assert!(wire.starts_with("GET /api/orders "));
                    assert!(
                        wire.lines()
                            .filter_map(|line| line.strip_prefix("authorization: "))
                            .collect::<Vec<_>>()
                            == [values[index].as_str()]
                    );
                    if requests == 3 {
                        (200, json!({"access_token":values[2],"token_type":"Bearer"}))
                    } else if requests == 4 {
                        (401, json!({"error":"expired"}))
                    } else {
                        (200, json!({"count":1}))
                    }
                }
                _ => panic!("unexpected extra request"),
            };
            requests += 1;
            socket
                .write_all(&answer(
                    status,
                    "Content-Type: application/json\r\n",
                    body.to_string().as_bytes(),
                ))
                .unwrap();
        }
        let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(
            packets.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
        if session == 1 {
            let starts = packets.iter().filter(|p|matches!(&p.event, Output::Tool {name, input:None,..} if name == UPDATE_NAME)).count();
            assert_eq!(starts, 3, "updates must remain visible to task review");
            assert_eq!(packets.iter().filter(|p|matches!(&p.event, Output::External {tool,read_only:false,..} if tool==http_tool::UPDATE)).count(),3);
        }
        for packet in packets {
            let event = json!(*packet).to_string();
            assert!(
                !event.contains("[credential:")
                    && !event.contains("\"reference\"")
                    && markers.iter().all(|s| !event.contains(s))
            );
        }
        wait(&r, key, Status::Idle);
    }
    let old = script.join().unwrap();
    assert!(!store.has_reference(old));
    let list = store.credential_list(key.0).unwrap();
    assert_eq!(list.rows.len(), 2);
    assert_eq!(list.rows[1].fields.name, "Revised");
    assert!(r.shutdown());
    assert!(server.accept().is_err());
    assert_eq!((approvals, requests), (10, 5));
    let mut counts = [0; 4];
    inspect(&tmp.path().join("data"), &markers, &mut counts);
    inspect(&p.path, &markers, &mut counts);
    assert!(counts[1] >= 2 && counts[2] > 0 && counts[3] > 0);
    println!(
        "P03/P16: conversations=2, inputs=12, approvals={approvals}, logins=2, business=3, 401 retries=0, files/journals/archives/logs={counts:?}, hits=0"
    );
}
