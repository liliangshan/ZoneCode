//! One live, synthetic completion. No image provider, regeneration or production profile.
use super::*;
use crate::storage::{
    Error, Session,
    tests::{Fault, failing, inject},
};
use std::sync::mpsc;

#[cfg(any(target_os = "macos", windows))]
mod handoff;

const QUEUE: &str = "main/queue.json";

struct Delivery {
    r: Runtimes,
    store: Store,
    startup: Startup,
    key: Key,
    t: QueueTarget,
    event: images::Completion,
    dir: tempfile::TempDir,
}

impl Delivery {
    fn new() -> Self {
        Self::start(fixture)
    }
    fn start(launcher: Launcher) -> Self {
        let (dir, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(launcher, 8);
        r.open(&store, &startup, key.0);
        let t = fifo::target(&r, &store, key);
        let event = failed_completion(images::Scope::current(&store, key.0, key.1).unwrap());
        Self {
            r,
            store,
            startup,
            key,
            t,
            event,
            dir,
        }
    }
    fn slot(&self) -> Arc<Mutex<Instance>> {
        locked(&self.r.registry).slots[&self.key].clone()
    }
    fn session(&self) -> Session<'_> {
        self.store.session(self.key.0, self.key.1).unwrap()
    }
    fn q(&self) -> Queue {
        self.session().queue().unwrap()
    }
    fn path(&self) -> PathBuf {
        self.dir
            .path()
            .join("data/sessions")
            .join(self.key.0.to_string())
            .join(QUEUE)
    }
    fn retry(&self) -> State {
        self.r
            .retry(
                &self.store,
                &self.startup,
                self.key.0,
                self.key.1,
                self.t.generation,
            )
            .unwrap()
    }
    fn deliver(&self) -> crate::storage::Result<bool> {
        self.r.deliver_image(&self.store, &self.event)
    }
    fn counts(&self, frames: usize, bubbles: usize) {
        let log = profile(&self.store, self.key).join("received.jsonl");
        let received = if log.exists() {
            fs::read_to_string(log).unwrap().lines().count()
        } else {
            0
        };
        let history = self.store.history(self.key.0, self.key.1).unwrap();
        assert_eq!(received, frames);
        assert_eq!(
            history
                .iter()
                .filter(|m| m.id == self.event.result.message_id())
                .count(),
            bubbles
        );
        assert_eq!(
            history.iter().filter(|m| m.image_result.is_some()).count(),
            bubbles
        );
    }
    fn held(&self, witness: bool) {
        assert_eq!(self.session().queue_pending().unwrap(), witness);
        let slot = self.slot();
        let area = locked(&slot);
        assert_eq!(area.state.generation, self.t.generation);
        assert_eq!(area.state.failure, Some(Failure::Preparation));
        assert!(area.state.recovery_pending && !area.state.execution_ready);
        assert!(area.pending_queue.is_none() && area.current.is_none() && area.driver.is_none());
        assert!(matches!(
            area.flow_recovery,
            Some(flow_delay::Recovery::Claim(_))
        ));
        assert_eq!(area.flushed[0], 0);
    }
    fn conflict(&self) {
        let path = self.path();
        let prior = fs::read(&path).unwrap();
        let witness = self.session().queue_pending().unwrap();
        for field in ["image", "index", "report", "revision", "owner"] {
            let mut q = self.q();
            match field {
                "image" => q.items[0]["imageTaskId"] = json!(Uuid::new_v4()),
                "index" => q.submissions[0]["imageTaskId"] = json!(Uuid::new_v4()),
                "report" => q.pending_reports.push(json!({"format":0})),
                "revision" => q.items[0]["claimedRevision"] = json!(42),
                _ => q.submissions[0]["execution"]["generation"] = json!(77),
            }
            let changed = serde_json::to_vec(&q).unwrap();
            fs::write(&path, &changed).unwrap();
            assert!(self.retry().recovery_pending);
            self.held(witness);
            assert!(changed == fs::read(&path).unwrap());
            fs::write(&path, &prior).unwrap();
        }
    }
    fn recover(&self, version: u64, bubbles: usize) {
        let next = self.retry();
        assert_ne!(next.generation, self.t.generation);
        assert_eq!(ready(&self.r, self.key).generation, next.generation);
        assert!(!self.session().queue_pending().unwrap());
        let q = self.q();
        assert_eq!(q.version, version);
        assert_eq!(q.paused.as_deref(), Some("unknown"));
        assert_eq!(q.items[0]["state"], "unknown");
        assert_eq!(q.items[0]["revision"], 2);
        assert_eq!(q.items[0]["imageTaskId"], json!(self.event.result.task_id));
        assert!(q.results.is_empty() && q.submissions.len() == 1);
        assert_eq!(self.retry().generation, next.generation);
        assert!(self.deliver().unwrap());
        assert!(q.fingerprint().unwrap() == self.q().fingerprint().unwrap());
        self.counts(0, bubbles);
    }
}

