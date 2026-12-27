//! Native-only failure cases supplement the controller handoff with local storage faults.
use super::*;
use crate::storage::{
    Error,
    tests::{Fault, failing},
};

/// Generate a tiny valid JPEG in memory, independently of the Go controller's fixture.
fn jpeg(shade: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[shade; 12], 2, 2, image::ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

/// Use the same content verification entry point as an actual HTTP transfer.
fn pair() -> Photos {
    let mut photos = Photos::default();
    for shade in [12, 213] {
        let bytes = jpeg(shade);
        photos.push(digest(&bytes), bytes).unwrap();
    }
    photos
}

/// Neither a read nor a duplicate (including the post-download writer) may renew a dead route.
#[test]
fn z51_duplicate_is_not_a_lease_and_scope_is_not_a_fingerprint() {
    let (_tmp, store, [project, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (project.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let s = store.session(key.0, key.1).unwrap();
    let proof = Arc::new(());
    let original = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let mut a = Access {
        target: t,
        viewer: "fixture".into(),
        socket: Uuid::new_v4(),
        models: false,
        deadline: Instant::now() + Duration::from_secs(30),
        lease: Lease {
            scope: "photo-grant".into(),
            provenance: None,
            account: Arc::downgrade(&proof),
            link: Arc::downgrade(&proof),
            connection: Arc::downgrade(&original),
            expires: u64::MAX,
        },
    };
    r.change_queue(
        &store,
        t,
        Pause {
            version: s.queue().unwrap().version,
        },
    )
    .unwrap();
    let id = Uuid::new_v4().to_string();
    let submit = |a: &Access| {
        r.shared_send(
            &store,
            a,
            id.clone(),
            1,
            "caption".into(),
            Origin::Mobile(pair()),
        )
    };
    let saved = submit(&a).unwrap();
    let before = s.queue().unwrap();
    drop(original);
    assert!(r.shared_read(&store, &a, Some(&id)).is_err());
    let fresh = Arc::new(Mutex::new(a.deadline.into()));
    a.lease.connection = Arc::downgrade(&fresh);
    let op = Intent::Submit {
        submission_id: id.clone(),
        draft_revision: 1,
        prompt: "caption".into(),
    };
    let hashes = [12, 213].map(|n| digest(&jpeg(n)));
    let mut other = a.clone();
    other.lease.scope = "different".into();
    assert_eq!(
        r.shared_read(&store, &other, Some(&id)).unwrap(),
        json!({"receipt":null})
    );
    let foreign_rejected = r.photo_check(&store, &other, &op, &hashes).is_err();
    assert!(submit(&other).is_err());
    assert_eq!(r.shared_read(&store, &a, Some(&id)).unwrap(), saved);
    assert_eq!(
        r.photo_check(&store, &a, &op, &hashes).unwrap().as_ref(),
        Some(&saved)
    );
    assert_eq!(submit(&a).unwrap(), saved);
    let slot = r.registry.lock().unwrap().slots[&key].clone();
    let renewed = slot.lock().unwrap().shared_lease.as_ref().unwrap().live();
    assert_eq!((foreign_rejected, renewed), (true, false));
    assert!(
        r.change_queue(
            &store,
            t,
            Resume {
                version: before.version
            }
        )
        .is_err()
    );
    assert!(s.queue().unwrap().fingerprint().unwrap() == before.fingerprint().unwrap());
    assert_eq!(slot.lock().unwrap().flushed[0], 0);
    assert!(!profile(&store, key).join("received.jsonl").exists());
    r.shutdown();
}

/// Content substitution and a malformed JPEG with a matching hash must both fail before publication.
#[test]
fn reject_substitution_truncation_and_extra_images() {
    let mut photos = Photos::default();
    let mut bytes = jpeg(25);
    assert_eq!(
        photos.push(digest(&jpeg(175)), bytes.clone()),
        Err("INVALID_IMAGE")
    );
    bytes.pop();
    assert_eq!(photos.push(digest(&bytes), bytes), Err("INVALID_IMAGE"));
    for index in 0..5 {
        let bytes = jpeg(index);
        photos.push(digest(&bytes), bytes).unwrap();
    }
    assert_eq!(photos.push(digest(&jpeg(6)), jpeg(6)), Err("INVALID_IMAGE"));
}

/// Exercise the real writer before and after publishing image files. Neither a failed submission
/// nor a failed edit may leave a usable receipt for the new version or destroy the old resources.
#[test]
fn atomic_photo_publication_and_manifest_integrity() {
    let (_tmp, store, [project, _], startup) = setup();
    let r = controlled(fixture, 5);
    let key = (project.project_id, Area::Main);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let access = Access {
        target: t,
        viewer: "image-fixture".into(),
        socket: Uuid::new_v4(),
        models: false,
        deadline: Instant::now() + Duration::from_secs(30),
        lease: Lease {
            scope: "photo-grant".into(),
            provenance: None,
            account: Arc::downgrade(&proof),
            link: Arc::downgrade(&proof),
            connection: Arc::downgrade(&clock),
            expires: u64::MAX,
        },
    };
    r.change_queue(
        &store,
        t,
        Pause {
            version: session.queue().unwrap().version,
        },
    )
    .unwrap();
    let id = Uuid::new_v4().to_string();
    let submit = || {
        r.shared_send(
            &store,
            &access,
            id.clone(),
            1,
            "caption".into(),
            Origin::Mobile(pair()),
        )
    };
    let initial = session.queue().unwrap();
    let faults = [("attachments", Fault::Full), ("queue.json", Fault::Replace)];
    for (path, step) in faults {
        failing(path, step, || submit().map_err(|_| Error::Io));
        let unchanged = session.queue().unwrap();
        assert_eq!(unchanged.version, initial.version);
        assert!(unchanged.items.is_empty() && unchanged.submissions.is_empty());
        assert!(r.shared_read(&store, &access, Some(&id)).unwrap()["receipt"].is_null());
    }
    let receipt = submit().unwrap();
    let item_id: Uuid = serde_json::from_value(receipt["receipt"]["itemId"].clone()).unwrap();
    r.shared_change(
        &store,
        &access,
        Intent::Begin {
            item_id,
            item_revision: 1,
        },
    )
    .unwrap();
    let old = session.queue().unwrap();
    let view = r.shared_read(&store, &access, None).unwrap();
    let handle = view["snapshot"]["items"][0]["images"][0]["resourceId"]
        .as_str()
        .unwrap();
    for (path, step) in faults {
        let op = Intent::Save {
            item_id,
            item_revision: 2,
            prompt: "new caption".into(),
        };
        failing(path, step, || {
            r.shared_edit(&store, &access, op, Some(pair()))
                .map_err(|_| Error::Io)
        });
        let unchanged = session.queue().unwrap();
        assert_eq!(unchanged.version, old.version);
        assert_eq!(unchanged.items, old.items);
        assert_eq!(
            r.shared_preview(&store, &access, item_id, 2, handle)
                .unwrap(),
            jpeg(12)
        );
    }
    // Omitted images retain the group. Any subsequent manifest reordering without the matching
    // saved grant must hide the row and hold the entire dispatch before writing the caption.
    r.shared_change(
        &store,
        &access,
        Intent::Save {
            item_id,
            item_revision: 2,
            prompt: "updated".into(),
        },
    )
    .unwrap();
    let mut saved = session.queue().unwrap();
    assert_eq!(saved.items[0]["attachments"], old.items[0]["attachments"]);
    // An authorized edit changes the live payload, not the submission being queried.
    assert_eq!(r.shared_read(&store, &access, Some(&id)).unwrap(), receipt);
    assert_eq!(submit().unwrap(), receipt);
    assert!(session.queue().unwrap().fingerprint().unwrap() == saved.fingerprint().unwrap());
    assert!(
        r.shared_preview(&store, &access, item_id, 2, handle)
            .is_err()
    );
    assert_eq!(
        r.shared_preview(&store, &access, item_id, 3, handle)
            .unwrap(),
        jpeg(12)
    );
    saved.items[0]["attachments"]
        .as_array_mut()
        .unwrap()
        .reverse();
    saved.version += 1;
    session.save_queue(&saved).unwrap();
    assert!(
        r.shared_preview(&store, &access, item_id, 3, handle)
            .is_err()
    );
    let hidden = r.shared_read(&store, &access, None).unwrap();
    assert_eq!(hidden["snapshot"]["items"][0]["manageable"], false);
    assert!(!hidden.to_string().contains(handle));
    r.change_queue(
        &store,
        t,
        Resume {
            version: saved.version,
        },
    )
    .unwrap();
    let held = session.queue().unwrap();
    assert_eq!(held.paused.as_deref(), Some("attachment"));
    assert!(held.head.is_none() && held.results.is_empty());
    assert!(!profile(&store, key).join("received.jsonl").exists());
    r.shutdown();
}
