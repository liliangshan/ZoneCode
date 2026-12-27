//! Disposable filesystem and native-only changes; no desktop credentials, installed projects or external writes.
use super::*;
use serde_json::json;
use std::fs;

/// Register two same-named roots with an unrelated private store.
fn setup() -> (tempfile::TempDir, Store, Execution, Uuid) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let ids = ["first/site", "second/site"].map(|p| {
        let dir = tmp.path().join(p);
        fs::create_dir_all(&dir).unwrap();
        store.register(&dir).unwrap().project_id
    });
    let owner = Execution {
        project_id: ids[0],
        chat_area: Area::Main,
        generation: 7,
        execution_id: Uuid::new_v4(),
    };
    (tmp, store, owner, ids[1])
}

/// Dropped files are named relative to their project, or in full when they are elsewhere. None is opened.
#[test]
fn dropped_files_give_paths_only() {
    let (tmp, store, owner, _) = setup();
    let root = tmp.path().join("first/site");
    let outside = tmp.path().join("second/site/大 文件 #1.bin");
    fs::create_dir(root.join("docs")).unwrap();
    fs::write(root.join("docs/plan.md"), "x").unwrap();
    // A sparse file far above the attachment limit.
    fs::File::create(&outside)
        .unwrap()
        .set_len(1 << 32)
        .unwrap();
    let paths = |files: Vec<PathBuf>| {
        store
            .dropped(owner.project_id, files)
            .map(|found| found.into_iter().map(|file| file.path).collect::<Vec<_>>())
    };
    assert_eq!(
        paths(vec![
            root.join("docs/plan.md"),
            root.join("docs"),
            root.clone(),
            outside.clone(),
        ])
        .unwrap(),
        [
            "docs/plan.md".to_owned(),
            "docs/".to_owned(),
            "./".to_owned(),
            outside.to_str().unwrap().replace('\\', "/"),
        ]
    );
    assert_eq!(paths(vec![root.join("a\nb")]), Err(Issue::Text));
    assert!(paths(vec![tmp.path().join("missing/file")]).is_err());
}

/// Load one level only, skipping linked entries and rejecting aliases, oversize payloads and retired projects.
#[test]
fn scoped_directory_and_text() {
    let (tmp, store, owner, other) = setup();
    let id = owner.project_id;
    let root = tmp.path().join("first/site");
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/首页.html"), "<script>literal()</script>\r\n").unwrap();
    fs::write(root.join("a.txt"), "top").unwrap();
    fs::write(root.join(".env.local"), "fixture").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let outside = tmp.path().join("second/site");
        fs::write(outside.join("outside"), "private fixture").unwrap();
        symlink(&outside, root.join("alias")).unwrap();
        symlink(outside.join("outside"), root.join("alias.txt")).unwrap();
        fs::hard_link(outside.join("outside"), root.join("linked")).unwrap();
        assert!(store.list_files(id, "alias").is_err());
        for path in ["alias/outside", "alias.txt", "linked"] {
            assert!(store.read_file(id, path).is_err());
        }
    }
    let entries = store.list_files(id, "").unwrap();
    assert_eq!(
        entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
        ["src", "a.txt"]
    );
    assert!(entries[0].directory);
    assert_eq!(
        store.read_file(id, "src/首页.html").unwrap(),
        "<script>literal()</script>\r\n"
    );
    for path in [
        "../site/a.txt",
        "/a.txt",
        "src//x",
        "src/../a.txt",
        "C:/file",
        "a.txt:alt",
        ".env.local",
        "src\\x",
        ".",
        "NUL.txt",
    ] {
        assert!(store.read_file(id, path).is_err());
    }
    assert!(store.read_file(other, "a.txt").is_err());
    // Text/JSON above 1 MiB (up to 100 MiB) can be read directly without entering the change journal.
    let large_json = format!("{{\"data\":\"{}\"}}", "a".repeat(MAX_BYTES + 64));
    fs::write(root.join("big.json"), &large_json).unwrap();
    assert_eq!(store.read_file(id, "big.json").unwrap(), large_json);
    assert!(store.file_changes(id).unwrap().is_empty());
    for bytes in [vec![0], vec![255]] {
        fs::write(root.join("a.txt"), bytes).unwrap();
        assert_eq!(store.read_file(id, "a.txt"), Err(Issue::Text));
    }
    File::create(root.join("a.txt"))
        .unwrap()
        .set_len(READ_MAX_BYTES as u64 + 1)
        .unwrap();
    assert_eq!(store.read_file(id, "a.txt"), Err(Issue::Text));
    let gate = crate::storage::CloseIntent {
        kind: crate::storage::CloseKind::Archive,
        token: Uuid::new_v4(),
    };
    store.gate(id, gate).unwrap();
    assert!(store.list_files(id, "").is_err());
    assert!(store.file_changes(id).is_err());
}

