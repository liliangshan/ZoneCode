//! The connection takes results from here one by one. A report is metadata only. Its record on the disk decides whether it is
//! still missing, not the lifetime of the process or the socket. When it may be sent, and how often, is not decided here.
use super::*;
use crate::remote::protocol::{Saved, SavedResult};
use crate::storage::reports::{Report, public_queue};
use tokio::time::{Instant, timeout_at};

/// A confirmed transport lane is independent of the currently focused chat and of desktop
/// resume probes. Replacing the original registration drops the evidence of what was sent, never disk data.
struct Lane {
    target: QueueTarget,
    until: Until,
    /// What was sent through this opening. Only the receipt for exactly one of these counts, however late it is.
    sent: HashMap<Uuid, Report>,
}

/// At most two area lanes share the same transport. Alternate on each write to avoid starvation.
#[derive(Default)]
pub(super) struct Deliveries {
    lanes: HashMap<Area, Lane>,
    parallel_first: bool,
}

/// A result that may be sent now, and the right to do so.
pub(crate) struct Due {
    target: QueueTarget,
    lease: Lease,
    report: Report,
    /// This opening has sent it before.
    again: bool,
}
impl Due {
    pub fn run(&self) -> Uuid {
        self.report.execution_id
    }
}

impl Deliveries {
    /// Keep exact ACK correlation through regular heartbeats but never through a slot replacement.
    pub(super) fn register(&mut self, target: QueueTarget, until: Until) {
        if let Some(lane) = self.lanes.get_mut(&target.chat_area)
            && lane.target == target
            && !lane.until.past()
        {
            lane.until = until;
            return;
        }
        self.lanes.insert(
            target.chat_area,
            Lane {
                target,
                until,
                sent: HashMap::new(),
            },
        );
    }

    /// A disabled or non-negotiated area loses its permission to publish and accept receipts.
    pub(super) fn remove(&mut self, area: Area) {
        self.lanes.remove(&area);
    }

    fn lane(&mut self, target: QueueTarget) -> Option<&mut Lane> {
        let lane = self.lanes.get_mut(&target.chat_area)?;
        (lane.target == target && !lane.until.past()).then_some(lane)
    }
}

/// The one receipt that settles a report. The public route comes from the checked pin, after the saved scope digest has
/// matched. No login, prompt, attachment, reply body, machine proof or native queue UUID is serialized.
fn expected(pin: &Registration, proof: &RouteProof, report: &Report) -> Saved {
    Saved {
        proof: proof.clone(),
        route: pin.route(report.chat_area),
        result: SavedResult {
            queue_id: public_queue(&report.shared_scope, report.queue_id),
            item_id: report.item_id.to_string(),
            run_id: report.execution_id.to_string(),
            status: report.status.clone(),
        },
    }
}

/// The notice for that receipt. Its execution stays the same on every connection; only the envelope is new.
fn ended(saved: &Saved, occurred_at: u64) -> Value {
    let mut frame = envelope("queue.ended", &saved.proof, &saved.route);
    let result = &saved.result;
    frame["queueId"] = json!(result.queue_id);
    frame["itemId"] = json!(result.item_id);
    frame["runId"] = json!(result.run_id);
    frame["status"] = json!(result.status);
    frame["occurredAt"] = json!(occurred_at);
    frame
}

impl Registration {
    /// Reject stale sockets and changes to the original machine, service, account or grant before
    /// reading delivery metadata or consuming an ACK.
    fn report_proof(
        &self,
        socket: Uuid,
        office: &Office,
        state: &Session,
        store: &Store,
    ) -> Result<RouteProof> {
        let now = self.opened(socket).map_err(|_| Issue::Disabled)?;
        let mount = now.mount.as_ref().filter(|_| !office.disabled);
        let proof = mount.ok_or(Issue::Disabled)?.proof.clone();
        drop(now);
        if Pin::read(store, state, self.pin.project)? != self.pin {
            return Err(Issue::Stale);
        }
        Ok(proof)
    }

    /// Find the first result in the original per-area commit order that may be sent now, or the time when one may be. A result
    /// that still waits for its confirmation does not hold up a later one.
    fn find_report(
        &self,
        socket: Uuid,
        state: &Session,
        store: &Store,
        r: &Runtimes,
        when: &impl Fn(Uuid) -> Instant,
    ) -> Result<(Option<Due>, Option<Instant>)> {
        let mut later: Option<Instant> = None;
        let mut areas = [Area::Main, Area::Parallel];
        if self.opened(socket)?.clients.deliveries.parallel_first {
            areas.reverse();
        }
        for area in areas {
            let target = {
                let now = self.opened(socket)?;
                let lane = now.clients.deliveries.lanes.get(&area);
                lane.filter(|lane| !lane.until.past()).map(|l| l.target)
            };
            let Some(target) = target else {
                continue;
            };
            let lease = self.lease(socket, state, target)?;
            let candidate = r
                .first_due_report(store, target, &lease, |run| {
                    let at = when(run);
                    if at <= Instant::now() {
                        return true;
                    }
                    later = Some(later.map_or(at, |sooner| sooner.min(at)));
                    false
                })
                .map_err(|_| Issue::Stale)?;
            if let Some(report) = candidate {
                let mut now = self.opened(socket)?;
                let lane = now.clients.deliveries.lane(target).ok_or(Issue::Stale)?;
                let again = lane.sent.contains_key(&report.execution_id);
                let due = Due {
                    target,
                    lease,
                    report,
                    again,
                };
                return Ok((Some(due), None));
            }
        }
        Ok((None, later))
    }

