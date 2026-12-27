//! Isolated storage contracts. Source directories and the app's private root are always siblings.
use super::*;
use std::{cell::Cell, collections::BTreeSet};

mod atomic_saves;
mod defaults;
mod profile;
mod projects;
mod recovery;
mod report_retirement;

/// File-operation boundaries controlled only by this unit-test build, never by production IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Full,
    FullThenQueueReplace,
    Replace,
    ReplaceTwice,
    ReplaceThenRead,
    Directory,
    DirectoryTwice,
    // First fail the replace barrier for queue.json, then its exact parent flush.
    QueueSyncTwice,
    QueueSyncTwiceAfterSave,
    QueueSyncThenRead,
    DirectoryThenRead,
    DirectoryAfterSave,
    ReadAfterSave,
    ReadAfterClaim,
    ReadTwiceAfterSave,
    FinalRead,
    FinalMissing,
    FinalDuplicate,
    FinalMalformed,
    FinalOwnerMissing,
    FinalOwnerChanged,
    FinalConflictingHead,
    FinalForeignFirst,
    FinalResultConflict,
    FinalDuplicateItem,
    ReplaceAfterSave,
    ReadTwice,
    Read,
}

thread_local! {
    /// Each worker injects one failure in a matching file or directory, isolated from other tests.
    static FAILURE: Cell<Option<(&'static str, Fault)>> = const { Cell::new(None) };
}

/// Consume the targeted fault at most once, allowing rollback to use the real filesystem.
pub(super) fn fault(path: &Path, step: Fault) -> bool {
    let Some((target, expected)) = FAILURE.get() else {
        return false;
    };
    if expected == Fault::FullThenQueueReplace && step == Fault::Full && path.ends_with(target) {
        FAILURE.set(Some(("queue.json", Fault::Replace)));
        return true;
    }
    if expected == Fault::ReplaceThenRead && step == Fault::Replace && path.ends_with(target) {
        FAILURE.set(Some((target, Fault::Read)));
        return true;
    }
    if matches!(expected, Fault::QueueSyncTwice | Fault::QueueSyncThenRead)
        && step == Fault::Directory
        && path.ends_with(target)
        && path.ends_with("queue.json")
    {
        if expected == Fault::QueueSyncTwice {
            let parent = target.strip_suffix("/queue.json").expect("area/queue.json");
            FAILURE.set(Some((parent, Fault::Directory)));
        } else {
            FAILURE.set(Some((target, Fault::Read)));
        }
        return true;
    }
    if expected == Fault::DirectoryThenRead
        && step == Fault::Directory
        && path.parent().is_some_and(|dir| dir.ends_with(target))
    {
        FAILURE.set(Some((target, Fault::Read)));
        return true;
    }
    let twice = matches!(
        (expected, step),
        (Fault::ReplaceTwice, Fault::Replace)
            | (Fault::ReadTwice, Fault::Read)
            | (Fault::DirectoryTwice, Fault::Directory)
    );
    if (step != expected && !twice)
        || !(path.ends_with(target)
            || path.parent().is_some_and(|dir| dir.ends_with(target))
            || (target == ".bak" && path.extension().is_some_and(|ext| ext == "bak")))
    {
        return false;
    }
    FAILURE.set(twice.then_some((target, step)));
    true
}

/// Inject only after a successful publication, independently of the original read fault.
pub(super) fn published(path: &Path) {
    if let Some((target, Fault::QueueSyncTwiceAfterSave)) = FAILURE.get()
        && path.ends_with(target)
    {
        FAILURE.set(Some((target, Fault::QueueSyncTwice)));
        return;
    }
    for (boundary, next) in [
        (Fault::ReadAfterSave, Fault::Read),
        (Fault::ReadAfterClaim, Fault::ReadAfterSave),
        (Fault::ReadTwiceAfterSave, Fault::ReadTwice),
        (Fault::ReplaceAfterSave, Fault::Replace),
        (Fault::DirectoryAfterSave, Fault::Directory),
    ] {
        if fault(path, boundary) {
            FAILURE.set(Some(("queue.json", next)));
            break;
        }
    }
}

/// Change the caller's final read only; never alter the queue used for admission.
pub(crate) fn arm_final_read(area: Area) {
    let path = Path::new(area.name()).join("queue.json");
    if fault(&path, Fault::FinalRead) {
        FAILURE.set(Some(("queue.json", Fault::Read)));
    }
}
pub(crate) fn final_receipt(area: Area, mut queue: Queue) -> Result<Queue> {
    let path = Path::new(area.name()).join("queue.json");
    if fault(&path, Fault::FinalOwnerMissing) {
        queue.submissions[0]["execution"] = serde_json::Value::Null;
    }
    if fault(&path, Fault::FinalOwnerChanged) {
        queue.submissions[0]["execution"]["executionId"] = uuid::Uuid::new_v4().to_string().into();
    }
    if fault(&path, Fault::FinalConflictingHead) {
        queue.head = Some(uuid::Uuid::new_v4());
    }
    if fault(&path, Fault::FinalForeignFirst) {
        // Match every phase/revision check but leave the admitted item second.
        let mut other = queue.items[0].clone();
        for field in ["itemId", "submissionId", "executionId"] {
            other[field] = uuid::Uuid::new_v4().to_string().into();
        }
        queue.items.insert(0, other);
    }
    if fault(&path, Fault::FinalResultConflict) {
        let row = &queue.items[0];
        queue.results.push(serde_json::json!({
            "executionId": row["executionId"], "itemId": row["itemId"], "status": "succeeded"
        }));
    }
    if fault(&path, Fault::FinalDuplicateItem) {
        let mut other = queue.submissions[0].clone();
        other["submissionId"] = uuid::Uuid::new_v4().to_string().into();
        queue.submissions.push(other);
    }
    if fault(&path, Fault::FinalMissing) {
        queue.submissions.clear();
    }
    if fault(&path, Fault::FinalDuplicate) {
        queue.submissions.push(queue.submissions[0].clone());
    }
    if fault(&path, Fault::FinalMalformed) {
        queue.submissions[0]["version"] = false.into();
    }
    Ok(queue)
}

pub(crate) fn inject(target: &'static str, step: Fault, operation: impl FnOnce()) {
    assert_eq!(FAILURE.replace(Some((target, step))), None);
    operation();
    assert_eq!(FAILURE.take(), None, "missed {target} at {step:?}");
}

/// Require that the real store reaches the intended operation, not some unrelated earlier failure.
pub(crate) fn failing<T>(
    target: &'static str,
    step: Fault,
    operation: impl FnOnce() -> Result<T>,
) -> Error {
    assert_eq!(FAILURE.replace(Some((target, step))), None);
    let result = operation();
    assert_eq!(FAILURE.take(), None, "missed {target} at {step:?}");
    result
        .err()
        .expect("failed write returned a success receipt")
}

/// List exact child names, including dotfiles, to catch unexpected databases and temporary files.
fn names(dir: &Path) -> BTreeSet<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

/// Compare a directory with its complete expected contents, independent of filesystem order.
fn check(dir: &Path, expected: &[&str]) {
    assert_eq!(
        names(dir),
        expected.iter().map(|s| s.to_string()).collect(),
        "{}",
        dir.display()
    );
}

/// A descriptor duplicated during process launch is not a store owner. Live area workers still
/// exclude a second writer, but the last store handle must release the lock before a cold reopen.
#[cfg(unix)]
#[test]
fn reopen_after_last_writer_with_duplicate_descriptor() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let store = Store::open(&root).unwrap();
    let worker = store.clone();
    let duplicate = store._lease.0.try_clone().unwrap();
    drop(store);
    assert!(matches!(Store::open(&root), Err(Error::InUse)));
    drop(worker);
    let reopened = Store::open(&root).unwrap();
    drop(duplicate);
    assert!(matches!(Store::open(&root), Err(Error::InUse)));
    drop(reopened);
    Store::open(&root).unwrap();
}

