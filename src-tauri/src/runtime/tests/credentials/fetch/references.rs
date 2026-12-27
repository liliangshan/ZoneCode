//! P07, P16 and P24 use the actual local transport, delivery proof and sealed project store.
use super::*;
use crate::storage::credentials::{Source, reference::Owner};

mod updates;

const LOGIN: &str = "login";

async fn fixture_site(full: bool) -> Site {
    let site = Site::new(full).await;
    site.save(
        LOGIN,
        "/api/",
        None,
        r#"{"user":"sample-account","password":"input-raw/456"}"#,
        true,
    );
    site
}
fn login(site: &mut Site, body: Value, extra: &str) -> Value {
    let args = json!({"credential":LOGIN,"url":format!("{}/api/login",site.base),"options":{"method":"POST"}});
    let raw = answer(
        200,
        &format!("Content-Type: application/json\r\n{extra}"),
        body.to_string().as_bytes(),
    );
    let (response, wire) = site.exchange(args, Some(raw));
    assert!(wire.contains("input-raw/456"));
    assert!(response.get("body").is_none());
    response
}
fn handle(value: &Value) -> Uuid {
    let text = value.as_str().expect("missing handle");
    let raw = text
        .strip_prefix("[credential:")
        .unwrap()
        .strip_suffix(']')
        .unwrap();
    let id = Uuid::parse_str(raw).unwrap();
    assert_eq!(id.get_version_num(), 4);
    id
}
fn proposal(site: &Site, reference: Uuid, id: &str, key: &str, path: &str) -> Value {
    json!({"reference":reference,"id":id,"name":"local automatic","description":"synthetic",
        "urlPrefix":format!("{}{path}",site.base),"inject":"header","key":key})
}
fn owner(site: &Site) -> Owner {
    locked(&site.scene.slot)
        .credential_claim(site.scene.owner, ModelRole::Normal)
        .unwrap()
        .reference_owner()
}
fn bind(site: &mut Site, input: &Value) -> Value {
    bind_write(site, input, http_tool::CREATE)
}
fn bind_write(site: &mut Site, input: &Value, tool: &str) -> Value {
    let name = http_tool::model_name(tool).unwrap();
    site.serial += 1;
    let scene = &site.scene;
    let mut area = locked(&scene.slot);
    let claim = area
        .credential_claim(scene.owner, ModelRole::Normal)
        .unwrap();
    let claim = credentials::filter(&mut vec![json!({"name":name})], Some(claim)).unwrap();
    let id = format!("auto-{}", site.serial);
    let request = Uuid::new_v4();
    let call = Call {
        id: id.clone(),
        name: name.into(),
        arguments: input.clone(),
    };
    let answer = Answer {
        calls: vec![call],
        ..Default::default()
    };
    let stream = area.stream.as_mut().unwrap();
    stream.observe_request(scene.owner, request, None, false, RequestSignal::Sending);
    stream.bind_calls(request, &answer.calls, &scene.store, false, Some(&claim));
    stream.observe_request(
        scene.owner,
        request,
        None,
        false,
        RequestSignal::Completed(&answer),
    );
    let mut event = callback(&id, site.serial);
    let params = &mut event["request"]["message"]["params"];
    params["name"] = tool.into();
    params["arguments"] = input.clone();
    event
}
fn create(site: &mut Site, input: Value, ok: bool) -> Value {
    write(site, http_tool::CREATE, input, ok)
}
fn update(site: &mut Site, input: Value, ok: bool) -> Value {
    write(site, http_tool::UPDATE, input, ok)
}
fn write(site: &mut Site, tool: &str, input: Value, ok: bool) -> Value {
    let revision = site.revision();
    let event = bind_write(site, &input, tool);
    let mut area = locked(&site.scene.slot);
    let reply = area
        .invoke_http(&event)
        .expect("reference cannot launch a form");
    assert_eq!(reply["isError"], !ok);
    assert_eq!(site.revision() != revision, ok);
    assert!(area.stream.as_ref().unwrap().fill.is_none());
    denied(&mut area, &event);
    serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[tokio::test]
async fn p07_p16_distinct_fields_exact_wire_and_no_retry() {
    let mut site = fixture_site(true).await;
    for (i, value) in [
        "bare-first-018",
        "Bearer already-prefixed-2",
        "bare-final-3",
    ]
    .into_iter()
    .enumerate()
    {
        let issued = login(
            &mut site,
            json!({"data":{"access_token":value,"token_type":"Bearer","refresh_token":"secondary-credential","token":"input-raw/456","password":"never-return"}}),
            "",
        );
        for key in [
            value,
            "secondary-credential",
            "never-return",
            "input-raw/456",
            "Bearer",
        ] {
            assert!(!issued.to_string().contains(key));
        }
        let data = &issued["references"]["data"];
        let reference = handle(&data["access_token"]);
        assert_ne!(reference, handle(&data["refresh_token"]));
        assert_eq!(data.as_object().unwrap().len(), 2);
        let id = "orders-access";
        let input = proposal(&site, reference, id, "Authorization", "/api/orders");
        if i == 0 {
            let saved = create(&mut site, input.clone(), true);
            assert!(
                saved["source"] == "automatic"
                    && saved["id"] == id
                    && saved["revision"].is_string()
            );
            assert!(!saved.to_string().contains(value));
        } else {
            let store = site.scene.store.clone();
            let list = store.credential_list(site.scene.owner.project_id).unwrap();
            let row = list.rows.iter().find(|r| r.fields.id == id).unwrap();
            let saved = update(
                &mut site,
                json!({"id":id,"revision":row.revision,"reference":reference}),
                true,
            );
            let after = store.credential_list(site.scene.owner.project_id).unwrap();
            assert_eq!(
                saved["revision"],
                json!(after.rows.last().unwrap().revision)
            );
            assert!(!saved.to_string().contains(value));
            assert_eq!(after.rows.len(), list.rows.len());
            assert_ne!(after.rows.last().unwrap().revision, row.revision);
        }
        let mut replay = input;
        replay["id"] = "duplicate".into();
        create(&mut site, replay, false);
        let status = if i == 2 { 401 } else { 200 };
        let args = site.args(id, json!({}));
        let (out, wire) = site.exchange(
            args,
            Some(answer(
                status,
                "Content-Type: application/json\r\n",
                br#"{"token":"from-child"}"#,
            )),
        );
        assert_eq!(out["status"], status);
        if status == 401 {
            assert!(out.get("references").is_none());
        } else {
            let child = handle(&out["references"]["token"]);
            let forbidden = proposal(
                &site,
                child,
                "no-grandchild",
                "Authorization",
                "/api/orders",
            );
            create(&mut site, forbidden, false);
            assert!(!site.scene.store.has_reference(child));
        }
        let actual = wire
            .lines()
            .filter_map(|s| s.strip_prefix("authorization: "))
            .collect::<Vec<_>>();
        assert!(actual == [value]);
        assert_eq!(site.count, (i + 1) * 2);
    }
}

#[tokio::test]
async fn p24_failed_incomplete_or_echoed_responses_are_never_exchangeable() {
    let mut site = fixture_site(true).await;
    let args = site.args(LOGIN, json!({"method":"POST"}));
    for (status, raw) in [
        (401, r#"{"access_token":"fail-marker"}"#),
        (500, r#"{"token":"fail-marker"}"#),
        (302, r#"{"token":"fail-marker"}"#),
        (200, r#"{"token":"first","token":"fail-marker"}"#),
        (200, r#"{"token":"fail-marker""#),
        (200, r#"{"error":"failed","access_token":"fail-marker"}"#),
        (200, r#"{"success":false,"data":{"token":"fail-marker"}}"#),
        (
            200,
            r#"{"password":"fail-marker","private_key":"fail-marker","token":"-----BEGIN PRIVATE KEY-----"}"#,
        ),
        (
            200,
            r#"{"token":"input-raw%2F456","access_token":"aW5wdXQtcmF3LzQ1Ng==","refresh_token":"input-raw/456"}"#,
        ),
        (
            200,
            r#"{"token":" ","access_token":42,"refresh_token":"[credential:fake]"}"#,
        ),
        (200, r#"{"password":"fail-marker","token":"fail-marker"}"#),
        (
            200,
            r#"{"private_key":[{"raw":"fail-marker"}],"token":"fail-marker"}"#,
        ),
        (200, r#"{"status":"unauthorized","token":"fail-marker"}"#),
        (200, r#"{"code":-1,"token":"fail-marker"}"#),
        (200, r#"{"success":"false","token":"fail-marker"}"#),
    ] {
        let (v, _) = site.exchange(
            args.clone(),
            Some(answer(
                status,
                "Content-Type: application/json\r\n",
                raw.as_bytes(),
            )),
        );
        assert!(v.get("references").is_none() && !v.to_string().contains("fail-marker"));
    }
    for options in [
        json!({"method":"POST","body":r#"{"hint":"business-echo"}"#}),
        json!({"method":"POST","headers":{"X-Hint":"business-echo"}}),
    ] {
        let headers = "Content-Type: application/json\r\nSet-Cookie: sid=business-echo\r\n";
        let body = br#"{"token":"business-echo","access_token":"business%2Decho","refresh_token":"YnVzaW5lc3MtZWNobw"}"#;
        let (v, _) = site.exchange(site.args(LOGIN, options), Some(answer(200, headers, body)));
        assert!(v.get("references").is_none() && !v.to_string().contains("business-echo"));
    }
    for kind in [
        "application/problem+json",
        "application/json; charset=gbk",
        "application/json\r\nContent-Type: application/json",
    ] {
        let headers = format!("Content-Type: {kind}\r\nSet-Cookie: sid=fail-marker\r\n");
        let (v, _) = site.exchange(
            args.clone(),
            Some(answer(200, &headers, br#"{"token":"fail-marker"}"#)),
        );
        assert!(v.get("references").is_none() && !v.to_string().contains("fail-marker"));
    }
    for input in [
        json!(null),
        json!("bad"),
        json!(Uuid::nil()),
        json!({"value":"bad"}),
    ] {
        let mut p = proposal(&site, Uuid::new_v4(), "rejected", "Authorization", "/api/");
        p["reference"] = input;
        create(&mut site, p, false);
    }
}

#[tokio::test]
async fn p07_p24_owner_expiry_revocation_and_atomic_consumption() {
    let mut site = fixture_site(true).await;
    let issued = login(
        &mut site,
        json!({"access_token":"opaque-only","token":"expire-only","refresh_token":"origin-only"}),
        "",
    );
    let refs = &issued["references"];
    let key = handle(&refs["access_token"]);
    let expired = handle(&refs["token"]);
    let source = handle(&refs["refresh_token"]);
    let real = owner(&site);
    let store = site.scene.store.clone();
    let target = format!("{}/api/orders", site.base);
    let fields = |id: &str| Fields {
        id: id.into(),
        name: "approved".into(),
        description: String::new(),
        url_prefix: target.clone(),
        inject: Inject::Header,
        key: Some("Authorization".into()),
    };
    let before = site.revision();
    for i in 0..8 {
        let mut foreign = real.clone();
        match i {
            0 => foreign.area = Area::Parallel,
            1 => foreign.project = Uuid::new_v4(),
            2 => foreign.execution = Uuid::new_v4(),
            3 => foreign.conversation = Uuid::new_v4(),
            4 => foreign.context += 1,
            5 => foreign.item = Uuid::new_v4(),
            6 => foreign.step = Some("other-step".into()),
            _ => foreign.generation += 1,
        }
        assert!(
            store
                .derive_reference(&foreign, key, fields("foreign"), None, true)
                .is_err()
        );
        assert!(store.has_reference(key));
    }
    assert_eq!(before, site.revision());
    store.expire_reference(expired);
    let until = Instant::now() + Duration::from_secs(3);
    while store.has_reference(expired) {
        assert!(
            Instant::now() < until,
            "expired value retained by idle worker"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let input = proposal(&site, expired, "expired", "Authorization", "/api/");
    create(&mut site, input, false);
    let barrier = Arc::new(std::sync::Barrier::new(3));
    let jobs = ["first", "second"].map(|id| {
        let (barrier, store, who, field) =
            (barrier.clone(), store.clone(), real.clone(), fields(id));
        thread::spawn(move || {
            barrier.wait();
            store.derive_reference(&who, key, field, None, true)
        })
    });
    barrier.wait();
    let answers = jobs.map(|job| job.join().unwrap());
    assert_eq!(answers.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(!store.has_reference(key));
    let list = store.credential_list(real.project).unwrap();
    assert_eq!(
        list.rows
            .iter()
            .filter(|r| r.source == Source::Automatic)
            .count(),
        1
    );
    let child = list.rows.last().unwrap().fields.id.clone();
    for enabled in [false, true] {
        let rev = site.revision();
        store
            .edit_credentials(real.project, rev, |rows| {
                rows.set_enabled(rev, LOGIN, enabled)
            })
            .unwrap();
        assert!(!store.has_reference(source));
        site.refuse(site.args(&child, json!({})));
    }
    let stale = login(&mut site, json!({"token":"old-origin"}), "");
    let old = handle(&stale["references"]["token"]);
    let rev = site.revision();
    store
        .edit_credentials(real.project, rev, |rows| rows.remove(rev, LOGIN))
        .unwrap();
    site.save(LOGIN, "/api/", None, "renewed", false);
    assert!(!store.has_reference(old));
    assert!(
        store
            .derive_reference(&real, old, fields("stale"), None, true)
            .is_err()
    );
    assert!(
        store
            .derive_reference(&real, source, fields("late"), None, true)
            .is_err()
    );
    site.refuse(site.args(&child, json!({})));
    assert_eq!(site.count, 2);
}

#[tokio::test]
async fn p24_cookie_path_host_secure_expiry_deletion_and_no_combining() {
    let mut site = fixture_site(true).await;
    let headers = concat!(
        "Set-Cookie: sid=one; Path=/api/orders; HttpOnly; Max-Age=120\r\n",
        "Set-Cookie: sid=two; Path=/api/staff; Max-Age=120\r\n",
        "Set-Cookie: old=expired; Expires=Wed, 21 Oct 2015 07:28:00 GMT\r\n",
        "Set-Cookie: del=missing; Max-Age=0\r\n",
        "Set-Cookie: cross=wrong; Domain=other.invalid\r\n",
        "Set-Cookie: secure=wrong; Secure\r\n",
        "Set-Cookie: duplicate=unsafe; Path=/; Path=/api/\r\n",
        "Set-Cookie: invalid=none; Expires=broken\r\n",
        "Set-Cookie: gone=first; Path=/api/\r\nSet-Cookie: gone=; Path=/api/\r\n",
        "Set-Cookie: sid3=third; Path=/api/orders\r\n",
        "Set-Cookie: wrongpath=unreachable; Path=/elsewhere/\r\n",
        "Set-Cookie: initial=default\r\n"
    );
    let result = login(&mut site, json!({"ok":true}), headers);
    let cookies = result["references"]["cookies"].as_array().unwrap();
    assert_eq!(cookies.len(), 4);
    for key in [
        "sid=", "one", "two", "expired", "missing", "wrong", "default", "none",
    ] {
        assert!(!result.to_string().contains(key));
    }
    let refs = cookies
        .iter()
        .map(|v| handle(&v["reference"]))
        .collect::<Vec<_>>();
    for (index, name, key, path, ok) in [
        (0, "order-cookie", "Cookie", "/api/orders", true),
        (1, "staff-cookie", "cookie", "/api/staff/", true),
        (2, "wide", "Cookie", "/api/", false),
        (3, "wrong", "Authorization", "/api/", false),
    ] {
        let input = proposal(&site, refs[index], name, key, path);
        create(&mut site, input, ok);
    }
    for (name, path, pair) in [
        ("order-cookie", "/api/orders/sub", "sid=one"),
        ("staff-cookie", "/api/staff/edit", "sid=two"),
    ] {
        let (_, wire) = site.exchange(
            json!({"url":format!("{}{path}",site.base),"credential":name}),
            Some(success()),
        );
        assert!(
            wire.lines()
                .filter_map(|s| s.strip_prefix("cookie: "))
                .collect::<Vec<_>>()
                == [pair]
        );
    }
    site.refuse(site.args("staff-cookie", json!({})));
    site.refuse(
        json!({"credential":"order-cookie","url":format!("{}/api/orders-other",site.base)}),
    );
    let deletion = "Set-Cookie: sid=gone; Path=/api/orders; Max-Age=0\r\n";
    let args = site.args(LOGIN, json!({"method":"POST"}));
    let (id, event) = site.bind(&args);
    let (tx, rx) = mpsc::sync_channel(2);
    let saved = {
        let mut area = locked(&site.scene.slot);
        let saved = std::mem::replace(&mut area.process.as_mut().unwrap().input, tx);
        assert!(area.invoke_http(&event).is_none());
        saved
    };
    let until = Instant::now() + Duration::from_secs(5);
    let mut socket = loop {
        if let Ok((socket, _)) = site.listener.accept() {
            break socket;
        }
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(3));
    };
    read_wire(&socket);
    socket
        .write_all(&answer(
            401,
            &format!("Content-Type: application/json\r\n{deletion}"),
            br#"{"token":"no-issuer"}"#,
        ))
        .unwrap();
    let (reply, _) = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let content = &reply["response"]["response"]["mcp_response"]["result"]["content"];
    assert!(
        !content.to_string().contains("[credential:") && !content.to_string().contains("no-issuer")
    );
    {
        let mut area = locked(&site.scene.slot);
        area.process.as_mut().unwrap().input = saved;
        area.stream.as_mut().unwrap().settle_fetches(&json!({"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":content}]}]}));
    }
    site.refuse(site.args("order-cookie", json!({})));
    let (_, wire) = site.exchange(
        json!({"url":format!("{}/api/staff/edit",site.base),"credential":"staff-cookie"}),
        Some(success()),
    );
    assert!(wire.contains("cookie: sid=two\r\n"));
}

#[tokio::test]
async fn p24_rejection_consumption_ambiguous_commit_and_stop() {
    use crate::storage::tests::{Fault as Cut, inject};
    let mut site = fixture_site(true).await;
    let issued = login(
        &mut site,
        json!({"token":"not-a-cookie","refresh_token":"narrow-only","access_token":"save-just-once"}),
        "",
    );
    let refs = &issued["references"];
    for (key, id, path, header) in [
        ("token", "wrong", "/api/", "Cookie"),
        ("refresh_token", "wide", "/", "Authorization"),
    ] {
        let reference = handle(&refs[key]);
        let input = proposal(&site, reference, id, header, path);
        create(&mut site, input, false);
        assert!(!site.scene.store.has_reference(reference));
    }
    let key = handle(&refs["access_token"]);
    let args = proposal(&site, key, "committed", "Authorization", "/api/");
    let event = bind(&mut site, &args);
    inject("project-credentials", Cut::DirectoryTwice, || {
        let result = locked(&site.scene.slot).invoke_http(&event).unwrap();
        assert!(
            result["isError"] == true
                && result.to_string().contains("commitVisibleCheckDurability")
        );
    });
    let rows = site
        .scene
        .store
        .credential_list(site.scene.owner.project_id)
        .unwrap();
    assert_eq!(
        rows.rows
            .iter()
            .filter(|r| r.fields.id == "committed")
            .count(),
        1
    );
    let args = proposal(&site, key, "repeated", "Authorization", "/api/");
    create(&mut site, args, false);
    assert_eq!(site.revision(), rows.revision);
    let leftover = login(&mut site, json!({"token":"discard-on-interrupt"}), "");
    let id = handle(&leftover["references"]["token"]);
    assert!(site.scene.store.has_reference(id));
    locked(&site.scene.slot).interrupt_once().unwrap();
    assert!(!site.scene.store.has_reference(id));
}

#[tokio::test]
async fn p07_source_revision_close_and_vault_shutdown_discard_unspent_values() {
    for reason in ["edit", "close", "vault", "finish"] {
        let mut site = fixture_site(true).await;
        let issued = login(&mut site, json!({"token":"transient-only"}), "");
        let id = handle(&issued["references"]["token"]);
        let store = &site.scene.store;
        assert!(store.has_reference(id));
        match reason {
            "edit" => {
                let project = site.scene.owner.project_id;
                let list = store.credential_list(project).unwrap();
                let mut fields = list.rows.last().unwrap().fields.clone();
                fields.description = "changed".into();
                store
                    .edit_credentials(project, list.revision, |r| {
                        r.edit(list.revision, LOGIN, fields, None)
                    })
                    .unwrap();
            }
            "vault" => store.close_vault(),
            "close" => locked(&site.scene.slot).suspend_flow_for_close(),
            _ => locked(&site.scene.slot)
                .stream
                .as_mut()
                .unwrap()
                .finish(TurnOutcome::Succeeded),
        }
        assert!(!store.has_reference(id), "{reason}");
    }
}

#[test]
fn p24_secure_cookie_origin_default_directory_and_lifetime() {
    use crate::storage::credentials::cookie::{Limits, now};
    let url = url::Url::parse("https://example.invalid:8443/api/login").unwrap();
    let session = Uuid::new_v4();
    let (mut limits, pair) =
        Limits::parse("sid=a=b; Secure; HttpOnly; Max-Age=60", &url, now()).unwrap();
    assert_eq!(pair, "sid=a=b");
    assert!(limits.matches(&url, session));
    for other in [
        "https://example.invalid:8443/api-other",
        "https://example.invalid/api/",
        "https://other.invalid:8443/api/",
        "http://example.invalid:8443/api/",
    ] {
        assert!(!limits.matches(&url::Url::parse(other).unwrap(), session));
    }
    limits.expires = Some(now());
    assert!(!limits.matches(&url, session));
    let (mut short, _) = Limits::parse("sid=only-this-session; Path=/api/", &url, now()).unwrap();
    short.session = Some(session);
    assert!(short.matches(&url, session));
    assert!(!short.matches(&url, Uuid::new_v4()));
    for raw in [
        "sid=x; Path=/api/../",
        "sid=x; Domain=invalid",
        "sid=x; Secure=0",
        "sid=x; Path=/; Path=/api/",
        "sid=x; Max-Age=bad",
        "__Host-sid=x; Secure; Path=/api/",
        "sid=x; Partitioned",
    ] {
        assert!(Limits::parse(raw, &url, now()).is_none());
    }
}
