//! End-to-end FIFO checks read the child process's input log, not a predicted scheduler order.
use super::*;
use QueueAction::*;
mod batch;
mod cross;
mod hub;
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
#[track_caller]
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

/// Report only observed child input counts to the isolated Go adapter, never message text.
fn report_controller_inputs(store: &Store, project: Uuid) {
    let count =
        |area| match fs::read_to_string(profile(store, (project, area)).join("received.jsonl")) {
            Ok(rows) => rows
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .inspect(|row| assert_eq!(row["area"], area.name()))
                .count(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => panic!("cannot count fixture inputs: {e}"),
        };
    println!("ZC_INPUTS {} {}", count(Area::Main), count(Area::Parallel));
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

/// A force-continue is one fixed, private follow-up, ahead of the waiting tail.
#[test]
fn force_continue_once_before_tail() {
    use crate::storage::tests::{Fault, failing, inject};
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let mut original = input(&store, t, "hold");
    original.attachments.push(FileInput::Upload {
        name: "private.png".into(),
        base64: STANDARD.encode(super::attachments::pixel(4)),
    });
    let first = r.submit_text(&store, original.clone()).unwrap();
    let owner = first.execution.unwrap();
    let tail = r.submit_text(&store, input(&store, t, "tail")).unwrap();
    let running = saved(&store, t, |q| q.items[0]["phase"] == "written");
    let action = |version, revision| ForceContinue {
        version,
        item_id: first.item_id,
        revision,
        execution_id: owner.execution_id,
        language: FollowUpLanguage::ZhCn,
    };
    assert!(
        r.change_queue(&store, t, action(running.version, 1))
            .is_err()
    );
    // A failed terminal publication leaves the process usable but the claim unknown.
    let slot = locked(&r.registry).slots[&key].clone();
    inject("main/queue.json", Fault::Replace, || {
        let mut area = locked(&slot);
        let result = json!({"type":"result","is_error":false,"subtype":"success",
            "executionId":owner.execution_id,"uuid":Uuid::new_v4(),"session_id":area.process.as_ref().unwrap().session});
        area.apply(&result).unwrap();
    });
    let held = session.queue().unwrap();
    assert_eq!(held.items[0]["state"], "unknown");
    let revision = held.items[0]["revision"].as_u64().unwrap();
    let force = || r.change_queue(&store, t, action(held.version, revision));
    assert!(
        r.change_queue(&store, t, action(held.version, revision - 1))
            .is_err()
    );
    failing("main/queue.json", Fault::Replace, force);
    assert_eq!(json!(session.queue().unwrap()), json!(held));
    thread::scope(|scope| {
        let other = scope.spawn(force);
        assert_ne!(force().is_ok(), other.join().unwrap().is_ok());
    });
    let done = saved(&store, t, |q| q.items.is_empty() && q.results.len() == 3);
    assert!(force().is_err());
    assert_eq!(r.submit_text(&store, original).unwrap(), first);
    assert_eq!(done.results[0]["executionId"], json!(owner.execution_id));
    assert_eq!(done.results[0]["status"], "unknown");
    assert_eq!(done.results[0]["reviewed"], true);
    assert_ne!(done.results[1]["executionId"], json!(owner.execution_id));
    assert_eq!(done.results[2]["itemId"], json!(tail.item_id));
    let view = json!(startup.view(&store, key.0, key.1).unwrap());
    assert_eq!(
        view["reviewDecision"]["executionId"],
        json!(owner.execution_id)
    );
    assert_eq!(view["queue"]["batch"]["rows"][0]["title"], "继续");
    assert_eq!(view["queue"]["batch"]["rows"][1]["title"], "tail");
    assert_eq!(received(&r, &store, t), ["hold", "继续", "tail"]);
    let log = fs::read_to_string(profile(&store, key).join("received.jsonl")).unwrap();
    let second: Value = serde_json::from_str(log.lines().nth(1).unwrap()).unwrap();
    assert_eq!(second["content"], json!([{"type":"text","text":"继续"}]));
    assert!(r.shutdown());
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

/// A model disconnect with a clean CLI error result keeps the CLI idle so Force Continue works immediately.
#[test]
fn transport_lost_error_result_keeps_cli_idle_for_force_continue() {
    for (language, prompt) in [
        ("zh-cn", "继续"),
        ("zh-tw", "繼續"),
        ("en", "Continue"),
        ("ja", "続けてください"),
        ("ko", "계속해 주세요"),
        ("fr", "Continuez"),
        ("de", "Bitte fortfahren"),
    ] {
        force_continue_in(language, prompt);
    }
}

fn force_continue_in(language: &str, prompt: &str) {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let first = r.submit_text(&store, input(&store, t, "hold")).unwrap();
    let owner = first.execution.unwrap();
    saved(&store, t, |q| q.items[0]["phase"] == "written");
    let slot = locked(&r.registry).slots[&key].clone();
    {
        let mut area = locked(&slot);
        let stream = area.stream.as_mut().unwrap();
        stream.transport_lost = true;
        stream.relay_issue = Some("ZC_NETWORK".into());
        let session = area.process.as_ref().unwrap().session;
        let result = json!({
            "type": "result",
            "is_error": true,
            "subtype": "error_during_execution",
            "executionId": owner.execution_id,
            "uuid": Uuid::new_v4(),
            "session_id": session,
        });
        area.receive(owner.generation, Ok(result));
        assert_eq!(area.state.status, Status::Idle);
        assert!(area.state.execution_ready);
        assert_eq!(area.state.failure, None);
        assert_eq!(area.state.outcome, Some(TurnOutcome::Unknown));
    }
    let session = store.session(key.0, key.1).unwrap();
    let held = session.queue().unwrap();
    assert_eq!(held.paused.as_deref(), Some("unknown"));
    assert_eq!(held.items[0]["state"], "unknown");
    let revision = held.items[0]["revision"].as_u64().unwrap();
    let change = json!({
        "action":"forceContinue", "version":held.version, "itemId":first.item_id,
        "revision":revision, "executionId":owner.execution_id, "language":language,
    });
    for (key, value) in [("language", "other"), ("text", "unexpected")] {
        let mut invalid = change.clone();
        invalid[key] = value.into();
        assert!(serde_json::from_value::<QueueAction>(invalid).is_err());
    }
    r.change_queue(&store, t, serde_json::from_value(change).unwrap())
        .unwrap();
    let done = saved(&store, t, |q| q.items.is_empty() && q.results.len() == 2);
    assert_eq!(done.results[0]["status"], "unknown");
    assert_eq!(done.results[0]["reviewed"], true);
    assert_eq!(received(&r, &store, t), ["hold", prompt]);
    let view = json!(startup.view(&store, key.0, key.1).unwrap());
    assert_eq!(view["queue"]["batch"]["rows"][0]["title"], prompt);
    assert!(r.shutdown());
}

/// Restarting replaces an idle CLI in place on the same conversation and rejects running or stale slots.
#[test]
fn restart_replaces_idle_cli_and_rejects_running() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let before = wait(&r, key, Status::Idle);
    assert!(
        r.restart(&store, &mut startup, key.0, key.1, before.generation + 9)
            .is_err()
    );

    let running = r.submit_text(&store, input(&store, t, "hold")).unwrap();
    let owner = running.execution.unwrap();
    saved(&store, t, |q| q.items[0]["phase"] == "written");
    assert_eq!(
        r.restart(&store, &mut startup, key.0, key.1, before.generation)
            .unwrap_err(),
        crate::storage::Error::ProjectBusy
    );
    let slot = locked(&r.registry).slots[&key].clone();
    {
        let mut area = locked(&slot);
        let session = area.process.as_ref().unwrap().session;
        let result = json!({
            "type": "result",
            "is_error": false,
            "subtype": "success",
            "executionId": owner.execution_id,
            "uuid": Uuid::new_v4(),
            "session_id": session,
        });
        area.receive(owner.generation, Ok(result));
    }
    let idle = wait(&r, key, Status::Idle);
    let started = r
        .restart(&store, &mut startup, key.0, key.1, idle.generation)
        .unwrap();
    assert!(started.generation > idle.generation);
    let restarted = wait(&r, key, Status::Idle);
    assert_eq!(restarted.generation, started.generation);
    assert_eq!(restarted.failure, None);
    assert_eq!(restarted.conversation_id, idle.conversation_id);
    assert_eq!(restarted.context_generation, idle.context_generation);

    let after = target(&r, &store, key);
    assert_eq!(after.generation, restarted.generation);
    assert_ne!(restarted.pid, idle.pid);
    r.submit_text(&store, input(&store, after, "after-restart"))
        .unwrap();
    saved(&store, after, |q| {
        q.items.is_empty() && q.results.len() == 2
    });
    let log = fs::read_to_string(profile(&store, key).join("received.jsonl")).unwrap();
    let rows: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["pid"], json!(idle.pid.unwrap()));
    assert_eq!(rows[0]["text"], "hold");
    assert_eq!(rows[1]["pid"], json!(restarted.pid.unwrap()));
    assert_eq!(rows[1]["text"], "after-restart");
    assert!(r.shutdown());
}
