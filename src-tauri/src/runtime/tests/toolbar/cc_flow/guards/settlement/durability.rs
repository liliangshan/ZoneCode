//! Real queue and project writes. All injections are on the owning test thread.
use super::*;
use crate::storage::{CloseIntent, Error, ProjectState};

fn gate(g: &Gated) -> Option<CloseIntent> {
    g.store
        .list_projects()
        .unwrap()
        .into_iter()
        .find(|row| row.project_id == g.key.0)
        .unwrap()
        .closing
}
fn exit(g: &Gated) {
    locked(&g.slot()).receive(g.t.generation, Err(crate::runtime::Failure::Exited));
}
fn retry(g: &Gated) -> u64 {
    g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
        .unwrap()
        .generation
}
fn held_id(q: &Queue) -> Uuid {
    serde_json::from_value(q.items[0]["executionId"].clone()).unwrap()
}

#[test]
fn z18_begin_sync() {
    for kind in [CloseKind::Close, CloseKind::Archive, CloseKind::Remove] {
        for fault in [Fault::DirectoryTwice, Fault::DirectoryThenRead] {
            let g = prepare(Task::Plain);
            let id = g.key.0;
            let begin = || g.r.begin_close(&g.store, id, kind);
            let before = flushed(&g.r, g.key);
            inject("projects", fault, || {
                assert_eq!(begin().unwrap_err(), Error::DurabilityUncertain)
            });
            let original = gate(&g).unwrap();
            let second = begin();
            let cancel = g.r.cancel_close(&g.store, id, original.token);
            println!(
                "z18 begin {kind:?}/{fault:?} visible=true recovered={} cancelled={}",
                second.is_ok(),
                cancel.is_ok()
            );
            assert_eq!(second.unwrap().intent, original);
            assert!(cancel.unwrap().closing.is_none());
            assert!(g.r.cancel_close(&g.store, id, original.token).is_err());
            assert_eq!(before, flushed(&g.r, g.key));
            g.r.shutdown();
        }
    }
}

#[test]
fn z18_gate_retry_cancel_and_restart() {
    let mut g = prepare(Task::Plain);
    let id = g.key.0;
    let before = flushed(&g.r, g.key);
    let begin = || g.r.begin_close(&g.store, id, CloseKind::Close);
    inject("projects", Fault::Replace, || assert!(begin().is_err()));
    assert!(gate(&g).is_none() && !locked(&g.slot()).flow_closing);
    inject("projects", Fault::DirectoryTwice, || {
        assert!(begin().is_err())
    });
    let intent = gate(&g).unwrap();
    let live = g.r.live_confirmation(id, intent).unwrap();
    assert_eq!(live.intent, intent);
    assert_eq!(live.affected.len(), 1);
    assert!(
        g.r.live_confirmation(
            id,
            CloseIntent {
                token: Uuid::new_v4(),
                ..intent
            }
        )
        .is_none()
    );
    assert!(json!(live).get("uncertainBegin").is_none());
    assert_eq!(
        g.r.pending_close(id, CloseKind::Close).unwrap().intent,
        intent
    );
    for area in [Area::Main, Area::Parallel] {
        let peer = locked(&g.r.registry).slots[&(id, area)].clone();
        assert!(locked(&peer).flow_closing);
        let target = if area == Area::Main {
            g.t
        } else {
            target(&g.r, &g.store, (id, area))
        };
        assert!(
            g.r.submit_text(&g.store, input(&g.store, target, "hold"))
                .is_err()
        );
    }
    assert!(g.r.begin_close(&g.store, id, CloseKind::Remove).is_err());
    assert!(g.r.cancel_close(&g.store, id, Uuid::new_v4()).is_err());
    inject("projects", Fault::Read, || assert!(begin().is_err()));
    inject("projects", Fault::Directory, || {
        assert!(g.r.cancel_close(&g.store, id, intent.token).is_err())
    });
    assert_eq!(gate(&g), Some(intent));
    assert_eq!(flushed(&g.r, g.key), before);
    g.r.cancel_close(&g.store, id, intent.token).unwrap();
    inject("projects", Fault::DirectoryThenRead, || {
        assert!(begin().is_err())
    });
    let latest = gate(&g).unwrap();
    assert_ne!(latest.token, intent.token);
    assert!(
        g.r.finish_close(&g.store, &mut g.startup, id, intent.token)
            .is_err()
    );
    let log = profile(&g.store, g.key).join("received.jsonl");
    g.r.shutdown();
    let mut startup = g.store.recover_open().unwrap();
    let fresh = controlled(fixture, 5);
    fresh.open(&g.store, &startup, id);
    assert!(fresh.states().is_empty());
    assert!(fresh.live_confirmation(id, latest).is_none());
    assert!(
        fresh
            .review_close(&g.store, &mut startup, id, intent.token)
            .is_err()
    );
    assert_eq!(
        fresh
            .review_close(&g.store, &mut startup, id, latest.token)
            .unwrap()
            .state,
        ProjectState::Closed
    );
    assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 1);
    assert_eq!(g.q().items[0]["state"], "unknown");
    println!(
        "z18 begin pre-move intact, both gated, repeated faults, stale token rejected, restart users=+0"
    );
}

