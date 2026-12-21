//! End the original CLI's independent lease only after the FIFO tick is parked.
use super::*;
use crate::runtime::flow_delay::Recovery;
use crate::storage::{
    Session,
    tests::{Fault, inject},
};

mod repeated;

struct Prompt {
    r: Runtimes,
    store: Store,
    startup: Startup,
    tree: Tree,
    original: QueueTarget,
    token: Uuid,
    waiting: Queue,
    tick: Uuid,
    dir: tempfile::TempDir,
}

impl Prompt {
    async fn open() -> Self {
        Self::start(launcher, false).await
    }

    async fn start(launch: Launcher, live_peer: bool) -> Self {
        let (dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(launch, START.as_secs());
        if live_peer {
            let peer = (p.project_id, Area::Parallel);
            r.ensure(&store, &startup, peer, None).unwrap();
            let t = fifo::target(&r, &store, peer);
            r.submit_text(&store, fifo::input(&store, t, "finish"))
                .unwrap();
            fifo::saved(&store, t, |q| q.items[0]["phase"] == "written");
        }
        let tree = Tree::start(&r, &store, &startup, key);
        let original = fifo::target(&r, &store, key);
        let submit = |text| {
            r.submit_text(&store, fifo::input(&store, original, text))
                .unwrap()
        };
        let owner = submit("finish").execution.unwrap();
        let next = submit("C");
        assert!(next.execution.is_none());
        fifo::saved(&store, original, |q| q.items[0]["phase"] == "written");
        let plan = r.begin_close(&store, key.0, CloseKind::Close).unwrap();
        assert_eq!(plan.affected.len(), 1 + usize::from(live_peer));
        assert_eq!(r.stop_execution(owner).await, Some(TurnOutcome::Succeeded));
        let waiting = store.session(key.0, key.1).unwrap().queue().unwrap();
        assert_eq!(waiting.results.len(), 1);
        assert_eq!(waiting.results[0]["executionId"], json!(owner.execution_id));
        assert_eq!(waiting.results[0]["status"], "succeeded");
        assert!(waiting.head.is_none() && waiting.paused.is_none());
        assert_eq!(waiting.items.len(), 1);
        assert_eq!(waiting.items[0]["state"], "waiting");
        assert_eq!(waiting.items[0]["itemId"], json!(next.item_id));
        assert_eq!(waiting.items[0]["submissionId"], json!(next.submission_id));
        let tick = {
            let slot = locked(&tree.slot);
            assert!(slot.flow_closing && slot.can_send_direct() && slot.flow_recovery.is_none());
            assert_eq!(slot.flushed[0], 1);
            Self::proof(slot.advance_on_cancel.as_ref(), &waiting)
        };
        Self {
            r,
            store,
            startup,
            tree,
            original,
            token: plan.intent.token,
            waiting,
            tick,
            dir,
        }
    }

    fn proof(hold: Option<&Recovery>, q: &Queue) -> Uuid {
        let (id, _) = hold
            .expect("missing deferred proof")
            .waiting_claim(q)
            .unwrap()
            .unwrap();
        id
    }

    fn session(&self) -> Session<'_> {
        self.store
            .session(self.tree.key.0, self.tree.key.1)
            .unwrap()
    }

    fn path(&self) -> PathBuf {
        self.dir
            .path()
            .join("data/sessions")
            .join(self.tree.key.0.to_string())
            .join("main/queue.json")
    }

    fn exit(&mut self) {
        self.tree.live();
        self.tree
            .leader
            .shutdown(std::net::Shutdown::Write)
            .unwrap();
        assert_eq!(
            self.tree.status(Status::Failed).failure,
            Some(Failure::Exited)
        );
        let slot = locked(&self.tree.slot);
        assert!(slot.flow_closing && slot.current.is_none() && slot.process.is_none());
        assert_eq!(
            Self::proof(slot.advance_on_cancel.as_ref(), &self.waiting),
            self.tick
        );
        assert_eq!(slot.state.outcome, Some(TurnOutcome::Succeeded));
        assert_eq!(slot.flushed[0], 1);
    }

