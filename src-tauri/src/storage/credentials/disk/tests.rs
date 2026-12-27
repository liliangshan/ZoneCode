//! Real temporary files and the test-only in-memory OS backend. No CLI or user data.
use super::*;
use crate::storage::{
    Area, CloseDecision, CloseIntent, CloseKind, ProjectAction,
    ProjectState::*,
    credentials::{Fields, Inject, Input, Source},
    tests::{Fault as Cut, inject},
};
use std::{fs, sync::Barrier, thread};

const SITE: &str = "https://example.invalid/team/";
const LABEL: &str = "isolated-test-entry";

fn fields(id: &str) -> Fields {
    Fields {
        id: id.to_owned(),
        name: "Synthetic name".into(),
        description: "Synthetic description".into(),
        url_prefix: SITE.into(),
        inject: Inject::Header,
        key: Some("X-Test-Header".into()),
    }
}

fn fixture() -> (tempfile::TempDir, Store, Uuid) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let project = store
        .register(&folder(tmp.path(), "source").unwrap())
        .unwrap();
    assert_eq!(store.unlock_vault(false), "ready");
    (tmp, store, project.project_id)
}

fn create(store: &Store, id: Uuid, raw: &str) -> Result<List> {
    store.edit_credentials(id, Uuid::nil(), |records| {
        records.create(
            Uuid::nil(),
            fields(LABEL),
            Input::Text(raw.to_owned().into()),
        )
    })
}

fn check_value(store: &Store, id: Uuid, expected: &str) {
    store
        .credentials(id, |records| {
            let selected = records.select(LABEL, SITE)?;
            let Input::Text(value) = &records.current(&selected)?.input else {
                panic!()
            };
            assert!(value.as_str() == expected);
            Ok(())
        })
        .unwrap();
}

fn remove(store: &Store, id: Uuid) -> storage::Result<()> {
    let intent = CloseIntent {
        token: Uuid::new_v4(),
        kind: CloseKind::Remove,
    };
    store.gate(id, intent)?;
    store.release_gate(id, intent, CloseDecision::Stop)?;
    Ok(())
}

fn reselect(store: &Store, id: Uuid) {
    let row = store.register(&store.project(id).unwrap().path).unwrap();
    assert_eq!(row.project_id, id);
    let action = if row.state == Archived {
        ProjectAction::Restore
    } else {
        ProjectAction::Reopen
    };
    store.change_project(id, row.state, &action).unwrap();
}

#[test]
fn p01_project_and_vault_separation_survive_restart() {
    let (tmp, store, a) = fixture();
    let b = store
        .register(&folder(tmp.path(), "second").unwrap())
        .unwrap()
        .project_id;
    let (first, second) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    let original = create(&store, a, &first).unwrap();
    let peer = store.clone();
    let other = create(&peer, b, &second).unwrap();
    assert_eq!(peer.credential_list(a).unwrap().revision, original.revision);
    assert_ne!(original.revision, other.revision);
    let path_a = Paths::new(&store, a).active;
    let path_b = Paths::new(&store, b).active;
    let bytes = fs::read(&path_a).unwrap();
    for item in [
        &first[..],
        &second,
        LABEL,
        SITE,
        "Synthetic name",
        "Synthetic description",
        "X-Test-Header",
    ] {
        assert!(!bytes.windows(item.len()).any(|s| s == item.as_bytes()));
    }
    assert!(
        store.project_credential_key(a).unwrap().1 != store.project_credential_key(b).unwrap().1
    );
    assert!(store.project_credential_key(a).unwrap().1 != store.mcp_key().unwrap().1);
    drop(peer);
    let store = store.restarted();
    assert_eq!(store.unlock_vault(false), "ready");
    check_value(&store, a, &first);
    check_value(&store, b, &second);
    assert_eq!(
        store.credential_list(a).unwrap().revision,
        original.revision
    );
    fs::write(&path_b, &bytes).unwrap();
    assert_eq!(store.credential_list(b).err(), Some(Fault::Foreign));
    assert_eq!(create(&store, b, "other").err(), Some(Fault::Foreign));
    assert!(fs::read(path_b).unwrap() == bytes);
    let (_other_tmp, foreign, _) = fixture();
    assert_eq!(
        Cipher::new(&foreign, a).unwrap().open(&bytes).err(),
        Some(Fault::Foreign)
    );
    check_value(&store, a, &first);
}

