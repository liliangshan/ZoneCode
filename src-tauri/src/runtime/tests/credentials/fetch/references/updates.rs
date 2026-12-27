//! Actual update grants, encrypted commits and loopback wire checks. No real accounts.
use super::*;
use crate::storage::credentials::Row;

const CHILD: &str = "access";

fn row(site: &Site, id: &str) -> Row {
    site.scene
        .store
        .credential_list(site.scene.owner.project_id)
        .unwrap()
        .rows
        .into_iter()
        .find(|r| r.fields.id == id)
        .unwrap()
}
fn automatic(site: &mut Site) -> Uuid {
    let result = login(site, json!({"access_token":"initial-bare"}), "");
    let proposal = proposal(
        site,
        handle(&result["references"]["access_token"]),
        CHILD,
        "Authorization",
        "/api/orders",
    );
    create(site, proposal, true);
    row(site, CHILD).revision
}
fn edit(site: &Site, id: &str, replace: Option<&str>) {
    let rev = site.revision();
    let mut fields = row(site, id).fields;
    fields.name = "Desktop".into();
    site.scene
        .store
        .edit_credentials(site.scene.owner.project_id, rev, |rows| {
            rows.edit(
                rev,
                id,
                fields,
                replace.map(|v| Input::Text(v.to_owned().into())),
            )
        })
        .unwrap();
}
fn set_enabled(site: &Site, id: &str, enabled: bool) {
    let rev = site.revision();
    site.scene
        .store
        .edit_credentials(site.scene.owner.project_id, rev, |rows| {
            rows.set_enabled(rev, id, enabled)
        })
        .unwrap();
}
fn stamp(site: &Site) -> String {
    site.scene
        .store
        .credential_stamp(site.scene.owner.project_id)
        .unwrap()
}

#[tokio::test]
async fn p08_p17_patch_is_closed_and_scope_can_only_shrink() {
    let mut site = fixture_site(true).await;
    let revision = automatic(&mut site);
    let first = stamp(&site);
    let patch = json!({"id":CHILD,"revision":revision,"name":"proposed"});
    for key in [
        "value",
        "prefix",
        "authPrefix",
        "token_type",
        "scheme",
        "authScheme",
        "inject",
        "key",
        "source",
        "enabled",
        "projectId",
        "parent",
        "identity",
        "authority",
        "domain",
        "urlPrefixes",
    ] {
        let mut bad = patch.clone();
        bad[key] = "unknown".into();
        update(&mut site, bad, false);
        let mut bad = proposal(&site, Uuid::new_v4(), "new", "Authorization", "/api/");
        if !matches!(key, "key" | "inject") {
            bad[key] = "unknown".into();
            create(&mut site, bad, false);
        }
    }
    for bad in [
        json!({"id":CHILD,"revision":revision}),
        json!({"id":CHILD,"name":"x"}),
        json!({"id":CHILD,"revision":revision,"reference":null}),
        json!({"id":CHILD,"revision":revision,"name":""}),
        json!({"id":CHILD,"revision":revision,"reference":Uuid::nil()}),
    ] {
        update(&mut site, bad, false);
    }
    for prefix in [
        format!("{}/api/", site.base),
        format!("{}/api/orders-x", site.base),
        "http://other.invalid/api/orders".into(),
        "http://127.0.0.1:1/api/orders".into(),
        format!("{}/api/orders/%2e%2e", site.base),
        site.base.replace("http:", "https:") + "/api/orders",
    ] {
        let mut bad = patch.clone();
        bad["urlPrefix"] = prefix.into();
        update(&mut site, bad, false);
    }
    assert_eq!(first, stamp(&site));
    assert_eq!(site.count, 1);
    assert!(site.listener.accept().is_err());
    let path = format!("{}/api/orders/sub", site.base);
    let saved = update(
        &mut site,
        json!({"id":CHILD,"revision":revision,"urlPrefix":path,"description":"","name":"Orders"}),
        true,
    );
    let changed = row(&site, CHILD);
    assert_eq!(changed.fields.name, "Orders");
    assert!(changed.fields.description.is_empty());
    assert_eq!(changed.fields.url_prefix, path);
    assert_eq!(saved["revision"], json!(changed.revision));
    update(&mut site, patch, false);
    site.refuse(site.args(CHILD, json!({})));
    let (_, wire) = site.exchange(json!({"credential":CHILD,"url":path}), Some(success()));
    assert!(wire.contains("authorization: initial-bare\r\n"));
    set_enabled(&site, CHILD, false);
    let rev = row(&site, CHILD).revision;
    let disabled = stamp(&site);
    update(
        &mut site,
        json!({"id":CHILD,"revision":rev,"name":"blocked"}),
        false,
    );
    update(
        &mut site,
        json!({"id":CHILD,"revision":rev,"enabled":true}),
        false,
    );
    assert_eq!(disabled, stamp(&site));
    assert!(!row(&site, CHILD).enabled);
    assert_eq!(site.count, 2);
}

