//! Model upgrade fixtures live outside the app root, like the user's chosen backup file.
use super::*;
use crate::storage::{
    Area,
    tests::{Fault, failing},
};
use serde_json::{Value, json};
const LEGACY: &[u8] = include_bytes!("../../../../tests/fixtures/config-v0.zcbackup");

fn fixture() -> (tempfile::TempDir, Store, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let path = tmp.path().join("legacy.zcbackup");
    fs::write(&path, LEGACY).unwrap();
    (tmp, store, path)
}
fn pair(store: &Store) -> [Vec<u8>; 2] {
    ["providers.json", "models.json"]
        .map(|name| fs::read(store.root.join("models").join(name)).unwrap())
}
fn restore(store: &Store, path: &Path) -> Result<Vec<ProviderRow>> {
    let plan = store.preview_restore(path)?;
    let token = plan.token;
    store.restore_config(plan, token)
}

#[test]
fn migrate_and_restore_keep_original_files_and_vault_binding() {
    let (tmp, store, path) = fixture();
    let source = tmp.path().join("source");
    fs::create_dir(&source).unwrap();
    let project = store.register(&source).unwrap();
    let extension = tmp.path().join("extension.zcbackup");
    fs::write(&extension, b"extension settings").unwrap();
    fs::write(source.join("app.ts"), b"source").unwrap();
    assert!(store.backup_config(&extension).is_err());
    assert!(
        store
            .backup_config(&source.join("config.zcbackup"))
            .is_err()
    );
    let before = pair(&store);
    let plan = store.preview_restore(&path).unwrap();
    assert_eq!(plan.source_version, 0);
    assert_eq!(pair(&store), before);
    let token = plan.token;
    let data = store.restore_config(plan, token).unwrap();
    assert_eq!(data.len(), 1);
    assert_eq!(data[0].default_model.as_deref(), Some("legacy-model"));
    let id = data[0].id;
    let mut metadata = store.catalog().unwrap();
    // Only an opaque reference; no credential is created in the real vault.
    store.require_vault().unwrap();
    let binding = CredentialRef::new(&store, id).unwrap();
    store
        .vault_save(
            binding.bind(metadata.providers[0].scope()).unwrap(),
            b"isolated-fixture",
        )
        .unwrap();
    metadata.providers[0].credential_ref = Some(binding);
    publish(&store.dir("models").unwrap(), metadata).unwrap();
    let backup = tmp.path().join("config.zcbackup");
    store.backup_config(&backup).unwrap();
    let raw = fs::read_to_string(&backup).unwrap();
    for excluded in [
        "credentialRef",
        "entryId",
        "apiKey",
        "queue",
        "sessions",
        "app.ts",
        "extension settings",
    ] {
        assert!(!raw.contains(excluded));
    }
    assert_eq!(
        serde_json::from_str::<Value>(&raw).unwrap()["schemaVersion"],
        1
    );
    let (revision, mut live) = load(&store.dir("models").unwrap()).unwrap();
    live.providers[0].name = "New name".into();
    publish(&store.dir("models").unwrap(), live).unwrap();
    let current = store.provider_rows().unwrap();
    assert_ne!(revision, current[0].revision);
    let restored = restore(&store, &backup).unwrap();
    assert_eq!(restored[0].name, "Local sample");
    assert!(restored[0].has_key);
    assert_eq!(
        json!(store.catalog().unwrap().providers[0].credential_ref),
        json!(binding)
    );
    let previous = fs::read_dir(store.config_backups().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|f| fs::read_to_string(f).unwrap().contains("New name"))
        .unwrap();
    assert_eq!(restore(&store, &previous).unwrap()[0].name, "New name");
    assert_eq!(fs::read(&path).unwrap(), LEGACY);
    assert_eq!(fs::read_to_string(&backup).unwrap(), raw);
    assert_eq!(fs::read(&extension).unwrap(), b"extension settings");
    assert_eq!(fs::read(source.join("app.ts")).unwrap(), b"source");
    assert!(
        store
            .session(project.project_id, Area::Main)
            .unwrap()
            .queue()
            .unwrap()
            .items
            .is_empty()
    );
    println!(
        "v0 -> v1 -> saved settings -> pre-restore copy; source, extension and credential binding preserved"
    );
}