/// A failed release may be visible on disk. A webview reload must still find
/// the original gate and must not turn an explicit cancel into a stop.
#[test]
fn z18_gate_release_survives_reload() {
    for (kind, cancel) in [
        (CloseKind::Close, true),
        (CloseKind::Archive, false),
        (CloseKind::Remove, false),
    ] {
        let mut g = prepare(Task::Plain);
        let id = g.key.0;
        let slot = g.slot();
        let log = profile(&g.store, g.key).join("received.jsonl");
        if !cancel {
            g.finish("success");
        }
        let q = g.q();
        inject("projects", Fault::DirectoryThenRead, || {
            assert!(g.r.begin_close(&g.store, id, kind).is_err());
        });
        let intent = gate(&g).unwrap();
        if !cancel {
            let action = if kind == CloseKind::Archive {
                crate::storage::ProjectAction::Archive
            } else {
                crate::storage::ProjectAction::Remove
            };
            assert!(
                g.r.project_action(&g.store, &mut g.startup, id, ProjectState::Open, action)
                    .is_err()
            );
            assert_eq!(gate(&g), Some(intent));
        }
        assert_eq!(g.r.begin_close(&g.store, id, kind).unwrap().intent, intent);
        let resolve = |g: &mut Gated| {
            if cancel {
                g.r.cancel_close(&g.store, id, intent.token)
            } else {
                g.r.finish_close(&g.store, &mut g.startup, id, intent.token)
            }
        };
        inject("projects", Fault::DirectoryTwice, || {
            assert_eq!(resolve(&mut g).unwrap_err(), Error::DurabilityUncertain);
        });
        let path = g._dir.path().join(format!("data/projects/{id}.json"));
        let visible = fs::read(&path).unwrap();
        assert!(serde_json::from_slice::<Value>(&visible).unwrap()["closing"].is_null());
        assert_eq!(gate(&g), Some(intent), "lost gate on reload");
        assert_eq!(
            g.store.pending_release(id, intent.token),
            Some(if cancel {
                crate::storage::CloseDecision::Cancel
            } else {
                crate::storage::CloseDecision::Stop
            })
        );
        assert!(g.store.pending_release(id, Uuid::new_v4()).is_none());
        let mut foreign: Value = serde_json::from_slice(&visible).unwrap();
        foreign["displayName"] = json!("changed");
        let bad = serde_json::to_vec(&foreign).unwrap();
        fs::write(&path, &bad).unwrap();
        assert_eq!(resolve(&mut g).unwrap_err(), Error::StaleRevision);
        assert!(fs::read(&path).unwrap() == bad);
        fs::write(&path, &visible).unwrap();
        assert!(g.r.cancel_close(&g.store, id, Uuid::new_v4()).is_err());
        if cancel {
            assert!(
                g.r.finish_close(&g.store, &mut g.startup, id, intent.token)
                    .is_err()
            );
            assert!(locked(&slot).flow_closing);
        } else {
            assert!(
                g.r.review_close(&g.store, &mut g.startup, id, intent.token)
                    .is_err()
            );
        }
        inject("projects", Fault::Directory, || {
            assert!(resolve(&mut g).is_err())
        });
        let row = resolve(&mut g).unwrap();
        assert!(row.closing.is_none() && resolve(&mut g).is_err());
        assert_eq!(row.removed, kind == CloseKind::Remove);
        assert_eq!(row.state == ProjectState::Open, cancel);
        assert_eq!(fs::read(path).unwrap(), visible);
        assert!(json!(g.q()) == json!(q));
        assert_eq!(fs::read_to_string(log).unwrap().lines().count(), 1);
        println!("z18 {kind:?} cancel={cancel} same_gate=true second_sync_only=true replay=0");
        g.r.shutdown();
    }
}

