//! Real file-backed tests: no provider or model is contacted.
use super::*;

fn fixture() -> (tempfile::TempDir, Store, WorkspaceDefaults) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("data")).unwrap();
    let id = Uuid::new_v4();
    let rows = store
        .write_provider(
            ProviderEdit {
                id,
                name: "Example".into(),
                protocol: Protocol::OpenaiCompatible,
                base_url: Some("https://fixture.invalid/v1".into()),
                enabled: Some(true),
                revision: None,
                models: ["main", "flow", "short", "picture", "second"]
                    .map(String::from)
                    .to_vec(),
            },
            true,
            None,
        )
        .unwrap();
    let model = |v: &str| ModelKey {
        provider_id: id,
        model_id: v.into(),
    };
    let defaults = WorkspaceDefaults {
        revision: rows[0].revision,
        choices: ModelChoices {
            normal: Some(model("main")),
            task_flow: Some(model("flow")),
            compaction: Some(model("short")),
        },
        image: Some(model("picture")),
        policy: AreaPolicy {
            reasoning_effort: Effort::High,
            permission_mode: Permission::AcceptEdits,
            auto_compact: true,
            subagents: false,
        },
    };
    (temp, store, defaults)
}

fn folder(temp: &tempfile::TempDir, store: &Store, name: &str) -> Project {
    let dir = temp.path().join(name);
    fs::create_dir(&dir).unwrap();
    store.register(&dir).unwrap()
}

#[test]
fn new_template_suggests_full_access_and_all_active_models_are_selectable_for_images() {
    let (temp, store, mut defaults) = fixture();
    assert_eq!(
        store.workspace_defaults().unwrap().policy.permission_mode,
        Permission::BypassPermissions
    );
    assert!(!store.workspace_configured().unwrap());
    for protocol in [
        Protocol::Anthropic,
        Protocol::V1Response,
        Protocol::OpenaiCompatible,
    ] {
        let provider_id = Uuid::new_v4();
        store
            .add_provider(ProviderInput {
                id: provider_id,
                name: format!("{protocol:?}"),
                protocol,
                models: vec!["picture".into()],
            })
            .unwrap();
        defaults.revision = store.provider_rows().unwrap()[0].revision;
        defaults.image = Some(ModelKey {
            provider_id,
            model_id: "picture".into(),
        });
        store.save_workspace_defaults(&defaults).unwrap();
        let saved = store.workspace_defaults().unwrap();
        assert_eq!(saved.policy.permission_mode, Permission::AcceptEdits);
        assert_eq!(saved.image, defaults.image);
        let project = folder(&temp, &store, &format!("site-{protocol:?}"));
        store
            .choose_image(
                project.project_id,
                Area::Main,
                saved.image.as_ref().unwrap(),
                saved.revision,
            )
            .unwrap();
    }
}

#[test]
fn workspace_inheritance_and_project_updates_survive_restart() {
    let (temp, store, defaults) = fixture();
    let legacy = folder(&temp, &store, "legacy");
    let old = AreaPreferences {
        auto_compact: Some(false),
        ..Default::default()
    };
    store
        .set_area_preferences(legacy.project_id, Area::Main, old)
        .unwrap();
    let mut startup = store.recover_open().unwrap();
    store.save_workspace_defaults(&defaults).unwrap();
    startup.inherit_defaults(&store).unwrap();
    let restored = startup.view(&store, legacy.project_id, Area::Main).unwrap();
    assert_eq!(restored.selection.as_ref(), Some(&defaults.choices));
    assert_eq!(restored.image_model, defaults.image);
    assert!(!restored.policy.unwrap().auto_compact);
    let a = folder(&temp, &store, "existing");
    let b = folder(&temp, &store, "other");
    assert_eq!(a.main, a.parallel);
    assert_eq!(a.main.policy().unwrap(), defaults.policy);
    let id = defaults.choices.normal.as_ref().unwrap().provider_id;
    let second = || ModelKey {
        provider_id: id,
        model_id: "second".into(),
    };
    let choices = ModelChoices {
        normal: Some(second()),
        task_flow: None,
        compaction: None,
    };
    store
        .choose_models(a.project_id, Area::Main, &choices, defaults.revision)
        .unwrap();
    store
        .choose_image(a.project_id, Area::Main, &second(), defaults.revision)
        .unwrap();
    for change in [
        PolicyChange::AutoCompact(false),
        PolicyChange::ReasoningEffort(Effort::Xhigh),
        PolicyChange::PermissionMode(Permission::BypassPermissions),
    ] {
        store
            .change_policy(a.project_id, Area::Main, change)
            .unwrap();
    }
    drop(startup);
    drop(store);
    let store = Store::open(&temp.path().join("data")).unwrap();
    let global = store.workspace_defaults().unwrap();
    assert_eq!(global.choices, choices);
    assert_eq!(global.image, Some(second()));
    assert_eq!(
        global.policy,
        AreaPolicy {
            auto_compact: false,
            subagents: false,
            reasoning_effort: Effort::Xhigh,
            permission_mode: Permission::BypassPermissions
        }
    );
    let c = folder(&temp, &store, "new");
    let current = store.recover_open().unwrap();
    for (key, area) in [
        (a.project_id, Area::Main),
        (c.project_id, Area::Main),
        (c.project_id, Area::Parallel),
    ] {
        let view = current.view(&store, key, area).unwrap();
        assert_eq!(view.selection.as_ref(), Some(&choices));
        assert_eq!(view.policy, Some(global.policy));
        assert_eq!(view.image_model, global.image);
    }
    for (key, area) in [
        (a.project_id, Area::Parallel),
        (b.project_id, Area::Main),
        (b.project_id, Area::Parallel),
    ] {
        let view = current.view(&store, key, area).unwrap();
        assert_eq!(view.selection.as_ref(), Some(&defaults.choices));
        assert_eq!(view.policy, Some(defaults.policy));
        assert_eq!(view.image_model, defaults.image);
    }
    assert_eq!(store.register(&b.path).unwrap(), b);
}

