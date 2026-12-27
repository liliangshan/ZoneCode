//! End-to-end image relay. Only generated JPEGs and disposable local data participate.
use super::*;
use crate::storage::digest;
use base64::{Engine as _, engine::general_purpose::STANDARD};
mod faults;

/// Ask the real web HTTP endpoint for a preview. Only its digest or an unavailable response
/// returns over the fixture pipe. Bytes must never appear in a WebSocket result.
async fn preview(
    host: &mut Relay<'_>,
    queue: &Value,
    id: &Value,
    revision: u64,
    handle: &Value,
    expected: Option<&str>,
) {
    let wire = host.wire.exchange(&json!({"type":"preview","queue":{
        "queueId":queue,"itemId":id,"itemRevision":revision,"resourceId":handle
    }}));
    let result = host
        .reg
        .handle(host.socket, host.office, host.store, host.runtime, &wire)
        .await
        .unwrap();
    assert!(result.is_none());
    let view: Value =
        serde_json::from_slice(&host.wire.exchange(&json!({"type":"previewResult"}))).unwrap();
    if let Some(hash) = expected {
        assert_eq!(view["status"], 200);
        assert_eq!(view["digest"], hash);
    } else {
        assert_eq!(view, json!({"status":404}));
    }
}

/// Hash the actual image blocks written to the controlled child, in order, independently of
/// the stored manifest. Image-only submissions must not acquire synthetic caption blocks.
fn verify_input(frame: &Value, hashes: &[&str], caption: &str) {
    let blocks = frame["content"].as_array().unwrap();
    assert_eq!(
        blocks.len(),
        hashes.len() + usize::from(!caption.is_empty())
    );
    for (block, hash) in blocks.iter().zip(hashes) {
        assert_eq!(block["type"], "image");
        assert_eq!(block["source"]["media_type"], "image/jpeg");
        let bytes = STANDARD
            .decode(block["source"]["data"].as_str().unwrap())
            .unwrap();
        assert_eq!(digest(&bytes), *hash);
    }
    if !caption.is_empty() {
        assert_eq!(blocks.last().unwrap()["text"], caption);
    }
}

