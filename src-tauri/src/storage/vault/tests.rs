//! No production keychain, network, or customer profiles. Count every backend decision.
use super::*;
use crate::storage::{
    Protocol, ProviderEdit,
    images::{Auth, Config, Edit, KeyAction, Source},
    tests::{Fault, failing},
};
use backend::Memory;
use serde_json::json;
use std::{fs, sync::atomic::Ordering::SeqCst, thread};

mod wait;

fn open(path: &Path, backend: &Arc<Memory>) -> Store {
    let mut store = Store::open(path).unwrap();
    store.vault = Arc::new(Vault::new(backend.clone()));
    store
}
fn edit(id: Uuid, revision: Option<Uuid>) -> ProviderEdit {
    ProviderEdit {
        id,
        name: format!("Test {id}"),
        protocol: Protocol::Anthropic,
        models: vec!["fixture".into()],
        base_url: Some("https://example.invalid/v1".into()),
        enabled: Some(true),
        revision,
    }
}
fn image() -> Edit {
    Edit {
        expected_revision: Uuid::nil(),
        catalog_revision: None,
        key_action: KeyAction::Replace,
        config: Config {
            enabled: true,
            source: Source::Custom,
            model_id: "example".into(),
            base_url: "https://images.invalid/v1".into(),
            auth_mode: Auth::Bearer,
            ..Default::default()
        },
    }
}
fn parallel(s: &Store, expected: &'static str) {
    let barrier = std::sync::Barrier::new(32);
    thread::scope(|scope| {
        for _ in 0..32 {
            let store = s.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                assert_eq!(store.unlock_vault(false), expected)
            });
        }
    });
}
#[test]
fn shared_unlock_denial_retry_and_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let backend = Arc::new(Memory::default());
    let store = open(&root, &backend);
    parallel(&store, "ready");
    assert_eq!(backend.creates.load(SeqCst), 1);
    let ids = [(); 4].map(|_| Uuid::new_v4());
    for id in ids {
        store
            .write_provider(
                edit(id, None),
                true,
                Some(Zeroizing::new(id.simple().to_string())),
            )
            .unwrap();
    }
    let key = Uuid::new_v4().simple().to_string();
    let view = store
        .edit_images(image(), Some(Some(Zeroizing::new(key.clone()))))
        .unwrap();
    let backup = tmp.path().join("copy.zcbackup");
    store.backup_config(&backup).unwrap();
    for f in [
        root.join(VAULT),
        root.join(META),
        root.join("models/image-tools.json"),
        root.join("models/providers.json"),
        backup,
    ] {
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        let bytes = fs::read(f).unwrap();
        let secrets = [key.as_bytes(), ids[0].simple().to_string().as_bytes()].map(|s| s.to_vec());
        for secret in secrets {
            for v in [STANDARD.encode(&secret).into_bytes(), secret] {
                assert!(!bytes.windows(v.len()).any(|w| w == v))
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for file in [VAULT, META] {
            assert_eq!(
                fs::metadata(root.join(file)).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    store.close_vault();
    assert!(store.image_connection(view.revision, None).is_err());
    drop(store);
    let store = open(&root, &backend);
    backend.reads.store(0, SeqCst);
    parallel(&store, "ready");
    for p in store.catalog().unwrap().providers {
        assert!(
            store.provider_key(&p).unwrap().unwrap().as_slice()
                == p.id.simple().to_string().as_bytes()
        );
    }
    assert!(
        store
            .image_connection(view.revision, None)
            .unwrap()
            .key
            .unwrap()
            .as_slice()
            == key.as_bytes()
    );
    let rev = store.provider_rows().unwrap()[0].revision;
    store
        .write_provider(
            edit(ids[0], Some(rev)),
            false,
            Some(Zeroizing::new("rotated".into())),
        )
        .unwrap();
    assert_eq!(backend.reads.load(SeqCst), 1);
    assert_eq!(backend.creates.load(SeqCst), 1);
    drop(store);
    let store = open(&root, &backend);
    backend.denied.store(true, SeqCst);
    backend.reads.store(0, SeqCst);
    parallel(&store, "locked");
    let p = store.catalog().unwrap().providers.remove(0);
    assert!(store.provider_key(&p).is_err());
    assert!(store.image_connection(view.revision, None).is_err());
    assert_eq!(backend.reads.load(SeqCst), 1);
    backend.denied.store(false, SeqCst);
    assert_eq!(store.unlock_vault(false), "locked");
    assert_eq!(store.unlock_vault(true), "ready");
    assert_eq!(backend.reads.load(SeqCst), 2);
    assert!(store.provider_key(&p).unwrap().unwrap().as_slice() == b"rotated");
}
#[test]
fn runtime_selection_uses_the_same_cold_read_and_survives_reconciliation() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let backend = Arc::new(Memory::default());
    let store = open(&root, &backend);
    let provider = Uuid::new_v4();
    store
        .write_provider(
            edit(provider, None),
            true,
            Some(Zeroizing::new("key".into())),
        )
        .unwrap();
    let [first, second, late] = [(); 3].map(|_| Uuid::new_v4());
    assert_eq!(store.runtime_seal().unwrap(), None);
    store.save_runtime_seal(None, first, &[1; 32]).unwrap();
    assert_eq!(
        failing(VAULT, Fault::Full, || store.save_runtime_seal(
            Some(first),
            second,
            &[2; 32]
        )),
        Error::StorageFull
    );
    assert_eq!(store.runtime_seal().unwrap(), Some((first, [1; 32])));
    store
        .save_runtime_seal(Some(first), second, &[2; 32])
        .unwrap();
    assert_eq!(
        store.save_runtime_seal(Some(first), late, &[3; 32]),
        Err(Error::StaleRevision)
    );
    let bytes = fs::read(root.join(VAULT)).unwrap();
    assert!(!bytes.windows(32).any(|w| w == [2; 32]));
    assert!(!bytes.windows(16).any(|w| w == first.as_bytes()));
    store.close_vault();
    assert!(store.runtime_seal().is_err());
    drop(store);
    let store = open(&root, &backend);
    backend.reads.store(0, SeqCst);
    parallel(&store, "ready");
    for _ in 0..3 {
        assert_eq!(
            store.clone().runtime_seal().unwrap(),
            Some((second, [2; 32]))
        );
        let p = store.catalog().unwrap().providers.remove(0);
        assert_eq!(store.provider_key(&p).unwrap().unwrap().as_slice(), b"key");
    }
    assert_eq!(backend.reads.load(SeqCst), 1);
    assert_eq!(backend.creates.load(SeqCst), 1);
    assert_eq!(fs::read(root.join(VAULT)).unwrap(), bytes);
    drop(store);
    let store = open(&root, &backend);
    backend.denied.store(true, SeqCst);
    assert_eq!(store.unlock_vault(false), "locked");
    assert!(store.runtime_seal().is_err());
    assert!(
        store
            .save_runtime_seal(Some(second), late, &[3; 32])
            .is_err()
    );
    assert_eq!(backend.reads.load(SeqCst), 2);
    assert_eq!(fs::read(root.join(VAULT)).unwrap(), bytes);
}

#[test]
fn legacy_is_never_anonymous_or_imported() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let backend = Arc::new(Memory::default());
    let store = open(&root, &backend);
    let id = Uuid::new_v4();
    store.write_provider(edit(id, None), true, None).unwrap();
    let path = root.join("models/providers.json");
    let mut catalog: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    catalog["providers"][0]["credentialRef"] = json!({"providerId":id,"entryId":Uuid::new_v4()});
    fs::write(&path, catalog.to_string()).unwrap();
    let mut e = image();
    e.config.auth_mode = Auth::None;
    e.key_action = KeyAction::Keep;
    let view = store.edit_images(e, Some(None)).unwrap();
    let path = root.join("models/image-tools.json");
    let mut config: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["credential"] =
        json!({"providerId":crate::storage::images::IMAGE_OWNER,"entryId":Uuid::new_v4()});
    config["config"]["authMode"] = json!("bearer");
    fs::write(&path, config.to_string()).unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    let row = store.provider_rows().unwrap().remove(0);
    assert!(!row.has_key && row.needs_key);
    assert!(
        store
            .provider_key(&store.catalog().unwrap().providers[0])
            .is_err()
    );
    assert!(store.image_config().unwrap().needs_key);
    assert!(store.image_connection(view.revision, None).is_err());
    let before = backend.reads.load(SeqCst);
    let row = store
        .write_provider(edit(id, Some(row.revision)), false, None)
        .unwrap()
        .remove(0);
    assert!(row.needs_key);
    let row = store
        .write_provider(
            edit(id, Some(row.revision)),
            false,
            Some(Zeroizing::new("replacement".into())),
        )
        .unwrap()
        .remove(0);
    assert!(!row.needs_key && row.has_key);
    assert!(store.image_config().unwrap().needs_key);
    let mut e = image();
    e.expected_revision = view.revision;
    let v = store
        .edit_images(e, Some(Some(Zeroizing::new("image-only".into()))))
        .unwrap();
    assert!(v.has_api_key && !v.needs_key);
    assert_eq!(backend.reads.load(SeqCst), before);
}
#[test]
fn corrupted_missing_or_wrong_owner_never_resets() {
    for case in 0..7 {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("data");
        let backend = Arc::new(Memory::default());
        let store = open(&root, &backend);
        store
            .write_provider(
                edit(Uuid::new_v4(), None),
                true,
                Some(Zeroizing::new("only-fixture".into())),
            )
            .unwrap();
        drop(store);
        let path = root.join(VAULT);
        let mut bytes = fs::read(&path).unwrap();
        match case {
            0 => {
                backend.keys.lock().unwrap().clear();
            }
            1 => {
                bytes[7] = 2;
                fs::write(&path, &bytes).unwrap();
            }
            2 => {
                bytes[45] ^= 1;
                fs::write(&path, &bytes).unwrap();
            }
            3 => {
                fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
            }
            4 => {
                fs::remove_file(&path).unwrap();
            }
            5 => {
                fs::remove_file(root.join(META)).unwrap();
            }
            _ => {
                let p = root.join("models/providers.json");
                let s = fs::read_to_string(&p).unwrap();
                fs::write(p, s.replace("example.invalid", "other.invalid")).unwrap();
            }
        }
        let original = fs::read(&path).ok();
        let store = open(&root, &backend);
        assert_eq!(store.unlock_vault(false), "recoveryRequired");
        assert_eq!(store.unlock_vault(true), "recoveryRequired");
        assert_eq!(fs::read(&path).ok(), original);
        assert_eq!(backend.creates.load(SeqCst), 1);
    }
}
#[test]
fn interrupted_initialization_and_failed_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let backend = Arc::new(Memory::default());
    let store = open(&root, &backend);
    assert_eq!(
        failing(VAULT, Fault::Full, || store.start_vault()),
        Error::StorageFull
    );
    drop(store);
    let store = open(&root, &backend);
    let id = Uuid::new_v4();
    let rows = store
        .write_provider(edit(id, None), true, Some(Zeroizing::new("first".into())))
        .unwrap();
    assert_eq!(backend.creates.load(SeqCst), 1);
    for name in [VAULT, "providers.json"] {
        failing(name, Fault::Full, || {
            store.write_provider(
                edit(id, Some(rows[0].revision)),
                false,
                Some(Zeroizing::new("uncommitted".into())),
            )
        });
        assert!(
            store
                .provider_key(&store.catalog().unwrap().providers[0])
                .unwrap()
                .unwrap()
                .as_slice()
                == b"first"
        );
    }
    drop(store);
    let store = open(&root, &backend);
    assert_eq!(store.unlock_vault(false), "ready");
    assert!(
        store
            .provider_key(&store.catalog().unwrap().providers[0])
            .unwrap()
            .unwrap()
            .as_slice()
            == b"first"
    );
}

#[test]
fn rotation_revokes_old_snapshots_and_cleanup_survives_restart() {
    use crate::storage::CatalogAction;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let backend = Arc::new(Memory::default());
    let store = open(&root, &backend);
    let id = Uuid::new_v4();
    let row = store
        .write_provider(edit(id, None), true, Some(Zeroizing::new("first".into())))
        .unwrap()
        .remove(0);
    let stale = store.catalog().unwrap().providers.remove(0);
    let next = store
        .write_provider(
            edit(id, Some(row.revision)),
            false,
            Some(Zeroizing::new("second".into())),
        )
        .unwrap()
        .remove(0);
    assert!(matches!(
        store.provider_key(&stale),
        Err(Error::StaleRevision)
    ));
    let current = store.catalog().unwrap().providers.remove(0);
    assert!(store.provider_key(&current).unwrap().unwrap().as_slice() == b"second");
    let reference = current
        .credential_ref
        .unwrap()
        .bind(current.scope())
        .unwrap();
    let issue = failing(VAULT, Fault::Full, || {
        store.change_catalog(id, next.revision, CatalogAction::DeleteProvider)
    });
    assert_eq!(issue, Error::DurabilityUncertain);
    assert!(store.provider_rows().unwrap().is_empty());
    assert!(matches!(
        store.provider_key(&current),
        Err(Error::StaleRevision)
    ));
    drop(store);
    let store = open(&root, &backend);
    assert_eq!(store.unlock_vault(false), "ready");
    store
        .with_vault(|_, _, file| {
            assert!(!file.contains(reference));
            Ok(())
        })
        .unwrap();
    assert_eq!(backend.creates.load(SeqCst), 1);
}

#[test]
fn shared_image_reads_the_provider_only_after_reentry() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Arc::new(Memory::default());
    let store = open(&tmp.path().join("data"), &backend);
    let id = Uuid::new_v4();
    let row = store
        .write_provider(edit(id, None), true, None)
        .unwrap()
        .remove(0);
    let view = store
        .edit_images(
            Edit {
                expected_revision: Uuid::nil(),
                catalog_revision: Some(row.revision),
                key_action: KeyAction::Keep,
                config: Config {
                    enabled: true,
                    source: Source::Provider,
                    model_id: "fixture".into(),
                    provider_id: Some(id),
                    ..Default::default()
                },
            },
            Some(None),
        )
        .unwrap();
    assert!(
        store
            .image_connection(view.revision, Some(row.revision))
            .unwrap()
            .key
            .is_none()
    );
    let path = store.root.join("models/providers.json");
    let mut catalog: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    catalog["providers"][0]["credentialRef"] = json!({"providerId":id,"entryId":Uuid::new_v4()});
    fs::write(&path, catalog.to_string()).unwrap();
    assert!(
        store
            .image_connection(view.revision, Some(row.revision))
            .is_err()
    );
    let new = store
        .write_provider(
            edit(id, Some(row.revision)),
            false,
            Some(Zeroizing::new("replacement".into())),
        )
        .unwrap()
        .remove(0);
    assert!(
        store
            .image_connection(view.revision, Some(row.revision))
            .is_err()
    );
    assert!(
        store
            .image_connection(view.revision, Some(new.revision))
            .unwrap()
            .key
            .unwrap()
            .as_slice()
            == b"replacement"
    );
    assert!(!store.image_config().unwrap().has_api_key);
}

