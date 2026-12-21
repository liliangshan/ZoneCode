//! M2.2: inject failures only inside the test worker and inspect real files after releasing the lease.
use super::*;
use std::{io::Write, sync::Barrier, thread};

/// Build a disposable project without opening the desktop application's data directory.
fn fixture() -> (tempfile::TempDir, Store, Uuid) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let id = store
        .register(&folder(tmp.path(), "source").unwrap())
        .unwrap()
        .project_id;
    (tmp, store, id)
}

/// Resolve the fixture's main area for intentional interruptions outside the store API.
fn main_dir(store: &Store, id: Uuid) -> PathBuf {
    store
        .root
        .join("sessions")
        .join(id.to_string())
        .join("main")
}

/// Use distinct upstream names so the catalog join is observable across a restart.
fn provider(name: &str) -> ProviderInput {
    ProviderInput {
        id: Uuid::new_v4(),
        name: name.into(),
        protocol: Protocol::Anthropic,
        models: vec![format!("{name}/model")],
    }
}

/// Create a valid multiline event whose encoded JSONL record still occupies one physical line.
fn event(sequence: u64) -> Event {
    Event {
        sequence,
        message_id: format!("message-{sequence}"),
        segment_id: None,
        request_trace: None,
        image_result: None,
        usage: None,
        created_at: sequence,
        role: "user".into(),
        text: format!("消息\n{sequence}"),
        result_id: None,
        attachments: vec![],
    }
}

/// Read through the production visitor; assert the complete event order, not just the line count.
fn sequences(session: &Session<'_>) -> Vec<u64> {
    let mut events = vec![];
    session
        .visit_events(|row| events.push(row.sequence))
        .unwrap();
    events
}

/// Simulate a process stopping inside a UTF-8 character, then capture the exact recovery input.
fn interrupt(path: &Path) -> Vec<u8> {
    let mut stream = OpenOptions::new().append(true).open(path).unwrap();
    stream.write_all(b"{\"text\":\"\xe6\xb6").unwrap();
    stream.sync_all().unwrap();
    fs::read(path).unwrap()
}

#[test]
fn z32_poisoned_writer_preserves_original_and_isolates_peer() {
    let (_tmp, store, id) = fixture();
    let session = store.session(id, Area::Main).unwrap();
    let path = main_dir(&store, id).join("queue.json");
    let bytes = fs::read(&path).unwrap();
    let mut next = session.queue().unwrap();
    next.version += 1;
    let writer = store.session_writer(id, Area::Main).unwrap();
    assert!(
        thread::spawn(move || {
            let _hold = writer.lock().unwrap();
            panic!("synthetic writer interruption");
        })
        .join()
        .is_err()
    );
    assert_eq!(session.save_queue(&next), Err(Error::Io));
    assert_eq!(session.append(&[event(1)]), Err(Error::Io));
    assert!(bytes == fs::read(&path).unwrap());
    let peer = store.session(id, Area::Parallel).unwrap();
    let mut other = peer.queue().unwrap();
    other.version += 1;
    peer.save_queue(&other).unwrap();
    assert_eq!(peer.queue().unwrap().version, other.version);
}

/// A second handle cannot observe a queue in the middle of a publication.
/// The other area is independent. Recovery reads the disk, not the UI baseline.
#[test]
fn queue_reader_waits_for_its_area_writer() {
    use std::{sync::mpsc, time::Duration};
    let (_tmp, store, id) = fixture();
    let session = store.session(id, Area::Main).unwrap();
    let mut next = session.queue().unwrap();
    next.version += 1;
    let writer = store.session_writer(id, Area::Main).unwrap();
    let guard = lock(&writer).unwrap();
    let (started, start) = mpsc::sync_channel(0);
    let (finished, done) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| {
            let reader = store.session(id, Area::Main).unwrap();
            started.send(()).unwrap();
            finished.send(reader.queue().map(|q| q.version)).unwrap();
        });
        start.recv_timeout(Duration::from_secs(3)).unwrap();
        let early = done.recv_timeout(Duration::from_millis(100));
        let other = store.session(id, Area::Parallel).unwrap().queue().unwrap();
        assert_ne!(other.queue_id, next.queue_id);
        atomic::write(&main_dir(&store, id).join("queue.json"), &next).unwrap();
        drop(guard);
        assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
        assert_eq!(
            done.recv_timeout(Duration::from_secs(3)),
            Ok(Ok(next.version))
        );
    });
    next.version += 1;
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || session
            .save_barrier(&next)),
        Error::DurabilityUncertain
    );
    assert_eq!(session.queue().unwrap().version, next.version);
    assert_eq!(session.view_snapshot().unwrap().0.version, next.version - 1);
    session.confirm_queue(&next).unwrap();
    assert_eq!(session.view_snapshot().unwrap().0.version, next.version);
}

