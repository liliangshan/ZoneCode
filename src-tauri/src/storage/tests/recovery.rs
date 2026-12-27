//! Recovery uses the same temporary root and versioned files as the desktop, never the user's store.
use super::*;
use serde_json::{Value, json};
use std::io::Write;

/// Register an empty source folder next to an independent application data root.
fn fixture() -> (tempfile::TempDir, Store, Project) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let project = store
        .register(&folder(tmp.path(), "source").unwrap())
        .unwrap();
    (tmp, store, project)
}

/// Write only a fixture project configuration, without invoking any lifecycle operations.
fn save_project(store: &Store, project: &Project) {
    write(
        &store
            .root
            .join(format!("projects/{}.json", project.project_id)),
        project,
    )
    .unwrap();
}

/// Return an area inside the temporary root for controlled file damage and byte comparisons.
fn directory(store: &Store, project: &Project, area: Area) -> PathBuf {
    store
        .root
        .join("sessions")
        .join(project.project_id.to_string())
        .join(area.name())
}

/// Represent a transcript event with a result reference independent of its visible text.
fn event(n: u64, id: &str, role: &str, text: &str, result: Option<&str>) -> Event {
    Event {
        sequence: n,
        message_id: id.into(),
        segment_id: None,
        request_trace: None,
        image_result: None,
        usage: None,
        created_at: n,
        role: role.into(),
        text: text.into(),
        result_id: result.map(str::to_owned),
        attachments: vec![],
    }
}

/// Set up a previously committed queue revision with a known identity.
fn commit(session: &Session<'_>, edit: impl FnOnce(&mut Queue)) -> Queue {
    let mut queue = session.queue().unwrap();
    edit(&mut queue);
    queue.version += 1;
    session.save_queue(&queue).unwrap();
    queue
}

/// An empty queue stays empty even if a historical user message, draft or receipt looks executable.
#[test]
fn history_and_draft_never_become_dispatch_inputs() {
    let (tmp, store, project) = fixture();
    let id = project.project_id;
    let main = store.session(id, Area::Main).unwrap();
    main.append(&[event(1, "old", "user", "/run once", None)])
        .unwrap();
    main.save_draft(0, "draft only".into(), vec![]).unwrap();
    main.save_context(&Context {
        schema_version: SCHEMA,
        generation: 7,
        resume_id: Some("native-only-context".into()),
    })
    .unwrap();
    let saved = commit(&main, |q| {
        q.submissions
            .push(json!({"submissionId":"already-received"}))
    });
    let path = directory(&store, &project, Area::Main).join("queue.json");
    let before = fs::read(&path).unwrap();
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    assert_eq!(startup.areas.len(), 2);
    let prepared = startup.areas[&(id, Area::Main)].as_ref().unwrap();
    assert_eq!(prepared.cwd, project.path);
    assert_eq!(prepared.context.generation, 7);
    assert_eq!(prepared.queue_id, saved.queue_id);
    let view = startup.view(&store, id, Area::Main).unwrap();
    assert_eq!(view.messages.len(), 1);
    assert_eq!(view.messages[0].segments[0].text, "/run once");
    assert_eq!(view.draft.text, "draft only");
    assert!(view.queue.items.is_empty() && view.queue.paused.is_none());
    let wire = serde_json::to_string(&view).unwrap();
    assert!(!wire.contains("native-only-context") && !wire.contains("already-received"));
    assert_eq!(fs::read(path).unwrap(), before);
    assert!(
        startup
            .view(&store, id, Area::Parallel)
            .unwrap()
            .messages
            .is_empty()
    );
}

