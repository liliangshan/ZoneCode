//! Dispatcher integration with the lifecycle probe's in-memory OS backend only.
use super::*;
use std::{
    sync::{Barrier, mpsc},
    thread,
    time::Duration,
};
use zonecode::{
    runtime::Runtimes,
    storage::{CloseKind, ProjectAction, ProjectState},
};

fn open() -> Fixture {
    let f = fixture();
    assert_eq!(f.store.unlock_vault(false), "ready");
    select(&f, f.a, "main");
    f
}

fn list_for(f: &Fixture, project: Uuid) -> Value {
    invoke(&f.main, "credential_list", query(project)).unwrap()
}

fn bytes(f: &Fixture, project: Uuid) -> Vec<u8> {
    fs::read(
        f.tmp
            .path()
            .join("profile/project-credentials")
            .join(format!("{project}.enc")),
    )
    .unwrap()
}

fn subscribe(f: &Fixture) -> &mpsc::Receiver<Value> {
    let channel = Channel::<Notice>::new(|_| Ok(()));
    invoke(&f.main, "watch_credentials", json!({"events":channel})).unwrap();
    &f.notices
}

fn changed(rx: &mpsc::Receiver<Value>, id: Uuid, view: &Value) {
    let event = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("missing invalidation");
    assert!(
        event == json!({"type":"credentials/changed", "projectId":id, "revision":view["revision"]})
    );
}

#[test]
fn p01_both_areas_observe_one_commit_and_one_rejected_stale_editor() {
    let f = open();
    let notices = subscribe(&f);
    let mut main = f.store.credential_changes();
    let mut parallel = f.store.clone().credential_changes();
    let first = list_for(&f, f.a);
    select(&f, f.a, "parallel");
    let second = list_for(&f, f.a);
    assert_eq!(first, second);
    let start = Barrier::new(2);
    let results = thread::scope(|scope| {
        [(&first, "a"), (&second, "b")]
            .map(|(draft, id)| {
                let start = &start;
                let window = f.main.clone();
                scope.spawn(move || {
                    let args = create(draft, id, &Uuid::new_v4().to_string());
                    start.wait();
                    invoke(&window, "credential_save", args)
                })
            })
            .map(|worker| worker.join().unwrap())
    });
    assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .any(|v| v.as_ref().is_err_and(|e| e == "staleRevision"))
    );
    let committed = list_for(&f, f.a);
    assert_eq!(committed["rows"].as_array().unwrap().len(), 1);
    changed(notices, f.a, &committed);
    for reader in [&mut main, &mut parallel] {
        let signal = reader.try_recv().unwrap();
        assert_eq!(signal.project_id, f.a);
        assert_eq!(json!(signal.revision), committed["revision"]);
        assert!(reader.try_recv().is_err());
    }
    let file = bytes(&f, f.a);
    let item = &committed["rows"][0]["id"];
    let mut rejected_events = f.store.credential_changes();
    rejected(
        &f.main,
        "credential_save",
        create(&first, "late", "unused"),
        "staleRevision",
    );
    rejected(
        &f.main,
        "credential_switch",
        action(&first, json!({"id":item,"enabled":false})),
        "staleRevision",
    );
    rejected(
        &f.main,
        "credential_remove",
        action(&first, json!({"id":item})),
        "staleRevision",
    );
    rejected(
        &f.main,
        "credential_clear",
        action(&first, json!({"confirmedCount":1})),
        "staleRevision",
    );
    assert!(bytes(&f, f.a) == file && rejected_events.try_recv().is_err());
    select(&f, f.a, "main");
    assert_eq!(list_for(&f, f.a), committed);
    assert!(notices.try_recv().is_err());
}

