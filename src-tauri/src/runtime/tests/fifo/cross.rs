//! Desktop actions use the real runtime; web and mini actions traverse separate authenticated
//! controller sockets. The fixture contains neither production logins nor a live model service.
use super::reconnect::Wire;
use super::*;
use crate::remote::{Action, Office, registration::Registration};
use crate::runtime::shared::{Access, Intent, Lease, Origin, Photos, Until};
mod photos;

/// Exercise the actual owner handler between request forwarding and delivery to the calling viewer.
struct Relay<'a> {
    wire: Wire,
    reg: Registration,
    socket: Uuid,
    office: &'a Office,
    store: &'a Store,
    runtime: &'a Runtimes,
    target: QueueTarget,
}

impl Relay<'_> {
    /// Send the current runtime state and await a matching controller ACK, never a viewer read.
    fn heartbeat(&mut self) -> Value {
        let status = self
            .reg
            .status(self.socket, self.store, self.runtime, self.target, true)
            .unwrap();
        let answer = self.wire.status(&status);
        assert_eq!(
            self.reg.registered(self.socket, &answer),
            Ok(self.target.chat_area)
        );
        status
    }

    /// Exercise a complete round trip without allowing the request to bypass the real relay.
    async fn roundtrip(&mut self, instruction: Value, expected: &str) -> Value {
        let raw = self.wire.exchange(&instruction);
        self.deliver(&raw, expected).await
    }

    /// Deliver a possibly delayed frame twice to the host. Only its first decision goes back to the viewer.
    async fn deliver(&mut self, raw: &[u8], expected: &str) -> Value {
        let result = self
            .reg
            .handle(self.socket, self.office, self.store, self.runtime, raw)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["code"], expected);
        let duplicate = self
            .reg
            .handle(self.socket, self.office, self.store, self.runtime, raw)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(duplicate["code"], "");
        let delivered: Value = serde_json::from_slice(&self.wire.exchange(&result)).unwrap();
        assert_eq!(delivered["code"], expected);
        assert_eq!(delivered["requestId"], result["requestId"]);
        assert_eq!(delivered["queue"], result["queue"]);
        delivered["queue"].clone()
    }

    /// Request a specific operation from one of the controller's two remote test viewers.
    async fn call(&mut self, viewer: &str, queue: Value, expected: &str) -> Value {
        self.roundtrip(
            json!({"type":"call","viewer":viewer,"queue":queue}),
            expected,
        )
        .await
    }

    /// Obtain a fresh snapshot without access to the native checkpoint or editor secrets.
    async fn read(&mut self, viewer: &str) -> Value {
        self.call(viewer, json!({"op":"read"}), "").await["snapshot"].clone()
    }
}