/// Check the data tree, identity of aliases and same-name directories, and lease release on restart.
#[test]
fn folder_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let first = tmp.path().join("one/website");
    let second = tmp.path().join("two/website");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    fs::write(tmp.path().join("file"), "fixture").unwrap();
    let store = Store::open(&root).unwrap();
    assert!(matches!(Store::open(&root), Err(Error::InUse)));
    assert!(matches!(
        Store::open(Path::new(".")),
        Err(Error::UnsafePath)
    ));
    assert!(store.register(&tmp.path().join("file")).is_err());
    assert!(store.register(&tmp.path().join("missing")).is_err());
    let a = store.register(&first).unwrap();
    let b = store.register(&second).unwrap();
    assert_ne!(a.project_id, b.project_id);
    assert_eq!(a.display_name, b.display_name);
    assert_eq!(store.register(&first.join("../website")).unwrap(), a);
    check(&first, &[]);
    check(&second, &[]);
    check(&root, &["projects", "models", "sessions"]);
    check(&root.join("models"), &["providers.json", "models.json"]);
    let ids = [a.project_id.to_string(), b.project_id.to_string()];
    check(
        &root.join("projects"),
        &[
            ".writer.lock",
            &format!("{}.json", ids[0]),
            &format!("{}.json", ids[1]),
        ],
    );
    check(&root.join("sessions"), &[&ids[0], &ids[1]]);
    for id in ids {
        let project = root.join("sessions").join(id);
        check(&project, &["main", "parallel"]);
        for area in ["main", "parallel"] {
            let dir = project.join(area);
            check(
                &dir,
                &[
                    "messages.jsonl",
                    "queue.json",
                    "context.json",
                    "draft.json",
                    "attachments",
                ],
            );
            check(&dir.join("attachments"), &[]);
        }
    }
    drop(store);
    let reopened = Store::open(&root).unwrap();
    assert_eq!(reopened.register(&first).unwrap(), a);
    assert_eq!(reopened.list_projects().unwrap().len(), 2);
}

