//! P09/P15/P18/P23: isolated CLI, loopback providers, private test vault, no live accounts.
use super::super::fill;
use super::*;
use crate::runtime::FillDecision;
use crate::storage::credentials::receipt::{Receipt, Stage};
use std::net::TcpStream;

mod isolation;
mod update;

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; large synthetic JSON then a second request in the same execution"]
async fn installed_project_credential_inline_limit() {
    let (tmp, store, [p, _], _) = setup();
    let service = listener();
    let args = prepare(&store, p.project_id, &service);
    let model = toolbar::local(&store);
    let script = thread::spawn(move || {
        let (socket, _) = read_request(&model);
        upstream(socket, 0, Some((NAME, args.clone())), "");
        let (socket, body) = read_request(&model);
        let first = result(&body, 0);
        assert!(
            first.contains("inlineLimit")
                && first.contains("responseWithheld")
                && !first.contains("persisted-output")
        );
        upstream(
            socket,
            1,
            Some((
                NAME,
                json!({"url":args["url"],"credential":args["credential"]}),
            )),
            "",
        );
        let (socket, body) = read_request(&model);
        assert!(result(&body, 1).contains("orders"));
        upstream(socket, 2, None, "checked");
    });
    let runtime = launch(&tools(tmp.path()), &store, p.project_id);
    let owner = submit(
        &runtime,
        &store,
        p.project_id,
        "check local order summaries",
    );
    let large = json!({"orders":vec!["item";15_000]}).to_string();
    for bytes in [
        answer(200, "Content-Type: application/json\r\n", large.as_bytes()),
        success(),
    ] {
        let mut socket = accept(&service);
        assert!(read_wire(&socket).contains("authorization: isolated-demo\r\n"));
        socket.write_all(&bytes).unwrap();
    }
    let events = streaming::until(&runtime, owner, |e| matches!(e, Output::Terminal { .. })).await;
    let reports = events
        .iter()
        .filter_map(|p| match &p.event {
            Output::CredentialHttp { report, .. } => Some(json!(report)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        reports,
        vec![
            json!({"stage":"withheld","status":200}),
            json!({"stage":"received","status":200})
        ]
    );
    script.join().unwrap();
    assert!(service.accept().is_err());
    assert!(Receipt::read(&store, p.project_id).unwrap().is_empty());
    assert!(runtime.shutdown());
}

#[tokio::test]
async fn cancel_close_delivers_once_without_reviving_candidates() {
    let mut site = Site::new(true).await;
    site.save("demo", "/api/", Some("Authorization"), "local-demo", false);
    let (id, event) = site.bind(&site.args("demo", json!({"method":"POST"})));
    let scene = &site.scene;
    let (tx, rx) = mpsc::sync_channel(4);
    let saved = {
        let mut area = locked(&scene.slot);
        let saved = std::mem::replace(&mut area.process.as_mut().unwrap().input, tx);
        assert!(area.invoke_http(&event).is_none());
        saved
    };
    let mut socket = accept(&site.listener);
    read_wire(&socket);
    let project = scene.owner.project_id;
    let plan = scene
        .r
        .begin_close(&scene.store, project, crate::storage::CloseKind::Close)
        .unwrap();
    socket
        .write_all(&answer(
            200,
            "Content-Type: application/json\r\n",
            br#"{"token":"discard-during-close"}"#,
        ))
        .unwrap();
    drop(socket);
    let until = Instant::now() + Duration::from_secs(5);
    while !locked(&scene.slot).stream.as_ref().unwrap().http.fetches[&id].is_deferred() {
        assert!(Instant::now() < until);
        thread::yield_now();
    }
    assert!(rx.try_recv().is_err());
    scene
        .r
        .cancel_close(&scene.store, project, plan.intent.token)
        .unwrap();
    let (frame, owner) = rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(owner, Some(scene.owner));
    let content = &frame["response"]["response"]["mcp_response"]["result"]["content"];
    let text = content.to_string();
    assert!(
        text.contains("responseWithheld")
            && !text.contains("credential:")
            && !text.contains("discard-during-close")
    );
    let mut area = locked(&scene.slot);
    area.process.as_mut().unwrap().input = saved;
    let stream = area.stream.as_mut().unwrap();
    stream.settle_fetches(&json!({"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":content}]}]}));
    assert!(!stream.http.fetches.contains_key(&id) && stream.http.references.is_empty());
    assert!(
        site.evidence().as_array().unwrap().is_empty()
            && rx.try_recv().is_err()
            && site.listener.accept().is_err()
    );
}

fn listener() -> TcpListener {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    server
}

fn accept(server: &TcpListener) -> TcpStream {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        match server.accept() {
            Ok((socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                return socket;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                thread::sleep(Duration::from_millis(5))
            }
            Err(_) => panic!("no expected loopback request"),
        }
    }
}

fn tools(root: &Path) -> PathBuf {
    let dest = root.canonicalize().unwrap().join("tools");
    fs::create_dir(&dest).unwrap();
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    for name in ["claude", "node"] {
        fs::copy(set.join(name), dest.join(name)).unwrap();
    }
    dest
}

