//! A directory closes while the negotiated part is on the wire. The sibling can
//! register and renew independently, and the old success cannot open the first.
use super::*;

fn answer_part(mut part: Value) -> Value {
    part["type"] = json!(if part["type"] == "workspace.sync" {
        "workspace.synced"
    } else {
        "workspace.renewed"
    });
    for row in part["items"].as_array_mut().unwrap() {
        row["code"] = json!("");
    }
    part
}

async fn batched(pace: Pace, n: usize) -> Floor {
    Floor::greeted(pace, n, n, async |lab: &Lab| {
        let mut desk = lab.visit().await.upgrade().await;
        let mut greeting = hello("batch");
        greeting["batchSyncV1"] = json!(true);
        desk.send(greeting).await;
        lab.shows(Remote::Online).await;
        desk
    })
    .await
}

#[tokio::test]
async fn close_before_sync_ack_keeps_the_other_directory() {
    let mut floor = batched(quick(), 2).await;
    let first = floor.expect("workspace.sync").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    let app = floor.lab.app.clone();
    let id = floor.sites[0].id;
    let close = app
        .runtimes
        .begin_close(&app.store, id, CloseKind::Close)
        .unwrap();
    app.office.recheck();
    let detach = floor.expect("workspace.detach").await;
    assert_eq!(detach["bindingId"], "binding-0");
    floor.reply(&detach).await;
    let late = answer_part(first);
    floor.send(late.clone()).await;
    for _ in CHATS {
        let status = floor.expect("workspace.status").await;
        assert_eq!(status["bindingId"], "binding-1");
        floor.reply(&status).await;
    }
    floor.until(|f| f.opened() == [1]).await;
    app.runtimes
        .cancel_close(&app.store, id, close.intent.token)
        .unwrap();
    app.office.recheck();
    let next = floor.expect("workspace.sync").await;
    assert_eq!(next["items"][0]["mountId"], "2");
    floor.send(late).await;
    floor.quiet().await;
    floor.send(answer_part(next)).await;
    for _ in CHATS {
        let status = floor.expect("workspace.status").await;
        assert_eq!(status["mountId"], "2");
        floor.reply(&status).await;
    }
    floor.lab.nobody().await;
}

#[tokio::test]
async fn revocation_overtakes_the_old_part_without_reopening_either_area() {
    let mut floor = batched(quick(), 2).await;
    let first = floor.expect("workspace.sync").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    let mut member = first["items"][0].clone();
    member["epoch"] = first["epoch"].clone();
    assert_eq!(member["bindingId"], "binding-0");
    floor.sites[0].grant = None;
    floor.send(revoked(&member)).await;
    let detach = floor.expect("workspace.detach").await;
    assert!(PROOF.iter().all(|key| detach[*key] == member[*key]));
    floor.reply(&detach).await;
    floor.survey().await;
    floor.send(answer_part(first)).await;
    for _ in CHATS {
        let status = floor.expect("workspace.status").await;
        assert_eq!(status["bindingId"], "binding-1");
        floor.reply(&status).await;
    }
    floor.quiet().await;
    assert_eq!(floor.opened(), [1]);
    let state = floor.lab.office.snapshot().await;
    assert_eq!(state.grants[&floor.sites[0].id], Grant::Unauthorized);
}

#[tokio::test]
async fn only_a_missing_renewal_needs_a_full_status() {
    let mut floor = batched(
        Pace {
            renew: Duration::from_millis(600),
            ..quick()
        },
        1,
    )
    .await;
    let part = floor.expect("workspace.sync").await;
    floor.send(answer_part(part)).await;
    for _ in CHATS {
        let status = floor.expect("workspace.status").await;
        floor.reply(&status).await;
    }
    let part = floor.expect("workspace.heartbeat").await;
    let mut ack = answer_part(part);
    let missing = ack["items"].as_array_mut().unwrap().remove(0);
    floor.send(ack).await;
    let full = floor.find("workspace.status").await;
    assert_eq!(full["chatArea"], missing["chatArea"]);
    assert!(full["seq"].as_u64().unwrap() > missing["seq"].as_u64().unwrap());
    floor.reply(&full).await;
}
