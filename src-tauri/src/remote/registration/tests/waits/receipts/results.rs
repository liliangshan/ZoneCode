//! Actual settled queues, including the case where a shared submission was privately rewritten.
use super::*;
use crate::runtime::shared::Intent;

async fn call(l: &mut Lab, op: Value) -> Value {
    let (answer, gets) = request(l, op, Gate::Reject).await;
    assert_eq!(gets, 0);
    answer
}

async fn read(l: &mut Lab) -> Value {
    let response = call(l, json!({"op":"read"})).await;
    assert_eq!(response["code"], "");
    response["queue"]["snapshot"].clone()
}

#[tokio::test]
async fn shared_results_require_a_negotiated_mount_and_fresh_read() {
    let mut l = Lab::new().await;
    read(&mut l).await;
    let old = l.access();
    let link = l.reg.now().mount.as_ref().unwrap().link.clone();
    l.reg.disconnect(l.socket);
    l.socket = open(&l.reg, &link);
    l.heartbeat();
    assert!(!old.lease.live());
    assert_eq!(
        call(&mut l, json!({"op":"results"})).await["code"],
        "QUEUE_CONFLICT"
    );
    let mut hello: Value = serde_json::from_slice(&greeting(true, true)).unwrap();
    hello.as_object_mut().unwrap().remove("remoteResultsV1");
    let hello = Negotiated::from_hello(&serde_json::to_vec(&hello).unwrap()).unwrap();
    let legacy = Arc::new(Link::new(l.reg.pin.identity.clone(), hello));
    l.reg.disconnect(l.socket);
    l.socket = open(&l.reg, &legacy);
    l.heartbeat();
    let snap = read(&mut l).await;
    assert!(snap.get("resultSet").is_none() && snap.get("resultCount").is_none());
    assert_eq!(
        call(&mut l, json!({"op":"results"})).await["code"],
        "QUEUE_UNAVAILABLE"
    );
}

#[tokio::test]
async fn shared_results_exact_fields_and_per_viewer_revision() {
    let mut l = Lab::new().await;
    let before = evidence(&l);
    let list = json!({"op":"results"});
    assert_eq!(call(&mut l, list.clone()).await["code"], "QUEUE_CONFLICT");
    let snap = read(&mut l).await;
    assert_eq!(snap["resultCount"], 0);
    assert_eq!(snap["resultSet"].as_str().unwrap().len(), 64);
    assert!(snap.get("recentResultsAvailable").is_none());
    let (other, _) = request_as(
        &mut l,
        list.clone(),
        Gate::Reject,
        Some("other-viewer-0001"),
    )
    .await;
    assert_eq!(other["code"], "QUEUE_CONFLICT");
    let ok = call(&mut l, list).await;
    assert_eq!(
        ok["queue"],
        json!({"resultSet":snap["resultSet"],"results":{"items":[],"more":false}})
    );
    for op in [
        json!({"op":"results","itemId":null}),
        json!({"op":"results","itemId":"../not-an-item-id"}),
        json!({"op":"results","limit":1}),
        json!({"op":"resultDetail"}),
        json!({"op":"resultDetail","itemId":ID,"path":"other"}),
        json!({"op":"resultDetail","itemId":ID,"queueVersion":0}),
        json!({"op":"results","resultSet":snap["resultSet"]}),
        json!({"op":"resultDetail","itemId":ID,"executionId":ID}),
        json!({"op":"recentResults"}),
        json!({"op":"recentDetail","itemId":ID}),
    ] {
        assert_eq!(call(&mut l, op).await["code"], "INVALID_REQUEST");
    }
    assert_eq!(evidence(&l), before);
}

#[tokio::test]
async fn shared_results_bounded_cursor_and_no_unverified_body() {
    let mut l = Lab::new().await;
    let a = l.access();
    let old = read(&mut l).await;
    l.store
        .fixture_from(l.target, &a.lease.scope, a.lease.provenance.as_deref(), 23);
    l.heartbeat();
    let list = json!({"op":"results"});
    assert_eq!(call(&mut l, list.clone()).await["code"], "QUEUE_CONFLICT");
    let snap = read(&mut l).await;
    assert_ne!(snap["resultSet"], old["resultSet"]);
    assert_eq!(snap["resultCount"], 20);
    let q = session(&l).request_queue().unwrap();
    let before = evidence(&l);
    let mut op = list;
    for page in 0..2 {
        let response = call(&mut l, op).await;
        assert_eq!(response["code"], "");
        let rows = &response["queue"]["results"];
        assert_eq!(rows["more"], page == 0);
        let items = rows["items"].as_array().unwrap();
        assert_eq!(items.len(), 10);
        for (n, row) in items.iter().enumerate() {
            let index = 22 - page * 10 - n;
            assert_eq!(row["itemId"], q.results[index]["itemId"]);
            assert_eq!(row["number"], index + 1);
            assert_eq!(row["readable"], false);
        }
        op = json!({"op":"results","itemId":items[9]["itemId"]});
    }
    for bad in [
        q.results[0]["itemId"].clone(),
        q.results[22]["executionId"].clone(),
        json!(Uuid::new_v4()),
    ] {
        assert_eq!(
            call(&mut l, json!({"op":"results","itemId":bad})).await["code"],
            "NOT_FOUND"
        );
    }
    assert_eq!(
        call(
            &mut l,
            json!({"op":"resultDetail","itemId":q.results[22]["itemId"]})
        )
        .await["code"],
        "NOT_FOUND"
    );
    assert_eq!(evidence(&l), before);
    assert_eq!(before.2[0], 0);
}