fn logged(plan: &Launch<'_>) -> Result<Command, Failure> {
    let mut cmd = crate::runtime::launch::command(plan)?;
    cmd.arg("--debug-file")
        .arg(plan.profile.join("fixture-cli.log"));
    Ok(cmd)
}

fn launch(tools: &Path, store: &Store, project: Uuid) -> Runtimes {
    let r = controlled(logged, 20);
    r.configure(Some(environment::Program::fixture(tools)));
    r.open(store, &store.recover_open().unwrap(), project);
    wait(&r, (project, Area::Main), Status::Idle);
    r
}

fn submit(r: &Runtimes, store: &Store, project: Uuid, text: &str) -> Execution {
    let target = fifo::target(r, store, (project, Area::Main));
    let mut input = fifo::input(store, target, text);
    input.workflow = text.starts_with("@llsccai-task");
    r.submit_text(store, input).unwrap().execution.unwrap()
}

fn fields(url: &str) -> Fields {
    Fields {
        id: "user-chosen".into(),
        name: "Local test account".into(),
        description: String::new(),
        url_prefix: url.into(),
        inject: Inject::Header,
        key: Some("Authorization".into()),
    }
}

fn prepare(store: &Store, project: Uuid, site: &TcpListener) -> Value {
    assert_eq!(store.unlock_vault(false), "ready");
    store
        .change_policy(
            project,
            Area::Main,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let url = format!("http://{}/api/", site.local_addr().unwrap());
    store
        .edit_credentials(project, Uuid::nil(), |book| {
            book.create(
                Uuid::nil(),
                fields(&url),
                Input::Text("isolated-demo".to_owned().into()),
            )
        })
        .unwrap();
    json!({"credential":"user-chosen","url":format!("{url}orders"),"options":{"method":"POST"}})
}

async fn allow(r: &Runtimes, owner: Execution, name: &str) -> Value {
    let packets = streaming::until(
        r,
        owner,
        |e| matches!(e,Output::Permission{name:n,..} if n==name),
    )
    .await;
    let (id, input) = packets
        .iter()
        .find_map(|p| match &p.event {
            Output::Permission {
                request_id,
                name: n,
                input,
            } if n == name => Some((request_id, input.clone())),
            _ => None,
        })
        .unwrap();
    r.answer_confirmed(owner, id, ControlDecision::Allow)
        .await
        .unwrap();
    input
}

fn result(body: &Value, n: usize) -> String {
    let key = format!("toolu_site_{n}");
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .flat_map(|m| m["content"].as_array().into_iter().flatten())
        .find(|part| part["tool_use_id"] == key)
        .map(|p| p["content"].to_string())
        .unwrap_or_default()
}

fn inspect(root: &Path, markers: &[String], counts: &mut [usize; 4]) {
    for file in fs::read_dir(root).unwrap() {
        let file = file.unwrap();
        let kind = file.file_type().unwrap();
        let path = file.path();
        if kind.is_dir() {
            inspect(&path, markers, counts);
        }
        if !kind.is_file() {
            continue;
        }
        let data = fs::read(&path).unwrap();
        assert!(
            markers
                .iter()
                .all(|m| !data.windows(m.len()).any(|w| w == m.as_bytes())),
            "unexpected synthetic value in private fixture tree"
        );
        counts[0] += 1;
        if path.extension().is_some_and(|ext| ext == "jsonl")
            && path.components().any(|c| c.as_os_str() == "cli")
        {
            counts[1] += 1;
        }
        if path.file_name().is_some_and(|name| name == "latest.json") {
            counts[2] += 1;
            let text = String::from_utf8_lossy(&data);
            assert!(!text.contains("/api/orders") && !text.contains("business-fixture"));
        }
        if path.extension().is_some_and(|ext| ext == "log")
            || path.components().any(|c| c.as_os_str() == "logs")
        {
            counts[3] += 1;
        }
    }
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET, optional ZONECODE_TEST_FILL_BROWSER; private loopback only"]
async fn installed_project_credential_first_api() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let tools = tools(tmp.path());
    assert_eq!(store.unlock_vault(false), "ready");
    assert!(store.credential_list(key.0).unwrap().rows.is_empty());
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::AcceptEdits),
        )
        .unwrap();
    let server = listener();
    let base = format!("http://{}/api/", server.local_addr().unwrap());
    let target = format!("{base}orders");
    let marker = Uuid::new_v4().to_string();
    let issued = Uuid::new_v4().to_string();
    let markers = vec![marker.clone(), STANDARD.encode(&marker), issued.clone()];
    let model = toolbar::local(&store);
    let addr = target.clone();
    let scan = markers.clone();
    let prefix = base.clone();
    let script = thread::spawn(move || {
        for n in 0..4 {
            let (socket, body) = read_request(&model);
            let sent = body.to_string();
            assert!(
                scan.iter().all(|m| !sent.contains(m)),
                "marker in simulated model input"
            );
            match n {
                0 => upstream(socket, n, Some((LIST_NAME, json!({}))), ""),
                1 => {
                    assert!(
                        result(&body, 0).contains("rows")
                            && !result(&body, 0).contains("user-chosen")
                    );
                    let mut request = json!(fields(&prefix));
                    request["id"] = "suggested".into();
                    upstream(socket, n, Some((CREATE_NAME, request)), "");
                }
                2 => {
                    let committed = result(&body, 1);
                    assert!(committed.contains("user-chosen") && committed.contains("revision"));
                    upstream(
                        socket,
                        n,
                        Some((
                            NAME,
                            json!({"url":addr,"credential":"user-chosen","options":{"method":"POST","body":"business-fixture"}}),
                        )),
                        "",
                    );
                }
                _ => {
                    let answer = result(&body, 2);
                    assert!(answer.contains("[redacted]") && answer.contains("orderCount"));
                    upstream(socket, n, None, "fixture checked");
                }
            }
        }
    });
    let r = launch(&tools, &store, key.0);
    let owner = submit(&r, &store, key.0, "check the local fixture");
    allow(&r, owner, LIST_NAME).await;
    allow(&r, owner, CREATE_NAME).await;
    let form = fill::pending(&r, owner).await;
    assert_eq!(form.fields.url_prefix, base);
    assert_eq!(form.fields.id, "suggested");
    let decision = match std::env::var("ZONECODE_TEST_FILL_BROWSER") {
        Ok(engine) => fill::browser_decision(&engine, &form, &marker),
        Err(_) => FillDecision::Save {
            fields: fields(&base),
            value: Input::Text(marker.clone().into()),
        },
    };
    r.credential_resolve(key.0, key.1, form.request_id, form.revision, decision)
        .unwrap();
    assert!(server.accept().is_err());
    let prompt = allow(&r, owner, NAME).await;
    assert_eq!(
        prompt,
        json!({"credentialName":"Local test account","method":"POST","target":target})
    );
    let mut socket = accept(&server);
    let wire = read_wire(&socket);
    assert!(
        wire.contains(&format!("authorization: {marker}\r\n"))
            && wire.ends_with("business-fixture")
    );
    let body = json!({"data":{"orderCount":2,"echo":marker,"copy":markers[1],"password":issued}});
    socket
        .write_all(&answer(
            200,
            &format!("Content-Type: application/json\r\nSet-Cookie: sid={issued}\r\n"),
            body.to_string().as_bytes(),
        ))
        .unwrap();
    drop(socket);
    let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    for packet in packets {
        assert!(!matches!(packet.event, Output::Question { .. }));
        let event = json!(*packet).to_string();
        assert!(markers.iter().all(|m| !event.contains(m)));
    }
    wait(&r, key, Status::Idle);
    script.join().unwrap();
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(q.submissions.len(), 1);
    let history = store.history(key.0, key.1).unwrap();
    assert!(!history.is_empty());
    let activity = store.activity.rows();
    assert!(
        activity
            .iter()
            .any(|entry| entry.kind == crate::storage::activity::Kind::Authorization)
    );
    let durable = json!([q, history, activity]).to_string();
    assert!(markers.iter().all(|m| !durable.contains(m)));
    assert!(Receipt::read(&store, key.0).unwrap().is_empty());
    assert!(server.accept().is_err());
    assert!(r.shutdown());
    let mut counts = [0; 4];
    inspect(&tmp.path().join("data"), &markers, &mut counts);
    inspect(&p.path, &markers, &mut counts);
    assert!(
        counts[1] > 0 && counts[2] > 0,
        "missing CLI journal or archive: {counts:?}"
    );
    assert!(counts[3] > 0, "missing private fixture CLI debug log");
    println!(
        "P15: 1 submission, 4 model inputs, 1 HTTP request, {} history rows; files={}, CLI journals={}, archives={}, logs={}, marker hits=0",
        history.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3]
    );
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; private CLI, synthetic login and business response, loopback only"]
async fn installed_project_credential_exchange() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let tools = tools(tmp.path());
    let server = listener();
    let base = format!("http://{}/api/", server.local_addr().unwrap());
    assert_eq!(store.unlock_vault(false), "ready");
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::AcceptEdits),
        )
        .unwrap();
    let password = Uuid::new_v4().to_string();
    let bare = Uuid::new_v4().to_string();
    let secondary = Uuid::new_v4().to_string();
    let cookie = Uuid::new_v4().to_string();
    let markers = [&password, &bare, &secondary, &cookie]
        .into_iter()
        .flat_map(|s| [s.to_owned(), STANDARD.encode(s)])
        .collect::<Vec<_>>();
    let mut login = fields(&base);
    login.inject = Inject::Body;
    login.key = None;
    store
        .edit_credentials(key.0, Uuid::nil(), |rows| {
            rows.create(
                Uuid::nil(),
                login,
                Input::Json(json!({"password":password}).to_string().into()),
            )
        })
        .unwrap();
    let model = toolbar::local(&store);
    let scan = markers.clone();
    let prefix = base.clone();
    let script = thread::spawn(move || {
        let mut unused = None;
        for n in 0..4 {
            let (socket, body) = read_request(&model);
            assert!(
                scan.iter().all(|s| !body.to_string().contains(s)),
                "secret in model input"
            );
            match n {
                0 => upstream(
                    socket,
                    n,
                    Some((
                        NAME,
                        json!({"url":format!("{prefix}login"),"credential":"user-chosen","options":{"method":"POST"}}),
                    )),
                    "",
                ),
                1 => {
                    let content = &body["messages"].as_array().unwrap().last().unwrap()["content"];
                    let part = content
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|p| p["tool_use_id"] == "toolu_site_0")
                        .unwrap();
                    let raw = part["content"]
                        .as_str()
                        .or_else(|| part["content"][0]["text"].as_str())
                        .unwrap();
                    let view: Value = serde_json::from_str(raw).unwrap();
                    let refs = &view["references"];
                    let handle = |v: &Value| {
                        Uuid::parse_str(
                            v.as_str()
                                .unwrap()
                                .strip_prefix("[credential:")
                                .unwrap()
                                .strip_suffix(']')
                                .unwrap(),
                        )
                        .unwrap()
                    };
                    let reference = handle(&refs["access_token"]);
                    unused = Some(handle(&refs["refresh_token"]));
                    assert!(refs["cookies"].as_array().is_some_and(|a| a.len() == 1));
                    assert!(refs.get("password").is_none() && refs.get("token_type").is_none());
                    upstream(
                        socket,
                        n,
                        Some((
                            CREATE_NAME,
                            json!({"reference":reference,"id":"auto-cli","name":"Orders","description":"Local","urlPrefix":format!("{prefix}orders"),"inject":"header","key":"Authorization"}),
                        )),
                        "",
                    );
                }
                2 => {
                    let saved = result(&body, 1);
                    assert!(saved.contains("automatic") && saved.contains("revision"));
                    upstream(
                        socket,
                        n,
                        Some((
                            NAME,
                            json!({"url":format!("{prefix}orders"),"credential":"auto-cli"}),
                        )),
                        "",
                    );
                }
                _ => {
                    assert!(result(&body, 2).contains("401"));
                    upstream(socket, n, None, "checked");
                }
            }
        }
        unused.unwrap()
    });
    let r = launch(&tools, &store, key.0);
    let owner = submit(&r, &store, key.0, "check the authorized local test service");
    allow(&r, owner, NAME).await;
    let mut socket = accept(&server);
    assert!(read_wire(&socket).ends_with(&json!({"password":password}).to_string()));
    let response = json!({"access_token":bare,"token_type":"Bearer","refresh_token":secondary,"password":password});
    socket.write_all(&answer(200,&format!("Content-Type: application/json\r\nSet-Cookie: sid={cookie}; Path=/api/orders; HttpOnly\r\n"),response.to_string().as_bytes())).unwrap();
    drop(socket);
    let approval = allow(&r, owner, CREATE_NAME).await;
    assert_eq!(
        approval,
        json!({"automatic":true,"id":"auto-cli","target":format!("{base}orders"),"key":"Authorization"})
    );
    assert!(r.credential_pending(key.0, key.1).is_none());
    let packets = streaming::until(
        &r,
        owner,
        |e| matches!(e,Output::Permission{input,..} if input["credentialName"]=="Orders"),
    )
    .await;
    let Output::Permission { request_id, .. } = &packets.last().unwrap().event else {
        panic!()
    };
    r.answer_confirmed(owner, request_id, ControlDecision::Allow)
        .await
        .unwrap();
    let mut socket = accept(&server);
    let actual = read_wire(&socket);
    assert!(actual.contains(&format!("authorization: {bare}\r\n")) && !actual.contains("cookie:"));
    socket
        .write_all(&answer(401, "Content-Type: application/json\r\n", b"{}"))
        .unwrap();
    drop(socket);
    let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
    let unused = script.join().unwrap();
    assert!(matches!(
        packets.last().unwrap().event,
        Output::Terminal {
            outcome: TurnOutcome::Succeeded
        }
    ));
    assert!(!store.has_reference(unused));
    let list = store.credential_list(key.0).unwrap();
    assert!(
        list.rows.len() == 2
            && list.rows[1].source == crate::storage::credentials::Source::Automatic
    );
    for packet in packets {
        let event = json!(*packet).to_string();
        assert!(
            !event.contains("[credential:")
                && !event.contains("reference")
                && markers.iter().all(|m| !event.contains(m))
        );
    }
    assert!(r.shutdown());
    assert!(server.accept().is_err());
    let mut counts = [0; 4];
    inspect(&tmp.path().join("data"), &markers, &mut counts);
    inspect(&p.path, &markers, &mut counts);
    assert!(counts[1] > 0 && counts[2] > 0 && counts[3] > 0);
    println!(
        "P07/P16: 4 model inputs; 1 login, 1 raw header, 401, 0 retries; files={}, journals={}, archives={}, logs={}, marker hits=0",
        counts[0], counts[1], counts[2], counts[3]
    );
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; stop, lost response and lost pipe across real CLI restarts"]
async fn installed_project_credential_restart() {
    for (fault, stage, hint) in [
        ("stop", Stage::Unknown, "outcome unknown"),
        ("shutdown", Stage::Unknown, "outcome unknown"),
        ("cli-exit", Stage::Unknown, "outcome unknown"),
        ("lost", Stage::Undelivered, "result not delivered"),
        ("withheld", Stage::Withheld, "content withheld"),
    ] {
        let (tmp, store, [p, _], _) = setup();
        let key = (p.project_id, Area::Main);
        let tools = tools(tmp.path());
        let server = listener();
        let args = prepare(&store, key.0, &server);
        let model = toolbar::local(&store);
        let script = thread::spawn(move || {
            let (socket, _) = read_request(&model);
            upstream(socket, 0, Some((NAME, args.clone())), "");
            let (socket, body) = read_request(&model);
            // A CLI may have journalled a rejection, or nothing. Neither is proof of no effect.
            let corrected = result(&body, 0);
            let note = body["system"].to_string();
            assert!(
                corrected.contains(hint) || note.contains(hint),
                "missing recovery evidence: {fault}"
            );
            assert!(!body.to_string().contains("isolated-demo"));
            upstream(socket, 1, Some((NAME, args)), ""); // different tool ID, same conversation
            let (socket, body) = read_request(&model);
            assert!(result(&body, 1).contains("HTTP_CREDENTIAL_REVIEW_REQUIRED"));
            upstream(socket, 2, None, "review only");
        });
        let r = launch(&tools, &store, key.0);
        let owner = submit(&r, &store, key.0, "make one local request");
        let mut socket = accept(&server);
        assert!(read_wire(&socket).contains("authorization: isolated-demo"));
        let receipt = Receipt::read(&store, key.0).unwrap().remove(0);
        assert_eq!(receipt.execution, owner.execution_id);
        assert_eq!(receipt.stage, Stage::Unknown);
        assert!(r.lost_calls(&store, key.0).0.is_empty());
        assert!(!r.check_call(
            &store,
            key.0,
            &format!("project-http:{}", receipt.witness()),
            true
        ));
        if fault == "stop" {
            assert!(r.stop_execution(owner).await.is_some());
        } else if fault == "cli-exit" {
            // Abort only the child owned by the disposable fixture, leaving the HTTP peer open.
            let slot = locked(&r.registry).slots[&key].clone();
            locked(&slot).process.as_mut().unwrap().terminate_fixture();
            let until = Instant::now() + Duration::from_secs(10);
            while locked(&slot).state.failure.is_none() {
                assert!(Instant::now() < until, "fixture CLI exit was not observed");
                thread::sleep(Duration::from_millis(10));
            }
        } else if matches!(fault, "lost" | "withheld") {
            // Cut only this execution's response pipe once the mock has received the complete POST.
            let slot = locked(&r.registry).slots[&key].clone();
            let saved = {
                let mut area = locked(&slot);
                std::mem::replace(
                    &mut area.process.as_mut().unwrap().input,
                    mpsc::sync_channel(0).0,
                )
            };
            let payload = if fault == "lost" {
                success()
            } else {
                answer(200, "Content-Type: text/plain\r\n", b"untrusted")
            };
            socket.write_all(&payload).unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            while locked(&slot).state.failure.is_none() {
                assert!(Instant::now() < until, "missing pipe failure");
                thread::sleep(Duration::from_millis(10));
            }
            drop(saved);
        }
        assert!(r.shutdown());
        drop(r);
        drop(socket);
        let store = Receipt::reopen_after_workers(store);
        assert_eq!(store.unlock_vault(false), "ready");
        assert_eq!(store.unlock_vault(true), "ready");
        let r = launch(&tools, &store, key.0);
        let target = fifo::target(&r, &store, key);
        let held = fifo::saved(&store, target, |q| q.paused.is_some());
        assert_eq!(held.items[0]["state"], "unknown");
        assert_eq!(Receipt::read(&store, key.0).unwrap()[0].stage, stage);
        let (lost, false) = r.lost_calls(&store, key.0) else {
            panic!("expected a readable receipt");
        };
        assert_eq!(lost.len(), 1);
        assert_eq!(
            lost[0].credential.as_ref().unwrap().execution,
            owner.execution_id
        );
        assert!(server.accept().is_err());
        r.change_queue(
            &store,
            target,
            QueueAction::Review {
                version: held.version,
                execution_id: owner.execution_id,
                keep_paused: false,
            },
        )
        .unwrap();
        let next = submit(&r, &store, key.0, "check the outcome, do not repeat");
        streaming::until(&r, next, |e| matches!(e, Output::Terminal { .. })).await;
        script.join().unwrap();
        assert_eq!(Receipt::read(&store, key.0).unwrap().len(), 1);
        let id = &lost[0].id;
        assert!(r.check_call(&store, key.0, id, true));
        assert!(!r.check_call(&store, key.0, id, false));
        assert!(r.lost_calls(&store, key.0).0.is_empty());
        assert!(r.shutdown());
        assert!(server.accept().is_err());
        println!(
            "P09/P23 {fault}: stage={stage:?}, 1 POST, 0 replays after restart + fresh tool ID"
        );
    }
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; real task flow, lost HTTP response and manual review"]
async fn installed_project_credential_flow_review() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let tools = tools(tmp.path());
    let server = listener();
    let args = prepare(&store, key.0, &server);
    let model = toolbar::local(&store);
    let script = thread::spawn(move || {
        let report = format!("{}{}", task_mcp::PREFIX, task_mcp::UPDATE);
        for n in 0..5 {
            let (socket, body) = read_request(&model);
            match n {
                0 => upstream(
                    socket,
                    n,
                    Some((
                        &format!("{}{}", task_mcp::PREFIX, task_mcp::CREATE),
                        json!({
                    "workflow":{"title":"Synthetic","summary":"local","tasks":[{"id":"A","title":"Check","description":"Fixture","status":"pending"}]},
                    "originalUserPrompt":"local check","planningDocumentPath":""}),
                    )),
                    "",
                ),
                1 => upstream(socket, n, None, "planned"),
                2 => upstream(socket, n, Some((NAME, args.clone())), ""),
                3 => {
                    assert!(result(&body, 2).contains("outcome unknown"));
                    upstream(
                        socket,
                        n,
                        Some((
                            &report,
                            json!({"updates":[{"taskId":"A","status":"completed"}]}),
                        )),
                        "",
                    );
                }
                _ => upstream(socket, n, None, "reported complete"),
            }
        }
        model.set_nonblocking(true).unwrap();
        (model, args, report)
    });
    let r = launch(&tools, &store, key.0);
    let target = fifo::target(&r, &store, key);
    submit(&r, &store, key.0, "@llsccai-task local check");
    let socket = accept(&server);
    assert!(read_wire(&socket).starts_with("POST /api/orders "));
    drop(socket);
    let held = fifo::saved(&store, target, |q| q.paused.is_some());
    let (model, args, report) = script.join().unwrap();
    assert_eq!(held.items[0]["state"], "unknown");
    assert_eq!(held.items[0]["requiresReview"], true);
    assert_eq!(held.items[0]["flowDone"], 0);
    let run = serde_json::from_value(held.items[0]["executionId"].clone()).unwrap();
    assert!(
        r.change_queue(
            &store,
            target,
            QueueAction::Resume {
                version: held.version
            }
        )
        .is_err()
    );
    assert!(r.shutdown());
    drop(r);
    let store = Receipt::reopen_after_workers(store);
    assert_eq!(store.unlock_vault(false), "ready");
    let r = launch(&tools, &store, key.0);
    let target = fifo::target(&r, &store, key);
    let held = fifo::saved(&store, target, |q| q.paused.is_some());
    let (lost, false) = r.lost_calls(&store, key.0) else {
        panic!("expected a readable receipt");
    };
    assert_eq!(lost.len(), 1);
    assert!(r.check_call(&store, key.0, &lost[0].id, true));
    r.change_queue(
        &store,
        target,
        QueueAction::RetryStep {
            version: held.version,
            execution_id: run,
        },
    )
    .unwrap();
    let paused = fifo::saved(&store, target, |q| q.paused.as_deref() == Some("manual"));
    assert_eq!(paused.items[0]["state"], "waiting");
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(model.accept().is_err() && server.accept().is_err());
    model.set_nonblocking(false).unwrap();
    let resumed = thread::spawn(move || {
        let (socket, _) = read_request(&model);
        upstream(socket, 5, Some((NAME, args)), "");
        let (socket, body) = read_request(&model);
        assert!(result(&body, 5).contains("HTTP_CREDENTIAL_ALREADY_APPLIED"));
        upstream(
            socket,
            6,
            Some((
                &report,
                json!({"updates":[{"taskId":"A","status":"completed"}]}),
            )),
            "",
        );
        let (socket, _) = read_request(&model);
        upstream(socket, 7, None, "verified without replay");
    });
    r.change_queue(
        &store,
        target,
        QueueAction::ResumeFlow {
            version: paused.version,
            item_id: serde_json::from_value(paused.items[0]["itemId"].clone()).unwrap(),
            revision: paused.items[0]["revision"].as_u64().unwrap(),
            step_id: Some("A".into()),
        },
    )
    .unwrap();
    let done = fifo::saved(&store, target, |q| q.items.is_empty() || q.paused.is_some());
    assert!(
        done.items.is_empty() && done.paused.is_none(),
        "resumed step did not finish"
    );
    resumed.join().unwrap();
    assert!(r.shutdown());
    assert!(server.accept().is_err());
    println!(
        "P23: 1 POST; completion did not advance; restart + review: 0 automatic turns; explicit resume + new ID: 0 additional POSTs"
    );
}

