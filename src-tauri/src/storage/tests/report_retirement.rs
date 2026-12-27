//! A result that nobody can receive any more is ended by the user, one record at a time. Every fixture has its own root,
//! invented identities and no transport.
use super::*;
use crate::runtime::QueueTarget;
use crate::storage::reports::{Provenance, Report};
use serde_json::{Value, json};

/// An account and a computer that exist nowhere.
fn origin(area: Area) -> Provenance {
    Provenance {
        format: Provenance::FORMAT,
        account: "synthetic-account".into(),
        computer: "synthetic-computer".into(),
        identity_version: 3,
        path: "/synthetic/project".into(),
        conversation: format!("conversation-{}", area.name()),
        target: format!("target-{}", area.name()),
        target_version: 7,
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    store: Store,
    project: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("data")).unwrap();
        let source = folder(dir.path(), "source").unwrap();
        let project = store.register(&source).unwrap().project_id;
        Self {
            dir,
            store,
            project,
        }
    }

    fn session(&self, area: Area) -> Session<'_> {
        self.store.session(self.project, area).unwrap()
    }

    fn queue(&self, area: Area) -> Queue {
        self.session(area).queue().unwrap()
    }

    /// Finished work of one area whose result has not been delivered.
    fn finish(&self, area: Area, count: usize) -> Vec<Value> {
        let target = QueueTarget {
            project_id: self.project,
            chat_area: area,
            generation: 1,
            queue_id: self.queue(area).queue_id,
        };
        let from = origin(area);
        let scope = from.scope(self.project, area, target.queue_id);
        let saved = self.store.fixture_from(target, &scope, Some(&from), count);
        assert_eq!(saved, count);
        self.queue(area).pending_reports
    }

    fn bytes(&self, project: Uuid, area: Area) -> Vec<u8> {
        let dir = self.store.root.join("sessions").join(project.to_string());
        fs::read(dir.join(area.name()).join("queue.json")).unwrap()
    }

    /// Everything that this application has saved about its queues.
    fn everything(&self) -> String {
        let projects = self.store.list_projects().unwrap();
        let areas = projects.iter().flat_map(|p| {
            let id = p.project_id;
            [Area::Main, Area::Parallel].map(|area| self.bytes(id, area))
        });
        digest(&areas.collect::<Vec<_>>().concat())
    }
}

/// The row that a retirement leaves behind, without the clock.
fn mark(queue: &Queue, report: &Value) -> Value {
    let id = &report["executionId"];
    let row = queue.results.iter().find(|r| r["executionId"] == *id);
    let mark = row.unwrap()["undelivered"].clone();
    assert!(mark.is_null() || mark["at"].as_u64().is_some_and(|at| at > 0));
    mark["reason"].clone()
}

/// One confirmation ends the delivery of the one record that was looked at. A record that differs from it in any way, or
/// that belongs to another queue, area or project, stays, and so does everything if the disk refuses the change.
#[test]
fn retire_only_reviewed_report() {
    let f = Fixture::new();
    let other = folder(f.dir.path(), "other").unwrap();
    let other = f.store.register(&other).unwrap().project_id;
    let reports = f.finish(Area::Main, 3);
    let aside = f.finish(Area::Parallel, 1);
    let session = f.session(Area::Main);
    let before = f.queue(Area::Main);
    let beside = f.bytes(f.project, Area::Parallel);
    let files = f.everything();

    let refused = |s: &Session<'_>, report: &Value| {
        let result = s.retire_report(report, "bindingMoved", None);
        assert_eq!(result.unwrap_err(), Error::StaleRevision, "{report}");
        assert_eq!(f.everything(), files);
    };
    let elsewhere = f.store.session(other, Area::Main).unwrap();
    refused(&elsewhere, &reports[1]);
    refused(&f.session(Area::Parallel), &reports[1]);
    refused(&session, &aside[0]);
    for (field, value) in [
        ("projectId", json!(other)),
        ("chatArea", json!("parallel")),
        ("queueId", json!(Uuid::new_v4())),
        ("itemId", reports[0]["itemId"].clone()),
        ("executionId", reports[0]["executionId"].clone()),
        ("runId", json!(Uuid::new_v4())),
        ("status", json!("failed")),
        ("occurredAt", json!(1)),
        ("sharedScope", json!("another")),
        ("another", json!("field")),
    ] {
        let mut changed = reports[1].clone();
        assert_ne!(changed[field], value);
        changed[field] = value;
        refused(&session, &changed);
    }

    for (step, error) in [
        (Fault::Full, Error::StorageFull),
        (Fault::Replace, Error::Io),
    ] {
        let write = || session.retire_report(&reports[1], "bindingMoved", None);
        assert_eq!(failing("main/queue.json", step, write), error);
        assert_eq!(f.everything(), files);
    }

    let wake = f.store.report_changes();
    session
        .retire_report(&reports[1], "bindingMoved", None)
        .unwrap();
    let after = f.queue(Area::Main);
    assert_eq!(
        after.pending_reports,
        [&reports[0], &reports[2]].map(Value::clone)
    );
    assert_eq!(mark(&after, &reports[1]), "bindingMoved");
    // Nothing else is different: not the outcome, the pause, the other records or the version that an open page compares.
    let mut same = after.clone();
    let row = same.results[1].as_object_mut().unwrap();
    assert!(row.remove("undelivered").is_some());
    same.pending_reports = before.pending_reports.clone();
    assert_eq!(same.fingerprint(), before.fingerprint());
    assert!(f.bytes(f.project, Area::Parallel) == beside);
    assert!(!wake.has_changed().unwrap());

    // The same confirmation again finds nothing, and takes nothing else instead.
    let files = f.everything();
    let again = session.retire_report(&reports[1], "bindingMoved", None);
    assert_eq!(again.unwrap_err(), Error::StaleRevision);
    assert_eq!(f.everything(), files);
}

