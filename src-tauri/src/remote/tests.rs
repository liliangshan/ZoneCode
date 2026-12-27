//! Disposable controller receipts and an in-memory vault. No production endpoint, account or project.
use super::*;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};

mod ownership;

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

/// One observed request: its path, the application proof it carried, and its body.
struct Seen {
    path: String,
    host: Option<String>,
    body: Value,
}

/// Check every request in sequence. A trailing `*` accepts an identifier which only the client knows in advance.
async fn controller(
    office: &mut Office,
    script: Vec<(&'static str, u16, Value)>,
) -> JoinHandle<Vec<Seen>> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    office.service.loopback = Some(format!(
        "http://{}/workspace/api/v1",
        listener.local_addr().unwrap()
    ));
    tokio::spawn(async move {
        let mut seen = Vec::new();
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
            let asked = line
                .strip_prefix(&format!("{method} /workspace/api/v1/"))
                .and_then(|l| l.strip_suffix(" HTTP/1.1\r\n"))
                .unwrap_or_else(|| panic!("expected {expected}, got {line}"))
                .to_owned();
            match path.strip_suffix('*') {
                Some(prefix) => assert!(asked.starts_with(prefix), "{asked}"),
                None => assert_eq!(asked, path),
            }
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
            let managed = path.starts_with("computers/") && path.contains("/host/");
            let grant = path == "workspaces/ensure" || method == "DELETE";
            let proof = grant || managed;
            assert_eq!(
                headers.contains("x-computer-credential: test-machine\r\n"),
                proof
            );
            assert_eq!(headers.contains("x-computer-version: 1\r\n"), proof);
            let header = |name: &str| {
                let value = headers.lines().find_map(|l| l.strip_prefix(name));
                value.map(str::to_owned)
            };
            let host = header("x-host-credential: ");
            assert!(host.is_none() || proof);
            assert_eq!(host.is_some(), header("x-host-id: ").is_some());
            assert_eq!(host.is_some(), header("x-host-version: ").is_some());
            let mut data = vec![0; length];
            reader.read_exact(&mut data).await.unwrap();
            let mut body = Value::Null;
            if method == "GET" {
                assert!(data.is_empty());
            } else {
                body = serde_json::from_slice(&data).unwrap();
                if path == "auth/login" {
                    assert_eq!(body["kind"], "extension");
                    assert_eq!(body["email"], MAIL);
                    assert!(body["password"] == "mock-only");
                } else if !["/enroll", "/link", "/correct", "/begin", "/force"]
                    .iter()
                    .any(|step| managed && path.ends_with(step))
                {
                    assert!(body.get("password").is_none());
                }
                if path == "computers" {
                    assert!(body["name"].as_str().unwrap().starts_with("Desk"));
                    assert!(body["requestID"].as_str().unwrap().len() >= 16);
                }
                if grant {
                    // Volume evidence is accepted only together with the proof of this application.
                    let described = method == "POST" && host.is_some();
                    assert_eq!(body.get("root").is_some(), described);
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
            seen.push(Seen {
                path: asked,
                host,
                body,
            });
            let reply = response.to_string();
            reader.get_mut().write_all(format!("HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).as_bytes()).await.unwrap();
        }
        seen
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
        "host-secret",
        "mock-only",
        "Not the account label",
    ] {
        assert!(!text.contains(private));
    }
    // Only a review or an answer shows paths, and only those which other computers registered.
    let shown = result.review.is_some() || result.answer.is_some();
    assert!(shown || !text.contains("file:///"));
    for project in store.list_projects().unwrap() {
        let uri = store.office_directory(project.project_id).unwrap();
        assert!(!text.contains(&uri));
    }
    result
}

/// A login, a read and a confirmed grant are separate steps. None of them is a connection, and what the controller's list
/// says about the computer is not one either.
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
        // A controller from before the application proof. The original registration has to keep working.
        ("POST computers/device/host/challenge",404,json!({"code":"NOT_FOUND"})),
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
    assert_eq!(json!([before.route, signed.route]), json!([null, "cn"]));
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
    assert!(catalog.checked);
    let confirmed = send(&office, &store, grant()).await;
    assert_eq!(confirmed.problem, None);
    assert_eq!(confirmed.grants[&id], Grant::Authorized);
    assert_eq!(confirmed.remote, Remote::Disconnected);
    assert_eq!(
        send(&office, &store, grant()).await.problem,
        Some(Issue::Stale)
    );
    let mut restored = Session::default();
    Office::load(&office.vault, &mut restored).unwrap();
    let shown = restored.snapshot(1, Remote::Disconnected, None);
    assert_eq!(shown.computer.as_deref(), Some("Desk"));
    let listed = send(&office, &store, Action::Refresh {}).await;
    assert!(listed.checked && listed.remote == Remote::Disconnected);
    let down = send(&office, &store, Action::Refresh {}).await;
    assert_eq!(down.problem, Some(Issue::Offline));
    assert_eq!(down.email.as_deref(), Some(MAIL));
    assert!(!down.checked && down.grants[&id] == Grant::Authorized);
    let back = send(&office, &store, Action::Refresh {}).await;
    assert!(back.checked && back.turn > down.turn);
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
    office.session.try_write().unwrap().locked = true;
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
        json!({"kind":"inspect","projectId":id,"name":"Desk","root":{"workspacePath":"file:///tmp"}}),
        json!({"kind":"answer","computerId":"other","same":true,"revision":1}),
        json!({"kind":"relate","password":"mock-only","computerId":"other"}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"begin","password":"mock-only","computers":["other"]}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"cancel","operationId":Uuid::nil()}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"force"}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"switch","confirmation":"proof"}}),
        json!({"kind":"revoke","projectId":id,"bindingId":"other"}),
    ] {
        assert!(serde_json::from_value::<Action>(input).is_err());
    }
    // Exactly what the page sends for each ownership step.
    for input in [
        json!({"kind":"inspect","projectId":id,"name":"Desk"}),
        json!({"kind":"answer","computerId":"other","same":false}),
        json!({"kind":"relate","password":"mock-only"}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"switch"}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"begin","password":"mock-only"}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"confirm","accept":"list"}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"cancel"}}),
        json!({"kind":"takeover","projectId":id,"step":{"kind":"check"}}),
    ] {
        assert!(serde_json::from_value::<Action>(input).is_ok());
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
        host: None,
        different: Vec::new(),
    };
    let row = || Directory {
        computer_id: "device".into(),
        workspace_path: path.into(),
        directory_binding: true,
        chat_area: "main".into(),
        conversation_id: "main".into(),
        target: target(id),
        target_version: 1,
        change_id: None,
        computer_name: "Desk".into(),
        online: false,
        owner: None,
    };
    let classify = |rows: &[Directory], device: Option<&Machine>, id, path: &str| {
        routing::classify(rows, device, id, path, None)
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
    // A managed directory belongs to one application. The proof of the computer alone is not enough.
    let owned = |host: &str| Directory {
        owner: Some(service::Owner {
            host_id: host.into(),
            binding_id: "binding".into(),
            revision: 1,
            product: "zonecode".into(),
        }),
        ..row()
    };
    let mut proven = device.clone();
    proven.host = Some(HostProof {
        id: "mine".into(),
        computer_id: "device".into(),
        identity_version: 1,
        version: 1,
        credential: "host-secret".into(),
    });
    let of = |device: &Machine, host: &str| classify(&[owned(host)], Some(device), id, path);
    assert_eq!(of(&proven, "mine"), Grant::MainOnly);
    assert_eq!(of(&proven, "theirs"), Grant::Conflict);
    assert_eq!(of(&device, "mine"), Grant::Conflict);
    // Another machine may use the same path, but only after the user said that it is another machine.
    let other = || Directory {
        computer_id: "other".into(),
        ..row()
    };
    let mut apart = device.clone();
    apart.different = vec![Other::new("other", "Laptop", false).unwrap()];
    assert_eq!(
        classify(&[other()], Some(&apart), id, path),
        Grant::Unauthorized
    );
    assert_eq!(
        classify(&[other(), row()], Some(&apart), id, path),
        Grant::MainOnly
    );
    assert_eq!(registered_name(&[other()], Some(&apart), path), None);

    // Only somebody else is named and nothing is left for this application. Two claims at once do not prove that, and
    // neither does a record that another product has written or one that this application cannot compare with its own.
    let foreign = Directory {
        directory_binding: false,
        ..other()
    };
    for (device, rows, gone) in [
        (&proven, vec![owned("theirs")], true),
        (&proven, vec![other()], true),
        (&proven, vec![], false),
        (&proven, vec![row()], false),
        (&proven, vec![owned("mine")], false),
        (&proven, vec![owned("mine"), other()], false),
        (&proven, vec![owned("theirs"), foreign], false),
        (&device, vec![owned("theirs")], false),
        (&apart, vec![other()], false),
    ] {
        assert_eq!(moved(&rows, device, path), gone);
    }
}