#[test]
fn z18_review_close_requires_durable_hold_and_release() {
    let mut g = prepare(Task::Plain);
    let id = g.key.0;
    let intent =
        g.r.begin_close(&g.store, id, CloseKind::Close)
            .unwrap()
            .intent;
    g.r.shutdown();
    let r = controlled(fixture, 5);
    let before = g.q();
    let mut review = || r.review_close(&g.store, &mut g.startup, id, intent.token);
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        assert_eq!(review().unwrap_err(), Error::DurabilityUncertain);
    });
    inject("main", Fault::Directory, || assert!(review().is_err()));
    inject("projects", Fault::DirectoryThenRead, || {
        assert_eq!(review().unwrap_err(), Error::DurabilityUncertain);
    });
    assert_eq!(review().unwrap().state, ProjectState::Closed);
    assert!(review().is_err());
    let held = g.q();
    assert_eq!(held.version, before.version + 1);
    assert_eq!(held_id(&held), held_id(&before));
    assert_eq!(held.items[0]["state"], "unknown");
    assert!(held.results.is_empty() && r.states().is_empty());
}

#[test]
fn z18_exit_final_barrier_only_syncs_original_decision() {
    let mut g = prepare(Task::Plain);
    g.finish("success");
    let q = g.q();
    let plans = g.r.begin_exit(&g.store).unwrap();
    inject("projects", Fault::DirectoryThenRead, || {
        assert_eq!(
            g.r.resolve_exit(&g.store, &mut g.startup, &plans, true)
                .unwrap_err(),
            Error::DurabilityUncertain
        );
    });
    assert_eq!(
        g.r.retry_exit(&g.store, &mut g.startup).unwrap(),
        Some(true)
    );
    assert_eq!(g.r.retry_exit(&g.store, &mut g.startup).unwrap(), None);
    assert!(g.r.states().is_empty());
    assert!(json!(g.q()) == json!(q));
}

#[test]
fn z18_partial_exit_gate_is_only_cancelled() {
    let mut g = prepare(Task::Plain);
    let id = g.key.0;
    let other = g
        .store
        .list_projects()
        .unwrap()
        .into_iter()
        .find(|p| p.project_id != id)
        .unwrap()
        .project_id;
    g.r.open(&g.store, &g.startup, other);
    ready(&g.r, (other, Area::Main));
    let before = g.q();
    inject("projects", Fault::DirectoryTwice, || {
        assert!(g.r.begin_exit(&g.store).is_err())
    });
    let plans = locked(&g.r.registry)
        .closing
        .values()
        .cloned()
        .collect::<Vec<_>>();
    assert!(!plans.is_empty());
    assert!(
        g.r.resolve_exit(&g.store, &mut g.startup, &plans, true)
            .is_err()
    );
    inject("projects", Fault::Directory, || {
        assert!(g.r.retry_exit(&g.store, &mut g.startup).is_err())
    });
    assert_eq!(
        g.r.retry_exit(&g.store, &mut g.startup).unwrap(),
        Some(false)
    );
    assert_eq!(g.r.retry_exit(&g.store, &mut g.startup).unwrap(), None);
    assert!(
        g.store
            .list_projects()
            .unwrap()
            .iter()
            .all(|p| p.closing.is_none())
    );
    assert_eq!(g.r.states().len(), 4);
    let next = g.r.begin_exit(&g.store).unwrap();
    assert_eq!(next.len(), 2);
    assert!(
        g.r.resolve_exit(&g.store, &mut g.startup, &plans, false)
            .is_err()
    );
    g.r.resolve_exit(&g.store, &mut g.startup, &next, false)
        .unwrap();
    assert_eq!(g.frames().len(), 1);
    assert_eq!(g.q().version, before.version);
    println!("z18 exit projects=2 slots=4 only_cancel=true versions=+0 users=+0");
    g.r.shutdown();
}

