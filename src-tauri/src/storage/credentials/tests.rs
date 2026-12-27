//! Pure admission rules only. No DNS, vault, project files or sockets.
use super::*;
use serde_json::json;

const ADMIN: &str = "https://example.com/admin/";
const ORDERS: &str = "https://example.com/admin/orders";
const USER: &str = "https://example.com/user/";

fn fields(id: &str, prefix: &str) -> Fields {
    Fields {
        id: id.into(),
        name: "Example".into(),
        description: "test".into(),
        url_prefix: prefix.into(),
        inject: Inject::Header,
        key: Some("Authorization".into()),
    }
}

fn text(value: &str) -> Input {
    Input::Text(value.to_owned().into())
}

fn book() -> Records {
    let mut rows = Records::empty(Uuid::new_v4());
    rows.create(rows.revision, fields("adm-in_1", ADMIN), text("raw-A"))
        .unwrap();
    rows
}

#[test]
fn p04_exact_id_and_project_only_even_when_url_is_shared() {
    let mut rows = book();
    rows.create(rows.revision, fields("user", USER), text("raw-B"))
        .unwrap();
    rows.create(rows.revision, fields("other", ADMIN), text("raw-C"))
        .unwrap();
    for (id, expected) in [("ADM-in_1", "raw-A"), ("other", "raw-C")] {
        let selection = rows.select(id, ORDERS).unwrap();
        let Input::Text(value) = &rows.current(&selection).unwrap().input else {
            panic!()
        };
        assert!(value.as_str() == expected);
        assert_eq!(book().recheck(&selection), Err(Fault::ScopeMismatch));
    }
    assert_eq!(
        rows.select("user", ORDERS).err(),
        Some(Fault::ScopeMismatch)
    );
    assert_eq!(
        rows.select("adm-in_1", USER).err(),
        Some(Fault::ScopeMismatch)
    );
    assert_eq!(rows.select("", ORDERS).err(), Some(Fault::Missing));
    rows.set_enabled(rows.revision, "other", false).unwrap();
    assert_eq!(rows.select("other", ORDERS).err(), Some(Fault::Disabled));
    let rev = rows.revision;
    assert_eq!(
        rows.create(rev, fields("OtHeR", USER), text("x")),
        Err(Fault::Duplicate)
    );
    assert_eq!(rows.revision, rev);
    let display = serde_json::to_string(&rows.list()).unwrap();
    assert!(!display.contains("raw-") && !display.contains("\"value\""));
    assert!(!display.contains(&rows.rows[0].link.identity.to_string()));
}

#[test]
fn p04_revisions_and_immutable_ids_survive_edits_but_not_recreation() {
    let mut rows = book();
    let list = rows.list();
    let selection = rows.select("adm-in_1", ORDERS).unwrap();
    let mut field = list.rows[0].fields.clone();
    field.id = "renamed".into();
    assert_eq!(
        rows.edit(list.revision, "adm-in_1", field, None),
        Err(Fault::InvalidId)
    );
    let mut field = list.rows[0].fields.clone();
    field.description = "new".into();
    rows.edit(list.revision, "adm-in_1", field.clone(), None)
        .unwrap();
    assert_ne!(list.revision, rows.revision);
    assert_ne!(list.rows[0].revision, rows.rows[0].revision);
    assert!(rows.rows[0].link == selection.link);
    assert_eq!(rows.recheck(&selection), Err(Fault::StaleRevision));
    assert_eq!(
        rows.remove(list.revision, "adm-in_1"),
        Err(Fault::StaleRevision)
    );
    let fresh = rows.select("adm-in_1", ORDERS).unwrap();
    rows.clear(rows.revision).unwrap();
    assert!(!rows.revision.is_nil());
    assert_eq!(
        rows.create(Uuid::nil(), field.clone(), text("x")),
        Err(Fault::StaleRevision)
    );
    rows.create(rows.revision, field, text("x")).unwrap();
    assert_ne!(rows.rows[0].link.identity, fresh.link.identity);
    assert_eq!(rows.recheck(&fresh), Err(Fault::StaleRevision));
}

