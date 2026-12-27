//! Simulate interrupted native ownership using real area files, independent registries and OS pipes.
use super::{
    fifo::{input, saved, target},
    *,
};
use crate::storage::{
    Error,
    tests::{Fault, failing},
};

/// The otherwise unobservable boundaries are test-only and cannot be selected via IPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::runtime) enum Cut {
    Arm,
    BeforeSave,
    /// The right of the phone ends while the request is prepared.
    Prepared,
    Claimed,
    Written,
    Settled,
}

/// Read only the disposable child's inputs. A missing log means no user frame was observed.
fn inputs(store: &Store, key: Key) -> Vec<String> {
    let path = profile(store, key).join("received.jsonl");
    if !path.exists() {
        return Vec::new();
    }
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["area"], key.1.name());
            row["text"].as_str().unwrap().to_owned()
        })
        .collect()
}

/// Start from a fresh root per boundary, drop all live owners, reopen and exercise the normal startup path.
async fn interrupt(cut: Cut) {
    let (tmp, store, [project, _], startup) = setup();
    let key = (project.project_id, Area::Main);
    let runtime = controlled(fixture, 5);
    runtime.open(&store, &startup, key.0);
    let t = target(&runtime, &store, key);
    let request = input(
        &store,
        t,
        if cut == Cut::Settled {
            "finish"
        } else {
            "hold"
        },
    );
    let original = request.submission_id;
    let session = store.session(key.0, key.1).unwrap();
    let draft = session.draft().unwrap();
    session
        .save_draft(draft.revision, "保留未确认草稿".into(), vec![])
        .unwrap();
    let initial = session.queue().unwrap().version;
    locked(&locked(&runtime.registry).slots[&key]).cut = Some(cut);
    match cut {
        Cut::Arm | Cut::Prepared => unreachable!("these have fixtures of their own"),
        Cut::BeforeSave => {
            let error = failing("queue.json", Fault::Replace, || {
                runtime.submit_text(&store, request.clone())
            });
            assert_eq!(error, Error::Io);
            assert_eq!(session.queue().unwrap().version, initial);
        }
        Cut::Claimed => {
            assert_eq!(
                runtime.submit_text(&store, request.clone()).unwrap_err(),
                Error::DurabilityUncertain
            );
            let q = session.queue().unwrap();
            assert_eq!(q.items[0]["phase"], "claimed");
            assert_eq!(q.items[0]["state"], "dispatching");
            assert!(q.head.is_some());
        }
        Cut::Written | Cut::Settled => {
            let owner = runtime
                .submit_text(&store, request.clone())
                .unwrap()
                .execution
                .unwrap();
            let q = saved(&store, t, |q| q.items[0]["phase"] == "written");
            assert_eq!(q.items[0]["state"], "running");
            assert_eq!(q.items[0]["executionId"], owner.execution_id.to_string());
            runtime
                .submit_text(&store, input(&store, t, "next"))
                .unwrap();
            if cut == Cut::Settled {
                // The child reports a natural success in response to the interrupt. Do not wait for
                // a terminal broadcast: this cut is immediately after commit and before notification.
                locked(&locked(&runtime.registry).slots[&key])
                    .interrupt_once()
                    .unwrap();
                let q = saved(&store, t, |q| q.results.len() == 1);
                assert_eq!(q.results[0]["status"], "succeeded");
                assert_eq!(q.results[0]["executionId"], owner.execution_id.to_string());
                assert_eq!(q.items[0]["text"], "next");
                assert!(q.head.is_none());
            } else {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !profile(&store, key).join("received.jsonl").exists() {
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
    // Shutdown deliberately bypasses the normal close/interrupt/settlement protocol.
    runtime.shutdown();
    drop(runtime);
    let before = store.session(key.0, key.1).unwrap().queue().unwrap();
    let log = inputs(&store, key);
    assert_eq!(
        log.len(),
        usize::from(matches!(cut, Cut::Written | Cut::Settled))
    );
    drop(startup);
    drop(store);
    // Reaping the child wakes the pipe reader. It may still hold the last
    // slot (and driver lease) while unwinding. Only wait for that lease;
    // replay neither recovery nor the request, and fail on persistent owners.
    let root = tmp.path().join("data");
    let deadline = Instant::now() + Duration::from_secs(2);
    let store = loop {
        match Store::open(&root) {
            Err(Error::InUse) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5))
            }
            result => break result.unwrap(),
        }
    };
    let startup = store.recover_open().unwrap();
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t2 = target(&r, &store, key);
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    let view = startup.view(&store, key.0, key.1).unwrap();
    assert_eq!(view.draft.text, "保留未确认草稿");
    assert_eq!(q.queue_id, t.queue_id);
    assert_eq!(q.submissions, before.submissions);
    assert_eq!(q.results, before.results);
    let lookup = r.lookup_submission(&store, t2, original).unwrap();
    match cut {
        Cut::Arm | Cut::Prepared => unreachable!("these have fixtures of their own"),
        Cut::BeforeSave => {
            assert!(
                lookup.is_none() && q.items.is_empty() && q.head.is_none() && q.paused.is_none()
            );
            assert!(q.results.is_empty() && view.messages.is_empty());
        }
        Cut::Claimed | Cut::Written => {
            assert_eq!(q.head, before.head);
            assert_eq!(q.items[0]["phase"], before.items[0]["phase"]);
            assert_eq!(q.items[0]["executionId"], before.items[0]["executionId"]);
            assert_eq!(q.items[0]["state"], "unknown");
            assert_eq!(view.queue.items[0].state, "unknown");
            assert_eq!(q.paused.as_deref(), Some("unknown"));
            assert!(q.results.is_empty());
            assert!(
                r.change_queue(&store, t2, QueueAction::Resume { version: q.version })
                    .is_err()
            );
            // A recovered claim raises the process generation. The old client
            // must be rejected; the new one can only obtain the original receipt.
            assert!(t2.generation > t.generation);
            assert_eq!(
                r.submit_text(&store, request.clone()),
                Err(Error::StaleRevision)
            );
            let mut duplicate = request;
            duplicate.generation = t2.generation;
            assert_eq!(Some(r.submit_text(&store, duplicate).unwrap()), lookup);
            assert_eq!(lookup.unwrap().generation, t.generation);
            if cut == Cut::Written {
                assert_eq!(q.items[1]["text"], "next");
            }
        }
        Cut::Settled => {
            assert_eq!(q.items.len(), 1);
            assert_eq!(q.items[0]["text"], "next");
            assert_eq!(q.paused.as_deref(), Some("restarted"));
            assert_eq!(q.results.len(), 1);
            assert_eq!(view.messages.iter().filter(|m| m.role == "user").count(), 1);
            assert_eq!(Some(r.submit_text(&store, request).unwrap()), lookup);
        }
    }
    assert_eq!(wait(&r, key, Status::Idle).execution, None);
    r.shutdown();
    assert_eq!(inputs(&store, key), log);
    assert_eq!(
        store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .version,
        q.version
    );
    println!(
        "{cut:?}: version {} -> {}, phase={}, recovered={}, pause={:?}, results={}, stdin={log:?}, replay=0",
        before.version,
        q.version,
        before
            .items
            .first()
            .map_or("-", |i| i["phase"].as_str().unwrap_or("-")),
        q.items
            .first()
            .map_or("empty", |i| i["state"].as_str().unwrap()),
        q.paused,
        q.results.len()
    );
}

/// Failure before atomic replacement cannot create either a claim or a receipt.
#[tokio::test]
async fn before_save() {
    interrupt(Cut::BeforeSave).await;
}

/// A durable claim is not permission to try a second write after a crash.
#[tokio::test]
async fn after_claim() {
    interrupt(Cut::Claimed).await;
}

/// A flushed frame with no terminal retains its execution ID and all later work.
#[tokio::test]
async fn after_write() {
    interrupt(Cut::Written).await;
}

/// The last result survives a crash before publication and before dispatching the next item.
#[tokio::test]
async fn after_settlement() {
    interrupt(Cut::Settled).await;
}

/// Match the reference extension's token boundary including namespaced commands and path-like prose.
#[test]
fn command_boundary() {
    for text in [
        "/cost",
        "  /compact keep these details",
        "/ns:task-1_arg\n继续",
        "/help\tA",
    ] {
        assert!(submission::command(text).is_some(), "{text}");
    }
    for text in [
        "/",
        "//server/share",
        "/Users/fixture/test-1/example.png再看下这个",
        "/tmp/site/read me",
        "/file.md",
        "/work/",
        "/a::b",
        "请看 /compact",
        "C:\\work\\a.ts",
        "/目录/测试",
    ] {
        assert!(submission::command(text).is_none(), "{text}");
    }
}

/// A write receipt is not success. Only a bound compaction can fail on its native error wrapper.
#[tokio::test]
async fn written_command_can_still_fail() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let quote = input(&store, t, "quote compaction diagnostic");
    r.submit_confirmed(&store, quote).await.unwrap();
    let q = saved(&store, t, |q| q.results.len() == 1);
    assert_eq!(q.results[0]["status"], "succeeded");
    let command = input(&store, t, "/compact fixture-error");
    let receipt = r.submit_confirmed(&store, command.clone()).await.unwrap();
    assert_eq!(receipt.kind, ReceiptKind::Written);
    let q = saved(&store, t, |q| q.results.len() == 2);
    assert_eq!(q.results[1]["status"], "failed");
    let events = r.observe(receipt.execution.unwrap()).unwrap().0;
    assert!(
        !events
            .iter()
            .any(|e| matches!(e.event, Output::Text { .. })),
        "native compaction diagnostic was rendered as text"
    );
    assert_eq!(q.paused.as_deref(), Some("failed"));
    assert_eq!(r.submit_confirmed(&store, command).await.unwrap(), receipt);
    assert_eq!(
        inputs(&store, key),
        ["quote compaction diagnostic", "/compact fixture-error"]
    );
}