#[tokio::test]
#[ignore = "ZONECODE_TEST_SET; commit a synthetic form, sever the response pipe and reopen"]
async fn installed_project_credential_lost_fill() {
    use crate::storage::credentials::Fault;
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let tools = tools(tmp.path());
    assert_eq!(store.unlock_vault(false), "ready");
    store
        .change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )
        .unwrap();
    let server = listener();
    let prefix = format!("http://{}/api/", server.local_addr().unwrap());
    let model = toolbar::local(&store);
    let marker = Uuid::new_v4().to_string();
    let check = marker.clone();
    let meta = json!(fields(&prefix));
    let script = thread::spawn(move || {
        let (socket, _) = read_request(&model);
        upstream(socket, 0, Some((CREATE_NAME, meta)), "");
        let (socket, body) = read_request(&model);
        assert!(!body.to_string().contains(&check));
        upstream(socket, 1, Some((LIST_NAME, json!({}))), "");
        let (socket, body) = read_request(&model);
        assert!(!body.to_string().contains(&check));
        let view = result(&body, 1);
        upstream(socket, 2, None, "checked");
        view
    });
    let r = launch(&tools, &store, key.0);
    let owner = submit(&r, &store, key.0, "open local form");
    let request = fill::pending(&r, owner).await;
    let save = || FillDecision::Save {
        fields: fields(&prefix),
        value: Input::Text(marker.clone().into()),
    };
    let slot = locked(&r.registry).slots[&key].clone();
    let operation = locked(&slot)
        .stream
        .as_ref()
        .unwrap()
        .fill
        .as_ref()
        .unwrap()
        .operation();
    let saved = {
        let mut area = locked(&slot);
        std::mem::replace(
            &mut area.process.as_mut().unwrap().input,
            mpsc::sync_channel(0).0,
        )
    };
    assert_eq!(
        r.credential_resolve(key.0, key.1, request.request_id, request.revision, save()),
        Err(Fault::DeliveryFailed)
    );
    drop(saved);
    drop(slot);
    let committed = store.credential_list(key.0).unwrap();
    assert_eq!(committed.rows.len(), 1);
    assert_eq!(committed.rows[0].revision, operation);
    assert!(r.shutdown());
    drop(r);
    let store = Receipt::reopen_after_workers(store);
    assert_eq!(store.unlock_vault(false), "ready");
    let r = launch(&tools, &store, key.0);
    assert!(r.credential_pending(key.0, key.1).is_none());
    assert_eq!(
        r.credential_resolve(key.0, key.1, request.request_id, request.revision, save()),
        Err(Fault::RequestExpired)
    );
    let target = fifo::target(&r, &store, key);
    let held = fifo::saved(&store, target, |q| q.paused.is_some());
    r.change_queue(
        &store,
        target,
        QueueAction::Review {
            version: held.version,
            execution_id: owner.execution_id,
            keep_paused: false,
        },
    )
    .unwrap();
    let next = submit(&r, &store, key.0, "list the saved identifier");
    streaming::until(&r, next, |e| matches!(e, Output::Terminal { .. })).await;
    let view = script.join().unwrap();
    assert!(view.contains("user-chosen") && view.contains(&committed.rows[0].revision.to_string()));
    let current = store.credential_list(key.0).unwrap();
    assert_eq!(current.rows.len(), 1);
    assert_eq!(current.revision, committed.revision);
    assert!(r.shutdown());
    assert!(server.accept().is_err());
    println!(
        "P09: 1 committed row, same row/list revisions after restart, 0 repeated writes, 0 HTTP calls"
    );
}

