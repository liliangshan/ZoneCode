//! Only synthetic values, a disposable vault and a loopback model.
use super::*;
use crate::runtime::{FillDecision, FillRequest};
use crate::storage::credentials::Fault;

fn metadata() -> Value {
    json!({"id":"prefill","name":"Local credential","description":"For the local fixture",
        "urlPrefix":"https://example.invalid/admin/","inject":"header","key":"Authorization"})
}

fn decision(id: &str, marker: &str) -> FillDecision {
    let mut fields: Fields = serde_json::from_value(metadata()).unwrap();
    fields.id = id.to_owned();
    fields.url_prefix = "https://example.invalid/edited/".into();
    FillDecision::Save {
        fields,
        value: Input::Text(marker.to_owned().into()),
    }
}

fn submit(scene: &Scene, form: &FillRequest, action: FillDecision) -> Result<(), Fault> {
    scene.r.credential_resolve(
        scene.owner.project_id,
        scene.owner.chat_area,
        form.request_id,
        form.revision,
        action,
    )
}

fn open(scene: &Scene) -> FillRequest {
    let mut area = locked(&scene.slot);
    let owner = scene.owner;
    let claim = area.credential_claim(owner, ModelRole::Normal).unwrap();
    let claim = credentials::filter(&mut vec![json!({"name":CREATE_NAME})], Some(claim)).unwrap();
    let stream = area.stream.as_mut().unwrap();
    let request = Uuid::new_v4();
    let answer = Answer {
        calls: vec![Call {
            id: "fill".into(),
            name: CREATE_NAME.into(),
            arguments: metadata(),
        }],
        ..Default::default()
    };
    stream.observe_request(owner, request, None, false, RequestSignal::Sending);
    stream.bind_calls(request, &answer.calls, &scene.store, false, Some(&claim));
    stream.observe_request(
        owner,
        request,
        None,
        false,
        RequestSignal::Completed(&answer),
    );
    let mut event = callback("fill", 17);
    let params = &mut event["request"]["message"]["params"];
    params["name"] = http_tool::CREATE.into();
    params["arguments"] = metadata();
    assert!(area.invoke_http(&event).is_none());
    denied(&mut area, &event);
    assert_eq!(area.wait, Some(WaitKind::Permission));
    assert!(!area.live_activity().unwrap().counting);
    drop(area);
    scene
        .r
        .credential_pending(owner.project_id, owner.chat_area)
        .unwrap()
}

#[tokio::test]
async fn p02_recheck_fields_reject_old_forms_and_close_once() {
    let scene = stage(true).await;
    for key in [
        "value",
        "projectId",
        "source",
        "reference",
        "prefix",
        "authScheme",
    ] {
        let mut wrong = metadata();
        wrong[key] = "not-allowed".into();
        assert!(!credentials::valid_call(CREATE_NAME, &wrong));
    }
    let mut events = scene.store.credential_requests();
    let form = open(&scene);
    assert_eq!(events.try_recv().unwrap(), form.request_id);
    assert!(
        scene
            .r
            .credential_pending(scene.owner.project_id, Area::Parallel)
            .is_none()
    );
    assert_eq!(
        scene.r.credential_resolve(
            scene.owner.project_id,
            Area::Parallel,
            form.request_id,
            form.revision,
            FillDecision::Cancel {}
        ),
        Err(Fault::RequestExpired)
    );
    let marker = Uuid::new_v4().to_string();
    assert_eq!(
        submit(&scene, &form, decision("entry", &marker)),
        Err(Fault::Duplicate)
    );
    let mut bad = decision("another", &marker);
    if let FillDecision::Save { fields, .. } = &mut bad {
        fields.url_prefix = "https://example.invalid/../".into();
    }
    assert_eq!(submit(&scene, &form, bad), Err(Fault::InvalidUrl));
    submit(&scene, &form, decision("edited", &marker)).unwrap();
    assert_eq!(events.try_recv().unwrap(), form.request_id);
    assert!(events.try_recv().is_err());
    assert_eq!(
        submit(&scene, &form, decision("second", &marker)),
        Err(Fault::RequestExpired)
    );
    assert_eq!(
        submit(&scene, &form, FillDecision::Cancel {}),
        Err(Fault::RequestExpired)
    );
    let list = scene.store.credential_list(scene.owner.project_id).unwrap();
    assert_eq!(list.rows.len(), 2);
    assert_eq!(
        list.rows[1].fields.url_prefix,
        "https://example.invalid/edited/"
    );
    assert!(list.rows[1].source == crate::storage::credentials::Source::User);
    let area = locked(&scene.slot);
    assert!(area.wait.is_none() && area.live_activity().unwrap().counting);
    assert!(
        area.stream
            .as_ref()
            .unwrap()
            .events
            .iter()
            .all(|p| !json!(**p).to_string().contains(&marker))
    );
    assert!(
        !json!(area.read_queue(&scene.store).unwrap())
            .to_string()
            .contains(&marker)
    );
}