#[test]
fn z18_exit_during_close() {
    let mut g = prepare(Task::Plain);
    g.tail();
    let id = g.key.0;
    let original = g.q();
    let slot = g.slot();
    let frames = locked(&slot).flushed;
    let token =
        g.r.begin_close(&g.store, id, CloseKind::Close)
            .unwrap()
            .intent
            .token;
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    inject("main/queue.json", Fault::ReplaceTwice, || exit(&g));
    assert!(locked(&slot).state.recovery_pending);
    assert_eq!(g.q().version, original.version);
    let end = g.r.finish_close(&g.store, &mut g.startup, id, token).err();
    let cancel = g.r.cancel_close(&g.store, id, token).err();
    let review = g.r.review_close(&g.store, &mut g.startup, id, token);
    println!(
        "z18 eof finish={end:?} cancel={cancel:?} review={:?}",
        review.as_ref().err()
    );
    assert_eq!(end, Some(Error::InvalidReference));
    assert!(cancel.is_some());
    assert_eq!(review.unwrap().state, ProjectState::Closed);
    let q = g.q();
    assert_eq!(q.head, original.head);
    assert_eq!(held_id(&q), held_id(&original));
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(q.items.last(), original.items.last());
    assert_eq!(q.version, original.version + 1);
    assert!(q.results.is_empty() && q.paused.is_some());
    let area = locked(&slot);
    assert_eq!(area.flushed, frames);
    assert_eq!(
        area.stream
            .as_ref()
            .unwrap()
            .events
            .iter()
            .filter(|p| matches!(p.event, Output::Terminal { .. }))
            .count(),
        1
    );
    assert_eq!(
        notices.try_iter().map(|n| n.kind).collect::<Vec<_>>(),
        [Kind::Unknown]
    );
    assert!(g.r.states().is_empty());
}

#[test]
fn z18_cancel_before_stop_then_review_after_failed_exit() {
    let mut g = prepare(Task::Plain);
    let id = g.key.0;
    let token =
        g.r.begin_close(&g.store, id, CloseKind::Close)
            .unwrap()
            .intent
            .token;
    let q = g.q();
    let exec = held_id(&q);
    let frames = flushed(&g.r, g.key);
    inject("main/queue.json", Fault::ReplaceTwice, || exit(&g));
    g.r.cancel_close(&g.store, id, token).unwrap();
    assert_ne!(retry(&g), g.t.generation);
    g.t = target(&g.r, &g.store, g.key);
    let held = g.q();
    assert_eq!(held.version, q.version + 1);
    assert_eq!(held_id(&held), exec);
    let decision = || Review {
        version: held.version,
        execution_id: exec,
        keep_paused: true,
    };
    inject("main/queue.json", Fault::QueueSyncThenRead, || {
        assert!(!g.action(decision()))
    });
    assert!(
        g.r.finish_close(&g.store, &mut g.startup, id, token)
            .is_err()
    );
    assert_ne!(retry(&g), g.t.generation);
    g.t = target(&g.r, &g.store, g.key);
    assert!(!g.action(decision()));
    let after = g.q();
    assert_eq!(after.version, held.version + 1);
    assert_eq!(after.results.len(), 1);
    assert_eq!(after.results[0]["executionId"], json!(exec));
    assert_eq!(after.results[0]["reviewed"], true);
    assert_eq!(g.frames().len(), 1);
    println!(
        "z18 close -> eof -> cancel -> review frames={frames:?} hold=1 decision=1 results=1 replay=0"
    );
    g.r.shutdown();
}