#[tokio::test]
async fn shared_results_never_promote_missing_failed_cancelled_or_private_turns() {
    for (status, private) in [
        ("succeeded", true),
        ("succeeded", false),
        ("failed", false),
        ("cancelled", false),
    ] {
        let (mut l, saved, _) = settled::finish(true, private, status).await;
        let id = &saved["receipt"]["itemId"];
        let before = evidence(&l);
        let snap = read(&mut l).await;
        let list = call(&mut l, json!({"op":"results"})).await;
        let rows = list["queue"]["results"]["items"].as_array().unwrap();
        assert_eq!(rows.len(), usize::from(!private));
        assert_eq!(snap["resultCount"], rows.len());
        if !private {
            assert_eq!(rows[0]["status"], status);
            assert_eq!(rows[0]["readable"], false);
        }
        assert_eq!(
            call(&mut l, json!({"op":"resultDetail","itemId":id})).await["code"],
            "NOT_FOUND"
        );
        assert_eq!(evidence(&l), before);
    }
}

#[tokio::test]
async fn shared_results_verify_seal_provenance_lease_and_original_item() {
    let mut l = Lab::new().await;
    l.send(photos());
    let owner = l.written_question().await;
    let root = l._root.path();
    for file in ["finish-on-answer", "answer-with-text"] {
        std::fs::write(root.join("project").join(file), []).unwrap();
    }
    l.r.control_reply(owner);
    let decision = crate::runtime::ControlDecision::Respond {
        replies: vec![crate::runtime::QuestionReply {
            index: 0,
            choices: vec![0],
            custom: String::new(),
        }],
    };
    assert!(l.r.answer_execution(owner, "q", decision));
    timeout(LIMIT, async {
        while session(&l).request_queue().unwrap().results.is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    l.heartbeat();
    let q = session(&l).request_queue().unwrap();
    let item = q.results[0]["itemId"].clone();
    let snap = read(&mut l).await;
    let op = json!({"op":"resultDetail","itemId":item});
    let expected = json!({"resultSet":snap["resultSet"],"resultDetail":{"itemId":item,"text":"## Ready\n\nVerified reply 🧪","truncated":false}});
    let list = call(&mut l, json!({"op":"results"})).await;
    assert_eq!(list["queue"]["results"]["items"][0]["readable"], true);
    assert_eq!(call(&mut l, op.clone()).await["queue"], expected);
    session(&l)
        .confirm_report(&q.pending_reports[0], None)
        .unwrap();
    assert_eq!(call(&mut l, op.clone()).await["queue"], expected);
    let q = session(&l).request_queue().unwrap();
    let before = evidence(&l);
    let path = l
        ._root
        .path()
        .join("data/sessions")
        .join(l.target.project_id.to_string())
        .join("main/messages.jsonl");
    let bytes = std::fs::read_to_string(&path).unwrap();
    assert!(bytes.contains("internal-progress") && bytes.contains("Verified reply"));
    for forged in [
        bytes.replace("Verified reply", "foreign answer"),
        bytes.replace("internal-progress", "different"),
        format!("{bytes}{{"),
        String::new(),
    ] {
        std::fs::write(&path, forged).unwrap();
        assert_eq!(call(&mut l, op.clone()).await["code"], "NOT_FOUND");
        let list = call(&mut l, json!({"op":"results"})).await;
        assert_eq!(list["queue"]["results"]["items"][0]["readable"], false);
    }
    std::fs::remove_file(&path).unwrap();
    assert_eq!(call(&mut l, op.clone()).await["code"], "NOT_FOUND");
    std::fs::write(&path, bytes).unwrap();
    for change in 0..8 {
        let mut forged = q.clone();
        match change {
            0 => forged.results[0]["sharedScope"] = json!("other"),
            1 => forged.submissions[0]["sharedScope"] = json!("other"),
            2 => forged.results[0]["sharedProvenance"]["account"] = json!("other"),
            3 => forged.results[0]["executionId"] = json!(Uuid::new_v4()),
            4 => forged.results.push(forged.results[0].clone()),
            5 => forged.submissions.push(forged.submissions[0].clone()),
            6 => forged.results[0]["undelivered"] = json!({"reason":"moved"}),
            _ => forged.results[0]["sharedProvenance"] = Value::Null,
        }
        replace(&l, &forged);
        assert_eq!(call(&mut l, op.clone()).await["code"], "QUEUE_CONFLICT");
        assert_eq!(read(&mut l).await["resultCount"], 0);
        replace(&l, &q);
        assert_eq!(read(&mut l).await["resultSet"], snap["resultSet"]);
    }
    let mut expired = l.access();
    expired.deadline = crate::runtime::shared::steady();
    assert!(
        l.r.read_shared_result(
            &l.store,
            &expired,
            Intent::Results { item_id: None },
            snap["resultSet"].as_str().unwrap()
        )
        .await
        .is_err()
    );
    // The original session grant can disappear while the history reader is off the writer.
    let access = l.access();
    let revision = snap["resultSet"].as_str().unwrap();
    assert!(l.r.result_set_current(&l.store, &access, revision));
    let mut changed = q.clone();
    changed.results[0]["taskDetail"]["proof"] = json!("0".repeat(64));
    replace(&l, &changed);
    assert!(!l.r.result_set_current(&l.store, &access, revision));
    replace(&l, &q);
    assert_eq!(call(&mut l, op).await["queue"], expected);
    assert_eq!(evidence(&l), before);
    assert_eq!(before.2[0], 1);
}
