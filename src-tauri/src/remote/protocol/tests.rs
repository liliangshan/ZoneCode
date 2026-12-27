//! The frozen frames and every way to spoil one. Both sides read the same copy of the contract.
use super::*;

fn contract() -> Value {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/remote-owner/remote-office-v1.json"
    )))
    .unwrap()
}

fn refusal(raw: impl AsRef<[u8]>) -> &'static str {
    match HostFrame::decode(raw.as_ref()) {
        Ok(_) => "",
        Err(refusal) => refusal.code(),
    }
}

/// The frames that the controller sends to a mounted host, as this version of it builds them.
fn sent() -> Vec<Value> {
    let frames = contract()["frames"].clone();
    let request = &frames["v1Request"];
    let with = |kind: &str, drop: &[&str], add: Value| {
        let mut frame = request.clone();
        let fields = frame.as_object_mut().unwrap();
        fields.retain(|name, _| !drop.contains(&name.as_str()));
        fields.extend(add.as_object().unwrap().clone());
        fields.insert("type".into(), json!(kind));
        frame
    };
    let relay = ["relayId", "identityVersion", "queue"];
    let run = "00000000-0000-4000-8000-000000000002";
    vec![
        frames["v1Attached"].clone(),
        frames["v1Detached"].clone(),
        frames["v1Registered"].clone(),
        frames["v1Saved"].clone(),
        request.clone(),
        with("queue.preview", &[], json!({"queue":{"op":"preview"}})),
        with(
            "queue.detach",
            &[
                "requestId",
                "relayId",
                "identityVersion",
                "deadline",
                "queue",
            ],
            json!({}),
        ),
        with(
            "question.answer",
            &relay,
            json!({"questionId":"fixture-question-01","selections":[{"selected":[0]}],"notes":""}),
        ),
        with("task.stop", &relay, json!({"runId":run})),
        with("task.restart", &relay, json!({"runId":""})),
        with("chat.select", &relay, json!({})),
        json!({"type":"workspace.revoked","epoch":"epoch-a","bindingId":"binding-a","ownerRevision":7,"mountId":"10",
            "computerId":"a","workspacePath":"file:///c%3A/work","directoryBinding":true}),
        json!({"type":"connection.renewed","epoch":"epoch-a","connectionId":"fixture-connection-a","resumeToken":"fixture-resume-0002"}),
    ]
}