#[test]
fn p05_normalized_origin_path_boundary_and_domain_projection() {
    let scope = Scope::prefix("HTTPS://EXAMPLE.com:443/admin/").unwrap();
    assert_eq!(scope.address(), ADMIN);
    let bare = Scope::prefix("https://example.com/admin").unwrap();
    let root = Scope::prefix("https://example.com").unwrap();
    assert!(root.includes(&bare) && bare.includes(&scope) && !scope.includes(&bare));
    assert!(bare.target(bare.address()).is_some());
    assert!(bare.target(ORDERS).is_some());
    assert!(bare.target("https://example.com/administrator").is_none());
    for target in [
        ADMIN,
        ORDERS,
        "https://EXAMPLE.com:443/admin/orders",
        "https://example.com/admin/a%20b",
    ] {
        assert!(scope.target(target).is_some());
    }
    let url = scope
        .target("https://example.com/admin/orders?id=1&next=%2Fuser#omit")
        .unwrap();
    assert_eq!(
        url.as_str(),
        "https://example.com/admin/orders?id=1&next=%2Fuser"
    );
    for target in [
        USER,
        bare.address(),
        "https://example.com/admin-other/",
        "https://example.com/Admin/",
        "https://example.com.other.invalid/admin/",
        "https://sub.example.com/admin/",
        "https://example.com:8443/admin/",
        "http://example.com/admin/",
        "https://example.com/user?x=/admin/",
    ] {
        assert!(scope.target(target).is_none(), "{target}");
    }
    let mut rows = book();
    for (prefix, domain) in [
        ("https://ExAmPlE.com:8443/", "example.com"),
        ("https://bücher.example/", "xn--bcher-kva.example"),
        ("http://localhost:8080/", "localhost"),
        ("http://127.0.0.1:3000/", "127.0.0.1"),
        ("http://[0:0:0:0:0:0:0:1]:80/", "[::1]"),
    ] {
        rows.edit(
            rows.revision,
            "adm-in_1",
            fields("adm-in_1", prefix),
            Some(text("x")),
        )
        .unwrap();
        let row = rows.list().rows.remove(0);
        assert_eq!(row.domain, domain);
        assert!(rows.select(&row.fields.id, &row.fields.url_prefix).is_ok());
    }
}

#[test]
fn p05_canonical_prefix_fits_on_reload_and_retains_path_semantics() {
    let prefix = Scope::prefix("https://bücher.example/用户/").unwrap();
    let saved = Scope::prefix(prefix.address()).unwrap();
    assert_eq!(saved.address(), prefix.address());
    assert!(
        saved
            .target("https://xn--bcher-kva.example:443/用户/me")
            .is_some()
    );
    assert!(saved.target("https://bücher.example/用户组/").is_none());
    let expanded = format!("{ADMIN}{}", "界".repeat(4096));
    assert!(expanded.len() < 32768 && Scope::prefix(&expanded).is_none());
}

#[test]
fn p05_reject_ambiguous_paths_before_url_normalization() {
    let root = Scope::prefix("https://example.com").unwrap();
    for tail in [
        "../admin",
        "./orders",
        "%2e/inside",
        "%2E%2e/user",
        ".%2e/user",
        "%252e%252e/user",
        "a%2fb",
        "%5Cuser",
        "bad\\path",
        "sub//x",
        "/double",
        "%00",
        "%0D",
        "broken%",
        "%fg",
        "%ff",
        "..;/user",
        "%3b",
        "%3Fuser",
        "%23user",
        "％2F",
        "．．/user",
        "a%20/next",
        "a\nb",
        "foo%252Fbar",
    ] {
        let target = format!("{ADMIN}{tail}");
        assert!(Scope::prefix(&target).is_none(), "{tail}");
        assert!(root.target(&target).is_none(), "{tail}");
    }
    for raw in [
        "https:example.com/admin",
        "//example.com/admin",
        "/admin",
        "https:///example.com/admin",
        "file:///admin",
        "https://@example.com/admin",
        "https://x:y@example.com/admin",
        "https://%65xample.com/",
        "https://example.com:/",
        "http://example.com:0/",
        "https://example.com:65536/",
        "https://example.com./",
        "http://127.1/",
        "http://0x7f000001/",
        "http://2130706433/",
        "http://metadata.google.internal/",
        "http://169.254.169.254/",
        "http://[::ffff:169.254.169.254]/",
        " https://example.com/",
    ] {
        assert!(Scope::prefix(raw).is_none(), "{raw}");
        assert!(root.target(raw).is_none());
    }
    for raw in [
        "https://example.com/?",
        "https://example.com/#",
        "https://example.com/a?k=1",
    ] {
        assert!(Scope::prefix(raw).is_none());
    }
}

