//! Real file-backed tests: no provider or model is contacted.
use super::*;

#[test]
fn context_groups_preview_switch_recovery_and_two_million() {
    use ContextGroup::{Compaction, Normal};
    let (tmp, store, mut template) = fixture();
    let start = store.catalog_view().unwrap();
    assert_eq!(start.default_compaction_context_length, 1_000_000);
    let saved = store
        .save_context(start.revision, Compaction, 2_000_000, false, None)
        .unwrap();
    template.revision = saved.revision;
    store.save_workspace_defaults(&template).unwrap();
    let empty = store.preview_context(saved.revision, Compaction).unwrap();
    assert!(empty.rows.is_empty());
    let a = folder(&tmp, &store, "active");
    let store = store.restarted();
    let list = store.catalog_view().unwrap();
    assert_eq!(list.default_compaction_context_length, 2_000_000);
    let short = store.preview_context(list.revision, Compaction).unwrap();
    assert_eq!(short.rows.len(), 1);
    assert_eq!(short.rows[0].length, 2_000_000);
    assert_eq!(short.rows[0].uses.len(), 2);
    let normal = store.preview_context(list.revision, Normal).unwrap();
    assert_eq!(normal.rows.len(), 4);
    assert!(
        store
            .save_context(list.revision, Normal, 300_000, true, Some(&short.token))
            .is_err()
    );
    let next = store
        .save_context(list.revision, Normal, 300_000, true, Some(&normal.token))
        .unwrap();
    let id = a.project_id;
    let original = store.catalog().unwrap().choices(&a.main);
    let mut choices = store.catalog().unwrap().choices(&a.main);
    choices.compaction = Some(ModelKey {
        provider_id: list.providers[0].id,
        model_id: "main".into(),
    });
    let plan = store
        .selection_context(id, Area::Main, &choices, next.revision, &original)
        .unwrap();
    assert_eq!(plan.changes[0].after, 2_000_000);
    assert_eq!(plan.changes[1].references, 1);
    assert_eq!(plan.changes[1].after, 2_000_000);
    for path in ["workspace.json", "models.json", "providers.json"] {
        failing(path, Fault::Replace, || {
            store.confirm_selection(
                id,
                Area::Main,
                &choices,
                next.revision,
                &original,
                Some(&plan.token),
            )
        });
        assert_eq!(store.project(id).unwrap(), a);
        assert_eq!(store.workspace_defaults().unwrap().choices, original);
        assert_eq!(store.catalog_view().unwrap().revision, next.revision);
    }
    let (_, receipt) = store
        .confirm_selection(
            id,
            Area::Main,
            &choices,
            next.revision,
            &original,
            Some(&plan.token),
        )
        .unwrap();
    let normal_model = crate::providers::BoundRequest::prepare(
        &store,
        (id, Area::Main),
        crate::providers::ModelRole::Normal,
        "fixture",
    )
    .unwrap();
    assert_eq!(normal_model.context_limit(), 2_000_000);
    let mut follow = store.catalog().unwrap().choices(&a.parallel);
    follow.compaction = None;
    store
        .choose_models(id, Area::Parallel, &follow, receipt.revision)
        .unwrap();
    let data = store.catalog().unwrap();
    let length = |name: &str| {
        data.models
            .iter()
            .find(|m| m.model_id == name)
            .unwrap()
            .settings
            .context_length
    };
    assert_eq!(length("short"), 300_000);
    assert_eq!(length("main"), 2_000_000);
    let rev = store.catalog_view().unwrap().revision;
    let preview = store.preview_context(rev, Compaction).unwrap();
    store
        .save_context(rev, Compaction, 1_500_000, true, Some(&preview.token))
        .unwrap();
    assert_eq!(normal_model.context_limit(), 2_000_000);
    let next = crate::providers::BoundRequest::prepare(
        &store,
        (id, Area::Main),
        crate::providers::ModelRole::Compaction,
        "/compact",
    )
    .unwrap();
    assert_eq!(next.context_limit(), 1_500_000);
}