#[tokio::test]
async fn p09_p18_early_http_callback_requires_confirmed_original_and_current_identity() {
    for fault in [
        "allow",
        "revoke",
        "replace",
        "withdraw",
        "checkpoint",
        "cancel",
    ] {
        let mut site = Site::new(false).await;
        site.save(
            "api",
            "/api/",
            Some("Authorization"),
            "synthetic-only",
            false,
        );
        let args = site.args("api", json!({"method":"POST"}));
        let (id, event) = site.bind(&args);
        let scene = &site.scene;
        let mut prompt = control("approve");
        prompt["request"]["tool_name"] = NAME.into();
        prompt["request"]["tool_use_id"] = id.into();
        prompt["request"]["input"] = args;
        let (tx, rx) = mpsc::sync_channel(6);
        let saved = {
            let mut area = locked(&scene.slot);
            area.apply(&prompt).unwrap();
            std::mem::replace(&mut area.process.as_mut().unwrap().input, tx)
        };
        let receipt = scene
            .r
            .reserve_checked_answer(scene.owner, "approve", ControlDecision::Allow, None)
            .unwrap();
        let (mut frame, owner) = rx.try_recv().unwrap();
        assert_eq!(owner, Some(scene.owner));
        {
            let mut area = locked(&scene.slot);
            assert!(area.prepare_control_write(scene.owner, &mut frame));
            assert!(area.invoke_http(&event).is_none());
            denied(&mut area, &event);
            assert!(site.listener.accept().is_err() && !site.file().exists());
            match fault {
                "cancel" => area
                    .stream
                    .as_mut()
                    .unwrap()
                    .http
                    .withdraw(&json!(1), Some(http_tool::SERVER)),
                "withdraw" => area
                    .apply(&json!({"type":"control_cancel_request","request_id":"approve"}))
                    .unwrap(),
                _ => {}
            }
            if fault == "checkpoint" {
                crate::storage::tests::inject(
                    "queue.json",
                    crate::storage::tests::Fault::Replace,
                    || assert!(area.control_written(scene.owner, &frame).is_err()),
                );
                area.fail(Failure::Preparation);
            } else {
                area.control_written(scene.owner, &frame).unwrap();
                // Keep the area lock until the edit wins. The worker can prepare, not admit.
                if matches!(fault, "revoke" | "replace") {
                    let rev = site.revision();
                    scene
                        .store
                        .edit_credentials(scene.owner.project_id, rev, |rows| {
                            if fault == "revoke" {
                                rows.set_enabled(rev, "api", false)
                            } else {
                                rows.remove(rev, "api")
                            }
                        })
                        .unwrap();
                    if fault == "replace" {
                        site.save("api", "/api/", Some("Authorization"), "new-value", false);
                    }
                }
            }
        }
        if fault == "allow" {
            let mut socket = accept(&site.listener);
            assert!(read_wire(&socket).contains("authorization: synthetic-only"));
            socket.write_all(&success()).unwrap();
        }
        if matches!(fault, "allow" | "revoke" | "replace") {
            let (reply, _) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let result = &reply["response"]["response"]["mcp_response"]["result"];
            assert_eq!(result["isError"], fault != "allow");
        }
        let mut area = locked(&scene.slot);
        if let Some(child) = &mut area.process {
            child.input = saved;
        }
        drop(receipt);
        denied(&mut area, &event);
        assert!(site.listener.accept().is_err());
        if fault != "allow" {
            assert!(!site.file().exists());
        }
    }
}

