//! A confirmed decision/terminal and its successor are two different publications.
use super::*;
use crate::runtime::tests::checkpoints::Cut;

const QUEUE: &str = "main/queue.json";
fn retry(g: &Gated) -> u64 {
    g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
        .unwrap()
        .generation
}
fn pending(g: &Gated) -> bool {
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .queue_pending()
        .unwrap()
}
fn conflicts(g: &Gated, fields: &[&str]) {
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join(QUEUE);
    let original = fs::read(&path).unwrap();
    let before = g.q();
    let uncertain = pending(g);
    let frames = g.frames().len();
    for field in fields {
        let mut q = before.clone();
        match *field {
            "receipt" => q.submissions.last_mut().unwrap()["draftRevision"] = json!(71),
            "result" => q.results.push(json!({"executionId":Uuid::new_v4()})),
            "report" => q.pending_reports.push(json!({"format":0})),
            "context" => {
                q.continuation = Some(crate::storage::conversations::Continuation {
                    generation: 1,
                    session: Uuid::new_v4(),
                    tokens: None,
                })
            }
            "display" => q.display_batch = Some(json!({"format":99})),
            "tail" => q.items.last_mut().unwrap()["text"] = json!("changed"),
            "text" => q.items[0]["text"] = json!("changed"),
            "state" => q.items[0]["state"] = json!("running"),
            "phase" => q.items[0]["phase"] = json!("written"),
            "owner" => {
                let id = json!(Uuid::new_v4());
                q.items[0]["executionId"] = id.clone();
                let record = q
                    .submissions
                    .iter_mut()
                    .find(|r| r["itemId"] == q.items[0]["itemId"])
                    .unwrap();
                record["execution"]["executionId"] = id;
            }
            "generation" => {
                let record = q
                    .submissions
                    .iter_mut()
                    .find(|r| r["itemId"] == q.items[0]["itemId"])
                    .unwrap();
                record["execution"]["generation"] = json!(g.t.generation + 1);
            }
            "revision" => q.items[0]["revision"] = json!(77),
            "claimed" => q.items[0]["claimedRevision"] = json!(77),
            "manifest" => q.items[0]["attachments"] = json!([{}]),
            "duplicate" => q.submissions.push(q.submissions.last().unwrap().clone()),
            "empty" => q.items.clear(),
            "empty-head" => {
                q.head = Some(g.id);
                q.items.clear();
            }
            "empty-version" => {
                q.version += 1;
                q.items.clear();
            }
            "empty-queue" => {
                q.queue_id = Uuid::new_v4();
                q.items.clear();
            }
            "pause" => q.paused = Some("manual".into()),
            "pause-next" => {
                q.paused = Some("manual".into());
                q.version += 1;
            }
            "wrong-pause" => q.paused = Some("restarted".into()),
            "version" => q.version += 1,
            "attempt" => q.items[0]["flowAttempt"]["retriesUsed"] = json!(99),
            "identity" => {
                let id = json!(Uuid::new_v4());
                let row = q
                    .submissions
                    .iter_mut()
                    .find(|s| s["itemId"] == q.items[0]["itemId"])
                    .unwrap();
                row["submissionId"] = id.clone();
                q.items[0]["submissionId"] = id;
            }
            _ => unreachable!(),
        }
        let changed = serde_json::to_vec(&q).unwrap();
        fs::write(&path, &changed).unwrap();
        assert_eq!(retry(g), g.t.generation, "accepted {field}");
        assert!(locked(&g.slot()).state.recovery_pending);
        assert_eq!(pending(g), uncertain);
        assert!(fs::read(&path).unwrap() == changed, "overwrote {field}");
        assert_eq!(g.frames().len(), frames);
    }
    fs::write(path, original).unwrap();
}
const CONTENT: &[&str] = &[
    "receipt",
    "result",
    "report",
    "context",
    "display",
    "text",
    "tail",
    "identity",
    "manifest",
    "duplicate",
    "revision",
];
const HEAD: &[&str] = &[
    "state",
    "phase",
    "version",
    "empty",
    "owner",
    "generation",
    "claimed",
    "pause",
];

fn finish_retry(g: &Gated, version: u64) {
    let next = retry(g);
    assert_ne!(next, g.t.generation);
    assert_eq!(target(&g.r, &g.store, g.key).generation, next);
    let saved = g.q().fingerprint().unwrap();
    assert_eq!(retry(g), next);
    assert_eq!(retry(g), next);
    assert_eq!(g.q().version, version);
    assert!(g.q().fingerprint().unwrap() == saved);
    assert!(!pending(g));
    assert_eq!(g.frames().len(), 1);
}