#[tokio::test]
async fn changed_revision_removes_pending_form_before_submit() {
    for other in [false, true] {
        let scene = stage(true).await;
        let form = open(&scene);
        seed(&scene.store, scene.owner.project_id, "other", "fixture");
        if other {
            assert!(
                !scene
                    .r
                    .has_credential_request(scene.owner.project_id, Area::Main)
            );
        }
        assert!(
            scene
                .r
                .credential_pending(scene.owner.project_id, Area::Main)
                .is_none()
        );
        assert_eq!(
            submit(&scene, &form, decision("stale", "late")),
            Err(Fault::RequestExpired)
        );
        assert_eq!(
            scene
                .store
                .credential_list(scene.owner.project_id)
                .unwrap()
                .rows
                .len(),
            2
        );
    }
}

#[tokio::test]
async fn p19_cancel_expire_stop_and_stale_revision_disallow_late_save() {
    for end in [
        "cancel", "expire", "rpc", "stop", "close", "stale", "context",
    ] {
        let scene = stage(true).await;
        let form = open(&scene);
        match end {
            "cancel"=>submit(&scene,&form,FillDecision::Cancel {}).unwrap(),
            "expire"=>locked(&scene.slot).stream.as_mut().unwrap().fill.as_mut().unwrap().elapse(),
            "stop"=>locked(&scene.slot).interrupt_once().unwrap(),
            "rpc"=>locked(&scene.slot).apply(&json!({"type":"control_request","request_id":"cancel","request":{"subtype":"mcp_message","server_name":http_tool::SERVER,"message":{"method":"notifications/cancelled","params":{"requestId":17}}}})).unwrap(),
            "close"=>{
                let plan=scene.r.begin_close(&scene.store,scene.owner.project_id,crate::storage::CloseKind::Close).unwrap();
                scene.r.cancel_close(&scene.store,scene.owner.project_id,plan.intent.token).unwrap();
            }
            "context"=>locked(&scene.slot).state.context_generation+=1,
            "stale"=>{
                seed(&scene.store,scene.owner.project_id,"other","fixture");
                assert_eq!(submit(&scene,&form,decision("stale","late")),Err(Fault::StaleRevision));
            }
            _=>unreachable!(),
        }
        assert_eq!(
            submit(&scene, &form, decision("late", "late")),
            Err(Fault::RequestExpired),
            "{end}"
        );
        assert!(
            !scene
                .r
                .has_credential_request(scene.owner.project_id, Area::Main)
        );
        let list = scene.store.credential_list(scene.owner.project_id).unwrap();
        assert_eq!(list.rows.len(), if end == "stale" { 2 } else { 1 });
    }
}