#[test]
fn p01_project_scope_is_not_an_ipc_project_selector() {
    let f = open();
    let a = list_for(&f, f.a);
    select(&f, f.b, "main");
    let b = list_for(&f, f.b);
    assert_eq!(a["revision"], b["revision"]); // both nil; not proof of ownership
    let mut invalid = create(&a, "item", "unused");
    invalid["scope"]["projectId"] = json!(f.b);
    rejected(&f.main, "credential_save", invalid, "scopeMismatch");
    rejected(
        &f.main,
        "credential_save",
        create(&a, "item", "unused"),
        "scopeMismatch",
    );
    assert!(!f.tmp.path().join("profile/project-credentials").exists());
    let saved_b = invoke(&f.main, "credential_save", create(&b, "same", "second")).unwrap();
    let previous = bytes(&f, f.b);
    select(&f, f.a, "main");
    let current = list_for(&f, f.a);
    assert_ne!(a["scope"], current["scope"]);
    rejected(
        &f.main,
        "credential_save",
        create(&a, "same", "unused"),
        "scopeMismatch",
    );
    let saved_a = invoke(
        &f.main,
        "credential_save",
        create(&current, "same", "first"),
    )
    .unwrap();
    let first = bytes(&f, f.a);
    let mut events = f.store.credential_changes();
    for (cmd, action_value) in [
        (
            "credential_save",
            json!({"kind":"replace", "id":"same", "fields":spec("same"),"value":{"text":"unused"}}),
        ),
        ("credential_switch", json!({"id":"same", "enabled":false})),
        ("credential_remove", json!({"id":"same"})),
        ("credential_clear", json!({"confirmedCount":1})),
        ("credential_restore", json!("clear")),
    ] {
        rejected(
            &f.main,
            cmd,
            action(&saved_b, action_value),
            "scopeMismatch",
        );
    }
    assert!(bytes(&f, f.a) == first && bytes(&f, f.b) == previous);
    assert!(events.try_recv().is_err());
    assert_eq!(list_for(&f, f.a), saved_a);
    f.main.state::<Page>().forget(f.b);
    assert_eq!(list_for(&f, f.a), saved_a);
    f.main.state::<Page>().forget(f.a);
    rejected(&f.main, "credential_list", query(f.a), "unavailable");
}

#[test]
fn p11_keep_replace_switch_remove_and_confirm_whole_project() {
    let f = open();
    let notices = subscribe(&f);
    let secret = Uuid::new_v4().to_string();
    let mut view = list_for(&f, f.a);
    view = invoke(&f.main, "credential_save", create(&view, "entry", &secret)).unwrap();
    changed(notices, f.a, &view);
    let row = &view["rows"][0];
    assert_eq!(row["source"], "user");
    assert_eq!(row["enabled"], true);
    assert_eq!(row["domain"], "example.invalid");
    assert!(row.get("value").is_none() && !view.to_string().contains(&secret));
    let mut fields = spec("entry");
    fields["description"] = json!("Edited");
    view = invoke(
        &f.main,
        "credential_save",
        action(&view, json!({"kind":"keep","id":"entry","fields":fields})),
    )
    .unwrap();
    changed(notices, f.a, &view);
    assert_eq!(view["rows"][0]["description"], "Edited");
    let before = bytes(&f, f.a);
    let mut events = f.store.credential_changes();
    let child = WebviewWindowBuilder::new(&f.app, "child", Default::default())
        .build()
        .unwrap();
    rejected(
        &child,
        "credential_remove",
        action(&view, json!({"id":"entry"})),
        "unavailable",
    );
    rejected(
        &f.main,
        "credential_clear",
        action(&view, json!({"confirmedCount":2})),
        "staleRevision",
    );
    rejected(
        &f.main,
        "credential_save",
        create(&view, "ENTRY", &secret),
        "duplicate",
    );
    fields["urlPrefix"] = json!("https://example.invalid/");
    rejected(
        &f.main,
        "credential_save",
        action(&view, json!({"kind":"keep","id":"entry","fields":fields})),
        "replacementRequired",
    );
    let invalid = action(
        &view,
        json!({"kind":"replace", "id":"entry", "fields":fields, "value":{"text":format!("{secret}\r\n")}}),
    );
    rejected(&f.main, "credential_save", invalid, "invalidHeader");
    assert!(bytes(&f, f.a) == before && events.try_recv().is_err());
    let replacement = format!("Basic  {}", Uuid::new_v4());
    view = invoke(
        &f.main,
        "credential_save",
        action(
            &view,
            json!({"kind":"replace", "id":"entry", "fields":fields, "value":{"text":replacement}}),
        ),
    )
    .unwrap();
    changed(notices, f.a, &view);
    assert!(!view.to_string().contains(&replacement));
    for enabled in [false, true] {
        let command = json!({"id":"entry", "enabled":enabled});
        view = invoke(&f.main, "credential_switch", action(&view, command.clone())).unwrap();
        changed(notices, f.a, &view);
        assert_eq!(view["rows"][0]["enabled"], enabled);
        let file = bytes(&f, f.a);
        let mut events = f.store.credential_changes();
        let again = invoke(&f.main, "credential_switch", action(&view, command)).unwrap();
        assert_eq!(again["revision"], view["revision"]);
        assert!(events.try_recv().is_err() && bytes(&f, f.a) == file);
    }
    let mut body = spec("body");
    body["inject"] = json!("body");
    body.as_object_mut().unwrap().remove("key");
    let mut events = f.store.credential_changes();
    let malformed = format!("{{\n\"值\":?{secret}}}");
    let invalid = action(
        &view,
        json!({"kind":"create", "fields":body, "value":{"json":malformed}}),
    );
    let Err(error) = invoke(&f.main, "credential_save", invalid) else {
        panic!("invalid JSON was saved");
    };
    assert!(error == json!({"invalidJson":{"line":2,"column":5}}));
    assert!(events.try_recv().is_err());
    let input = action(
        &view,
        json!({"kind":"create", "fields":body, "value":{"json":json!({"field":secret}).to_string()}}),
    );
    view = invoke(&f.main, "credential_save", input).unwrap();
    changed(notices, f.a, &view);
    assert_eq!(view["rows"].as_array().unwrap().len(), 2);
    assert!(!view.to_string().contains(&secret));
    rejected(
        &f.main,
        "credential_clear",
        action(&view, json!({"confirmedCount":1})),
        "staleRevision",
    );
    view = invoke(
        &f.main,
        "credential_remove",
        action(&view, json!({"id":"entry"})),
    )
    .unwrap();
    changed(notices, f.a, &view);
    assert_eq!(view["rows"][0]["id"], "body");
    view = invoke(
        &f.main,
        "credential_clear",
        action(&view, json!({"confirmedCount":1})),
    )
    .unwrap();
    changed(notices, f.a, &view);
    assert_eq!(view["rows"], json!([]));
    assert_eq!(list_for(&f, f.a), view);
}