/// The window names another application only by the controller's record. A computer that is only registered, two
/// applications at once and what may be an earlier registration of this one stay without a name.
#[test]
fn only_a_record_names_another_application() {
    let path = "file:///demo/site";
    let row = |computer: &str, owner: Option<(&str, &str)>| Directory {
        computer_id: computer.into(),
        workspace_path: path.into(),
        directory_binding: true,
        chat_area: "main".into(),
        conversation_id: "main".into(),
        target: "theirs".into(),
        target_version: 1,
        change_id: None,
        computer_name: format!("Computer {computer}"),
        online: true,
        owner: owner.map(|(host, product)| service::Owner {
            host_id: host.into(),
            binding_id: "binding".into(),
            revision: 1,
            product: product.into(),
        }),
    };
    let unproven = Machine {
        id: "device".into(),
        name: "Desk".into(),
        identity_version: 1,
        credential: "test-machine".into(),
        host: None,
        different: Vec::new(),
    };
    let mut proven = unproven.clone();
    proven.host = Some(HostProof {
        id: "mine".into(),
        computer_id: "device".into(),
        identity_version: 1,
        version: 1,
        credential: "host-secret".into(),
    });
    let mut apart = proven.clone();
    apart.different = vec![Other::new("studio", "Studio", true).unwrap()];
    let studio = |product: &str| row("studio", Some(("theirs", product)));
    let vscode = json!({"computer":"Computer studio","product":"vscode"});
    let here = json!({"computer":"Computer device","product":"zonecode"});
    for (device, rows, name) in [
        (
            Some(&proven),
            vec![studio("vscode"), studio("vscode")],
            Some(&vscode),
        ),
        (
            Some(&proven),
            vec![row("device", Some(("theirs", "zonecode")))],
            Some(&here),
        ),
        (
            Some(&proven),
            vec![row("device", Some(("mine", "zonecode")))],
            None,
        ),
        (Some(&proven), vec![], None),
        (Some(&proven), vec![row("studio", None)], None),
        (
            Some(&proven),
            vec![studio("vscode"), row("studio", None)],
            None,
        ),
        (
            Some(&proven),
            vec![studio("vscode"), row("laptop", Some(("other", "vscode")))],
            None,
        ),
        (Some(&proven), vec![studio("vscode"), studio("web")], None),
        (Some(&proven), vec![studio("")], None),
        (Some(&proven), vec![studio(&"p".repeat(33))], None),
        (Some(&apart), vec![studio("vscode")], None),
        (Some(&unproven), vec![studio("vscode")], Some(&vscode)),
        (Some(&unproven), vec![studio("zonecode")], None),
        (None, vec![studio("vscode")], Some(&vscode)),
        (None, vec![studio("zonecode")], None),
    ] {
        let held = routing::held(&rows, device, path);
        assert_eq!(held.map(|held| json!(held)).as_ref(), name);
        assert_eq!(routing::held(&rows, device, "file:///demo/other"), None);
    }
}