#[test]
fn workspace_default_round_trip_and_stale_preview() {
    let (tmp, store, path) = fixture();
    restore(&store, &path).unwrap();
    let saved = store.workspace_defaults().unwrap();
    store.save_workspace_defaults(&saved).unwrap();
    let dir = store.dir("models").unwrap();
    let (_, mut data) = load(&dir).unwrap();
    let id = data.providers[0].id;
    data.models.push(Model {
        id: Uuid::new_v4(),
        provider_id: id,
        model_id: "next".into(),
        disabled: false,
        settings: Default::default(),
        enabled: true,
    });
    publish(&dir, data).unwrap();
    let mut next = store.workspace_defaults().unwrap();
    next.choices.normal = Some(ModelKey {
        provider_id: id,
        model_id: "next".into(),
    });
    store.save_workspace_defaults(&next).unwrap();
    let backup = tmp.path().join("workspace.zcbackup");
    store.backup_config(&backup).unwrap();
    let stale = store.preview_restore(&backup).unwrap();
    let token = stale.token;
    let mut original = store.workspace_defaults().unwrap();
    original.choices.normal = Some(ModelKey {
        provider_id: id,
        model_id: "legacy-model".into(),
    });
    store.save_workspace_defaults(&original).unwrap();
    assert!(matches!(
        store.restore_config(stale, token),
        Err(Error::StaleRevision)
    ));
    failing("workspace.json", Fault::Replace, || {
        restore(&store, &backup)
    });
    assert_eq!(store.workspace_defaults().unwrap().choices, saved.choices);
    assert_eq!(
        restore(&store, &backup).unwrap()[0]
            .default_model
            .as_deref(),
        Some("next")
    );
    assert_eq!(
        store
            .workspace_defaults()
            .unwrap()
            .choices
            .normal
            .unwrap()
            .model_id,
        "next"
    );
}

#[test]
fn interrupted_migration_keeps_pair_and_is_retryable() {
    let (tmp, store, path) = fixture();
    let original = pair(&store);
    assert_eq!(
        failing("backups", Fault::Full, || restore(&store, &path)),
        Error::StorageFull
    );
    assert_eq!(pair(&store), original);
    assert_eq!(
        failing("models.json", Fault::Replace, || restore(&store, &path)),
        Error::Io
    );
    assert_eq!(pair(&store), original);
    assert_eq!(
        fs::read_dir(store.config_backups().unwrap())
            .unwrap()
            .count(),
        1
    );
    assert_eq!(fs::read(&path).unwrap(), LEGACY);
    drop(store);
    let reopened = Store::open(&tmp.path().join("data")).unwrap();
    assert!(reopened.catalog().unwrap().providers.is_empty());
    assert_eq!(restore(&reopened, &path).unwrap()[0].name, "Local sample");
    assert_eq!(fs::read(path).unwrap(), LEGACY);
    println!(
        "backup full and second move failure: live pair byte-identical; cold retry successful"
    );
}

#[test]
fn future_format_and_conflicting_identities_fail_closed() {
    let (_tmp, store, path) = fixture();
    restore(&store, &path).unwrap();
    let old = pair(&store);
    let legacy: Value = serde_json::from_slice(LEGACY).unwrap();
    for (field, value) in [
        ("schemaVersion", json!(99)),
        ("queue", json!({"items":["replay"]})),
        ("format", json!("other")),
        ("apiKey", json!("test-only")),
    ] {
        let mut v = legacy.clone();
        v[field] = value;
        fs::write(&path, v.to_string()).unwrap();
        assert!(store.preview_restore(&path).is_err());
    }
    for url in [
        "https://other.invalid/v1",
        "https://fixture.invalid/v1?token=test",
        "https://example:fixture@fixture.invalid/v1",
    ] {
        let mut v = legacy.clone();
        v["providers"][0]["baseUrl"] = json!(url);
        fs::write(&path, v.to_string()).unwrap();
        assert!(store.preview_restore(&path).is_err());
    }
    assert_eq!(pair(&store), old);
    fs::write(&path, LEGACY).unwrap();
    for (i, name) in ["providers.json", "models.json"].iter().enumerate() {
        let plan = store.preview_restore(&path).unwrap();
        let token = plan.token;
        let target = store.root.join("models").join(name);
        let future = br#"{"schemaVersion":9,"futureOnly":"keep"}"#;
        fs::write(&target, future).unwrap();
        assert!(matches!(
            store.restore_config(plan, token),
            Err(Error::UnsupportedVersion)
        ));
        assert_eq!(fs::read(&target).unwrap(), future);
        fs::write(&target, &old[i]).unwrap();
    }
    let stale = store.preview_restore(&path).unwrap();
    let token = stale.token;
    store
        .add_provider(ProviderInput {
            id: Uuid::new_v4(),
            name: "Added".into(),
            protocol: Protocol::Anthropic,
            models: vec!["new".into()],
        })
        .unwrap();
    let current = pair(&store);
    assert!(matches!(
        store.restore_config(stale, token),
        Err(Error::StaleRevision)
    ));
    assert_eq!(pair(&store), current);
    println!(
        "future backup, unknown fields, endpoint rebinding, future live schemas and stale preview rejected"
    );
}
