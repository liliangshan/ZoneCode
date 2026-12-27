//! A connection belongs to one login and one application. Nothing here opens a socket.
use super::*;
use crate::remote::{Account, HostProof, Machine, Route};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

async fn office() -> Office {
    let office = Office::new(false);
    let mut state = office.session.write().await;
    state.user = Some(Account {
        route: Route::Cn,
        email: "fixture@example.invalid".into(),
        user_id: "u".into(),
        token: "test-session".into(),
        expires_at: 4_102_444_800_000,
    });
    state.machine = Some(Machine {
        id: "a".into(),
        name: "a".into(),
        identity_version: 4,
        credential: "test-machine".into(),
        host: Some(HostProof {
            id: "host-a".into(),
            computer_id: "a".into(),
            identity_version: 4,
            version: 2,
            credential: "test-host".into(),
        }),
        different: Vec::new(),
    });
    drop(state);
    office
}

fn hello() -> Value {
    json!({"type":"hello","epoch":"epoch-a","connectionId":"connection-a","identityVersion":4,"hostId":"host-a",
        "hostBindingV1":true,"mountV1":true,"remoteQueueV1":true,"unifiedQueueV1":true,
        "resumeToken":"fixture-resume-0001"})
}

fn renewal(epoch: &str, connection: &str, token: &str) -> Renewal {
    Renewal {
        epoch: epoch.into(),
        connection_id: connection.into(),
        resume_token: token.to_owned().into(),
    }
}

/// D09, desktop side. A new connection names the previous one only together with its latest token, only for the same
/// login and application, and never in a form that a diagnostic prints.
#[tokio::test]
async fn reconnecting_carries_the_latest_proof_of_the_same_identity() {
    let office = office().await;
    let first = office.dial(None).await.unwrap();
    let text = |dial: &Dial, name: &str| {
        let value = dial.headers.get(name).map(|v| v.to_str().unwrap());
        value.map(str::to_owned)
    };
    for (name, value) in [
        ("authorization", "Bearer test-session"),
        ("x-computer-id", "a"),
        ("x-computer-version", "4"),
        ("x-computer-credential", "test-machine"),
        ("x-host-id", "host-a"),
        ("x-host-version", "2"),
        ("x-host-credential", "test-host"),
        (
            "x-host-capabilities",
            "hostBindingV1, mountV1, desktopWaitV1, batchSyncV1, remoteQuestionsV1, areaChangeV1, remoteApprovalV1",
        ),
    ] {
        assert_eq!(text(&first, name).as_deref(), Some(value), "{name}");
    }
    let process = text(&first, "x-host-process").unwrap();
    assert!(Uuid::parse_str(&process).is_ok());
    let resume = |dial: &Dial| {
        let previous = text(dial, "x-host-previous-connection");
        previous.zip(text(dial, "x-host-resume-token"))
    };
    assert_eq!((first.headers.len(), resume(&first)), (9, None));
    let link = office
        .greeted(&first, hello().to_string().as_bytes())
        .await
        .unwrap();
    let pair = |token: &str| Some(("connection-a".to_owned(), token.to_owned()));
    let next = office.dial(Some(&link)).await.unwrap();
    assert_eq!(resume(&next), pair("fixture-resume-0001"));
    assert_eq!(text(&next, "x-host-process"), Some(process));
    // A renewal for another connection, or a late one of an earlier epoch, does not replace the proof.
    for (epoch, connection) in [("epoch-b", "connection-a"), ("epoch-a", "connection-b")] {
        let late = renewal(epoch, connection, "fixture-resume-0009");
        assert_eq!(link.renew(late), Err(Issue::Stale));
    }
    let latest = renewal("epoch-a", "connection-a", "fixture-resume-0002");
    link.renew(latest).unwrap();
    let next = office.dial(Some(&link)).await.unwrap();
    assert_eq!(resume(&next), pair("fixture-resume-0002"));
    let printed = format!("{:?}", next.headers);
    for secret in ["test-", "fixture-resume"] {
        assert!(!printed.contains(secret));
    }
    // Another login, computer version or application starts without the old connection.
    for change in ["login", "version", "host"] {
        let mut state = office.session.write().await;
        let undo = (state.user.clone(), state.machine.clone());
        let machine = state.machine.as_mut().unwrap();
        match change {
            "version" => machine.identity_version = 5,
            "host" => machine.host.as_mut().unwrap().id = "host-b".into(),
            _ => state.user.as_mut().unwrap().token = "test-other".into(),
        }
        drop(state);
        let other = office.dial(Some(&link)).await.unwrap();
        assert_eq!(resume(&other), None, "{change}");
        // The greeting of a connection that the earlier identity opened is not accepted any more either.
        let late = office.greeted(&next, hello().to_string().as_bytes()).await;
        assert_eq!(late.err(), Some(Issue::Stale), "{change}");
        let mut state = office.session.write().await;
        (state.user, state.machine) = undo;
    }
    office.session.write().await.machine.as_mut().unwrap().host = None;
    assert_eq!(office.dial(None).await.err(), Some(Issue::Enroll));
    office.session.write().await.clear();
    assert_eq!(office.dial(Some(&link)).await.err(), Some(Issue::Expired));
}