#[test]
fn p07_p24_cookie_limits_survive_reopen_but_pending_references_do_not() {
    use crate::storage::credentials::{
        cookie::{Limits, now},
        reference::{Batch, Candidate, Owner},
    };
    let (_tmp, store, project) = fixture();
    create(&store, project, "local").unwrap();
    let selection = store.select_http(project, LABEL, SITE).unwrap().0;
    let owner = Owner {
        project,
        area: Area::Main,
        generation: 1,
        conversation: Uuid::new_v4(),
        context: 1,
        execution: Uuid::new_v4(),
        item: Uuid::new_v4(),
        step: None,
    };
    let mut batch = Batch::default();
    for raw in [
        "sid=session-only; Secure; Path=/team/",
        "persistent=exact; Secure; Path=/team/; Max-Age=600",
        "unused=pending; Secure; Path=/team/",
    ] {
        let (limits, pair) = Limits::parse(raw, selection.target(), now()).unwrap();
        batch
            .add(Candidate {
                value: pair.into(),
                cookie: Some(limits),
            })
            .unwrap();
    }
    let ids = batch.values.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let lease = store
        .pending_references(owner.clone(), &selection, batch)
        .unwrap()
        .unwrap();
    let field = |id: &str| Fields {
        key: Some("Cookie".into()),
        ..fields(id)
    };
    assert!(
        store
            .derive_reference(&owner, ids[0], field("early"), None, false)
            .is_err()
    );
    lease.activate();
    for (id, label) in [(ids[0], "session"), (ids[1], "persistent")] {
        store
            .derive_reference(&owner, id, field(label), None, false)
            .unwrap();
        assert!(store.select_http(project, label, SITE).is_ok());
    }
    let bytes = fs::read(Paths::new(&store, project).active).unwrap();
    for raw in [
        "session-only",
        "persistent=exact",
        "unused=pending",
        &ids[2].to_string(),
    ] {
        assert!(!bytes.windows(raw.len()).any(|w| w == raw.as_bytes()));
    }
    let store = store.restarted();
    store.require_vault().unwrap();
    assert!(!store.has_reference(ids[2]));
    assert!(
        store
            .derive_reference(&owner, ids[2], field("after"), None, false)
            .is_err()
    );
    assert!(store.select_http(project, "session", SITE).is_err());
    assert!(store.select_http(project, "persistent", SITE).is_ok());
    assert!(
        store
            .select_http(project, "persistent", "https://example.invalid/team-other")
            .is_err()
    );
    drop(lease);
}

#[test]
fn p01_round_trip_exact_values_and_dependent_authority() {
    let (_tmp, store, id) = fixture();
    let body = "  {\"key\":\"\\u2603\",\"list\":[1,2]}\n";
    let initial = create(&store, id, "Bearer  unchanged").unwrap();
    let saved = store
        .edit_credentials(id, initial.revision, |rows| {
            let parent = rows.select(LABEL, SITE)?;
            let mut spec = fields("body");
            spec.inject = Inject::Body;
            spec.key = None;
            rows.create(
                rows.revision,
                spec.clone(),
                Input::Json(body.to_owned().into()),
            )?;
            spec.id = "raw".into();
            rows.create(rows.revision, spec, Input::Text(body.to_owned().into()))?;
            rows.derive(
                &parent,
                fields("derived"),
                Input::Text("raw-token".to_owned().into()),
            )
        })
        .unwrap();
    let store = store.restarted();
    store.require_vault().unwrap();
    check_value(&store, id, "Bearer  unchanged");
    store
        .credentials(id, |rows| {
            let Input::Json(s) = &rows.rows[1].input else {
                panic!()
            };
            assert!(s.as_str() == body);
            let Input::Text(s) = &rows.rows[2].input else {
                panic!()
            };
            assert!(s.as_str() == body);
            let selection = rows.select("derived", SITE)?;
            let Input::Text(s) = &rows.current(&selection)?.input else {
                panic!()
            };
            assert!(s.as_str() == "raw-token");
            let cipher = Cipher::new(&store, id)?;
            assert!(cipher.seal(rows)? != cipher.seal(rows)?);
            Ok(())
        })
        .unwrap();
    let after = store
        .edit_credentials(id, saved.revision, |rows| {
            rows.remove(saved.revision, LABEL)
        })
        .unwrap();
    let store = store.restarted();
    store.require_vault().unwrap();
    let list = store.credential_list(id).unwrap();
    assert_eq!(list.revision, after.revision);
    assert!(list.rows[2].source == Source::Automatic && list.rows[2].source_revoked);
}