#[tokio::test]
async fn p19_only_one_of_two_simultaneous_decisions_can_win() {
    for race_cancel in [false, true] {
        let scene = stage(true).await;
        let form = open(&scene);
        let barrier = std::sync::Barrier::new(2);
        let decisions = [
            decision("first", "fixture-a"),
            if race_cancel {
                FillDecision::Cancel {}
            } else {
                decision("second", "fixture-b")
            },
        ];
        let outcomes = thread::scope(|scope| {
            let go = |action| {
                barrier.wait();
                submit(&scene, &form, action)
            };
            decisions
                .map(|action| scope.spawn(move || go(action)))
                .map(|worker| worker.join().unwrap())
        });
        assert_eq!(outcomes.iter().filter(|v| v.is_ok()).count(), 1);
        assert_eq!(
            outcomes
                .iter()
                .filter(|v| **v == Err(Fault::RequestExpired))
                .count(),
            1
        );
        let rows = scene
            .store
            .credential_list(scene.owner.project_id)
            .unwrap()
            .rows;
        if outcomes[0].is_ok() {
            assert_eq!(rows[1].fields.id, "first");
        } else if race_cancel {
            assert_eq!(rows.len(), 1);
        } else {
            assert_eq!(rows[1].fields.id, "second");
        }
    }
}

#[tokio::test]
async fn p19_queued_form_receipt_cannot_follow_the_pipe_to_another_turn() {
    let scene = stage(true).await;
    let form = open(&scene);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let old = {
        let mut area = locked(&scene.slot);
        std::mem::replace(&mut area.process.as_mut().unwrap().input, tx)
    };
    submit(&scene, &form, FillDecision::Cancel {}).unwrap();
    let (mut frame, owner) = rx.try_recv().unwrap();
    assert_eq!(owner, Some(scene.owner));
    let mut area = locked(&scene.slot);
    area.process.as_mut().unwrap().input = old;
    assert!(area.prepare_control_write(scene.owner, &mut frame));
    let other = Execution {
        execution_id: Uuid::new_v4(),
        ..scene.owner
    };
    assert!(!area.prepare_control_write(other, &mut frame));
    area.interrupt_once().unwrap();
    assert!(!area.prepare_control_write(scene.owner, &mut frame));
}

#[tokio::test]
async fn p02_failed_delivery_does_not_reopen_or_duplicate_committed_fill() {
    let scene = stage(true).await;
    let form = open(&scene);
    let old = {
        let mut area = locked(&scene.slot);
        std::mem::replace(
            &mut area.process.as_mut().unwrap().input,
            std::sync::mpsc::sync_channel(0).0,
        )
    };
    assert_eq!(
        submit(&scene, &form, decision("committed", "once")),
        Err(Fault::DeliveryFailed)
    );
    drop(old);
    assert_eq!(
        submit(&scene, &form, decision("repeat", "twice")),
        Err(Fault::RequestExpired)
    );
    assert!(
        scene
            .r
            .credential_pending(scene.owner.project_id, Area::Main)
            .is_none()
    );
    let rows = scene
        .store
        .credential_list(scene.owner.project_id)
        .unwrap()
        .rows;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].fields.id, "committed");
}

#[tokio::test]
async fn p09_late_directory_sync_never_reexecutes_a_visible_fill() {
    use crate::storage::tests::{Fault as Cut, inject};
    let scene = stage(true).await;
    let form = open(&scene);
    let operation = locked(&scene.slot)
        .stream
        .as_ref()
        .unwrap()
        .fill
        .as_ref()
        .unwrap()
        .operation();
    inject("project-credentials", Cut::DirectoryTwice, || {
        assert_eq!(
            submit(&scene, &form, decision("visible", "one")),
            Err(Fault::DurabilityUncertain)
        );
    });
    let saved = scene.store.credential_list(scene.owner.project_id).unwrap();
    assert_eq!(saved.rows.len(), 2);
    assert_eq!(saved.rows[1].revision, operation);
    assert_eq!(
        submit(&scene, &form, decision("visible", "two")),
        Err(Fault::RequestExpired)
    );
    assert_eq!(
        scene
            .store
            .credential_list(scene.owner.project_id)
            .unwrap()
            .revision,
        saved.revision
    );
}