/// Discovery is possible with an unavailable source folder and no model or session directories.
#[test]
fn project_index_is_self_contained() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let source = folder(tmp.path(), "source").unwrap();
    let store = Store::open(&root).unwrap();
    let original = store.register(&source).unwrap();
    fs::remove_dir(source).unwrap();
    for name in ["sessions", "models"] {
        fs::rename(root.join(name), tmp.path().join(name)).unwrap();
    }
    assert_eq!(store.list_projects().unwrap(), vec![original]);
    check(&root, &["projects"]);
    assert!(store.catalog().is_err());
    assert!(matches!(
        store.session(Uuid::new_v4(), Area::Main),
        Err(Error::UnknownProject)
    ));
}

/// Write every area-local resource type, restart, and verify the other area cannot consume its IDs.
#[test]
fn independent_area_files() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let source = folder(tmp.path(), "source").unwrap();
    let store = Store::open(&root).unwrap();
    let id = store.register(&source).unwrap().project_id;
    let main = store.session(id, Area::Main).unwrap();
    let other = store.session(id, Area::Parallel).unwrap();
    let resource = main
        .store_attachment("../same.txt".into(), b"main")
        .unwrap();
    assert!(matches!(
        other.save_draft(0, "wrong".into(), vec![resource.clone()]),
        Err(Error::InvalidReference)
    ));
    assert_eq!(
        main.save_draft(0, "first".into(), vec![resource.clone()])
            .unwrap(),
        1
    );
    let mut queue = main.queue().unwrap();
    queue.version += 1;
    queue.items.push(serde_json::json!({"text":"main"}));
    assert!(matches!(
        other.save_queue(&queue),
        Err(Error::StaleRevision)
    ));
    main.save_queue(&queue).unwrap();
    let second = other
        .store_attachment("../same.txt".into(), b"parallel")
        .unwrap();
    other.save_draft(0, "second".into(), vec![second]).unwrap();
    other
        .save_context(&Context {
            schema_version: SCHEMA,
            generation: 1,
            resume_id: Some("parallel".into()),
        })
        .unwrap();
    main.append(&[Event {
        sequence: 1,
        message_id: "one".into(),
        segment_id: None,
        request_trace: None,
        image_result: None,
        usage: None,
        created_at: 1,
        role: "user".into(),
        text: "main\nmessage".into(),
        result_id: None,
        attachments: vec![resource],
    }])
    .unwrap();
    drop(store);
    let reopened = Store::open(&root).unwrap();
    let main = reopened.session(id, Area::Main).unwrap();
    let other = reopened.session(id, Area::Parallel).unwrap();
    assert_eq!(main.queue().unwrap().queue_id, queue.queue_id);
    assert_eq!(main.queue().unwrap().items.len(), 1);
    assert_ne!(other.queue().unwrap().queue_id, queue.queue_id);
    assert!(other.queue().unwrap().items.is_empty());
    assert_eq!(main.context().unwrap().generation, 0);
    assert_eq!(
        other.context().unwrap().resume_id.as_deref(),
        Some("parallel")
    );
    assert_eq!(main.draft().unwrap().text, "first");
    assert_eq!(other.draft().unwrap().text, "second");
    for (session, value) in [(&main, "main"), (&other, "parallel")] {
        let draft = session.draft().unwrap();
        assert_eq!(
            session.attachment(&draft.attachments[0]).unwrap(),
            value.as_bytes()
        );
        let dir = root.join("sessions").join(id.to_string()).join(value);
        check(
            &dir.join("attachments"),
            &[&draft.attachments[0].id.to_string()],
        );
        assert!(!dir.join("same.txt").exists());
    }
    let mut texts = Vec::new();
    main.visit_events(|e| texts.push(e.text)).unwrap();
    assert_eq!(texts, ["main\nmessage"]);
    other
        .visit_events(|_| panic!("main message leaked into parallel"))
        .unwrap();
}