/// Both areas have to be those of this directory. The list shows an open directory as online, which takes nothing away from
/// its recorded application. Without a record it means that somebody else uses the directory.
#[test]
fn both_routes_must_match_whoever_is_online() {
    let (id, parallel) = (Uuid::new_v4(), Uuid::new_v4());
    let path = "file:///demo/site";
    let device = Machine {
        id: "device".into(),
        name: "Desk".into(),
        identity_version: 1,
        credential: "test-machine".into(),
        host: Some(HostProof {
            id: "mine".into(),
            computer_id: "device".into(),
            identity_version: 1,
            version: 1,
            credential: "host-secret".into(),
        }),
        different: Vec::new(),
    };
    let rows = |online: bool, host: Option<&str>| {
        [Binding::main(id), Binding::parallel(id, parallel)].map(|binding| Directory {
            computer_id: device.id.clone(),
            computer_name: device.name.clone(),
            workspace_path: path.into(),
            directory_binding: true,
            chat_area: binding.area.name().into(),
            conversation_id: binding.conversation,
            target: binding.target,
            target_version: binding.version,
            change_id: None,
            online,
            owner: host.map(|host| service::Owner {
                host_id: host.into(),
                binding_id: "binding".into(),
                revision: 1,
                product: "zonecode".into(),
            }),
        })
    };
    let check = |rows: &[Directory]| classify(rows, Some(&device), id, path, Some(parallel));
    for (online, host, grant) in [
        (false, Some("mine"), Grant::Authorized),
        (true, Some("mine"), Grant::Authorized),
        (false, Some("theirs"), Grant::Conflict),
        (true, Some("theirs"), Grant::Conflict),
        (false, None, Grant::Authorized),
        (true, None, Grant::Conflict),
    ] {
        assert_eq!(check(&rows(online, host)), grant, "{online} {host:?}");
    }
    for online in [false, true] {
        let pair = || rows(online, Some("mine"));
        assert_eq!(check(&pair()[..1]), Grant::MainOnly);
        assert_eq!(check(&pair()[1..]), Grant::Conflict);
        for (index, mutation) in (0..2).flat_map(|i| (0..7).map(move |m| (i, m))) {
            let mut rows = pair();
            let other = 1 - index;
            match mutation {
                0 => rows[index].target_version += 1,
                1 => rows[index].target = rows[other].target.clone(),
                2 => rows[index].chat_area = rows[other].chat_area.clone(),
                3 => rows[index].conversation_id = rows[other].conversation_id.clone(),
                4 => rows[index].computer_id = "foreign".into(),
                5 => rows[index].workspace_path = "file:///demo/%73ite".into(),
                _ => rows[index].directory_binding = false,
            }
            assert_eq!(check(&rows), Grant::Conflict, "{index} {mutation}");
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

/// A decision about one directory ends what was allowed there. Only another login, computer or application ends it all.
#[test]
fn rights_end_with_their_directory_or_with_the_login() {
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let mut state = Session::default();
    for id in [a, b] {
        state.managed.insert(id, (id.to_string(), 1));
        state.set_grant(id, Grant::Authorized);
    }
    let (read, connection) = (Epoch::capture(&state), Epoch::lasting(&state));
    let mut rights = [a, b].map(|id| Epoch::project(&state, id).unwrap());
    let live =
        |state: &Session, rights: &[Epoch]| rights.iter().map(|e| e.check(state).is_ok()).collect();
    let live: &dyn Fn(&Session, &[Epoch]) -> Vec<bool> = &live;
    // Another view overtakes reads and decisions. Reading the same grants again takes nothing away.
    state.revise();
    for id in [a, b] {
        state.set_grant(id, Grant::Authorized);
    }
    assert_eq!(read.check(&state), Err(Issue::Stale));
    assert!(read.live().is_err() && connection.check(&state).is_ok());
    assert_eq!(live(&state, &rights), [true, true]);
    // A grant that is given again starts anew. It does not revive what had ended.
    for grant in [
        Grant::Unknown,
        Grant::Unauthorized,
        Grant::Conflict,
        Grant::MainOnly,
    ] {
        state.set_grant(a, grant);
        assert_eq!(live(&state, &rights), [false, true], "{grant:?}");
        assert!(Epoch::project(&state, a).is_err());
        state.set_grant(a, Grant::Authorized);
        assert_eq!(live(&state, &rights), [false, true], "{grant:?}");
        rights[0] = Epoch::project(&state, a).unwrap();
    }
    state.managed.get_mut(&b).unwrap().1 = 2;
    state.align(b);
    assert_eq!(live(&state, &rights), [true, false]);
    state.fence();
    assert_eq!(live(&state, &rights), [false, false]);
    assert_eq!(connection.check(&state), Err(Issue::Stale));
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
    assert!(result.held.is_empty() && result.computer.is_none());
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
            assert_eq!(catalog.remote, Remote::Disconnected);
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