/// Staging must not change the live name; cancellation removes only the temporary file.
#[test]
fn stage_beside_destination_without_publishing() {
    let (_tmp, store, id) = fixture();
    let dir = main_dir(&store, id);
    let path = dir.join("draft.json");
    let old = fs::read(&path).unwrap();
    let initial = names(&dir);
    let mut next = store.session(id, Area::Main).unwrap().draft().unwrap();
    next.text = "new".into();
    let staged = atomic::json(&path, &next).unwrap();
    let pending = names(&dir);
    let added: Vec<_> = pending.difference(&initial).collect();
    assert_eq!(added.len(), 1);
    assert_eq!(read::<Draft>(&dir.join(added[0])).unwrap().text, "new");
    assert_eq!(fs::read(&path).unwrap(), old);
    drop(staged);
    assert_eq!(names(&dir), initial);
    assert_eq!(
        atomic::json(&path, &next).unwrap().create(),
        Err(Error::InvalidData)
    );
    assert_eq!(fs::read(&path).unwrap(), old);
}

/// A full disk or a failed rename cannot acknowledge a draft clear or a queue/result update.
#[test]
fn failed_snapshots_keep_draft_resources_queue_and_reports() {
    let (tmp, store, id) = fixture();
    let session = store.session(id, Area::Main).unwrap();
    let dir = main_dir(&store, id);
    let resource = session.store_attachment("x".into(), b"attachment").unwrap();
    session
        .save_draft(0, "keep".into(), vec![resource.clone()])
        .unwrap();
    let mut queue = session.queue().unwrap();
    queue.version += 1;
    queue.items.push(serde_json::json!({"id":"preserved"}));
    queue.results.push(serde_json::json!({"executionId":"one"}));
    queue.pending_reports = queue.results.clone();
    session.save_queue(&queue).unwrap();
    let before = names(&dir);
    let draft = fs::read(dir.join("draft.json")).unwrap();
    let prior = fs::read(dir.join("queue.json")).unwrap();
    queue.version += 1;
    queue.items.clear();
    queue.pending_reports.clear();
    for (step, expected) in [
        (Fault::Full, Error::StorageFull),
        (Fault::Replace, Error::Io),
    ] {
        assert_eq!(
            failing("draft.json", step, || session.save_draft(
                1,
                String::new(),
                vec![]
            )),
            expected
        );
        assert_eq!(
            failing("queue.json", step, || session.save_queue(&queue)),
            expected
        );
        assert_eq!(
            failing("attachments", step, || session
                .store_attachment("bad".into(), b"new")),
            expected
        );
        assert_eq!(fs::read(dir.join("draft.json")).unwrap(), draft);
        assert_eq!(fs::read(dir.join("queue.json")).unwrap(), prior);
        check(&dir.join("attachments"), &[&resource.id.to_string()]);
        assert_eq!(names(&dir), before);
    }
    drop(store);
    let reopened = Store::open(&tmp.path().join("data")).unwrap();
    let session = reopened.session(id, Area::Main).unwrap();
    let old = session.draft().unwrap();
    assert_eq!((old.revision, old.text.as_str()), (1, "keep"));
    assert_eq!(
        session.attachment(&old.attachments[0]).unwrap(),
        b"attachment"
    );
    let committed = session.queue().unwrap();
    assert_eq!(committed.version, 2);
    assert_eq!(committed.items[0]["id"], "preserved");
    assert_eq!(committed.results, committed.pending_reports);
    assert_eq!(committed.pending_reports[0]["executionId"], "one");
}

