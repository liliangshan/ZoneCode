//! Read through the native project inventory, not the runtime slot's current selection.
use super::*;
use crate::storage::task_history::Target;

#[test]
fn task_history_does_not_dispatch_or_promote_unverified_text() {
    let (tmp, store, [p, other], mut startup) = setup();
    let id = p.project_id;
    let key = (id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, id);
    let t = target(&r, &store, key);
    let prompt = format!("{}甲", "同".repeat(180));
    let input = input(&store, t, &prompt);
    let receipt = r.submit_text(&store, input).unwrap();
    let q = saved(&store, t, |q| q.results.len() == 1 && q.items.is_empty());
    let dir = tmp
        .path()
        .join("data/sessions")
        .join(id.to_string())
        .join("main");
    let bytes = |name: &str| fs::read(dir.join(name)).unwrap();
    let snapshot = || {
        [
            bytes("queue.json"),
            bytes("messages.jsonl"),
            bytes("draft.json"),
        ]
    };
    let before = snapshot();
    let query = Uuid::new_v4();
    let page = json!(store.list_task_history(id, query, None).unwrap());
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert_eq!(
        page["rows"][0]["title"].as_str().unwrap().chars().count(),
        120
    );
    let entry_id = serde_json::from_value(page["rows"][0]["entryId"].clone()).unwrap();
    let entry = Target::History {
        entry_id,
        snapshot_id: query,
    };
    let read = |target| {
        store
            .read_task_detail(id, Uuid::new_v4(), target)
            .map(|d| json!(d))
    };
    let batch = Target::Batch {
        chat_area: t.chat_area,
        generation: t.generation,
        queue_id: t.queue_id,
        batch_id: receipt.item_id,
        item_id: receipt.item_id,
        execution_id: serde_json::from_value(q.results[0]["executionId"].clone()).unwrap(),
    };
    let body = read(entry).unwrap();
    assert_eq!(body["detail"]["original"], prompt, "{body}");
    assert_eq!(read(batch).unwrap()["detail"], body["detail"]);
    assert!(
        store
            .read_task_detail(other.project_id, Uuid::new_v4(), entry)
            .is_err()
    );
    assert_eq!(before, snapshot());
    assert_eq!(received(&r, &store, t), [prompt]);
    let transcript = dir.join("messages.jsonl");
    fs::write(
        &transcript,
        String::from_utf8(before[1].clone())
            .unwrap()
            .replace('甲', "乙"),
    )
    .unwrap();
    assert_eq!(read(entry).unwrap()["state"], "invalid");
    fs::remove_file(&transcript).unwrap();
    assert_eq!(read(batch).unwrap()["state"], "missing");
    fs::write(&transcript, &before[1]).unwrap();
    assert_eq!(snapshot(), before);
    assert!(r.matches_history_view(t));
    for field in ["queueId", "batchId", "itemId", "executionId"] {
        let mut forged = json!(batch);
        forged[field] = json!(Uuid::new_v4());
        assert!(read(serde_json::from_value(forged).unwrap()).is_err());
    }
    r.change_conversation(&store, &mut startup, t, None)
        .unwrap();
    assert!(!r.matches_history_view(t));
    assert!(read(batch).is_err());
    assert_eq!(read(entry).unwrap()["detail"], body["detail"]);
    let parallel = target(&r, &store, (id, Area::Parallel));
    r.change_conversation(&store, &mut startup, parallel, Some(t.queue_id))
        .unwrap();
    let moved = target(&r, &store, (id, Area::Parallel));
    assert!(r.matches_history_view(moved));
    assert_eq!(read(entry).unwrap()["detail"], body["detail"]);
    let mut rebound = json!(batch);
    rebound["chatArea"] = json!("parallel");
    rebound["generation"] = json!(moved.generation);
    assert_eq!(
        read(serde_json::from_value(rebound).unwrap()).unwrap()["detail"],
        body["detail"]
    );
    let listing = json!(store.list_task_history(id, Uuid::new_v4(), None).unwrap());
    assert_eq!(listing["rows"][0]["chatArea"], "main");
    assert_eq!(before, snapshot());
    store.cancel_task_history(id, query);
    assert!(read(entry).is_err());
    r.shutdown();
}