#[tokio::test]
async fn p23_review_is_tied_to_call_stage_and_conversation_not_the_visible_tab() {
    let mut site = Site::new(true).await;
    site.save("item", "/api/", Some("Authorization"), "synthetic", false);
    let args = site.args("item", json!({"method":"POST"}));
    let (lost, _) = site.exchange(args.clone(), Some(vec![]));
    assert_eq!(lost["stage"], "unknown");
    let target = &site.scene;
    let key = target.owner.project_id;
    let receipt = Receipt::read(&target.store, key).unwrap().remove(0);
    let context = (receipt.conversation, receipt.context);
    let copy = || {
        json!({"messages":[{"role":"assistant","content":[{"type":"tool_use","id":receipt.call,"name":NAME,"input":args}]},
        {"role":"user","content":[{"type":"tool_result","tool_use_id":receipt.call,"content":"placeholder"}]}]})
    };
    for (area, scope) in [
        (Area::Parallel, context),
        (Area::Main, (Uuid::new_v4(), context.1)),
        (Area::Main, (context.0, context.1 + 1)),
    ] {
        let mut body = copy();
        assert!(
            credentials::recovery::correct(&target.store, key, area, scope, &mut body).is_none()
        );
        assert_eq!(body, copy());
    }
    let mut plain = copy();
    plain["messages"][0]["content"][0]["input"] = json!({"url":"https://example.invalid/"});
    assert!(
        credentials::recovery::correct(&target.store, key, Area::Main, context, &mut plain)
            .is_some()
    );
    assert_eq!(plain["messages"][1]["content"][0]["content"], "placeholder");
    let mut body = copy();
    assert!(
        credentials::recovery::correct(&target.store, key, Area::Main, context, &mut body)
            .is_none()
    );
    assert!(body.to_string().contains("outcome unknown"));
    let id = target.r.lost_calls(&target.store, key).0.remove(0).id;
    assert!(
        !target
            .r
            .check_call(&target.store, Uuid::new_v4(), &id, false)
    );
    assert!(target.r.check_call(&target.store, key, &id, false));
    assert!(!target.r.check_call(&target.store, key, &id, true));
    let mut body = copy();
    credentials::recovery::correct(&target.store, key, Area::Main, context, &mut body);
    assert!(body.to_string().contains("confirmed no effect"));
    assert_eq!(site.count, 1);
    assert!(site.listener.accept().is_err());
}