/// Failure after a move is not a success receipt and must not trigger destructive cleanup.
#[test]
fn late_barrier_failure_keeps_visible_project_and_complete_files() {
    let (tmp, store, id) = fixture();
    let source = folder(tmp.path(), "second").unwrap();
    assert_eq!(
        failing("projects", Fault::Directory, || store.register(&source)),
        Error::DurabilityUncertain
    );
    let other = store.register(&source).unwrap();
    for area in [Area::Main, Area::Parallel] {
        assert_eq!(
            store
                .session(other.project_id, area)
                .unwrap()
                .queue()
                .unwrap()
                .version,
            1
        );
    }
    let main = store.session(id, Area::Main).unwrap();
    assert_eq!(
        failing("draft.json", Fault::Directory, || main.save_draft(
            0,
            "visible".into(),
            vec![]
        )),
        Error::DurabilityUncertain
    );
    assert_eq!(main.draft().unwrap().text, "visible");
    assert_eq!(
        main.save_draft(0, String::new(), vec![]),
        Err(Error::StaleRevision)
    );
    assert_eq!(
        failing("models.json", Fault::Directory, || store
            .add_provider(provider("visible"))),
        Error::DurabilityUncertain
    );
    assert_eq!(store.catalog().unwrap().models[0].model_id, "visible/model");
}

/// A failed first-use publication is retryable; subsequent failures preserve both old files byte for byte.
#[test]
fn catalog_stages_both_files_and_rolls_back_second_move() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let dir = root.join("models");
    assert_eq!(
        failing("models.json", Fault::Replace, || Store::open(&root)),
        Error::Io
    );
    check(&dir, &[]);
    let store = Store::open(&root).unwrap();
    store.add_provider(provider("original")).unwrap();
    let providers = fs::read(dir.join("providers.json")).unwrap();
    let models = fs::read(dir.join("models.json")).unwrap();
    for (target, step, expected) in [
        ("models.json", Fault::Full, Error::StorageFull),
        (".bak", Fault::Full, Error::StorageFull),
        ("providers.json", Fault::Replace, Error::Io),
        (
            "providers.json",
            Fault::Directory,
            Error::DurabilityUncertain,
        ),
        ("models.json", Fault::Replace, Error::Io),
    ] {
        assert_eq!(
            failing(target, step, || store.add_provider(provider("no"))),
            expected
        );
        assert_eq!(fs::read(dir.join("providers.json")).unwrap(), providers);
        assert_eq!(fs::read(dir.join("models.json")).unwrap(), models);
        check(&dir, &["providers.json", "models.json"]);
    }
    drop(store);
    let reopened = Store::open(&root).unwrap();
    let data = reopened.catalog().unwrap();
    assert_eq!(data.providers.len(), 1);
    assert_eq!(data.models[0].model_id, "original/model");
}

/// Recreate a crash between the two moves; never use an unrelated backup or expose half a revision.
#[test]
fn interrupted_catalog_matches_only_the_pending_revision() {
    let (tmp, store, _) = fixture();
    store.add_provider(provider("old")).unwrap();
    let dir = store.root.join("models");
    let path = dir.join("providers.json");
    let old = fs::read(&path).unwrap();
    drop(store);
    let revision = Uuid::new_v4();
    let mut pending: serde_json::Value = serde_json::from_slice(&old).unwrap();
    pending["revision"] = serde_json::json!(revision);
    pending["providers"][0]["name"] = "new".into();
    fs::write(&path, pending.to_string()).unwrap();
    let saved = dir.join(format!(".providers.{revision}.bak"));
    fs::write(&saved, pending.to_string()).unwrap();
    let reopened = Store::open(&tmp.path().join("data")).unwrap();
    assert!(matches!(reopened.catalog(), Err(Error::InvalidData)));
    assert_eq!(fs::read_to_string(&path).unwrap(), pending.to_string());
    fs::write(&saved, &old).unwrap();
    assert_eq!(reopened.catalog().unwrap().providers[0].name, "old");
    assert_eq!(fs::read(&path).unwrap(), old);
    assert!(!saved.exists());
}