#[test]
fn only_workspace_model_saves_replace_the_inherited_normal_model() {
    let (temp, store, defaults) = fixture();
    let original = defaults.choices.normal.as_ref().unwrap();
    let legacy = folder(&temp, &store, "legacy-model");
    let choices = ModelChoices {
        normal: Some(ModelKey {
            provider_id: original.provider_id,
            model_id: "second".into(),
        }),
        task_flow: None,
        compaction: None,
    };
    store
        .choose_models(legacy.project_id, Area::Main, &choices, defaults.revision)
        .unwrap();
    store.save_workspace_defaults(&defaults).unwrap();
    let startup = store.recover_open().unwrap();
    let view = startup.view(&store, legacy.project_id, Area::Main).unwrap();
    assert_eq!(view.selection.as_ref(), Some(&choices));
    assert_eq!(view.image_model, defaults.image);
    assert_eq!(
        store.provider_rows().unwrap()[0].default_model.as_deref(),
        Some("main")
    );
    let old = folder(&temp, &store, "old");
    // A catalog edit must not change the workspace template. Only saving the
    // workspace selection updates the normal model for subsequent projects.
    let rows = store
        .change_catalog(
            original.provider_id,
            defaults.revision,
            CatalogAction::Toggle {
                model_id: "second".into(),
                enabled: false,
            },
        )
        .unwrap();
    let rows = store
        .change_catalog(
            original.provider_id,
            rows[0].revision,
            CatalogAction::Toggle {
                model_id: "second".into(),
                enabled: true,
            },
        )
        .unwrap();
    assert_eq!(
        store.workspace_defaults().unwrap().choices,
        defaults.choices
    );
    let mut selected = store.workspace_defaults().unwrap();
    selected.choices.normal = Some(ModelKey {
        provider_id: original.provider_id,
        model_id: "second".into(),
    });
    store.save_workspace_defaults(&selected).unwrap();
    assert_eq!(
        store.provider_rows().unwrap()[0].default_model.as_deref(),
        Some("second")
    );
    let global = store.workspace_defaults().unwrap();
    assert_eq!(global.choices.normal, choices.normal);
    assert_eq!(global.image, defaults.image);
    assert_eq!(global.choices.task_flow, defaults.choices.task_flow);
    let next = folder(&temp, &store, "next");
    assert_eq!(store.catalog().unwrap().choices(&next.main), global.choices);
    assert_eq!(store.project(old.project_id).unwrap(), old);
    store
        .choose_models(
            next.project_id,
            Area::Main,
            &defaults.choices,
            rows[0].revision,
        )
        .unwrap();
    assert_eq!(
        store.provider_rows().unwrap()[0].default_model.as_deref(),
        Some("main")
    );
    failing("workspace.json", Fault::Replace, || {
        store.save_workspace_defaults(&selected)
    });
    assert_eq!(
        store.workspace_defaults().unwrap().choices,
        defaults.choices
    );
}

#[test]
fn explicit_empty_image_does_not_follow_a_later_workspace_choice() {
    let (temp, store, mut defaults) = fixture();
    let picture = defaults.image.take().unwrap();
    store.save_workspace_defaults(&defaults).unwrap();
    let existing = folder(&temp, &store, "without-images");
    store
        .choose_image(existing.project_id, Area::Main, &picture, defaults.revision)
        .unwrap();
    let startup = store.recover_open().unwrap();
    assert_eq!(
        startup
            .view(&store, existing.project_id, Area::Main)
            .unwrap()
            .image_model,
        Some(picture)
    );
    assert!(
        startup
            .view(&store, existing.project_id, Area::Parallel)
            .unwrap()
            .image_model
            .is_none()
    );
    assert!(
        folder(&temp, &store, "with-images")
            .main
            .image_model_id
            .is_some()
    );
}

#[test]
fn failed_global_write_keeps_previous_project_and_rejects_invalid_roles() {
    let (temp, store, mut defaults) = fixture();
    store.save_workspace_defaults(&defaults).unwrap();
    let project = folder(&temp, &store, "site");
    let path = temp.path().join("data/models/workspace.json");
    let old = fs::read(&path).unwrap();
    failing("workspace.json", Fault::Replace, || {
        store.change_policy(
            project.project_id,
            Area::Main,
            PolicyChange::AutoCompact(false),
        )
    });
    assert_eq!(store.project(project.project_id).unwrap(), project);
    defaults.image.as_mut().unwrap().provider_id = Uuid::new_v4();
    assert_eq!(
        store.save_workspace_defaults(&defaults),
        Err(Error::InvalidReference)
    );
    defaults.choices.normal = None;
    defaults.image = None;
    assert_eq!(
        store.save_workspace_defaults(&defaults),
        Err(Error::InvalidReference)
    );
    defaults.revision = Uuid::new_v4();
    assert_eq!(
        store.save_workspace_defaults(&defaults),
        Err(Error::StaleRevision)
    );
    assert_eq!(fs::read(&path).unwrap(), old);
    fs::write(&path, br#"{"schemaVersion":99}"#).unwrap();
    assert!(matches!(
        store.workspace_defaults(),
        Err(Error::UnsupportedVersion)
    ));
    assert_eq!(fs::read(&path).unwrap(), br#"{"schemaVersion":99}"#);
}