/// The greeting has to be for the application that asked, not only for its computer.
#[tokio::test]
async fn greetings_for_another_application_are_refused() {
    let office = office().await;
    let dial = office.dial(None).await.unwrap();
    for (name, value) in [
        ("hostId", json!("host-b")),
        ("hostId", Value::Null),
        ("identityVersion", json!(5)),
    ] {
        let mut wrong = hello();
        wrong[name] = value;
        let raw = wrong.to_string();
        let got = office.greeted(&dial, raw.as_bytes()).await;
        assert_eq!(got.err(), Some(Issue::Invalid), "{name}");
    }
    let mut earlier = hello();
    earlier.as_object_mut().unwrap().remove("mountV1");
    let got = office.greeted(&dial, earlier.to_string().as_bytes()).await;
    assert_eq!(got.err(), Some(Issue::Unsupported));
}

/// Many projects draw their numbers at the same time. None is given out twice, and a reopened project goes on after its
/// own highest one.
#[tokio::test]
async fn numbers_are_never_used_twice_on_one_connection() {
    let office = office().await;
    let dial = office.dial(None).await.unwrap();
    let raw = hello().to_string();
    let link = office.greeted(&dial, raw.as_bytes()).await.unwrap();
    let numbers = std::thread::scope(|scope| {
        let drawn =
            [(); 8].map(|()| scope.spawn(|| [(); 250].map(|()| link.next_status().unwrap())));
        let drawn = drawn.map(|thread| thread.join().unwrap());
        drawn.into_iter().flatten().collect::<HashSet<_>>()
    });
    assert_eq!((numbers.len(), numbers.iter().max()), (2000, Some(&2000)));
    let mount = |binding: &str| {
        let proof = link.next_mount(binding, 7).unwrap();
        String::from(proof.mount_id)
    };
    assert_eq!(
        [mount("a"), mount("a"), mount("b"), mount("a")],
        ["1", "2", "1", "3"]
    );
    assert_eq!(link.next_mount("not/opaque", 7).err(), Some(Issue::Invalid));
    assert_eq!(link.next_mount("a", 0).err(), Some(Issue::Invalid));
    let mut used = link.used.lock().unwrap();
    used.seq = MAX_SAFE - 1;
    used.mounts.insert("a".into(), MAX_SAFE);
    drop(used);
    assert_eq!(link.next_status(), Ok(MAX_SAFE));
    assert_eq!(link.next_status(), Err(Issue::Stale));
    assert_eq!(link.next_status(), Err(Issue::Stale));
    assert_eq!(link.next_mount("a", 7).err(), Some(Issue::Stale));
}