/// `.LLSOAI` can be looked at, but not its service settings, and nothing from it reaches the changes.
#[test]
fn private_folder_is_shown_and_ignored_on_request() {
    let (tmp, store, owner, _) = setup();
    let id = owner.project_id;
    let root = tmp.path().join("first/site");
    fs::create_dir_all(root.join(".LLSOAI/zonecode-mcp")).unwrap();
    fs::create_dir(root.join(".git")).unwrap();
    fs::write(root.join(".LLSOAI/zonecode-mcp/servers.enc"), "sealed").unwrap();
    fs::write(root.join(".LLSOAI/notes.md"), "one").unwrap();
    fs::write(root.join(".LLSOAI/.env"), "x").unwrap();
    let names = |path| {
        let rows = store.list_files(id, path).unwrap();
        rows.into_iter().map(|e| e.name).collect::<Vec<_>>()
    };
    assert_eq!(names(""), [".LLSOAI"]);
    assert_eq!(names(".LLSOAI"), ["notes.md"]);
    assert_eq!(store.read_file(id, ".LLSOAI/notes.md").unwrap(), "one");
    fs::write(root.join(".LLSOAI/notes.md"), "two").unwrap();
    assert_eq!(store.read_file(id, ".LLSOAI/notes.md").unwrap(), "two");
    assert!(store.file_changes(id).unwrap().is_empty());
    assert!(store.list_files(id, ".LLSOAI/zonecode-mcp").is_err());
    for path in [
        ".LLSOAI/zonecode-mcp/servers.enc",
        ".llsoai/ZoneCode-MCP/servers.enc",
        ".LLSOAI/.env",
        ".LLSOAI/../a.txt",
        ".LLSOAI",
    ] {
        assert!(store.read_file(id, path).is_err());
    }
    let input = json!({"file_path": ".LLSOAI/notes.md", "content": "three"});
    assert!(store.capture_file(id, "Write", &input).is_err());

    let rules = root.join(".gitignore");
    assert_eq!(store.ignore_private(id, false), Ok(false));
    assert!(!rules.exists());
    assert_eq!(store.ignore_private(id, true), Ok(true));
    assert_eq!(fs::read_to_string(&rules).unwrap(), ".LLSOAI/\n");
    for (old, new) in [
        ("dist", "dist\n.LLSOAI/\n"),
        ("dist\r\n", "dist\r\n.LLSOAI/\r\n"),
        ("# .LLSOAI/\n", "# .LLSOAI/\n.LLSOAI/\n"),
        (".LLSOAI/\n!.LLSOAI/\n", ".LLSOAI/\n!.LLSOAI/\n.LLSOAI/\n"),
        ("/.LLSOAI\n", "/.LLSOAI\n"),
        ("**/.LLSOAI/**\n", "**/.LLSOAI/**\n"),
    ] {
        fs::write(&rules, old).unwrap();
        assert_eq!(store.ignore_private(id, false), Ok(old == new));
        assert_eq!(store.ignore_private(id, true), Ok(true));
        assert_eq!(fs::read_to_string(&rules).unwrap(), new);
    }
    fs::write(&rules, [255]).unwrap();
    assert_eq!(store.ignore_private(id, true), Err(Issue::Text));
    assert_eq!(fs::read(&rules).unwrap(), [255]);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    #[cfg(unix)]
    {
        let outside = tmp.path().join("rules");
        fs::write(&outside, "dist\n").unwrap();
        fs::remove_file(&rules).unwrap();
        std::os::unix::fs::symlink(&outside, &rules).unwrap();
        assert!(store.ignore_private(id, true).is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "dist\n");
    }
}

/// Use actual filesystem states, never a before or after image provided through IPC.
fn change(
    store: &Store,
    owner: Execution,
    path: &Path,
    old: Option<&str>,
    new: Option<&str>,
) -> Uuid {
    if let Some(text) = old {
        fs::write(path, text).unwrap();
    }
    let capture = store
        .capture_file(
            owner.project_id,
            if new.is_none() { "Delete" } else { "Write" },
            &json!({"file_path":path,"content":new}),
        )
        .unwrap();
    if let Some(text) = new {
        fs::write(path, text).unwrap();
    } else {
        fs::remove_file(path).unwrap();
    }
    store.record_file(owner, capture).unwrap()
}