#[test]
fn z18_review_sync() {
    let g = prepare(Task::Plain);
    let slot = g.slot();
    exit(&g);
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    let decide = || {
        g.action(Review {
            execution_id: held_id(&q),
            version: q.version,
            keep_paused: true,
        })
    };
    let mut accepted = false;
    inject("main/queue.json", Fault::Directory, || accepted = decide());
    let v = json!(g.startup.view(&g.store, g.key.0, g.key.1).unwrap());
    assert_eq!(v["reviewDecision"]["action"], "stop");
    let current = locked(&slot).current.is_some();
    let changed = retry(&g) != g.t.generation;
    println!(
        "z18 review accepted={accepted} disk_empty={} current={current} retry_changed={changed}",
        g.q().items.is_empty()
    );
    assert!(accepted && !current && changed);
    assert!(!decide());
    assert_eq!(g.q().version, q.version + 1);
    assert_eq!(g.q().results.len(), 1);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z18_review_barriers() {
    for (task, dead, keep, tail, fault) in [
        (Task::Plain, true, true, false, Fault::QueueSyncTwice),
        (Task::Plain, false, false, true, Fault::QueueSyncTwice),
        (Task::Plain, true, false, true, Fault::QueueSyncThenRead),
        (Task::Legacy, false, true, false, Fault::QueueSyncThenRead),
        (Task::Cc, true, true, false, Fault::QueueSyncTwice),
    ] {
        let mut g = prepare(task);
        if tail {
            g.r.submit_text(&g.store, input(&g.store, g.t, "hold"))
                .unwrap();
        }
        if dead {
            exit(&g);
        } else {
            inject("main/queue.json", Fault::Replace, || g.finish("success"));
        }
        let original = g.q();
        let slot = g.slot();
        let version = original.version;
        let execution_id = held_id(&original);
        let frames = g.frames().len();
        let action = || {
            if task == Task::Plain {
                Review {
                    version,
                    execution_id,
                    keep_paused: keep,
                }
            } else {
                RetryStep {
                    version,
                    execution_id,
                }
            }
        };
        inject("main/queue.json", Fault::Replace, || {
            assert!(!g.action(action()))
        });
        assert_eq!(g.q().version, version);
        assert!(!locked(&slot).state.recovery_pending);
        inject("main/queue.json", fault, || assert!(!g.action(action())));
        assert!(!g.action(action()));
        let visible = g.q();
        assert_eq!(visible.version, version + 1);
        assert_eq!(
            visible.submissions[0]["reviewDecision"]["executionId"],
            json!(execution_id)
        );
        assert!(
            g.startup
                .view(&g.store, g.key.0, g.key.1)
                .unwrap()
                .review_decision
                .is_none()
        );
        assert!(locked(&slot).state.recovery_pending);
        assert!(locked(&slot).state.failure.is_some());
        assert!(!locked(&slot).state.execution_ready);
        assert!(
            g.r.begin_close(&g.store, g.key.0, CloseKind::Close)
                .is_err()
        );
        let old = g.t.generation;
        inject("main/queue.json", Fault::Read, || {
            assert_eq!(retry(&g), old)
        });
        inject("main", Fault::Directory, || assert_eq!(retry(&g), old));
        assert_eq!(g.q().version, version + 1);
        let next = retry(&g);
        assert_ne!(next, old);
        assert_eq!(retry(&g), next);
        assert!(!g.action(action()));
        g.t = target(&g.r, &g.store, g.key);
        let q = g.q();
        assert_eq!(q.results, visible.results);
        assert_eq!(q.submissions, visible.submissions);
        assert_eq!(q.version, version + 1 + u64::from(tail && !dead && !keep));
        let proof = g
            .startup
            .view(&g.store, g.key.0, g.key.1)
            .unwrap()
            .review_decision
            .unwrap();
        assert_eq!(proof["executionId"], json!(execution_id));
        assert_eq!(proof["version"], version + 1);
        assert_eq!(proof["generation"], old);
        assert_eq!(g.frames().len(), frames);
        assert!(locked(&slot).current.is_none() && locked(&slot).state.execution.is_none());
        assert!(locked(&slot).state.failure.is_some());
        if tail {
            assert_eq!(q.paused.as_deref(), Some("manual"));
            assert!(g.action(Resume { version: q.version }));
            g.written(frames + 1);
        } else if task != Task::Plain {
            assert_eq!(q.paused.as_deref(), Some("manual"));
            assert_eq!(original.items[0]["flowDone"], q.items[0]["flowDone"]);
        }
        println!(
            "z18 review {task:?} dead={dead} tail={tail} {fault:?} decision=+1 recovery_users=+0 explicit_users={} results={}",
            usize::from(tail),
            q.results.len()
        );
        g.r.shutdown();
    }
}

#[test]
fn z18_wrong_claim_cannot_retire_a_live_hold() {
    let g = prepare(Task::Plain);
    exit(&g);
    let q = g.q();
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let bytes = fs::read(&path).unwrap();
    let decide = || {
        g.action(Review {
            version: q.version,
            execution_id: held_id(&q),
            keep_paused: true,
        })
    };
    for (field, wrong) in [
        ("projectId", json!(Uuid::new_v4())),
        ("chatArea", json!("parallel")),
        ("generation", json!(g.t.generation + 1)),
    ] {
        let mut row: Value = serde_json::from_slice(&bytes).unwrap();
        row["submissions"][0]["execution"][field] = wrong;
        let changed = serde_json::to_vec(&row).unwrap();
        fs::write(&path, &changed).unwrap();
        assert!(!decide(), "foreign {field} accepted");
        assert_eq!(fs::read(&path).unwrap(), changed);
        assert_eq!(locked(&g.slot()).current, Some(held_id(&q)));
    }
    fs::write(&path, bytes).unwrap();
    assert!(decide());
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z18_visible_decision_mismatch_keeps_barrier() {
    let g = prepare(Task::Plain);
    exit(&g);
    let q = g.q();
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        assert!(!g.action(Review {
            version: q.version,
            execution_id: held_id(&q),
            keep_paused: true
        }))
    });
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let bytes = fs::read(&path).unwrap();
    let mut row: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(row["displayBatch"].is_object());
    row["displayBatch"]["format"] = json!(999);
    fs::write(&path, serde_json::to_vec(&row).unwrap()).unwrap();
    assert_eq!(retry(&g), g.t.generation);
    assert!(locked(&g.slot()).state.recovery_pending);
    assert_eq!(g.q().display_batch.unwrap()["format"], 999);
    fs::write(&path, bytes).unwrap();
    assert_ne!(retry(&g), g.t.generation);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z18_dual_eof_retry_exit_and_old_owner() {
    for quit in [false, true] {
        let mut g = prepare(Task::Plain);
        let id = g.key.0;
        let other = target(&g.r, &g.store, (id, Area::Parallel));
        g.r.submit_text(&g.store, input(&g.store, other, "hold"))
            .unwrap();
        saved(&g.store, other, |q| q.items[0]["phase"] == "written");
        let plans = if quit {
            g.r.begin_exit(&g.store).unwrap()
        } else {
            vec![g.r.begin_close(&g.store, id, CloseKind::Close).unwrap()]
        };
        let token = gate(&g).unwrap().token;
        let slot = g.slot();
        let peer = locked(&g.r.registry).slots[&(id, Area::Parallel)].clone();
        inject("main/queue.json", Fault::ReplaceTwice, || exit(&g));
        let main = g.t;
        g.key.1 = Area::Parallel;
        g.t = other;
        g.finish("success");
        let saved_peer = g.q();
        assert_eq!(saved_peer.results.len(), 1);
        g.key.1 = Area::Main;
        g.t = main;
        let initial = g.q();
        if quit {
            inject("main/queue.json", Fault::Replace, || {
                assert!(
                    g.r.resolve_exit(&g.store, &mut g.startup, &plans, true)
                        .is_err()
                )
            });
            assert_eq!(
                g.r.retry_exit(&g.store, &mut g.startup).unwrap(),
                Some(true)
            );
            assert_eq!(g.r.retry_exit(&g.store, &mut g.startup).unwrap(), None);
            assert_eq!(gate(&g).unwrap().token, token);
        } else {
            assert!(
                g.r.finish_close(&g.store, &mut g.startup, id, Uuid::new_v4())
                    .is_err()
            );
            let original = locked(&slot).unconfirmed.unwrap();
            locked(&slot).unconfirmed = Some(Execution {
                execution_id: Uuid::new_v4(),
                ..original
            });
            assert_eq!(
                g.r.finish_close(&g.store, &mut g.startup, id, token)
                    .unwrap_err(),
                Error::StaleRevision
            );
            assert_eq!(g.q().version, initial.version);
            locked(&slot).unconfirmed = Some(original);
            inject("main/queue.json", Fault::Read, || {
                assert!(
                    g.r.review_close(&g.store, &mut g.startup, id, token)
                        .is_err()
                )
            });
            assert!(g.r.cancel_close(&g.store, id, token).is_err());
            g.r.review_close(&g.store, &mut g.startup, id, token)
                .unwrap();
            assert!(
                g.r.review_close(&g.store, &mut g.startup, id, token)
                    .is_err()
            );
        }
        assert_eq!(g.q().version, initial.version + 1);
        assert_eq!(g.q().items[0]["state"], "unknown");
        assert_eq!(
            g.store
                .session(id, Area::Parallel)
                .unwrap()
                .queue()
                .unwrap()
                .results,
            saved_peer.results
        );
        assert_eq!((locked(&slot).flushed[0], locked(&peer).flushed[0]), (1, 1));
        assert!(g.r.states().is_empty());
        println!("z18 dual quit={quit} users=1/1 main_unknown=1 peer_results=1 replay=0");
    }
}

#[test]
fn z18_retry_retired_waiting() {
    for task in [Task::Plain, Task::Legacy, Task::Cc] {
        let mut g = prepare(task);
        g.tail();
        let users = g.frames().len();
        inject("main/queue.json", Fault::QueueSyncThenRead, || {
            g.finish("success")
        });
        let retired = g.q();
        assert!(locked(&g.slot()).state.recovery_pending);
        inject("main", Fault::Directory, || {
            assert_eq!(retry(&g), g.t.generation)
        });
        inject("main/queue.json", Fault::Replace, || {
            assert_eq!(retry(&g), g.t.generation)
        });
        assert_eq!(g.q().version, retired.version);
        assert_ne!(retry(&g), g.t.generation);
        g.t = target(&g.r, &g.store, g.key);
        let held = g.q();
        assert_eq!(held.paused.as_deref(), Some("manual"));
        assert_eq!(held.submissions, retired.submissions);
        assert_eq!(held.results, retired.results);
        assert_eq!(held.version, retired.version + 1);
        assert_eq!(g.frames().len(), users);
        println!(
            "z18 retired {task:?} results={} pause_delta=1 users={users} retry_delta=0",
            held.results.len()
        );
        g.r.shutdown();
    }
}

#[test]
fn z18_uncertain_gate_then_eof_and_hold_retry() {
    let mut g = prepare(Task::Plain);
    let id = g.key.0;
    let initial = g.q();
    let slot = g.slot();
    let counts = flushed(&g.r, g.key);
    inject("projects", Fault::DirectoryThenRead, || {
        assert!(g.r.begin_close(&g.store, id, CloseKind::Close).is_err())
    });
    let token = gate(&g).unwrap().token;
    assert_eq!(
        g.r.begin_close(&g.store, id, CloseKind::Close)
            .unwrap()
            .intent
            .token,
        token
    );
    inject("main/queue.json", Fault::ReplaceTwice, || exit(&g));
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        assert_eq!(
            g.r.finish_close(&g.store, &mut g.startup, id, token)
                .unwrap_err(),
            Error::DurabilityUncertain
        )
    });
    let visible = g.q();
    assert_eq!(visible.version, initial.version + 1);
    assert_eq!(held_id(&visible), held_id(&initial));
    assert_eq!(visible.items[0]["state"], "unknown");
    assert!(g.r.cancel_close(&g.store, id, token).is_err());
    inject("main", Fault::Directory, || {
        assert!(
            g.r.review_close(&g.store, &mut g.startup, id, token)
                .is_err()
        )
    });
    assert_eq!(gate(&g).unwrap().token, token);
    g.r.review_close(&g.store, &mut g.startup, id, token)
        .unwrap();
    assert_eq!(g.q().version, visible.version);
    assert!(g.q().results.is_empty());
    assert_eq!(locked(&slot).flushed, counts);
    println!(
        "z18 gate -> eof -> uncertain hold frames={counts:?} delta=0 review_pause=1 results=0"
    );
}

