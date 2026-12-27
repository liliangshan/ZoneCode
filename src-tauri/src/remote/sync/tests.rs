//! Shared vectors, hostile replies and a lost middle part with a bounded writer.
use super::*;
use crate::remote::{protocol::FrameBudgetSnapshot, scheduler::Times, transport::lines};
use std::sync::atomic::{AtomicBool, Ordering};

fn vectors() -> Vec<Value> {
    serde_json::from_str(include_str!(
        "../../../../tests/remote-owner/mount-batch-v1.json"
    ))
    .unwrap()
}
fn entry(item: Value) -> (Member, oneshot::Receiver<Confirmed>) {
    let (done, wait) = oneshot::channel();
    (
        Member {
            item,
            valid: Box::new(|| true),
            done,
            opening: None,
            by: Instant::now(),
            within: Duration::from_secs(4),
        },
        wait,
    )
}
fn answer(mut frame: Value) -> Value {
    frame["type"] = json!(if frame["type"] == "workspace.sync" {
        "workspace.synced"
    } else {
        "workspace.renewed"
    });
    for row in frame["items"].as_array_mut().unwrap() {
        row["code"] = json!("");
    }
    frame
}

#[test]
fn packs_pairs_by_both_encoded_sizes_and_area_count() {
    let examples = vectors();
    for (kind, index) in [(Kind::Mount, 0), (Kind::Renew, 1)] {
        for long in [false, true] {
            let mut members = Vec::new();
            let mut live = Vec::new();
            for n in 0..50 {
                for area in 0..if index == 0 { 1 } else { 2 } {
                    let mut row = examples[index]["items"][0].clone();
                    row["bindingId"] = json!(format!("binding-{n}"));
                    row["requestId"] = json!(fresh_request());
                    if area == 1 {
                        row["chatArea"] = json!("parallel");
                    }
                    if long {
                        row["workspacePath"] = json!(format!("file:///{}", "目录&".repeat(1000)));
                    }
                    let (m, rx) = entry(row);
                    members.push(m);
                    live.push(rx);
                }
            }
            let plan = SyncPlan::from_authorized(kind, members);
            if long {
                assert!(plan.parts.len() > 2);
            } else {
                assert_eq!(plan.parts.len(), 2);
            }
            let mut seen = std::collections::HashSet::new();
            for part in plan.parts {
                assert!(part.len() <= if index == 0 { 25 } else { 50 });
                assert!(part.iter().map(|m| size(&m.item)).sum::<usize>() + 512 <= MAX_BYTES);
                for pair in part.chunks(if index == 0 { 1 } else { 2 }) {
                    assert_eq!(pair.len(), index + 1);
                    assert_eq!(pair[0].item["bindingId"], pair[index].item["bindingId"]);
                    assert!(seen.insert(pair[0].item["bindingId"].clone()));
                }
            }
            assert_eq!(seen.len(), 50);
        }
    }
    let (huge, mut rejected) = entry(json!({"workspacePath":"界".repeat(MAX_BYTES)}));
    assert!(
        SyncPlan::from_authorized(Kind::Mount, vec![huge])
            .parts
            .is_empty()
    );
    assert_eq!(rejected.try_recv().unwrap().code, "FRAME_TOO_LARGE");
}

#[test]
fn exact_echo_and_each_target_are_required_before_confirming() {
    for example in vectors() {
        let b = Batches::default();
        let good = answer(example.clone());
        let mut header = good.clone();
        header.as_object_mut().unwrap().remove("items");
        for name in header
            .as_object()
            .unwrap()
            .keys()
            .chain(good["items"][0].as_object().unwrap().keys())
        {
            let mut bad = good.clone();
            if bad.get(name).is_some() {
                bad[name] = json!("other");
            } else {
                bad["items"][0].as_object_mut().unwrap().remove(name);
            }
            let (member, mut wait) = entry(example["items"][0].clone());
            let (completed, _) = oneshot::channel();
            b.pending.lock().unwrap().insert(
                good["requestId"].as_str().unwrap().to_owned(),
                Tracked {
                    header: header.clone(),
                    members: vec![member],
                    at: Instant::now(),
                    until: Until::after(Duration::from_secs(90)),
                    completed,
                },
            );
            b.apply_part_ack(bad.to_string().as_bytes());
            assert!(wait.try_recv().is_err(), "{name}");
            b.clear();
        }
    }
}

#[tokio::test(start_paused = true)]
async fn lost_middle_part_does_not_block_siblings_or_revive_a_closed_member() {
    let b = Arc::new(Batches::default());
    let plan = Arc::new(Scheduler::default());
    let budget = FrameBudgetSnapshot::read(
        json!({"windowMs":60000,"limit":240,"remaining":240,"nextAvailableInMs":0,"fullyReleasedInMs":0}),
    );
    plan.resume("test", budget, Times::default());
    plan.batch_sync();
    let (exit, mut writer) = lines();
    let worker = plan.clone();
    let turns = tokio::spawn(async move { worker.run().await });
    let mut arrivals = HashMap::new();
    let revoked = Arc::new(AtomicBool::new(false));
    for n in 0..251 {
        let mut item =
            json!({"bindingId":format!("binding-{n:03}"),"requestId":fresh_request(),"seq":n+1});
        item["targetVersion"] = json!(1);
        let (mut m, wait) = entry(item);
        if n == 0 {
            let closed = revoked.clone();
            m.valid = Box::new(move || !closed.load(Ordering::SeqCst));
        }
        arrivals.insert(n, wait);
        assert!(b.send.try_send(m).is_ok());
    }
    let runner = b.clone();
    let task = tokio::spawn(async move { runner.run("epoch-a", &plan, exit).await });
    let mut parts = Vec::new();
    for _ in 0..IN_FLIGHT {
        parts.push(writer.next().await.unwrap()().unwrap());
    }
    assert_eq!(b.pending.lock().unwrap().len(), IN_FLIGHT);
    assert!(
        timeout(Duration::from_millis(30), writer.next())
            .await
            .is_err()
    );
    revoked.store(true, Ordering::SeqCst);
    let mut missing = None;
    for part in parts.into_iter().rev() {
        assert_eq!(part["parts"], 6);
        if part["part"] == 2 {
            missing = Some(answer(part));
            continue;
        }
        let ack = answer(part);
        assert!(b.apply_part_ack(ack.to_string().as_bytes()));
    }
    for _ in 0..2 {
        let ack = answer(writer.next().await.unwrap()().unwrap());
        assert!(b.apply_part_ack(ack.to_string().as_bytes()));
    }
    tokio::time::advance(Duration::from_secs(5)).await;
    for (n, wait) in arrivals {
        assert_eq!(
            wait.await.is_ok(),
            n != 0 && !(50..100).contains(&n),
            "member {n}"
        );
    }
    assert!(!b.apply_part_ack(missing.unwrap().to_string().as_bytes()));
    task.abort();
    turns.abort();
}