/// Models with identical upstream names remain distinct; both area choices survive project merges.
#[test]
fn model_references_and_area_preferences() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let store = Store::open(&root).unwrap();
    let project = store
        .register(&folder(tmp.path(), "project").unwrap())
        .unwrap();
    for protocol in [
        Protocol::Anthropic,
        Protocol::OpenaiCompatible,
        Protocol::V1Response,
    ] {
        let input = ProviderInput {
            id: Uuid::new_v4(),
            name: "Local".into(),
            protocol,
            models: vec!["one".into()],
        };
        let wire = serde_json::to_value(&input).unwrap();
        store.add_provider(input).unwrap();
        assert_eq!(
            serde_json::to_value(store.catalog().unwrap().visible().last().unwrap()).unwrap(),
            wire
        );
    }
    let catalog = store.catalog().unwrap();
    assert_eq!(catalog.models.len(), 3);
    let mut ids = vec![];
    for (area, model) in [Area::Main, Area::Parallel]
        .into_iter()
        .zip(&catalog.models)
    {
        let prefs = AreaPreferences {
            normal_model_id: Some(model.id),
            ..Default::default()
        };
        store
            .set_area_preferences(project.project_id, area, prefs)
            .unwrap();
        ids.push(model.id);
    }
    let invalid = AreaPreferences {
        normal_model_id: Some(Uuid::new_v4()),
        ..Default::default()
    };
    assert_eq!(
        store.set_area_preferences(project.project_id, Area::Main, invalid),
        Err(Error::InvalidReference)
    );
    drop(store);
    let reopened = Store::open(&root).unwrap();
    let saved = reopened.list_projects().unwrap().pop().unwrap();
    assert_ne!(ids[0], ids[1]);
    assert_eq!(saved.main.normal_model_id, Some(ids[0]));
    assert_eq!(saved.parallel.normal_model_id, Some(ids[1]));
    assert_eq!(reopened.catalog().unwrap().models[0].id, ids[0]);
    let visible = serde_json::to_string(&reopened.catalog().unwrap().visible()).unwrap();
    assert!(!visible.contains("credentialRef"));
    assert!(visible.contains("v1-response") && visible.contains("openai-compatible"));
    check(&root, &["projects", "models", "sessions"]);
}

/// Links to a source directory identify the same project; links inside managed storage are not followed.
#[cfg(unix)]
#[test]
fn reject_redirected_session() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let source = folder(tmp.path(), "source").unwrap();
    let alias = tmp.path().join("alias");
    symlink(&source, &alias).unwrap();
    let store = Store::open(&root).unwrap();
    let project = store.register(&source).unwrap();
    assert_eq!(store.register(&alias).unwrap(), project);
    let area = store.session(project.project_id, Area::Main).unwrap();
    let path = root
        .join("sessions")
        .join(project.project_id.to_string())
        .join("main/attachments");
    fs::remove_dir(&path).unwrap();
    symlink(&source, path).unwrap();
    assert!(matches!(
        area.store_attachment("one".into(), b"test"),
        Err(Error::UnsafePath)
    ));
    check(&source, &[]);
}