/// Only an idle area accepts commands, never a pending editor, a paused queue or a busy process.
#[tokio::test]
async fn direct_commands_paths_and_stale_stop() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let send = |text| r.submit_text(&store, input(&store, t, text)).unwrap();
    let command = input(&store, t, "/compact keep the key details");
    let reject = || {
        let version = store
            .session(key.0, key.1)
            .unwrap()
            .queue()
            .unwrap()
            .version;
        assert_eq!(
            r.submit_text(&store, command.clone()).unwrap_err(),
            Error::ProjectBusy
        );
        assert!(
            r.lookup_submission(&store, t, command.submission_id)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            store
                .session(key.0, key.1)
                .unwrap()
                .queue()
                .unwrap()
                .version,
            version
        );
    };
    let a = send("hold").execution.unwrap();
    saved(&store, t, |q| q.items[0]["phase"] == "written");
    reject();
    let path = "/Users/fixture/test-1/example.png再看下这个";
    let b = send(path);
    assert_eq!(b.kind, ReceiptKind::Saved);
    assert!(b.execution.is_none());
    let editor_id = Uuid::new_v4();
    let item_id = b.item_id;
    let edit = |action| r.change_queue(&store, t, action);
    edit(QueueAction::Begin {
        item_id,
        revision: 1,
        editor_id,
    })
    .unwrap();
    assert!(
        edit(QueueAction::Save {
            item_id,
            revision: 2,
            editor_id,
            attachments: vec![],
            text: "/compact".into()
        })
        .is_err()
    );
    assert_eq!(r.stop_execution(a).await, Some(TurnOutcome::Cancelled));
    let q = saved(&store, t, |q| q.results.len() == 1);
    assert_eq!(q.items[0]["state"], "editing");
    reject();
    edit(QueueAction::Pause { version: q.version }).unwrap();
    edit(QueueAction::Cancel {
        item_id,
        revision: 2,
        editor_id,
    })
    .unwrap();
    reject();
    let q = saved(&store, t, |q| q.items[0]["state"] == "waiting");
    edit(QueueAction::Resume { version: q.version }).unwrap();
    saved(&store, t, |q| q.results.len() == 2);
    let written = r.submit_confirmed(&store, command.clone()).await.unwrap();
    assert_eq!(written.kind, ReceiptKind::Written);
    assert_eq!(r.submit_confirmed(&store, command).await.unwrap(), written);
    saved(&store, t, |q| q.results.len() == 3);
    let next = send("hold").execution.unwrap();
    assert_eq!(r.stop_execution(written.execution.unwrap()).await, None);
    assert_eq!(wait(&r, key, Status::Running).execution, Some(next));
    assert_eq!(r.stop_execution(next).await, Some(TurnOutcome::Cancelled));
    let q = saved(&store, t, |q| q.results.len() == 4);
    assert_eq!(q.submissions.len(), 4);
    let log = inputs(&store, key);
    assert!(log == ["hold", path, "/compact keep the key details", "hold"]);
    println!(
        "direct receipt={:?}, rejected busy/editing/paused, stale stop rejected, frames={}",
        written.kind,
        log.len()
    );
}