#[test]
fn z18_close_retired_main_then_peer_fails() {
    let mut g = prepare(Task::Cc);
    let id = g.key.0;
    let other = target(&g.r, &g.store, (id, Area::Parallel));
    g.r.submit_text(&g.store, input(&g.store, other, "hold"))
        .unwrap();
    saved(&g.store, other, |q| q.items[0]["phase"] == "written");
    let plan = g.r.begin_close(&g.store, id, CloseKind::Close).unwrap();
    let token = plan.intent.token;
    let main = g.slot();
    let peer = locked(&g.r.registry).slots[&(id, Area::Parallel)].clone();
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        g.finish("success")
    });
    let retired = g.q();
    inject("parallel/queue.json", Fault::ReplaceTwice, || {
        locked(&peer).receive(other.generation, Err(crate::runtime::Failure::Exited))
    });
    inject("parallel/queue.json", Fault::Replace, || {
        assert!(
            g.r.finish_close(&g.store, &mut g.startup, id, token)
                .is_err()
        )
    });
    assert_eq!(g.q().version, retired.version);
    g.r.review_close(&g.store, &mut g.startup, id, token)
        .unwrap();
    let held = g.q();
    assert_eq!(held.submissions, retired.submissions);
    assert_eq!(
        held.items[0]["continuation"],
        retired.items[0]["continuation"]
    );
    assert!(held.paused.is_some() && held.results.is_empty());
    assert_eq!(
        g.store
            .session(id, Area::Parallel)
            .unwrap()
            .queue()
            .unwrap()
            .items[0]["state"],
        "unknown"
    );
    assert_eq!((locked(&main).flushed[0], locked(&peer).flushed[0]), (2, 1));
    println!("z18 frozen checkpoint + peer EOF, main attempts unchanged users=2/1 replay=0");
}