/// Submit, edit and execute all nine source/operator combinations. The native log is the
/// execution oracle, not the receipt count. A permission or version failure must never send text.
#[tokio::test]
#[ignore = "requires npm run test:cross against a disposable Workspace controller"]
async fn controller_matrix() {
    let port = std::env::var("ZONECODE_OFFICE_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let (_tmp, store, [project, _], startup) = setup();
    let id = project.project_id;
    let office = Office::isolated_registration(port);
    let lookup = office
        .act(
            &store,
            office.snapshot().await.revision(),
            Action::Refresh {},
        )
        .await;
    office
        .act(
            &store,
            lookup.revision(),
            Action::Authorize {
                project_id: id,
                name: "a".into(),
            },
        )
        .await;
    let reg = office.registration(&store, id).await.unwrap();
    let r = controlled(fixture, 8);
    r.open(&store, &startup, id);
    let main = target(&r, &store, (id, Area::Main));
    let parallel = target(&r, &store, (id, Area::Parallel));
    let session = store.session(id, Area::Main).unwrap();
    let mut wire = Wire::connect();
    let socket = wire.open(&reg, &office).await;
    let mut host = Relay {
        wire,
        reg,
        socket,
        office: &office,
        store: &store,
        runtime: &r,
        target: parallel,
    };
    host.heartbeat();
    host.target = main;
    host.heartbeat();
    let initial = host.read("web").await;
    let queue = initial["queueId"].clone();
    assert_eq!(queue.as_str().unwrap().len(), 64);
    if std::env::var_os("ZONECODE_PHOTO_CHECK").is_some() {
        photos::handoff(&mut host, &queue).await;
        host.reg.release_viewers(&store, &r, socket).unwrap();
        host.wire.close(&host.reg, socket);
        report_controller_inputs(&store, id);
        r.shutdown();
        return;
    }
    let forbidden: Value = serde_json::from_slice(
        &host
            .wire
            .exchange(&json!({"type":"denied","viewer":"mini","queue":{"op":"read"}})),
    )
    .unwrap();
    assert_eq!(forbidden["code"], "FORBIDDEN");
    host.call(
        "web",
        json!({"op":"pause","queueId":queue,"queueVersion":initial["version"]}),
        "",
    )
    .await;
    host.call(
        "mini",
        json!({"op":"resume","queueId":queue,"queueVersion":initial["version"]}),
        "QUEUE_CONFLICT",
    )
    .await;
    host.call("web",json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":0,"prompt":"/compact"}),"QUEUE_COMMAND_UNSUPPORTED").await;
    // A cancelled edit preserves the old text and advances the row revision. The other viewer
    // can remove it only at that revision, never by sequence or the old editor handle.
    let scrap_id = Uuid::new_v4();
    let scrap = host
        .call(
            "web",
            json!({"op":"submit","queueId":queue,"submissionId":scrap_id,
        "draftRevision":1,"prompt":"remove-before-execution"}),
            "",
        )
        .await;
    let scrap_item = &scrap["receipt"]["itemId"];
    host.call(
        "mini",
        json!({"op":"begin","queueId":queue,"itemId":scrap_item,"itemRevision":1}),
        "",
    )
    .await;
    host.call(
        "mini",
        json!({"op":"cancel","queueId":queue,"itemId":scrap_item,"itemRevision":2}),
        "",
    )
    .await;
    host.call(
        "web",
        json!({"op":"remove","queueId":queue,"itemId":scrap_item,"itemRevision":1}),
        "QUEUE_CONFLICT",
    )
    .await;
    host.call(
        "web",
        json!({"op":"remove","queueId":queue,"itemId":scrap_item,"itemRevision":3}),
        "",
    )
    .await;
    assert_eq!(
        host.call(
            "mini",
            json!({"op":"lookup","queueId":queue,"submissionId":scrap_id}),
            ""
        )
        .await,
        scrap
    );
    assert!(session.queue().unwrap().items.is_empty());
    let mut expected = Vec::new();
    for source in ["desktop", "web", "mini"] {
        for operator in ["desktop", "web", "mini"] {
            let raw = format!("{source}-{operator}");
            let edited = format!("edited-{raw}");
            let input = input(&store, main, &raw);
            let client = input.submission_id;
            let receipt = if source == "desktop" {
                host.reg
                    .submit_shared_desktop(&office, &store, &r, main, input)
                    .await
                    .unwrap()
            } else {
                let submit = json!({"op":"submit","queueId":queue,"submissionId":client,"draftRevision":5,"prompt":raw});
                let body = host.call(source, submit.clone(), "").await;
                assert_eq!(host.call(source, submit.clone(), "").await, body);
                let mut conflict = submit;
                conflict["prompt"] = json!("conflict");
                host.call(source, conflict, "SUBMISSION_CONFLICT").await;
                body
            };
            let lookup = host
                .call(
                    "mini",
                    json!({"op":"lookup","queueId":queue,"submissionId":client}),
                    "",
                )
                .await;
            assert_eq!(lookup, receipt);
            let item: Uuid = serde_json::from_value(receipt["receipt"]["itemId"].clone()).unwrap();
            if operator == "desktop" {
                let editor_id = Uuid::new_v4();
                r.change_queue(
                    &store,
                    main,
                    Begin {
                        item_id: item,
                        revision: 1,
                        editor_id,
                    },
                )
                .unwrap();
                r.change_queue(
                    &store,
                    main,
                    Save {
                        item_id: item,
                        revision: 2,
                        editor_id,
                        text: edited.clone(),
                        attachments: vec![],
                    },
                )
                .unwrap();
            } else {
                let other = if operator == "web" { "mini" } else { "web" };
                let lock = host
                    .call(
                        operator,
                        json!({"op":"begin","queueId":queue,"itemId":item,"itemRevision":1}),
                        "",
                    )
                    .await;
                assert_eq!(lock["itemRevision"], 2);
                if source == "desktop" {
                    assert_eq!(lock["desktopText"], raw);
                }
                let save = json!({"op":"save","queueId":queue,"itemId":item,"itemRevision":2,"prompt":edited});
                host.call(other, save.clone(), "QUEUE_CONFLICT").await;
                let ack = host.call(operator, save.clone(), "").await;
                assert_eq!(ack["itemRevision"], 3);
                host.call(operator, save, "QUEUE_CONFLICT").await;
            }
            expected.push(edited);
        }
    }
    let paused = session.queue().unwrap();
    assert_eq!(paused.items.len(), 9);
    assert_eq!(paused.paused.as_deref(), Some("manual"));
    let private = host.read("mini").await;
    assert_eq!(private["waitingCount"], 9);
    assert_eq!(private["canControl"], false);
    assert!(!private.to_string().contains("edited-web-desktop"));
    host.call(
        "mini",
        json!({"op":"remove","queueId":queue,"itemId":paused.items[0]["itemId"],"itemRevision":3}),
        "QUEUE_TARGET_CHANGED",
    )
    .await;
    host.call(
        "web",
        json!({"op":"resume","queueId":queue,"queueVersion":paused.version}),
        "QUEUE_TARGET_CHANGED",
    )
    .await;
    // Subscribe before resuming. Polling and decoding the entire queue every 5 ms
    // competes with the very writer the matrix is waiting for. Keep one 8 s bound.
    let finished = store.activity.subscribe();
    store.activity.configure(true, false, false);
    r.change_queue(
        &store,
        main,
        Resume {
            version: paused.version,
        },
    )
    .unwrap();
    let until = Instant::now() + Duration::from_secs(8);
    let mut committed = Vec::new();
    for _ in &expected {
        let Ok(notice) = finished.recv_timeout(until.saturating_duration_since(Instant::now()))
        else {
            let q = session.queue().unwrap();
            panic!(
                "timed out: rows={}, results={}, paused={}",
                q.items.len(),
                q.results.len(),
                q.paused.is_some()
            );
        };
        assert_eq!((notice.project_id, notice.chat_area), (id, Area::Main));
        assert_eq!(notice.kind, crate::storage::activity::Kind::Succeeded);
        committed.push(notice.execution_id);
    }
    store.activity.configure(false, false, false);
    let done = session.queue().unwrap();
    assert!(done.items.is_empty() && done.paused.is_none());
    assert_eq!(done.results.len(), 9);
    for ((row, item), run) in done.results.iter().zip(&paused.items).zip(committed) {
        assert_eq!(row["executionId"], json!(run));
        assert_eq!(row["itemId"], item["itemId"]);
    }
    assert_eq!(received(&r, &store, main), expected);
    host.heartbeat();
    let status = host.read("web").await;
    // Keep the default in the parallel area. The main-area picker must apply a *different*
    // model to prove persistence rather than merely echo a valid key for the current choice.
    let provider = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            crate::storage::ProviderEdit {
                id: provider.id,
                name: provider.name,
                protocol: provider.protocol,
                models: vec!["fixture".into(), "fixture-next".into()],
                base_url: provider.base_url,
                enabled: Some(true),
                revision: Some(provider.revision),
            },
            false,
            None,
        )
        .unwrap();
    let models = host
        .call("web", json!({"op":"models","queueId":queue}), "")
        .await;
    let alternative = models["models"]["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["label"] == "fixture-next" && entry["selected"] == false)
        .unwrap();
    let choice = &alternative["key"];
    assert_eq!(choice.as_str().unwrap().len(), 64);
    assert!(!models.to_string().contains("https://"));
    let set =
        json!({"op":"setModel","queueId":queue,"queueVersion":status["version"],"modelKey":choice});
    host.call("mini", set.clone(), "QUEUE_CONFLICT").await;
    assert_eq!(
        host.call("web", set.clone(), "").await["appliedModelKey"],
        *choice
    );
    host.call("web", set, "QUEUE_CONFLICT").await;
    assert_eq!(host.read("mini").await["currentModelLabel"], "fixture-next");
    assert!(
        store
            .request_settings(id, Area::Parallel, |prefs, _| Ok(prefs.normal_model_id))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store.provider_rows().unwrap()[0].default_model.as_deref(),
        Some("fixture")
    );
    assert_eq!(received(&r, &store, main), expected);
    // A late callback for the same recording must return the very same receipt, even
    // when the viewer has to reconnect. It cannot repeat the original task.
    let speech = json!({"op":"submit","submissionId":Uuid::new_v4(),"draftRevision":0,"queueId":queue,"prompt":"A"});
    let saved_voice = host.call("mini", speech.clone(), "").await;
    assert_eq!(host.call("web", speech, "").await, saved_voice);
    saved(&store, main, |q| {
        q.submissions
            .last()
            .is_some_and(|s| s["controls"][0]["state"] == "pending")
    });
    let pending = host.heartbeat();
    assert!(pending.get("waitReason").is_none());
    assert_eq!(pending["waitingApproval"], false);
    let question = pending["questions"][0]["id"].as_str().unwrap();
    let owner = wait(&r, (id, Area::Main), Status::Running)
        .execution
        .unwrap();
    assert_eq!(pending["runId"], json!(owner.execution_id));
    host.read("mini").await;
    host.roundtrip(
        json!({"type":"ask","viewer":"mini","questionId":question}),
        "",
    )
    .await;
    saved(&store, main, |q| q.results.len() == 10);
    host.heartbeat();
    host.call("web",json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":7,"prompt":"hold"}),"").await;
    saved(&store, main, |q| {
        q.items.first().is_some_and(|row| row["phase"] == "written")
    });
    // Inject only synthetic provider and CLI events into the actual written queue head.
    // The controller must receive neither external configuration nor the SDK argument/result.
    let before = r.outline(id, Area::Main).unwrap();
    let tool_event = |finish: bool| {
        use crate::providers::{Answer, Call, RequestSignal};
        let slot = r.registry.lock().unwrap().slots[&(id, Area::Main)].clone();
        let mut area = slot.lock().unwrap();
        let stream = area.stream.as_mut().unwrap();
        if finish {
            stream.ingest(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"fixture-call","content":"private-output"}]}}),false).unwrap();
            return;
        }
        let owner = stream.owner;
        let request = Uuid::new_v4();
        let answer = Answer {
            calls: vec![Call {
                id: "fixture-call".into(),
                name: "Read".into(),
                arguments: json!({"file_path":"/fixture/never-publish"}),
            }],
            ..Default::default()
        };
        stream.observe_request(owner, request, None, false, RequestSignal::Sending);
        stream.observe_request(
            owner,
            request,
            None,
            false,
            RequestSignal::Response("fixture-message"),
        );
        stream.bind_calls(request, &answer.calls, &store, false, None);
        stream.observe_request(
            owner,
            request,
            None,
            false,
            RequestSignal::Completed(&answer),
        );
        stream.ingest(&json!({"type":"assistant","message":{"id":"fixture-message","content":[{"type":"tool_use","id":"fixture-call","name":"Read","input":{"file_path":"/fixture/never-publish"}}]}}),false).unwrap();
    };
    tool_event(false);
    assert!(!r.matches_outline(&before));
    let active = host.heartbeat();
    assert_eq!(active["toolNames"], json!(["Read"]));
    assert!(
        !active.to_string().contains("never-publish")
            && !active.to_string().contains("fixture-call")
    );
    tool_event(true);
    let first = host.heartbeat();
    assert!(first.get("toolNames").is_none() && !first.to_string().contains("private-output"));
    assert_eq!(active["runId"], first["runId"]);
    let original = host.read("web").await;
    let mut delayed = json!({"op":"stop","queueId":queue,"queueVersion":original["version"],"runId":first["runId"]});
    let pending_stop = host
        .wire
        .exchange(&json!({"type":"call","viewer":"web","queue":delayed}));
    // Leave the already forwarded stop in transit. Locally stop its owner and start another
    // shared turn before the first frame reaches the Rust handler, without a new heartbeat.
    let previous = wait(&r, (id, Area::Main), Status::Running)
        .execution
        .unwrap();
    assert_eq!(
        r.stop_execution(previous).await,
        Some(TurnOutcome::Cancelled)
    );
    let mut successor = input(&store, main, "scope:successor");
    successor.model_id = "fixture-next".into();
    host.reg
        .submit_shared_desktop(&office, &store, &r, main, successor)
        .await
        .unwrap();
    let next = saved(&store, main, |q| {
        q.results.len() == 11 && q.items.first().is_some_and(|row| row["phase"] == "written")
    });
    host.deliver(&pending_stop, "QUEUE_CONFLICT").await;
    // Even an up-to-date queue version must not make a previous run ID valid again.
    delayed["queueVersion"] = json!(next.version);
    host.call("web", delayed, "QUEUE_CONFLICT").await;
    let running = host.heartbeat();
    assert_ne!(running["runId"], first["runId"]);
    assert_eq!(running["runId"], next.items[0]["executionId"]);
    assert_eq!(running["isGenerating"], true);
    let snapshot = host.read("mini").await;
    assert_eq!(snapshot["canStop"], true);
    assert_eq!(snapshot["runId"], running["runId"]);
    let mut stop = json!({"op":"stop","queueId":queue,"queueVersion":1,"runId":running["runId"]});
    host.call("web", stop.clone(), "QUEUE_CONFLICT").await;
    stop["queueVersion"] = snapshot["version"].clone();
    host.call("mini", stop, "").await;
    let end = saved(&store, main, |q| q.results.len() == 12);
    for (index, frame) in [(10, &first), (11, &running)] {
        assert_eq!(end.results[index]["status"], "cancelled");
        assert_eq!(end.results[index]["executionId"], frame["runId"]);
    }
    expected.extend(["A".into(), "hold".into(), "scope:successor".into()]);
    assert_eq!(received(&r, &store, main), expected);
    assert!(
        store
            .session(id, Area::Parallel)
            .unwrap()
            .queue()
            .unwrap()
            .items
            .is_empty()
    );
    // Exercise both review decisions through the real relay. Inject only the stranded checkpoint;
    // the CLI is idle and must never receive the placeholder itself, even after reviewResume.
    for keep in [true, false] {
        host.heartbeat();
        let idle = host.read("mini").await;
        host.call(
            "mini",
            json!({"op":"pause","queueId":queue,"queueVersion":idle["version"]}),
            "",
        )
        .await;
        for text in ["stranded", "after-review"] {
            host.call("web",json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":text}),"").await;
        }
        let mut q = session.queue().unwrap();
        let before = q.results.len();
        let item = q.items[0]["itemId"].clone();
        let execution = Uuid::new_v4();
        q.head = Some(serde_json::from_value(item.clone()).unwrap());
        q.items[0]["executionId"] = json!(execution);
        q.items[0]["phase"] = json!("written");
        q.items[0]["state"] = json!("running");
        q.items[0]["claimedRevision"] = json!(1);
        let record = q
            .submissions
            .iter_mut()
            .find(|s| s["itemId"] == item)
            .unwrap();
        record["execution"] = json!(Execution {
            project_id: id,
            chat_area: Area::Main,
            generation: main.generation,
            execution_id: execution
        });
        q.version += 1;
        session.save_queue(&q).unwrap();
        host.heartbeat();
        let stranded = host.read("web").await;
        assert_eq!(stranded["items"][0]["canStopItem"], true);
        let clear = json!({"op":"stopItem","queueId":queue,"queueVersion":q.version,"itemId":item,"itemRevision":1});
        host.call("mini", clear.clone(), "QUEUE_CONFLICT").await;
        host.call("web", clear, "").await;
        host.heartbeat();
        let held = host.read("mini").await;
        assert_eq!(held["items"][0]["reviewId"], json!(execution));
        assert_eq!(held["items"][0]["state"], "unknown");
        host.call(
            "web",
            json!({"op":"resume","queueId":queue,"queueVersion":held["version"]}),
            "REVIEW_REQUIRED",
        )
        .await;
        let op = if keep { "reviewStop" } else { "reviewResume" };
        let decision = json!({"op":op,"queueId":queue,"queueVersion":held["version"],"itemId":item,"itemRevision":held["items"][0]["revision"],"reviewId":execution});
        host.call("mini", decision, "").await;
        if keep {
            let held = host.read("web").await;
            assert_eq!(held["paused"], "manual");
            assert_eq!(received(&r, &store, main), expected);
            host.call(
                "web",
                json!({"op":"resume","queueId":queue,"queueVersion":held["version"]}),
                "",
            )
            .await;
        }
        let finished = saved(&store, main, |saved| saved.results.len() == before + 2);
        assert_eq!(finished.results[before]["status"], "unknown");
        assert_eq!(finished.results[before]["reviewed"], true);
        expected.push("after-review".into());
        assert_eq!(received(&r, &store, main), expected);
    }
    // Loss of the owner drops the outstanding editor and all execution rights. The last saved
    // content stays paused; a local Resume alone is insufficient for a shared head.
    host.heartbeat();
    let last = host.read("web").await;
    host.call(
        "web",
        json!({"op":"pause","queueId":queue,"queueVersion":last["version"]}),
        "",
    )
    .await;
    let waiting=host.call("mini",json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"keep-paused"}),"").await;
    host.call("web",json!({"op":"begin","queueId":queue,"itemId":waiting["receipt"]["itemId"],"itemRevision":1}),"").await;
    host.reg.release_viewers(&store, &r, socket).unwrap();
    host.wire.close(&host.reg, socket);
    let detached = session.queue().unwrap();
    assert_eq!(detached.items[0]["state"], "waiting");
    assert_eq!(detached.items[0]["text"], "keep-paused");
    assert_eq!(detached.paused.as_deref(), Some("manual"));
    assert!(
        r.change_queue(
            &store,
            main,
            Resume {
                version: detached.version
            }
        )
        .is_err()
    );
    assert_eq!(received(&r, &store, main), expected);
    report_controller_inputs(&store, id);
    r.shutdown();
}

