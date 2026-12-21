//! Explicit fault boundaries. These fixtures never replay a physical execution.
use super::super::recovery::answer;
use super::*;
use crate::storage::{CloseKind, Error, tests::failing};

fn retry(g: &mut Gated) {
    let old = g.t.generation;
    let next =
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, old)
            .unwrap();
    assert_ne!(next.generation, old);
    g.t = target(&g.r, &g.store, g.key);
}
fn pending(g: &Gated) -> bool {
    g.store
        .session(g.key.0, g.key.1)
        .unwrap()
        .queue_pending()
        .unwrap()
}
fn uncertain(g: &Gated, action: QueueAction) {
    let version = g.q().version;
    let err = failing("main/queue.json", Fault::QueueSyncTwice, || {
        g.r.change_queue(&g.store, g.t, action)
    });
    assert_eq!(err, Error::DurabilityUncertain);
    assert!(pending(g) && locked(&g.slot()).state.recovery_pending);
    assert_eq!(g.q().version, version + 1);
    let view = snapshot(g);
    assert_eq!(view["queuePending"], true);
    assert_eq!(view["queue"]["version"], version);
    assert!(view["reviewDecision"].is_null() && view["reviewDecisions"].is_null());
}
#[test]
fn z20_resume_before_replace() {
    let mut g = Gated::new();
    g.next(2);
    g.finish("success");
    assert!(g.action(Pause {
        version: g.q().version
    }));
    let before = g.q();
    inject("queue.json", Fault::ReplaceTwice, || {
        for _ in 0..2 {
            assert_eq!(
                g.r.change_queue(&g.store, g.t, g.resume(IDS[0])).err(),
                Some(Error::Io)
            );
            assert_eq!(json!(g.q()), json!(before));
            let slot = g.slot();
            let a = locked(&slot);
            assert!(
                a.state.failure.is_none() && !a.state.recovery_pending && a.flow_recovery.is_none()
            );
        }
    });
    for _ in 0..2 {
        assert_eq!(
            g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
                .unwrap()
                .generation,
            g.t.generation
        );
    }
    assert_eq!(g.frames().len(), 2);
    let stale = g.resume(IDS[0]);
    assert!(g.action(g.resume(IDS[0])));
    g.written(3);
    assert_eq!(g.q().version, before.version + 2);
    assert!(!g.action(stale));
    g.finish("success");
    assert!(g.action(Pause {
        version: g.q().version
    }));
    let action = clear(&g);
    uncertain(&g, action);
    retry(&mut g);
    assert_eq!(last(&snapshot(&g))["phase"], "cleared");
    assert_eq!(g.frames().len(), 3);
    g.r.shutdown();
}
#[test]
fn z20_resume_failure_then_clear_with_draft() {
    let mut g = Gated::new();
    assert!(g.action(Pause {
        version: g.q().version
    }));
    let draft = |g: &Gated| g.store.session(g.key.0, g.key.1).unwrap().draft().unwrap();
    let rev = g
        .store
        .session(g.key.0, g.key.1)
        .unwrap()
        .save_draft(draft(&g).revision, "unsent".into(), vec![])
        .unwrap();
    let before = g.q();
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    let resume = g.resume(IDS[0]);
    assert_eq!(
        failing("main/queue.json", Fault::Replace, || g
            .r
            .change_queue(&g.store, g.t, resume)),
        Error::Io
    );
    assert_eq!(json!(g.q()), json!(before));
    assert!(locked(&g.slot()).state.failure.is_none());
    uncertain(&g, clear(&g));
    assert_ne!(last(&snapshot(&g))["phase"], "cleared");
    retry(&mut g);
    assert_eq!(last(&snapshot(&g))["phase"], "cleared");
    assert_eq!(g.q().version, before.version + 1);
    assert_eq!(g.frames().len(), 1);
    assert_eq!(draft(&g).revision, rev);
    assert_eq!(draft(&g).text, "unsent");
    assert!(g.q().results.is_empty() && notices.try_recv().is_err());
    g.r.shutdown();
}

#[test]
fn z20_resume_preflight_is_not_a_claim() {
    let mut g = Gated::new();
    let version = g.q().version;
    assert!(g.action(Pause { version }));
    let before = g.q();
    let models = g._dir.path().join("data/models");
    let hidden = g._dir.path().join("held-models");
    fs::rename(&models, &hidden).unwrap();
    let resume = g.resume(IDS[0]);
    uncertain(&g, resume);
    fs::rename(&hidden, &models).unwrap();
    assert!(locked(&g.slot()).flow_recovery.is_none());
    assert_eq!(g.q().paused.as_deref(), Some("failed"));
    assert_eq!(g.q().head, None);
    retry(&mut g);
    assert_eq!(g.q().version, before.version + 1);
    assert_eq!(g.frames().len(), 1);
    assert!(g.action(g.resume(IDS[0])));
    g.written(2);
    g.r.shutdown();
}

