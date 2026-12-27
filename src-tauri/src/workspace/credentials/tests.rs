//! Use Tauri's dispatcher and mock windows. Only the lifecycle build can unlock the in-memory
//! backend when the app is tested as a binary (the dependency library has no cfg(test) then).
use super::*;
use serde_json::{Value, json};
use std::fs;
use tauri::{
    WebviewWindow, WebviewWindowBuilder,
    ipc::CallbackFn,
    test::{self, MockRuntime},
    webview::InvokeRequest,
};

type Window = WebviewWindow<MockRuntime>;

struct Fixture {
    app: tauri::App<MockRuntime>,
    main: Window,
    store: Store,
    a: Uuid,
    b: Uuid,
    notices: std::sync::mpsc::Receiver<Value>,
    tmp: tempfile::TempDir,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(job) = self.app.state::<Page>().watch.lock().unwrap().take() {
            job.abort();
        }
    }
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("profile")).unwrap();
    let [a, b] = ["left", "right"].map(|name| {
        let path = tmp.path().join(name);
        fs::create_dir(&path).unwrap();
        store.register(&path).unwrap().project_id
    });
    let (tx, notices) = std::sync::mpsc::channel();
    let app = test::mock_builder()
        .channel_interceptor(move |webview, _, _, body| {
            assert_eq!(webview.label(), "main");
            let _ = tx.send(body.clone().deserialize::<Value>().unwrap());
            true
        })
        .manage(Owner::Ok(store.clone()))
        .manage(Page::new(None))
        .manage(zonecode::runtime::Runtimes::default())
        // Deliberately omit main.rs's outer webview guard: each command must reject a child itself.
        .invoke_handler(tauri::generate_handler![
            crate::workspace::remember_workspace,
            credential_list,
            credential_save,
            credential_switch,
            credential_remove,
            credential_clear,
            credential_restore,
            credential_pending,
            credential_resolve,
            watch_credentials,
        ])
        .build(test::mock_context(test::noop_assets()))
        .unwrap();
    let main = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    Fixture {
        app,
        main,
        store,
        a,
        b,
        notices,
        tmp,
    }
}

fn invoke(window: &Window, cmd: &str, args: Value) -> Result<Value, Value> {
    test::get_ipc_response(
        window,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: if cfg!(windows) {
                "http://tauri.localhost/"
            } else {
                "tauri://localhost/"
            }
            .parse()
            .unwrap(),
            body: args.into(),
            headers: Default::default(),
            invoke_key: test::INVOKE_KEY.to_owned(),
        },
    )
    .map(|body| body.deserialize().unwrap())
}

fn select(f: &Fixture, project: Uuid, area: &str) {
    invoke(
        &f.main,
        "remember_workspace",
        json!({"projectId": project, "chatArea": area}),
    )
    .unwrap();
}

fn query(project: Uuid) -> Value {
    json!({"projectId":project})
}

fn spec(id: &str) -> Value {
    json!({"id":id, "name":"Fixture", "description":"Local test", "inject":"header",
        "key":"Authorization", "urlPrefix":"https://example.invalid/team/"})
}

fn action(view: &Value, action: Value) -> Value {
    json!({"scope":view["scope"], "revision":view["revision"], "action":action})
}

fn create(view: &Value, id: &str, value: &str) -> Value {
    action(
        view,
        json!({"kind":"create", "fields":spec(id), "value":{"text":value}}),
    )
}

fn rejected(window: &Window, command: &str, args: Value, code: &str) {
    let Err(error) = invoke(window, command, args) else {
        panic!("unexpected authorization for {command}");
    };
    assert!(
        error == code,
        "unexpected refusal for {command}: expected {code}"
    );
}

#[test]
fn p19_selection_and_request_identity_are_separate_from_management_scope() {
    let f = fixture();
    select(&f, f.a, "main");
    let target = json!({"projectId":f.a,"chatArea":"main","queueId":Uuid::new_v4(),"generation":1,"contextGeneration":1});
    let first = invoke(&f.main, "credential_pending", target.clone()).unwrap();
    assert!(first["pending"].is_null() && first["otherPending"] == false);
    let answer = json!({"projectId":f.a,"chatArea":"main","view":first["view"],"requestId":Uuid::new_v4(),
        "revision":Uuid::nil(),"decision":{"kind":"cancel"}});
    rejected(
        &f.main,
        "credential_resolve",
        answer.clone(),
        "requestExpired",
    );
    let mut invalid = answer.clone();
    invalid["decision"]["value"] = json!({"text":"not allowed"});
    rejected(&f.main, "credential_resolve", invalid, "invalidRequest");
    let channel = Channel::<Notice>::new(|_| Ok(()));
    invoke(&f.main, "watch_credentials", json!({"events":channel})).unwrap();
    rejected(
        &f.main,
        "credential_resolve",
        answer.clone(),
        "scopeMismatch",
    );
    assert_eq!(
        json!(Notice::Request { request_id: f.a }),
        json!({"type":"credentials/request","requestId":f.a})
    );
    select(&f, f.a, "parallel");
    rejected(
        &f.main,
        "credential_pending",
        target.clone(),
        "scopeMismatch",
    );
    rejected(
        &f.main,
        "credential_resolve",
        answer.clone(),
        "scopeMismatch",
    );
    select(&f, f.a, "main");
    let next = invoke(&f.main, "credential_pending", target).unwrap();
    assert_ne!(next["view"], first["view"]);
    rejected(&f.main, "credential_resolve", answer, "scopeMismatch");
}