#[test]
fn p11_user_takeover_and_parent_switch_are_atomic() {
    let f = open();
    let first = invoke(
        &f.main,
        "credential_save",
        create(&list_for(&f, f.a), "parent", "user-input"),
    )
    .unwrap();
    let revision = serde_json::from_value(first["revision"].clone()).unwrap();
    f.store
        .edit_credentials(f.a, revision, |rows| {
            let parent = rows.select("parent", "https://example.invalid/team/login")?;
            for id in ["takeover", "dependent"] {
                rows.derive(
                    &parent,
                    serde_json::from_value(spec(id)).unwrap(),
                    Input::Text(Uuid::new_v4().to_string().into()),
                )?;
            }
            Ok(())
        })
        .unwrap();
    let before = list_for(&f, f.a);
    let keep = action(
        &before,
        json!({"kind":"keep", "id":"takeover", "fields":spec("takeover")}),
    );
    let kept = invoke(&f.main, "credential_save", keep).unwrap();
    assert_eq!(kept["rows"][1]["source"], "automatic");
    let replace = action(
        &kept,
        json!({"kind":"replace", "id":"takeover", "fields":spec("takeover"), "value":{"text":"replacement"}}),
    );
    let taken = invoke(&f.main, "credential_save", replace).unwrap();
    assert_eq!(taken["rows"][1]["source"], "user");
    let switched = invoke(
        &f.main,
        "credential_switch",
        action(&taken, json!({"id":"parent","enabled":false})),
    )
    .unwrap();
    assert_eq!(switched["affected"], 1);
    assert_eq!(switched["rows"][1]["sourceRevoked"], false);
    assert_eq!(switched["rows"][2]["sourceRevoked"], true);
    assert_eq!(switched["rows"][2]["revocation"], "sourceDisabled");
    assert!(switched["rows"][1].get("revocation").is_none());
    let file = bytes(&f, f.a);
    rejected(
        &f.main,
        "credential_switch",
        action(&switched, json!({"id":"dependent","enabled":true})),
        "sourceRevoked",
    );
    assert!(bytes(&f, f.a) == file);
}