#[tokio::test]
async fn p03_p24_takeover_beats_late_updates_even_with_a_new_revision() {
    let mut site = fixture_site(true).await;
    let revision = automatic(&mut site);
    let (issued, _) = site.exchange(
        site.args(CHILD, json!({})),
        Some(answer(
            200,
            "Content-Type: application/json\r\n",
            br#"{"token":"child-only"}"#,
        )),
    );
    let self_ref = handle(&issued["references"]["token"]);
    let issued = login(&mut site, json!({"token":"parent-only"}), "");
    let parent_ref = handle(&issued["references"]["token"]);
    let late = bind_write(
        &mut site,
        &json!({"id":CHILD,"reference":parent_ref,"revision":revision}),
        http_tool::UPDATE,
    );
    edit(&site, CHILD, None);
    assert!(row(&site, CHILD).source == Source::Automatic);
    assert!(!site.scene.store.has_reference(self_ref));
    let after = stamp(&site);
    denied(&mut locked(&site.scene.slot), &late);
    let fresh = row(&site, CHILD).revision;
    for reference in [self_ref, parent_ref] {
        update(
            &mut site,
            json!({"id":CHILD,"reference":reference,"revision":fresh}),
            false,
        );
    }
    assert_eq!(stamp(&site), after);
    let reference = handle(
        &login(&mut site, json!({"token":"late-after-approval"}), "")["references"]["token"],
    );
    let late = bind_write(
        &mut site,
        &json!({"id":CHILD,"reference":reference,"revision":fresh}),
        http_tool::UPDATE,
    );
    edit(&site, CHILD, Some("user-replacement"));
    let taken = row(&site, CHILD);
    assert!(taken.source == Source::User);
    let after = stamp(&site);
    denied(&mut locked(&site.scene.slot), &late);
    for revision in [fresh, taken.revision] {
        for input in [
            json!({"id":CHILD,"name":"overwrite","revision":revision}),
            json!({"id":CHILD,"reference":reference,"revision":revision}),
        ] {
            let error = update(&mut site, input, false);
            assert_eq!(error["error"], "userOwned");
        }
    }
    assert_eq!(stamp(&site), after);
    set_enabled(&site, LOGIN, false);
    let (_, wire) = site.exchange(site.args(CHILD, json!({})), Some(success()));
    assert!(wire.contains("authorization: user-replacement\r\n"));
    assert_eq!(site.count, 5);
}

#[tokio::test]
async fn p08_p24_parent_changes_and_foreign_sources_never_restore_authority() {
    for operation in ["disable", "remove", "value", "prefix", "field"] {
        let mut site = fixture_site(true).await;
        let revision = automatic(&mut site);
        edit(&site, LOGIN, None);
        assert!(!row(&site, CHILD).source_revoked);
        site.save(
            "other",
            "/api/",
            Some("Authorization"),
            "another-account",
            false,
        );
        let (bad, _) = site.exchange(
            site.args("other", json!({})),
            Some(answer(
                200,
                "Content-Type: application/json\r\n",
                br#"{"token":"foreign-value"}"#,
            )),
        );
        let other = handle(&bad["references"]["token"]);
        update(
            &mut site,
            json!({"id":CHILD,"revision":revision,"reference":other}),
            false,
        );
        let issued = login(&mut site, json!({"token":"stale-login"}), "");
        let handle = handle(&issued["references"]["token"]);
        let delayed = bind_write(
            &mut site,
            &json!({"id":CHILD,"revision":revision,"reference":handle}),
            http_tool::UPDATE,
        );
        let before = site.revision();
        let store = site.scene.store.clone();
        let project = site.scene.owner.project_id;
        let mut fields = row(&site, LOGIN).fields;
        match operation {
            "disable" => {
                set_enabled(&site, LOGIN, false);
                assert_eq!(json!(row(&site, CHILD))["revocation"], "sourceDisabled");
                set_enabled(&site, LOGIN, true);
            }
            "remove" => {
                store
                    .edit_credentials(project, before, |rows| rows.remove(before, LOGIN))
                    .unwrap();
                site.save(LOGIN, "/api/", None, "new", false);
            }
            "value" => edit(&site, LOGIN, Some("new-value")),
            "prefix" => {
                fields.url_prefix = format!("{}/api/orders", site.base);
                store
                    .edit_credentials(project, before, |rows| {
                        rows.edit(before, LOGIN, fields, None)
                    })
                    .unwrap();
            }
            _ => {
                fields.inject = Inject::Header;
                fields.key = Some("X-Login".into());
                store
                    .edit_credentials(project, before, |rows| {
                        rows.edit(
                            before,
                            LOGIN,
                            fields,
                            Some(Input::Text("new-field".to_owned().into())),
                        )
                    })
                    .unwrap();
            }
        }
        assert!(!store.has_reference(handle));
        let after = stamp(&site);
        denied(&mut locked(&site.scene.slot), &delayed);
        let revoked = row(&site, CHILD);
        assert!(revoked.source_revoked);
        assert_eq!(
            json!(revoked)["revocation"],
            if operation == "remove" {
                "sourceRemoved"
            } else {
                "authorityChanged"
            }
        );
        let error = update(
            &mut site,
            json!({"id":CHILD,"revision":revision,"name":"re-enable"}),
            false,
        );
        assert_eq!(error["error"], "sourceRevoked");
        assert_eq!(stamp(&site), after);
        site.refuse(site.args(CHILD, json!({})));
        assert_eq!(site.count, 3);
    }
}