#[test]
fn z18_recovered_pause_has_its_own_barrier() {
    for review in [false, true] {
        let mut g = prepare(if review { Task::Plain } else { Task::Cc });
        let old = g.t.generation;
        let frames = g.frames().len();
        if review {
            g.r.submit_text(&g.store, input(&g.store, g.t, "hold"))
                .unwrap();
            inject("main/queue.json", Fault::Replace, || g.finish("success"));
            let q = g.q();
            inject("main/queue.json", Fault::QueueSyncTwice, || {
                assert!(!g.action(Review {
                    version: q.version,
                    execution_id: held_id(&q),
                    keep_paused: false
                }))
            });
        } else {
            inject("main/queue.json", Fault::QueueSyncTwice, || {
                g.finish("success")
            });
        }
        let committed = g.q();
        assert!(committed.paused.is_none());
        inject("main/queue.json", Fault::QueueSyncTwice, || {
            assert_eq!(retry(&g), old)
        });
        let paused = g.q();
        assert_eq!(paused.paused.as_deref(), Some("manual"));
        assert_eq!(paused.version, committed.version + 1);
        assert!(locked(&g.slot()).state.recovery_pending);
        assert!(!g.action(Resume {
            version: paused.version
        }));
        inject("main", Fault::Directory, || assert_eq!(retry(&g), old));
        assert_ne!(retry(&g), old);
        g.t = target(&g.r, &g.store, g.key);
        assert_eq!(g.q().version, paused.version);
        assert_eq!(g.q().submissions, committed.submissions);
        assert_eq!(g.q().results, committed.results);
        assert_eq!(g.frames().len(), frames);
        println!("z18 pause after review={review} pause_version_delta=1 extra_users=0");
        g.r.shutdown();
    }
}