#[test]
fn p11_locked_corrupt_newer_and_oversized_do_not_overwrite() {
    let (_tmp, store, id) = fixture();
    create(&store, id, "local").unwrap();
    let path = Paths::new(&store, id).active;
    let bytes = fs::read(&path).unwrap();
    let store = store.restarted();
    assert_eq!(store.credential_list(id).err(), Some(Fault::Locked));
    assert_eq!(create(&store, id, "new").err(), Some(Fault::Locked));
    store.require_vault().unwrap();
    check_value(&store, id, "local");
    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() ^= 1;
    let mut newer = bytes.clone();
    newer[5] += 1;
    for (input, reason) in [
        (damaged, Fault::Damaged),
        (newer, Fault::Newer),
        (vec![0; LIMIT + 1], Fault::Limit),
        (bytes[..10].to_vec(), Fault::Damaged),
    ] {
        fs::write(&path, &input).unwrap();
        assert_eq!(store.credential_list(id).err(), Some(reason));
        assert_eq!(create(&store, id, "new").err(), Some(reason));
        assert!(fs::read(&path).unwrap() == input);
    }
    let review = store.credential_recovery(id).unwrap().unwrap();
    assert_eq!(review.reason, Fault::Damaged);
    assert_eq!(
        store
            .restore_credentials(id, &review.revision, Restore::Restore)
            .err(),
        Some(Fault::RecoveryConflict)
    );
    assert_eq!(
        store
            .restore_credentials(id, "wrong", Restore::SetAside)
            .err(),
        Some(Fault::StaleRevision)
    );
    store
        .restore_credentials(id, &review.revision, Restore::SetAside)
        .unwrap();
    assert!(!path.exists());
    let original = fs::read_dir(store.root.join(DIR))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(fs::read(original).unwrap() == bytes[..10]);
    create(&store, id, "reset").unwrap();
    store.close_vault();
    assert_eq!(store.credential_list(id).err(), Some(Fault::Locked));
}

#[test]
fn p11_stale_writers_and_aborted_edits_never_clobber() {
    let (_tmp, store, id) = fixture();
    let rev = create(&store, id, "first").unwrap().revision;
    let barrier = Barrier::new(2);
    let writers = thread::scope(|scope| {
        ["main", "parallel"]
            .map(|value| {
                let store = store.clone();
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    store
                        .edit_credentials(id, rev, |rows| {
                            rows.edit(
                                rev,
                                LABEL,
                                fields(LABEL),
                                Some(Input::Text(value.to_owned().into())),
                            )
                        })
                        .map(|_| value)
                })
            })
            .map(|worker| worker.join().unwrap())
    });
    assert_eq!(
        writers
            .iter()
            .filter(|r| **r == Err(Fault::StaleRevision))
            .count(),
        1
    );
    let winner = writers.into_iter().find_map(Result::ok).unwrap();
    check_value(&store, id, winner);
    let rev = store.credential_list(id).unwrap().revision;
    let bad = store.edit_credentials(id, rev, |rows| {
        rows.clear(rev)?;
        Err(Fault::InvalidBody)
    });
    assert_eq!(bad.err(), Some(Fault::InvalidBody));
    assert_eq!(store.credential_list(id).unwrap().revision, rev);
    check_value(&store, id, winner);
}