#[tokio::test]
async fn p03_p08_update_approval_stays_bound_to_target_not_project_list() {
    for fault in [
        "unrelated",
        "takeover",
        "disable",
        "recreate",
        "no-approval",
    ] {
        let mut site = fixture_site(false).await;
        let rev = site.revision();
        let store = site.scene.store.clone();
        let project = site.scene.owner.project_id;
        let fields = Fields {
            id: CHILD.into(),
            name: "Automatic".into(),
            description: "Test".into(),
            url_prefix: format!("{}/api/orders", site.base),
            inject: Inject::Header,
            key: Some("Authorization".into()),
        };
        let seed = |site: &Site| {
            let rev = site.revision();
            store
                .edit_credentials(project, rev, |rows| {
                    let parent = rows.select(LOGIN, &format!("{}/api/login", site.base))?;
                    rows.derive(
                        &parent,
                        fields.clone(),
                        Input::Text("current".to_owned().into()),
                    )
                })
                .unwrap();
        };
        seed(&site);
        assert_ne!(rev, site.revision());
        let args = json!({"id":CHILD,"revision":row(&site,CHILD).revision,"name":"Approved"});
        let event = bind_write(&mut site, &args, http_tool::UPDATE);
        if fault == "no-approval" {
            let before = stamp(&site);
            denied(&mut locked(&site.scene.slot), &event);
            assert_eq!(stamp(&site), before);
            continue;
        }
        let id = format!("auto-{}", site.serial);
        let scene = &site.scene;
        let mut prompt = control("approval");
        prompt["request"]["tool_name"] = http_tool::UPDATE_NAME.into();
        prompt["request"]["tool_use_id"] = id.into();
        prompt["request"]["input"] = args.clone();
        locked(&scene.slot).apply(&prompt).unwrap();
        scene
            .r
            .answer_confirmed(scene.owner, "approval", ControlDecision::Allow)
            .await
            .unwrap();
        match fault {
            "unrelated" => site.save("separate", "/api/", None, "separate", false),
            "disable" => set_enabled(&site, LOGIN, false),
            "takeover" => edit(&site, CHILD, Some("owned")),
            _ => {
                let rev = site.revision();
                store
                    .edit_credentials(project, rev, |rows| rows.remove(rev, CHILD))
                    .unwrap();
                seed(&site);
            }
        }
        let before = stamp(&site);
        let mut changed = event.clone();
        changed["request"]["message"]["params"]["arguments"]["name"] = "altered".into();
        let mut area = locked(&scene.slot);
        denied(&mut area, &changed);
        let result = area.invoke_http(&event).unwrap();
        assert_eq!(result["isError"], fault != "unrelated", "{fault}");
        assert_eq!(stamp(&site) != before, fault == "unrelated");
        assert_eq!(
            row(&site, CHILD).fields.name == "Approved",
            fault == "unrelated"
        );
        denied(&mut area, &event);
        assert!(site.listener.accept().is_err());
    }
}

