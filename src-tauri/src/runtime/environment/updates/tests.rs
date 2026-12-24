//! No user profile, system installation, external provider or real vault is used.
use super::*;
use serde_json::json;

#[test]
fn stable_versions_only_and_bundled_npx() {
    let index = json!([
        {"version":"v22.22.1","npm":"10.9.4","lts":"Jod"},
        {"version":"v24.9.0","npm":"11.0.1","lts":"Krypton"},
        {"version":"v22.24.1-beta.2","npm":"10.9.9","lts":"Jod"},
        {"version":"v22.24.0","npm":"10.9.9","lts":"Jod"},
        {"version":"v22.25.0","npm":"10.9.10","lts":false}
    ]);
    assert_eq!(
        node_release(&index).unwrap(),
        (Version::new(22, 24, 0), Version::new(10, 9, 9))
    );
    for bad in ["22.1", "2.1.145+build", "2.1.0-beta", "../../file"] {
        assert!(stable(bad).is_err());
    }
    assert!(node_release(&json!([])).is_err());
}

#[test]
fn prompt_lists_newer_components_and_rejects_downgrades() {
    let next = ["2.1.352", "22.22.0", "10.9.9"].map(String::from);
    assert_eq!(
        newer(["2.1.141", "22.22.0", "10.9.4"], &next),
        Ok([true, false, true])
    );
    assert_eq!(
        newer(["2.1.141", "22.24.0", "10.9.4"], &next),
        Err(Issue::Stale)
    );
    assert!(newer(["bad", "22.22.0", "10.9.4"], &next).is_err());
}

#[test]
fn registry_signature_is_bound_to_package_version_and_digest() {
    let mut doc = json!({"name":"npm","version":"10.9.9","dist":{
        "integrity":"sha512-1g+6jLQvaIuB4zwvHL7yrXuXcWZwDsCtBX8bbWDqbvJSSr9nPiDDWTHNgwXR27iIcTTW7v3A57hDW9RYv2W4Yg==",
        "signatures":[{"keyid":KEY_ID,"sig":"MEQCIAkNGPKXdJSQnwBpZLRldiWMXoXdADpLkfYWbjWYYmEfAiBY4cDwHC90Oxmy4HHsQTaolUascSkQMv1e1ACLCJ0mBA=="}]}});
    assert_eq!(npm_digest(&doc, "npm", "10.9.9").unwrap().len(), 64);
    assert!(npm_digest(&doc, "other", "10.9.9").is_err());
    doc["version"] = json!("10.9.10");
    assert!(npm_digest(&doc, "npm", "10.9.10").is_err());
    doc["version"] = json!("10.9.9");
    doc["dist"]["integrity"] = json!(format!("sha512-{}", STANDARD.encode([0u8; 64])));
    assert!(npm_digest(&doc, "npm", "10.9.9").is_err());
}

#[test]
fn fresh_profile_ignores_legacy_pointer_without_granting_a_launch() {
    let tmp = tempfile::tempdir().unwrap();
    let store = crate::storage::Store::open(&tmp.path().join("data")).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    let root = store.runtime_root();
    fs::create_dir(&root).unwrap();
    let legacy = root.join("active-tools.json");
    fs::write(&legacy, b"unused legacy pointer").unwrap();
    let plan = Inspection::discover(&store, &[]).unwrap();
    assert!(plan.program.is_none() && plan.tools.iter().all(|t| !t.ready));
    assert_eq!(fs::read(legacy).unwrap(), b"unused legacy pointer");
}

#[test]
fn forged_pointer_is_not_a_launch_grant() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    let id = Uuid::new_v4();
    let dir = store.runtime_root().join(format!("set-{id}"));
    fs::create_dir_all(&dir).unwrap();
    store.save_runtime_seal(None, id, &[1; 32]).unwrap();
    fs::write(dir.join(RECEIPT), b"{}").unwrap();
    assert!(!Inspection::present(&store, &[]));
    // Nothing is launched, but every component is offered for download again.
    let plan = Inspection::discover(&store, &[]).unwrap();
    assert!(plan.program.is_none() && plan.tools.iter().all(|t| !t.installed));
    assert_eq!(
        plan.install_missing(&store, &[], Uuid::new_v4(), &|| false, &|_| {})
            .unwrap_err(),
        Issue::Stale
    );
}

