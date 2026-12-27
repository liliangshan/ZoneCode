//! V10: no grant may silently expand from the described document.
use super::*;
use crate::runtime::shared::{
    Until,
    approvals::{Approval, fingerprint},
};

#[test]
fn remote_documents_are_bounded_and_rooted() {
    let (_tmp, store, [project, _], _) = setup();
    let id = project.project_id;
    let root = store.office_root(id).unwrap().0;
    let owner = Execution {
        project_id: id,
        chat_area: Area::Main,
        generation: 1,
        execution_id: Uuid::new_v4(),
    };
    let mut offer = Approval {
        owner,
        key: "fixture".into(),
        call: "call".into(),
        fingerprint: String::new(),
        model: Uuid::new_v4(),
        tool: "Read",
        document: "README.md",
        bytes: 0,
        expires: 0,
        until: Until::after(Duration::from_secs(30)),
    };
    let path = root.join(offer.document);
    let read = json!({"file_path":"README.md"});
    assert!(!offer.eligible(&store, &read));
    fs::write(&path, "fixture").unwrap();
    assert!(offer.eligible(&store, &read));
    assert!(offer.eligible(&store, &json!({"file_path":path})));
    for denied in [
        ".env",
        "../README.md",
        "docs/README.md",
        "./README.md",
        "notes.md",
    ] {
        assert!(!offer.eligible(&store, &json!({"file_path":denied})));
    }
    #[cfg(unix)]
    {
        let other = root.join("other");
        fs::rename(&path, &other).unwrap();
        std::os::unix::fs::symlink(&other, &path).unwrap();
        assert!(!offer.eligible(&store, &read));
        fs::remove_file(&path).unwrap();
        fs::hard_link(&other, &path).unwrap();
        assert!(!offer.eligible(&store, &read));
    }
    offer.until = Until::after(Duration::ZERO);
    assert!(!offer.eligible(&store, &read));
    assert_ne!(fingerprint("Read", &read), fingerprint("Write", &read));
    assert_ne!(
        fingerprint("Write", &json!({"content":"one"})),
        fingerprint("Write", &json!({"content":"two"}))
    );
}