/// Exercise submit, edit, preview and expiry on the original authenticated sockets. Confirm that
/// the first image of a failed batch never gets an independent receipt or alters the old revision.
pub(super) async fn handoff(host: &mut Relay<'_>, queue: &Value) {
    let (r, store, target) = (host.runtime, host.store, host.target);
    let session = store.session(target.project_id, target.chat_area).unwrap();
    let original = session.queue().unwrap();
    host.call(
        "web",
        json!({"op":"pause","queueId":queue,"queueVersion":original.version}),
        "",
    )
    .await;
    let refs: [String; 3] =
        serde_json::from_slice(&host.wire.exchange(&json!({"type":"upload"}))).unwrap();
    let [a, b, c] = refs.each_ref().map(|s| s.split_once('/').unwrap().1);
    assert!(a != b && b != c && c != a);
    let missing = format!("{}/{}", &refs[0][..10], "0".repeat(64));
    let failed_id = Uuid::new_v4();
    let before = session.queue().unwrap();
    let failed = json!({"op":"submit","queueId":queue,"submissionId":failed_id,"draftRevision":1,
        "prompt":"never-send-alone","images":[{"ref":refs[0]},{"ref":missing}]});
    let rejected = host.call("web", failed, "INPUT_IMAGE_UNAVAILABLE").await;
    assert!(rejected.is_null());
    assert_eq!(session.queue().unwrap().version, before.version);
    assert!(session.queue().unwrap().items.is_empty());
    assert!(
        host.call(
            "mini",
            json!({"op":"lookup","queueId":queue,"submissionId":failed_id}),
            ""
        )
        .await["receipt"]
            .is_null()
    );

    let submit = json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":2,
        "prompt":"original","images":[{"ref":refs[0]},{"ref":refs[1]}]});
    let receipt = host.call("web", submit.clone(), "").await;
    let item = &receipt["receipt"]["itemId"];
    let local = session.queue().unwrap();
    let files = crate::runtime::attachments::manifest(&local.items[0]).unwrap();
    assert_eq!(files.len(), 2);
    for (file, hash) in files.iter().zip([a, b]) {
        assert_eq!(digest(&session.attachment(file).unwrap()), hash);
    }
    let first = host.read("mini").await;
    let images = &first["items"][0]["images"];
    let old = &images[0]["resourceId"];
    let retained = &images[1]["resourceId"];
    assert!(old.is_string() && retained.is_string());
    for file in &files {
        assert!(!first.to_string().contains(&file.id.to_string()));
    }
    assert!(!first.to_string().contains(a));
    preview(host, queue, item, 1, old, Some(a)).await;
    let lock = host
        .call(
            "mini",
            json!({"op":"begin","queueId":queue,"itemId":item,"itemRevision":1}),
            "",
        )
        .await;
    assert_eq!(lock["itemRevision"], 2);
    let original_edit = session.queue().unwrap();
    let mut save = json!({"op":"save","queueId":queue,"itemId":item,"itemRevision":2,"prompt":"edited",
        "images":[{"ref":refs[2]},{"ref":missing}]});
    host.call("mini", save.clone(), "INPUT_IMAGE_UNAVAILABLE")
        .await;
    assert_eq!(session.queue().unwrap().items, original_edit.items);
    assert_eq!(session.queue().unwrap().version, original_edit.version);
    preview(host, queue, item, 2, old, Some(a)).await;
    save["images"] = json!([{"resourceId":retained},{"ref":refs[2]}]);
    host.call("web", save.clone(), "QUEUE_CONFLICT").await;
    let changed = host.call("mini", save.clone(), "").await;
    assert_eq!(changed["itemRevision"], 3);
    host.call("mini", save, "QUEUE_CONFLICT").await;
    let row = &host.read("web").await["items"][0];
    assert_eq!(row["revision"], 3);
    assert_eq!(row["images"][0]["resourceId"], *retained);
    let new_handle = &row["images"][1]["resourceId"];
    preview(host, queue, item, 2, retained, None).await;
    preview(host, queue, item, 3, old, None).await;
    preview(host, queue, item, 3, new_handle, Some(c)).await;

    // Mobile image-only messages have no prompt field after the Go relay serializes them.
    let pure = host
        .call(
            "mini",
            json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),
        "draftRevision":3,"images":[{"ref":refs[0]},{"ref":refs[1]}]}),
            "",
        )
        .await;
    let pure_id = &pure["receipt"]["itemId"];
    preview(host, queue, pure_id, 1, retained, None).await;
    host.call(
        "web",
        json!({"op":"begin","queueId":queue,"itemId":pure_id,"itemRevision":1}),
        "",
    )
    .await;
    host.call(
        "web",
        json!({"op":"save","queueId":queue,"itemId":pure_id,"itemRevision":2,
        "images":[{"resourceId":retained}]}),
        "INVALID_IMAGE",
    )
    .await;
    // Swap two retained handles without staging another copy. The CLI, not the
    // receipt, proves the final order after controller expiry and viewer departure.
    let pure_view = host.read("web").await;
    let pure_images = &pure_view["items"][1]["images"];
    let swapped = json!([{"resourceId":pure_images[1]["resourceId"]},
        {"resourceId":pure_images[0]["resourceId"]}]);
    host.call(
        "web",
        json!({"op":"save","queueId":queue,"itemId":pure_id,"itemRevision":2,"images":swapped}),
        "",
    )
    .await;

    // An explicitly shared desktop message is editable only from the full begin response.
    let summary = "长".repeat(160);
    let body = format!("{summary}末尾不可丢失");
    let desktop = host
        .reg
        .submit_shared_desktop(host.office, store, r, target, input(store, target, &body))
        .await
        .unwrap();
    let desk_id = &desktop["receipt"]["itemId"];
    let desk_snapshot = host.read("web").await;
    assert_eq!(desk_snapshot["items"][2]["summary"], summary);
    assert!(!desk_snapshot.to_string().contains("末尾不可丢失"));
    let locked = host
        .call(
            "web",
            json!({"op":"begin","queueId":queue,"itemId":desk_id,"itemRevision":1}),
            "",
        )
        .await;
    assert_eq!(locked["desktopText"], body);
    host.call(
        "web",
        json!({"op":"save","queueId":queue,"itemId":desk_id,"itemRevision":2,"prompt":summary}),
        "QUEUE_CONFLICT",
    )
    .await;
    assert_eq!(session.queue().unwrap().items[2]["text"], body);
    host.call(
        "web",
        json!({"op":"cancel","queueId":queue,"itemId":desk_id,"itemRevision":2}),
        "",
    )
    .await;
    host.call(
        "web",
        json!({"op":"remove","queueId":queue,"itemId":desk_id,"itemRevision":3}),
        "",
    )
    .await;

    // Use a genuine area-owned file, not an invalid UUID, for the privacy boundary.
    let mut private = input(store, target, "private-selection /Users/fixture/notes");
    private.attachments.push(FileInput::Upload {
        name: "private-photo.jpg".into(),
        base64: STANDARD.encode(session.attachment(&files[0]).unwrap()),
    });
    let own = r.submit_text(store, private).unwrap();
    let own_row = &session.queue().unwrap().items[2];
    let own_file = crate::runtime::attachments::manifest(own_row)
        .unwrap()
        .remove(0);
    session
        .save_draft(0, "never-share-draft".into(), vec![own_file.clone()])
        .unwrap();
    let view = host.read("mini").await;
    let serialized = view.to_string();
    for forbidden in [
        "private-selection",
        "private-photo",
        "/Users/",
        "never-share-draft",
        "base64",
        "sharedImages",
        &own_file.id.to_string(),
        &own.item_id.to_string(),
    ] {
        assert!(!serialized.contains(forbidden));
    }
    assert_eq!(view["items"][2]["manageable"], false);
    preview(
        host,
        queue,
        &json!(own.item_id),
        1,
        &json!(format!("{}.jpg", own_file.id)),
        None,
    )
    .await;
    r.change_queue(
        store,
        target,
        Remove {
            item_id: own.item_id,
            revision: 1,
        },
    )
    .unwrap();

    // The real controller's retention sweep deletes the bucket before either task is dispatched.
    let cleared: Value =
        serde_json::from_slice(&host.wire.exchange(&json!({"type":"expire"}))).unwrap();
    assert_eq!(cleared["expired"], true);
    assert_eq!(host.call("web", submit.clone(), "").await, receipt);
    let mut reordered = submit;
    reordered["images"].as_array_mut().unwrap().reverse();
    host.call("web", reordered, "SUBMISSION_CONFLICT").await;
    preview(host, queue, item, 3, new_handle, Some(c)).await;
    for kind in ["leave", "nextDetach"] {
        let raw = host.wire.exchange(&json!({"type":kind}));
        assert!(
            host.reg
                .handle(host.socket, host.office, store, r, &raw)
                .await
                .unwrap()
                .is_none()
        );
    }
    let ready = session.queue().unwrap();
    assert_eq!(ready.items.len(), 2);
    assert_eq!(ready.paused.as_deref(), Some("manual"));
    let checkpoint = serde_json::to_string(&ready).unwrap();
    for locator in &refs {
        assert!(!checkpoint.contains(locator));
    }
    assert!(!checkpoint.contains("base64"));
    r.change_queue(
        store,
        target,
        Resume {
            version: ready.version,
        },
    )
    .unwrap();
    let done = saved(store, target, |q| q.results.len() == 2);
    assert!(done.items.is_empty() && done.results.iter().all(|s| s["status"] == "succeeded"));
    let path = profile(store, (target.project_id, target.chat_area)).join("received.jsonl");
    let log: Vec<Value> = fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(log.len(), 2);
    verify_input(&log[0], &[b, c], "edited");
    verify_input(&log[1], &[b, a], "");
    assert_eq!(session.draft().unwrap().text, "never-share-draft");
    assert!(
        store
            .session(target.project_id, Area::Parallel)
            .unwrap()
            .queue()
            .unwrap()
            .items
            .is_empty()
    );
}