/// Start simultaneous area and project updates; stale handles must lose a same-version race.
#[test]
fn parallel_area_saves_merge_project_and_serialize_shared_handles() {
    let (tmp, store, id) = fixture();
    let start = Barrier::new(2);
    thread::scope(|scope| {
        for area in [Area::Main, Area::Parallel] {
            let (store, start) = (&store, &start);
            scope.spawn(move || {
                let session = store.session(id, area).unwrap();
                start.wait();
                let prefs = AreaPreferences {
                    permission_mode: Some(area.name().into()),
                    ..Default::default()
                };
                store.set_area_preferences(id, area, prefs).unwrap();
                let mut queue = session.queue().unwrap();
                queue.version += 1;
                queue.paused = Some(area.name().into());
                session.save_queue(&queue).unwrap();
                session.save_draft(0, area.name().into(), vec![]).unwrap();
                session.append(&[event(1)]).unwrap();
            });
        }
    });
    let save = |text: &str| {
        let session = store.session(id, Area::Main).unwrap();
        let revision = session.draft().unwrap().revision;
        start.wait();
        session.save_draft(revision, text.into(), vec![])
    };
    let (left, right) = thread::scope(|scope| {
        let a = scope.spawn(|| save("first"));
        let b = scope.spawn(|| save("second"));
        (a.join().unwrap(), b.join().unwrap())
    });
    let winner = match (left, right) {
        (Ok(2), Err(Error::StaleRevision)) => "first",
        (Err(Error::StaleRevision), Ok(2)) => "second",
        other => panic!("expected one draft receipt, got {other:?}"),
    };
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let row = store.project(id).unwrap();
    assert_eq!(row.main.permission_mode.as_deref(), Some("main"));
    assert_eq!(row.parallel.permission_mode.as_deref(), Some("parallel"));
    for (area, text) in [(Area::Main, winner), (Area::Parallel, "parallel")] {
        let session = store.session(id, area).unwrap();
        assert_eq!(session.draft().unwrap().text, text);
        assert_eq!(
            session.queue().unwrap().paused.as_deref(),
            Some(area.name())
        );
        assert_eq!(sequences(&session), [1]);
    }
}

/// A torn UTF-8 tail cannot hide the prefix. A failed backup or replacement must leave the source intact.
#[test]
fn torn_tail_is_backed_up_before_repair_and_survives_restart() {
    let (tmp, store, id) = fixture();
    let dir = main_dir(&store, id);
    let path = dir.join("messages.jsonl");
    let main = store.session(id, Area::Main).unwrap();
    main.append(&[event(1), event(2)]).unwrap();
    let prefix = fs::read(&path).unwrap();
    let original = interrupt(&path);
    let before = names(&dir);
    assert_eq!(sequences(&main), [1, 2]);
    assert_eq!(names(&dir), before);
    for (target, step, expected) in [
        (".bak", Fault::Full, Error::StorageFull),
        (".bak", Fault::Replace, Error::Io),
        (".bak", Fault::Directory, Error::DurabilityUncertain),
        ("messages.jsonl", Fault::Replace, Error::Io),
    ] {
        assert_eq!(failing(target, step, || main.append(&[event(3)])), expected);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(sequences(&main), [1, 2]);
    }
    main.append(&[event(3)]).unwrap();
    let backups = names(&dir);
    let copies: Vec<_> = backups.difference(&before).collect();
    assert_eq!(copies.len(), 3);
    for name in copies {
        assert!(name.starts_with("messages.jsonl.") && name.ends_with(".bak"));
        assert_eq!(fs::read(dir.join(name)).unwrap(), original);
    }
    assert!(fs::read(&path).unwrap().starts_with(&prefix));
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let main = store.session(id, Area::Main).unwrap();
    main.append(&[event(4)]).unwrap();
    assert_eq!(sequences(&main), [1, 2, 3, 4]);
    assert_eq!(names(&dir), backups);
    assert!(sequences(&store.session(id, Area::Parallel).unwrap()).is_empty());
}