    fn cancel(&self) {
        self.r
            .cancel_close(&self.store, self.tree.key.0, self.token)
            .unwrap();
        assert!(
            self.r
                .cancel_close(&self.store, self.tree.key.0, self.token)
                .is_err()
        );
        let slot = locked(&self.tree.slot);
        assert!(!slot.flow_closing && slot.advance_on_cancel.is_none());
    }

    fn retry(&self) -> State {
        let (id, area) = self.tree.key;
        self.r
            .retry(
                &self.store,
                &self.startup,
                id,
                area,
                self.original.generation,
            )
            .unwrap()
    }

    fn held(&self) {
        let slot = locked(&self.tree.slot);
        assert_eq!(slot.state.failure, Some(Failure::Exited));
        assert!(slot.state.recovery_pending && slot.current.is_none());
        assert_eq!(
            Self::proof(slot.flow_recovery.as_ref(), &self.waiting),
            self.tick
        );
        assert_eq!(slot.flushed[0], 1);
    }
}

#[tokio::test]
async fn z42_exit_then_cancel_retry_only_pauses() {
    let mut g = Prompt::start(launcher, true).await;
    let peer = (g.tree.key.0, Area::Parallel);
    let other = locked(&g.r.registry).slots[&peer].clone();
    let owner = locked(&other).state.execution.unwrap();
    let snapshot = |g: &Prompt| {
        g.store
            .session(peer.0, peer.1)
            .unwrap()
            .queue()
            .unwrap()
            .fingerprint()
            .unwrap()
    };
    let before = snapshot(&g);
    let session_id = locked(&g.tree.slot).process.as_ref().unwrap().session;
    g.exit();
    g.cancel();
    g.held();
    assert!(
        g.session().queue().unwrap().fingerprint().unwrap() == g.waiting.fingerprint().unwrap()
    );
    assert!(matches!(
        g.r.change_queue(
            &g.store,
            g.original,
            QueueAction::Pause {
                version: g.waiting.version
            }
        ),
        Err(Error::DurabilityUncertain)
    ));
    let pending = locked(&g.tree.slot).state.recovery_pending;
    let next = g.retry();
    assert!(next.generation > g.original.generation);
    let fresh = fifo::target(&g.r, &g.store, g.tree.key);
    let slot = locked(&g.r.registry).slots[&g.tree.key].clone();
    let log = profile(&g.store, g.tree.key).join("received.jsonl");
    let q = g.session().queue().unwrap();
    assert!(q.items == g.waiting.items && q.results == g.waiting.results);
    assert!(q.head.is_none() && !log.exists());
    assert_eq!(locked(&slot).flushed[0], 0);
    eprintln!(
        "Z42 pending={pending} rows={} version_delta={} pause={:?} successor_frames=0",
        q.items.len(),
        q.version - g.waiting.version,
        q.paused
    );
    assert_eq!(q.paused.as_deref(), Some("manual"));
    assert!(pending);
    assert_eq!(q.version, g.waiting.version + 1);
    let view = g
        .startup
        .view(&g.store, fresh.project_id, fresh.chat_area)
        .unwrap();
    assert!(!view.queue_pending && view.queue.paused.as_deref() == Some("manual"));
    assert!(view.queue.items[0].state == "waiting" && view.queue.items[0].execution_id.is_none());
    assert!(q.submissions == g.waiting.submissions);
    assert_eq!(g.retry().generation, fresh.generation);
    let submission = serde_json::from_value(q.items[0]["submissionId"].clone()).unwrap();
    let receipt =
        g.r.lookup_submission(&g.store, fresh, submission)
            .unwrap()
            .unwrap();
    assert!(receipt.execution.is_none() && receipt.generation == g.original.generation);
    // A late callback from the retired reader cannot authorize a new turn.
    locked(&g.tree.slot).receive(
        g.original.generation,
        Ok(json!({
            "type":"result", "session_id":session_id, "executionId":q.results[0]["executionId"],
            "uuid":Uuid::new_v4(), "is_error":false, "subtype":"success"
        })),
    );
    assert!(q.fingerprint().unwrap() == g.session().queue().unwrap().fingerprint().unwrap());
    assert!(locked(&slot).state.execution.is_none() && !log.exists());
    let resume = || QueueAction::Resume { version: q.version };
    assert!(g.r.change_queue(&g.store, g.original, resume()).is_err());
    g.r.change_queue(&g.store, fresh, resume()).unwrap();
    assert!(g.r.change_queue(&g.store, fresh, resume()).is_err());
    let done = fifo::saved(&g.store, fresh, |q| q.results.len() == 2);
    assert!(done.items.is_empty() && done.results[0] == g.waiting.results[0]);
    assert_eq!(done.results[1]["status"], "succeeded");
    assert_eq!(done.results[1]["itemId"], g.waiting.items[0]["itemId"]);
    assert_ne!(done.results[1]["executionId"], json!(g.tick));
    let input = fs::read_to_string(log).unwrap();
    assert_eq!(input.lines().count(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&input).unwrap()["executionId"],
        done.results[1]["executionId"]
    );
    assert_eq!(locked(&slot).flushed[0], 1);
    let admitted = locked(&slot).state.execution.unwrap();
    assert_eq!(json!(admitted.execution_id), done.results[1]["executionId"]);
    assert_eq!(admitted.generation, fresh.generation);
    assert!(before == snapshot(&g));
    assert_eq!(locked(&other).state.execution, Some(owner));
    assert_eq!(locked(&other).flushed, [1, 1, 0]);
    assert_eq!(
        g.r.stop_execution(owner).await,
        Some(TurnOutcome::Succeeded)
    );
    assert_eq!(locked(&other).flushed[0], 1);
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z42_context_change_blocks_cancel_and_retry() {
    for exited in [false, true] {
        let mut g = Prompt::open().await;
        if exited {
            g.exit();
        }
        let original = fs::read(g.path()).unwrap();
        let mut context = g.session().context().unwrap();
        context.generation += 1;
        g.session().save_context(&context).unwrap();
        g.cancel();
        assert!(
            original == fs::read(g.path()).unwrap(),
            "context changed before cancel"
        );
        assert_eq!(g.retry().generation, g.original.generation);
        assert!(
            original == fs::read(g.path()).unwrap(),
            "context changed before retry"
        );
        {
            let slot = locked(&g.tree.slot);
            assert!(slot.state.recovery_pending && slot.state.failure.is_some());
            assert_eq!(
                Prompt::proof(slot.flow_recovery.as_ref(), &g.waiting),
                g.tick
            );
            assert_eq!(slot.flushed[0], 1);
        }
        assert!(g.r.shutdown());
    }
}

#[tokio::test]
async fn z42_cancel_claim_barrier_takes_priority() {
    let g = Prompt::open().await;
    inject("main/queue.json", Fault::Directory, || g.cancel());
    assert!(g.session().queue_pending().unwrap());
    assert!(matches!(
        locked(&g.tree.slot).flow_recovery,
        Some(Recovery::Claim(_))
    ));
    let claimed = g.session().queue().unwrap();
    assert_eq!(claimed.items[0]["executionId"], json!(g.tick));
    assert_eq!(claimed.items[0]["phase"], "claimed");
    assert_eq!(locked(&g.tree.slot).flushed[0], 1);
    assert!(g.retry().generation > g.original.generation);
    let held = g.session().queue().unwrap();
    assert!(!g.session().queue_pending().unwrap());
    assert_eq!(held.version, claimed.version + 1);
    assert_eq!(held.items[0]["state"], "unknown");
    assert_eq!(held.items[0]["executionId"], json!(g.tick));
    assert!(held.results == g.waiting.results);
    assert_eq!(held.paused.as_deref(), Some("unknown"));
    let fresh = fifo::target(&g.r, &g.store, g.tree.key);
    assert!(
        g.r.change_queue(
            &g.store,
            fresh,
            QueueAction::Resume {
                version: held.version
            }
        )
        .is_err()
    );
    assert!(
        !profile(&g.store, g.tree.key)
            .join("received.jsonl")
            .exists()
    );
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z42_healthy_cancel_spends_only_the_deferred_tick() {
    let g = Prompt::open().await;
    assert!(
        g.r.cancel_close(&g.store, g.tree.key.0, Uuid::new_v4())
            .is_err()
    );
    assert_eq!(
        Prompt::proof(locked(&g.tree.slot).advance_on_cancel.as_ref(), &g.waiting),
        g.tick
    );
    g.cancel();
    let done = fifo::saved(&g.store, g.original, |q| q.results.len() == 2);
    assert!(done.items.is_empty() && done.results[0] == g.waiting.results[0]);
    assert_eq!(done.results[1]["executionId"], json!(g.tick));
    assert_eq!(done.results[1]["status"], "succeeded");
    assert_eq!(g.retry().generation, g.original.generation);
    assert_eq!(locked(&g.tree.slot).flushed[0], 2);
    assert!(locked(&g.tree.slot).flow_recovery.is_none());
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z42_confirm_is_not_cancel_or_resume() {
    let mut g = Prompt::open().await;
    let id = g.tree.key.0;
    let closed =
        g.r.finish_close(&g.store, &mut g.startup, id, g.token)
            .unwrap();
    assert_eq!(closed.state, ProjectState::Closed);
    assert!(g.r.states().is_empty());
    assert_eq!(locked(&g.tree.slot).flushed[0], 1);
    assert!(g.r.cancel_close(&g.store, id, g.token).is_err());
    assert!(
        g.session().queue().unwrap().fingerprint().unwrap() == g.waiting.fingerprint().unwrap()
    );
    g.r.project_action(
        &g.store,
        &mut g.startup,
        id,
        ProjectState::Closed,
        ProjectAction::Reopen,
    )
    .unwrap();
    let fresh = fifo::target(&g.r, &g.store, g.tree.key);
    assert_ne!(fresh.generation, g.original.generation);
    let q = g.session().queue().unwrap();
    assert_eq!(q.paused.as_deref(), Some("restarted"));
    assert!(q.items == g.waiting.items && q.results == g.waiting.results);
    assert!(
        !profile(&g.store, g.tree.key)
            .join("received.jsonl")
            .exists()
    );
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z42_no_tick_never_promotes_a_waiting_row() {
    for paused in [true, false] {
        let (_dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(launcher, START.as_secs());
        let tree = Tree::start(&r, &store, &startup, key);
        let t = fifo::target(&r, &store, key);
        let session = store.session(key.0, key.1).unwrap();
        let version = session.queue().unwrap().version;
        r.change_queue(&store, t, QueueAction::Pause { version })
            .unwrap();
        assert!(
            r.submit_text(&store, fifo::input(&store, t, "C"))
                .unwrap()
                .execution
                .is_none()
        );
        let mut q = session.queue().unwrap();
        assert_eq!(q.paused.as_deref(), Some("manual"));
        if !paused {
            // Synthetic orphan: no terminal, no timer, no saved scheduler tick.
            q.paused = None;
            q.version += 1;
            session.save_queue(&q).unwrap();
        }
        let before = session.queue().unwrap().fingerprint().unwrap();
        let token = r
            .begin_close(&store, key.0, CloseKind::Close)
            .unwrap()
            .intent
            .token;
        assert!(locked(&tree.slot).advance_on_cancel.is_none());
        tree.leader.shutdown(std::net::Shutdown::Write).unwrap();
        tree.status(Status::Failed);
        r.cancel_close(&store, key.0, token).unwrap();
        assert!(locked(&tree.slot).flow_recovery.is_none());
        assert!(
            r.retry(&store, &startup, key.0, key.1, t.generation)
                .unwrap()
                .generation
                > t.generation
        );
        ready(&r, key);
        assert!(before == session.queue().unwrap().fingerprint().unwrap());
        assert_eq!(locked(&tree.slot).flushed[0], 0);
        assert!(!profile(&store, key).join("received.jsonl").exists());
        assert!(r.shutdown());
    }
}

#[tokio::test]
async fn z42_pause_witness_is_not_a_second_pause() {
    let mut g = Prompt::open().await;
    g.exit();
    g.cancel();
    let old = g.original.generation;
    let path = g.path();
    let before = fs::read(&path).unwrap();
    inject("main/queue.json", Fault::Replace, || {
        assert_eq!(g.retry().generation, old)
    });
    g.held();
    assert!(before == fs::read(&path).unwrap() && !g.session().queue_pending().unwrap());
    inject("main/queue.json", Fault::QueueSyncTwice, || {
        assert_eq!(g.retry().generation, old)
    });
    let after = g.session().queue().unwrap();
    let proof = after.fingerprint().unwrap();
    let paused = || matches!(&locked(&g.tree.slot).flow_recovery, Some(Recovery::Pause(digest)) if digest == &proof);
    assert!(paused() && g.session().queue_pending().unwrap());
    assert_eq!(after.paused.as_deref(), Some("manual"));
    assert_eq!(after.version, g.waiting.version + 1);
    assert!(after.results == g.waiting.results && after.items == g.waiting.items);
    let view = g
        .startup
        .view(&g.store, g.tree.key.0, g.tree.key.1)
        .unwrap();
    assert!(view.queue_pending && view.queue.paused.is_none());
    assert_eq!(view.queue.version, g.waiting.version);
    let actual = fs::read(&path).unwrap();
    let mut conflict = after.clone();
    conflict.paused = Some("restarted".into());
    let changed = serde_json::to_vec(&conflict).unwrap();
    fs::write(&path, &changed).unwrap();
    assert_eq!(g.retry().generation, old);
    assert!(
        paused() && fs::read(&path).unwrap() == changed && g.session().queue_pending().unwrap()
    );
    fs::write(&path, &actual).unwrap();
    inject("main", Fault::Directory, || {
        assert_eq!(g.retry().generation, old)
    });
    assert!(paused() && g.session().queue_pending().unwrap());
    assert!(g.retry().generation > old);
    ready(&g.r, g.tree.key);
    assert!(!g.session().queue_pending().unwrap() && fs::read(path).unwrap() == actual);
    assert_eq!(locked(&g.tree.slot).flushed[0], 1);
    assert!(
        !profile(&g.store, g.tree.key)
            .join("received.jsonl")
            .exists()
    );
    assert!(g.r.shutdown());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn z42_cancel_while_draining_keeps_the_tick_until_retry() {
    let mut g = Prompt::start(separate_holder, false).await;
    g.tree.leader.shutdown(std::net::Shutdown::Write).unwrap();
    let deadline = Instant::now() + START;
    while !locked(&g.tree.slot).draining() {
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    g.cancel();
    {
        let slot = locked(&g.tree.slot);
        assert!(slot.draining() && slot.state.failure.is_none() && slot.state.recovery_pending);
        assert_eq!(
            Prompt::proof(slot.flow_recovery.as_ref(), &g.waiting),
            g.tick
        );
    }
    ping(&mut g.tree.holder);
    g.tree.status(Status::Failed);
    g.held();
    g.tree.holder.shutdown(std::net::Shutdown::Write).unwrap();
    g.tree.gone(Instant::now(), RETIRE);
    assert!(g.retry().generation > g.original.generation);
    ready(&g.r, g.tree.key);
    assert_eq!(
        g.session().queue().unwrap().paused.as_deref(),
        Some("manual")
    );
    assert!(
        !profile(&g.store, g.tree.key)
            .join("received.jsonl")
            .exists()
    );
    assert!(g.r.shutdown());
}

#[tokio::test]
async fn z42_same_version_change_cannot_replace_the_original_tick() {
    let mut g = Prompt::open().await;
    g.exit();
    let path = g.path();
    let original = fs::read(&path).unwrap();
    for field in ["receipt", "head", "revision", "identity", "pause", "report"] {
        let mut q = g.waiting.clone();
        match field {
            "receipt" => q.submissions.last_mut().unwrap()["draftRevision"] = json!(71),
            "head" => q.head = Some(Uuid::new_v4()),
            "revision" => q.items[0]["revision"] = json!(77),
            "identity" => q.items[0]["itemId"] = json!(Uuid::new_v4()),
            "pause" => q.paused = Some("manual".into()),
            "report" => q.pending_reports.push(json!({"format":0})),
            _ => unreachable!(),
        }
        let changed = serde_json::to_vec(&q).unwrap();
        fs::write(&path, &changed).unwrap();
        if field == "receipt" {
            g.cancel();
        }
        assert_eq!(
            g.retry().generation,
            g.original.generation,
            "accepted {field}"
        );
        assert!(fs::read(&path).unwrap() == changed);
        g.held();
    }
    fs::write(path, original).unwrap();
    assert!(g.retry().generation > g.original.generation);
    assert_eq!(
        g.session().queue().unwrap().paused.as_deref(),
        Some("manual")
    );
    assert!(g.r.shutdown());
}
