//! Real project files in disposable roots; never move or remove a user's source folder.
use super::*;
use ProjectAction::*;
use ProjectState::*;

/// Create a single fresh directory, rejecting traversal, aliases, collisions and invalid labels.
#[test]
fn new_folder_is_exclusive_and_scoped() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let parent = folder(tmp.path(), "parent").unwrap();
    for invalid in [
        "",
        "   ",
        ".",
        "..",
        "../other",
        "sub/name",
        "..\\other",
        "C:foo",
        "bad\nname",
        "bad.",
    ] {
        assert_eq!(
            store.selected_project(&parent, Some(invalid)),
            Err(Error::InvalidName)
        );
    }
    let project = store.selected_project(&parent, Some(" 新项目 ")).unwrap();
    assert_eq!(project.path, parent.canonicalize().unwrap().join("新项目"));
    fs::write(project.path.join("source.txt"), "keep").unwrap();
    assert_eq!(
        store.selected_project(&parent, Some("新项目")),
        Err(Error::FolderExists)
    );
    assert_eq!(
        store.selected_project(&project.path, None).unwrap(),
        project
    );
    assert_eq!(fs::read(project.path.join("source.txt")).unwrap(), b"keep");
    check(&parent, &["新项目"]);
}

/// Pin and rename merge with live preferences; hiding and rediscovery preserve data across restarts.
#[test]
fn metadata_and_removal_preserve_source_and_both_histories() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let store = Store::open(&root).unwrap();
    let p = store
        .register(&folder(tmp.path(), "website").unwrap())
        .unwrap();
    let id = p.project_id;
    fs::write(p.path.join("index.html"), "original source").unwrap();
    let other = store.register(&folder(tmp.path(), "AAA").unwrap()).unwrap();
    let prefs = AreaPreferences {
        auto_compact: Some(false),
        ..Default::default()
    };
    store
        .set_area_preferences(id, Area::Parallel, prefs.clone())
        .unwrap();
    for area in [Area::Main, Area::Parallel] {
        let session = store.session(id, area).unwrap();
        session.save_draft(0, area.name().into(), vec![]).unwrap();
        session
            .append(&[Event {
                sequence: 1,
                message_id: "one".into(),
                segment_id: None,
                request_trace: None,
                image_result: None,
                usage: None,
                created_at: 1,
                role: "user".into(),
                text: area.name().into(),
                result_id: None,
                attachments: vec![],
            }])
            .unwrap();
    }
    store.change_project(id, Open, &Pin).unwrap();
    let changed = store
        .change_project(
            id,
            Open,
            &Rename {
                name: "  Web / 测试  ".into(),
            },
        )
        .unwrap();
    assert_eq!(changed.display_name, "Web / 测试");
    assert_eq!(changed.path, p.path);
    assert_eq!(changed.parallel, prefs);
    assert_eq!(store.list_projects().unwrap()[0], changed);
    store.change_project(id, Open, &Unpin).unwrap();
    assert_eq!(store.list_projects().unwrap()[0], other);
    assert_eq!(
        store.change_project(id, Open, &Rename { name: " ".into() }),
        Err(Error::InvalidName)
    );
    store.change_project(id, Open, &Remove).unwrap();
    drop(store);
    let store = Store::open(&root).unwrap();
    assert_eq!(store.list_projects().unwrap(), vec![other]);
    assert!(
        !store
            .recover_open()
            .unwrap()
            .areas
            .contains_key(&(id, Area::Main))
    );
    let selected = store.register(&p.path).unwrap();
    assert_eq!(
        (
            selected.project_id,
            selected.state,
            selected.display_name.as_str()
        ),
        (id, Closed, "Web / 测试")
    );
    store.change_project(id, Closed, &Reopen).unwrap();
    for area in [Area::Main, Area::Parallel] {
        assert_eq!(
            store.history(id, area).unwrap()[0].segments[0].text,
            area.name()
        );
        assert_eq!(
            store.session(id, area).unwrap().draft().unwrap().text,
            area.name()
        );
    }
    check(&p.path, &["index.html"]);
    assert_eq!(
        fs::read(p.path.join("index.html")).unwrap(),
        b"original source"
    );
}

/// A picker, stale command or missing directory cannot act as an implicit restore.
#[test]
fn archived_identity_requires_explicit_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let p = store
        .register(&folder(tmp.path(), "site").unwrap())
        .unwrap();
    let id = p.project_id;
    let archived = store.change_project(id, Open, &Archive).unwrap();
    assert_eq!(store.register(&p.path.join("../site")).unwrap(), archived);
    assert_eq!(
        store.change_project(id, Closed, &Reopen),
        Err(Error::StaleRevision)
    );
    assert_eq!(
        store.change_project(id, Archived, &Reopen),
        Err(Error::InvalidReference)
    );
    store.change_project(id, Archived, &Remove).unwrap();
    assert!(store.list_projects().unwrap().is_empty());
    assert_eq!(store.register(&p.path).unwrap(), archived);
    fs::rename(&p.path, tmp.path().join("missing")).unwrap();
    assert_eq!(
        store.change_project(id, Archived, &Restore),
        Err(Error::InvalidDirectory)
    );
    assert_eq!(store.list_projects().unwrap(), vec![archived.clone()]);
    fs::rename(tmp.path().join("missing"), &p.path).unwrap();
    failing("projects", Fault::Replace, || {
        store.change_project(id, Archived, &Restore)
    });
    assert_eq!(store.project(id).unwrap(), archived);
    assert_eq!(store.change_project(id, Archived, &Restore).unwrap(), p);
}
