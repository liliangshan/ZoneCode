//! The owner transport takes frames from this stream alongside incoming requests. A report is
//! metadata only. Its disk record, not the lifetime of the process or socket, controls replay.
use super::*;
use crate::storage::reports::{Report, public_queue};

/// Allow other completions through while waiting for an ACK. A missing ACK is retried with the
/// same execution ID and occurrence time; a new connection starts with an empty flight ledger.
const RETRY: Duration = Duration::from_secs(5);

/// No missing or unexpected field may be treated as successful delivery. This shape deliberately
/// excludes legacy run.saved, which cannot prove the queue, item, outcome or connection epoch.
#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Saved {
    #[serde(rename = "type")]
    kind: String,
    computer_id: String,
    workspace_path: String,
    chat_area: Area,
    conversation_id: String,
    target: String,
    target_version: u64,
    epoch: String,
    queue_id: String,
    item_id: String,
    run_id: String,
    status: String,
}

/// A confirmed transport lane is independent of the currently focused chat and of desktop
/// resume probes. Replacing the original registration drops in-flight evidence, never disk data.
struct Lane {
    target: QueueTarget,
    sent: Instant,
    flight: HashMap<Uuid, (Report, Instant)>,
}

/// At most two area lanes share the same transport. Alternate on each write to avoid starvation.
#[derive(Default)]
pub(super) struct Deliveries {
    lanes: HashMap<Area, Lane>,
    parallel_first: bool,
}

impl Deliveries {
    /// Keep exact ACK correlation through regular heartbeats but never through a slot replacement.
    pub(super) fn register(&mut self, target: QueueTarget, sent: Instant) {
        if let Some(lane) = self.lanes.get_mut(&target.chat_area)
            && lane.target.queue_id == target.queue_id
            && lane.target.generation == target.generation
            && lane.sent.elapsed() < FRESH
        {
            lane.sent = sent;
            return;
        }
        self.lanes.insert(
            target.chat_area,
            Lane {
                target,
                sent,
                flight: HashMap::new(),
            },
        );
    }

    /// A disabled or non-negotiated area loses its permission to publish and accept receipts.
    pub(super) fn remove(&mut self, area: Area) {
        self.lanes.remove(&area);
    }
}

impl Saved {
    /// Rebuild the public route from the checked pin only after matching the saved scope digest.
    /// No login, prompt, attachment, reply body, machine proof or native queue UUID is serialized.
    fn expected(pin: &Pin, epoch: &str, report: &Report) -> Self {
        let binding = pin.binding(report.chat_area);
        Self {
            kind: "queue.saved".into(),
            computer_id: pin.computer.clone(),
            workspace_path: pin.path.clone(),
            chat_area: report.chat_area,
            conversation_id: binding.conversation,
            target: binding.target,
            target_version: binding.version,
            epoch: epoch.into(),
            queue_id: public_queue(&report.shared_scope, report.queue_id),
            item_id: report.item_id.to_string(),
            run_id: report.execution_id.to_string(),
            status: report.status.clone(),
        }
    }

    /// Emit only queue.ended. The existing controller uses runId as the legacy run.ended alias.
    fn ended(&self, occurred_at: u64) -> Value {
        json!({"type":"queue.ended", "computerId":self.computer_id,
            "workspacePath":self.workspace_path, "chatArea":self.chat_area,
            "conversationId":self.conversation_id, "target":self.target,
            "targetVersion":self.target_version, "epoch":self.epoch, "queueId":self.queue_id,
            "itemId":self.item_id, "runId":self.run_id, "status":self.status,
            "occurredAt":occurred_at})
    }
}

impl Registration {
    /// Reject stale sockets and changes to the original machine, service, account or grant before
    /// reading delivery metadata or consuming an ACK. Registration remains disabled in production.
    fn report_epoch(
        &self,
        socket: Uuid,
        office: &Office,
        state: &Session,
        store: &Store,
    ) -> Result<&str> {
        if office.disabled || !self.checked || self.socket != Some(socket) {
            return Err(Issue::Disabled);
        }
        if Pin::read(store, state, self.pin.project)? != self.pin {
            return Err(Issue::Stale);
        }
        Ok(&self.hello.as_ref().ok_or(Issue::Stale)?.epoch)
    }

