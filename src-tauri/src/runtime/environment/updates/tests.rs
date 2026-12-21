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
fn forged_pointer_is_not_a_launch_grant() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join(POINTER), b"{}").unwrap();
    assert!(!Inspection::present(&root, &[]));
    assert_eq!(
        Inspection::discover(&root, &[]).unwrap_err(),
        Issue::Integrity
    );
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
    let (next, updated) = update_tools(&root, &[], region, &|e| match e {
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
    let (unchanged, changed) = update_tools(&root, &[], region, &|e| {
        assert!(matches!(e, UpdateProgress::Checking))
    })
    .unwrap();
    assert!(!changed);
    assert_eq!(versions(&unchanged), versions(&next));
    assert!(Inspection::present(&root, &[]));
    assert_eq!(
        super::super::tool_node(&root, &[], &[semver::VersionReq::STAR]).unwrap(),
        next.program.as_ref().unwrap().node
    );
    let blocked = publish(
        &root,
        tempfile::tempdir_in(&root).unwrap(),
        versions(&next),
        region,
    );
    assert!(blocked.is_err());
    assert_eq!(
        Inspection::discover(&root, &[]).unwrap().program,
        next.program
    );
    let program = next.program.unwrap();
    fs::write(
        program.npx.parent().unwrap().join("npm-cli.js"),
        b"tampered",
    )
    .unwrap();
    assert!(!Inspection::present(&root, &[]));
}