#[tokio::test]
async fn p03_p24_cross_session_reacquisition_and_atomic_race() {
    let mut site = fixture_site(true).await;
    let revision = automatic(&mut site);
    let issued = login(&mut site, json!({"token":"authorized-login"}), "");
    let id = handle(&issued["references"]["token"]);
    let who = owner(&site);
    let store = site.scene.store.clone();
    let patch = || crate::storage::credentials::reference::Patch {
        id: CHILD.into(),
        revision,
        reference: Some(id),
        name: Some("Winner".into()),
        description: None,
        url_prefix: None,
    };
    let prepared = store.prepare_update(&who, patch()).unwrap();
    let metadata = store
        .prepare_update(
            &who,
            crate::storage::credentials::reference::Patch {
                id: CHILD.into(),
                revision,
                reference: None,
                name: Some("Original session".into()),
                description: None,
                url_prefix: None,
            },
        )
        .unwrap();
    for i in 0..5 {
        let mut foreign = who.clone();
        match i {
            0 => foreign.area = Area::Parallel,
            1 => foreign.conversation = Uuid::new_v4(),
            2 => foreign.generation += 1,
            3 => foreign.project = Uuid::new_v4(),
            _ => foreign.execution = Uuid::new_v4(),
        }
        assert!(store.prepare_update(&foreign, patch()).is_err());
        assert!(
            store
                .update_operation(&foreign, &metadata, true, Uuid::new_v4())
                .is_err()
        );
        assert!(
            store
                .update_operation(&foreign, &prepared, true, Uuid::new_v4())
                .is_err()
        );
        assert!(store.has_reference(id));
    }
    let list = site.revision();
    let child = row(&site, CHILD);
    let gate = Arc::new(std::sync::Barrier::new(3));
    let auto = {
        let store = store.clone();
        let gate = gate.clone();
        let who = who.clone();
        thread::spawn(move || {
            gate.wait();
            store.update_operation(&who, &prepared, true, Uuid::new_v4())
        })
    };
    let human = {
        let store = store.clone();
        let gate = gate.clone();
        thread::spawn(move || {
            gate.wait();
            store.edit_credentials(who.project, list, |rows| {
                rows.edit(
                    list,
                    CHILD,
                    child.fields,
                    Some(Input::Text("desktop-wins".to_owned().into())),
                )
            })
        })
    };
    gate.wait();
    let auto = auto.join().unwrap();
    let human = human.join().unwrap();
    assert_ne!(auto.is_ok(), human.is_ok());
    let latest = row(&site, CHILD);
    assert_eq!(latest.source == Source::User, human.is_ok());
    update(
        &mut site,
        json!({"id":CHILD,"revision":latest.revision,"reference":id}),
        false,
    );
    let (_, wire) = site.exchange(site.args(CHILD, json!({})), Some(success()));
    let expected = if human.is_ok() {
        "desktop-wins"
    } else {
        "authorized-login"
    };
    assert!(wire.contains(&format!("authorization: {expected}\r\n")));
    assert_eq!(site.count, 3);
}

#[tokio::test]
async fn p08_p24_self_refresh_cannot_write_a_sibling_or_reuse_expired_proof() {
    let mut site = fixture_site(true).await;
    let revision = automatic(&mut site);
    let secondary =
        handle(&login(&mut site, json!({"token":"another-bare"}), "")["references"]["token"]);
    let sibling = proposal(&site, secondary, "sibling", "Authorization", "/api/orders");
    create(&mut site, sibling, true);
    let second_rev = row(&site, "sibling").revision;
    let (issued, _) = site.exchange(
        site.args(CHILD, json!({})),
        Some(answer(
            200,
            "Content-Type: application/json\r\n",
            br#"{"token":"only-self","refresh_token":"expires-before-commit"}"#,
        )),
    );
    let reference = handle(&issued["references"]["token"]);
    let late = handle(&issued["references"]["refresh_token"]);
    let before = stamp(&site);
    update(
        &mut site,
        json!({"id":"sibling","revision":second_rev,"reference":reference}),
        false,
    );
    let args = json!({"id":CHILD,"revision":revision,"reference":late});
    let event = bind_write(&mut site, &args, http_tool::UPDATE);
    site.scene.store.expire_reference(late);
    denied(&mut locked(&site.scene.slot), &event);
    assert_eq!(stamp(&site), before);
    update(
        &mut site,
        json!({"id":CHILD,"revision":revision,"reference":reference}),
        true,
    );
    for (id, expected) in [(CHILD, "only-self"), ("sibling", "another-bare")] {
        let (_, wire) = site.exchange(site.args(id, json!({})), Some(success()));
        assert!(wire.contains(&format!("authorization: {expected}\r\n")));
    }
    assert_eq!(site.count, 5);
}