#[test]
fn p11_keep_and_replace_notify_only_for_confirmed_writes() {
    let (_tmp, store, id) = fixture();
    let original = format!("Basic  {}", Uuid::new_v4());
    let rev = create(&store, id, &original).unwrap().revision;
    let mut changes = store.credential_changes();
    let mut description = fields(LABEL);
    description.description = "updated".into();
    let next = store
        .edit_credentials(id, rev, |book| book.edit(rev, LABEL, description, None))
        .unwrap();
    check_value(&store, id, &original);
    let notice = changes.try_recv().unwrap();
    assert_eq!((notice.project_id, notice.revision), (id, next.revision));
    let raw = Uuid::new_v4().to_string();
    let replace = || {
        store.edit_credentials(id, next.revision, |book| {
            book.edit(
                next.revision,
                LABEL,
                fields(LABEL),
                Some(Input::Text(raw.clone().into())),
            )
        })
    };
    inject(DIR, Cut::Full, || {
        assert_eq!(replace().err(), Some(Fault::StorageFull))
    });
    check_value(&store, id, &original);
    assert!(changes.try_recv().is_err());
    let committed = replace().unwrap();
    check_value(&store, id, &raw);
    assert_eq!(changes.try_recv().unwrap().revision, committed.revision);
    assert_eq!(replace().err(), Some(Fault::StaleRevision));
    assert!(changes.try_recv().is_err());
}

#[test]
fn p23_registration_failure_never_polls_and_review_never_reissues() {
    use crate::storage::credentials::receipt::{Receipt, Stage};
    for fault in [Cut::Full, Cut::Directory] {
        let (tmp, store, project) = fixture();
        let original = create(&store, project, "fixture").unwrap();
        let selected = store.select_http(project, LABEL, SITE).unwrap().0;
        let row = Receipt {
            project,
            area: Area::Main,
            conversation: Uuid::new_v4(),
            context: 0,
            execution: Uuid::new_v4(),
            call: "test".into(),
            stage: Stage::Unknown,
        };
        fs::create_dir(tmp.path().join("data/credential-receipts")).unwrap();
        let mut polls = 0;
        inject("credential-receipts", fault, || {
            assert!(
                store
                    .admit_http(&selected, &row, false, || polls += 1)
                    .is_err()
            );
        });
        assert_eq!(polls, 0);
        let store = store.restarted();
        assert_eq!(store.unlock_vault(false), "ready");
        let rows = Receipt::read(&store, project).unwrap();
        if fault == Cut::Directory {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].stage, Stage::Unknown);
            assert!(
                store
                    .admit_http(&selected, &row, false, || polls += 1)
                    .is_err()
            );
            rows[0].review(&store, false).unwrap();
            assert!(
                store
                    .admit_http(&selected, &row, false, || polls += 1)
                    .is_err()
            );
        } else {
            assert!(rows.is_empty());
        }
        assert_eq!(polls, 0);
        assert_eq!(
            store.credential_list(project).unwrap().revision,
            original.revision
        );
    }
}

#[test]
fn p11_atomic_publication_separates_pre_move_failure_and_late_sync() {
    let (_tmp, store, id) = fixture();
    let path = Paths::new(&store, id).active;
    inject(DIR, Cut::Full, || {
        assert_eq!(create(&store, id, "x").err(), Some(Fault::StorageFull))
    });
    assert!(!path.exists());
    let rev = create(&store, id, "first").unwrap().revision;
    let original = fs::read(&path).unwrap();
    for (step, expected) in [
        (Cut::Full, Fault::StorageFull),
        (Cut::Replace, Fault::Storage),
    ] {
        inject(DIR, step, || {
            assert_eq!(
                store
                    .edit_credentials(id, rev, |rows| rows.clear(rev))
                    .err(),
                Some(expected)
            );
        });
        assert!(fs::read(&path).unwrap() == original);
        assert_eq!(fs::read_dir(store.root.join(DIR)).unwrap().count(), 1);
    }
    inject(DIR, Cut::Directory, || {
        store
            .edit_credentials(id, rev, |rows| rows.set_enabled(rev, LABEL, false))
            .unwrap();
    });
    let saved = store.credential_list(id).unwrap();
    assert!(!saved.rows[0].enabled);
    inject(DIR, Cut::DirectoryTwice, || {
        assert_eq!(
            store
                .edit_credentials(id, saved.revision, |rows| rows.clear(saved.revision))
                .err(),
            Some(Fault::DurabilityUncertain)
        );
    });
    let store = store.restarted();
    store.require_vault().unwrap();
    let current = store.credential_list(id).unwrap();
    assert!(current.rows.is_empty() && !current.revision.is_nil());
    assert_eq!(
        store
            .edit_credentials(id, saved.revision, |rows| rows.clear(saved.revision))
            .err(),
        Some(Fault::StaleRevision)
    );
}

