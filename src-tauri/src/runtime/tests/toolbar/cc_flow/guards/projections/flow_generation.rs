//! An unresolved desktop submit is identified by the original index across a CLI retry.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Checkpoint {
    Planning,
    Stopped,
    Exhausted,
}

async fn checkpoint(stage: Checkpoint) -> Gated {
    let g = if stage == Checkpoint::Planning {
        Gated::pending("@llsccai-task fixture-gated", true)
    } else {
        Gated::new()
    };
    let attempts = match stage {
        Checkpoint::Planning => 1,
        Checkpoint::Stopped => 3,
        Checkpoint::Exhausted => 5,
    };
    for n in 2..=attempts {
        g.next(n);
        assert_eq!(g.q().items[0]["flowAttempt"]["retriesUsed"], n - 2);
        if n != attempts || stage == Checkpoint::Exhausted {
            g.finish("success");
        }
    }
    if stage != Checkpoint::Exhausted {
        let active = locked(&g.slot()).state.execution.unwrap();
        assert_eq!(
            g.r.stop_execution(active).await,
            Some(TurnOutcome::Cancelled)
        );
    }
    let q = g.q();
    let row = &q.items[0];
    let receipt = &q.submissions[0];
    let exhausted = stage == Checkpoint::Exhausted;
    assert_eq!(
        q.paused.as_deref(),
        Some(if exhausted { "noProgress" } else { "stopped" })
    );
    assert!(q.head.is_none() && q.results.is_empty());
    assert_eq!(row["state"], "waiting");
    assert!(row["taskFlow"] == true && row["flowDone"] == 0);
    assert!(
        row["phase"].is_null() && row["executionId"].is_null() && row["claimedRevision"].is_null()
    );
    assert!(receipt["execution"].is_null());
    assert_eq!(receipt["attempts"].as_array().unwrap().len(), attempts);
    assert_eq!(
        receipt["attempts"][attempts - 1]["status"],
        if exhausted { "succeeded" } else { "cancelled" }
    );
    let status = &g.view()["items"][0]["flowStatus"];
    assert_eq!(
        status["reason"],
        if exhausted { "exhausted" } else { "hold" }
    );
    assert_eq!(status["retriesUsed"], attempts.saturating_sub(2));
    assert_eq!(
        status["stepId"],
        json!((stage != Checkpoint::Planning).then_some(IDS[0]))
    );
    assert!(status["requiresReview"] == false && status["remainingMs"].is_null());
    let slot = g.slot();
    assert!(locked(&slot).current.is_none() && locked(&slot).flow_ticket.is_none());
    assert_eq!(g.frames().len(), attempts);
    assert_eq!(locked(&slot).flushed[0], attempts);
    g
}

