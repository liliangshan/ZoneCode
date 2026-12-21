//! Registration checks use only disposable identities. The test transport must use loopback.
use super::*;
use crate::remote::Route;

mod waits;

impl crate::remote::Snapshot {
    /// Allow the isolated native FIFO driver to submit the current revision without serializing a session.
    pub(crate) fn revision(&self) -> Uuid {
        self.revision
    }
}

impl Office {
    /// Use the controller fixture's existing account and machine. Keep the production vault and
    /// every production URL unreachable, and exercise the normal authorization and refresh APIs.
    pub(crate) fn isolated_registration(port: u16) -> Self {
        let mut office = Self::new(false);
        office.service.loopback = Some(format!("http://127.0.0.1:{port}/workspace/api/v1"));
        let state = std::sync::Arc::get_mut(&mut office.session)
            .unwrap()
            .get_mut();
        state.user = Some(Account {
            route: Route::Cn,
            email: "fixture@example.invalid".into(),
            user_id: "u".into(),
            token: "extension-token".into(),
            expires_at: 4_102_444_800_000,
        });
        state.machine = Some(Machine {
            id: "a".into(),
            name: "a".into(),
            identity_version: 1,
            credential: "computer-secret".into(),
        });
        office
    }
}

/// Generate local runtime facts and a fully pinned route without consulting any system service.
fn sample() -> (Registration, QueueTarget, State) {
    let project = Uuid::new_v4();
    let pin = Pin {
        account: "account".into(),
        revision: Uuid::new_v4(),
        login: "login".into(),
        computer: "a".into(),
        identity_version: 4,
        project,
        path: "file:///demo".into(),
        parallel: Uuid::new_v4(),
    };
    let target = QueueTarget {
        project_id: project,
        chat_area: Area::Main,
        generation: 3,
        queue_id: Uuid::new_v4(),
    };
    let state = State {
        project_id: project,
        chat_area: Area::Main,
        generation: 3,
        pid: Some(10),
        cwd: None,
        status: Status::Idle,
        failure: None,
        execution: None,
        outcome: None,
        execution_ready: true,
        recovery_pending: false,
        retired: None,
        queue_version: 42,
        activity: None,
        waiting_for: None,
        conversation_id: None,
        context_generation: 0,
        context_tokens: None,
        context_limit: 200000,
        compact_at: 128000,
    };
    (Registration::new(pin, &Session::default()), target, state)
}

/// A greeting carries independent queue support and registration support.
fn greeting(remote: bool, unified: bool) -> Vec<u8> {
    serde_json::to_vec(
        &json!({"type":"hello","epoch":"current","connectionId":"socket-1","identityVersion":4,
        "remoteQueueV1":remote,"unifiedQueueV1":unified}),
    )
    .unwrap()
}

/// Mirror the exact wire contract, not the internal probe. Used solely to vary one field at a time.
fn receipt(frame: &Value) -> Value {
    let mut reply = json!({"type":"queue.registered","epoch":"current"});
    for key in [
        "requestId",
        "computerId",
        "workspacePath",
        "chatArea",
        "conversationId",
        "target",
        "targetVersion",
    ] {
        reply[key] = frame[key].clone();
    }
    reply
}

/// A first frame other than a valid greeting kills that connection. Neither greeting nor capability
/// flags alone attest to directory ownership. A disabled area must not retain an earlier receipt.
#[test]
fn greeting_and_capability_matrix() {
    let (mut registration, target, mut state) = sample();
    let session = Some(Uuid::new_v4());
    for malformed in [
        json!({"type":"queue.registered"}),
        json!({"type":"hello","identityVersion":5,"connectionId":"a","epoch":"one"}),
        json!({"type":"hello","identityVersion":4,"connectionId":"a","epoch":""}),
    ] {
        let socket = registration.begin();
        assert_eq!(
            registration.hello(socket, malformed.to_string().as_bytes()),
            Err(Issue::Invalid)
        );
        assert_eq!(
            registration.hello(socket, &greeting(true, true)),
            Err(Issue::Stale)
        );
    }
    for flags in 0..8 {
        let socket = registration.begin();
        let capable = flags & 4 != 0;
        assert!(
            registration
                .frame(target, &state, session, capable, Instant::now())
                .is_err()
        );
        registration
            .hello(socket, &greeting(flags & 1 != 0, flags & 2 != 0))
            .unwrap();
        assert!(
            registration
                .frame(target, &state, session, capable, Instant::now())
                .is_err()
        );
        registration.checked = true;
        let frame = registration
            .frame(target, &state, session, capable, Instant::now())
            .unwrap();
        assert_eq!(frame["remoteQueueV1"], flags == 7);
        assert_eq!(frame.get("requestId").is_some(), flags == 7);
        assert_eq!(frame.get("queueVersion").is_some(), flags == 7);
        assert_eq!(frame["ready"], true);
        assert_eq!(frame["isRunning"], false);
        assert_eq!(
            registration
                .registered(socket, receipt(&frame).to_string().as_bytes())
                .is_ok(),
            flags == 7
        );
    }
    let socket = registration.socket.unwrap();
    assert!(registration.confirmed(socket, target, 42));
    for status in [Status::Starting, Status::Failed, Status::Missing] {
        state.status = status;
        let frame = registration
            .frame(target, &state, None, true, Instant::now())
            .unwrap();
        assert_eq!(frame["ready"], false);
        assert_eq!(frame["isRunning"], false);
        assert_eq!(frame["remoteQueueV1"], false);
        assert!(frame.get("sessionId").is_none());
        assert!(!registration.confirmed(socket, target, 42));
    }
    assert!(registration.hello(socket, &greeting(true, true)).is_err());
}