#[tokio::test]
async fn unreadable_receipt_is_not_empty_and_cannot_be_overwritten() {
    let mut site = Site::new(true).await;
    site.save("item", "/api/", Some("Authorization"), "synthetic", false);
    let key = site.scene.owner.project_id;
    let status = |s: &Site| s.scene.r.lost_calls(&s.scene.store, key);
    let (rows, unavailable) = status(&site);
    assert!(rows.is_empty() && !unavailable);
    let path = site.file();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"broken").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert!(status(&site).1);
    assert!(
        !site
            .scene
            .r
            .check_call(&site.scene.store, key, "project-http:bad", true)
    );
    let (reply, wire) = site.exchange(site.args("item", json!({"method":"POST"})), None);
    assert_eq!(reply["stage"], "notSent");
    assert!(wire.is_empty() && site.listener.accept().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"broken");
    fs::write(&path, b"[]").unwrap();
    assert!(!status(&site).1);
}

#[tokio::test]
async fn p23_receipt_publication_fault_blocks_the_actual_transport() {
    let mut site = Site::new(true).await;
    site.save("item", "/api/", Some("Authorization"), "synthetic", false);
    let args = site.args("item", json!({"method":"POST"}));
    // A regular file in place of the private directory fails admission even with full access.
    let dir = site.file().parent().unwrap().to_path_buf();
    assert!(!dir.exists());
    fs::write(&dir, b"not a directory").unwrap();
    let (refused, wire) = site.exchange(args, None);
    assert_eq!(refused["stage"], "notSent");
    assert_eq!(site.count, 0);
    assert!(wire.is_empty() && site.listener.accept().is_err());
    assert_eq!(fs::read(&dir).unwrap(), b"not a directory");
}
