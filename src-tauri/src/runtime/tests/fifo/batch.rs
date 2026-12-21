//! Serialize the two possible races at a real child control boundary, not with sleeps.
use super::*;
use crate::storage::tests::{Fault, failing};

fn numbers(batch: &Value) -> Vec<u64> {
    batch["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["number"].as_u64().unwrap())
        .collect()
}

#[test]
fn batch_admission_before_and_after_last_settlement() {
    for early in [true, false] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let t = target(&r, &store, key);
        fs::write(profile(&store, key).join("gate-C"), []).unwrap();
        let session = store.session(key.0, key.1).unwrap();
        let view = || json!(startup.view(&store, key.0, key.1).unwrap().queue);
        let send = |s| r.submit_text(&store, input(&store, t, s)).unwrap();
        let a = send("A");
        let b = input(&store, t, "B");
        r.submit_text(&store, b.clone()).unwrap();
        let c = send("C");
        assert_eq!(view()["batch"]["total"], 3);
        answer(&r, a.execution.unwrap());
        let q = saved(&store, t, |q| {
            q.head == Some(c.item_id) && q.submissions[2]["controls"][0]["state"] == "pending"
        });
        let active = json!(q);
        assert_eq!(active["displayBatch"]["atVersion"], q.version);
        assert_eq!(view()["batch"]["completed"], 2);
        assert_eq!(view()["batch"]["currentItemId"], json!(c.item_id));
        let owner = serde_json::from_value(q.submissions[2]["execution"].clone()).unwrap();
        let d = input(&store, t, "D");
        if !early {
            answer(&r, owner);
            saved(&store, t, |q| q.items.is_empty());
            let before = json!(session.queue().unwrap());
            assert_eq!(view()["batch"]["phase"], "succeeded");
            assert_eq!(view()["batch"]["completed"], 3);
            r.submit_text(&store, b.clone()).unwrap();
            for fault in [Fault::Full, Fault::Replace] {
                failing("queue.json", fault, || r.submit_text(&store, d.clone()));
                assert_eq!(json!(session.queue().unwrap()), before);
                assert_eq!(received(&r, &store, t), ["A", "B", "C"]);
            }
        }
        let receipt = r.submit_text(&store, d.clone()).unwrap();
        if early {
            answer(&r, owner);
        }
        let done = saved(&store, t, |q| q.results.len() == 4 && q.items.is_empty());
        r.submit_text(&store, d).unwrap();
        r.submit_text(&store, b).unwrap();
        let v = view();
        assert_eq!(done.version, v["version"].as_u64().unwrap());
        assert_eq!(json!(done)["displayBatch"]["atVersion"], done.version);
        assert_eq!(
            v["batch"]["id"],
            json!(if early { a.item_id } else { receipt.item_id })
        );
        assert_eq!(
            numbers(&v["batch"]),
            if early { vec![1, 2, 3, 4] } else { vec![1] }
        );
        assert_eq!(v["batch"]["completed"], if early { 4 } else { 1 });
        assert_eq!(v["batch"]["phase"], "succeeded");
        assert_eq!(received(&r, &store, t), ["A", "B", "C", "D"]);
        println!("D before settlement={early}: {:?}", numbers(&v["batch"]));
        r.shutdown();
    }
}

#[test]
fn batch_removal_never_reuses_a_number_or_sends_a_snapshot() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 4);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let send = |s| r.submit_text(&store, input(&store, t, s)).unwrap();
    let edit = |op| r.change_queue(&store, t, op).unwrap();
    let a = send("A");
    let b = send("B");
    let c = send("C");
    edit(Remove {
        item_id: b.item_id,
        revision: 1,
    });
    let editor_id = Uuid::new_v4();
    edit(Begin {
        item_id: c.item_id,
        revision: 1,
        editor_id,
    });
    edit(Save {
        item_id: c.item_id,
        revision: 2,
        editor_id,
        text: "C edited".into(),
        attachments: vec![],
    });
    send("D");
    let active = json!(startup.view(&store, key.0, key.1).unwrap().queue);
    assert_eq!(numbers(&active["batch"]), [1, 3, 4]);
    assert_eq!(active["batch"]["rows"][1]["title"], "C edited");
    assert!(!active["batch"].to_string().contains("editorId"));
    answer(&r, a.execution.unwrap());
    let done = saved(&store, t, |q| q.results.len() == 3);
    let batch = json!(done)["displayBatch"].clone();
    assert_eq!(numbers(&batch), [1, 3, 4]);
    assert_eq!(batch["nextNumber"], 5);
    assert_eq!(
        batch["rows"][0]["terminalRef"]["executionId"],
        done.results[0]["executionId"]
    );
    send("/cost");
    let q = saved(&store, t, |q| q.results.len() == 4);
    assert_eq!(json!(q)["displayBatch"]["rows"], batch["rows"]);
    assert_eq!(received(&r, &store, t), ["A", "C edited", "D", "/cost"]);
    r.shutdown();
}