#[test]
fn context_groups_reopen_backup_and_retired_ids() {
    use ContextGroup::{Compaction, Normal};
    let (tmp, store, mut template) = fixture();
    let save = |group, length| {
        store
            .save_context(
                store.catalog_view().unwrap().revision,
                group,
                length,
                false,
                None,
            )
            .unwrap()
    };
    save(Normal, 340_000);
    template.revision = save(Compaction, 1_800_000).revision;
    store.save_workspace_defaults(&template).unwrap();
    let a = folder(&tmp, &store, "active");
    let length = || {
        store
            .catalog()
            .unwrap()
            .models
            .iter()
            .find(|m| m.model_id == "short")
            .unwrap()
            .settings
            .context_length
    };
    let id = a.project_id;
    let rev = || store.catalog_view().unwrap().revision;
    let provider = template.choices.normal.as_ref().unwrap().provider_id;
    let backup = tmp.path().join("group.zcbackup");
    store.backup_config(&backup).unwrap();
    let stale = store.preview_restore(&backup).unwrap();
    let preview = store.preview_context(rev(), Normal).unwrap();
    let b = folder(&tmp, &store, "other");
    assert!(matches!(
        store.save_context(rev(), Normal, 1, true, Some(&preview.token)),
        Err(Error::StaleRevision)
    ));
    let token = stale.token;
    assert!(matches!(
        store.restore_config(stale, token),
        Err(Error::StaleRevision)
    ));
    store
        .change_project(b.project_id, ProjectState::Open, &ProjectAction::Archive)
        .unwrap();
    assert_eq!(length(), 1_800_000);
    let close = CloseIntent {
        token: Uuid::new_v4(),
        kind: CloseKind::Close,
    };
    store.gate(id, close).unwrap();
    assert!(store.preview_context(rev(), Compaction).is_err());
    store
        .release_gate(id, close, CloseDecision::Cancel)
        .unwrap();
    assert_eq!(length(), 1_800_000);
    store.gate(id, close).unwrap();
    store.release_gate(id, close, CloseDecision::Stop).unwrap();
    assert_eq!(length(), 340_000);
    store
        .change_project(id, ProjectState::Closed, &ProjectAction::Reopen)
        .unwrap();
    assert_eq!(length(), 1_800_000);
    store
        .change_project(id, ProjectState::Open, &ProjectAction::Remove)
        .unwrap();
    assert_eq!(length(), 340_000);
    store.register(&a.path).unwrap();
    assert!(
        store
            .preview_context(rev(), Compaction)
            .unwrap()
            .rows
            .is_empty()
    );
    store
        .change_project(id, ProjectState::Closed, &ProjectAction::Reopen)
        .unwrap();
    assert_eq!(length(), 1_800_000);
    store
        .change_catalog(
            provider,
            rev(),
            CatalogAction::Remove {
                model_id: "short".into(),
            },
        )
        .unwrap();
    assert_eq!(store.preview_context(rev(), Compaction).unwrap().retired, 1);
    save(Compaction, 1_600_000);
    store
        .change_catalog(
            provider,
            rev(),
            CatalogAction::Add {
                model_ids: vec!["short".into()],
            },
        )
        .unwrap();
    assert_eq!(length(), 1_600_000);
    save(Normal, 2_000_000);
    let plan = store.preview_restore(&backup).unwrap();
    assert_eq!(
        plan.rows[0].model_details[2].settings.context_length,
        1_600_000
    );
    assert_eq!(
        plan.rows[0].model_details[0].settings.context_length,
        2_000_000
    );
    let token = plan.token;
    store.restore_config(plan, token).unwrap();
    assert_eq!(length(), 1_600_000);
    assert_eq!(
        store.catalog().unwrap().models[0].settings.context_length,
        2_000_000
    );
}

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
fn context_default_before_first_provider_and_atomic_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let start = store.catalog_view().unwrap();
    assert!(start.providers.is_empty());
    store
        .set_default_context(start.revision, 256_000, false)
        .unwrap();
    let store = store.restarted();
    let id = Uuid::new_v4();
    store
        .add_provider(ProviderInput {
            id,
            name: "Local".into(),
            protocol: Protocol::Anthropic,
            models: vec!["one".into()],
        })
        .unwrap();
    let before = store.catalog_view().unwrap();
    assert_eq!(
        before.providers[0].model_details[0].settings.context_length,
        256_000
    );
    assert_eq!(
        failing("models.json", Fault::Replace, || store.set_default_context(
            before.revision,
            128_000,
            true
        )),
        Error::Io
    );
    let after = store.catalog_view().unwrap();
    assert_eq!(before.revision, after.revision);
    assert_eq!(after.default_context_length, 256_000);
    assert_eq!(
        after.providers[0].model_details[0].settings.context_length,
        256_000
    );
    let path = tmp.path().join("source.json");
    fs::write(&path,serde_json::json!({"version":1,"providers":[{"id":"second","name":"Another","apiType":"anthropic","baseUrl":"https://example.invalid/v1","models":[{"modelId":"a"},{"modelId":"b","contextLength":0},{"modelId":"c","contextLength":12345}]}]}).to_string()).unwrap();
    let plan = store.preview_export(&path).unwrap();
    store.import_export(&plan, plan.token).unwrap();
    let rows = store.catalog_view().unwrap();
    assert_eq!(
        rows.providers[1]
            .model_details
            .iter()
            .map(|m| m.settings.context_length)
            .collect::<Vec<_>>(),
        [256_000, 256_000, 12345]
    );
    let synced = store
        .set_default_context(rows.revision, 256_000, true)
        .unwrap();
    assert_eq!(
        synced.providers[1].model_details[2].settings.context_length,
        256_000
    );
}