/// A valid transport receipt cannot outlive a logout, a changed grant or a timed-out click.
/// Stop before HTTP or the FIFO even if the new session names the very same project.
#[tokio::test]
async fn pending_click_is_bound_to_login_grant_and_deadline() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("data")).unwrap();
    let folder = root.path().join("fixture");
    std::fs::create_dir(&folder).unwrap();
    let id = store.register(&folder).unwrap().project_id;
    let runtime = Runtimes::default();
    for case in [
        "logout",
        "changed-user",
        "revoked",
        "rebound",
        "expired-click",
    ] {
        let mut office = Office::isolated_registration(0);
        let state = std::sync::Arc::get_mut(&mut office.session)
            .unwrap()
            .get_mut();
        state.grants.insert(id, Grant::Authorized);
        state.machine.as_mut().unwrap().identity_version = 4;
        let mut reg = office.registration(&store, id).await.unwrap();
        let socket = reg.begin();
        reg.hello(socket, &greeting(true, true)).unwrap();
        reg.checked = true;
        let (_, mut target, mut facts) = sample();
        target.project_id = id;
        facts.project_id = id;
        let frame = reg
            .frame(target, &facts, Some(Uuid::new_v4()), true, Instant::now())
            .unwrap();
        let mut intent = ResumeIntent {
            socket,
            request_id: frame["requestId"].as_str().unwrap().into(),
            target,
            version: facts.queue_version,
            deadline: Instant::now() + RESUME_WAIT,
        };
        let state = std::sync::Arc::get_mut(&mut office.session)
            .unwrap()
            .get_mut();
        let expected = match case {
            "logout" => {
                state.clear();
                Issue::Expired
            }
            "changed-user" => {
                state.user.as_mut().unwrap().user_id = "another".into();
                Issue::Conflict
            }
            "revoked" => {
                state.grants.remove(&id);
                Issue::Conflict
            }
            "rebound" => {
                state.revision = Uuid::new_v4();
                Issue::Conflict
            }
            "expired-click" => {
                intent.deadline = Instant::now();
                Issue::Stale
            }
            _ => unreachable!(),
        };
        reg.registered(socket, &serde_json::to_vec(&receipt(&frame)).unwrap())
            .unwrap();
        assert_eq!(
            reg.continue_desktop(intent, &office, &store, &runtime)
                .await,
            Err(expected),
            "{case}"
        );
        assert!(runtime.states().is_empty());
    }
}

/// A malformed, duplicated, replaced, expired or previous-socket response never releases work.
#[test]
fn receipts_are_exact_single_use_and_bounded() {
    let (mut registration, target, state) = sample();
    let socket = registration.begin();
    registration.hello(socket, &greeting(true, true)).unwrap();
    registration.checked = true;
    let session = Some(Uuid::new_v4());
    let first = registration
        .frame(target, &state, session, true, Instant::now())
        .unwrap();
    let frame = registration
        .frame(target, &state, session, true, Instant::now())
        .unwrap();
    let valid = receipt(&frame);
    assert!(
        registration
            .registered(socket, receipt(&first).to_string().as_bytes())
            .is_err()
    );
    for key in valid.as_object().unwrap().keys() {
        let mut wrong = valid.clone();
        wrong[key] = match key.as_str() {
            "targetVersion" => json!(2),
            "chatArea" => json!("parallel"),
            _ => json!("other"),
        };
        assert!(
            registration
                .registered(socket, wrong.to_string().as_bytes())
                .is_err()
        );
        wrong.as_object_mut().unwrap().remove(key);
        assert!(
            registration
                .registered(socket, wrong.to_string().as_bytes())
                .is_err()
        );
        assert!(!registration.confirmed(socket, target, 42));
    }
    let raw = serde_json::to_vec(&valid).unwrap();
    assert_eq!(registration.registered(socket, &raw), Ok(Area::Main));
    assert!(registration.registered(socket, &raw).is_err());
    assert!(registration.confirmed(socket, target, 42));
    assert!(!registration.confirmed(socket, target, 43));
    for wrong in [
        QueueTarget {
            generation: 4,
            ..target
        },
        QueueTarget {
            project_id: Uuid::new_v4(),
            ..target
        },
        QueueTarget {
            queue_id: Uuid::new_v4(),
            ..target
        },
        QueueTarget {
            chat_area: Area::Parallel,
            ..target
        },
    ] {
        assert!(!registration.confirmed(socket, wrong, 42));
    }
    registration.probes.get_mut(&Area::Main).unwrap().sent = Instant::now() - FRESH;
    assert!(!registration.confirmed(socket, target, 42));
    let late = registration
        .frame(target, &state, session, true, Instant::now() - FRESH)
        .unwrap();
    assert!(
        registration
            .registered(socket, receipt(&late).to_string().as_bytes())
            .is_err()
    );
    let other = registration.begin();
    registration.hello(other, &greeting(true, true)).unwrap();
    registration.checked = true;
    registration.disconnect(socket);
    let new = registration
        .frame(target, &state, session, true, Instant::now())
        .unwrap();
    assert_eq!(new["seq"], 1);
    let next = serde_json::to_vec(&receipt(&new)).unwrap();
    assert!(registration.registered(socket, &next).is_err());
    assert!(registration.registered(other, &raw).is_err());
    assert_eq!(registration.registered(other, &next), Ok(Area::Main));
    registration.disconnect(other);
    assert!(!registration.confirmed(other, target, 42));
}