/// The controller's frames are readable, and so is every refusal, with whatever part of the refused frame it repeats.
#[test]
fn every_frame_of_the_controller_is_read() {
    for frame in sent() {
        assert_eq!(refusal(frame.to_string()), "", "{}", frame["type"]);
    }
    let proof = json!({"bindingId":"binding-a","ownerRevision":7,"epoch":"epoch-a","mountId":"10"});
    let mut refused = json!({"type":"error","code":"BUSY","frame":"workspace.status","requestId":"fixture-request-0012"});
    // Only a refusal that names no frame ends the connection. One of a frame that could not be read has no proof either.
    for (raw, connection) in [
        (r#"{"type":"error","code":"RATE_LIMITED"}"#, true),
        (
            r#"{"type":"error","code":"INVALID_REQUEST","frame":"","requestId":""}"#,
            false,
        ),
    ] {
        let Ok(HostFrame::Refused(read)) = HostFrame::decode(raw.as_bytes()) else {
            panic!("expected a refusal");
        };
        assert!(read.proof.is_none() && read.connection == connection);
    }
    assert_eq!(refusal(refused.to_string()), "");
    for part in [
        proof,
        json!({"computerId":"a","workspacePath":"file:///c%3A/work","chatArea":"","conversationId":"","target":"","targetVersion":0}),
        json!({"seq":104}),
    ] {
        let part = part.as_object().unwrap().clone();
        refused.as_object_mut().unwrap().extend(part);
        assert_eq!(refusal(refused.to_string()), "");
    }
    let Ok(HostFrame::Refused(read)) = HostFrame::decode(refused.to_string().as_bytes()) else {
        panic!("expected a refusal");
    };
    assert!(read.code == "BUSY" && read.proof.unwrap().owner_revision == 7);
    refused.as_object_mut().unwrap().remove("mountId");
    assert_eq!(refusal(refused.to_string()), "HOST_PROOF_REQUIRED");
    // Only a manual read may ask for a new status first, and the answer needs no other field for it.
    let mut read = sent()[4].clone();
    read["refreshStatus"] = json!(true);
    let Ok(HostFrame::Operation(read)) = HostFrame::decode(read.to_string().as_bytes()) else {
        panic!("expected a request");
    };
    assert!(read.body.refresh_status && read.kind == OperationKind::Request);
}

/// Leave out, empty, rename or repeat each field of each frame. None of them is repaired or ignored.
#[test]
fn frames_are_taken_whole_or_not_at_all() {
    for frame in sent() {
        let kind = frame["type"].as_str().unwrap().to_owned();
        let mounted = frame.get("mountId").is_some();
        let text = frame.to_string();
        for (name, value) in frame.as_object().unwrap() {
            let vary = |change: &dyn Fn(&mut Fields)| {
                let mut other = frame.clone();
                change(other.as_object_mut().unwrap());
                refusal(other.to_string())
            };
            let missing = vary(&|f| drop(f.remove(name)));
            if mounted && RouteProof::NAMES.contains(&name.as_str()) {
                assert_eq!(missing, "HOST_PROOF_REQUIRED", "{kind} {name}");
            } else {
                assert_eq!(missing, "INVALID_REQUEST", "{kind} {name}");
            }
            let changes: [&dyn Fn(&mut Fields); 4] = [
                &|f| drop(f.insert(name.clone(), Value::Null)),
                &|f| drop(f.insert(name.clone(), json!([1]))),
                &|f| drop(f.insert(name.clone(), json!(1.5))),
                &|f| {
                    let value = f.remove(name).unwrap();
                    f.insert(name.to_uppercase(), value);
                },
            ];
            for (i, change) in changes.iter().enumerate() {
                let got = vary(change);
                assert!(!got.is_empty(), "{kind} {name} {i}");
            }
            let twice = format!("{},{}:{value}}}", &text[..text.len() - 1], json!(name));
            assert_eq!(refusal(twice), "INVALID_REQUEST", "{kind} {name}");
        }
        let with = |extra: &str| refusal(format!("{},{extra}}}", &text[..text.len() - 1]));
        for extra in [
            r#""protocolVersion":2"#,
            r#""viewRevision":"fixture""#,
            r#""refreshStatus":false"#,
            r#""constructor":{}"#,
            // A field that may be missing is still not empty.
            r#""runId":null"#,
            r#""seq":null"#,
        ] {
            assert_eq!(with(extra), "INVALID_REQUEST", "{kind} {extra}");
        }
        assert_eq!(refusal(format!("{text}{text}")), "INVALID_REQUEST");
        assert_eq!(refusal(&text[..text.len() - 1]), "INVALID_REQUEST");
    }
}

/// An earlier frame names no mount. It must not be read as one whose mount happens to be empty.
#[test]
fn earlier_and_unnegotiated_frames_are_refused() {
    let frames = &contract()["frames"];
    for (name, code) in [
        ("v0Registered", "HOST_PROOF_REQUIRED"),
        ("v0Request", "HOST_PROOF_REQUIRED"),
        ("v0Saved", "HOST_PROOF_REQUIRED"),
        ("v0RunSaved", "UNKNOWN_MESSAGE"),
        // Old draft carried executionId and no registered session or approval expiry.
        ("v1Approval", "INVALID_REQUEST"),
        ("v1Status", "UNKNOWN_MESSAGE"),
        ("v1Attach", "UNKNOWN_MESSAGE"),
        ("v1Hello", "UNKNOWN_MESSAGE"),
        ("viewerStop", "HOST_PROOF_REQUIRED"),
    ] {
        assert_eq!(refusal(frames[name].to_string()), code, "{name}");
    }
    let hello = |name: &str| Negotiated::from_hello(frames[name].to_string().as_bytes());
    assert_eq!(hello("v0Hello").err(), Some(Issue::Unsupported));
    assert_eq!(hello("v1Status").err(), Some(Issue::Invalid));
}

/// The vectors that are meant for the desktop, against the mount of the frozen example.
#[test]
fn late_answers_name_the_mount_they_belong_to() {
    let contract = contract();
    let open: RouteProof = {
        let mut attach = contract["frames"]["v1Attach"].clone();
        RouteProof::read(attach.as_object_mut().unwrap()).unwrap()
    };
    let mut seen = 0;
    for vector in contract["vectors"].as_array().unwrap() {
        let mut frame = contract["frames"][vector["frame"].as_str().unwrap()].clone();
        for (name, value) in vector["set"].as_object().into_iter().flatten() {
            frame[name] = value.clone();
        }
        let read = HostFrame::decode(frame.to_string().as_bytes());
        let got = match (vector["id"].as_str().unwrap(), read) {
            ("old-attach-ack", Ok(HostFrame::Attached(ack))) => {
                open.matches_ack("fixture-request-0010", &ack).err()
            }
            // Its report stays pending: the open connection has another epoch by then.
            ("old-saved", Ok(HostFrame::Saved(ack))) => {
                let mut next = open.clone();
                next.epoch = "epoch-b".into();
                next.mount_id = MountId(1);
                next.matches(&ack.proof).err()
            }
            ("legacy-run-saved", Err(refusal)) => Some(refusal),
            _ => continue,
        };
        seen += 1;
        let expected = match vector["expect"].as_str().unwrap() {
            "keepPending" => &["STALE_MOUNT", "UNKNOWN_MESSAGE"][..],
            _ => &["STALE_MOUNT"][..],
        };
        assert!(expected.contains(&got.unwrap().code()), "{}", vector["id"]);
    }
    assert_eq!(seen, 3);
    // The order of the checks: connection, grant, mount.
    let other = |change: &dyn Fn(&mut RouteProof)| {
        let mut proof = open.clone();
        change(&mut proof);
        open.matches(&proof).err().map(Refusal::code)
    };
    assert_eq!(other(&|_| ()), None);
    assert_eq!(other(&|p| p.epoch = "epoch-b".into()), Some("STALE_MOUNT"));
    assert_eq!(
        other(&|p| p.binding_id = "binding-b".into()),
        Some("STALE_MOUNT")
    );
    assert_eq!(
        other(&|p| (p.owner_revision, p.mount_id) = (6, MountId(9000))),
        Some("STALE_OWNER")
    );
    assert_eq!(other(&|p| p.mount_id = MountId(9000)), Some("STALE_MOUNT"));
    let ack = |request: &str| MountReceipt {
        proof: open.clone(),
        request_id: request.into(),
        code: String::new(),
    };
    assert_eq!(open.matches_ack("one", &ack("one")), Ok(()));
    assert_eq!(
        open.matches_ack("one", &ack("two")),
        Err(Refusal::StaleMount)
    );
}

/// One mount has one name, and names are ordered by their number.
#[test]
fn mount_numbers_have_one_spelling() {
    let read = |text: &str| serde_json::from_value::<MountId>(json!(text));
    for text in ["1", "9", "10", "9007199254740991"] {
        assert_eq!(json!(read(text).unwrap()), text);
    }
    assert!(read("9").unwrap() < read("10").unwrap());
    for text in [
        "",
        "0",
        "010",
        "+1",
        "-1",
        " 1",
        "1 ",
        "1e3",
        "1.0",
        "0x1",
        "１",
        "9007199254740992",
        "18446744073709551616",
    ] {
        assert!(read(text).is_err(), "{text:?}");
    }
    assert!(serde_json::from_value::<MountId>(json!(10)).is_err());
    assert_eq!((MountId::new(0), MountId::new(MAX_SAFE + 1)), (None, None));
}

/// Sizes and depth are limited before anything is kept. Numbers have to be exact integers.
#[test]
fn oversized_nested_and_inexact_frames_are_refused() {
    let mut request = sent()[4].clone();
    let prompt = |size: usize| json!({"op":"submit","prompt":"x".repeat(size)});
    request["queue"] = prompt(90 * 1024);
    assert_eq!(refusal(request.to_string()), "");
    request["queue"] = prompt(97 * 1024);
    assert_eq!(refusal(request.to_string()), "INVALID_REQUEST");
    let mut preview = sent()[5].clone();
    preview["queue"] = prompt(23 * 1024);
    assert_eq!(refusal(preview.to_string()), "");
    preview["queue"] = prompt(24 * 1024);
    assert_eq!(refusal(preview.to_string()), "INVALID_REQUEST");
    for (depth, code) in [
        (30, ""),
        (31, "INVALID_REQUEST"),
        (90_000, "INVALID_REQUEST"),
    ] {
        request["queue"] = json!({"op":"DEEP"});
        let nested = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        let raw = request.to_string().replace("\"DEEP\"", &nested);
        let code = if raw.len() > LARGE {
            "INVALID_REQUEST"
        } else {
            code
        };
        assert_eq!(refusal(raw), code, "{depth}");
    }
    // A repeated name deep inside an operation would otherwise reach the queue with one of its two values.
    let raw = sent()[4].to_string();
    let twice = raw.replace(r#"{"op":"read"}"#, r#"{"op":"read","op":"stop"}"#);
    assert_ne!(raw, twice);
    assert_eq!(refusal(twice), "INVALID_REQUEST");
    for (name, value) in [
        ("ownerRevision", "0"),
        ("ownerRevision", "7.0"),
        ("ownerRevision", "-7"),
        ("ownerRevision", "9007199254740992"),
        ("ownerRevision", "70000000000000000000000"),
        ("ownerRevision", "\"7\""),
        ("epoch", "\"\""),
        ("bindingId", "\"a/b\""),
        ("targetVersion", "1e0"),
        ("chatArea", "\"side\""),
        ("browserId", "\"short\""),
        ("requestId", "\"\""),
        ("relayId", "\"\""),
        ("deadline", "-1"),
        ("queue", "[]"),
    ] {
        let mut frame = sent()[4].clone();
        frame[name] = json!("CHANGED");
        let raw = frame.to_string().replace("\"CHANGED\"", value);
        assert_eq!(refusal(raw), "INVALID_REQUEST", "{name} {value}");
    }
    for raw in ["", "null", "[]", "7", "{}", "\u{feff}{}", r#"{"type":7}"#] {
        assert_eq!(refusal(raw), "INVALID_REQUEST");
    }
    assert_eq!(refusal(b"{\"type\":\"\xff\"}"), "INVALID_REQUEST");
}

/// The greeting decides whether there is a usable connection. Later capabilities are ignored; a missing promise of this
/// one is not.
#[test]
fn greetings_need_confirmed_capabilities_and_a_proof() {
    let good = contract()["frames"]["v1Hello"].clone();
    let greet = |hello: &Value| Negotiated::from_hello(hello.to_string().as_bytes());
    let with = |name: &str, value: Value| {
        let mut hello = good.clone();
        hello[name] = value;
        greet(&hello)
    };
    let without = |name: &str| {
        let mut hello = good.clone();
        hello.as_object_mut().unwrap().remove(name).unwrap();
        greet(&hello)
    };
    let hello = greet(&good).unwrap();
    assert!(hello.shared_queue && !hello.remote_models && hello.host_id.is_none());
    assert!(!hello.desktop_wait && !hello.remote_questions);
    assert!(!hello.batch_sync);
    assert!(with("batchSyncV1", json!(true)).unwrap().batch_sync);
    assert_eq!(
        with("batchSyncV1", json!("true")).err(),
        Some(Issue::Invalid)
    );
    let waits = with("desktopWaitV1", json!(true)).unwrap();
    assert!(waits.desktop_wait && !waits.remote_questions);
    assert!(
        !with("remoteQuestionsV1", json!(true))
            .unwrap()
            .remote_questions
    );
    assert_eq!(
        with("desktopWaitV1", json!("true")).err(),
        Some(Issue::Invalid)
    );
    assert_eq!(hello.budget.unwrap().used(), 43);
    assert!(with("tomorrowV9", json!({"any":[1]})).is_ok());
    assert_eq!(
        with("hostId", json!("host-a")).unwrap().host_id.as_deref(),
        Some("host-a")
    );
    for name in ["hostBindingV1", "mountV1"] {
        assert_eq!(without(name).err(), Some(Issue::Unsupported));
        assert_eq!(with(name, json!(false)).err(), Some(Issue::Unsupported));
        assert_eq!(with(name, json!("true")).err(), Some(Issue::Invalid));
    }
    for name in [
        "type",
        "epoch",
        "connectionId",
        "identityVersion",
        "resumeToken",
    ] {
        assert_eq!(without(name).err(), Some(Issue::Invalid), "{name}");
        assert_eq!(with(name, Value::Null).err(), Some(Issue::Invalid));
    }
    for (name, value) in [
        ("epoch", json!("")),
        ("connectionId", json!("a b")),
        ("identityVersion", json!(0)),
        ("resumeToken", json!("short")),
        ("resumeToken", json!("with a space in it")),
        ("resumeToken", json!("x".repeat(257))),
    ] {
        assert_eq!(with(name, value).err(), Some(Issue::Invalid), "{name}");
    }
    let raw = good.to_string();
    let twice = raw.replace(r#""remaining":197"#, r#""remaining":1,"remaining":197"#);
    assert_ne!(raw, twice);
    assert_eq!(
        Negotiated::from_hello(twice.as_bytes()).err(),
        Some(Issue::Invalid)
    );
}

/// D22, desktop side. A count that is missing or contradicts itself is no count. It never becomes a full budget.
#[test]
fn only_consistent_budget_snapshots_count() {
    let contract = contract();
    let good = &contract["frames"]["v1Hello"];
    let mut valid = Vec::new();
    for case in contract["budget"]["cases"].as_array().unwrap() {
        let mut hello = good.clone();
        hello["frameBudget"] = case["snapshot"].clone();
        let hello = Negotiated::from_hello(hello.to_string().as_bytes()).unwrap();
        // The frozen arithmetic: what is left of the smaller limit after the larger use. The scheduler applies it.
        let limits = &contract["budget"];
        let allowed = hello.budget.map_or(0, |b| {
            let local = limits["localLimit"].as_u64().unwrap();
            let used = case["localUsed"].as_u64().unwrap_or(0).max(b.used());
            local.min(b.limit).saturating_sub(used)
        });
        let id = case["id"].as_str().unwrap();
        assert_eq!(case["allow"], allowed, "{id}");
        if hello.budget.is_some() {
            valid.push(id.to_owned());
        }
    }
    assert_eq!(
        valid,
        [
            "full",
            "partial",
            "local-stricter",
            "smaller-server",
            "reserve-only",
            "empty"
        ]
    );
    for snapshot in [
        json!({"windowMs":60000,"limit":240,"remaining":240,"nextAvailableInMs":1,"fullyReleasedInMs":1}),
        json!({"windowMs":60000,"limit":240,"remaining":239,"nextAvailableInMs":0,"fullyReleasedInMs":0}),
        json!({"windowMs":60000,"limit":240,"remaining":239,"nextAvailableInMs":1,"fullyReleasedInMs":60001}),
        json!({"windowMs":0,"limit":240,"remaining":240,"nextAvailableInMs":0,"fullyReleasedInMs":0}),
        json!({"windowMs":60000,"limit":0,"remaining":0,"nextAvailableInMs":0,"fullyReleasedInMs":0}),
        json!({"windowMs":60000,"limit":240,"remaining":-1,"nextAvailableInMs":1,"fullyReleasedInMs":1}),
        json!({"windowMs":60000,"limit":240,"remaining":197.0,"nextAvailableInMs":1,"fullyReleasedInMs":1}),
        json!({"windowMs":60000,"limit":240,"remaining":197,"nextAvailableInMs":1,"fullyReleasedInMs":1,"resetAt":1}),
        json!([]),
        json!("full"),
    ] {
        assert_eq!(
            FrameBudgetSnapshot::read(snapshot.clone()),
            None,
            "{snapshot}"
        );
    }
}