#[test]
fn context_default_preserves_old_files_and_only_changes_new_models_until_sync() {
    let (tmp, store, defaults) = fixture();
    store.save_workspace_defaults(&defaults).unwrap();
    let path = tmp.path().join("data/models/models.json");
    let mut previous: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(previous["models"][0]["settings"]["contextLength"], 512_000);
    previous["models"][0]
        .as_object_mut()
        .unwrap()
        .remove("settings");
    previous["models"][1]["settings"]["contextLength"] = 120_000.into();
    previous["models"][1]["settings"]["maxTokens"] = 96_000.into();
    previous["models"][1]["settings"]["displayName"] = "Custom".into();
    previous["models"][1]["enabled"] = false.into();
    previous["models"][1]["disabled"] = true.into();
    fs::write(&path, serde_json::to_vec(&previous).unwrap()).unwrap();
    let before = store.catalog_view().unwrap();
    let id = before.providers[0].id;
    let old_id = store.catalog().unwrap().models[0].id;
    assert_eq!(before.default_context_length, 512_000);
    assert_eq!(
        before.providers[0].model_details[0].settings.context_length,
        1_000_000
    );
    assert!(matches!(
        store.set_default_context(before.revision, 0, true),
        Err(Error::InvalidData)
    ));
    let saved = store
        .set_default_context(before.revision, 64_000, false)
        .unwrap();
    assert!(matches!(
        store.set_default_context(before.revision, 42, true),
        Err(Error::StaleRevision)
    ));
    assert_eq!(
        saved.providers[0].model_details[1].settings.max_tokens,
        96_000
    );
    store
        .change_catalog(
            id,
            saved.revision,
            CatalogAction::Add {
                model_ids: vec!["main".into(), "extra".into()],
            },
        )
        .unwrap();
    let other = Uuid::new_v4();
    store
        .write_provider(
            ProviderEdit {
                id: other,
                name: "Other".into(),
                protocol: Protocol::Anthropic,
                base_url: None,
                enabled: Some(false),
                revision: None,
                models: vec!["main".into()],
            },
            true,
            None,
        )
        .unwrap();
    let store = store.restarted();
    let list = store.catalog_view().unwrap();
    assert_eq!(list.default_context_length, 64_000);
    let rows = &list.providers[0].model_details;
    assert_eq!(rows[0].settings.context_length, 1_000_000);
    assert_eq!(rows[1].settings.context_length, 120_000);
    assert_eq!(rows[5].settings.context_length, 64_000);
    assert_eq!(
        list.providers[1].model_details[0].settings.context_length,
        64_000
    );
    let updated = store
        .set_default_context(list.revision, 32_000, true)
        .unwrap();
    assert!(
        updated
            .providers
            .iter()
            .flat_map(|p| &p.model_details)
            .all(|m| m.settings.context_length == 32_000)
    );
    assert!(!updated.providers[1].enabled);
    let disabled = &updated.providers[0].model_details[1];
    assert!(!disabled.enabled);
    assert_eq!(disabled.settings.max_tokens, 32_000);
    assert_eq!(disabled.settings.display_name, "Custom");
    assert_eq!(store.catalog().unwrap().models[0].id, old_id);
    assert_eq!(
        store.workspace_defaults().unwrap().choices,
        defaults.choices
    );
    let store = store.restarted();
    assert_eq!(store.catalog().unwrap().default_context_length(), 32_000);
    assert_eq!(
        store.catalog().unwrap().models[0].settings.context_length,
        32_000
    );
}

#[test]
fn remote_model_changes_only_one_area_even_with_a_workspace_template() {
    let (temp, store, defaults) = fixture();
    store.save_workspace_defaults(&defaults).unwrap();
    let first = folder(&temp, &store, "first");
    let other = folder(&temp, &store, "other");
    let next = store
        .request_settings(first.project_id, Area::Main, |_, catalog| {
            Ok(catalog
                .active_model(
                    defaults.choices.normal.as_ref().unwrap().provider_id,
                    "second",
                )?
                .1
                .id)
        })
        .unwrap();
    store
        .choose_remote_normal(
            first.project_id,
            Area::Main,
            store.catalog_view().unwrap().revision,
            first.main.normal_model_id,
            next,
        )
        .unwrap();
    let mut main = first.main.clone();
    main.normal_model_id = Some(next);
    drop(store);
    let store = Store::open(&temp.path().join("data")).unwrap();
    let current = store.project(first.project_id).unwrap();
    assert_eq!(current.main, main);
    assert_eq!(current.parallel, first.parallel);
    assert_eq!(store.project(other.project_id).unwrap().main, other.main);
    assert_eq!(
        store.workspace_defaults().unwrap().choices,
        defaults.choices
    );
    assert_eq!(folder(&temp, &store, "future").main, first.main);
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
                store.catalog_view().unwrap().revision,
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
        .choose_models(
            a.project_id,
            Area::Main,
            &choices,
            store.catalog_view().unwrap().revision,
        )
        .unwrap();
    store
        .choose_image(
            a.project_id,
            Area::Main,
            &second(),
            store.catalog_view().unwrap().revision,
        )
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
    store
        .change_catalog(
            original.provider_id,
            store.catalog_view().unwrap().revision,
            CatalogAction::Toggle {
                model_id: "second".into(),
                enabled: false,
            },
        )
        .unwrap();
    store
        .change_catalog(
            original.provider_id,
            store.catalog_view().unwrap().revision,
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
            store.catalog_view().unwrap().revision,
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
        .choose_image(
            existing.project_id,
            Area::Main,
            &picture,
            store.catalog_view().unwrap().revision,
        )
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
    defaults.revision = store.catalog_view().unwrap().revision;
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