    /// Wait for a result that may be sent. Nothing is recorded as sent before it is written, so it is safe to stop waiting.
    /// Subscribe before scanning to close the read/sleep race. Never wait with a queue or session lock.
    pub(crate) async fn due_report(
        &self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        when: impl Fn(Uuid) -> Instant,
    ) -> Result<Due> {
        let mut changes = store.report_changes();
        loop {
            changes.borrow_and_update();
            let (due, later) = {
                let state = office.session.read().await;
                self.report_proof(socket, office, &state, store)?;
                self.find_report(socket, &state, store, r, &when)?
            };
            if let Some(due) = due {
                return Ok(due);
            }
            match later {
                Some(at) => {
                    if let Ok(changed) = timeout_at(at, changes.changed()).await {
                        changed.map_err(|_| Issue::Offline)?;
                    }
                }
                None => changes.changed().await.map_err(|_| Issue::Offline)?,
            }
        }
    }

    /// The last moment before a result is sent, in the writer itself. Any retry must use exactly the original execution and
    /// result. If the confirmation of an earlier try has just arrived, there is nothing left to say.
    pub(crate) fn commit_report(&self, socket: Uuid, due: Due) -> Result<Value> {
        self.can_publish(socket)?;
        let mut now = self.opened(socket)?;
        let proof = now.mount.as_ref().ok_or(Issue::Stale)?.proof.clone();
        let run = due.run();
        let deliveries = &mut now.clients.deliveries;
        let lane = deliveries.lane(due.target).ok_or(Issue::Stale)?;
        if !due.lease.live() || lane.sent.contains_key(&run) != due.again {
            return Err(Issue::Stale);
        }
        if lane.sent.get(&run).is_some_and(|sent| *sent != due.report) {
            return Err(Issue::Conflict);
        }
        let frame = ended(&expected(self, &proof, &due.report), due.report.occurred_at);
        lane.sent.insert(run, due.report);
        deliveries.parallel_first = due.target.chat_area == Area::Main;
        Ok(frame)
    }

    /// Only an outstanding original event on this socket may be acknowledged. It stays outstanding
    /// until the separate outbox-only disk write succeeds, even if a later run is already active.
    pub(super) async fn accept_saved(
        &self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        ack: Saved,
    ) -> Result<()> {
        let state = office.session.read().await;
        let proof = self.report_proof(socket, office, &state, store)?;
        let area = ack.route.chat_area;
        let run = Uuid::parse_str(&ack.result.run_id).map_err(|_| Issue::Invalid)?;
        let (target, report) = {
            let now = self.opened(socket)?;
            let lane = now.clients.deliveries.lanes.get(&area);
            let lane = lane.filter(|lane| !lane.until.past()).ok_or(Issue::Stale)?;
            let report = lane.sent.get(&run).ok_or(Issue::Stale)?;
            (lane.target, report.clone())
        };
        let lease = self.lease(socket, &state, target)?;
        if lease.scope != report.shared_scope || ack != expected(self, &proof, &report) {
            return Err(Issue::Stale);
        }
        r.save_report_ack(store, target, &lease, &report)
            .map_err(|_| Issue::Unconfirmed)?;
        let mut now = self.opened(socket)?;
        // Disk I/O can overlap a lane replacement. Never erase the successor's evidence.
        let lane = now.clients.deliveries.lane(target).ok_or(Issue::Stale)?;
        if lane.sent.get(&run) != Some(&report) {
            return Err(Issue::Stale);
        }
        lane.sent.remove(&run);
        Ok(())
    }
}

#[cfg(test)]
impl Registration {
    /// The next result, without any limits. Each one is sent once in an opening.
    pub(crate) async fn next_report(
        &self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
    ) -> Result<Value> {
        let when = |run| {
            let now = self.now();
            let mut lanes = now.clients.deliveries.lanes.values();
            let sent = lanes.any(|lane| lane.sent.contains_key(&run));
            Instant::now() + Duration::from_secs(if sent { 3600 } else { 0 })
        };
        let due = self.due_report(socket, office, store, r, when).await?;
        self.commit_report(socket, due)
    }
}