#[cfg(unix)]
#[test]
fn p11_linked_files_parents_and_loose_permissions_are_refused() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (tmp, store, id) = fixture();
    create(&store, id, "first").unwrap();
    let path = Paths::new(&store, id).active;
    let source = tmp.path().join("original");
    let before = fs::read(&path).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    fs::rename(&path, &source).unwrap();
    for hard in [false, true] {
        if hard {
            fs::hard_link(&source, &path).unwrap();
        } else {
            symlink(&source, &path).unwrap();
        }
        assert_eq!(store.credential_list(id).err(), Some(Fault::UnsafePath));
        assert_eq!(create(&store, id, "replace").err(), Some(Fault::UnsafePath));
        fs::remove_file(&path).unwrap();
    }
    assert!(fs::read(&source).unwrap() == before);
    fs::rename(&source, &path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(store.credential_list(id).err(), Some(Fault::UnsafePath));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let directory = store.root.join(DIR);
    fs::rename(&directory, &source).unwrap();
    symlink(&source, &directory).unwrap();
    assert_eq!(store.credential_list(id).err(), Some(Fault::UnsafePath));
    assert_eq!(create(&store, id, "replace").err(), Some(Fault::UnsafePath));
    assert!(fs::read(source.join(path.file_name().unwrap())).unwrap() == before);
}

#[test]
fn p12_legacy_project_has_no_credential_file_and_needs_no_unlock_to_open() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let p = store.register(&folder(tmp.path(), "old").unwrap()).unwrap();
    let id = p.project_id;
    let store = store.restarted();
    let startup = store.recover_open().unwrap();
    for area in [Area::Main, Area::Parallel] {
        assert!(startup.areas[&(id, area)].is_ok());
    }
    assert!(!store.root.join(DIR).exists());
    store
        .change_project(id, Open, &ProjectAction::Remove)
        .unwrap();
    reselect(&store, id);
    store.require_vault().unwrap();
    let list = store.credential_list(id).unwrap();
    assert!(list.rows.is_empty() && list.revision.is_nil());
    assert!(!store.root.join(DIR).exists());
    assert!(store.credential_recovery(id).unwrap().is_none());
}

#[test]
fn p12_rename_archive_backup_and_restore_do_not_move_or_export_credentials() {
    let (tmp, store, id) = fixture();
    let before = tmp.path().join("before.zcbackup");
    let after = tmp.path().join("after.zcbackup");
    store.backup_config(&before).unwrap();
    let value = Uuid::new_v4().to_string();
    let saved = create(&store, id, &value).unwrap();
    let path = Paths::new(&store, id).active;
    let bytes = fs::read(&path).unwrap();
    let project = store
        .change_project(
            id,
            Open,
            &ProjectAction::Rename {
                name: "Updated".into(),
            },
        )
        .unwrap();
    assert_eq!(store.credential_list(id).unwrap().revision, saved.revision);
    assert_eq!(fs::read_dir(project.path).unwrap().count(), 0);
    store
        .change_project(id, Open, &ProjectAction::Archive)
        .unwrap();
    assert_eq!(store.credential_list(id).err(), Some(Fault::Unavailable));
    store
        .change_project(id, Archived, &ProjectAction::Restore)
        .unwrap();
    store.backup_config(&after).unwrap();
    assert!(fs::read(before).unwrap() == fs::read(&after).unwrap());
    let plan = store.preview_restore(&after).unwrap();
    let token = plan.token;
    store.restore_config(plan, token).unwrap();
    for entry in fs::read_dir(store.config_backups().unwrap()).unwrap() {
        assert!(fs::read(entry.unwrap().path()).unwrap() == fs::read(&after).unwrap());
    }
    assert!(fs::read(path).unwrap() == bytes);
    check_value(&store, id, &value);
}