/// Use the real queue writer while injecting a durable written head whose child is verified idle.
/// No process receives a stop, and an unknown item can only be skipped by an exact review.
#[test]
fn idle_placeholder_review_stop_and_review_resume() {
    shared_disposition(true);
}

#[test]
fn z19_shared_review_without_successor() {
    shared_disposition(false);
}

fn shared_disposition(tail: bool) {
    for keep in [true, false] {
        let (_tmp, store, [p, _], startup) = setup();
        let r = controlled(fixture, 5);
        r.open(&store, &startup, p.project_id);
        let t = target(&r, &store, (p.project_id, Area::Main));
        let session = store.session(p.project_id, t.chat_area).unwrap();
        let proof = Arc::new(());
        let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
        let access = Access {
            target: t,
            viewer: "isolated-client".into(),
            socket: Uuid::new_v4(),
            models: false,
            deadline: Instant::now() + Duration::from_secs(30),
            lease: Lease {
                scope: "scope".into(),
                provenance: None,
                account: Arc::downgrade(&proof),
                link: Arc::downgrade(&proof),
                connection: Arc::downgrade(&clock),
                expires: u64::MAX,
            },
        };
        r.change_queue(
            &store,
            t,
            Pause {
                version: session.queue().unwrap().version,
            },
        )
        .unwrap();
        for text in ["stranded", "after"]
            .into_iter()
            .take(if tail { 2 } else { 1 })
        {
            r.shared_send(
                &store,
                &access,
                Uuid::new_v4().to_string(),
                1,
                text.into(),
                Origin::Mobile(Photos::default()),
            )
            .unwrap();
        }
        let mut q = session.queue().unwrap();
        let item_id: Uuid = serde_json::from_value(q.items[0]["itemId"].clone()).unwrap();
        let review_id = Uuid::new_v4();
        q.head = Some(item_id);
        q.items[0]["executionId"] = json!(review_id);
        q.items[0]["phase"] = json!("written");
        q.items[0]["state"] = json!("running");
        q.items[0]["claimedRevision"] = json!(1);
        q.submissions[0]["execution"] = json!(Execution {
            project_id: t.project_id,
            chat_area: t.chat_area,
            generation: t.generation,
            execution_id: review_id
        });
        q.version += 1;
        session.save_queue(&q).unwrap();
        let first = r.shared_read(&store, &access, None).unwrap();
        assert_eq!(first["snapshot"]["items"][0]["canStopItem"], true);
        assert_eq!(first["snapshot"]["canStop"], false);
        r.shared_change(
            &store,
            &access,
            Intent::StopItem {
                queue_version: q.version,
                item_id,
                item_revision: 1,
            },
        )
        .unwrap();
        let unknown = session.queue().unwrap();
        let queue_version = unknown.version;
        let item_revision = 2;
        assert_eq!(unknown.items[0]["state"], "unknown");
        assert_eq!(
            r.shared_change(&store, &access, Intent::Resume { queue_version }),
            Err("REVIEW_REQUIRED")
        );
        let wrong = Intent::ReviewResume {
            queue_version,
            item_id,
            item_revision,
            review_id: Uuid::new_v4(),
        };
        assert_eq!(
            r.shared_change(&store, &access, wrong),
            Err("QUEUE_CONFLICT")
        );
        let action = if keep {
            Intent::ReviewStop {
                queue_version,
                item_id,
                item_revision,
                review_id,
            }
        } else {
            Intent::ReviewResume {
                queue_version,
                item_id,
                item_revision,
                review_id,
            }
        };
        r.shared_change(&store, &access, action).unwrap();
        let decision = startup
            .view(&store, p.project_id, t.chat_area)
            .unwrap()
            .review_decision;
        assert_eq!(
            decision,
            Some(
                json!({"format":1,"projectId":p.project_id,"chatArea":"main",
            "queueId":t.queue_id,"generation":t.generation,"itemId":item_id,"executionId":review_id,
            "action":if keep {"stop"} else {"review"},"version":queue_version+1})
            )
        );
        if !tail {
            let q = session.queue().unwrap();
            assert_eq!(q.version, queue_version + 1);
            assert_eq!(q.results.len(), 1);
            assert!(q.items.is_empty() && q.results[0]["reviewed"] == true);
            assert_eq!(q.paused.is_some(), keep);
            let slot = locked(&r.registry).slots[&(p.project_id, t.chat_area)].clone();
            let state = locked(&slot).state.clone();
            assert!(state.execution_ready && !state.recovery_pending && state.execution.is_none());
            assert_eq!(state.queue_version, q.version);
            assert_eq!(locked(&slot).flushed[0], 0);
            println!("z19 shared keep={keep} version=+1 result=1 user=0");
            r.shutdown();
            continue;
        }
        if keep {
            let saved = session.queue().unwrap();
            assert_eq!(saved.paused.as_deref(), Some("manual"));
            assert!(
                !profile(&store, (p.project_id, t.chat_area))
                    .join("received.jsonl")
                    .exists()
            );
            r.shared_change(
                &store,
                &access,
                Intent::Resume {
                    queue_version: saved.version,
                },
            )
            .unwrap();
        }
        let final_queue = saved(&store, t, |q| q.results.len() == 2);
        assert_eq!(final_queue.results[0]["status"], "unknown");
        assert_eq!(final_queue.results[0]["reviewed"], true);
        assert_eq!(received(&r, &store, t), ["after"]);
        r.shutdown();
    }
}
