//! Temporary projects and a synthetic key store only.
use super::super::snapshot::tests::{item, snapshot as tools};
use super::*;
use serde_json::json;
use std::{fs, path::PathBuf};

/// Order, spacing and number format are deliberately unusual.
const CONTENT: &str = r#"{ "command": "npx",
  "env": {"Z_PASSWORD": "fixture-pass", "A": "1"}, "args": ["-y", "p"] }"#;

struct Desk {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    store: Store,
}

fn desk() -> Desk {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let store = Store::open(&root.join("data")).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    Desk {
        _tmp: tmp,
        root,
        store,
    }
}

impl Desk {
    fn project(&self, name: &str) -> Uuid {
        let path = self.root.join(name);
        fs::create_dir_all(&path).unwrap();
        self.store.register(&path).unwrap().project_id
    }
    fn base(&self, name: &str) -> PathBuf {
        self.root.join(name).join(".LLSOAI/zonecode-mcp")
    }
    fn put(&self, id: Uuid, at: &str, label: &str, replace: bool) -> Result<Revision, Fault> {
        put(
            &self.store,
            id,
            at,
            Entry {
                label,
                content: RawValue::from_string(CONTENT.into()).unwrap(),
                preset: None,
                snapshot: &tools(vec![item("q", json!({})), item("r", json!({}))]),
            },
            replace,
        )
    }
    fn fault(&self, id: Uuid) -> Option<Fault> {
        load(&self.store, id).err()
    }
}