#[test]
fn p22_both_removal_paths_detach_while_locked_and_require_a_fresh_choice() {
    for state in [Open, Closed, Archived] {
        let (_tmp, store, id) = fixture();
        let old = create(&store, id, "first").unwrap();
        let selected = store
            .credentials(id, |rows| rows.select(LABEL, SITE))
            .unwrap();
        let paths = Paths::new(&store, id);
        let bytes = fs::read(&paths.active).unwrap();
        store.close_vault();
        if state == Open {
            remove(&store, id).unwrap();
        } else {
            let action = if state == Closed {
                ProjectAction::Close
            } else {
                ProjectAction::Archive
            };
            store.change_project(id, Open, &action).unwrap();
            assert!(paths.active.exists());
            store
                .change_project(id, state, &ProjectAction::Remove)
                .unwrap();
        }
        assert!(!paths.active.exists() && fs::read(&paths.removed).unwrap() == bytes);
        assert!(!store.has_detached_credentials(id));
        let store = store.restarted();
        assert_eq!(store.credential_list(id).err(), Some(Fault::Unavailable));
        reselect(&store, id);
        assert!(store.has_detached_credentials(id));
        assert_eq!(fs::read(&paths.removed).unwrap(), bytes);
        store.require_vault().unwrap();
        assert_eq!(
            store.credential_list(id).err(),
            Some(Fault::RestoreRequired)
        );
        assert_eq!(
            create(&store, id, "replacement").err(),
            Some(Fault::RestoreRequired)
        );
        assert_eq!(
            store
                .edit_credentials(id, old.revision, |r| r.clear(old.revision))
                .err(),
            Some(Fault::RestoreRequired)
        );
        let review = store.credential_recovery(id).unwrap().unwrap();
        assert_eq!(
            (review.reason, review.count),
            (Fault::RestoreRequired, Some(1))
        );
        assert_eq!(
            store
                .restore_credentials(id, "stale", Restore::Restore)
                .err(),
            Some(Fault::StaleRevision)
        );
        let action = if state == Archived {
            Restore::Clear
        } else {
            Restore::Restore
        };
        let restored = store
            .restore_credentials(id, &review.revision, action)
            .unwrap();
        assert_ne!(restored.revision, old.revision);
        assert!(!store.has_detached_credentials(id));
        assert_eq!(
            store
                .restore_credentials(id, &review.revision, action)
                .err(),
            Some(Fault::StaleRevision)
        );
        assert_eq!(
            store.credentials(id, |rows| rows.recheck(&selected)),
            Err(Fault::StaleRevision)
        );
        assert!(paths.active.exists() && !paths.removed.exists());
        if action == Restore::Restore {
            check_value(&store, id, "first");
        } else {
            assert!(restored.rows.is_empty());
        }
    }
}

#[test]
fn p22_review_never_survives_another_registration_of_the_same_detached_bytes() {
    let (_tmp, store, id) = fixture();
    create(&store, id, "first").unwrap();
    remove(&store, id).unwrap();
    reselect(&store, id);
    let previous = store.credential_recovery(id).unwrap().unwrap();
    let path = Paths::new(&store, id).removed;
    let bytes = fs::read(&path).unwrap();
    // Do not decide. Remove and select the same path again; the encrypted file is unchanged.
    remove(&store, id).unwrap();
    reselect(&store, id);
    let current = store.credential_recovery(id).unwrap().unwrap();
    assert!(previous.revision != current.revision);
    assert_eq!(
        store
            .restore_credentials(id, &previous.revision, Restore::Restore)
            .err(),
        Some(Fault::StaleRevision)
    );
    assert!(fs::read(&path).unwrap() == bytes);
    assert_eq!(
        store.credential_list(id).err(),
        Some(Fault::RestoreRequired)
    );
    store
        .restore_credentials(id, &current.revision, Restore::Restore)
        .unwrap();
    check_value(&store, id, "first");
}

#[test]
fn p22_cancel_failed_rename_and_conflicting_files_preserve_originals() {
    let (_tmp, store, id) = fixture();
    create(&store, id, "first").unwrap();
    let paths = Paths::new(&store, id);
    let original = fs::read(&paths.active).unwrap();
    let intent = CloseIntent {
        token: Uuid::new_v4(),
        kind: CloseKind::Remove,
    };
    store.gate(id, intent).unwrap();
    assert_eq!(store.credential_list(id).err(), Some(Fault::Unavailable));
    inject(DIR, Cut::Replace, || {
        assert_eq!(
            store.release_gate(id, intent, CloseDecision::Stop).err(),
            Some(Error::Io)
        );
    });
    store
        .release_gate(id, intent, CloseDecision::Cancel)
        .unwrap();
    check_value(&store, id, "first");
    assert!(fs::read(&paths.active).unwrap() == original);
    assert!(!paths.removed.exists());
    vault::publish(&paths.removed, b"conflict", true).unwrap();
    assert_eq!(
        store.credential_list(id).err(),
        Some(Fault::RecoveryConflict)
    );
    assert_eq!(
        store.credential_recovery(id).err(),
        Some(Fault::RecoveryConflict)
    );
    assert!(
        store
            .change_project(id, Open, &ProjectAction::Remove)
            .is_err()
    );
    assert!(!store.project(id).unwrap().removed);
    assert!(fs::read(&paths.active).unwrap() == original);
    assert!(fs::read(&paths.removed).unwrap() == b"conflict");
}