#[derive(Clone, Copy)]
enum Entry {
    Resume,
    Review,
    Terminal,
}
fn handoff(entry: Entry) {
    let g = prepare(Task::Plain);
    g.tail();
    g.tail();
    match entry {
        Entry::Resume => {
            assert!(g.action(Pause {
                version: g.q().version
            }));
            g.finish("success");
        }
        Entry::Review => inject(QUEUE, Fault::Replace, || g.finish("success")),
        Entry::Terminal => {}
    }
    let prior = g.q();
    let version = prior.version;
    inject(QUEUE, Fault::DirectoryAfterSave, || match entry {
        Entry::Resume => assert!(g.action(Resume { version })),
        Entry::Review => assert!(g.action(Review {
            version,
            execution_id: serde_json::from_value(prior.items[0]["executionId"].clone()).unwrap(),
            keep_paused: false,
        })),
        Entry::Terminal => g.finish("success"),
    });
    let claim = g.q();
    let c = version + 2;
    assert_eq!(claim.version, c);
    assert_eq!(claim.items[0]["state"], "dispatching");
    assert_eq!(claim.results.len(), 1);
    let view = || g.startup.view(&g.store, g.key.0, g.key.1).unwrap();
    let baseline = view();
    assert!(baseline.queue_pending && pending(&g));
    assert_eq!(baseline.queue.version, c - 1);
    assert_eq!(baseline.queue.items[0].state, "waiting");
    assert!(baseline.queue.items[0].execution_id.is_none());
    // The durable decision survives in the index but grants no capability on a pending view.
    assert!(baseline.review_decision.is_none() && baseline.review_decisions.is_empty());
    if matches!(entry, Entry::Review) {
        assert_eq!(claim.submissions[0]["reviewDecision"]["version"], c - 1);
        assert_eq!(claim.results[0]["reviewed"], true);
    }
    assert_eq!(locked(&g.slot()).state.queue_version, c - 1);
    assert_eq!(g.frames().len(), 1);
    conflicts(&g, CONTENT);
    conflicts(&g, HEAD);
    inject("main", Fault::Directory, || {
        assert_eq!(retry(&g), g.t.generation)
    });
    assert!(view().queue_pending && g.q().version == c);
    // Confirmation of C succeeds, then the settlement fails before rename.
    inject(QUEUE, Fault::Replace, || {
        assert_eq!(retry(&g), g.t.generation)
    });
    assert!(!pending(&g));
    assert_eq!(g.q().version, c);
    conflicts(&g, CONTENT);
    conflicts(&g, HEAD);
    inject(QUEUE, Fault::QueueSyncTwice, || {
        assert_eq!(retry(&g), g.t.generation)
    });
    assert!(view().queue_pending && view().queue.version == c);
    let held = g.q();
    assert_eq!(held.version, c + 1);
    assert_eq!(held.items[0]["state"], "unknown");
    assert!(held.items[0]["executionId"] == claim.items[0]["executionId"]);
    assert!(held.results == claim.results && held.items[1] == claim.items[1]);
    conflicts(&g, CONTENT);
    conflicts(&g, HEAD);
    conflicts(&g, &["wrong-pause"]);
    finish_retry(&g, c + 1);
    if matches!(entry, Entry::Review) {
        assert_eq!(view().review_decision.unwrap()["version"], c - 1);
    }
    g.r.shutdown();
}
#[test]
fn rh4_resume_claim_barriers() {
    handoff(Entry::Resume);
}
#[test]
fn rh4_review_claim_barriers() {
    handoff(Entry::Review);
}
#[test]
fn rh4_terminal_claim_barriers() {
    handoff(Entry::Terminal);
}

