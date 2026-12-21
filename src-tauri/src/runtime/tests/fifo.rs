//! End-to-end FIFO checks read the child process's input log, not a predicted scheduler order.
use super::*;
use QueueAction::*;
mod batch;
mod cross;
mod reconnect;
mod reports;
mod task_history;
mod timing;
mod upgrade;

/// Build a generation-specific target from the actual child and its area file.
pub(super) fn target(r: &Runtimes, store: &Store, key: Key) -> QueueTarget {
    let state = ready(r, key);
    QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .queue_id,
    }
}

/// Synthetic composer requests use the same native provider and queue checks as a normal submission.
pub(super) fn input(store: &Store, t: QueueTarget, text: &str) -> TextSubmission {
    let p = store.provider_rows().unwrap().remove(0);
    TextSubmission {
        project_id: t.project_id,
        chat_area: t.chat_area,
        generation: t.generation,
        queue_id: t.queue_id,
        submission_id: Uuid::new_v4(),
        draft_revision: 5,
        revision: p.revision,
        provider_id: p.id,
        model_id: "fixture".into(),
        workflow: false,
        text: text.into(),
        attachments: vec![],
    }
}

/// Wait for committed data, not just a process state that may already have moved on to its successor.
pub(super) fn saved(store: &Store, t: QueueTarget, check: impl Fn(&Queue) -> bool) -> Queue {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        let q = store
            .session(t.project_id, t.chat_area)
            .unwrap()
            .queue()
            .unwrap();
        if check(&q) {
            return q;
        }
        assert!(
            Instant::now() < until,
            "timed out: rows={}, results={}, paused={}",
            q.items.len(),
            q.results.len(),
            q.paused.is_some()
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn z76_ordinary_read_can_overtake_the_replacement_poll() {
    let (_tmp, store, [project, _], startup) = setup();
    let key = (project.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let old = target(&r, &store, key);
    let s = store.session(key.0, key.1).unwrap();
    r.change_queue(
        &store,
        old,
        Pause {
            version: s.queue().unwrap().version,
        },
    )
    .unwrap();
    let head = input(&store, old, "first");
    let original = head.submission_id;
    r.submit_text(&store, head).unwrap();
    let missing = Uuid::new_v4();
    let slot = locked(&r.registry).slots[&key].clone();
    locked(&slot).fail(Failure::Exited);
    r.retry(&store, &startup, key.0, key.1, old.generation)
        .unwrap();
    let next = target(&r, &store, key);
    let before = ready(&r, key);
    let tail = input(&store, next, "second");
    let last = tail.submission_id;
    r.submit_text(&store, tail).unwrap();
    let q = s.request_queue().unwrap();
    let view = startup.view(&store, key.0, key.1).unwrap();
    let current = ready(&r, key);
    assert_eq!(before.queue_version + 1, current.queue_version);
    assert_eq!(view.queue.version, current.queue_version);
    assert!(view.queue.items.len() == 2 && q.paused.as_deref() == Some("manual"));
    for (id, generation, index) in [(original, old.generation, 0), (last, next.generation, 1)] {
        let status = json!(r.submission_status(&store, next, id).unwrap().unwrap());
        assert!(
            status["generation"] == generation
                && status["observedVersion"] == q.version
                && status["itemId"] == q.items[index]["itemId"]
                && status["disposition"] == "waiting"
        );
    }
    assert!(
        r.submission_status(&store, next, missing)
            .unwrap()
            .is_none()
    );
    assert!(r.submission_status(&store, old, original).is_err());
    assert!(q.fingerprint().unwrap() == s.request_queue().unwrap().fingerprint().unwrap());
    assert!(q.pending_reports.is_empty() && !s.queue_pending().unwrap());
    assert!(!profile(&store, key).join("received.jsonl").exists());
    assert_eq!(locked(&slot).flushed[0], 0);
    assert_eq!(locked(&locked(&r.registry).slots[&key]).flushed[0], 0);
    eprintln!(
        "Z76 native poll={} view={} caught={} positive=2 negative=1 stale=1 submits=2 writes=0 frames=0",
        before.queue_version, view.queue.version, current.queue_version
    );
    assert!(r.shutdown());
}

/// Verify each line was logged by this area's process at the expected directory and with a single session.
fn received(r: &Runtimes, store: &Store, t: QueueTarget) -> Vec<String> {
    let key = (t.project_id, t.chat_area);
    let state = r
        .states()
        .into_iter()
        .find(|s| (s.project_id, s.chat_area) == key)
        .unwrap();
    let log = fs::read_to_string(profile(store, key).join("received.jsonl")).unwrap();
    let mut sessions = std::collections::HashSet::new();
    let texts = log
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["area"], t.chat_area.name());
            assert_eq!(row["pid"], state.pid.unwrap());
            assert_eq!(row["cwd"], state.cwd.as_ref().unwrap().to_str().unwrap());
            sessions.insert(row["session"].as_str().unwrap().to_owned());
            row["text"].as_str().unwrap().to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(sessions.len(), 1);
    println!(
        "{} pid={} received={texts:?}",
        key.1.name(),
        state.pid.unwrap()
    );
    texts
}

/// Answer the original control exactly once. The child deliberately sends its A result twice.
fn answer(r: &Runtimes, owner: Execution) {
    let until = Instant::now() + Duration::from_secs(5);
    while !r
        .observe(owner)
        .unwrap()
        .0
        .iter()
        .any(|p| matches!(p.event, Output::Question { .. }))
    {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(r.answer_execution(
        owner,
        "answer-A",
        ControlDecision::Answer {
            answers: HashMap::from([("继续？".into(), "是".into())])
        }
    ));
}

/// Concurrent duplicates, an interrupted editor and a separately running parallel area never change FIFO order.
#[test]
fn main_and_parallel_exact_input() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let main = target(&r, &store, (p.project_id, Area::Main));
    let parallel = target(&r, &store, (p.project_id, Area::Parallel));
    let original = input(&store, main, "A");
    let first = thread::scope(|scope| {
        let other = scope.spawn(|| r.submit_text(&store, original.clone()).unwrap());
        let first = r.submit_text(&store, original.clone()).unwrap();
        assert_eq!(first, other.join().unwrap());
        first
    });
    let a = first.execution.unwrap();
    let mut conflict = original.clone();
    conflict.text = "different".into();
    assert!(r.submit_text(&store, conflict).is_err());
    let b = r.submit_text(&store, input(&store, main, "B")).unwrap();
    let c = r.submit_text(&store, input(&store, main, "C")).unwrap();
    assert!(b.execution.is_none() && c.execution.is_none());
    let editor_id = Uuid::new_v4();
    let item_id = b.item_id;
    let edit = |op| r.change_queue(&store, main, op);
    edit(Begin {
        item_id,
        revision: 1,
        editor_id,
    })
    .unwrap();
    assert!(
        edit(Save {
            attachments: vec![],
            item_id,
            revision: 1,
            editor_id,
            text: "stale".into()
        })
        .is_err()
    );
    assert!(
        edit(Cancel {
            item_id,
            revision: 2,
            editor_id: Uuid::new_v4()
        })
        .is_err()
    );
    assert!(
        edit(Remove {
            item_id,
            revision: 2
        })
        .is_err()
    );
    assert!(
        edit(Remove {
            item_id: first.item_id,
            revision: 1
        })
        .is_err()
    );
    let running = saved(&store, main, |q| q.items[0]["phase"] == "written");
    assert_eq!(running.items[0]["claimedRevision"], 1);
    assert_eq!(running.items[1]["state"], "editing");
    assert!(
        r.lookup_submission(&store, parallel, first.submission_id)
            .unwrap()
            .is_none()
    );
    r.submit_text(&store, input(&store, parallel, "X")).unwrap();
    saved(&store, parallel, |q| q.results.len() == 1);
    assert_eq!(received(&r, &store, parallel), ["X"]);
    answer(&r, a);
    let q = saved(&store, main, |q| q.results.len() == 1);
    assert!(q.head.is_none());
    assert_eq!(q.items[0]["state"], "editing");
    assert_eq!(q.items[1]["text"], "C");
    assert_eq!(received(&r, &store, main), ["A"]);
    edit(Save {
        attachments: vec![],
        item_id,
        revision: 2,
        editor_id,
        text: "B′".into(),
    })
    .unwrap();
    let q = saved(&store, main, |q| q.results.len() == 3);
    assert_eq!(q.results[1]["itemId"], item_id.to_string());
    assert_eq!(q.results[2]["itemId"], c.item_id.to_string());
    assert!(q.items.is_empty() && q.paused.is_none());
    assert_eq!(r.submit_text(&store, original).unwrap(), first);
    assert_eq!(
        r.lookup_submission(&store, main, first.submission_id)
            .unwrap(),
        Some(first)
    );
    assert_eq!(received(&r, &store, main), ["A", "B′", "C"]);
    assert_eq!(received(&r, &store, parallel), ["X"]);
    assert_eq!(
        store
            .history(p.project_id, Area::Main)
            .unwrap()
            .iter()
            .filter(|m| m.role == "user")
            .count(),
        3
    );
    r.shutdown();
    assert!(r.states().is_empty());
}

/// A trusted failure preserves C. Obsolete full-queue versions and edits cannot force a resume.
#[test]
fn failure_pause_cancel_and_remove() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    let key = (p.project_id, Area::Main);
    r.open(&store, &startup, p.project_id);
    let main = target(&r, &store, key);
    fs::write(profile(&store, key).join("fail-second"), []).unwrap();
    let send = |text| r.submit_text(&store, input(&store, main, text)).unwrap();
    let edit = |op| r.change_queue(&store, main, op);
    let a = send("A").execution.unwrap();
    let item_id = send("B").item_id;
    send("C");
    let drop = send("remove-me");
    edit(Remove {
        item_id: drop.item_id,
        revision: 1,
    })
    .unwrap();
    let editor_id = Uuid::new_v4();
    edit(Begin {
        item_id,
        revision: 1,
        editor_id,
    })
    .unwrap();
    edit(Cancel {
        item_id,
        revision: 2,
        editor_id,
    })
    .unwrap();
    edit(Begin {
        item_id,
        revision: 3,
        editor_id,
    })
    .unwrap();
    edit(Save {
        attachments: vec![],
        item_id,
        revision: 4,
        editor_id,
        text: "B′".into(),
    })
    .unwrap();
    // The pending question is a separate, versioned commit after the original pipe write.
    let q = saved(&store, main, |q| {
        q.items[0]["phase"] == "written" && q.submissions[0]["controls"][0]["state"] == "pending"
    });
    assert_eq!(q.items[1]["revision"], 5);
    edit(Pause { version: q.version }).unwrap();
    answer(&r, a);
    let held = saved(&store, main, |q| q.results.len() == 1);
    assert_eq!(held.paused.as_deref(), Some("manual"));
    assert_eq!(held.results[0]["status"], "succeeded");
    assert!(edit(Resume { version: q.version }).is_err());
    edit(Resume {
        version: held.version,
    })
    .unwrap();
    let failed = saved(&store, main, |q| q.results.len() == 2);
    assert_eq!(failed.paused.as_deref(), Some("failed"));
    assert_eq!(failed.items[0]["text"], "C");
    assert_eq!(received(&r, &store, main), ["A", "B′"]);
    edit(Resume {
        version: failed.version,
    })
    .unwrap();
    saved(&store, main, |q| q.results.len() == 3);
    assert_eq!(received(&r, &store, main), ["A", "B′", "C"]);
}

/// Losing a view discards its lease, not the original text; stale stop cannot interrupt a new head.
#[tokio::test]
async fn detach_and_late_stop() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let main = target(&r, &store, (p.project_id, Area::Main));
    let send = |text| r.submit_text(&store, input(&store, main, text)).unwrap();
    let edit = |op| r.change_queue(&store, main, op);
    let a = send("A").execution.unwrap();
    let item_id = send("hold").item_id;
    let editor_id = Uuid::new_v4();
    edit(Begin {
        item_id,
        revision: 1,
        editor_id,
    })
    .unwrap();
    edit(Detach { editor_id }).unwrap();
    // The pending question is a separate, versioned commit after the original pipe write.
    let q = saved(&store, main, |q| {
        q.items[0]["phase"] == "written" && q.submissions[0]["controls"][0]["state"] == "pending"
    });
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert_eq!(q.items[1]["text"], "hold");
    assert!(
        edit(Save {
            attachments: vec![],
            item_id,
            revision: 2,
            editor_id,
            text: "late".into()
        })
        .is_err()
    );
    edit(Resume { version: q.version }).unwrap();
    assert_eq!(r.stop_execution(a).await, Some(TurnOutcome::Cancelled));
    let q = saved(&store, main, |q| {
        q.results.len() == 1 && q.items[0]["phase"] == "written"
    });
    assert_eq!(q.results[0]["status"], "cancelled");
    assert_eq!(r.stop_execution(a).await, None);
    let b = wait(&r, (p.project_id, Area::Main), Status::Running)
        .execution
        .unwrap();
    assert_ne!(a, b);
    assert_eq!(r.stop_execution(b).await, Some(TurnOutcome::Cancelled));
    saved(&store, main, |q| q.results.len() == 2);
    assert_eq!(received(&r, &store, main), ["A", "hold"]);
}