#[test]
fn p22_restart_between_detach_and_index_commit_and_during_restore() {
    let (_tmp, store, id) = fixture();
    create(&store, id, "first").unwrap();
    let paths = Paths::new(&store, id);
    store
        .change_project(id, Open, &ProjectAction::Close)
        .unwrap();
    inject("projects", Cut::Replace, || {
        assert!(
            store
                .change_project(id, Closed, &ProjectAction::Remove)
                .is_err()
        );
    });
    assert!(!store.project(id).unwrap().removed && paths.removed.exists());
    let store = store.restarted();
    store.require_vault().unwrap();
    store
        .change_project(id, Closed, &ProjectAction::Reopen)
        .unwrap();
    assert_eq!(
        store.credential_list(id).err(),
        Some(Fault::RestoreRequired)
    );
    let review = store.credential_recovery(id).unwrap().unwrap();
    inject(DIR, Cut::DirectoryTwice, || {
        assert_eq!(
            store
                .restore_credentials(id, &review.revision, Restore::Restore)
                .err(),
            Some(Fault::DurabilityUncertain)
        );
    });
    assert!(!paths.active.exists() && paths.removed.exists());
    let store = store.restarted();
    store.require_vault().unwrap();
    assert_eq!(
        store.credential_list(id).err(),
        Some(Fault::RestoreRequired)
    );
    assert_eq!(
        store
            .restore_credentials(id, &review.revision, Restore::Restore)
            .err(),
        Some(Fault::StaleRevision)
    );
    let review = store.credential_recovery(id).unwrap().unwrap();
    store
        .restore_credentials(id, &review.revision, Restore::Restore)
        .unwrap();
    check_value(&store, id, "first");
}

#[test]
fn p22_register_never_trusts_an_active_file_left_by_an_older_removal() {
    let (_tmp, store, id) = fixture();
    create(&store, id, "first").unwrap();
    let paths = Paths::new(&store, id);
    remove(&store, id).unwrap();
    fs::rename(&paths.removed, &paths.active).unwrap();
    let project = store.project(id).unwrap();
    fs::remove_dir(&project.path).unwrap();
    fs::create_dir(&project.path).unwrap();
    inject(DIR, Cut::Replace, || {
        assert!(store.register(&project.path).is_err());
    });
    assert!(store.project(id).unwrap().removed);
    reselect(&store, id);
    assert!(paths.removed.exists() && !paths.active.exists());
    assert_eq!(
        store.credential_list(id).err(),
        Some(Fault::RestoreRequired)
    );
}

#[test]
fn p11_total_file_limit_and_concurrent_replacement_leave_original_intact() {
    let (_tmp, store, id) = fixture();
    let rev = create(&store, id, "first").unwrap().revision;
    let path = Paths::new(&store, id).active;
    let before = fs::read(&path).unwrap();
    let result = store.edit_credentials(id, rev, |book| {
        for i in 0..64 {
            let mut f = fields(&format!("body-{i}"));
            f.inject = Inject::Body;
            f.key = None;
            book.create(book.revision, f, Input::Text("x".repeat(65536).into()))?;
        }
        Ok(())
    });
    assert_eq!(result.err(), Some(Fault::Limit));
    assert!(fs::read(&path).unwrap() == before);
    let result = store.edit_credentials(id, rev, |book| {
        book.clear(rev)?;
        fs::write(&path, b"externally changed").unwrap();
        Ok(())
    });
    assert_eq!(result.err(), Some(Fault::StaleRevision));
    assert!(fs::read(&path).unwrap() == b"externally changed");
}