#[test]
fn p05_derived_scope_may_only_narrow_on_the_same_authority() {
    let mut rows = book();
    let parent = rows.select("adm-in_1", ADMIN).unwrap();
    for bad in [
        USER,
        "https://example.com/admin",
        "https://example.com:444/admin/",
        "https://other.example.com/admin/",
    ] {
        assert_eq!(
            rows.derive(&parent, fields("derived", bad), text("x")),
            Err(Fault::ScopeMismatch)
        );
    }
    rows.derive(&parent, fields("derived", ADMIN), text("x"))
        .unwrap();
    let child = rows.select("derived", ORDERS).unwrap();
    assert!(rows.list().rows[1].source == Source::Automatic);
    assert_eq!(
        rows.derive(&child, fields("next", ADMIN), text("x")),
        Err(Fault::ScopeMismatch)
    );
    assert_eq!(
        rows.update_automatic(parent.revision, fields("adm-in_1", ADMIN), None),
        Err(Fault::UserOwned)
    );
    rows.update_automatic(child.revision, fields("derived", ORDERS), None)
        .unwrap();
    let changed = rows.select("derived", ORDERS).unwrap();
    assert_eq!(
        rows.update_automatic(child.revision, fields("derived", ORDERS), None),
        Err(Fault::StaleRevision)
    );
    assert_eq!(
        rows.update_automatic(changed.revision, fields("derived", ADMIN), None),
        Err(Fault::ScopeMismatch)
    );
    let mut other = fields("derived", ORDERS);
    other.key = Some("X-Other".into());
    assert_eq!(
        rows.update_automatic(changed.revision, other.clone(), None),
        Err(Fault::ScopeMismatch)
    );
    assert_eq!(
        rows.edit(rows.revision, "derived", other, None),
        Err(Fault::ReplacementRequired)
    );
    rows.edit(
        rows.revision,
        "derived",
        fields("derived", ORDERS),
        Some(text("replacement")),
    )
    .unwrap();
    assert!(rows.list().rows[1].source == Source::User);
    assert_eq!(
        rows.update_automatic(changed.revision, fields("derived", ORDERS), None),
        Err(Fault::UserOwned)
    );
}

#[test]
fn p04_parent_revocation_is_permanent_and_cosmetic_changes_are_not_revocations() {
    for operation in ["disable", "delete", "replace", "narrow"] {
        let mut rows = book();
        let parent = rows.select("adm-in_1", ORDERS).unwrap();
        rows.derive(&parent, fields("token", ORDERS), text("derived-value"))
            .unwrap();
        let child = rows.select("token", ORDERS).unwrap();
        let mut field = fields("adm-in_1", ADMIN);
        field.name = "renamed".into();
        rows.edit(rows.revision, "adm-in_1", field.clone(), None)
            .unwrap();
        assert!(rows.recheck(&child).is_ok());
        assert_eq!(rows.recheck(&parent), Err(Fault::StaleRevision));
        match operation {
            "disable" => {
                rows.set_enabled(rows.revision, "adm-in_1", false).unwrap();
                rows.set_enabled(rows.revision, "adm-in_1", true).unwrap();
            }
            "delete" => {
                rows.remove(rows.revision, "adm-in_1").unwrap();
                rows.create(rows.revision, field, text("raw-A")).unwrap();
            }
            "replace" => rows
                .edit(rows.revision, "adm-in_1", field, Some(text("x")))
                .unwrap(),
            _ => rows
                .edit(rows.revision, "adm-in_1", fields("adm-in_1", ORDERS), None)
                .unwrap(),
        }
        assert_eq!(rows.recheck(&child), Err(Fault::SourceRevoked));
        assert_eq!(
            rows.select("token", ORDERS).err(),
            Some(Fault::SourceRevoked)
        );
        assert!(
            rows.list()
                .rows
                .iter()
                .any(|r| r.fields.id == "token" && r.source_revoked)
        );
    }
}

