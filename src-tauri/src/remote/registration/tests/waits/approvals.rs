//! Actual control pipe, isolated storage, no real network or filesystem grants.
use super::*;
use crate::runtime::{ControlDecision, Execution};

async fn pending() -> (Lab, Execution, Value) {
    let mut l = Lab::new().await;
    let folder = l._root.path().join("project");
    for marker in ["document-on-input", "permission-on-input"] {
        std::fs::write(folder.join(marker), []).unwrap();
    }
    l.send(Photos::default());
    let owner = l.written_control(WaitKind::Permission).await;
    assert_eq!(l.heartbeat()["waitReason"], "desktopApproval");
    assert!(
        l.reg
            .issue_approval(l.socket, &l.store, &l.r, Area::Main)
            .is_none()
    );
    l.r.control_document(&l.store, owner, false);
    let mut f = l
        .reg
        .issue_approval(l.socket, &l.store, &l.r, Area::Main)
        .unwrap();
    assert_eq!(f["type"], "approval.request");
    assert_eq!(f["document"], "NOTES.md");
    assert!(
        f.get("input").is_none() && f.get("updatedInput").is_none() && f["toolUseId"] != "marker"
    );
    for field in ["tool", "document", "bytes"] {
        f.as_object_mut().unwrap().remove(field);
    }
    f["type"] = json!("approval.decide");
    f["browserId"] = json!("viewer-0000000001");
    f["requestId"] = json!(Uuid::new_v4());
    f["deadline"] = json!(now() + 10000);
    f["decision"] = json!("allow");
    (l, owner, f)
}
async fn dispatch(l: &Lab, f: &Value) -> Result<Option<Value>> {
    l.reg
        .handle(
            l.socket,
            &l.office,
            &l.store,
            &l.r,
            &serde_json::to_vec(f).unwrap(),
        )
        .await
}
#[tokio::test]
async fn desktop_and_phone_share_one_reservation() {
    for desktop_first in [true, false] {
        let (l, owner, f) = pending().await;
        let local = l.r.answer_confirmed(owner, "grant", ControlDecision::Deny);
        let phone = dispatch(&l, &f);
        let (desktop, remote) = if desktop_first {
            tokio::join!(biased;local,phone)
        } else {
            let (b, a) = tokio::join!(biased;phone,local);
            (a, b)
        };
        assert_eq!(desktop.is_some(), desktop_first);
        let ack = remote.unwrap().unwrap();
        assert_eq!(ack["type"], "approval.ack");
        assert_eq!(ack["code"] == "", !desktop_first);
        assert_eq!(l.r.control_counts(l.target, None)[2], 1);
        assert_ne!(dispatch(&l, &f).await.unwrap().unwrap()["code"], "");
        if !desktop_first {
            timeout(LIMIT, async {
                while !l._root.path().join("project/NOTES.md").exists() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        }
        assert_eq!(
            l._root.path().join("project/approved-marker").exists()
                || l._root.path().join("project/NOTES.md").exists(),
            !desktop_first
        );
    }
}
#[tokio::test]
async fn deny_is_explicit_and_questions_never_grant_permission() {
    let (l, owner, mut f) = pending().await;
    let q = l.answer(&json!({"questions":[{"id":f["approvalId"]}]}));
    assert_eq!(
        dispatch(&l, &q).await.unwrap().unwrap()["code"],
        "QUESTION_EXPIRED"
    );
    for (k, v) in [
        ("decision", json!("approve")),
        ("updatedInput", json!({})),
        ("notes", json!("allow")),
        ("queue", json!({})),
    ] {
        let mut bad = f.clone();
        bad[k] = v;
        assert!(HostFrame::decode(bad.to_string().as_bytes()).is_err());
    }
    for k in ["sessionId", "runId", "digest", "toolUseId", "approvalId"] {
        let mut bad = f.clone();
        bad[k] = json!("f".repeat(64));
        bad["requestId"] = json!(Uuid::new_v4());
        assert_ne!(dispatch(&l, &bad).await.unwrap().unwrap()["code"], "");
    }
    f["decision"] = json!("deny");
    assert_eq!(dispatch(&l, &f).await.unwrap().unwrap()["code"], "");
    assert!(!l.r.answer_execution(owner, "grant", ControlDecision::Allow));
    assert_eq!(l.r.control_counts(l.target, None)[2], 1);
    assert!(!l._root.path().join("project/NOTES.md").exists());
}
#[tokio::test]
async fn permission_is_rechecked_by_the_writer_after_reservation() {
    for mode in ["disconnect", "policy", "withdrawn", "account"] {
        let (l, owner, f) = pending().await;
        let (open, gate) = std::sync::mpsc::channel();
        l.r.control_counts(l.target, Some(gate));
        let mut response = Box::pin(dispatch(&l, &f));
        assert!(poll_once(response.as_mut()).await.is_pending());
        match mode {
            "account" => l.office.session.write().await.fence(),
            "disconnect" => l.reg.disconnect(l.socket),
            "policy" => {
                l.store
                    .change_policy(
                        owner.project_id,
                        owner.chat_area,
                        crate::storage::PolicyChange::PermissionMode(
                            crate::storage::Permission::BypassPermissions,
                        ),
                    )
                    .unwrap();
            }
            _ => {
                let mut close = f.clone();
                close["type"] = json!("approval.closed");
                close["reason"] = json!("withdrawn");
                close.as_object_mut().unwrap().remove("decision");
                assert!(dispatch(&l, &close).await.unwrap().is_none());
            }
        }
        open.send(()).unwrap();
        let ack = timeout(LIMIT, response).await.unwrap();
        assert!(ack.is_err() || ack.unwrap().unwrap()["code"] != "");
        assert_eq!(l.r.control_counts(l.target, None)[2], 0);
        assert!(
            l.r.answer_confirmed(owner, "grant", ControlDecision::Deny)
                .await
                .is_some()
        );
        assert!(!l._root.path().join("project/approved-marker").exists());
    }
}
#[tokio::test]
async fn a_reconnect_requires_a_new_approval_for_the_same_local_prompt() {
    let (mut l, _, old) = pending().await;
    l.reg.disconnect(l.socket);
    let new_link = link(&l.reg, true, true);
    l.socket = open(&l.reg, &new_link);
    l.heartbeat();
    let fresh = l
        .reg
        .issue_approval(l.socket, &l.store, &l.r, Area::Main)
        .unwrap();
    assert_ne!(old["approvalId"], fresh["approvalId"]);
    assert_eq!(old["expiresAt"], fresh["expiresAt"]);
    let late = dispatch(&l, &old).await;
    assert!(late.is_err() || late.unwrap().unwrap()["code"] != "");
    assert_eq!(l.r.control_counts(l.target, None)[2], 0);
}

#[tokio::test]
async fn local_resolution_withdraws_only_its_own_card() {
    let (l, owner, old) = pending().await;
    assert!(
        l.r.answer_confirmed(owner, "grant", ControlDecision::Deny)
            .await
            .is_some()
    );
    let closed = l
        .reg
        .withdrawn_approval(l.socket, &l.store, &l.r, Area::Main)
        .unwrap();
    assert_eq!(closed["reason"], "processed");
    assert_eq!(closed["approvalId"], old["approvalId"]);
    assert_ne!(dispatch(&l, &old).await.unwrap().unwrap()["code"], "");
    assert_eq!(l.r.control_counts(l.target, None)[2], 1);
}

#[tokio::test]
async fn ended_call_and_short_expiry_do_not_revive() {
    for expired in [false, true] {
        let (l, owner, f) = pending().await;
        if expired {
            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(60)).await;
        } else {
            l.r.control_document(&l.store, owner, true);
        }
        let closed = l
            .reg
            .withdrawn_approval(l.socket, &l.store, &l.r, Area::Main)
            .unwrap();
        assert_eq!(closed["approvalId"], f["approvalId"]);
        assert_ne!(dispatch(&l, &f).await.unwrap().unwrap()["code"], "");
        assert_eq!(l.r.control_counts(l.target, None)[2], 0);
    }
}
