//! Disposable profiles only. No system home lookup, desktop preferences or model connections.
use super::*;
use crate::runtime::environment::Region;
use system::{Preferences, Setup};

fn prefs() -> Preferences {
    serde_json::from_value(serde_json::json!({
        "schemaVersion":1, "theme":"dark", "language":"de", "size":"large",
        "uiFont":"system", "chatFont":"mono", "startup":false, "finished":true,
        "question":false, "authorization":false, "shortcuts":{"send":"Enter"}
    }))
    .unwrap()
}

#[test]
fn per_user_root_and_file_preferences_survive_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let home = folder(tmp.path(), "Test 用户")
        .unwrap()
        .canonicalize()
        .unwrap();
    let root = home.join(".zonecode");
    let store = Store::open_profile(&home).unwrap();
    assert_eq!(store.runtime_root(), root.join(".runtime"));
    assert!(store.load_preferences().unwrap().is_none());
    assert!(store.load_setup().unwrap().is_none());
    store.save_preferences(&prefs()).unwrap();
    let setup = Setup {
        region: Some(Region::China),
        finished: true,
        ..Default::default()
    };
    store.save_setup(&setup).unwrap();
    check(
        &root,
        &[
            "projects",
            "models",
            "sessions",
            "preferences.json",
            "setup.json",
        ],
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    assert!(matches!(Store::open_profile(&home), Err(Error::InUse)));
    drop(store);
    let restarted = Store::open_profile(&home).unwrap();
    assert_eq!(restarted.load_setup().unwrap(), Some(setup));
    assert!(restarted.load_preferences().unwrap() == Some(prefs()));
    assert_eq!(restarted.register(&root), Err(Error::InvalidDirectory));
    assert_eq!(restarted.register(&home), Err(Error::InvalidDirectory));
    assert_eq!(
        restarted.selected_project(&root, Some("inside")),
        Err(Error::InvalidDirectory)
    );
    assert!(!root.join("inside").exists());
    assert!(matches!(
        Store::open_profile(Path::new(".")),
        Err(Error::UnsafePath)
    ));
}

#[test]
fn last_workspace_is_scoped_to_an_open_project_and_survives_restart() {
    use system::WorkspaceLocation;
    let tmp = tempfile::tempdir().unwrap();
    let home = folder(tmp.path(), "profile").unwrap();
    let store = Store::open_profile(&home).unwrap();
    assert_eq!(store.last_workspace().unwrap(), None);
    let project = store
        .register(&folder(tmp.path(), "site").unwrap())
        .unwrap();
    let id = project.project_id;
    let target = WorkspaceLocation {
        project_id: id,
        chat_area: Area::Parallel,
    };
    store.remember_workspace(target).unwrap();
    store.save_preferences(&prefs()).unwrap();
    store.save_setup(&Setup::default()).unwrap();
    let file = store.root.join("last-workspace.json");
    let saved = fs::read(&file).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap(),
        serde_json::json!({
            "schemaVersion": 1, "target": { "projectId":id, "chatArea":"parallel" }
        })
    );
    let main = WorkspaceLocation {
        chat_area: Area::Main,
        ..target
    };
    failing("last-workspace.json", Fault::Replace, || {
        store.remember_workspace(main)
    });
    assert_eq!(fs::read(&file).unwrap(), saved);
    drop(store);
    let store = Store::open_profile(&home).unwrap();
    assert_eq!(store.last_workspace().unwrap(), Some(target));
    store.remember_workspace(main).unwrap();
    assert_eq!(store.last_workspace().unwrap(), Some(main));
    store
        .change_project(id, ProjectState::Open, &ProjectAction::Archive)
        .unwrap();
    assert_eq!(store.last_workspace().unwrap(), None);
    assert_eq!(store.remember_workspace(target), Err(Error::StaleRevision));
    fs::write(&file, br#"{"schemaVersion":99}"#).unwrap();
    assert_eq!(store.last_workspace(), Err(Error::UnsupportedVersion));
    assert_eq!(store.list_projects().unwrap().len(), 1);
    assert!(store.load_preferences().unwrap() == Some(prefs()));
}