/// Corrupt the optional display only, with a settled A and a paused B. Neither
/// opening the view nor rebuilding its projection may write to the process.
#[test]
fn batch_bad_display_only_recovers_live_rows_and_never_replays() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let a = r.submit_text(&store, input(&store, t, "A")).unwrap();
    let b = r.submit_text(&store, input(&store, t, "B")).unwrap();
    let q = saved(&store, t, |q| {
        q.submissions[0]["controls"][0]["state"] == "pending"
    });
    r.change_queue(&store, t, Pause { version: q.version })
        .unwrap();
    answer(&r, a.execution.unwrap());
    let q = saved(&store, t, |q| q.results.len() == 1);
    let file = profile(&store, key).parent().unwrap().join("queue.json");
    let view = || json!(startup.view(&store, key.0, key.1).unwrap().queue);
    assert_eq!(view()["batch"]["completed"], 1);
    for bad in 0..6 {
        let mut raw = json!(q);
        let batch = &mut raw["displayBatch"];
        match bad {
            0 => batch["format"] = json!(2),
            1 => batch["atVersion"] = json!(q.version - 1),
            2 => batch["rows"][0]["resultPreview"] = json!("forged answer"),
            3 => batch["rows"][0]["terminalRef"]["executionId"] = json!(Uuid::new_v4()),
            4 => {
                batch["rows"].as_array_mut().unwrap().remove(0);
            }
            _ => {
                raw.as_object_mut().unwrap().remove("displayBatch");
            }
        }
        let bytes = serde_json::to_vec(&raw).unwrap();
        fs::write(&file, &bytes).unwrap();
        let visible = view();
        assert_eq!(visible["batch"]["total"], 1);
        assert_eq!(visible["batch"]["completed"], 0);
        assert_eq!(visible["batch"]["rows"][0]["itemId"], json!(b.item_id));
        assert_eq!(visible["batch"]["phase"], "paused");
        assert!(!visible.to_string().contains("forged answer"));
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
    assert_eq!(received(&r, &store, t), ["A"]);
    r.change_queue(&store, t, Resume { version: q.version })
        .unwrap();
    saved(&store, t, |q| q.results.len() == 2);
    assert_eq!(received(&r, &store, t), ["A", "B"]);
    assert_eq!(view()["batch"]["completed"], 1);
    r.shutdown();
}

#[test]
fn batch_remove_first_clear_flow_and_restore_editor_without_input() {
    let (tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let change = |op| r.change_queue(&store, t, op).unwrap();
    change(Pause {
        version: session.queue().unwrap().version,
    });
    let mut flow = input(&store, t, "step-one\nstep-two");
    flow.workflow = true;
    let a = r.submit_text(&store, flow).unwrap();
    let b = r.submit_text(&store, input(&store, t, "B")).unwrap();
    change(ClearFlow {
        version: session.queue().unwrap().version,
        item_id: a.item_id,
        revision: 1,
    });
    change(Begin {
        item_id: b.item_id,
        revision: 1,
        editor_id: Uuid::new_v4(),
    });
    let before = json!(session.queue().unwrap());
    assert_eq!(before["displayBatch"]["id"], json!(a.item_id));
    assert_eq!(numbers(&before["displayBatch"]), [2]);
    let log = profile(&store, key).join("received.jsonl");
    r.shutdown();
    drop(r);
    drop(startup);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    let view = json!(startup.view(&store, key.0, key.1).unwrap().queue);
    assert_eq!(view["batch"]["atVersion"], view["version"]);
    assert_eq!(view["batch"]["id"], json!(a.item_id));
    assert_eq!(view["batch"]["rows"][0]["state"], "waiting");
    assert_eq!(view["batch"]["rows"][0]["title"], "B");
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    r.change_queue(
        &store,
        t,
        Remove {
            item_id: b.item_id,
            revision: view["items"][0]["revision"].as_u64().unwrap(),
        },
    )
    .unwrap();
    let empty = json!(startup.view(&store, key.0, key.1).unwrap().queue);
    assert!(empty.get("batch").is_none());
    assert_eq!(empty["paused"], "manual");
    assert!(!log.exists() || fs::read(&log).unwrap().is_empty());
    r.shutdown();
}
