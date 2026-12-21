//! Disposable controller receipts and an in-memory vault. No production endpoint, account or project.
use super::*;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};

const MAIL: &str = "lab@example.invalid";

/// Create a registered project containing characters which must be encoded in the file URI.
fn workspace() -> (tempfile::TempDir, Store, Uuid) {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("data")).unwrap();
    let site = root.path().join("demo #1");
    std::fs::create_dir(&site).unwrap();
    let id = store.register(&site).unwrap().project_id;
    (root, store, id)
}

/// Check every request in sequence, retaining no headers or password after the assertion.
async fn controller(
    office: &mut Office,
    script: Vec<(&'static str, u16, Value)>,
) -> JoinHandle<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    office.service.loopback = Some(format!(
        "http://{}/workspace/api/v1",
        listener.local_addr().unwrap()
    ));
    tokio::spawn(async move {
        for (expected, status, response) in script {
            let (stream, _) =
                tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                    .await
                    .unwrap()
                    .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            let (method, path) = expected.split_once(' ').unwrap();
            assert_eq!(
                line,
                format!("{method} /workspace/api/v1/{path} HTTP/1.1\r\n")
            );
            let mut length = 0;
            let mut headers = String::new();
            loop {
                line.clear();
                assert!(reader.read_line(&mut line).await.unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                let header = line.to_ascii_lowercase();
                if let Some(value) = header.strip_prefix("content-length: ") {
                    length = value.trim().parse().unwrap();
                }
                headers.push_str(&header);
            }
            assert_eq!(
                headers.contains("authorization: bearer test-session\r\n"),
                path != "auth/login"
            );
            let proof = path == "workspaces/ensure" || method == "DELETE";
            assert_eq!(
                headers.contains("x-computer-credential: test-machine\r\n"),
                proof
            );
            assert_eq!(headers.contains("x-computer-version: 1\r\n"), proof);
            let mut data = vec![0; length];
            reader.read_exact(&mut data).await.unwrap();
            if method == "GET" {
                assert!(data.is_empty());
            } else {
                let body: Value = serde_json::from_slice(&data).unwrap();
                if path == "auth/login" {
                    assert_eq!(body["kind"], "extension");
                    assert_eq!(body["email"], MAIL);
                    assert!(body["password"] == "mock-only");
                } else {
                    assert!(body.get("password").is_none());
                }
                if path == "computers" {
                    assert_eq!(body["name"], "Desk");
                    assert!(body["requestID"].as_str().unwrap().len() >= 16);
                }
                if proof {
                    let uri = body["workspacePath"].as_str().unwrap();
                    assert!(uri.starts_with("file:///") && uri.ends_with("/demo%20%231"));
                    let main = body["chatArea"] == "main";
                    assert!(body.get("sessionId").is_none());
                    if main {
                        assert_eq!(body["conversationId"], "main");
                    } else {
                        assert_eq!(method, "POST");
                        assert_eq!(body["chatArea"], "parallel");
                        assert!(Uuid::parse_str(body["conversationId"].as_str().unwrap()).is_ok());
                    }
                    if method == "POST" {
                        assert_eq!(body["computerID"], "device");
                        assert_eq!(body["confirmed"], main);
                        assert_eq!(body["directoryBinding"], true);
                        assert_eq!(body["targetVersion"], 1);
                        assert!(body["target"].as_str().unwrap().starts_with("zonecode-"));
                    }
                } else {
                    assert!(body.get("workspacePath").is_none());
                }
            }
            let reply = response.to_string();
            reader.get_mut().write_all(format!("HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).as_bytes()).await.unwrap();
        }
    })
}

/// Generate a short-lived, non-production login and a server-only nickname.
fn login_receipt() -> Value {
    json!({"username":"Not the account label","userId":"account","token":"test-session","expiresAt":SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 + 60000})
}

/// The explicit login input carries no directory or machine registration data.
fn login() -> Action {
    Action::Login {
        route: Route::Cn,
        email: MAIL.into(),
        password: "mock-only".into(),
    }
}

/// Keep each result bound to the previous receipt and check that no proof leaves the native owner.
async fn send(office: &Office, store: &Store, action: Action) -> Snapshot {
    let result = office
        .act(store, office.snapshot().await.revision, action)
        .await;
    let text = serde_json::to_string(&result).unwrap();
    for private in [
        "test-session",
        "test-machine",
        "mock-only",
        "Not the account label",
        "file:///",
    ] {
        assert!(!text.contains(private));
    }
    result
}

/// A login, a read and a confirmed grant are separate steps; neither registration nor a grant means online.
#[tokio::test]
async fn consent_presence_disconnect_and_revoke() {
    let (_dir, store, id) = workspace();
    let mut office = Office::new(false);
    let empty = json!({"items":[],"nextAfter":""});
    let path = store.office_directory(id).unwrap();
    let sibling = Binding::parallel(id, store.office_conversation(id).unwrap());
    let main = json!({"computerId":"device","computerName":"Desk","online":false,"statusEpoch":"","workspacePath":path,"directoryBinding":true,"chatArea":"main","conversationId":"main","target":target(id),"targetVersion":1});
    let partial = json!({"items":[main],"nextAfter":""});
    let granted = json!({"items":[main,{"computerId":"device","computerName":"Desk","online":false,"statusEpoch":"","workspacePath":path,"directoryBinding":true,"chatArea":"parallel","conversationId":sibling.conversation,"target":sibling.target,"targetVersion":1}],"nextAfter":""});
    let online = json!({"items":[{"id":"device","name":"Desk","identityVersion":1,"online":true}],"nextAfter":""});
    let offline = json!({"items":[{"id":"device","name":"Desk","identityVersion":1,"online":false}],"nextAfter":""});
    let server=controller(&mut office,vec![
        ("POST auth/login",200,login_receipt()),("GET workspaces",200,empty.clone()),("GET workspaces",200,empty.clone()),
        ("POST computers",200,json!({"name":"Desk","id":"device","credential":"test-machine","identityVersion":1})),
        ("POST workspaces/ensure",200,json!({"ok":true})),("GET workspaces",200,partial),
        ("POST workspaces/ensure",200,json!({"ok":true})),("GET workspaces",200,granted.clone()),
        ("GET workspaces",200,granted.clone()),("GET computers",200,online),
        ("GET workspaces",503,json!({})),("GET workspaces",200,granted.clone()),("GET computers",200,offline.clone()),
        ("GET workspaces",200,granted),("GET computers",200,offline),
        ("DELETE computers/device/workspaces",200,json!({"ok":true})),("GET workspaces",200,empty),
        ("POST auth/logout",200,json!({"ok":true})),
    ]).await;
    let before = send(&office, &store, Action::Refresh {}).await;
    assert!(before.email.is_none());
    let signed = send(&office, &store, login()).await;
    assert_eq!(signed.email.as_deref(), Some(MAIL));
    assert!(signed.grants.is_empty());
    assert_eq!(
        office
            .act(&store, before.revision, Action::Logout {})
            .await
            .problem,
        Some(Issue::Stale)
    );
    let grant = || Action::Authorize {
        project_id: id,
        name: "Desk".into(),
    };
    assert_eq!(
        send(&office, &store, grant()).await.problem,
        Some(Issue::Stale)
    );
    let catalog = send(&office, &store, Action::Refresh {}).await;
    assert_eq!(catalog.grants[&id], Grant::Unauthorized);
    assert_eq!(catalog.connection, Connection::Disconnected);
    let confirmed = send(&office, &store, grant()).await;
    assert_eq!(confirmed.problem, None);
    assert_eq!(confirmed.grants[&id], Grant::Authorized);
    assert_eq!(confirmed.connection, Connection::Offline);
    assert_eq!(
        send(&office, &store, grant()).await.problem,
        Some(Issue::Stale)
    );
    let mut restored = Session::default();
    Office::load(&office.vault, &mut restored).unwrap();
    assert_eq!(restored.snapshot(None).computer.as_deref(), Some("Desk"));
    assert_eq!(
        send(&office, &store, Action::Refresh {}).await.connection,
        Connection::Online
    );
    let down = send(&office, &store, Action::Refresh {}).await;
    assert_eq!(down.problem, Some(Issue::Offline));
    assert_eq!(down.email.as_deref(), Some(MAIL));
    assert_eq!(down.connection, Connection::Unavailable);
    let back = send(&office, &store, Action::Refresh {}).await;
    assert_eq!(back.connection, Connection::Offline);
    assert_eq!(back.email.as_deref(), Some(MAIL));
    assert_eq!(
        send(&office, &store, Action::Revoke { project_id: id })
            .await
            .grants[&id],
        Grant::Unauthorized
    );
    let out = send(&office, &store, Action::Logout {}).await;
    assert!(
        out.email.is_none()
            && out.computer.is_none()
            && out.grants.is_empty()
            && out.problem.is_none()
    );
    assert!(office.vault.read::<Account>(ACCOUNT).unwrap().is_none());
    assert!(
        office
            .vault
            .read::<Machine>(&restored.user.unwrap().machine_key())
            .unwrap()
            .is_some()
    );
    server.await.unwrap();
}

/// An explicit invalidation clears credentials; a lost logout receipt cannot silently restore them.
#[tokio::test]
async fn expiry_and_unconfirmed_logout() {
    let (_dir, store, _) = workspace();
    let mut office = Office::new(false);
    let server = controller(
        &mut office,
        vec![
            ("POST auth/login", 401, json!({})),
            ("POST auth/login", 200, login_receipt()),
            ("GET workspaces", 401, json!({})),
            ("POST auth/login", 200, login_receipt()),
            ("POST auth/logout", 503, json!({})),
        ],
    )
    .await;
    assert_eq!(
        send(&office, &store, login()).await.problem,
        Some(Issue::Login)
    );
    assert!(send(&office, &store, login()).await.email.is_some());
    let expired = send(&office, &store, Action::Refresh {}).await;
    assert!(expired.email.is_none());
    assert_eq!(expired.problem, Some(Issue::Expired));
    assert!(office.vault.read::<Account>(ACCOUNT).unwrap().is_none());
    assert!(send(&office, &store, login()).await.email.is_some());
    let out = send(&office, &store, Action::Logout {}).await;
    assert_eq!(out.problem, Some(Issue::LocalLogout));
    assert!(out.email.is_none());
    assert!(office.vault.read::<Account>(ACCOUNT).unwrap().is_none());
    server.await.unwrap();
}

/// A corrupt vault and a disabled probe both fail closed. Neither sends a login request or opens a folder.
#[tokio::test]
async fn locked_storage_and_unauthorized_inputs() {
    let (_dir, store, id) = workspace();
    let office = Office::new(false);
    office.vault.write(ACCOUNT, Some(&false)).unwrap();
    office.session.try_lock().unwrap().locked = true;
    assert_eq!(
        send(&office, &store, Action::Refresh {}).await.problem,
        Some(Issue::Vault)
    );
    assert_eq!(
        send(&office, &store, login()).await.problem,
        Some(Issue::Vault)
    );
    office.vault.write::<Account>(ACCOUNT, None).unwrap();
    assert_eq!(
        send(&office, &store, Action::Refresh {}).await.problem,
        None
    );
    assert_eq!(
        send(&Office::new(true), &store, login()).await.problem,
        Some(Issue::Disabled)
    );
    assert!(store.office_directory(Uuid::new_v4()).is_err());
    for input in [
        json!({"kind":"authorize","projectId":id,"name":"Desk","workspacePath":"file:///tmp"}),
        json!({"kind":"refresh","token":"invalid"}),
        json!({"kind":"login","route":"elsewhere","email":MAIL,"password":"mock-only"}),
    ] {
        assert!(serde_json::from_value::<Action>(input).is_err());
    }
}

/// An unrelated path is ignored, but legacy, duplicate, foreign or superseded rows must never be adopted.
#[test]
fn exact_directory_evidence() {
    let id = Uuid::new_v4();
    let path = "file:///demo/site";
    let device = Machine {
        id: "device".into(),
        name: "Desk".into(),
        identity_version: 1,
        credential: "test-machine".into(),
    };
    let row = || Directory {
        computer_id: "device".into(),
        workspace_path: path.into(),
        directory_binding: true,
        chat_area: "main".into(),
        conversation_id: "main".into(),
        target: target(id),
        target_version: 1,
        computer_name: "Desk".into(),
        online: false,
        status_epoch: String::new(),
    };
    let classify = |rows: &[Directory], device: Option<&Machine>, id, path: &str| {
        routing::classify(rows, device, id, path, None, None)
    };
    assert_eq!(classify(&[row()], None, id, path), Grant::Conflict);
    assert_eq!(
        classify(&[row()], Some(&device), id, "file:///other/site"),
        Grant::Unauthorized
    );
    assert_eq!(
        classify(&[row(), row()], Some(&device), id, path),
        Grant::Conflict
    );
    for other in [
        Directory {
            computer_id: "other".into(),
            ..row()
        },
        Directory {
            directory_binding: false,
            ..row()
        },
        Directory {
            target: "different".into(),
            ..row()
        },
        Directory {
            target_version: 2,
            ..row()
        },
        Directory {
            chat_area: "parallel".into(),
            ..row()
        },
    ] {
        assert_eq!(classify(&[other], Some(&device), id, path), Grant::Conflict);
    }
}

/// Check both area targets against a locally pinned epoch; the catalog alone never establishes a receiver.
#[test]
fn both_routes_must_match_the_same_live_epoch() {
    let id = Uuid::new_v4();
    let parallel = Uuid::new_v4();
    let path = "file:///demo/site";
    let device = Machine {
        id: "device".into(),
        name: "Desk".into(),
        identity_version: 1,
        credential: "test-machine".into(),
    };
    let live = |binding: Binding| Directory {
        computer_id: device.id.clone(),
        computer_name: device.name.clone(),
        workspace_path: path.into(),
        directory_binding: true,
        chat_area: binding.area.name().into(),
        conversation_id: binding.conversation,
        target: binding.target,
        target_version: binding.version,
        online: true,
        status_epoch: "current".into(),
    };
    let pair = || {
        [
            live(Binding::main(id)),
            live(Binding::parallel(id, parallel)),
        ]
    };
    let check = |rows: &[Directory], epoch: Option<&str>| {
        classify(rows, Some(&device), id, path, Some(parallel), epoch)
    };
    assert_eq!(check(&pair(), Some("current")), Grant::Authorized);
    assert_eq!(check(&pair(), None), Grant::Conflict);
    assert_eq!(check(&pair(), Some("previous")), Grant::Conflict);
    assert_eq!(check(&pair()[..1], Some("current")), Grant::Conflict);
    for index in 0..2 {
        for mutation in 0..8 {
            let mut rows = pair();
            let other = 1 - index;
            match mutation {
                0 => rows[index].status_epoch = "previous".into(),
                1 => rows[index].target_version += 1,
                2 => rows[index].target = rows[other].target.clone(),
                3 => rows[index].chat_area = rows[other].chat_area.clone(),
                4 => rows[index].conversation_id = rows[other].conversation_id.clone(),
                5 => rows[index].computer_id = "foreign".into(),
                6 => rows[index].workspace_path = "file:///demo/%73ite".into(),
                _ => rows[index].online = false,
            }
            assert_eq!(check(&rows, Some("current")), Grant::Conflict);
        }
    }
}

/// Migrate an older project once and prove queue IDs and routing survive CLI context changes and reopen.
#[test]
fn durable_conversation_is_not_a_cli_or_queue_id() {
    use crate::storage::Area;
    let (root, store, id) = workspace();
    let config = root.path().join("data/projects").join(format!("{id}.json"));
    let mut data: Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    assert!(
        data.as_object_mut()
            .unwrap()
            .remove("parallelConversationId")
            .is_some()
    );
    std::fs::write(&config, serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(
        store.list_projects().unwrap()[0]
            .parallel_conversation_id
            .is_none()
    );
    let assigned = store.office_conversation(id).unwrap();
    let queues = [Area::Main, Area::Parallel]
        .map(|area| store.session(id, area).unwrap().queue().unwrap().queue_id);
    assert_ne!(queues[0], queues[1]);
    assert!(!queues.contains(&assigned));
    let session = store.session(id, Area::Parallel).unwrap();
    let mut context = session.context().unwrap();
    for resume in [Some(Uuid::new_v4().to_string()), None] {
        context.generation += 1;
        context.resume_id = resume;
        session.save_context(&context).unwrap();
        assert_eq!(store.office_conversation(id).unwrap(), assigned);
    }
    drop(session);
    drop(store);
    let store = Store::open(&root.path().join("data")).unwrap();
    assert_eq!(store.office_conversation(id).unwrap(), assigned);
    assert_eq!(
        queues,
        [Area::Main, Area::Parallel].map(|area| store
            .session(id, area)
            .unwrap()
            .queue()
            .unwrap()
            .queue_id)
    );
    let other = root.path().join("nested/demo #1");
    std::fs::create_dir_all(&other).unwrap();
    let different = store.register(&other).unwrap();
    assert_ne!(different.parallel_conversation_id, Some(assigned));
}

/// A competing registration arriving after consent must prevent even the first computer creation.
#[tokio::test]
async fn competing_host_cancels_stale_consent() {
    let (_dir, store, id) = workspace();
    let mut office = Office::new(false);
    let foreign = json!({"items":[{"computerId":"other","computerName":"Studio","online":true,"statusEpoch":"foreign","workspacePath":store.office_directory(id).unwrap(),"directoryBinding":true,"chatArea":"parallel","conversationId":"other","target":"other","targetVersion":1}],"nextAfter":""});
    let server = controller(
        &mut office,
        vec![
            ("POST auth/login", 200, login_receipt()),
            ("GET workspaces", 200, json!({"items":[],"nextAfter":""})),
            ("GET workspaces", 200, foreign),
        ],
    )
    .await;
    send(&office, &store, login()).await;
    assert_eq!(
        send(&office, &store, Action::Refresh {}).await.grants[&id],
        Grant::Unauthorized
    );
    let result = send(
        &office,
        &store,
        Action::Authorize {
            project_id: id,
            name: "Desk".into(),
        },
    )
    .await;
    assert_eq!(result.problem, Some(Issue::Conflict));
    assert_eq!(result.grants[&id], Grant::Conflict);
    assert_eq!(result.registered_computers[&id], "Studio");
    assert!(result.computer.is_none());
    server.await.unwrap();
}

/// Exercise the actual Go routes only when a disposable test server supplied its numeric port.
/// Re-login must reuse the same machine proof, not register a new device or lose the directory.
#[tokio::test]
#[ignore = "requires npm run test:office with the local controller module"]
async fn isolated_workspace_controller() {
    let port = std::env::var("ZONECODE_OFFICE_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let (_dir, store, id) = workspace();
    let mut office = Office::new(false);
    office.service.loopback = Some(format!("http://127.0.0.1:{port}/workspace/api/v1"));
    for round in 0..2 {
        let logged = send(
            &office,
            &store,
            Action::Login {
                route: Route::Global,
                email: MAIL.into(),
                password: "isolated-office-fixture".into(),
            },
        )
        .await;
        assert_eq!(logged.problem, None);
        assert_eq!(logged.email.as_deref(), Some(MAIL));
        let catalog = send(&office, &store, Action::Refresh {}).await;
        assert_eq!(catalog.problem, None);
        if round == 0 {
            assert_eq!(catalog.grants[&id], Grant::Unauthorized);
            let receipt = send(
                &office,
                &store,
                Action::Authorize {
                    project_id: id,
                    name: "Desk".into(),
                },
            )
            .await;
            assert_eq!(receipt.problem, None);
            assert_eq!(receipt.grants[&id], Grant::Authorized);
        } else {
            assert_eq!(catalog.computer.as_deref(), Some("Desk"));
            assert_eq!(catalog.connection, Connection::Offline);
            assert_eq!(catalog.grants[&id], Grant::Authorized);
            let receipt = send(&office, &store, Action::Revoke { project_id: id }).await;
            assert_eq!(receipt.problem, None);
            assert_eq!(receipt.grants[&id], Grant::Unauthorized);
        }
        let out = send(&office, &store, Action::Logout {}).await;
        assert!(out.problem.is_none() && out.email.is_none());
    }
}

/// Test production vault indirection only in the test domain and with an unpredictable test-only key.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn isolated_secure_roundtrip() {
    let key = format!("office.test.{}", Uuid::new_v4());
    let vault = Vault {
        system: true,
        ..Vault::default()
    };
    vault.write(&key, Some(&"fixture-session")).unwrap();
    let read = vault.read::<String>(&key);
    vault.write::<String>(&key, None).unwrap();
    assert_eq!(read.unwrap().as_deref(), Some("fixture-session"));
    assert!(vault.read::<String>(&key).unwrap().is_none());
}