/// A claimed or written head stays in place for review. Repeated recovery must not bump revisions again.
#[test]
fn interrupted_heads_are_held_once_and_other_area_keeps_manual_pause() {
    let (_tmp, store, project) = fixture();
    let id = project.project_id;
    let head = Uuid::new_v4();
    let main = store.session(id, Area::Main).unwrap();
    let other = store.session(id, Area::Parallel).unwrap();
    let original = commit(&main, |q| {
        q.head = Some(head);
        q.items = vec![
            json!({"itemId":head,"state":"dispatching","phase":"claimed","executionId":"old","text":"one","revision":4}),
            json!({"itemId":"two","state":"waiting","revision":1,"text":"two"}),
        ];
        q.submissions.push(json!({"submissionId":"existing"}));
    });
    commit(&other, |q| {
        q.paused = Some("manual".into());
        q.items = vec![
            json!({"itemId":"x","state":"running","phase":"written","executionId":"remote-x","revision":8,"text":"parallel"}),
        ];
    });
    main.append(&[event(
        1,
        "looks-finished",
        "assistant",
        "success",
        Some("old"),
    )])
    .unwrap();
    for _ in 0..2 {
        let startup = store.recover_open().unwrap();
        let current = main.queue().unwrap();
        assert_eq!(current.head, Some(head));
        assert_eq!(current.version, original.version + 1);
        assert_eq!(current.paused.as_deref(), Some("unknown"));
        assert_eq!(current.items[0]["state"], "unknown");
        assert_eq!(current.items[0]["revision"], 5);
        assert_eq!(current.items[0]["executionId"], "old");
        assert_eq!(current.items[1], original.items[1]);
        assert_eq!(current.submissions, original.submissions);
        assert!(current.results.is_empty() && current.pending_reports.is_empty());
        let parallel = startup.view(&store, id, Area::Parallel).unwrap();
        assert_eq!(parallel.queue.paused.as_deref(), Some("manual"));
        assert_eq!(parallel.queue.items[0].state, "unknown");
        assert_eq!(parallel.queue.items[0].text, "parallel");
    }
}

/// Use failure precedence to verify directory, model, context, queue and lazy history checks, in order.
#[test]
fn recovery_order_is_area_scoped_and_history_is_lazy() {
    let (_tmp, store, mut project) = fixture();
    let id = project.project_id;
    let dir = directory(&store, &project, Area::Main);
    let saved = fs::read(dir.join("context.json")).unwrap();
    let queue = fs::read(dir.join("queue.json")).unwrap();
    fs::write(dir.join("context.json"), br#"{"schemaVersion":2}"#).unwrap();
    fs::write(dir.join("queue.json"), "bad").unwrap();
    fs::write(dir.join("messages.jsonl"), "broken\n").unwrap();
    project.main.normal_model_id = Some(Uuid::new_v4());
    save_project(&store, &project);
    fs::remove_dir(&project.path).unwrap();
    assert!(matches!(
        store.recover_project(id),
        Err(Error::InvalidDirectory)
    ));
    fs::create_dir(&project.path).unwrap();
    let startup = store.recover_open().unwrap();
    assert!(matches!(
        startup.areas[&(id, Area::Main)],
        Err(Error::InvalidReference)
    ));
    assert!(startup.areas[&(id, Area::Parallel)].is_ok());
    project.main.normal_model_id = None;
    save_project(&store, &project);
    assert!(matches!(
        store.recover_open().unwrap().areas[&(id, Area::Main)],
        Err(Error::UnsupportedVersion)
    ));
    fs::write(dir.join("context.json"), saved).unwrap();
    assert!(matches!(
        store.recover_open().unwrap().areas[&(id, Area::Main)],
        Err(Error::InvalidData)
    ));
    assert_eq!(fs::read(dir.join("queue.json")).unwrap(), b"bad");
    fs::write(dir.join("queue.json"), queue).unwrap();
    let startup = store.recover_open().unwrap();
    assert!(startup.areas[&(id, Area::Main)].is_ok());
    assert!(matches!(
        startup.view(&store, id, Area::Main),
        Err(Error::InvalidData)
    ));
    assert!(startup.view(&store, id, Area::Parallel).is_ok());
}

/// Match both resultId and executionId, preserve identical text from distinct runs, and never modify JSONL.
#[test]
fn rebuild_is_idempotent_across_views_and_restarts() {
    let (tmp, store, project) = fixture();
    let id = project.project_id;
    let main = store.session(id, Area::Main).unwrap();
    main.append(&[
        event(1, "user", "user", "same", None),
        event(2, "a", "assistant", "early", Some("r1")),
        event(3, "a", "assistant", "same", Some("e1")),
        event(4, "dup", "assistant", "same", Some("r1")),
        event(5, "empty", "assistant", "", Some("e3")),
    ])
    .unwrap();
    let dir = directory(&store, &project, Area::Main);
    let history = dir.join("messages.jsonl");
    OpenOptions::new()
        .append(true)
        .open(&history)
        .unwrap()
        .write_all(b"{\"sequence\":6,")
        .unwrap();
    let before = fs::read(&history).unwrap();
    commit(&main, |q| {
        let missing = json!({"executionId":"e2","resultId":"r2","status":"succeeded","text":"same","createdAt":22});
        q.results = vec![
            json!({"executionId":"e1","resultId":"r1","status":"succeeded","text":"same"}),
            missing.clone(),
            missing,
            json!({"executionId":"e3","status":"failed","text":"filled"}),
            json!({"executionId":"e4","status":"cancelled"}),
        ];
    });
    let rows = store.history(id, Area::Main).unwrap();
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[1].segments[0].text, "same");
    assert_eq!(rows[2].segments[0].text, "filled");
    assert_eq!(rows[3].segments[0].text, "same");
    assert_eq!(rows[3].created_at, 22);
    assert_eq!(rows[4].outcome, Some("cancelled"));
    let expected = serde_json::to_value(rows).unwrap();
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    for _ in 0..2 {
        let view = startup.view(&store, id, Area::Main).unwrap();
        assert_eq!(serde_json::to_value(view.messages).unwrap(), expected);
    }
    assert_eq!(fs::read(&history).unwrap(), before);
    assert!(names(&dir).iter().all(|name| !name.ends_with(".bak")));
}