#[test]
fn z20_editing_successor() {
    for save in [false, true] {
        let mut g = Gated::pending(if save { "hold\nhold" } else { "hold" }, save);
        if save {
            g.finish("success");
            g.written(2);
        }
        g.tail();
        let id = Uuid::new_v4();
        let item_id = serde_json::from_value(g.q().items[1]["itemId"].clone()).unwrap();
        assert!(g.action(Begin {
            item_id,
            revision: 1,
            editor_id: id
        }));
        let tail = g.q().items[1].clone();
        let frames = g.frames().len();
        inject("main/queue.json", Fault::QueueSyncTwice, || {
            g.finish("success")
        });
        assert!(pending(&g));
        let before = snapshot(&g);
        assert_eq!(before["queuePending"], true);
        assert_eq!(before["queue"]["items"][1]["state"], "editing");
        for m in before["messages"].as_array().unwrap() {
            let trace = &m["requestTrace"];
            if trace.is_object() {
                assert_ne!(trace["task"]["phase"], "succeeded");
                assert_eq!(trace["finalSegments"], json!([]));
            }
        }
        assert_eq!(g.q().results.len(), 1);
        retry(&mut g);
        let q = g.q();
        assert_eq!(q.items[0], tail);
        assert_eq!(q.paused.as_deref(), Some("manual"));
        assert!(!g.action(Cancel {
            item_id,
            revision: 2,
            editor_id: Uuid::new_v4()
        }));
        assert!(g.action(if save {
            Save {
                item_id,
                revision: 2,
                editor_id: id,
                text: "hold".into(),
                attachments: vec![],
            }
        } else {
            Cancel {
                item_id,
                revision: 2,
                editor_id: id,
            }
        }));
        assert_eq!(g.frames().len(), frames);
        assert_eq!(g.q().results, q.results);
        assert!(g.action(Resume {
            version: g.q().version
        }));
        g.written(frames + 1);
        g.r.shutdown();
    }
}
#[test]
fn z20_editing_successor_conflicts() {
    let mut g = Gated::pending("hold", false);
    g.tail();
    let item_id = serde_json::from_value(g.q().items[1]["itemId"].clone()).unwrap();
    assert!(g.action(Begin {
        item_id,
        revision: 1,
        editor_id: Uuid::new_v4()
    }));
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        g.finish("success")
    });
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let q = g.q();
    for field in [
        "taskFlow",
        "executionId",
        "queueId",
        "editorId",
        "duplicate",
    ] {
        let mut altered = q.clone();
        match field {
            "taskFlow" => altered.items[0][field] = json!(true),
            "editorId" => altered.items[0][field] = json!(Uuid::nil()),
            "duplicate" => altered
                .submissions
                .push(altered.submissions.last().unwrap().clone()),
            _ => altered.items[0][field] = json!(Uuid::new_v4()),
        }
        let bytes = serde_json::to_vec(&altered).unwrap();
        fs::write(&path, &bytes).unwrap();
        let state =
            g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
                .unwrap();
        assert_eq!(state.generation, g.t.generation);
        assert!(state.recovery_pending && pending(&g));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, original).unwrap();
    retry(&mut g);
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}