/// A chat with an open delivery cannot be left. Ending the last one opens it again, and the ended results stay in the
/// history, also after a restart.
#[test]
fn an_ended_delivery_does_not_hold_the_chat() {
    let f = Fixture::new();
    let reports = f.finish(Area::Main, 2);
    let session = f.session(Area::Main);
    let switch = || {
        let startup = f.store.recover_open().unwrap();
        let prior = startup.areas[&(f.project, Area::Main)].as_ref().unwrap();
        f.store.choose_conversation(prior, None).map(drop)
    };
    let waits = || f.store.waits_for_delivery(f.project, Area::Main);
    for report in &reports {
        assert_eq!(switch(), Err(Error::ProjectBusy));
        assert!(waits());
        session.retire_report(report, "bindingMoved", None).unwrap();
    }
    // Neither an empty outbox nor an unknown project explains a refusal.
    assert!(!waits() && !f.store.waits_for_delivery(Uuid::new_v4(), Area::Main));
    assert_eq!(switch(), Ok(()));

    let Fixture {
        dir,
        store,
        project,
    } = f;
    drop(store);
    let store = Store::open(&dir.path().join("data")).unwrap();
    let old = reports[0]["queueId"].as_str().unwrap();
    let old = Uuid::parse_str(old).unwrap();
    let startup = store.recover_open().unwrap();
    let now = startup.areas[&(project, Area::Main)].as_ref().unwrap();
    assert_ne!(now.queue_id, old);
    let (back, _) = store.choose_conversation(now, Some(old)).unwrap();
    assert_eq!(back.queue_id, old);
    let queue = store.session(project, Area::Main).unwrap().queue().unwrap();
    assert!(queue.pending_reports.is_empty());
    for report in &reports {
        assert_eq!(mark(&queue, report), "bindingMoved");
    }
    assert!(
        store
            .pending_reports(project, Area::Main)
            .unwrap()
            .is_empty()
    );
    let startup = store.recover_open().unwrap();
    startup.view(&store, project, Area::Main).unwrap();
}

/// If the last sync fails, nobody knows yet whether the change is safe. The record is shown until that is certain, and the
/// next confirmation of the same record finds out.
#[test]
fn a_late_disk_error_ends_the_delivery_only_once() {
    let f = Fixture::new();
    let reports = f.finish(Area::Main, 2);
    let session = f.session(Area::Main);
    let retire = |report: &Value| session.retire_report(report, "bindingMoved", None);

    inject("main/queue.json", Fault::Directory, || {
        retire(&reports[0]).unwrap()
    });
    assert_eq!(f.queue(Area::Main).pending_reports, reports[1..]);

    let write = || retire(&reports[1]);
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, write),
        Error::DurabilityUncertain
    );
    let shown = || session.report_snapshot().unwrap().pending_reports;
    assert_eq!(shown(), reports[1..]);
    assert_eq!(retire(&reports[0]).unwrap_err(), Error::StaleRevision);
    assert_eq!(shown(), reports[1..]);
    retire(&reports[1]).unwrap();
    assert!(shown().is_empty());
    assert_eq!(retire(&reports[1]).unwrap_err(), Error::StaleRevision);
    let queue = f.queue(Area::Main);
    for report in &reports {
        assert_eq!(mark(&queue, report), "bindingMoved");
    }
}