fn before_claim(fields: &[&str]) {
    let g = prepare(Task::Plain);
    g.tail();
    g.tail();
    inject(QUEUE, Fault::ReplaceAfterSave, || g.finish("success"));
    let q = g.q();
    assert!(q.head.is_none() && q.paused.is_none() && !pending(&g));
    conflicts(&g, fields);
    inject(QUEUE, Fault::QueueSyncTwice, || {
        assert_eq!(retry(&g), g.t.generation)
    });
    assert!(pending(&g));
    assert_eq!(g.q().paused.as_deref(), Some("manual"));
    conflicts(&g, CONTENT);
    conflicts(&g, &["wrong-pause", "empty", "version"]);
    finish_retry(&g, q.version + 1);
    g.r.shutdown();
}
#[test]
fn rh4_waiting_entire_preimage() {
    before_claim(CONTENT);
}
#[test]
fn rh4_empty_is_not_a_disposition() {
    before_claim(&["empty-queue", "empty-head", "empty-version", "empty"]);
}
#[test]
fn rh4_headless_pause_requires_publication() {
    before_claim(&["pause", "pause-next"]);
}
#[test]
fn rh4_durable_claim_requires_dispatching() {
    let g = prepare(Task::Plain);
    g.tail();
    locked(&g.slot()).cut = Some(Cut::Claimed);
    g.finish("success");
    let c = g.q().version;
    assert!(!pending(&g));
    conflicts(&g, HEAD);
    conflicts(&g, CONTENT);
    finish_retry(&g, c + 1);
    assert_eq!(g.q().items[0]["state"], "unknown");
    g.r.shutdown();
}
#[test]
fn rh4_admission_read_failure_retires_only_the_new_claim() {
    let g = prepare(Task::Plain);
    g.tail();
    let old = locked(&g.slot()).state.execution.unwrap();
    inject(QUEUE, Fault::ReadAfterClaim, || g.finish("success"));
    let q = g.q();
    let state = locked(&g.slot()).state.clone();
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(q.results.len(), 1);
    assert!(q.results[0]["executionId"] == json!(old.execution_id));
    assert_eq!(q.results[0]["status"], "succeeded");
    assert!(
        state
            .execution
            .is_some_and(|owner| owner != old && json!(owner) == q.submissions[1]["execution"])
    );
    assert_eq!(state.outcome, Some(TurnOutcome::Unknown));
    assert_eq!(state.queue_version, q.version);
    assert_eq!(retry(&g), g.t.generation);
    assert_eq!(g.q().version, q.version);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn rh4_lost_witness_is_not_confirmation() {
    for stage in ["claim", "pause", "settle"] {
        let g = prepare(Task::Plain);
        g.tail();
        let fault = if stage == "pause" {
            Fault::ReplaceAfterSave
        } else {
            Fault::DirectoryAfterSave
        };
        inject(QUEUE, fault, || g.finish("success"));
        if stage != "claim" {
            inject(QUEUE, Fault::QueueSyncTwice, || {
                assert_eq!(retry(&g), g.t.generation)
            });
        }
        assert!(pending(&g));
        let q = g.q();
        g.store
            .session(g.key.0, g.key.1)
            .unwrap()
            .confirm_queue(&q)
            .unwrap();
        assert!(!pending(&g));
        assert_eq!(retry(&g), g.t.generation);
        assert!(locked(&g.slot()).state.recovery_pending);
        assert!(g.q().fingerprint().unwrap() == q.fingerprint().unwrap());
        assert_eq!(g.frames().len(), 1);
        g.r.shutdown();
    }
}

#[test]
fn rh4_review_without_its_witness_cannot_pause_a_successor() {
    let g = prepare(Task::Plain);
    g.tail();
    inject(QUEUE, Fault::Replace, || g.finish("success"));
    let before = g.q();
    inject(QUEUE, Fault::QueueSyncTwice, || {
        assert!(!g.action(Review {
            version: before.version,
            execution_id: serde_json::from_value(before.items[0]["executionId"].clone()).unwrap(),
            keep_paused: false,
        }));
    });
    let after = g.q();
    assert!(pending(&g) && after.paused.is_none());
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .confirm_queue(&after)
        .unwrap();
    assert_eq!(retry(&g), g.t.generation);
    assert!(locked(&g.slot()).state.recovery_pending);
    assert!(g.q().fingerprint().unwrap() == after.fingerprint().unwrap());
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn rh4_flow_restarted_pause_requires_exact_witness() {
    let g = Gated::new();
    g.tail();
    let before = g.q();
    let epoch = g.epoch();
    inject(QUEUE, Fault::QueueSyncTwice, || {
        locked(&g.slot()).fail(Failure::Exited)
    });
    assert!(pending(&g));
    assert_eq!(g.q().paused.as_deref(), Some("restarted"));
    assert_eq!(g.view()["version"], before.version);
    conflicts(&g, CONTENT);
    conflicts(&g, &["pause", "empty", "version"]);
    finish_retry(&g, before.version + 1);
    g.tick(epoch);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn rh4_same_version_change_before_writer_cannot_be_overwritten() {
    let g = prepare(Task::Plain);
    g.tail();
    inject(QUEUE, Fault::ReplaceAfterSave, || g.finish("success"));
    let q = g.q();
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join(QUEUE);
    let original = fs::read(&path).unwrap();
    let mut other = q.clone();
    other.submissions.last_mut().unwrap()["draftRevision"] = json!(72);
    let bytes = serde_json::to_vec(&other).unwrap();
    fs::write(&path, &bytes).unwrap();
    // Simulate the change after the dispatcher's read but before the writer lock.
    let before = q.fingerprint().unwrap();
    for preflight in [false, true] {
        let mut stale = q.clone();
        if preflight {
            stale.items[0]["directOnly"] = json!(true);
        }
        let source = crate::runtime::queue::Dispatch::Successor(Uuid::new_v4(), &before);
        assert!(locked(&g.slot()).dispatch(&g.store, stale, source).is_err());
        assert!(fs::read(&path).unwrap() == bytes);
        assert!(!pending(&g));
    }
    fs::write(path, original).unwrap();
    finish_retry(&g, q.version + 1);
    g.r.shutdown();
}

#[test]
fn rh4_same_version_ack_preserves_delayed_ticket() {
    use crate::runtime::shared::{Access, Lease, Origin};
    for uncertain in [false, true] {
        let g = prepare(Task::Plain);
        let proof = Arc::new(());
        let deadline = Instant::now() + Duration::from_secs(30);
        let clock = Arc::new(Mutex::new(deadline.into()));
        let access = Access {
            target: g.t,
            socket: Uuid::new_v4(),
            viewer: "fixture".into(),
            deadline,
            models: false,
            lease: Lease {
                scope: "fixture".into(),
                provenance: None,
                account: Arc::downgrade(&proof),
                link: Arc::downgrade(&proof),
                connection: Arc::downgrade(&clock),
                expires: u64::MAX,
            },
        };
        g.r.shared_send(
            &g.store,
            &access,
            Uuid::new_v4().to_string(),
            1,
            "hold".into(),
            Origin::Desktop,
        )
        .unwrap();
        g.finish("success");
        g.written(2);
        g.finish("success");
        let report =
            g.r.queued_reports(&g.store, g.t, &access.lease)
                .unwrap()
                .pop()
                .unwrap();
        let mut req = input(&g.store, g.t, "@llsccai-task fixture-gated");
        req.workflow = true;
        g.r.submit_text(&g.store, req).unwrap();
        g.written(3);
        assert!(g.tool(task_mcp::CREATE, proposal("")));
        g.finish("success");
        g.tail();
        let epoch = g.epoch();
        let version = g.q().version;
        let ack = || g.r.save_report_ack(&g.store, g.t, &access.lease, &report);
        let path = g
            ._dir
            .path()
            .join("data/sessions")
            .join(g.key.0.to_string())
            .join(QUEUE);
        let original = fs::read(&path).unwrap();
        let mut bad = g.q();
        bad.items[1]["text"] = json!("changed");
        let bytes = serde_json::to_vec(&bad).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(ack().is_err());
        assert!(
            g.r.submit_text(&g.store, input(&g.store, g.t, "tail"))
                .is_err()
        );
        assert!(fs::read(&path).unwrap() == bytes);
        fs::write(path, original).unwrap();
        inject(QUEUE, Fault::Replace, || assert!(ack().is_err()));
        assert_eq!(g.q().pending_reports.len(), 1);
        if uncertain {
            inject(QUEUE, Fault::QueueSyncTwice, || assert!(ack().is_err()));
        } else {
            ack().unwrap();
        }
        assert!(g.q().pending_reports.is_empty());
        assert_eq!(g.q().version, version);
        assert_eq!(g.frames().len(), 3);
        g.tick(epoch);
        g.written(4);
        assert!(g.q().pending_reports.is_empty());
        assert_eq!(g.q().version, version + 2);
        assert!(ack().is_err());
        g.r.shutdown();
    }
}

#[test]
fn rh4_delayed_claim_checks_published_content() {
    let g = Gated::new();
    g.tail();
    let epoch = g.epoch();
    let slot = g.slot();
    locked(&slot).cut = Some(Cut::Claimed);
    inject(QUEUE, Fault::ReadAfterSave, || {
        assert!(
            locked(&slot)
                .wake_flow(epoch, Instant::now() + Duration::from_secs(6))
                .is_err()
        );
    });
    let c = g.q().version;
    assert!(g.q().head.is_some() && !pending(&g));
    conflicts(&g, &["attempt", "state", "empty"]);
    conflicts(&g, CONTENT);
    finish_retry(&g, c + 1);
    g.tick(epoch);
    assert_eq!(g.q().items[0]["state"], "unknown");
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}