/// Legacy rows stay text-only. A patch cannot erase usage or transfer it to a repeated result.
#[test]
fn usage_stays_on_one_reply_across_reopen_and_archive() {
    let (tmp, store, mut project) = fixture();
    let id = project.project_id;
    let main = store.session(id, Area::Main).unwrap();
    let mut reply = event(2, "answer", "assistant", "initial", Some("turn"));
    reply.usage = Some(crate::providers::Usage {
        input: Some(13),
        output: Some(7),
        cached: Some(0),
        cache_write: None,
    });
    let mut duplicate = event(4, "other", "assistant", "replay", Some("turn"));
    duplicate.usage = Some(crate::providers::Usage {
        input: Some(99),
        ..Default::default()
    });
    main.append(&[
        event(1, "old", "assistant", "without usage", None),
        reply,
        event(3, "answer", "assistant", "updated", Some("turn")),
        duplicate,
    ])
    .unwrap();
    let path = directory(&store, &project, Area::Main).join("messages.jsonl");
    let before = fs::read_to_string(&path).unwrap();
    assert!(!before.lines().next().unwrap().contains("\"usage\":"));
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    assert!(
        startup
            .view(&store, id, Area::Parallel)
            .unwrap()
            .messages
            .is_empty()
    );
    let rows = startup.view(&store, id, Area::Main).unwrap().messages;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].usage.is_none());
    assert_eq!(rows[1].segments[0].text, "updated");
    let expected = serde_json::to_value(rows).unwrap();
    assert_eq!(
        expected[1]["usage"],
        json!({"input":13,"output":7,"cached":0,"cacheWrite":null})
    );
    project.state = ProjectState::Archived;
    save_project(&store, &project);
    assert_eq!(
        serde_json::to_value(store.history(id, Area::Main).unwrap()).unwrap(),
        expected
    );
    assert_eq!(fs::read_to_string(path).unwrap(), before);
}