#[test]
fn cloud_connections_and_provider_share_one_cold_read() {
    use crate::storage::cloud::Command;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let backend = Arc::new(Memory::default());
    let store = open(&root, &backend);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let apply = |store: &Store, cmd: serde_json::Value| {
        let cmd: Command = serde_json::from_value(cmd).unwrap();
        serde_json::to_value(rt.block_on(store.cloud_settings(cmd)).unwrap()).unwrap()
    };
    let mut view = apply(&store, json!({"action":{"op":"list"}}));
    let secret = Uuid::new_v4().simple().to_string();
    for (kind, region) in [
        ("aws-s3", "us-east-1"),
        ("tencent-cos", "ap-guangzhou"),
        ("aliyun-oss", "oss-cn-hangzhou"),
        ("s3-compatible", "us-east-1"),
    ] {
        let endpoint = if kind == "s3-compatible" {
            "https://objects.example.com"
        } else {
            ""
        };
        view = apply(
            &store,
            json!({"revision":view["revision"],"action":{"op":"save","draft":{"keep":false,
            "config":{"kind":kind,"name":kind,"bucket":"example-12345","region":region,"prefix":"test/","endpoint":endpoint,"pathStyle":false,"ttl":60,"onFailure":"stop"},
            "keys":{"access":"fixture","secret":secret,"token":""}}}}),
        );
    }
    store
        .write_provider(
            edit(Uuid::new_v4(), None),
            true,
            Some(Zeroizing::new("fixture-key".into())),
        )
        .unwrap();
    assert!(!view.to_string().contains(&secret));
    drop(store);
    let store = open(&root, &backend);
    backend.reads.store(0, SeqCst);
    parallel(&store, "ready");
    let bindings = store.cloud_binding_refs().unwrap();
    assert_eq!(bindings.len(), 4);
    for b in bindings {
        let bytes = store.vault_read(b).unwrap();
        assert!(bytes.windows(secret.len()).any(|v| v == secret.as_bytes()));
    }
    assert!(
        store
            .provider_key(&store.catalog().unwrap().providers[0])
            .unwrap()
            .unwrap()
            .as_slice()
            == b"fixture-key"
    );
    assert_eq!(backend.reads.load(SeqCst), 1);
    assert_eq!(backend.creates.load(SeqCst), 1);
}