#[test]
fn z20_unconfirmed_success_baseline() {
    for fault in [None, Some(Fault::Directory), Some(Fault::QueueSyncTwice)] {
        let mut g = Gated::new();
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        for (n, step) in IDS.iter().enumerate() {
            g.next(n + 2);
            assert!(g.tool(task_mcp::UPDATE, completion(step)));
            answer(&g, "sample");
            if let Some(f) = fault.filter(|_| n == 2) {
                inject("main/queue.json", f, || g.finish("success"));
            } else {
                g.finish("success");
            }
        }
        let version = g.q().version;
        let frames = g.frames().len();
        if fault == Some(Fault::QueueSyncTwice) {
            assert!(pending(&g));
            assert_eq!(locked(&g.slot()).state.outcome, Some(TurnOutcome::Unknown));
            assert!(locked(&g.slot()).state.recovery_pending);
            assert!(notices.try_recv().is_err());
            let v = snapshot(&g);
            assert_ne!(last(&v)["phase"], "succeeded");
            assert_eq!(v["queuePending"], true);
            assert_eq!(
                v["messages"].as_array().unwrap().last().unwrap()["requestTrace"]["finalSegments"],
                json!([])
            );
            assert_eq!(v["queue"]["version"], version - 1);
            assert!(
                g.store
                    .list_task_history(g.key.0, Uuid::new_v4(), None)
                    .is_err()
            );
            assert!(!g.action(Pause { version }));
            retry(&mut g);
        }
        assert!(!pending(&g));
        let v = snapshot(&g);
        assert_eq!(last(&v)["phase"], "succeeded");
        assert_eq!(
            v["messages"].as_array().unwrap().last().unwrap()["requestTrace"]["finalSegments"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(g.frames().len(), frames);
        assert_eq!(g.q().version, version);
        assert_eq!(g.q().results.len(), 1);
        assert_eq!(
            json!(
                g.store
                    .list_task_history(g.key.0, Uuid::new_v4(), None)
                    .unwrap()
            )["rows"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let notice_count = notices.try_iter().count();
        assert!(notice_count <= 1);
        println!(
            "z20 final fault={fault:?} notices={notice_count} users={frames} results=1 pending=false"
        );
        if fault == Some(Fault::QueueSyncTwice) {
            uncertain(&g, Pause { version });
            retry(&mut g);
            assert_eq!(g.q().version, version + 1);
        }
        g.r.shutdown();
        g.startup = g.store.recover_open().unwrap();
        assert_eq!(last(&snapshot(&g))["phase"], "succeeded");
    }
}
#[test]
fn z20_clear_flow_directory() {
    for double in [false, true] {
        let mut g = Gated::new();
        g.tail();
        let v = g.q().version;
        let notices = g.store.activity.subscribe();
        g.store.activity.configure(true, false, false);
        let action = clear(&g);
        let stale = clear(&g);
        if double {
            uncertain(&g, action);
            let path = g
                ._dir
                .path()
                .join("data/sessions")
                .join(g.key.0.to_string())
                .join("main/queue.json");
            let original = fs::read(&path).unwrap();
            let mut row: Value = serde_json::from_slice(&original).unwrap();
            row["displayBatch"]["format"] = json!(999);
            let changed = serde_json::to_vec(&row).unwrap();
            fs::write(&path, &changed).unwrap();
            assert_eq!(
                g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
                    .unwrap()
                    .generation,
                g.t.generation
            );
            assert!(pending(&g));
            assert_eq!(fs::read(&path).unwrap(), changed);
            fs::write(&path, original).unwrap();
            assert_ne!(last(&snapshot(&g))["phase"], "cleared");
            assert!(
                g.r.begin_close(&g.store, g.key.0, CloseKind::Archive)
                    .is_err()
            );
            inject("main", Fault::Directory, || {
                assert_eq!(
                    g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
                        .unwrap()
                        .generation,
                    g.t.generation
                )
            });
            retry(&mut g);
        } else {
            inject("main/queue.json", Fault::Directory, || {
                assert!(g.action(action))
            });
        }
        assert_eq!(g.q().version, v + 1);
        assert!(!pending(&g));
        assert!(!g.action(stale));
        assert_eq!(last(&snapshot(&g))["phase"], "cleared");
        assert_eq!(g.frames().len(), 1);
        assert!(
            g.q().results.is_empty()
                && g.q().pending_reports.is_empty()
                && notices.try_recv().is_err()
        );
        g.r.shutdown();
    }
}
#[test]
fn z20_user_barrier_actions() {
    let mut g = Gated::pending("hold", false);
    g.tail();
    assert!(g.action(Pause {
        version: g.q().version
    }));
    g.finish("success");
    let item_id = serde_json::from_value(g.q().items[0]["itemId"].clone()).unwrap();
    let editor_id = Uuid::new_v4();
    for step in 0..8 {
        let before = g.q();
        let version = before.version;
        let revision = before.items[0]["revision"].as_u64().unwrap();
        let action = || match step {
            0 | 2 | 5 => Begin {
                item_id,
                revision,
                editor_id,
            },
            6 => Detach { editor_id },
            1 => Cancel {
                item_id,
                revision,
                editor_id,
            },
            3 => Save {
                item_id,
                revision,
                editor_id,
                text: "hold".into(),
                attachments: vec![],
            },
            4 => Resume { version },
            _ => Remove { item_id, revision },
        };
        inject("main/queue.json", Fault::Replace, || {
            assert!(!g.action(action()))
        });
        assert_eq!(json!(g.q()), json!(before));
        assert!(!pending(&g));
        uncertain(&g, action());
        retry(&mut g);
        assert!(!pending(&g));
        assert_eq!(g.q().version, version + 1 + u64::from(step == 4));
        assert_eq!(g.frames().len(), 1);
        if step == 4 {
            assert_eq!(g.q().paused.as_deref(), Some("manual"));
            g.tail();
            assert_eq!(g.frames().len(), 1);
        }
    }
    g.r.shutdown();
}
#[test]
fn z20_active_user_write() {
    let mut g = Gated::pending("hold", false);
    g.tail();
    let version = g.q().version;
    let before = json!(g.q());
    inject("main/queue.json", Fault::Replace, || {
        assert!(!g.action(Pause { version }))
    });
    assert_eq!(json!(g.q()), before);
    assert!(!pending(&g));
    uncertain(&g, Pause { version });
    retry(&mut g);
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    assert_eq!(g.frames().len(), 1);
    assert!(g.action(Review {
        execution_id: serde_json::from_value(q.items[0]["executionId"].clone()).unwrap(),
        version: q.version,
        keep_paused: true
    }));
    g.r.shutdown();
}
#[test]
fn z20_resume_classification_read_failure() {
    let mut g = Gated::new();
    assert!(g.action(Pause {
        version: g.q().version
    }));
    let q = g.q();
    let action = g.resume(IDS[0]);
    inject("main/queue.json", Fault::ReplaceThenRead, || {
        assert!(!g.action(action))
    });
    assert!(locked(&g.slot()).state.recovery_pending);
    assert_eq!(json!(g.q()), json!(q));
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let mut changed = q.clone();
    changed.items[0]["revision"] = json!(99);
    let altered = serde_json::to_vec(&changed).unwrap();
    fs::write(&path, &altered).unwrap();
    assert_eq!(
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
            .unwrap()
            .generation,
        g.t.generation
    );
    assert_eq!(fs::read(&path).unwrap(), altered);
    assert!(locked(&g.slot()).state.recovery_pending);
    fs::write(&path, original).unwrap();
    retry(&mut g);
    assert_eq!(g.frames().len(), 1);
    assert_eq!(json!(g.q()), json!(q));
    assert!(g.action(g.resume(IDS[0])));
    g.written(2);
    g.r.shutdown();
}
#[test]
fn z20_resume_claim_requires_exact_published_queue() {
    let mut g = Gated::new();
    assert!(g.action(Pause {
        version: g.q().version
    }));
    g.tail();
    let before = g.q();
    let resume = g.resume(IDS[0]);
    inject("main/queue.json", Fault::QueueSyncThenRead, || {
        assert!(!g.action(resume))
    });
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let mut changed = g.q();
    assert_eq!(changed.items[0]["state"], "dispatching");
    changed.items[1]["text"] = json!("different tail");
    for conflict in [changed, before] {
        let bytes = serde_json::to_vec(&conflict).unwrap();
        fs::write(&path, &bytes).unwrap();
        let state =
            g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
                .unwrap();
        assert_eq!(state.generation, g.t.generation);
        assert!(state.recovery_pending && pending(&g));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, original).unwrap();
    retry(&mut g);
    assert_eq!(g.q().items[0]["state"], "unknown");
    assert_eq!(g.frames().len(), 1);
    assert!(!pending(&g));
    g.r.shutdown();
}

#[test]
fn z21_kept_after_generation_and_tail() {
    let mut g = Gated::new();
    g.next(2);
    let original = g.t.generation;
    let execution_id = serde_json::from_value(g.q().items[0]["executionId"].clone()).unwrap();
    answer(&g, "saved");
    inject("main/queue.json", Fault::ReplaceTwice, || {
        g.finish("success")
    });
    retry(&mut g);
    assert_eq!(
        snapshot(&g)["queue"]["items"][0]["claimGeneration"],
        original
    );
    assert!(g.action(RetryStep {
        execution_id,
        version: g.q().version
    }));
    g.tail();
    let view = snapshot(&g);
    assert_eq!(view["reviewDecision"]["generation"], original);
    assert_eq!(last(&view)["phase"], "paused");
    assert_eq!(g.frames().len(), 2);
    g.r.shutdown();
}
#[test]
fn z20_dead_owner_edit_and_conflict() {
    let mut g = Gated::pending("hold", false);
    g.tail();
    locked(&g.slot()).receive(g.t.generation, Err(crate::runtime::Failure::Exited));
    let q = g.q();
    assert_eq!(q.items[0]["state"], "unknown");
    let item_id = serde_json::from_value(q.items[1]["itemId"].clone()).unwrap();
    let editor_id = Uuid::new_v4();
    uncertain(
        &g,
        Begin {
            item_id,
            revision: 1,
            editor_id,
        },
    );
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let bytes = fs::read(&path).unwrap();
    let mut changed = g.q();
    changed.items[1]["revision"] = json!(99);
    fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_eq!(
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, g.t.generation)
            .unwrap()
            .generation,
        g.t.generation
    );
    assert!(pending(&g));
    assert_eq!(g.q().items[1]["revision"], 99);
    fs::write(&path, bytes).unwrap();
    retry(&mut g);
    let mut v = g.startup.view(&g.store, g.key.0, g.key.1).unwrap();
    v.bind_editor(Some(Uuid::new_v4()));
    assert!(!v.queue.items[1].editable_here);
    v.bind_editor(Some(editor_id));
    assert!(v.queue.items[1].editable_here);
    assert!(!json!(v).to_string().contains(&editor_id.to_string()));
    assert!(g.action(Review {
        execution_id: serde_json::from_value(q.items[0]["executionId"].clone()).unwrap(),
        version: g.q().version,
        keep_paused: true
    }));
    assert!(g.action(Cancel {
        item_id,
        revision: 2,
        editor_id
    }));
    assert_eq!(g.frames().len(), 1);
    g.r.shutdown();
}
fn saved_then_keep() -> Gated {
    let g = Gated::new();
    g.next(2);
    let execution_id = serde_json::from_value(g.q().items[0]["executionId"].clone()).unwrap();
    answer(&g, "saved");
    inject("queue.json", Fault::Replace, || g.finish("success"));
    assert_eq!(last(&snapshot(&g))["phase"], "review");
    assert!(g.action(RetryStep {
        execution_id,
        version: g.q().version
    }));
    g
}
#[test]
fn z21_legacy_and_invalid_lists() {
    let g = saved_then_keep();
    let q = g.q();
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    for mode in [
        "legacy",
        "extra",
        "wrongTurn",
        "duplicate",
        "invalid",
        "mismatch",
        "foreign",
    ] {
        let mut changed = q.clone();
        let r = &mut changed.submissions[0];
        let mut d = r["reviewDecision"].clone();
        match mode {
            "legacy" => {
                r.as_object_mut().unwrap().remove("reviewDecisions");
                for k in [
                    "projectId",
                    "chatArea",
                    "turn",
                    "anchorId",
                    "flowDone",
                    "stepId",
                ] {
                    d.as_object_mut().unwrap().remove(k);
                }
                r["reviewDecision"] = d;
            }
            "duplicate" => r["reviewDecisions"] = json!([d, d]),
            "invalid" => r["reviewDecisions"] = json!(false),
            "mismatch" => r["reviewDecision"]["turn"] = json!(1),
            _ => {
                match mode {
                    "extra" => d["payload"] = json!(1),
                    "foreign" => d["generation"] = json!(99),
                    _ => d["turn"] = json!(1),
                };
                r["reviewDecisions"] = json!([d]);
                r["reviewDecision"] = d;
            }
        }
        let bytes = serde_json::to_vec(&changed).unwrap();
        fs::write(&path, &bytes).unwrap();
        let v = snapshot(&g);
        assert_eq!(v["reviewDecisions"].is_array(), mode == "legacy", "{mode}");
        assert_eq!(
            last(&v)["phase"],
            if mode == "legacy" { "paused" } else { "review" }
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, original).unwrap();
    g.r.shutdown();
}
#[test]
fn z20_pending_tail_edit_keeps_confirmed_phase_private() {
    let mut g = saved_then_keep();
    g.tail();
    let item_id = serde_json::from_value(g.q().items[1]["itemId"].clone()).unwrap();
    uncertain(
        &g,
        Begin {
            item_id,
            revision: 1,
            editor_id: Uuid::new_v4(),
        },
    );
    let view = snapshot(&g);
    assert_eq!(last(&view)["phase"], "paused");
    assert_eq!(view["queue"]["items"][1]["state"], "waiting");
    retry(&mut g);
    assert_eq!(last(&snapshot(&g))["phase"], "paused");
    assert_eq!(g.frames().len(), 2);
    g.r.shutdown();
}

#[test]
fn z21_rejects_inconsistent_keep_on_read_and_append() {
    let g = saved_then_keep();
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let mut changed = g.q();
    changed.items[0]["claimedRevision"] = json!(2);
    fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
    let view = snapshot(&g);
    assert!(view["reviewDecision"].is_null() && view["reviewDecisions"].is_null());
    assert_eq!(last(&view)["phase"], "review");
    fs::write(&path, original).unwrap();
    assert!(g.action(g.resume(IDS[0])));
    g.written(3);
    answer(&g, "candidate");
    inject("queue.json", Fault::Replace, || g.finish("success"));
    let mut q = g.q();
    let action = || RetryStep {
        execution_id: serde_json::from_value(q.items[0]["executionId"].clone()).unwrap(),
        version: q.version,
    };
    let original = fs::read(&path).unwrap();
    q.submissions[0]["reviewDecision"]["generation"] = json!(99);
    q.submissions[0]["reviewDecisions"][0]["generation"] = json!(99);
    let bytes = serde_json::to_vec(&q).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert!(!g.action(action()));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(&path, original).unwrap();
    assert!(g.action(action()));
    assert_eq!(snapshot(&g)["reviewDecisions"].as_array().unwrap().len(), 2);
    g.r.shutdown();
}

#[test]
fn z21_inconsistent_new_keep_does_not_retire_claim() {
    let g = Gated::new();
    g.next(2);
    answer(&g, "saved");
    inject("queue.json", Fault::Replace, || g.finish("success"));
    let q = g.q();
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let keep = || RetryStep {
        execution_id: serde_json::from_value(q.items[0]["executionId"].clone()).unwrap(),
        version: q.version,
    };
    for (field, value) in [
        ("displayTurn", json!(1)),
        ("displayAnchor", json!(Uuid::new_v4())),
    ] {
        let mut broken = q.clone();
        broken.items[0][field] = value;
        let bytes = serde_json::to_vec(&broken).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(!g.action(keep()), "{field}");
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, original).unwrap();
    assert!(g.action(keep()));
    assert_eq!(last(&snapshot(&g))["phase"], "paused");
    assert_eq!(g.frames().len(), 2);
    g.r.shutdown();
}

#[test]
fn z21_cold_start_preserves_the_previous_claim_generation() {
    let mut g = Gated::new();
    g.next(2);
    answer(&g, "saved");
    inject("queue.json", Fault::Replace, || g.finish("success"));
    g.r.shutdown();
    let session = g.store.session(g.key.0, g.key.1).unwrap();
    let mut q = session.queue().unwrap();
    q.submissions[0]["execution"]["generation"] = json!(18);
    q.version += 1;
    session.save_queue(&q).unwrap();
    g.startup = g.store.recover_open().unwrap();
    g.r = controlled(fixture, 5);
    g.r.open(&g.store, &g.startup, g.key.0);
    g.t = target(&g.r, &g.store, g.key);
    assert!(g.t.generation > 18);
    assert!(g.action(RetryStep {
        execution_id: serde_json::from_value(q.items[0]["executionId"].clone()).unwrap(),
        version: q.version,
    }));
    let view = snapshot(&g);
    assert_eq!(view["reviewDecision"]["generation"], 18);
    assert_eq!(last(&view)["phase"], "paused");
    assert_eq!(g.frames().len(), 2);
    g.r.shutdown();
}

#[test]
fn z21_legacy_review_is_distinct_from_a_manual_checkpoint() {
    for reviewed in [false, true] {
        let g = Gated::pending("hold\nhold", true);
        answer(&g, "saved");
        if reviewed {
            inject("queue.json", Fault::Replace, || g.finish("success"));
            let q = g.q();
            assert!(g.action(RetryStep {
                execution_id: serde_json::from_value(q.items[0]["executionId"].clone()).unwrap(),
                version: q.version,
            }));
        } else {
            assert!(g.action(Pause {
                version: g.q().version
            }));
            g.finish("success");
        }
        let view = snapshot(&g);
        assert_eq!(view["queue"]["paused"], "manual");
        assert!(view["queue"]["items"][0]["flowStatus"].is_null());
        let reply = view["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(reply["requestTrace"]["task"]["phase"], "paused");
        assert_eq!(reply["reviewedAttempt"] == true, reviewed);
        assert_eq!(g.frames().len(), 1);
        g.r.shutdown();
    }
}

#[test]
fn z22_first_two_replies_missing_before_plan_creation() {
    let g = Gated::pending("@llsccai-task fixture-gated", true);
    for turn in 1..=2 {
        let execution_id = serde_json::from_value(g.q().items[0]["executionId"].clone()).unwrap();
        answer(&g, "only live");
        inject("messages.jsonl", Fault::Full, || g.finish("success"));
        assert!(g.action(RetryStep {
            execution_id,
            version: g.q().version,
        }));
        let view = snapshot(&g);
        let proofs = view["reviewDecisions"].as_array().unwrap();
        assert_eq!(proofs.len(), turn);
        assert_eq!(view["queue"]["paused"], "manual");
        assert_eq!(view["queue"]["items"][0]["displayTurn"], turn);
        for (i, d) in proofs.iter().enumerate() {
            assert_eq!(d["turn"], i + 1);
            assert_eq!(d["flowDone"], 0);
            assert!(d["stepId"].is_null());
        }
        assert!(
            view["messages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["role"] != "assistant")
        );
        assert_eq!(g.frames().len(), turn);
        if turn == 1 {
            let q = g.q();
            assert!(g.action(ResumeFlow {
                item_id: g.id,
                revision: q.items[0]["revision"].as_u64().unwrap(),
                step_id: None,
                version: q.version,
            }));
            g.written(2);
        }
    }
    assert!(g.q().results.is_empty());
    g.r.shutdown();
}

#[test]
fn z22_history_and_open_view_agree_on_saved_keep() {
    let g = saved_then_keep();
    let history = json!(g.store.history(g.key.0, g.key.1).unwrap());
    assert_eq!(history, snapshot(&g)["messages"]);
    let reply = history.as_array().unwrap().last().unwrap();
    assert_eq!(reply["requestTrace"]["task"]["phase"], "paused");
    assert_eq!(reply["reviewedAttempt"], true);
    assert_eq!(reply["requestTrace"]["finalSegments"], json!([]));
    g.r.shutdown();
}

#[test]
fn z22_keep_then_tail() {
    let mut g = saved_then_keep();
    let before = snapshot(&g);
    g.tail();
    let v = snapshot(&g);
    assert_eq!(last(&v)["phase"], "paused");
    assert_eq!(before["messages"], v["messages"]);
    assert_eq!(
        g.q().version,
        v["reviewDecision"]["version"].as_u64().unwrap() + 1
    );
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    assert_eq!(snapshot(&g)["messages"], v["messages"]);
}
#[test]
fn z22_two_kept_steps() {
    let mut g = saved_then_keep();
    assert!(g.action(g.resume(IDS[0])));
    g.written(3);
    let execution_id = serde_json::from_value(g.q().items[0]["executionId"].clone()).unwrap();
    answer(&g, "lost");
    inject("messages.jsonl", Fault::Full, || g.finish("success"));
    assert_eq!(last(&snapshot(&g))["phase"], "review");
    assert!(g.action(RetryStep {
        execution_id,
        version: g.q().version
    }));
    let v = snapshot(&g);
    assert_eq!(last(&v)["phase"], "paused");
    assert_eq!(last(&v)["viewRevision"], 2999999);
    let list = v["reviewDecisions"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["turn"], 2);
    assert_eq!(list[1]["turn"], 3);
    assert!(!v.to_string().contains("lost"));
    let path = g
        ._dir
        .path()
        .join("data/sessions")
        .join(g.key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let mut reversed = g.q();
    let record = &mut reversed.submissions[0];
    let proofs = record["reviewDecisions"].as_array_mut().unwrap();
    let versions = [proofs[0]["version"].clone(), proofs[1]["version"].clone()];
    proofs.reverse();
    for (d, version) in proofs.iter_mut().zip(versions) {
        d["version"] = version;
    }
    record["reviewDecision"] = record["reviewDecisions"][1].clone();
    let bytes = serde_json::to_vec(&reversed).unwrap();
    fs::write(&path, &bytes).unwrap();
    let invalid = snapshot(&g);
    assert!(invalid["reviewDecisions"].is_null() && invalid["reviewDecision"].is_null());
    assert_eq!(last(&invalid)["phase"], "review");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(&path, &original).unwrap();
    let mut single = g.q();
    single.submissions[0]
        .as_object_mut()
        .unwrap()
        .remove("reviewDecisions");
    fs::write(&path, serde_json::to_vec(&single).unwrap()).unwrap();
    let old = snapshot(&g);
    assert_eq!(old["reviewDecisions"].as_array().unwrap().len(), 1);
    assert_eq!(last(&old)["phase"], "review");
    fs::write(&path, original).unwrap();
    g.r.shutdown();
    g.startup = g.store.recover_open().unwrap();
    assert_eq!(snapshot(&g)["messages"], v["messages"]);
}

#[test]
fn z22_two_keeps_then_clear() {
    let g = saved_then_keep();
    assert!(g.action(g.resume(IDS[0])));
    g.written(3);
    let execution_id = serde_json::from_value(g.q().items[0]["executionId"].clone()).unwrap();
    assert!(snapshot(&g)["reviewDecision"].is_null());
    answer(&g, "transient");
    inject("messages.jsonl", Fault::Full, || g.finish("success"));
    assert!(g.action(RetryStep {
        execution_id,
        version: g.q().version
    }));
    let notices = g.store.activity.subscribe();
    g.store.activity.configure(true, false, false);
    assert!(g.action(clear(&g)));
    let view = snapshot(&g);
    assert_eq!(last(&view)["phase"], "cleared");
    assert_eq!(last(&view)["viewRevision"], 4_000_000);
    assert_eq!(
        view["messages"].as_array().unwrap().last().unwrap()["requestTrace"]["finalSegments"],
        json!([])
    );
    assert!(view["reviewDecision"].is_null());
    assert!(!view.to_string().contains("transient"));
    assert_eq!(g.frames().len(), 3);
    assert!(
        g.q().results.is_empty() && g.q().pending_reports.is_empty() && notices.try_recv().is_err()
    );
    g.r.shutdown();
}

mod submissions;

fn wait_queue(store: &Store, key: Key, check: impl Fn(&Queue) -> bool) -> Queue {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        if check(&q) {
            return q;
        }
        assert!(Instant::now() < until, "queue wait timed out");
        thread::sleep(Duration::from_millis(5));
    }
}

fn frame_count(store: &Store, key: Key) -> usize {
    fs::read_to_string(profile(store, key).join("received.jsonl"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[test]
fn z23_submit_enqueue_barrier() {
    use crate::storage::tests::{Fault, failing};
    let (dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap().version;
    let err = failing("main/queue.json", Fault::QueueSyncTwice, || {
        r.submit_text(&store, input(&store, t, "hold"))
    });
    assert_eq!(err, Error::DurabilityUncertain);
    let q = session.queue().unwrap();
    assert_eq!(q.version, before + 1);
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0]["state"], "waiting");
    assert!(q.head.is_none());
    assert!(session.queue_pending().unwrap());
    let view = startup.view(&store, key.0, key.1).unwrap();
    assert!(view.queue_pending);
    assert_eq!(view.queue.version, before);
    assert!(view.queue.items.is_empty());
    let state = r
        .states()
        .into_iter()
        .find(|s| s.project_id == key.0 && s.chat_area == key.1)
        .unwrap();
    assert_eq!(state.failure, Some(crate::runtime::Failure::Preparation));
    assert!(state.recovery_pending && !state.execution_ready);
    assert_eq!(state.queue_version, before);
    // The same published revision cannot be replaced by an unrelated edit while uncertain.
    let path = dir
        .path()
        .join("data/sessions")
        .join(key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let mut altered: Value = serde_json::from_slice(&original).unwrap();
    altered["items"][0]["state"] = json!("running");
    let changed = serde_json::to_vec(&altered).unwrap();
    fs::write(&path, &changed).unwrap();
    let same = r
        .retry(&store, &startup, key.0, key.1, state.generation)
        .unwrap();
    assert_eq!(same.generation, state.generation);
    assert!(session.queue_pending().unwrap());
    assert_eq!(fs::read(&path).unwrap(), changed);
    fs::write(&path, original).unwrap();
    // The explicit retry confirms only the original append and then holds it as a manual pause.
    let next = r
        .retry(&store, &startup, key.0, key.1, state.generation)
        .unwrap();
    assert_ne!(next.generation, state.generation);
    let held = session.queue().unwrap();
    assert_eq!(held.version, before + 2);
    assert_eq!(held.paused.as_deref(), Some("manual"));
    assert!(held.head.is_none());
    assert_eq!(held.items.len(), 1);
    assert_eq!(held.items[0]["state"], "waiting");
    assert!(held.results.is_empty() && held.pending_reports.is_empty());
    assert!(!session.queue_pending().unwrap());
    let view = startup.view(&store, key.0, key.1).unwrap();
    assert!(!view.queue_pending);
    assert_eq!(view.queue.paused.as_deref(), Some("manual"));
    assert_eq!(frame_count(&store, key), 0);
    let again = r
        .retry(&store, &startup, key.0, key.1, next.generation)
        .unwrap();
    assert_eq!(again.generation, next.generation);
    assert_eq!(session.queue().unwrap().version, held.version);
    r.shutdown();
    drop(dir);
}

#[test]
fn z23_submit_claim_failure_recovers() {
    use crate::storage::tests::{Fault, failing};
    for fault in [Fault::DirectoryAfterSave, Fault::ReplaceAfterSave] {
        let (dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let t = target(&r, &store, key);
        let session = store.session(key.0, key.1).unwrap();
        let before = session.queue().unwrap().version;
        let err = failing("queue.json", fault, || {
            r.submit_text(&store, input(&store, t, "hold"))
        });
        assert_eq!(err, Error::DurabilityUncertain);
        let q = session.queue().unwrap();
        let claimed = fault == Fault::DirectoryAfterSave;
        assert_eq!(q.version, before + if claimed { 2 } else { 1 });
        assert_eq!(q.items.len(), 1);
        assert_eq!(q.head.is_some(), claimed);
        assert_eq!(
            q.items[0]["state"],
            if claimed { "dispatching" } else { "waiting" }
        );
        let state = r
            .states()
            .into_iter()
            .find(|s| s.project_id == key.0 && s.chat_area == key.1)
            .unwrap();
        assert_eq!(state.failure, Some(crate::runtime::Failure::Preparation));
        assert!(state.recovery_pending && !state.execution_ready);
        assert_eq!(state.queue_version, before + 1);
        let next = r
            .retry(&store, &startup, key.0, key.1, state.generation)
            .unwrap();
        assert_ne!(next.generation, state.generation);
        let held = session.queue().unwrap();
        assert_eq!(held.version, q.version + 1);
        assert_eq!(held.head.is_some(), claimed);
        if claimed {
            assert_eq!(held.items[0]["state"], "unknown");
            assert_eq!(held.paused.as_deref(), Some("unknown"));
            assert!(held.results.is_empty());
        } else {
            assert_eq!(held.items[0]["state"], "waiting");
            assert_eq!(held.paused.as_deref(), Some("manual"));
        }
        assert_eq!(frame_count(&store, key), 0);
        let t2 = target(&r, &store, key);
        if claimed {
            let execution_id =
                serde_json::from_value(held.items[0]["executionId"].clone()).unwrap();
            assert!(
                r.change_queue(
                    &store,
                    t2,
                    QueueAction::Review {
                        version: held.version,
                        execution_id,
                        keep_paused: false,
                    },
                )
                .is_ok()
            );
            let cleared = session.queue().unwrap();
            assert!(cleared.items.is_empty());
            assert_eq!(cleared.results[0]["status"], "unknown");
            assert_eq!(cleared.results[0]["reviewed"], true);
        } else {
            assert!(
                r.change_queue(
                    &store,
                    t2,
                    QueueAction::Resume {
                        version: held.version
                    }
                )
                .is_ok()
            );
            wait_queue(&store, key, |q| {
                q.items.first().is_some_and(|i| i["phase"] == "written")
            });
            let end = Instant::now() + Duration::from_secs(3);
            while frame_count(&store, key) < 1 {
                assert!(Instant::now() < end);
                thread::sleep(Duration::from_millis(5));
            }
        }
        r.shutdown();
        drop(dir);
    }
}

#[test]
fn z23_submit_single_directory_failure_confirms_in_place() {
    use crate::storage::tests::{Fault, inject};
    let (dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap().version;
    let request = input(&store, t, "hold");
    let submission_id = request.submission_id;
    let (open, gate) = std::sync::mpsc::channel();
    locked(&locked(&r.registry).slots[&key]).write_gate = Some(gate);
    let mut receipt = None;
    inject("main/queue.json", Fault::Directory, || {
        receipt = Some(r.submit_text(&store, request));
    });
    let receipt = receipt.unwrap().unwrap();
    assert_eq!(receipt.submission_id, submission_id);
    assert!(receipt.execution.is_some());
    let assert_phase = |q: &Queue| {
        let expected = match q.items[0]["phase"].as_str() {
            Some("claimed") => before + 2,
            Some("written") => before + 3,
            _ => panic!("unexpected phase"),
        };
        assert_eq!(q.version, expected);
        assert_eq!(
            q.items[0]["executionId"],
            json!(receipt.execution.unwrap().execution_id)
        );
        assert!(q.head.is_some() && q.items.len() == 1);
    };
    let claimed = session.queue().unwrap();
    assert_eq!(claimed.items[0]["phase"], "claimed");
    assert_phase(&claimed);
    open.send(()).unwrap();
    assert!(!session.queue_pending().unwrap());
    let state = r
        .states()
        .into_iter()
        .find(|s| s.project_id == key.0 && s.chat_area == key.1)
        .unwrap();
    assert!(state.failure.is_none() && !state.recovery_pending);
    assert_phase(&wait_queue(&store, key, |q| {
        q.items.first().is_some_and(|i| i["phase"] == "written")
    }));
    let end = Instant::now() + Duration::from_secs(3);
    while frame_count(&store, key) < 1 {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(frame_count(&store, key), 1);
    let frame: Value =
        serde_json::from_slice(&fs::read(profile(&store, key).join("received.jsonl")).unwrap())
            .unwrap();
    assert_eq!(
        frame["executionId"],
        json!(receipt.execution.unwrap().execution_id)
    );
    r.shutdown();
    drop(dir);
}

#[test]
fn z23_command_claim_barrier() {
    use crate::storage::tests::{Fault, failing, inject};
    let (dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap().version;
    let err = failing("main/queue.json", Fault::QueueSyncTwice, || {
        r.submit_text(&store, input(&store, t, "/cost"))
    });
    assert_eq!(err, Error::DurabilityUncertain);
    let q = session.queue().unwrap();
    assert_eq!(q.version, before + 1);
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0]["directOnly"], true);
    assert_eq!(q.items[0]["state"], "dispatching");
    assert_eq!(q.items[0]["phase"], "claimed");
    assert_eq!(
        q.head,
        Some(serde_json::from_value(q.items[0]["itemId"].clone()).unwrap())
    );
    assert!(session.queue_pending().unwrap());
    let view = startup.view(&store, key.0, key.1).unwrap();
    assert!(view.queue_pending && view.queue.items.is_empty());
    let state = r
        .states()
        .into_iter()
        .find(|s| s.project_id == key.0 && s.chat_area == key.1)
        .unwrap();
    assert_eq!(state.failure, Some(crate::runtime::Failure::Preparation));
    assert!(state.recovery_pending && !state.execution_ready);
    assert_eq!(state.queue_version, before);
    let path = dir
        .path()
        .join("data/sessions")
        .join(key.0.to_string())
        .join("main/queue.json");
    let original = fs::read(&path).unwrap();
    let mut altered: Value = serde_json::from_slice(&original).unwrap();
    altered["items"][0]["state"] = json!("running");
    let changed = serde_json::to_vec(&altered).unwrap();
    fs::write(&path, &changed).unwrap();
    let same = r
        .retry(&store, &startup, key.0, key.1, state.generation)
        .unwrap();
    assert_eq!(same.generation, state.generation);
    assert!(session.queue_pending().unwrap());
    assert_eq!(fs::read(&path).unwrap(), changed);
    fs::write(&path, original).unwrap();
    // A directory failure during this recovery's own settle write must not wedge the retry.
    let mut failed_retry = None;
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        failed_retry = Some(
            r.retry(&store, &startup, key.0, key.1, state.generation)
                .unwrap(),
        );
    });
    let failed_retry = failed_retry.unwrap();
    assert_eq!(failed_retry.generation, state.generation);
    assert!(session.queue_pending().unwrap());
    let settled = session.queue().unwrap();
    assert_eq!(settled.version, before + 2);
    assert_eq!(settled.items[0]["state"], "unknown");
    let next = r
        .retry(&store, &startup, key.0, key.1, state.generation)
        .unwrap();
    assert_ne!(next.generation, state.generation);
    let held = session.queue().unwrap();
    assert_eq!(held.version, before + 2);
    assert_eq!(held.items.len(), 1);
    assert_eq!(held.items[0]["state"], "unknown");
    assert_eq!(held.items[0]["executionId"], q.items[0]["executionId"]);
    assert_eq!(held.paused.as_deref(), Some("unknown"));
    assert!(held.results.is_empty());
    assert!(!session.queue_pending().unwrap());
    assert_eq!(frame_count(&store, key), 0);
    let t2 = target(&r, &store, key);
    let execution_id = serde_json::from_value(held.items[0]["executionId"].clone()).unwrap();
    assert!(
        r.change_queue(
            &store,
            t2,
            QueueAction::Review {
                version: held.version,
                execution_id,
                keep_paused: false,
            },
        )
        .is_ok()
    );
    let cleared = session.queue().unwrap();
    assert!(cleared.items.is_empty());
    assert_eq!(cleared.results[0]["status"], "unknown");
    assert_eq!(cleared.results[0]["reviewed"], true);
    assert_eq!(frame_count(&store, key), 0);
    r.shutdown();
    drop(dir);
}