#[tokio::test]
async fn p24_one_login_reference_cannot_both_create_and_replace() {
    let mut site = fixture_site(true).await;
    let revision = automatic(&mut site);
    let who = owner(&site);
    let store = site.scene.store.clone();
    let id = handle(&login(&mut site, json!({"token":"once"}), "")["references"]["token"]);
    let bound = store
        .prepare_update(
            &who,
            crate::storage::credentials::reference::Patch {
                id: CHILD.into(),
                revision,
                reference: Some(id),
                name: None,
                description: None,
                url_prefix: None,
            },
        )
        .unwrap();
    let mut fields = row(&site, CHILD).fields;
    fields.id = "sibling".into();
    let gate = Arc::new(std::sync::Barrier::new(3));
    let create = {
        let store = store.clone();
        let who = who.clone();
        let gate = gate.clone();
        thread::spawn(move || {
            gate.wait();
            store.derive_reference(&who, id, fields, None, true)
        })
    };
    let change = {
        let store = store.clone();
        let who = who.clone();
        let gate = gate.clone();
        thread::spawn(move || {
            gate.wait();
            store.update_operation(&who, &bound, true, Uuid::new_v4())
        })
    };
    gate.wait();
    let created = create.join().unwrap().is_ok();
    let updated = change.join().unwrap().is_ok();
    assert_ne!(created, updated);
    assert!(!store.has_reference(id));
    assert_eq!(row(&site, CHILD).revision != revision, updated);
    let list = store.credential_list(who.project).unwrap();
    assert_eq!(list.rows.iter().any(|r| r.fields.id == "sibling"), created);
    assert_eq!(site.count, 2);
}

#[tokio::test]
async fn p24_cookie_refresh_preserves_scope_and_identity() {
    let mut site = fixture_site(true).await;
    let login_cookie = |site: &mut Site, pair: &str, path: &str| {
        let issued = login(
            site,
            json!({"ok":true}),
            &format!("Set-Cookie: {pair}; Path={path}; Max-Age=120\r\n"),
        );
        handle(&issued["references"]["cookies"][0]["reference"])
    };
    let id = login_cookie(&mut site, "sid=initial", "/api/orders");
    let fields = proposal(&site, id, CHILD, "Cookie", "/api/orders");
    create(&mut site, fields, true);
    let revision = row(&site, CHILD).revision;
    for (pair, path) in [
        ("other=wrong", "/api/orders"),
        ("sid=wrong", "/api/staff"),
        ("sid=narrow", "/api/orders/detail"),
    ] {
        let reference = login_cookie(&mut site, pair, path);
        update(
            &mut site,
            json!({"id":CHILD,"reference":reference,"revision":revision}),
            false,
        );
    }
    let token =
        handle(&login(&mut site, json!({"token":"not-a-cookie"}), "")["references"]["token"]);
    update(
        &mut site,
        json!({"id":CHILD,"reference":token,"revision":revision}),
        false,
    );
    let reference = login_cookie(&mut site, "sid=changed", "/api/orders/detail");
    let url = format!("{}/api/orders/detail", site.base);
    update(
        &mut site,
        json!({"id":CHILD,"reference":reference,"revision":revision,"urlPrefix":url}),
        true,
    );
    site.refuse(site.args(CHILD, json!({})));
    let (_, wire) = site.exchange(json!({"url":url,"credential":CHILD}), Some(success()));
    assert!(wire.contains("cookie: sid=changed\r\n"));
    let revision = row(&site, CHILD).revision;
    update(
        &mut site,
        json!({"id":CHILD,"reference":reference,"revision":revision}),
        false,
    );
    assert_eq!(site.count, 7);
}

#[tokio::test]
async fn p03_p24_late_sync_never_reopens_consumed_update() {
    use crate::storage::tests::{Fault as Cut, inject};
    let mut site = fixture_site(true).await;
    let revision = automatic(&mut site);
    let id = handle(&login(&mut site, json!({"token":"committed"}), "")["references"]["token"]);
    let args = json!({"id":CHILD,"revision":revision,"reference":id});
    let event = bind_write(&mut site, &args, http_tool::UPDATE);
    inject("project-credentials", Cut::DirectoryTwice, || {
        let result = locked(&site.scene.slot).invoke_http(&event).unwrap();
        assert!(
            result["isError"] == true
                && result.to_string().contains("commitVisibleCheckDurability")
        );
    });
    assert!(!site.scene.store.has_reference(id));
    let after = row(&site, CHILD);
    assert_ne!(after.revision, revision);
    update(&mut site, args, false);
    update(
        &mut site,
        json!({"id":CHILD,"revision":after.revision,"reference":id}),
        false,
    );
    let (_, wire) = site.exchange(site.args(CHILD, json!({})), Some(success()));
    assert!(wire.contains("authorization: committed\r\n"));
}