#[test]
fn fresh_install_ignores_occupied_old_profiles_on_all_platforms() {
    for legacy in [
        "AppData/Roaming/dev.zonecode.desktop",
        "Library/Application Support/dev.zonecode.desktop",
        ".local/share/dev.zonecode.desktop",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let old = Store::open(&home.join(legacy)).unwrap();
        let site = folder(&home, "old-project").unwrap();
        let project = old.register(&site).unwrap();
        old.save_preferences(&prefs()).unwrap();
        old.save_setup(&Setup {
            finished: true,
            ..Default::default()
        })
        .unwrap();
        old.add_provider(ProviderInput {
            id: Uuid::new_v4(),
            name: "Old".into(),
            protocol: Protocol::Anthropic,
            models: vec!["old".into()],
        })
        .unwrap();
        let sentinel = folder(&old.root, ".runtime").unwrap().join("old-tool");
        fs::write(&sentinel, b"untouched").unwrap();
        // Keep the old writer lease live: even a read-only attempt to lock it would fail.
        let new = Store::open_profile(&home).unwrap();
        check(&new.root, &["projects", "models", "sessions"]);
        assert!(new.list_projects().unwrap().is_empty());
        assert!(new.provider_rows().unwrap().is_empty());
        assert!(!new.workspace_configured().unwrap());
        assert!(new.load_setup().unwrap().is_none());
        assert!(new.load_preferences().unwrap().is_none());
        assert!(!new.runtime_root().exists());
        assert_eq!(fs::read(&sentinel).unwrap(), b"untouched");
        assert_eq!(old.list_projects().unwrap(), vec![project]);
    }
}

#[test]
fn refuse_corrupt_or_newer_files_without_resetting_the_profile() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_profile(dir.path()).unwrap();
    store.save_preferences(&prefs()).unwrap();
    store
        .save_setup(&Setup {
            region: Some(Region::International),
            finished: true,
            cli: Some("old-path".into()),
            ..Default::default()
        })
        .unwrap();
    let setup = store.load_setup().unwrap().unwrap();
    assert_eq!(setup.region, Some(Region::International));
    assert!(setup.finished && setup.cli.is_none());
    let path = store.root.join("preferences.json");
    let original = fs::read(&path).unwrap();
    let mut edited = prefs();
    edited.theme = "light".into();
    failing("preferences.json", Fault::Replace, || {
        store.save_preferences(&edited)
    });
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, br#"{"schemaVersion":99}"#).unwrap();
    assert_eq!(
        store.save_preferences(&edited),
        Err(Error::UnsupportedVersion)
    );
    assert_eq!(fs::read(&path).unwrap(), br#"{"schemaVersion":99}"#);
    let path = store.root.join("setup.json");
    fs::write(&path, b"invalid").unwrap();
    assert_eq!(store.save_setup(&setup), Err(Error::InvalidData));
    assert_eq!(fs::read(path).unwrap(), b"invalid");
}

/// The user's choice about each connection survives a restart. A damaged file never turns into a connection by itself.
#[test]
fn ended_connections_stay_ended_until_the_user_resumes_them() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_profile(dir.path()).unwrap();
    let file = store.root.join("remote-office.json");
    store.pause_office("a", false).unwrap();
    assert!(!store.office_paused("a").unwrap() && !file.exists());
    store.pause_office("a", true).unwrap();
    assert!(store.office_paused("a").unwrap() && !store.office_paused("b").unwrap());
    failing("remote-office.json", Fault::Replace, || {
        store.pause_office("a", false)
    });
    drop(store);
    let store = Store::open_profile(dir.path()).unwrap();
    assert!(store.office_paused("a").unwrap());
    store.pause_office("a", false).unwrap();
    assert!(!store.office_paused("a").unwrap());
    // The file does not grow with every account that was ever used here.
    for n in 0..70 {
        store.pause_office(&format!("n{n}"), true).unwrap();
    }
    for (n, kept) in [(5, false), (6, true), (69, true)] {
        assert_eq!(store.office_paused(&format!("n{n}")), Ok(kept), "{n}");
    }
    // Looking at a damaged file changes nothing. Either choice of the user replaces it.
    for pause in [false, true] {
        fs::write(&file, b"invalid").unwrap();
        assert_eq!(store.office_paused("a"), Err(Error::InvalidData));
        assert_eq!(fs::read(&file).unwrap(), b"invalid");
        store.pause_office("a", pause).unwrap();
        assert_eq!(store.office_paused("a"), Ok(pause));
    }
    fs::write(&file, br#"{"schemaVersion":99}"#).unwrap();
    for pause in [false, true] {
        let refused = store.pause_office("a", pause);
        assert_eq!(refused, Err(Error::UnsupportedVersion));
    }
    assert_eq!(fs::read(&file).unwrap(), br#"{"schemaVersion":99}"#);
}

#[cfg(unix)]
#[test]
fn profile_symlink_is_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let home = folder(tmp.path(), "home").unwrap();
    let other = folder(tmp.path(), "unrelated").unwrap();
    std::os::unix::fs::symlink(&other, home.join(".zonecode")).unwrap();
    assert!(matches!(Store::open_profile(&home), Err(Error::UnsafePath)));
    check(&other, &[]);
}
