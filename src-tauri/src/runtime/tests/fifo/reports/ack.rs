//! Real queue commits and a local synthetic lease. No socket or remote transport.
use super::*;
use crate::storage::{Error, reports::Report, tests::inject};

fn with_reports(test: impl FnOnce(&Store, &Startup, &Runtimes, &Access, Vec<Report>, &Path)) {
    let (dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let a = local_access(t, &proof, &clock);
    for n in 1..=2 {
        send(&r, &store, &a, "complete");
        saved(&store, t, |q| q.pending_reports.len() == n);
        wait(&r, key, Status::Idle);
    }
    let reports = r.queued_reports(&store, t, &a.lease).unwrap();
    assert_eq!(reports.len(), 2);
    let path = dir
        .path()
        .join("data/sessions")
        .join(key.0.to_string())
        .join("main/queue.json");
    test(&store, &startup, &r, &a, reports, &path);
    r.shutdown();
}

fn send(r: &Runtimes, store: &Store, access: &Access, text: &str) -> Value {
    r.shared_send(
        store,
        access,
        Uuid::new_v4().to_string(),
        1,
        text.into(),
        Origin::Mobile(Photos::default()),
    )
    .unwrap()["receipt"]["itemId"]
        .clone()
}

#[test]
fn z31_ack_only_confirms_exact_same_version_after_image() {
    with_reports(|store, startup, r, a, reports, path| {
        let t = a.target;
        let s = store.session(t.project_id, t.chat_area).unwrap();
        let ack = |report| r.save_report_ack(store, t, &a.lease, report);
        let before = s.queue().unwrap();
        let disk = fs::read(path).unwrap();
        let wake = store.report_changes();
        let notices = store.activity.subscribe();
        store.activity.configure(true, true, true);
        let mut wrong = reports[1].clone();
        wrong.item_id = reports[0].item_id;
        assert!(ack(&wrong).is_err());
        assert_eq!(
            failing("main/queue.json", Fault::Replace, || ack(&reports[1])),
            Error::Io
        );
        assert!(disk == fs::read(path).unwrap());
        // A valid second report can be acknowledged before the first.
        assert_eq!(
            failing(
                "main/queue.json",
                Fault::QueueSyncTwice,
                || ack(&reports[1])
            ),
            Error::DurabilityUncertain
        );
        let after = fs::read(path).unwrap();
        let changed = s.queue().unwrap();
        assert_eq!(changed.version, before.version);
        assert_eq!(changed.pending_reports.len(), 1);
        assert!(changed.pending_reports[0] == json!(reports[0]));
        assert!(r.queued_reports(store, t, &a.lease).unwrap() == reports);
        assert_eq!(
            store
                .pending_reports(t.project_id, t.chat_area)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            startup
                .view(store, t.project_id, t.chat_area)
                .unwrap()
                .queue
                .version,
            before.version
        );
        assert!(ack(&wrong).is_err() && ack(&reports[0]).is_err());
        assert!(after == fs::read(path).unwrap());
        let mut conflict = changed.clone();
        conflict.paused = Some("manual".into());
        for bytes in [disk, serde_json::to_vec(&conflict).unwrap()] {
            fs::write(path, &bytes).unwrap();
            // Neither the old queue nor a same-version rewrite proves this ACK.
            // The delivery reader must not fall back to a plausible-looking baseline.
            assert!(r.queued_reports(store, t, &a.lease).is_err());
            assert!(ack(&reports[1]).is_err());
            assert!(bytes == fs::read(path).unwrap());
        }
        fs::write(path, &after).unwrap();
        assert_eq!(
            failing("main", Fault::Directory, || ack(&reports[1])),
            Error::DurabilityUncertain
        );
        assert!(r.queued_reports(store, t, &a.lease).unwrap() == reports);
        let modified = fs::metadata(path).unwrap().modified().unwrap();
        ack(&reports[1]).unwrap();
        assert_eq!(modified, fs::metadata(path).unwrap().modified().unwrap());
        assert!(after == fs::read(path).unwrap());
        assert!(ack(&reports[1]).is_err());
        assert!(r.queued_reports(store, t, &a.lease).unwrap() == reports[..1]);
        assert_eq!(s.queue().unwrap().version, before.version);
        assert!(!wake.has_changed().unwrap() && notices.try_recv().is_err());
        assert_eq!(received(r, store, t).len(), 2);
    });
}

#[test]
fn z31_ack_does_not_let_a_stale_writer_restore_a_report() {
    with_reports(|store, _, r, a, reports, path| {
        let t = a.target;
        let s = store.session(t.project_id, t.chat_area).unwrap();
        let mut stale = s.queue().unwrap();
        r.save_report_ack(store, t, &a.lease, &reports[0]).unwrap();
        let disk = fs::read(path).unwrap();
        stale.version += 1;
        stale.paused = Some("manual".into());
        assert!(
            s.save_barrier(&stale).is_err(),
            "stale writer restored an acknowledged report"
        );
        assert!(disk == fs::read(path).unwrap());
        let mut fresh = s.queue().unwrap();
        fresh.version += 1;
        fresh.paused = Some("manual".into());
        s.save_barrier(&fresh).unwrap();
        assert!(r.queued_reports(store, t, &a.lease).unwrap() == reports[1..]);
    });
}

#[test]
fn z31_running_turn_can_settle_after_uncertain_ack() {
    with_reports(|store, _, r, a, reports, _| {
        let t = a.target;
        let key = (t.project_id, t.chat_area);
        let item = send(r, store, a, "hold");
        let owner = active(store, t, &item);
        let slot = locked(&r.registry).slots[&key].clone();
        let s = store.session(key.0, key.1).unwrap();
        let wake = store.report_changes();
        let notices = store.activity.subscribe();
        store.activity.configure(true, true, true);
        let version = s.queue().unwrap().version;
        assert_eq!(
            failing("main/queue.json", Fault::QueueSyncTwice, || r
                .save_report_ack(store, t, &a.lease, &reports[0])),
            Error::DurabilityUncertain
        );
        assert!(!wake.has_changed().unwrap() && notices.try_recv().is_err());
        assert!(r.queued_reports(store, t, &a.lease).unwrap() == reports);
        // Settle locally, without another ACK, heartbeat, or remote connection.
        {
            let mut area = locked(&slot);
            let result = json!({"type":"result","is_error":false,"subtype":"success","executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
            area.apply(&result).unwrap();
        }
        let after = s.queue().unwrap();
        assert_eq!(after.version, version + 1);
        assert!(after.head.is_none() && after.items.is_empty());
        assert_eq!(after.results.len(), 3);
        let pending = r.queued_reports(store, t, &a.lease).unwrap();
        assert_eq!(pending.len(), 2);
        assert!(pending[0] == reports[1] && pending[1].execution_id == owner.execution_id);
        assert!(wake.has_changed().unwrap());
        assert_eq!(notices.try_iter().count(), 1);
        assert!(r.save_report_ack(store, t, &a.lease, &reports[0]).is_err());
        r.save_report_ack(store, t, &a.lease, &reports[1]).unwrap();
        assert!(r.queued_reports(store, t, &a.lease).unwrap() == pending[1..]);
        assert_eq!(s.queue().unwrap().version, after.version);
        assert_eq!(notices.try_iter().count(), 0);
        assert_eq!(received(r, store, t).len(), 3);
    });
}

#[test]
fn z31_disconnected_ack_can_finish_before_idle_switch() {
    let (_dir, store, [project, _], mut startup) = setup();
    let key = (project.project_id, Area::Main);
    let proof = Arc::new(());
    let clock = Arc::new(Mutex::new(Until::after(Duration::from_secs(60))));
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let a = local_access(t, &proof, &clock);
    send(&r, &store, &a, "complete");
    let q = saved(&store, t, |q| q.pending_reports.len() == 1);
    wait(&r, key, Status::Idle);
    let report = r
        .queued_reports(&store, t, &a.lease)
        .unwrap()
        .pop()
        .unwrap();
    let wake = store.report_changes();
    let notices = store.activity.subscribe();
    store.activity.configure(true, true, true);
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, || r
            .save_report_ack(&store, t, &a.lease, &report)),
        Error::DurabilityUncertain
    );
    // A live registration cannot be replaced by an idle switch.
    assert!(matches!(
        r.change_conversation(&store, &mut startup, t, None),
        Err(Error::ProjectBusy)
    ));
    drop(clock);
    drop(proof);
    assert!(r.save_report_ack(&store, t, &a.lease, &report).is_err());
    let s = store.session(key.0, key.1).unwrap();
    assert!(!s.queue_pending().unwrap());
    assert!(s.confirm_witness(&s.queue().unwrap()).is_err());
    let count = || store.pending_reports(key.0, key.1).unwrap().len();
    assert_eq!(count(), 1);
    // No receipt may ever arrive again. An explicit switch may only confirm
    // the proven ACK after-image before testing whether the area is idle.
    assert_eq!(
        failing("main", Fault::Directory, || r.change_conversation(
            &store,
            &mut startup,
            t,
            None
        )),
        Error::ProjectBusy
    );
    assert_eq!(count(), 1);
    assert_eq!(target(&r, &store, key).generation, t.generation);
    r.change_conversation(&store, &mut startup, t, None)
        .unwrap();
    let fresh = target(&r, &store, key);
    assert_ne!(t.queue_id, fresh.queue_id);
    r.change_conversation(&store, &mut startup, fresh, Some(t.queue_id))
        .unwrap();
    let returned = target(&r, &store, key);
    assert_eq!(returned.queue_id, t.queue_id);
    assert_eq!(count(), 0);
    assert_eq!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .version,
        q.version
    );
    assert!(!wake.has_changed().unwrap() && notices.try_recv().is_err());
    r.shutdown();
}