#[test]
fn saved_text_returns_exactly_and_stays_private() {
    let d = desk();
    let id = d.project("a");
    let (empty, none) = load(&d.store, id).unwrap();
    assert!(empty.servers.is_empty() && none.is_empty());
    // Looking creates nothing.
    assert!(!d.root.join("a/.LLSOAI").exists());

    let at = d.put(id, "", "mysql", false).unwrap();
    let (config, current) = load(&d.store, id).unwrap();
    assert_eq!(current, at);
    assert_eq!(config.servers["mysql"].get(), CONTENT);
    let saved = snapshot(&d.store, id, &config, "mysql").unwrap().unwrap();
    assert_eq!(saved.tools.len(), 2);
    let base = d.base("a");
    assert_eq!(fs::read_to_string(base.join(".gitignore")).unwrap(), "*\n");
    let mut names: Vec<_> = fs::read_dir(&base)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, [".gitignore", "servers.enc", "tools"]);
    for path in [base.join("servers.enc"), base.join("tools/mysql.json")] {
        let data = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
        assert!(!data.contains("fixture-pass") && !data.contains("npx"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    // Survives a restart of the app.
    let store = d.store.restarted();
    assert_eq!(store.unlock_vault(false), "ready");
    assert_eq!(load(&store, id).unwrap().1, at);
}

#[test]
fn any_changed_byte_is_refused_and_nothing_is_overwritten() {
    let d = desk();
    let id = d.project("a");
    let at = d.put(id, "", "mysql", false).unwrap();
    let path = d.base("a").join("servers.enc");
    let good = fs::read(&path).unwrap();
    for index in 0..good.len() {
        let mut data = good.clone();
        data[index] ^= 1;
        fs::write(&path, &data).unwrap();
        let fault = d.fault(id).unwrap();
        let expected = match index {
            0..5 => vec![Fault::Damaged],
            // The format byte is 1, so a flipped bit gives 0.
            5 => vec![Fault::Damaged],
            6..22 => vec![Fault::Foreign],
            _ => vec![Fault::Damaged],
        };
        assert!(expected.contains(&fault), "{index}: {fault:?}");
    }
    for data in [&good[..0], &good[..21], &good[..good.len() - 1]] {
        fs::write(&path, data).unwrap();
        assert_eq!(d.fault(id), Some(Fault::Damaged));
    }
    // A newer format is recognised even though it cannot be checked.
    let mut newer = good.clone();
    newer[5] = 2;
    fs::write(&path, &newer).unwrap();
    assert_eq!(d.fault(id), Some(Fault::Newer));
    for at in ["", &at] {
        assert_eq!(d.put(id, at, "redis", false), Err(Fault::Newer));
        assert_eq!(remove(&d.store, id, at, "mysql"), Err(Fault::Newer));
    }
    assert_eq!(fs::read(&path).unwrap(), newer);

    // Only an explicit reset moves it aside, and never a healthy file.
    reset(&d.store, id).unwrap();
    assert_eq!(
        fs::read(d.base("a").join("servers.old.enc")).unwrap(),
        newer
    );
    assert!(load(&d.store, id).unwrap().0.servers.is_empty());
    d.put(id, "", "mysql", false).unwrap();
    assert_eq!(reset(&d.store, id), Err(Fault::Conflict));
}

#[test]
fn newer_contents_under_a_valid_key_are_kept() {
    let d = desk();
    let id = d.project("a");
    d.put(id, "", "mysql", false).unwrap();
    let path = d.base("a").join("servers.enc");
    let cipher = Cipher::new(&d.store).unwrap();
    let newer = Config {
        schema_version: SCHEMA + 1,
        ..Config::default()
    };
    fs::write(&path, cipher.seal(&newer).unwrap()).unwrap();
    assert_eq!(d.fault(id), Some(Fault::Newer));
}

#[test]
fn an_edited_snapshot_is_not_used() {
    let d = desk();
    let id = d.project("a");
    d.put(id, "", "mysql", false).unwrap();
    let (config, _) = load(&d.store, id).unwrap();
    let path = d.base("a").join("tools/mysql.json");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replace("\"q\"", "\"x\"")).unwrap();
    assert_eq!(snapshot(&d.store, id, &config, "mysql"), Ok(None));
    fs::remove_file(&path).unwrap();
    assert_eq!(snapshot(&d.store, id, &config, "mysql"), Ok(None));
    assert_eq!(
        snapshot(&d.store, id, &config, "redis"),
        Err(Fault::Missing)
    );
}

#[test]
fn workspaces_are_separate_and_follow_a_moved_folder() {
    let d = desk();
    let (a, b) = (d.project("a"), d.project("b"));
    let at = d.put(a, "", "mysql", false).unwrap();
    assert!(load(&d.store, b).unwrap().0.servers.is_empty());
    // The same label is free elsewhere, and a revision belongs to one workspace.
    assert_eq!(d.put(b, &at, "mysql", false), Err(Fault::Conflict));
    let other = d.put(b, "", "mysql", false).unwrap();
    remove(&d.store, b, &other, "mysql").unwrap();
    assert_eq!(load(&d.store, a).unwrap().1, at);

    fs::rename(d.root.join("a"), d.root.join("renamed")).unwrap();
    assert_eq!(d.fault(a), Some(Fault::Unavailable));
    let moved = d.project("renamed");
    let (config, current) = load(&d.store, moved).unwrap();
    assert_eq!((config.servers["mysql"].get(), current), (CONTENT, at));
}

#[test]
fn another_computer_or_a_locked_vault_is_named() {
    let (d, other) = (desk(), desk());
    let id = d.project("a");
    let at = d.put(id, "", "mysql", false).unwrap();
    let theirs = other.project("copy");
    fs::create_dir_all(other.base("copy")).unwrap();
    let copy = other.base("copy").join("servers.enc");
    fs::copy(d.base("a").join("servers.enc"), &copy).unwrap();
    assert_eq!(other.fault(theirs), Some(Fault::Foreign));
    assert_eq!(other.put(theirs, "", "redis", false), Err(Fault::Foreign));
    assert_eq!(
        fs::read(&copy).unwrap(),
        fs::read(d.base("a").join("servers.enc")).unwrap()
    );

    d.store.close_vault();
    assert_eq!(d.fault(id), Some(Fault::Locked));
    assert_eq!(d.put(id, &at, "redis", false), Err(Fault::Locked));
    assert_eq!(reset(&d.store, id), Err(Fault::Locked));
}

#[test]
fn stale_editors_and_bad_labels_change_nothing() {
    let d = desk();
    let id = d.project("a");
    let first = d.put(id, "", "mysql", false).unwrap();
    let second = d.put(id, &first, "redis", false).unwrap();
    for stale in ["", &first] {
        assert_eq!(d.put(id, stale, "ssh", false), Err(Fault::Conflict));
        assert_eq!(remove(&d.store, id, stale, "mysql"), Err(Fault::Conflict));
    }
    assert_eq!(d.put(id, &second, "MySQL", false), Err(Fault::Duplicate));
    assert_eq!(d.put(id, &second, "ssh", true), Err(Fault::Missing));
    for bad in ["", "a__b", "a b", "a/b", "..", "数据库", "NUL", "com1"] {
        assert_eq!(d.put(id, &second, bad, false), Err(Fault::Label), "{bad}");
    }
    assert!(valid_label(&"a".repeat(24)) && !valid_label(&"a".repeat(25)));
    assert_eq!(load(&d.store, id).unwrap().1, second);

    // Switches survive a new test, except for tools that no longer exist.
    let off = vec!["q".to_owned(), "gone".to_owned()];
    let third = set_state(&d.store, id, &second, "mysql", false, off, vec![]).unwrap();
    let fourth = d.put(id, &third, "mysql", true).unwrap();
    let (config, _) = load(&d.store, id).unwrap();
    let state = &config.state["mysql"];
    assert_eq!(
        (state.enabled, &*state.disabled),
        (false, &["q".to_owned()][..])
    );
    remove(&d.store, id, &fourth, "mysql").unwrap();
    assert!(!d.base("a").join("tools/mysql.json").exists());
    let (config, _) = load(&d.store, id).unwrap();
    assert_eq!(config.servers.keys().collect::<Vec<_>>(), ["redis"]);
}

#[cfg(unix)]
#[test]
fn links_never_lead_outside_the_workspace() {
    use std::os::unix::fs::symlink;
    let d = desk();
    let outside = d.root.join("outside");
    fs::create_dir_all(outside.join("zonecode-mcp")).unwrap();
    let id = d.project("a");
    symlink(&outside, d.root.join("a/.LLSOAI")).unwrap();
    assert_eq!(d.fault(id), Some(Fault::Unavailable));
    assert_eq!(d.put(id, "", "mysql", false), Err(Fault::Unavailable));
    assert_eq!(
        fs::read_dir(outside.join("zonecode-mcp")).unwrap().count(),
        0
    );

    let id = d.project("b");
    let at = d.put(id, "", "mysql", false).unwrap();
    let victim = outside.join("victim");
    fs::write(&victim, "keep").unwrap();
    let base = d.base("b");
    let real = fs::read(base.join("servers.enc")).unwrap();
    fs::write(outside.join("real"), &real).unwrap();
    fs::remove_file(base.join("servers.enc")).unwrap();
    symlink(outside.join("real"), base.join("servers.enc")).unwrap();
    assert_eq!(d.fault(id), Some(Fault::Unavailable));
    fs::remove_file(base.join("servers.enc")).unwrap();
    fs::write(base.join("servers.enc"), &real).unwrap();
    fs::remove_file(base.join("tools/mysql.json")).unwrap();
    symlink(&victim, base.join("tools/mysql.json")).unwrap();
    assert!(d.put(id, &at, "mysql", true).is_err());
    assert_eq!(fs::read_to_string(&victim).unwrap(), "keep");
    assert_eq!(load(&d.store, id).unwrap().1, at);
}

#[cfg(unix)]
#[test]
fn a_failed_write_keeps_the_previous_service_working() {
    use std::os::unix::fs::PermissionsExt;
    let d = desk();
    let id = d.project("a");
    let at = d.put(id, "", "mysql", false).unwrap();
    let base = d.base("a");
    let mode = |mode| fs::set_permissions(&base, fs::Permissions::from_mode(mode)).unwrap();
    // The snapshot directory stays writable, so only the final step fails.
    mode(0o500);
    let entry = Entry {
        label: "mysql",
        content: RawValue::from_string("{}".into()).unwrap(),
        preset: None,
        snapshot: &tools(vec![item("new", json!({}))]),
    };
    assert_eq!(put(&d.store, id, &at, entry, true), Err(Fault::Storage));
    assert_eq!(d.put(id, &at, "redis", false), Err(Fault::Storage));
    mode(0o700);
    let (config, current) = load(&d.store, id).unwrap();
    assert_eq!(current, at);
    assert_eq!(config.servers["mysql"].get(), CONTENT);
    let kept = snapshot(&d.store, id, &config, "mysql").unwrap().unwrap();
    assert_eq!(kept.tools.len(), 2);
    let files: Vec<_> = fs::read_dir(base.join("tools")).unwrap().collect();
    assert_eq!(files.len(), 1);
}

#[test]
fn oversized_configurations_are_refused() {
    let d = desk();
    let id = d.project("a");
    let entry = Entry {
        label: "big",
        content: RawValue::from_string(json!({"x":"x".repeat(LIMIT)}).to_string()).unwrap(),
        preset: None,
        snapshot: &tools(vec![item("q", json!({}))]),
    };
    assert_eq!(put(&d.store, id, "", entry, false), Err(Fault::Limit));
    assert!(load(&d.store, id).unwrap().0.servers.is_empty());
    assert!(!d.base("a").join("tools/big.json").exists());
}

#[test]
fn only_the_common_tools_are_limited() {
    let d = desk();
    let id = d.project("a");
    let many = |n: usize| {
        let items = (0..n).map(|i| item(&format!("t{i}"), json!({}))).collect();
        tools(items)
    };
    let save = |at: &str, label: &str, snapshot: &Snapshot, replace| {
        let entry = Entry {
            label,
            content: RawValue::from_string(CONTENT.into()).unwrap(),
            preset: None,
            snapshot,
        };
        put(&d.store, id, at, entry, replace).unwrap()
    };
    let enabled = || {
        let (config, _) = load(&d.store, id).unwrap();
        let on = |label: &str| config.state.get(label).map(|s| s.enabled);
        (on("a"), on("b"))
    };
    let first = save("", "a", &many(60), false);
    let second = save(&first, "b", &many(60), false);
    // Any number may be enabled. The model then has to search for them.
    assert_eq!(enabled(), (Some(true), Some(true)));
    let common = |label: &str| {
        let (config, _) = load(&d.store, id).unwrap();
        config.state[label].common.len()
    };
    let set = |at: &str, label: &str, marked: usize| {
        let marked = (0..marked).map(|i| format!("t{i}")).collect();
        set_state(&d.store, id, at, label, true, vec![], marked)
    };
    // 98 common ones and the two search tools are exactly the limit, over all services.
    let third = set(&second, "a", 60).unwrap();
    assert_eq!(set(&third, "b", 39), Err(Fault::Budget));
    let fourth = set(&third, "b", 38).unwrap();
    assert_eq!((common("a"), common("b")), (60, 38));
    // A new test keeps the marks of tools that still exist.
    let fifth = save(&fourth, "b", &many(20), true);
    assert_eq!((common("a"), common("b")), (60, 20));
    // Longer definitions may no longer fit. Then this service loses its marks, nothing else.
    let long = |n: usize| {
        let text = "x".repeat(40_000);
        item(
            &format!("t{n}"),
            json!({"x":{"type":"string","description":text}}),
        )
    };
    save(&fifth, "b", &tools((0..15).map(long).collect()), true);
    assert_eq!((common("a"), common("b")), (60, 0));
    assert_eq!(enabled(), (Some(true), Some(true)));
}