#[test]
fn p04_entry_revision_is_independent_of_unrelated_edits_and_foreign_parents() {
    let mut rows = book();
    let parent = rows.select("adm-in_1", ADMIN).unwrap();
    rows.derive(&parent, fields("token", ADMIN), text("one"))
        .unwrap();
    let original = rows.select("token", ORDERS).unwrap();
    rows.create(rows.revision, fields("other", ADMIN), text("other"))
        .unwrap();
    let other = rows.select("other", ADMIN).unwrap();
    let list_revision = rows.revision;
    assert_eq!(
        rows.update_automatic(
            original.revision,
            fields("token", ADMIN),
            Some((&other, text("wrong")))
        ),
        Err(Fault::ScopeMismatch)
    );
    assert_eq!(rows.revision, list_revision);
    assert!(rows.recheck(&original).is_ok());
    rows.update_automatic(
        original.revision,
        fields("token", ADMIN),
        Some((&original, text("two"))),
    )
    .unwrap();
    assert_eq!(rows.recheck(&original), Err(Fault::StaleRevision));
    assert!(rows.recheck(&other).is_ok());
    assert!(rows.recheck(&parent).is_ok());
    assert_eq!(rows.clear(list_revision), Err(Fault::StaleRevision));
}

#[test]
fn p17_reject_auth_prefixes_and_caller_controlled_fields() {
    let base = serde_json::to_value(fields("demo", ADMIN)).unwrap();
    assert!(serde_json::from_value::<Fields>(base.clone()).is_ok());
    for name in [
        "prefix",
        "scheme",
        "authScheme",
        "authPrefix",
        "token_type",
        "type",
        "source",
        "domain",
        "enabled",
        "projectId",
        "revision",
        "identity",
        "parent",
        "urlPrefixes",
        "value",
    ] {
        let mut edit = base.clone();
        edit[name] = json!("unexpected");
        assert!(serde_json::from_value::<Fields>(edit).is_err(), "{name}");
    }
    for id in [
        "",
        "has spaces",
        "a/b",
        "a.b",
        "non-ascii-值",
        "foo:bar",
        &"a".repeat(65),
    ] {
        assert_eq!(fields(id, ADMIN).validate().err(), Some(Fault::InvalidId));
    }
    for bad in [
        json!({"text":"x", "prefix":"p"}),
        json!({"scheme":"p"}),
        json!({"json":"{}", "text":"x"}),
    ] {
        assert!(serde_json::from_value::<Input>(bad).is_err());
    }
    let mut draft = fields("x", ADMIN);
    draft.name = " \t".into();
    assert_eq!(draft.validate().err(), Some(Fault::InvalidLabel));
    let mut draft = fields("x", ADMIN);
    draft.description = "title\r\nmore".into();
    assert_eq!(draft.validate().err(), Some(Fault::InvalidLabel));
}