#[test]
fn z18_checkpoint_sync() {
    let mut g = prepare(Task::Cc);
    let before = g.q();
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        g.finish("success")
    });
    let retired = g.q();
    assert_eq!(retired.version, before.version + 1);
    assert!(retired.paused.is_none() && retired.head.is_none());
    let epoch = g.epoch();
    let changed = retry(&g) != g.t.generation;
    g.t = target(&g.r, &g.store, g.key);
    let q = g.q();
    g.tick(epoch);
    let count = g.frames().len();
    let proof = json!(locked(&g.slot()).state.retired.unwrap());
    assert_eq!(
        proof,
        json!({"projectId":g.key.0,"chatArea":"main","generation":before.submissions[0]["execution"]["generation"],
        "queueId":q.queue_id,"itemId":g.id,"executionId":held_id(&before),"version":q.version})
    );
    let resume = g.action(g.resume(IDS[1]));
    println!(
        "z18 checkpoint changed={changed} paused={:?} held_users={count} resume={resume}",
        q.paused
    );
    assert!(changed && resume);
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert_eq!(q.version, retired.version + 1);
    assert_eq!(q.submissions, retired.submissions);
    assert_eq!(q.items[0]["continuation"], retired.items[0]["continuation"]);
    assert_eq!(q.items[0]["flowDone"], 1);
    assert_eq!(count, 2);
    g.written(3);
    assert!(locked(&g.slot()).state.retired.is_none());
    g.tick(epoch);
    assert_eq!(g.frames().len(), 3);
    assert!(notices.try_recv().is_err());
    g.r.shutdown();
}