/// Neither a read-only transcript nor replay of unconfirmed reports requires a source, context or launch.
#[test]
fn archived_and_closed_projects_have_no_launch_candidate_or_writeback() {
    let (tmp, store, mut project) = fixture();
    let id = project.project_id;
    let session = store.session(id, Area::Main).unwrap();
    let saved = commit(&session, |q| {
        q.items
            .push(json!({"itemId":"untouched","state":"running","executionId":"third"}));
        for key in ["second", "first"] {
            q.results
                .push(json!({"executionId":key,"status":"succeeded","text":key}));
            q.pending_reports.push(json!({"executionId":key,"runId":key,"queueId":q.queue_id,"projectId":id,"chatArea":"main","binding":"original"}));
        }
    });
    let dir = directory(&store, &project, Area::Main);
    let queue = fs::read(dir.join("queue.json")).unwrap();
    project.state = ProjectState::Archived;
    save_project(&store, &project);
    fs::remove_dir(&project.path).unwrap();
    fs::remove_file(dir.join("context.json")).unwrap();
    fs::remove_file(dir.join("draft.json")).unwrap();
    let mut closed = store
        .register(&folder(tmp.path(), "second").unwrap())
        .unwrap();
    closed.state = ProjectState::Closed;
    save_project(&store, &closed);
    fs::remove_dir_all(directory(&store, &closed, Area::Main)).unwrap();
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    assert!(startup.areas.is_empty());
    assert!(store.recover_project(id).unwrap().is_none());
    assert!(store.recover_project(closed.project_id).unwrap().is_none());
    assert!(startup.view(&store, id, Area::Main).is_err());
    assert_eq!(store.history(id, Area::Main).unwrap().len(), 2);
    fs::remove_file(dir.join("messages.jsonl")).unwrap();
    for _ in 0..2 {
        let pending = store.pending_reports(id, Area::Main).unwrap();
        assert_eq!(
            pending
                .iter()
                .map(|p| p.execution_id.as_str())
                .collect::<Vec<_>>(),
            ["second", "first"]
        );
        for (entry, original) in pending.iter().zip(&saved.pending_reports) {
            assert_eq!(
                (entry.project_id, entry.chat_area, entry.queue_id),
                (id, Area::Main, saved.queue_id)
            );
            assert_eq!(&entry.envelope, original);
        }
    }
    assert_eq!(fs::read(dir.join("queue.json")).unwrap(), queue);
    assert!(
        store
            .pending_reports(id, Area::Parallel)
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .session(id, Area::Main)
            .unwrap()
            .save_draft(0, "no".into(), vec![])
            .is_err()
    );
}

/// A bad report cannot cross routes, consume a receipt or prevent an unrelated launch decision.
#[test]
fn invalid_outbox_does_not_change_queue_or_startup() {
    let (_tmp, store, project) = fixture();
    let id = project.project_id;
    let session = store.session(id, Area::Main).unwrap();
    let path = directory(&store, &project, Area::Main).join("queue.json");
    for bad in [
        json!({"executionId":"other"}),
        json!({"executionId":"one","runId":"other"}),
        json!({"executionId":"one","chatArea":"parallel"}),
        json!({"executionId":"one","queueId":Uuid::new_v4()}),
        json!({"executionId":"one","resultId":"wrong"}),
        json!({"executionId":"one","projectId":Uuid::new_v4()}),
    ] {
        // No save of this version leaves such a record behind, so the damage is done to the file.
        let mut queue = session.queue().unwrap();
        queue.results = vec![json!({"executionId":"one","status":"failed","resultId":"r1"})];
        queue.pending_reports = vec![bad];
        write(&path, &queue).unwrap();
        assert!(matches!(
            store.pending_reports(id, Area::Main),
            Err(Error::InvalidReference)
        ));
        assert!(store.recover_open().unwrap().areas[&(id, Area::Main)].is_ok());
        assert_eq!(
            session.queue().unwrap().pending_reports,
            queue.pending_reports
        );
    }
}

/// A failed pause cannot authorize the area. A subsequent cold start retries storage, not the task.
#[test]
fn failed_pause_keeps_original_queue_and_blocks_only_that_area() {
    let (_tmp, store, project) = fixture();
    let id = project.project_id;
    let session = store.session(id, Area::Main).unwrap();
    let queue = commit(&session, |q| {
        q.items
            .push(json!({"itemId":"a","state":"waiting","text":"do not send"}))
    });
    let error = failing("queue.json", Fault::Full, || {
        let mut startup = store.recover_open()?;
        assert!(startup.areas[&(id, Area::Parallel)].is_ok());
        startup.areas.remove(&(id, Area::Main)).unwrap()
    });
    assert_eq!(error, Error::StorageFull);
    assert_eq!(
        serde_json::to_value(session.queue().unwrap()).unwrap(),
        serde_json::to_value(queue).unwrap()
    );
    let startup = store.recover_open().unwrap();
    assert_eq!(
        startup
            .view(&store, id, Area::Main)
            .unwrap()
            .queue
            .paused
            .as_deref(),
        Some("restarted")
    );
}