#[test]
fn p12_remove_and_reselect_require_the_current_review_and_project() {
    let f = open();
    let runtime = Runtimes::default();
    let mut startup = f.store.recover_open().unwrap();
    let path = f.tmp.path().join("left");
    let dir = f.tmp.path().join("profile/project-credentials");
    let removed = dir.join(format!("{}.removed.enc", f.a));
    let initial = invoke(
        &f.main,
        "credential_save",
        create(&list_for(&f, f.a), "entry", "local"),
    )
    .unwrap();
    let previous = bytes(&f, f.a);
    for choice in ["restore", "clear"] {
        // Use the currently mounted form here. A stale form is rejected even earlier by scope.
        let mounted = list_for(&f, f.a);
        let plan = runtime
            .begin_close(&f.store, f.a, CloseKind::Remove)
            .unwrap();
        rejected(
            &f.main,
            "credential_remove",
            action(&mounted, json!({"id":"entry"})),
            "unavailable",
        );
        runtime
            .finish_close(&f.store, &mut startup, f.a, plan.intent.token)
            .unwrap();
        f.main.state::<Page>().forget(f.a);
        let project = f.store.register(&path).unwrap();
        assert_eq!(project.project_id, f.a);
        assert_eq!(project.state, ProjectState::Closed);
        runtime
            .project_action(
                &f.store,
                &mut startup,
                f.a,
                project.state,
                ProjectAction::Reopen,
            )
            .unwrap();
        select(&f, f.a, "parallel");
        let review = list_for(&f, f.a);
        assert_eq!(review["state"], "recovery");
        assert_eq!(review["reason"], "restoreRequired");
        assert_eq!(review["count"], 1);
        assert!(review.get("rows").is_none());
        let detached = fs::read(&removed).unwrap();
        if choice == "restore" {
            assert!(detached == previous);
        }
        let mut changes = f.store.credential_changes();
        let mut stale = action(&review, json!(choice));
        stale["revision"] = json!(Uuid::new_v4());
        rejected(&f.main, "credential_restore", stale, "staleRevision");
        rejected(
            &f.main,
            "credential_restore",
            action(&review, json!("setAside")),
            "recoveryConflict",
        );
        rejected(
            &f.main,
            "credential_clear",
            action(&initial, json!({"confirmedCount":1})),
            "scopeMismatch",
        );
        select(&f, f.b, "main");
        rejected(
            &f.main,
            "credential_restore",
            action(&review, json!(choice)),
            "scopeMismatch",
        );
        assert!(fs::read(&removed).unwrap() == detached && changes.try_recv().is_err());
        select(&f, f.a, "main");
        let review = list_for(&f, f.a);
        let next = invoke(
            &f.main,
            "credential_restore",
            action(&review, json!(choice)),
        )
        .unwrap();
        assert_eq!(next["state"], "ready");
        assert_eq!(
            next["rows"].as_array().unwrap().len(),
            usize::from(choice == "restore")
        );
        assert_ne!(next["revision"], initial["revision"]);
        assert_eq!(
            json!(changes.try_recv().unwrap().revision),
            next["revision"]
        );
        assert!(!removed.exists());
        let committed = bytes(&f, f.a);
        rejected(
            &f.main,
            "credential_restore",
            action(&review, json!(choice)),
            "staleRevision",
        );
        assert!(bytes(&f, f.a) == committed && changes.try_recv().is_err());
    }
    runtime.shutdown();
}

#[test]
fn p11_damaged_file_is_not_an_empty_list_or_an_implicit_reset() {
    let f = open();
    let saved = invoke(
        &f.main,
        "credential_save",
        create(&list_for(&f, f.a), "bad", "synthetic"),
    )
    .unwrap();
    let path = f
        .tmp
        .path()
        .join("profile/project-credentials")
        .join(format!("{}.enc", f.a));
    let mut corrupt = bytes(&f, f.a);
    *corrupt.last_mut().unwrap() ^= 1;
    fs::write(&path, &corrupt).unwrap();
    let view = list_for(&f, f.a);
    assert_eq!(view["reason"], "damaged");
    assert!(view.get("rows").is_none());
    let notices = subscribe(&f);
    rejected(
        &f.main,
        "credential_save",
        create(&saved, "spare", "unused"),
        "damaged",
    );
    rejected(
        &f.main,
        "credential_restore",
        action(&view, json!("clear")),
        "recoveryConflict",
    );
    assert!(bytes(&f, f.a) == corrupt);
    let reset = invoke(
        &f.main,
        "credential_restore",
        action(&view, json!("setAside")),
    )
    .unwrap();
    changed(notices, f.a, &reset);
    assert_eq!(reset["rows"], json!([]));
    assert!(!path.exists());
    let mut files = fs::read_dir(path.parent().unwrap()).unwrap();
    assert!(fs::read(files.next().unwrap().unwrap().path()).unwrap() == corrupt);
    assert!(files.next().is_none());
}