/// Absence is different from an empty file. Repeated, wrong-project and stale IDs never mutate disk.
#[test]
fn verified_add_edit_delete() {
    let (_tmp, store, owner, other) = setup();
    let id = owner.project_id;
    let root = store.project(id).unwrap().path;
    for (kind, old, new) in [
        ("added", None, Some("")),
        ("modified", Some("old\r\n"), Some("new\n")),
        ("deleted", Some("original"), None),
    ] {
        let path = root.join(kind);
        let key = change(&store, owner, &path, old, new);
        let item = store.file_changes(id).unwrap().remove(0);
        assert_eq!(item.kind, kind);
        assert_eq!(item.id, key);
        let detail = store.file_change(id, key).unwrap();
        assert_eq!(detail.before.as_deref(), old);
        assert_eq!(detail.after.as_deref(), new);
        assert!(detail.can_undo);
        assert!(store.file_changes(other).unwrap().is_empty());
        assert!(store.file_change(other, key).is_err());
        assert_eq!(store.undo_change(other, key), Err(Issue::Conflict));
        store.undo_change(id, key).unwrap();
        assert_eq!(fs::read_to_string(&path).ok().as_deref(), old);
        assert_eq!(store.undo_change(id, key), Err(Issue::Conflict));
        assert!(store.file_change(id, key).unwrap().undone);
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

/// External edits, deletions and recreations are accurate comparisons without execution ownership.
#[test]
fn external_changes_are_read_only() {
    let (_tmp, store, owner, other) = setup();
    let id = owner.project_id;
    let file = store.project(id).unwrap().path.join("note.md");
    fs::write(&file, "one").unwrap();
    assert_eq!(store.read_file(id, "note.md").unwrap(), "one");
    fs::write(&file, [0xff]).unwrap();
    assert!(store.file_changes(id).unwrap().is_empty());
    for (kind, before, after) in [
        ("modified", Some("one"), Some("two")),
        ("deleted", Some("two"), None),
        ("added", None, Some("three")),
    ] {
        match after {
            Some(text) => fs::write(&file, text).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        assert!(store.file_changes(other).unwrap().is_empty());
        let row = store.file_changes(id).unwrap().remove(0);
        assert_eq!(row.kind, kind);
        assert_eq!(row.chat_area, None);
        assert_eq!(store.file_changes(id).unwrap()[0].id, row.id);
        let detail = store.file_change(id, row.id).unwrap();
        assert_eq!(detail.before.as_deref(), before);
        assert_eq!(detail.after.as_deref(), after);
        assert!(!detail.can_undo);
        assert_eq!(store.undo_change(id, row.id), Err(Issue::Conflict));
        assert_eq!(fs::read_to_string(&file).ok().as_deref(), after);
    }
    assert_eq!(store.file_changes(id).unwrap().len(), 3);
}

/// One tool result arriving after a refresh promotes the same verified pair, not a second undo right.
#[test]
fn receipt_after_observation() {
    let (_tmp, store, owner, _) = setup();
    let id = owner.project_id;
    let file = store.project(id).unwrap().path.join("note.md");
    fs::write(&file, "before").unwrap();
    store.read_file(id, "note.md").unwrap();
    let capture = store
        .capture_file(
            id,
            "Edit",
            &json!({"file_path":file,"old_string":"before","new_string":"after"}),
        )
        .unwrap();
    fs::write(&file, "after").unwrap();
    let observed = store.file_changes(id).unwrap().remove(0);
    assert!(!store.file_change(id, observed.id).unwrap().can_undo);
    assert_eq!(store.record_file(owner, capture).unwrap(), observed.id);
    assert!(store.file_change(id, observed.id).unwrap().can_undo);
    store.undo_change(id, observed.id).unwrap();
    assert_eq!(fs::read_to_string(file).unwrap(), "before");
    assert_eq!(store.file_changes(id).unwrap().len(), 1);
}

/// A new file, same-length edit or same-content replacement after viewing a diff blocks reversal.
#[test]
fn later_saves_win() {
    let (_tmp, store, owner, _) = setup();
    let id = owner.project_id;
    let root = store.project(id).unwrap().path;
    for (name, old, new) in [
        ("add", None, Some("made")),
        ("edit", Some("old"), Some("made")),
        ("delete", Some("old"), None),
    ] {
        let file = root.join(name);
        let key = change(&store, owner, &file, old, new);
        assert!(store.file_change(id, key).unwrap().can_undo);
        fs::write(&file, "mine").unwrap();
        assert_eq!(store.undo_change(id, key), Err(Issue::Conflict));
        assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
        assert!(!store.file_change(id, key).unwrap().can_undo);
    }
    let file = root.join("replace");
    let key = change(&store, owner, &file, Some("old"), Some("made"));
    fs::rename(&file, root.join("retained")).unwrap();
    fs::write(&file, "made").unwrap();
    assert_eq!(store.undo_change(id, key), Err(Issue::Conflict));
}

/// An editor saving after the last UI check and just before publication cannot lose its bytes.
#[test]
fn save_during_undo_and_unverified_result() {
    let (_tmp, store, owner, _) = setup();
    let id = owner.project_id;
    let root = store.project(id).unwrap().path;
    let file = root.join("edit");
    fs::write(&file, "A A").unwrap();
    let mut args = json!({"file_path":file,"old_string":"A","new_string":"B"});
    assert!(store.capture_file(id, "Edit", &args).is_err());
    args["replace_all"] = true.into();
    let capture = store.capture_file(id, "Edit", &args).unwrap();
    fs::write(&file, "B A").unwrap();
    assert_eq!(store.record_file(owner, capture), Err(Issue::Conflict));
    assert!(store.file_changes(id).unwrap().is_empty());
    change(&store, owner, &file, Some("before"), Some("after"));
    let journal = store.changes.lock().unwrap();
    let row = &journal.rows[0];
    let (dir, name) = row.matching(&root).unwrap();
    assert_eq!(
        dir.restore(name, row, || fs::write(&file, "racing editor").unwrap()),
        Err(Issue::Conflict)
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "racing editor");
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

mod copies;
mod copies_age;