/// A reviewed interrupted claim may be skipped explicitly after restart; changing views must never do it.
#[tokio::test]
async fn restart_review_skips_only_original_head() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 3);
    r.open(&store, &startup, p.project_id);
    let t = target(&r, &store, key);
    let original = input(&store, t, "disconnect");
    let first = r.submit_text(&store, original.clone()).unwrap();
    let owner = first.execution.unwrap();
    r.submit_text(&store, input(&store, t, "C")).unwrap();
    assert_eq!(r.stop_execution(owner).await, Some(TurnOutcome::Unknown));
    let held = saved(&store, t, |q| q.paused.is_some());
    r.shutdown();
    let recovered = store.recover_open().unwrap();
    let r = controlled(fixture, 3);
    r.open(&store, &recovered, p.project_id);
    let t = target(&r, &store, key);
    assert_eq!(
        r.lookup_submission(&store, t, first.submission_id).unwrap(),
        Some(first)
    );
    let view = recovered.view(&store, key.0, key.1).unwrap();
    assert_eq!(view.queue.items[0].state, "unknown");
    assert_eq!(view.queue.version, held.version);
    assert!(
        r.change_queue(
            &store,
            t,
            Resume {
                version: held.version
            }
        )
        .is_err()
    );
    r.change_queue(
        &store,
        t,
        Review {
            version: held.version,
            execution_id: owner.execution_id,
            keep_paused: false,
        },
    )
    .unwrap();
    let q = saved(&store, t, |q| q.results.len() == 2);
    assert!(q.items.is_empty());
    assert_eq!(q.results[0]["status"], "unknown");
    assert_eq!(q.results[1]["status"], "succeeded");
    let summary = json!(recovered.view(&store, key.0, key.1).unwrap().queue);
    assert_eq!(summary["batch"]["rows"][0]["state"], "skipped");
    assert_eq!(summary["batch"]["completed"], 1);
    assert_eq!(summary["batch"]["total"], 2);
    assert_eq!(summary["batch"]["phase"], "ended");
    let log = fs::read_to_string(profile(&store, key).join("received.jsonl")).unwrap();
    assert_eq!(
        log.lines()
            .map(|s| serde_json::from_str::<Value>(s).unwrap()["text"].clone())
            .collect::<Vec<_>>(),
        ["disconnect", "C"]
    );
}