/// The controller has saved the result, and only the last sync of that news failed. Then there is nothing left to end.
#[test]
fn a_delivered_result_is_never_marked() {
    let f = Fixture::new();
    let reports = f.finish(Area::Main, 1);
    let session = f.session(Area::Main);
    let before = f.queue(Area::Main);
    let write = || session.confirm_report(&reports[0], None);
    assert_eq!(
        failing("main/queue.json", Fault::QueueSyncTwice, write),
        Error::DurabilityUncertain
    );
    let late = session.retire_report(&reports[0], "bindingMoved", None);
    assert_eq!(late.unwrap_err(), Error::StaleRevision);
    let mut queue = f.queue(Area::Main);
    assert!(queue.pending_reports.is_empty());
    assert!(mark(&queue, &reports[0]).is_null());
    // The arrival took the record away and changed nothing else, not even what the result says about its origin.
    queue.pending_reports = before.pending_reports.clone();
    assert_eq!(queue.fingerprint(), before.fingerprint());
}

/// All other changes of a queue leave its deliveries and the reasons for ended ones alone.
#[test]
fn only_a_decision_ends_a_delivery() {
    let f = Fixture::new();
    let reports = f.finish(Area::Main, 2);
    let session = f.session(Area::Main);
    let stale = |edit: &dyn Fn(&mut Queue)| {
        let mut next = f.queue(Area::Main);
        let before = f.everything();
        next.version += 1;
        edit(&mut next);
        assert_eq!(session.save_queue(&next).unwrap_err(), Error::StaleRevision);
        assert_eq!(f.everything(), before);
    };
    stale(&|q| {
        q.pending_reports.remove(0);
    });
    stale(&|q| q.pending_reports.clear());
    stale(&|q| q.pending_reports.swap(0, 1));
    stale(&|q| q.results[0]["undelivered"] = json!({"reason": "bindingMoved", "at": 1}));
    session
        .retire_report(&reports[0], "bindingMoved", None)
        .unwrap();
    stale(&|q| q.pending_reports.insert(0, reports[0].clone()));
    stale(&|q| q.pending_reports.push(reports[0].clone()));
    stale(&|q| q.pending_reports.push(reports[1].clone()));
    stale(&|q| {
        q.results.remove(0);
    });
    stale(&|q| {
        let row = q.results[0].as_object_mut().unwrap();
        row.remove("undelivered");
    });
    stale(&|q| q.results[0]["undelivered"]["reason"] = json!("another"));

    // An ordinary change still goes through and carries the decision along.
    let mut next = f.queue(Area::Main);
    next.version += 1;
    next.paused = Some("manual".into());
    session.save_queue(&next).unwrap();
    let after = f.queue(Area::Main);
    assert_eq!(after.pending_reports, reports[1..]);
    assert_eq!(mark(&after, &reports[0]), "bindingMoved");
}

/// A result says where its message came from only if the digest in the record agrees. An older or damaged one says nothing,
/// but it can still be delivered.
#[test]
fn a_result_proves_where_it_came_from() {
    let f = Fixture::new();
    let reports = f.finish(Area::Main, 1);
    let queue = f.queue(Area::Main);
    let read = |from: Option<Value>| {
        let mut queue = queue.clone();
        let row = queue.results[0].as_object_mut().unwrap();
        row.remove("sharedProvenance");
        row.extend(from.map(|from| ("sharedProvenance".into(), from)));
        let report = Report::checked(&queue, &reports[0], f.project, Area::Main).unwrap();
        assert_eq!(json!(report), reports[0], "written back as it was");
        report.provenance()
    };
    let saved = queue.results[0]["sharedProvenance"].clone();
    assert_eq!(saved, json!(origin(Area::Main)));
    assert_eq!(read(Some(saved.clone())), Some(origin(Area::Main)));
    assert_eq!(read(None), None);
    for (field, value) in [
        ("format", json!(2)),
        ("account", json!("another")),
        ("computer", json!("another")),
        ("identityVersion", json!(4)),
        ("path", json!("/another")),
        ("conversation", json!("another")),
        ("target", json!("another")),
        ("targetVersion", json!(8)),
        ("targetVersion", json!("8")),
        ("later", json!(true)),
    ] {
        let mut changed = saved.clone();
        changed[field] = value;
        assert_eq!(read(Some(changed)), None, "{field}");
    }
}

/// Going back to an earlier version keeps the deliveries. It knows exactly these fields of a record, refuses any other, and
/// then sends nothing more from that area.
#[test]
fn an_earlier_version_can_still_deliver() {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    #[allow(dead_code)]
    struct Earlier {
        project_id: Uuid,
        chat_area: Area,
        queue_id: Uuid,
        item_id: Uuid,
        execution_id: Uuid,
        run_id: Uuid,
        status: String,
        occurred_at: u64,
        shared_scope: String,
    }
    let f = Fixture::new();
    for report in f.finish(Area::Main, 2) {
        serde_json::from_value::<Earlier>(report).unwrap();
    }
}