/// A valid event lacking only LF is still readable; a visitor can append without changing its read horizon.
#[test]
fn complete_last_record_is_not_discarded_or_replayed() {
    let (_tmp, store, id) = fixture();
    let dir = main_dir(&store, id);
    let path = dir.join("messages.jsonl");
    let original = serde_json::to_vec(&event(1)).unwrap();
    fs::write(&path, &original).unwrap();
    let main = store.session(id, Area::Main).unwrap();
    assert_eq!(sequences(&main), [1]);
    assert_eq!(fs::read(&path).unwrap(), original);
    main.append(&[event(2)]).unwrap();
    let mut seen = vec![];
    main.visit_events(|row| {
        seen.push(row.sequence);
        if row.sequence == 1 {
            main.append(&[event(3)]).unwrap();
        }
    })
    .unwrap();
    assert_eq!(seen, [1, 2]);
    assert_eq!(sequences(&main), [1, 2, 3]);
}

/// A newline commits a record boundary: even with a later torn tail, interior corruption is not repairable.
#[test]
fn damaged_middle_or_terminated_end_blocks_append() {
    let (_tmp, store, id) = fixture();
    let dir = main_dir(&store, id);
    let path = dir.join("messages.jsonl");
    let main = store.session(id, Area::Main).unwrap();
    main.append(&[event(1)]).unwrap();
    let initial = names(&dir);
    let mut broken = fs::read(&path).unwrap();
    broken.extend_from_slice(b"{broken}\n");
    for suffix in [vec![], serde_json::to_vec(&event(3)).unwrap()] {
        if !suffix.is_empty() {
            broken.extend(suffix);
            broken.extend_from_slice(b"\n{\"tail\":");
        }
        fs::write(&path, &broken).unwrap();
        let mut seen = vec![];
        assert_eq!(
            main.visit_events(|row| seen.push(row.sequence)),
            Err(Error::InvalidData)
        );
        assert_eq!(seen, [1]);
        assert_eq!(main.append(&[event(4)]), Err(Error::InvalidData));
        assert_eq!(fs::read(&path).unwrap(), broken);
        assert_eq!(names(&dir), initial);
    }
}

/// Newer schemas are neither empty nor writable, including a future record missing its trailing LF.
#[test]
fn future_formats_are_never_overwritten_or_implicitly_repaired() {
    let (tmp, store, id) = fixture();
    let main = store.session(id, Area::Main).unwrap();
    let dir = main_dir(&store, id);
    let mut queue = main.queue().unwrap();
    queue.version += 1;
    let context = main.context().unwrap();
    let future = br#"{"schemaVersion":2,"futureOnly":"preserve"}"#;
    let project = store.root.join(format!("projects/{id}.json"));
    let models = store.root.join("models");
    let before = names(&dir);
    for name in ["draft.json", "context.json", "queue.json", "messages.jsonl"] {
        fs::write(dir.join(name), future).unwrap();
    }
    assert_eq!(
        main.save_draft(0, String::new(), vec![]),
        Err(Error::UnsupportedVersion)
    );
    assert_eq!(main.save_context(&context), Err(Error::UnsupportedVersion));
    assert_eq!(main.save_queue(&queue), Err(Error::UnsupportedVersion));
    assert_eq!(main.append(&[event(1)]), Err(Error::UnsupportedVersion));
    assert_eq!(
        main.visit_events(|_| panic!("unexpected event")),
        Err(Error::UnsupportedVersion)
    );
    assert_eq!(names(&dir), before);
    for name in ["draft.json", "context.json", "queue.json", "messages.jsonl"] {
        assert_eq!(fs::read(dir.join(name)).unwrap(), future);
    }
    for name in ["providers.json", "models.json"] {
        let file = models.join(name);
        let old = fs::read(&file).unwrap();
        fs::write(&file, future).unwrap();
        assert_eq!(
            store.add_provider(provider("bad")),
            Err(Error::UnsupportedVersion)
        );
        assert_eq!(fs::read(&file).unwrap(), future);
        fs::write(file, old).unwrap();
    }
    fs::write(&project, future).unwrap();
    assert_eq!(
        store.set_area_preferences(id, Area::Main, AreaPreferences::default()),
        Err(Error::UnsupportedVersion)
    );
    assert_eq!(
        store.register(&tmp.path().join("source")),
        Err(Error::UnsupportedVersion)
    );
    assert_eq!(fs::read(&project).unwrap(), future);
    check(
        &store.root.join("projects"),
        &[".writer.lock", &format!("{id}.json")],
    );
}