/// A close prompt freezes the next dispatch, not the current result. Cancelling only lifts that temporary gate.
#[tokio::test]
async fn close_prompt_defers_successor() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let main = target(&r, &store, (p.project_id, Area::Main));
    let a = r
        .submit_text(&store, input(&store, main, "finish"))
        .unwrap()
        .execution
        .unwrap();
    r.submit_text(&store, input(&store, main, "C")).unwrap();
    saved(&store, main, |q| q.items[0]["phase"] == "written");
    let plan = r
        .begin_close(&store, p.project_id, crate::storage::CloseKind::Close)
        .unwrap();
    assert_eq!(r.stop_execution(a).await, Some(TurnOutcome::Succeeded));
    let q = saved(&store, main, |q| q.results.len() == 1);
    assert_eq!(q.items[0]["state"], "waiting");
    assert_eq!(received(&r, &store, main), ["finish"]);
    r.cancel_close(&store, p.project_id, plan.intent.token)
        .unwrap();
    saved(&store, main, |q| q.results.len() == 2);
    assert_eq!(received(&r, &store, main), ["finish", "C"]);
}

/// Missing evidence is a barrier even when a stale ordinary resume or a foreign review arrives.
#[tokio::test]
async fn review_is_explicit() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 2);
    r.open(&store, &startup, p.project_id);
    let main = target(&r, &store, (p.project_id, Area::Main));
    let a = r
        .submit_text(&store, input(&store, main, "disconnect"))
        .unwrap()
        .execution
        .unwrap();
    r.submit_text(&store, input(&store, main, "C")).unwrap();
    assert_eq!(r.stop_execution(a).await, Some(TurnOutcome::Unknown));
    let q = saved(&store, main, |q| q.items[0]["state"] == "unknown");
    let edit = |op| r.change_queue(&store, main, op);
    let version = q.version;
    assert!(edit(Resume { version }).is_err());
    assert!(
        edit(Review {
            version,
            execution_id: Uuid::new_v4(),
            keep_paused: false
        })
        .is_err()
    );
    edit(Review {
        version,
        execution_id: a.execution_id,
        keep_paused: true,
    })
    .unwrap();
    let q = saved(&store, main, |q| q.results.len() == 1);
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert_eq!(q.results[0]["status"], "unknown");
    assert_eq!(q.items[0]["text"], "C");
    assert!(q.head.is_none());
}