pub(super) fn browser_decision(engine: &str, form: &FillRequest, marker: &str) -> FillDecision {
    use std::process::Stdio;
    assert!(matches!(engine, "chromium" | "webkit"));
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/credential-form.mjs");
    let mut child = Command::new("node")
        .arg(script)
        .arg(engine)
        .env_remove("NODE_OPTIONS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(
        child.stdin.take().unwrap(),
        &json!({"pending":form,"marker":marker}),
    )
    .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "browser round trip failed");
    let Ok(answer) = serde_json::from_slice::<Value>(&output.stdout) else {
        panic!("missing browser reply")
    };
    assert!(
        answer["requestId"] == json!(form.request_id)
            && answer["revision"] == json!(form.revision)
            && answer["projectId"] == json!(form.owner.project_id)
            && answer["chatArea"] == form.owner.chat_area.name()
    );
    assert!(answer["decision"]["value"]["text"] == marker);
    serde_json::from_value(answer["decision"].clone()).expect("invalid decision shape")
}

pub(super) async fn pending(r: &Runtimes, owner: Execution) -> FillRequest {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(view) = r.credential_pending(owner.project_id, owner.chat_area) {
                assert_eq!(view.owner, owner);
                return view;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("no form for this execution")
}

#[tokio::test]
#[ignore = "Copied CLI and Node under ZONECODE_TEST_SET. Loopback and disposable profiles only."]
async fn installed_project_credential_fill() {
    let (tmp, store, [p, _], _) = setup();
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    assert_eq!(store.unlock_vault(false), "ready");
    let main = (p.project_id, Area::Main);
    let parallel = (p.project_id, Area::Parallel);
    for area in [main.1, parallel.1] {
        let mode = if area == Area::Main {
            Permission::AcceptEdits
        } else {
            Permission::BypassPermissions
        };
        store
            .change_policy(main.0, area, PolicyChange::PermissionMode(mode))
            .unwrap();
    }
    let marker = Uuid::new_v4().to_string();
    let check = marker.clone();
    let listener = toolbar::local(&store);
    let model = thread::spawn(move || {
        // Both calls must be pending together before either response. Cancellation is returned
        // to the parallel CLI first, while the main form remains live.
        for n in 0..6 {
            let (socket, body) = read_request(&listener);
            assert!(!body.to_string().contains(&check));
            let last = body["messages"].as_array().unwrap().last().unwrap();
            if matches!(n, 0 | 1 | 4) {
                let prompt = ["request-main", "request-parallel", "expire-parallel"]
                    [if n == 4 { 2 } else { n }];
                assert!(last.to_string().contains(prompt));
                assert!(
                    body["tools"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|tool| tool["name"] == CREATE_NAME)
                );
                let mut fields = metadata();
                fields["name"] = json!(prompt);
                upstream(socket, n, Some((CREATE_NAME, fields)), "");
            } else {
                let original = match n {
                    2 => 1,
                    3 => 0,
                    _ => 4,
                };
                let row = last["content"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["tool_use_id"] == format!("toolu_site_{original}"))
                    .unwrap();
                let detail = row["content"].to_string();
                assert_eq!(row["is_error"] == true, n != 3);
                assert!(detail.contains(match n {
                    2 => "cancelled",
                    3 => "user-chosen",
                    _ => "requestExpired",
                }));
                if n == 3 {
                    assert!(
                        detail.contains("revision")
                            && detail.contains("user")
                            && !detail.contains("urlPrefix")
                    );
                }
                upstream(socket, n, None, "continued");
            }
        }
    });
    let r = Runtimes::default();
    r.configure(Some(environment::Program::fixture(&tools)));
    r.open(&store, &store.recover_open().unwrap(), main.0);
    let start = |key, text| {
        let target = fifo::target(&r, &store, key);
        r.submit_text(&store, fifo::input(&store, target, text))
            .unwrap()
            .execution
            .unwrap()
    };
    let first = start(main, "request-main");
    let events = streaming::until(&r, first, |e| {
        matches!(e, Output::Permission { .. } | Output::Terminal { .. })
    })
    .await;
    let auth = events
        .iter()
        .find_map(|p| match &p.event {
            Output::Permission {
                request_id,
                name,
                input,
            } if name == CREATE_NAME && input.is_null() => Some(request_id),
            _ => None,
        })
        .expect("expected local permission before form");
    assert!(r.credential_pending(main.0, main.1).is_none());
    r.answer_confirmed(first, auth, ControlDecision::Allow)
        .await
        .unwrap();
    let a = pending(&r, first).await;
    let second = start(parallel, "request-parallel");
    let b = pending(&r, second).await;
    assert_ne!(a.request_id, b.request_id);
    assert!(a.fields.name == "request-main" && b.fields.name == "request-parallel");
    assert_eq!(pending(&r, first).await.request_id, a.request_id);
    assert_eq!(
        r.credential_resolve(
            main.0,
            main.1,
            b.request_id,
            b.revision,
            FillDecision::Cancel {}
        ),
        Err(Fault::RequestExpired)
    );
    r.credential_resolve(
        parallel.0,
        parallel.1,
        b.request_id,
        b.revision,
        FillDecision::Cancel {},
    )
    .unwrap();
    let terminal = |e: &Output| matches!(e, Output::Terminal { .. });
    streaming::until(&r, second, terminal).await;
    assert!(store.credential_list(main.0).unwrap().rows.is_empty());
    assert!(r.has_credential_request(main.0, main.1));
    let action = match std::env::var("ZONECODE_TEST_FILL_BROWSER") {
        Ok(engine) => browser_decision(&engine, &a, &marker),
        Err(_) => decision("user-chosen", &marker),
    };
    r.credential_resolve(main.0, main.1, a.request_id, a.revision, action)
        .unwrap();
    assert_eq!(
        r.credential_resolve(
            main.0,
            main.1,
            a.request_id,
            a.revision,
            decision("repeat", &marker)
        ),
        Err(Fault::RequestExpired)
    );
    let packets = streaming::until(&r, first, terminal).await;
    assert!(
        packets
            .iter()
            .all(|p| !json!(**p).to_string().contains(&marker))
    );
    assert!(
        !packets
            .iter()
            .any(|p| matches!(&p.event, Output::Question { .. }))
    );
    wait(&r, parallel, Status::Idle);
    let third = start(parallel, "expire-parallel");
    let expired = pending(&r, third).await;
    let mut expiry = store.credential_requests();
    if std::env::var("ZONECODE_TEST_FILL_TIMEOUT").as_deref() == Ok("real") {
        let elapsed = Instant::now();
        let observed = tokio::time::timeout(Duration::from_secs(250), expiry.recv())
            .await
            .expect("no deadline notification")
            .unwrap();
        assert_eq!(observed, expired.request_id);
        assert!(elapsed.elapsed() >= Duration::from_secs(235));
        println!(
            "native deadline without UI: {} ms",
            elapsed.elapsed().as_millis()
        );
    } else {
        let slot = locked(&r.registry).slots[&parallel].clone();
        locked(&slot)
            .stream
            .as_mut()
            .unwrap()
            .fill
            .as_mut()
            .unwrap()
            .elapse();
    }
    assert!(r.credential_pending(parallel.0, parallel.1).is_none());
    assert_eq!(
        r.credential_resolve(
            parallel.0,
            parallel.1,
            expired.request_id,
            expired.revision,
            decision("late", &marker)
        ),
        Err(Fault::RequestExpired)
    );
    streaming::until(&r, third, terminal).await;
    model.join().unwrap();
    let list = store.credential_list(main.0).unwrap();
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].fields.id, "user-chosen");
    for key in [main, parallel] {
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert!(!json!(q).to_string().contains(&marker));
        assert_eq!(q.submissions.len(), if key == main { 1 } else { 2 });
    }
    r.shutdown();
    // The CLI has closed its transcript writers. Inspect only the disposable fixture tree.
    fn audit(root: &Path, marker: &[u8]) -> usize {
        let mut count = 0;
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                count += audit(&entry.path(), marker);
            }
            if kind.is_file() {
                let data = fs::read(entry.path()).unwrap();
                assert!(
                    !data.windows(marker.len()).any(|part| part == marker),
                    "fixture marker must not leave the form"
                );
                count += 1;
            }
        }
        count
    }
    let checked =
        audit(&tmp.path().join("data"), marker.as_bytes()) + audit(&p.path, marker.as_bytes());
    assert!(checked > 0);
    println!("synthetic files checked: {checked}; marker hits: 0");
}