/// A manual retry of a failed area rechecks the source without reclassifying live work in either area.
#[test]
fn retry_only_failed_preparation() {
    let (_tmp, store, project) = fixture();
    let id = project.project_id;
    fs::remove_dir(&project.path).unwrap();
    let mut startup = store.recover_open().unwrap();
    assert!(matches!(
        startup.areas[&(id, Area::Main)],
        Err(Error::InvalidDirectory)
    ));
    fs::create_dir(&project.path).unwrap();
    startup.retry_failed(&store, id, Area::Main).unwrap();
    assert!(startup.view(&store, id, Area::Main).is_ok());
    assert!(matches!(
        startup.areas[&(id, Area::Parallel)],
        Err(Error::InvalidDirectory)
    ));
    let main = store.session(id, Area::Main).unwrap();
    let saved = commit(&main, |q| {
        q.items
            .push(json!({"itemId":"new","state":"running","executionId":"live"}))
    });
    startup.retry_failed(&store, id, Area::Parallel).unwrap();
    startup.retry_failed(&store, id, Area::Main).unwrap();
    assert_eq!(main.queue().unwrap().version, saved.version);
    assert_eq!(main.queue().unwrap().items, saved.items);
    assert!(startup.view(&store, id, Area::Parallel).is_ok());
}

/// The IPC projection follows disk lifecycle, not stale eligibility. Archives expose no active state.
#[test]
fn display_rechecks_lifecycle_after_preparation() {
    let (_tmp, store, mut project) = fixture();
    let id = project.project_id;
    let main = store.session(id, Area::Main).unwrap();
    main.save_draft(0, "not in archives".into(), vec![])
        .unwrap();
    commit(&main, |queue| {
        queue
            .results
            .push(json!({"executionId":"done","status":"succeeded","text":"saved result"}));
        queue.items.push(json!({"itemId":"one","executionId":"done","state":"running","text":"already completed"}));
        queue
            .pending_reports
            .push(json!({"executionId":"done","binding":"never on IPC"}));
    });
    let startup = store.recover_open().unwrap();
    let display =
        || serde_json::to_value(startup.display(&store, id, Area::Main).unwrap()).unwrap();
    let open = display();
    assert_eq!(open["state"], "open");
    assert_eq!(open["draft"]["text"], "not in archives");
    assert_eq!(open["queue"]["items"], json!([]));
    assert!(!open.to_string().contains("never on IPC"));
    project.state = ProjectState::Archived;
    save_project(&store, &project);
    fs::remove_dir(&project.path).unwrap();
    let archived = display();
    assert_eq!(
        archived,
        json!({"state":"archived","projectId":id,"chatArea":"main","messages":open["messages"]})
    );
    assert_eq!(
        archived["messages"][0]["segments"][0]["text"],
        "saved result"
    );
    project.state = ProjectState::Closed;
    save_project(&store, &project);
    assert!(matches!(
        startup.display(&store, id, Area::Main),
        Err(Error::InvalidReference)
    ));
}

/// Do not coalesce different executions that happen to claim the same transcript message.
#[test]
fn ambiguous_transcript_identity_fails_only_display() {
    let (_tmp, store, project) = fixture();
    let id = project.project_id;
    let main = store.session(id, Area::Main).unwrap();
    main.append(&[
        event(1, "same", "assistant", "first", Some("one")),
        event(2, "same", "assistant", "second", Some("two")),
    ])
    .unwrap();
    assert!(store.recover_open().unwrap().areas[&(id, Area::Main)].is_ok());
    assert!(matches!(
        store.history(id, Area::Main),
        Err(Error::InvalidReference)
    ));
}

/// A result with two conflicting outcomes cannot silently select a winner or alter the original file.
#[test]
fn conflicting_executions_are_not_guessed() {
    let (_tmp, store, project) = fixture();
    let id = project.project_id;
    let session = store.session(id, Area::Main).unwrap();
    let saved = commit(&session, |q| {
        q.results = vec![
            json!({"executionId":"one","status":"succeeded"}),
            json!({"executionId":"one","status":"failed"}),
        ];
    });
    assert!(matches!(
        store.history(id, Area::Main),
        Err(Error::InvalidData)
    ));
    assert!(matches!(
        store.recover_open().unwrap().areas[&(id, Area::Main)],
        Err(Error::InvalidData)
    ));
    let current: Value = serde_json::to_value(session.queue().unwrap()).unwrap();
    assert_eq!(current, serde_json::to_value(saved).unwrap());
}