    /// Select one frame in the original per-area commit order. A pending earlier ACK does not delay
    /// a new completion. Any retry must use exactly the bytes' original execution and result.
    fn take_report(
        &mut self,
        epoch: &str,
        state: &Session,
        store: &Store,
        r: &Runtimes,
    ) -> Result<(Option<Value>, Option<Instant>)> {
        let mut retry: Option<Instant> = None;
        let mut areas = [Area::Main, Area::Parallel];
        if self.clients.deliveries.parallel_first {
            areas.reverse();
        }
        for area in areas {
            let Some(lane) = self.clients.deliveries.lanes.get(&area) else {
                continue;
            };
            if lane.sent.elapsed() >= FRESH {
                continue;
            }
            let target = lane.target;
            let lease = self.lease(state, target, lane.sent)?;
            let reports = r
                .queued_reports(store, target, &lease)
                .map_err(|_| Issue::Stale)?;
            let lane = self
                .clients
                .deliveries
                .lanes
                .get_mut(&area)
                .ok_or(Issue::Stale)?;
            for report in reports {
                if let Some((sent, due)) = lane.flight.get(&report.execution_id) {
                    if sent != &report {
                        return Err(Issue::Conflict);
                    }
                    if *due > Instant::now() {
                        retry = Some(retry.map_or(*due, |prior| prior.min(*due)));
                        continue;
                    }
                }
                if !lease.live() {
                    return Err(Issue::Expired);
                }
                let frame = Saved::expected(&self.pin, epoch, &report).ended(report.occurred_at);
                lane.flight
                    .insert(report.execution_id, (report, Instant::now() + RETRY));
                self.clients.deliveries.parallel_first = area == Area::Main;
                return Ok((Some(frame), None));
            }
        }
        Ok((None, retry))
    }

    /// Outgoing branch of the owner's socket loop, cancellation-safe when selected alongside input.
    /// Subscribe before scanning to close the read/sleep race. Never wait with a queue or session lock.
    /// The caller writes each returned frame to this socket, invalidating it on transport failure.
    pub async fn next_report(
        &mut self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
    ) -> Result<Value> {
        let mut changes = store.report_changes();
        loop {
            let (frame, retry) = {
                let state = office.session.lock().await;
                let epoch = self.report_epoch(socket, office, &state, store)?.to_owned();
                self.take_report(&epoch, &state, store, r)?
            };
            if let Some(frame) = frame {
                return Ok(frame);
            }
            match retry {
                Some(due) => {
                    if let Ok(result) = tokio::time::timeout_at(due.into(), changes.changed()).await
                    {
                        result.map_err(|_| Issue::Offline)?;
                    }
                }
                None => changes.changed().await.map_err(|_| Issue::Offline)?,
            }
        }
    }

    /// Only an outstanding original event on this socket may be acknowledged. Keep the flight
    /// until the separate outbox-only disk write succeeds, even if a later run is already active.
    pub(super) async fn accept_saved(
        &mut self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        ack: Saved,
    ) -> Result<()> {
        let state = office.session.lock().await;
        let epoch = self.report_epoch(socket, office, &state, store)?;
        let lane = self
            .clients
            .deliveries
            .lanes
            .get(&ack.chat_area)
            .ok_or(Issue::Stale)?;
        let run = Uuid::parse_str(&ack.run_id).map_err(|_| Issue::Invalid)?;
        let (report, _) = lane.flight.get(&run).ok_or(Issue::Stale)?;
        let lease = self.lease(&state, lane.target, lane.sent)?;
        if lease.scope != report.shared_scope || ack != Saved::expected(&self.pin, epoch, report) {
            return Err(Issue::Stale);
        }
        r.save_report_ack(store, lane.target, &lease, report)
            .map_err(|_| Issue::Unconfirmed)?;
        self.clients
            .deliveries
            .lanes
            .get_mut(&ack.chat_area)
            .ok_or(Issue::Stale)?
            .flight
            .remove(&run);
        Ok(())
    }
}