#[test]
fn z38_claim_and_settlement_online() {
    let d = Delivery::new();
    let v = d.q().version;
    let peer = (d.key.0, Area::Parallel);
    let other = fifo::target(&d.r, &d.store, peer);
    let view = || d.startup.view(&d.store, d.key.0, d.key.1).unwrap();
    assert_eq!(
        failing(QUEUE, Fault::Directory, || d.deliver()),
        Error::DurabilityUncertain
    );
    let claim = d.q();
    assert_eq!(claim.version, v + 1);
    assert_eq!(claim.items[0]["state"], "dispatching");
    d.held(true);
    let baseline = view();
    assert!(baseline.queue_pending && baseline.queue.items.is_empty());
    assert_eq!(baseline.queue.version, v);
    d.counts(0, 0);
    d.r.submit_text(&d.store, input(&d.store, other, "complete"))
        .unwrap();
    fifo::saved(&d.store, other, |q| q.results.len() == 1);
    d.conflict();
    inject("main", Fault::Directory, || {
        assert!(d.retry().recovery_pending)
    });
    d.held(true);
    inject(QUEUE, Fault::Replace, || {
        assert!(d.retry().recovery_pending)
    });
    d.held(false);
    assert!(d.q().fingerprint().unwrap() == claim.fingerprint().unwrap());
    d.conflict();
    inject(QUEUE, Fault::QueueSyncTwice, || {
        assert!(d.retry().recovery_pending)
    });
    d.held(true);
    assert!(view().queue_pending && view().queue.version == v + 1);
    let held = d.q();
    assert_eq!(held.version, v + 2);
    assert_eq!(held.items[0]["state"], "unknown");
    assert!(
        held.submissions == claim.submissions
            && held.items[0]["executionId"] == claim.items[0]["executionId"]
    );
    d.conflict();
    d.recover(v + 2, 0);
    assert!(held.fingerprint().unwrap() == d.q().fingerprint().unwrap());
    let t = fifo::target(&d.r, &d.store, d.key);
    d.r.change_queue(
        &d.store,
        t,
        QueueAction::Review {
            version: held.version,
            execution_id: serde_json::from_value(held.items[0]["executionId"].clone()).unwrap(),
            keep_paused: false,
        },
    )
    .unwrap();
    assert!(d.q().items.is_empty() && d.deliver().unwrap());
    d.counts(0, 0);
    d.r.submit_text(&d.store, input(&d.store, t, "complete"))
        .unwrap();
    fifo::saved(&d.store, t, |q| q.results.len() == 2);
    d.counts(1, 0);
    assert_eq!(ready(&d.r, peer).generation, other.generation);
    assert_eq!(
        fs::read_to_string(profile(&d.store, peer).join("received.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}

#[test]
fn z38_rejected_channel_preserves_original_claim() {
    for (fault, published) in [
        (Fault::ReplaceAfterSave, false),
        (Fault::QueueSyncTwiceAfterSave, true),
    ] {
        let d = Delivery::new();
        let v = d.q().version;
        // Keep the real worker alive, but make try_send see a disconnected receiver.
        let slot = d.slot();
        let sender = std::mem::replace(
            &mut locked(&slot).process.as_mut().unwrap().input,
            mpsc::sync_channel(1).0,
        );
        assert_eq!(
            failing(QUEUE, fault, || d.deliver()),
            Error::DurabilityUncertain
        );
        drop(sender);
        d.held(published);
        assert_eq!(d.q().version, v + 1 + u64::from(published));
        d.counts(0, 1);
        d.conflict();
        d.recover(v + 2, 1);
    }
}

#[test]
fn z38_rejected_preimage_does_not_publish() {
    let d = Delivery::new();
    let path = d.path();
    let original = fs::read(&path).unwrap();
    assert_eq!(failing(QUEUE, Fault::Replace, || d.deliver()), Error::Io);
    assert!(original == fs::read(&path).unwrap());
    let stale = d.q();
    let mut other = stale.clone();
    other.paused = Some("manual".into());
    let bytes = serde_json::to_vec(&other).unwrap();
    fs::write(&path, &bytes).unwrap();
    let slot = d.slot();
    assert_eq!(
        locked(&slot).dispatch_image(&d.store, stale, &d.event),
        Err(Error::StaleRevision)
    );
    assert!(bytes == fs::read(&path).unwrap());
    assert!(locked(&slot).flow_recovery.is_none());
    assert!(!d.session().queue_pending().unwrap() && !d.retry().recovery_pending);
    assert_eq!(d.q().submissions.len(), 0);
    d.counts(0, 0);
}

#[test]
fn z38_history_failure_and_failed_rollback() {
    let d = Delivery::new();
    let v = d.q().version;
    assert_eq!(
        failing("main/messages.jsonl", Fault::FullThenQueueReplace, || d
            .deliver()),
        Error::DurabilityUncertain
    );
    d.held(false);
    assert_eq!(d.q().version, v + 1);
    d.counts(0, 0);
    d.conflict();
    d.recover(v + 2, 0);
}

#[test]
fn z38_in_place_settlement_sync_still_reports_failure() {
    let d = Delivery::new();
    let v = d.q().version;
    let slot = d.slot();
    let (tx, rx) = mpsc::sync_channel(1);
    tx.try_send((Value::Null, None)).unwrap();
    let sender = std::mem::replace(&mut locked(&slot).process.as_mut().unwrap().input, tx);
    assert_eq!(
        failing(QUEUE, Fault::DirectoryAfterSave, || d.deliver()),
        Error::DurabilityUncertain
    );
    locked(&slot).process.as_mut().unwrap().input = sender;
    assert!(rx.try_recv().unwrap().0.is_null() && rx.try_recv().is_err());
    assert_eq!(d.q().version, v + 2);
    assert_eq!(d.q().items[0]["state"], "unknown");
    assert!(!d.session().queue_pending().unwrap());
    assert!(!d.retry().recovery_pending && d.deliver().unwrap());
    assert_eq!(d.q().version, v + 2);
    d.counts(0, 1);
}

fn unconfirmed(settle: bool) -> Delivery {
    let d = Delivery::new();
    let v = d.q().version;
    assert_eq!(
        failing(QUEUE, Fault::Directory, || d.deliver()),
        Error::DurabilityUncertain
    );
    if settle {
        inject(QUEUE, Fault::QueueSyncTwice, || {
            assert!(d.retry().recovery_pending)
        });
    }
    d.held(true);
    assert_eq!(d.q().version, v + 1 + u64::from(settle));
    d
}

#[test]
fn z38_context_change_cannot_authorize_recovery() {
    for settle in [false, true] {
        let d = unconfirmed(settle);
        let prior = fs::read(d.path()).unwrap();
        let mut context = d.session().context().unwrap();
        context.generation += 1;
        d.session().save_context(&context).unwrap();
        let state = d.retry();
        assert!(prior == fs::read(d.path()).unwrap());
        assert!(state.recovery_pending);
        d.held(true);
        d.counts(0, 0);
    }
}

#[test]
fn z38_lost_witness_blocks_both_stages() {
    for settle in [false, true] {
        let d = unconfirmed(settle);
        let prior = fs::read(d.path()).unwrap();
        d.session().confirm_queue(&d.q()).unwrap();
        assert!(d.retry().recovery_pending);
        d.held(false);
        assert!(prior == fs::read(d.path()).unwrap());
        d.counts(0, 0);
    }
}

#[test]
fn z38_cold_reopen_never_replays() {
    for settle in [false, true] {
        let mut d = unconfirmed(settle);
        let before = d.q();
        d.r.shutdown();
        drop((d.r, d.startup, d.store));
        let until = Instant::now() + Duration::from_secs(3);
        d.store = loop {
            match Store::open(&d.dir.path().join("data")) {
                Err(Error::InUse) if Instant::now() < until => thread::yield_now(),
                other => break other.unwrap(),
            }
        };
        d.startup = d.store.recover_open().unwrap();
        d.r = controlled(fixture, 8);
        d.r.open(&d.store, &d.startup, d.key.0);
        ready(&d.r, d.key);
        assert!(d.deliver().unwrap());
        let q = d.q();
        assert_eq!(q.items[0]["state"], "unknown");
        assert!(q.items[0]["executionId"] == before.items[0]["executionId"]);
        assert_eq!(q.version, before.version + u64::from(!settle));
        assert!(q.results.is_empty() && q.submissions.len() == 1);
        d.counts(0, 0);
    }
}

#[test]
fn z38_accepted_once_even_with_early_and_late_results() {
    let d = Delivery::new();
    let slot = d.slot();
    let (open, gate) = mpsc::channel();
    locked(&slot).write_gate = Some(gate);
    assert!(d.deliver().unwrap());
    let until = Instant::now() + Duration::from_secs(4);
    let late = loop {
        let area = locked(&slot);
        // The reader can park a result before the writer records its flush.
        if let Some(result) = &area.early_result
            && area.write_gate.is_none()
        {
            assert!(area.flow_recovery.is_none() && area.writing.is_some());
            assert_eq!(area.flushed[0], 1);
            break result.clone();
        }
        assert!(Instant::now() < until);
        drop(area);
        thread::yield_now();
    };
    assert_eq!(d.q().items[0]["phase"], "claimed");
    d.counts(1, 1);
    open.send(()).unwrap();
    let saved = fifo::saved(&d.store, d.t, |q| q.results.len() == 1);
    assert_eq!(
        wait(&d.r, d.key, Status::Idle).outcome,
        Some(TurnOutcome::Succeeded)
    );
    locked(&slot).receive(d.t.generation, Ok(late));
    assert_eq!(d.retry().generation, d.t.generation);
    assert!(d.deliver().unwrap());
    assert!(saved.fingerprint().unwrap() == d.q().fingerprint().unwrap());
    assert_eq!(locked(&slot).flushed[0], 1);
    d.counts(1, 1);
}

#[cfg(unix)]
#[test]
fn z38_accepted_then_broken_stdin_uses_live_owner() {
    // Close only this child's read end before acknowledging initialize. Keep stdout
    // alive so the original writer, not EOF or shutdown, observes the failure.
    fn broken(plan: &Launch<'_>) -> Result<Command, Failure> {
        if plan.key.1 != Area::Main {
            return fixture(plan);
        }
        let mut cmd = Command::new("node");
        cmd.env_remove("NODE_OPTIONS").arg("-e").arg(r#"
            const fs = require('node:fs'), buf = Buffer.alloc(4096);
            let line = '';
            while (!line.includes('\n')) {
                const n = fs.readSync(0, buf, 0, buf.length, null);
                if (!n) process.exit(1);
                line += buf.toString('utf8', 0, n);
            }
            fs.closeSync(0);
            console.log(JSON.stringify({type:'control_response',response:{request_id:JSON.parse(line).request_id,
                subtype:'success',response:{pid:process.pid}}}));
            setTimeout(() => process.exit(2), 15000);
        "#);
        Ok(cmd)
    }
    let d = Delivery::start(broken);
    let v = d.q().version;
    assert!(d.deliver().unwrap());
    let state = wait(&d.r, d.key, Status::Failed);
    assert_eq!(state.failure, Some(Failure::Exited));
    assert_eq!(state.outcome, Some(TurnOutcome::Unknown));
    let id = state.execution.unwrap().execution_id;
    let slot = d.slot();
    assert!(locked(&slot).flow_recovery.is_none());
    assert_eq!(locked(&slot).flushed[0], 0);
    let q = d.q();
    assert_eq!(q.version, v + 2);
    assert_eq!(q.items[0]["state"], "unknown");
    assert!(q.items[0]["executionId"] == json!(id));
    assert_eq!(d.retry().generation, d.t.generation);
    d.r.change_queue(
        &d.store,
        d.t,
        QueueAction::Review {
            version: q.version,
            execution_id: id,
            keep_paused: false,
        },
    )
    .unwrap();
    assert_ne!(d.retry().generation, d.t.generation);
    ready(&d.r, d.key);
    assert!(d.deliver().unwrap());
    assert_eq!(d.q().results.len(), 1);
    d.counts(0, 1);
}

#[test]
fn z38_history_or_read_failure_consumes_event() {
    for (file, fault, bubbles) in [
        ("messages.jsonl", Fault::Full, 0),
        (QUEUE, Fault::ReadAfterSave, 1),
    ] {
        let d = Delivery::new();
        let v = d.q().version;
        assert_eq!(
            failing(file, fault, || d.deliver()),
            Error::DurabilityUncertain
        );
        assert_eq!(d.q().version, v + 2);
        assert_eq!(d.q().items[0]["state"], "unknown");
        let state = d.retry();
        assert_eq!(state.generation, d.t.generation);
        assert_eq!(state.outcome, Some(TurnOutcome::Unknown));
        assert!(!state.recovery_pending && !d.session().queue_pending().unwrap());
        assert!(d.deliver().unwrap());
        d.counts(0, bubbles);
    }
}