async fn exercise(stage: Checkpoint, resume: bool) {
    let mut g = checkpoint(stage).await;
    let old = g.t;
    let before = g.q();
    let revision = before.items[0]["revision"].as_u64().unwrap();
    let submission = serde_json::from_value(before.submissions[0]["submissionId"].clone()).unwrap();
    let frames = g.frames().len();
    let status = |g: &Gated| {
        json!(
            g.r.submission_status(&g.store, g.t, submission)
                .unwrap()
                .unwrap()
        )
    };
    let original = status(&g);
    assert_eq!(original["disposition"], "waiting");
    assert!(original["execution"].is_null());
    assert_eq!(original["observedVersion"], before.version);
    assert_eq!(original["draftRevision"], 5);
    assert_eq!(original["generation"], old.generation);
    assert_eq!(original["itemId"], json!(g.id));
    let slot = g.slot();
    locked(&slot).receive(old.generation, Err(Failure::Exited));
    assert!(g.r.submission_status(&g.store, old, submission).is_err());
    let next =
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, old.generation)
            .unwrap();
    g.t = target(&g.r, &g.store, g.key);
    assert!(next.generation == g.t.generation && next.generation > old.generation);
    assert_eq!(g.t.queue_id, old.queue_id);
    let step = (stage != Checkpoint::Planning).then_some(IDS[0]);
    let start = |item_id, revision, version, step: Option<&str>| ResumeFlow {
        item_id,
        revision,
        version,
        step_id: step.map(str::to_owned),
    };
    let valid = || start(g.id, revision, before.version, step);
    assert!(g.r.change_queue(&g.store, old, valid()).is_err());
    assert!(g.r.submission_status(&g.store, old, submission).is_err());
    assert!(!g.action(Resume {
        version: before.version
    }));
    assert!(!g.action(start(g.id, revision, before.version, Some(IDS[1]))));
    assert!(!g.action(start(g.id, revision - 1, before.version, step)));
    assert!(!g.action(start(g.id, revision, before.version - 1, step)));
    assert!(!g.action(start(Uuid::new_v4(), revision, before.version, step)));
    assert!(!g.action(ClearFlow {
        item_id: g.id,
        revision: revision - 1,
        version: before.version
    }));
    g.tick(g.epoch());
    assert!(status(&g) == original && status(&g) == original);
    assert!(before.fingerprint().unwrap() == g.q().fingerprint().unwrap());
    assert_eq!(g.frames().len(), frames);
    assert_eq!(locked(&g.slot()).flushed[0], 0);
    if resume {
        assert!(g.action(valid()));
        assert!(!g.action(valid()));
        g.written(frames + 1);
        let q = g.q();
        let row = &q.items[0];
        let after = status(&g);
        assert_eq!(after["disposition"], "active");
        assert_eq!(after["generation"], old.generation);
        assert_eq!(after["execution"]["generation"], next.generation);
        assert_eq!(after["execution"]["executionId"], row["executionId"]);
        assert_eq!(row["flowAttempt"]["stepId"], json!(step));
        assert_eq!(
            row["flowAttempt"]["retriesUsed"],
            usize::from(stage == Checkpoint::Stopped)
        );
        assert_eq!(locked(&g.slot()).flushed[0], 1);
        assert!(q.head == Some(g.id) && q.paused.is_none());
        assert!(
            before.submissions[0]["attempts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|a| a["executionId"] != row["executionId"])
        );
    } else {
        let repeat = clear(&g);
        assert!(g.action(clear(&g)));
        assert!(!g.action(repeat));
        assert_eq!(status(&g)["disposition"], "cleared");
        assert!(g.q().items.is_empty() && g.q().head.is_none());
        assert_eq!(locked(&g.slot()).flushed[0], 0);
    }
    assert!(g.q().submissions[0]["attempts"] == before.submissions[0]["attempts"]);
    assert_eq!(g.frames().len(), frames + usize::from(resume));
    eprintln!(
        "Z43 {stage:?} resume={resume} prior={frames} lookup_delta=0 new={}",
        usize::from(resume)
    );
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z43_stopped_preserves_retry_count() {
    for resume in [false, true] {
        exercise(Checkpoint::Stopped, resume).await;
    }
}

#[tokio::test]
async fn z43_exhausted_only_explicit_restart_resets_budget() {
    for resume in [false, true] {
        exercise(Checkpoint::Exhausted, resume).await;
    }
}

#[tokio::test]
async fn z43_stopped_planning_has_no_step_id() {
    for resume in [false, true] {
        exercise(Checkpoint::Planning, resume).await;
    }
}

#[tokio::test]
async fn z43_exhaustion_requires_matching_step_and_budget() {
    let g = checkpoint(Checkpoint::Exhausted).await;
    let session = g.store.session(g.key.0, g.key.1).unwrap();
    for (field, bad) in [
        ("stepId", json!(IDS[1])),
        ("retriesUsed", json!(2)),
        ("reason", json!("hold")),
    ] {
        // A saved plan alone must not certify a different exhausted step.
        let mut q = g.q();
        q.items[0]["continuation"][field] = bad;
        assert!(
            !matches!(g.resume(IDS[0]).apply(&mut q, &session), Ok(true)),
            "accepted conflicting {field}"
        );
    }
    assert_eq!(g.frames().len(), 5);
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z43_context_change_after_read_blocks_flow_actions() {
    // Exercise the mutation and the dispatch independently of one another.
    for resume in [true, false] {
        let g = checkpoint(Checkpoint::Stopped).await;
        let before = g.q();
        let action = if resume { g.resume(IDS[0]) } else { clear(&g) };
        let session = g.store.session(g.key.0, g.key.1).unwrap();
        let mut context = session.context().unwrap();
        context.generation += 1;
        session.save_context(&context).unwrap();
        assert!(!g.action(action), "context changed before resume={resume}");
        assert!(g.q().fingerprint().unwrap() == before.fingerprint().unwrap());
        assert_eq!(g.frames().len(), 3);
        assert!(g.r.shutdown());
    }
}

#[tokio::test]
async fn z43_cold_reopen_does_not_replay_or_rebudget() {
    for stage in [Checkpoint::Stopped, Checkpoint::Exhausted] {
        let g = checkpoint(stage).await;
        let old = g.q();
        let frames = g.frames().len();
        let Gated {
            r,
            store,
            startup,
            key,
            _dir: dir,
            ..
        } = g;
        assert!(r.shutdown());
        drop((r, store, startup));
        let store = Store::open(&dir.path().join("data")).unwrap();
        let startup = store.recover_open().unwrap();
        let r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        ready(&r, key);
        let q = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert!(q.items == old.items && q.submissions == old.submissions && q.paused == old.paused);
        assert!(q.head.is_none() && q.results.is_empty());
        assert_eq!(flushed(&r, key)[0], 0);
        assert_eq!(
            fs::read_to_string(profile(&store, key).join("received.jsonl"))
                .unwrap()
                .lines()
                .count(),
            frames
        );
        assert!(r.shutdown());
    }
}

#[tokio::test]
async fn z67_poll_before_tail_append_and_paired_read_after() {
    for stage in [Checkpoint::Stopped, Checkpoint::Exhausted] {
        let mut g = checkpoint(stage).await;
        let old = g.t;
        let frames = g.frames().len();
        locked(&g.slot()).receive(old.generation, Err(Failure::Exited));
        g.r.retry(&g.store, &g.startup, g.key.0, g.key.1, old.generation)
            .unwrap();
        g.t = target(&g.r, &g.store, g.key);
        let poll = || {
            g.r.states()
                .into_iter()
                .find(|s| (s.project_id, s.chat_area) == g.key)
                .unwrap()
        };
        let before = poll();
        assert!(
            before.generation > old.generation
                && before.status == Status::Idle
                && before.execution_ready
        );
        assert!(before.execution.is_none() && before.outcome.is_none());
        let original = g.q();
        let stale = [clear(&g), g.resume(IDS[0])];
        let submission =
            serde_json::from_value(original.submissions[0]["submissionId"].clone()).unwrap();
        // Another confirmed append can occur between independently sampled IPC reads.
        g.tail();
        let view = g.view();
        let receipt = json!(
            g.r.submission_status(&g.store, g.t, submission)
                .unwrap()
                .unwrap()
        );
        let now = poll();
        assert_eq!(now.queue_version, before.queue_version + 1);
        assert_eq!(now.context_generation, before.context_generation);
        assert!(now.execution.is_none() && now.outcome.is_none() && now.status == Status::Idle);
        assert!(
            receipt["generation"] == old.generation
                && receipt["observedVersion"] == now.queue_version
        );
        assert!(receipt["disposition"] == "waiting" && receipt["execution"].is_null());
        assert!(
            view["version"] == now.queue_version && view["items"].as_array().unwrap().len() == 2
        );
        let q = g.q();
        assert!(q.items[0] == original.items[0] && q.submissions[0] == original.submissions[0]);
        for action in stale {
            assert!(!g.action(action));
        }
        let session = g.store.session(g.key.0, g.key.1).unwrap();
        assert!(
            !session.queue_pending().unwrap()
                && session.request_queue().unwrap().fingerprint().unwrap()
                    == q.fingerprint().unwrap()
        );
        assert_eq!(g.frames().len(), frames);
        assert_eq!(locked(&g.slot()).flushed[0], 0);
        eprintln!(
            "Z67 {stage:?} previous={} observed={} current={} prior={frames} stale_writes=0 new=0",
            before.queue_version, q.version, now.queue_version
        );
        assert!(g.r.shutdown());
    }
}

#[tokio::test]
async fn z67_legacy_failed_tail_is_displayable_not_removable() {
    let mut g = checkpoint(Checkpoint::Stopped).await;
    g.tail();
    let frames = g.frames().len();
    assert!(g.r.shutdown());
    // Compatibility only: today's terminal failure belongs to results, not items.
    let s = g.store.session(g.key.0, g.key.1).unwrap();
    let mut q = s.queue().unwrap();
    q.items[1]["state"] = json!("failed");
    q.version += 1;
    s.save_queue(&q).unwrap();
    g.startup = g.store.recover_open().unwrap();
    g.r = controlled(fixture, 5);
    g.r.open(&g.store, &g.startup, g.key.0);
    g.t = target(&g.r, &g.store, g.key);
    let view = g.view();
    let head = &view["items"][0];
    let tail = &view["items"][1];
    assert!(head["state"] == "waiting" && tail["state"] == "failed" && tail["text"].is_string());
    let before = g.q();
    let submission = serde_json::from_value(before.submissions[0]["submissionId"].clone()).unwrap();
    let original = json!(
        g.r.submission_status(&g.store, g.t, submission)
            .unwrap()
            .unwrap()
    );
    assert!(original["disposition"] == "waiting" && original["observedVersion"] == before.version);
    assert!(!g.action(Remove {
        item_id: serde_json::from_value(tail["itemId"].clone()).unwrap(),
        revision: tail["revision"].as_u64().unwrap()
    }));
    assert!(
        before.fingerprint().unwrap() == g.q().fingerprint().unwrap()
            && !s.queue_pending().unwrap()
    );
    assert_eq!(g.frames().len(), frames);
    assert_eq!(locked(&g.slot()).flushed[0], 0);
    eprintln!("Z67 legacy failed_tail=1 head_waiting=1 removed=0 new=0");
    assert!(g.r.shutdown());
}