/// Real private directories and hashes, synthetic contents. No subprocess or network.
#[test]
fn vault_selects_only_the_committed_set_and_rechecks_every_file() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    let root = store.runtime_root();
    fs::create_dir(&root).unwrap();
    assert!(matches!(active(&store), Err(Issue::Storage)));
    assert_eq!(store.unlock_vault(false), "ready");
    let stage = |previous| {
        let dir = tempfile::tempdir_in(&root).unwrap();
        let p = paths(dir.path());
        fs::create_dir_all(p.npx.parent().unwrap()).unwrap();
        for binary in [p.cli, p.node] {
            fs::write(&binary, b"test binary").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(binary, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        fs::write(&p.npx, b"test entry").unwrap();
        fs::write(p.npx.with_file_name("dep.js"), b"dependency").unwrap();
        let record = Receipt {
            schema: 1,
            id: Uuid::new_v4(),
            entries: fingerprints(dir.path())
                .unwrap()
                .map(|(bytes, files, digest)| Entry {
                    version: "1.2.3".into(),
                    digest,
                    bytes,
                    files,
                }),
        };
        commit_set(&store, previous, dir, &record)
    };
    let first = stage(None).unwrap();
    assert_eq!(
        active(&store).unwrap().unwrap().program,
        paths(&first).with_cli("1.2.3")
    );
    let first_id = store.runtime_seal().unwrap().unwrap().0;
    let current = stage(Some(first_id)).unwrap();
    assert!(stage(Some(first_id)).is_err());
    assert_eq!(
        active(&store).unwrap().unwrap().program,
        paths(&current).with_cli("1.2.3")
    );
    assert!(!root.join("active-tools.json").exists());
    assert!(Inspection::present(&store, &[]));
    let p = paths(&current);
    for path in [
        p.cli,
        p.node,
        p.npx.with_file_name("dep.js"),
        current.join(RECEIPT),
    ] {
        let original = fs::read(&path).unwrap();
        let mut edited = original.clone();
        edited[0] ^= 1;
        fs::write(&path, edited).unwrap();
        assert!(matches!(active(&store), Err(Issue::Integrity)));
        assert!(!Inspection::present(&store, &[]));
        fs::write(&path, original).unwrap();
        assert!(Inspection::present(&store, &[]));
    }
    fs::copy(first.join(RECEIPT), current.join(RECEIPT)).unwrap();
    assert!(matches!(active(&store), Err(Issue::Integrity)));
    fs::remove_file(current.join(RECEIPT)).unwrap();
    assert!(matches!(active(&store), Err(Issue::Integrity)));
    assert_eq!(store.unlock_vault(false), "ready");
    store.close_vault();
    assert!(matches!(active(&store), Err(Issue::Storage)));
}

#[test]
#[ignore = "reads public version metadata from both registries; downloads no artifacts"]
fn live_version_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    for region in [Region::China, Region::International] {
        let found = available_updates(&store, region).unwrap();
        println!("{region:?}: {found:?}");
        assert!(found.iter().any(Option::is_some));
    }
    assert!(!store.runtime_root().exists());
}

#[test]
#[ignore = "requires isolated pinned archives; downloads official public releases into a temporary store"]
fn live_private_update() {
    let tmp = tempfile::tempdir().unwrap();
    let store = crate::storage::Store::open(&tmp.path().join("data")).unwrap();
    let base = super::super::stage_fixture(&store).unwrap();
    let root = store.runtime_root();
    let region = if std::env::var_os("ZONECODE_TEST_CN").is_some() {
        Region::China
    } else {
        Region::International
    };
    let (next, updated) = update_tools(&store, &[], region, &|e| match e {
        UpdateProgress::Checking => println!("checking {region:?}"),
        UpdateProgress::Downloading {
            component,
            received,
        } if received < 2 * MB => println!("downloading {component:?}"),
        UpdateProgress::Verifying => println!("verifying"),
        _ => {}
    })
    .unwrap();
    let versions = |p: &Inspection| p.tools.each_ref().map(|t| t.package.version.clone());
    println!("verified {:?} -> {:?}", versions(&base), versions(&next));
    assert!(updated && next.program.is_some());
    assert!(base.program.unwrap().cli.is_file());
    let (unchanged, changed) = update_tools(&store, &[], region, &|e| {
        assert!(matches!(e, UpdateProgress::Checking))
    })
    .unwrap();
    assert!(!changed);
    assert_eq!(versions(&unchanged), versions(&next));
    assert!(Inspection::present(&store, &[]));
    let blocked = publish(
        &store,
        store.runtime_seal().unwrap().map(|(id, _)| id),
        tempfile::tempdir_in(&root).unwrap(),
        versions(&next),
        region,
    );
    assert!(blocked.is_err());
    assert_eq!(
        Inspection::discover(&store, &[]).unwrap().program,
        next.program
    );
    let program = next.program.unwrap();
    fs::write(
        program.npx.parent().unwrap().join("npm-cli.js"),
        b"tampered",
    )
    .unwrap();
    assert!(!Inspection::present(&store, &[]));
}