#[test]
fn p11_only_main_document_can_manage_or_subscribe() {
    let f = fixture();
    let child = WebviewWindowBuilder::new(&f.app, "preview", Default::default())
        .build()
        .unwrap();
    rejected(&f.main, "credential_list", query(f.a), "unavailable");
    select(&f, f.a, "main");
    let mut changes = f.store.credential_changes();
    for cmd in [
        "credential_list",
        "credential_save",
        "credential_switch",
        "credential_remove",
        "credential_clear",
        "credential_restore",
        "credential_pending",
        "credential_resolve",
    ] {
        rejected(&child, cmd, json!({}), "unavailable");
    }
    let channel = Channel::<Notice>::new(|_| Ok(()));
    rejected(
        &child,
        "watch_credentials",
        json!({"events":channel}),
        "unavailable",
    );
    rejected(
        &f.main,
        "watch_credentials",
        json!({"events":Uuid::new_v4()}),
        "invalidRequest",
    );
    invoke(&f.main, "watch_credentials", json!({"events":channel})).unwrap();
    assert!(f.notices.try_recv().is_err());
    assert!(
        invoke(
            &child,
            "remember_workspace",
            json!({"projectId":f.b,"chatArea":"main"})
        )
        .is_err()
    );
    rejected(&f.main, "credential_list", query(f.b), "scopeMismatch");
    rejected(&f.main, "credential_list", query(f.a), "locked");
    let current = f.main.state::<Page>().active.lock().unwrap().unwrap();
    let fake = json!({"scope":current, "revision":Uuid::nil()});
    let input = create(&fake, "test", "placeholder");
    rejected(&f.main, "credential_save", input.clone(), "locked");
    f.main
        .navigate(f.main.url().unwrap().join("/chat/index.html").unwrap())
        .unwrap();
    rejected(&f.main, "credential_save", input.clone(), "unavailable");
    for url in [
        "https://example.invalid/",
        "http://tauri.localhost:8765/",
        "tauri://actor@localhost/",
    ] {
        f.main.navigate(url.parse().unwrap()).unwrap();
        rejected(&f.main, "credential_save", input.clone(), "unavailable");
    }
    assert!(changes.try_recv().is_err());
    assert!(!f.tmp.path().join("profile/project-credentials").exists());
}

#[test]
fn p11_invalid_envelopes_never_echo_input_or_reach_storage() {
    let f = fixture();
    select(&f, f.a, "main");
    let selected = f.main.state::<Page>().active.lock().unwrap().unwrap();
    let view = json!({"scope":selected, "revision":Uuid::nil()});
    let sample = Uuid::new_v4().to_string();
    for key in [
        "source",
        "projectId",
        "prefix",
        "scheme",
        "enabled",
        "path",
        "reference",
        "domain",
    ] {
        let mut args = create(&view, "demo", &sample);
        args["action"]["fields"][key] = json!(sample);
        rejected(&f.main, "credential_save", args, "invalidRequest");
    }
    let mut args = create(&view, "demo", &sample);
    args["action"]["kind"] = json!("keep");
    args["action"]["id"] = json!("demo");
    rejected(&f.main, "credential_save", args, "invalidRequest");
    let mut args = create(&view, "demo", &sample);
    args["action"]["value"] = json!({"text":{"invalid":sample}});
    rejected(&f.main, "credential_save", args, "invalidRequest");
    let mut args = action(&view, json!({"confirmedCount":1}));
    args["projectId"] = json!(f.b);
    rejected(&f.main, "credential_clear", args, "invalidRequest");
    for cmd in ["credential_read", "credential_content", "credential_export"] {
        assert!(invoke(&f.main, cmd, query(f.a)).is_err());
    }
    assert!(!f.tmp.path().join("profile/project-credentials").exists());
}

#[cfg(feature = "lifecycle-probe")]
mod unlocked;