#[test]
fn p17_header_names_and_exact_values_no_scheme_inference() {
    let mut rows = book();
    let previous = rows.revision;
    for name in [
        "",
        "bad field",
        "x:y",
        "Host",
        "Connection",
        "TRANSFER-encoding",
        "Content-Length",
        "Upgrade",
        "Proxy-Authorization",
        "Proxy-Connection",
        "te",
        "trailer",
    ] {
        let mut bad = fields("item", ADMIN);
        bad.key = Some(name.into());
        assert_eq!(
            rows.create(previous, bad, text("x")),
            Err(Fault::InvalidHeader)
        );
    }
    let mut missing = fields("item", ADMIN);
    missing.key = None;
    assert_eq!(
        rows.create(previous, missing, text("x")),
        Err(Fault::InvalidHeader)
    );
    for raw in ["x\r\ny", "\tx", "\n", "abc\0", "x ", " x"] {
        assert_eq!(
            rows.create(previous, fields("item", ADMIN), text(raw)),
            Err(Fault::InvalidHeader)
        );
    }
    assert_eq!(
        rows.create(previous, fields("item", ADMIN), text("")),
        Err(Fault::InvalidValue)
    );
    let room = crate::http_tool::HEADER_LIMIT - "Authorization".len();
    assert_eq!(
        rows.create(previous, fields("item", ADMIN), text(&"x".repeat(room + 1))),
        Err(Fault::Limit)
    );
    rows.create(previous, fields("item", ADMIN), text(&"x".repeat(room)))
        .unwrap();
    let parent = rows.select("item", ORDERS).unwrap();
    rows.derive(&parent, fields("auth", ADMIN), text("bare"))
        .unwrap();
    for raw in ["Bearer already-present", "Basic  two-spaces", "bare"] {
        let parent = rows.select("item", ORDERS).unwrap();
        let selection = rows.select("auth", ADMIN).unwrap();
        rows.update_automatic(
            selection.revision,
            fields("auth", ADMIN),
            Some((&parent, text(raw))),
        )
        .unwrap();
        let Input::Text(saved) = &rows.rows[2].input else {
            panic!()
        };
        assert!(saved.as_str() == raw);
    }
}

#[test]
fn p17_object_and_text_are_distinct_and_repeated_json_names_fail_at_any_depth() {
    let mut rows = book();
    let mut body = fields("body", ADMIN);
    body.inject = Inject::Body;
    let rev = rows.revision;
    assert_eq!(
        rows.create(rev, body.clone(), text("x")),
        Err(Fault::InvalidHeader)
    );
    body.key = None;
    let mut extra = serde_json::to_value(&body).unwrap();
    extra["key"] = json!(null);
    assert!(serde_json::from_value::<Fields>(extra).is_err());
    let object = |raw: &str| Input::Json(raw.to_owned().into());
    assert_eq!(
        rows.create(rev, fields("h", ADMIN), object("{}")),
        Err(Fault::InvalidHeader)
    );
    for bad in ["[]", "true", "null", "1", "\"x\""] {
        assert_eq!(
            rows.create(rev, body.clone(), object(bad)),
            Err(Fault::InvalidBody)
        );
    }
    for bad in [
        "{}{}",
        "{",
        r#"{"x":1,"x":2}"#,
        r#"{"outer":[{"x":true,"\u0078":false}]}"#,
        r#"{"x":{"y":[],"y":{}}}"#,
    ] {
        assert!(matches!(
            rows.create(rev, body.clone(), object(bad)),
            Err(Fault::InvalidJson { line: 1, column }) if column > 0
        ));
    }
    let raw = "  {\"x\":[null,false,2,-1,3.5,{\"x\":\"value\"}]}\n";
    rows.create(rev, body.clone(), object(raw)).unwrap();
    let Input::Json(saved) = &rows.rows[1].input else {
        panic!()
    };
    assert!(saved.as_str() == raw);
    assert_eq!(
        rows.edit(
            rows.revision,
            "body",
            body.clone(),
            Some(text(&"a".repeat(65537)))
        ),
        Err(Fault::Limit)
    );
    rows.edit(rows.revision, "body", body, Some(text(raw)))
        .unwrap();
    let Input::Text(saved) = &rows.rows[1].input else {
        panic!()
    };
    assert!(saved.as_str() == raw);
}