#[test]
fn z31_ack_races_new_terminal_without_losing_either() {
    with_reports(|store, _, r, a, reports, _| {
        let t = a.target;
        let key = (t.project_id, t.chat_area);
        let item = send(r, store, a, "hold");
        let owner = active(store, t, &item);
        let slot = locked(&r.registry).slots[&key].clone();
        let s = store.session(key.0, key.1).unwrap();
        let version = s.queue().unwrap().version;
        let notices = store.activity.subscribe();
        store.activity.configure(true, true, true);
        let barrier = std::sync::Barrier::new(2);
        thread::scope(|scope| {
            let ack = scope.spawn(|| {
                barrier.wait();
                r.save_report_ack(store, t, &a.lease, &reports[0])
            });
            barrier.wait();
            {
                let mut area = locked(&slot);
                let result = json!({"type":"result","is_error":false,"subtype":"success","executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
                area.apply(&result).unwrap();
            }
            ack.join().unwrap().unwrap();
        });
        let after = s.queue().unwrap();
        assert_eq!(after.version, version + 1);
        let pending = r.queued_reports(store, t, &a.lease).unwrap();
        assert_eq!(pending.len(), 2);
        assert!(pending[0] == reports[1] && pending[1].execution_id == owner.execution_id);
        assert_eq!(notices.try_iter().count(), 1);
        assert_eq!(received(r, store, t).len(), 3);
    });
}

#[test]
fn z38_ack_cannot_consume_an_image_witness() {
    with_reports(|store, startup, r, a, reports, path| {
        let t = a.target;
        let key = (t.project_id, t.chat_area);
        let s = store.session(key.0, key.1).unwrap();
        let scope = crate::providers::images::Scope::current(store, key.0, key.1).unwrap();
        let event = crate::runtime::tests::image_mcp::failed_completion(scope);
        let wake = store.report_changes();
        let version = s.queue().unwrap().version;
        assert_eq!(
            failing("main/queue.json", Fault::Directory, || r
                .deliver_image(store, &event)),
            Error::DurabilityUncertain
        );
        for stage in 1..=2 {
            if stage == 2 {
                inject("main/queue.json", Fault::QueueSyncTwice, || {
                    assert!(
                        r.retry(store, startup, key.0, key.1, t.generation)
                            .unwrap()
                            .recovery_pending
                    );
                });
            }
            let prior = fs::read(path).unwrap();
            assert_eq!(s.queue().unwrap().version, version + stage);
            assert!(r.save_report_ack(store, t, &a.lease, &reports[0]).is_err());
            assert!(s.confirm_report(&json!(reports[0]), None).is_err());
            assert!(s.queue_pending().unwrap() && prior == fs::read(path).unwrap());
        }
        r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        let fresh = target(r, store, key);
        assert_ne!(fresh.generation, t.generation);
        assert!(r.queued_reports(store, fresh, &a.lease).unwrap() == reports);
        assert!(r.save_report_ack(store, t, &a.lease, &reports[0]).is_err());
        r.save_report_ack(store, fresh, &a.lease, &reports[0])
            .unwrap();
        assert!(r.queued_reports(store, fresh, &a.lease).unwrap() == reports[1..]);
        assert_eq!(s.queue().unwrap().version, version + 2);
        assert_eq!(s.queue().unwrap().items[0]["state"], "unknown");
        assert!(!wake.has_changed().unwrap());
        assert_eq!(
            fs::read_to_string(profile(store, key).join("received.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    });
}

#[test]
fn z31_claim_barrier_rejects_old_ack_without_consuming_it() {
    with_reports(|store, startup, r, a, reports, path| {
        let t = a.target;
        let key = (t.project_id, t.chat_area);
        let s = store.session(key.0, key.1).unwrap();
        let wake = store.report_changes();
        inject("main/queue.json", Fault::DirectoryAfterSave, || {
            assert!(
                r.shared_send(
                    store,
                    a,
                    Uuid::new_v4().to_string(),
                    1,
                    "hold".into(),
                    Origin::Mobile(Photos::default())
                )
                .is_err()
            );
        });
        let prior = fs::read(path).unwrap();
        assert!(s.queue_pending().unwrap());
        assert!(r.save_report_ack(store, t, &a.lease, &reports[0]).is_err());
        assert!(s.confirm_report(&json!(reports[0]), None).is_err());
        assert!(s.queue_pending().unwrap() && prior == fs::read(path).unwrap());
        assert_eq!(store.pending_reports(key.0, key.1).unwrap().len(), 2);
        assert!(!wake.has_changed().unwrap());
        let replacement = r.retry(store, startup, key.0, key.1, t.generation).unwrap();
        assert_ne!(replacement.generation, t.generation);
        let fresh = target(r, store, key);
        let pending = r.queued_reports(store, fresh, &a.lease).unwrap();
        assert_eq!(pending.len(), 3);
        assert!(pending[..2] == reports && pending[2].status == "unknown");
        let v = s.queue().unwrap().version;
        assert!(r.save_report_ack(store, t, &a.lease, &reports[0]).is_err());
        r.save_report_ack(store, fresh, &a.lease, &reports[0])
            .unwrap();
        assert_eq!(s.queue().unwrap().version, v);
        assert!(r.queued_reports(store, fresh, &a.lease).unwrap() == pending[1..]);
        assert_eq!(
            fs::read_to_string(profile(store, key).join("received.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    });
}
