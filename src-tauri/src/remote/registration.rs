//! Desktop-side registration. A receipt is a short-lived observation, not a directory lease.
//! Registration has no automatic queue side effects. Production admission requires M5.2.
use super::{
    Account, Binding, Epoch, Grant, Issue, Machine, Office, Result, Session, classify, digest,
    opaque,
};
use crate::{
    runtime::{QueueTarget, Runtimes, State, Status, TurnOutcome, WaitKind},
    storage::{Area, Store},
};
mod operations;
mod reports;
use crate::runtime::shared::Lease;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// The controller's freshness window starts at send time, not at acknowledgement time.
const FRESH: Duration = Duration::from_secs(90);
/// A desktop click may wait for a new receipt but not indefinitely for a disconnected phone.
pub const RESUME_WAIT: Duration = Duration::from_millis(4500);
const MAX_SAFE: u64 = 9_007_199_254_740_991;

/// Immutable original account, machine and two-area directory. Never constructed from an ACK.
#[derive(Clone, PartialEq, Eq)]
struct Pin {
    revision: Uuid,
    account: String,
    login: String,
    computer: String,
    identity_version: u64,
    project: Uuid,
    path: String,
    parallel: Uuid,
}

impl Pin {
    /// Reject a closed, moved, incomplete or revoked directory. Reconnect cannot create an ID or grant.
    fn read(store: &Store, state: &Session, project: Uuid) -> Result<Self> {
        let (user, device) = credentials(state)?;
        if state.changing.strong_count() != 0
            || state.grants.get(&project) != Some(&Grant::Authorized)
        {
            return Err(Issue::Conflict);
        }
        let path = store.office_directory(project).map_err(|_| Issue::Stale)?;
        let parallel = store
            .list_projects()
            .map_err(|_| Issue::Stale)?
            .into_iter()
            .find(|p| p.project_id == project)
            .and_then(|p| p.parallel_conversation_id)
            .filter(|p| !p.is_nil() && *p != project)
            .ok_or(Issue::Stale)?;
        Ok(Self {
            revision: state.revision,
            account: user.machine_key(),
            login: digest(user.token.as_bytes()),
            computer: device.id.clone(),
            identity_version: device.identity_version,
            project,
            path,
            parallel,
        })
    }

    /// Select from persisted identities, not from the focused chat or a remote session ID.
    fn binding(&self, area: Area) -> Binding {
        match area {
            Area::Main => Binding::main(self.project),
            Area::Parallel => Binding::parallel(self.project, self.parallel),
        }
    }
}

/// Resolve authenticated state without exposing a bearer token or machine proof to the transport peer.
fn credentials(state: &Session) -> Result<(&Account, &Machine)> {
    let user = state.user.as_ref().ok_or(Issue::Expired)?;
    let device = state.machine.as_ref().ok_or(Issue::Conflict)?;
    if state.locked || user.expired() || !user.valid() || !device.valid() {
        return Err(Issue::Expired);
    }
    Ok((user, device))
}

/// Server greeting; unrelated optional capabilities are ignored, missing queue bits are false.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hello {
    #[serde(rename = "type")]
    kind: String,
    epoch: String,
    connection_id: String,
    identity_version: u64,
    #[serde(default, rename = "remoteQueueV1")]
    remote_queue: bool,
    #[serde(default, rename = "unifiedQueueV1")]
    unified_queue: bool,
    #[serde(default, rename = "remoteModelsV1")]
    remote_models: bool,
}

/// All fields of the controller's acknowledgement are mandatory, including exact request spelling.
#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Receipt {
    #[serde(rename = "type")]
    kind: String,
    request_id: String,
    computer_id: String,
    workspace_path: String,
    chat_area: Area,
    conversation_id: String,
    target: String,
    target_version: u64,
    epoch: String,
}

/// One probe per area. Local queue, version and generation are never taken from the peer.
struct Probe {
    receipt: Receipt,
    sent: Instant,
    target: QueueTarget,
    version: u64,
    confirmed: bool,
}

/// A one-use desktop decision, never constructed from network traffic or a periodic heartbeat.
/// Dropping this value cancels the request without touching either area's queue.
pub struct ResumeIntent {
    socket: Uuid,
    request_id: String,
    target: QueueTarget,
    version: u64,
    deadline: Instant,
}

/// A socket incarnation is independent of any server-provided epoch or browser request.
pub struct Registration {
    pin: Pin,
    // Synchronous status publication cannot take the async session mutex. Never borrow
    // a fresh authority for an older registration, even for an otherwise identical login.
    epoch: Epoch,
    expires: u64,
    socket: Option<Uuid>,
    hello: Option<Hello>,
    checked: bool,
    seq: u64,
    probes: HashMap<Area, Probe>,
    /// Per-socket read grants, replay markers, viewer capabilities and lease invalidation handles.
    clients: operations::Clients,
}

impl Office {
    /// Freeze an explicitly authorized local project only. This does not occupy a server receiver slot.
    pub async fn registration(&self, store: &Store, project: Uuid) -> Result<Registration> {
        if self.disabled {
            return Err(Issue::Disabled);
        }
        let state = self.session.lock().await;
        Ok(Registration::new(
            Pin::read(store, &state, project)?,
            &state,
        ))
    }
}

impl Registration {
    fn original(&self, store: &Store, state: &Session) -> Result<()> {
        if Pin::read(store, state, self.pin.project)? != self.pin {
            return Err(Issue::Conflict);
        }
        self.epoch.check(state)
    }

    /// Copy only the native, zeroizing request inputs. No owner of a grant crosses the await.
    async fn catalog(
        &self,
        office: &Office,
        store: &Store,
        presence: bool,
    ) -> Result<Vec<super::Directory>> {
        if office.disabled {
            return Err(Issue::Disabled);
        }
        let (user, device) = {
            let state = office.session.lock().await;
            self.original(store, &state)?;
            let (user, device) = credentials(&state)?;
            (user.clone(), device.clone())
        };
        let rows = office.service.directories(&user, &self.epoch).await?;
        if presence {
            self.original(store, &*office.session.lock().await)?;
            office.service.presence(&user, &device, &self.epoch).await?;
        }
        Ok(rows)
    }

    /// Start without a socket. No heartbeat or queue probe is permitted before a greeting and recheck.
    fn new(pin: Pin, state: &Session) -> Self {
        Self {
            pin,
            epoch: Epoch::capture(state),
            expires: state.user.as_ref().map_or(0, |u| u.expires_at),
            socket: None,
            hello: None,
            checked: false,
            seq: 0,
            probes: HashMap::new(),
            clients: operations::Clients::default(),
        }
    }

    /// Invalidate the previous socket synchronously, including its unanswered probes and confirmations.
    pub fn begin(&mut self) -> Uuid {
        self.invalidate();
        let id = Uuid::new_v4();
        self.socket = Some(id);
        id
    }

    /// Use on revocation, logout, disconnect or conflict. A late close from an old socket is harmless.
    pub fn disconnect(&mut self, socket: Uuid) {
        if self.socket == Some(socket) {
            self.invalidate();
        }
    }

    /// Drop all transient transport evidence. There is intentionally no queue or pause mutation here.
    fn invalidate(&mut self) {
        self.socket = None;
        self.hello = None;
        self.checked = false;
        self.seq = 0;
        self.probes.clear();
        self.clients = operations::Clients::default();
    }

    /// Require the first greeting for this connection, verifying the machine version before any lookup.
    pub fn hello(&mut self, socket: Uuid, raw: &[u8]) -> Result<()> {
        if self.socket != Some(socket) {
            return Err(Issue::Stale);
        }
        let parsed = serde_json::from_slice::<Hello>(raw).ok().filter(|h| {
            self.hello.is_none()
                && h.kind == "hello"
                && opaque(&h.epoch)
                && opaque(&h.connection_id)
                && h.identity_version == self.pin.identity_version
        });
        let Some(hello) = parsed else {
            self.invalidate();
            return Err(Issue::Invalid);
        };
        self.hello = Some(hello);
        Ok(())
    }

    /// Re-read the original account's directory and computer catalogs after hello, without a phone
    /// read or another ensure. An online peer is not evidence of our ownership. The current server
    /// cannot prove persistent host ownership, so the release build stops before the first status.
    pub async fn reconcile(&mut self, socket: Uuid, office: &Office, store: &Store) -> Result<()> {
        if self.socket != Some(socket) || self.hello.is_none() {
            return Err(Issue::Stale);
        }
        self.checked = false;
        self.probes.clear();
        self.clients = operations::Clients::default();
        let rows = self.catalog(office, store, true).await?;
        let state = office.session.lock().await;
        self.original(store, &state)?;
        let (_, device) = credentials(&state)?;
        if classify(
            &rows,
            Some(device),
            self.pin.project,
            &self.pin.path,
            Some(self.pin.parallel),
            None,
        ) != Grant::Authorized
        {
            return Err(Issue::Conflict);
        }
        #[cfg(not(test))]
        return Err(Issue::Disabled);
        #[cfg(test)]
        {
            // Only the loopback service can host the isolated single-product experiment.
            if office.service.loopback.is_none() {
                return Err(Issue::Disabled);
            }
            self.checked = true;
            Ok(())
        }
    }

    /// Take a consistent snapshot from the exact local slot. Never send drafts, tool arguments,
    /// task text, model settings or the local queue body as part of workspace.status.
    pub fn status(
        &mut self,
        socket: Uuid,
        store: &Store,
        runtimes: &Runtimes,
        target: QueueTarget,
        queue_capable: bool,
    ) -> Result<Value> {
        if self.socket != Some(socket) || !self.checked || target.project_id != self.pin.project {
            return Err(Issue::Stale);
        }
        self.can_publish()?;
        self.probes.remove(&target.chat_area);
        if store.office_directory(target.project_id).as_deref() != Ok(self.pin.path.as_str()) {
            self.invalidate();
            return Err(Issue::Stale);
        }
        let (state, session) = runtimes
            .registration_state(store, target)
            .map_err(|_| Issue::Stale)?;
        let mut frame = self.frame(target, &state, session, queue_capable, Instant::now())?;
        self.publish_controls(store, runtimes, target, &state, &mut frame)?;
        self.can_publish()?;
        Ok(frame)
    }

    fn can_publish(&mut self) -> Result<()> {
        if self.epoch.live().is_err()
            || std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(true, |t| t.as_millis() >= u128::from(self.expires))
        {
            self.invalidate();
            return Err(Issue::Stale);
        }
        Ok(())
    }

    /// Derive readiness and activity independently. A running task may be awaiting an answer;
    /// a paused idle queue is not a running task. Only a mutually supported queue gets a probe ID.
    fn frame(
        &mut self,
        target: QueueTarget,
        state: &State,
        session: Option<Uuid>,
        capable: bool,
        now: Instant,
    ) -> Result<Value> {
        let hello = self
            .hello
            .as_ref()
            .filter(|_| self.checked)
            .ok_or(Issue::Stale)?;
        let binding = self.pin.binding(target.chat_area);
        self.probes.remove(&target.chat_area);
        if state.project_id != self.pin.project
            || target.project_id != state.project_id
            || state.chat_area != target.chat_area
            || state.generation != target.generation
            || target.queue_id.is_nil()
            || state.queue_version > MAX_SAFE
        {
            return Err(Issue::Stale);
        }
        self.seq = self
            .seq
            .checked_add(1)
            .filter(|n| *n <= MAX_SAFE)
            .ok_or(Issue::Stale)?;
        let running = state.status == Status::Running;
        let ready = matches!(state.status, Status::Idle | Status::Running)
            && state.execution_ready
            && state.failure.is_none()
            && session.is_some()
            && state.outcome != Some(TurnOutcome::Unknown);
        let supported = capable && hello.remote_queue && hello.unified_queue && ready;
        let mut value = json!({"type":"workspace.status","computerId":self.pin.computer,"workspacePath":self.pin.path,
            "chatArea":binding.area,"conversationId":binding.conversation,"target":binding.target,"targetVersion":binding.version,
            "seq":self.seq,"ready":ready,"isRunning":running,"waitingApproval":running && state.waiting_for==Some(WaitKind::Permission),
            "remoteQueueV1":supported});
        if let Some(session) = session {
            value["sessionId"] = json!(session);
        }
        if supported {
            let receipt = Receipt {
                kind: "queue.registered".into(),
                request_id: Uuid::new_v4().to_string(),
                computer_id: self.pin.computer.clone(),
                workspace_path: self.pin.path.clone(),
                chat_area: binding.area,
                conversation_id: binding.conversation,
                target: binding.target,
                target_version: binding.version,
                epoch: hello.epoch.clone(),
            };
            value["requestId"] = json!(receipt.request_id);
            value["queueVersion"] = json!(state.queue_version);
            self.probes.insert(
                target.chat_area,
                Probe {
                    receipt,
                    sent: now,
                    target,
                    version: state.queue_version,
                    confirmed: false,
                },
            );
        }
        Ok(value)
    }

    /// Accept one exact, current registration response. Neither a reply nor a heartbeat calls Resume.
    pub fn registered(&mut self, socket: Uuid, raw: &[u8]) -> Result<Area> {
        if !self.checked || self.socket != Some(socket) {
            return Err(Issue::Stale);
        }
        let ack: Receipt = serde_json::from_slice(raw).map_err(|_| Issue::Invalid)?;
        let probe = self.probes.get_mut(&ack.chat_area).ok_or(Issue::Stale)?;
        if probe.confirmed || probe.receipt != ack || probe.sent.elapsed() >= FRESH {
            return Err(Issue::Stale);
        }
        probe.confirmed = true;
        // Renew only an unbroken registration on this slot. No queue is woken or unpaused by an ACK.
        self.clients.acknowledge(probe.target, probe.sent);
        self.clients.deliveries.register(probe.target, probe.sent);
        Ok(ack.chat_area)
    }

    /// Start an explicit desktop continuation. The intent and the outgoing status share one
    /// request ID, so even a successful later heartbeat cannot stand in for this click.
    pub fn resume_probe(
        &mut self,
        socket: Uuid,
        store: &Store,
        runtimes: &Runtimes,
        target: QueueTarget,
        version: u64,
        queue_capable: bool,
    ) -> Result<(Value, ResumeIntent)> {
        let deadline = Instant::now() + RESUME_WAIT;
        let frame = self.status(socket, store, runtimes, target, queue_capable)?;
        let probe = self.probes.get(&target.chat_area).ok_or(Issue::Disabled)?;
        if probe.version != version || frame["isRunning"] != false || Instant::now() >= deadline {
            self.probes.remove(&target.chat_area);
            return Err(Issue::Stale);
        }
        let intent = ResumeIntent {
            socket,
            target,
            version,
            deadline,
            request_id: probe.receipt.request_id.clone(),
        };
        Ok((frame, intent))
    }

    /// Consume a desktop intent exactly once. Recheck the original login, grants and both live
    /// routes before handing off to the existing queue lock. No acknowledgement calls this method.
    pub async fn continue_desktop(
        &mut self,
        intent: ResumeIntent,
        office: &Office,
        store: &Store,
        runtimes: &Runtimes,
    ) -> Result<()> {
        let ResumeIntent {
            socket,
            request_id,
            target,
            version,
            deadline,
        } = intent;
        if office.disabled
            || Instant::now() >= deadline
            || !self.confirmed(socket, target, version)
            || self
                .probes
                .get(&target.chat_area)
                .is_none_or(|p| p.receipt.request_id != request_id)
        {
            return Err(Issue::Stale);
        }
        let sent = self
            .probes
            .remove(&target.chat_area)
            .ok_or(Issue::Stale)?
            .sent;
        let epoch = &self.hello.as_ref().ok_or(Issue::Stale)?.epoch;
        let guarded = async {
            let check_click = || {
                if !runtimes
                    .registration_state(store, target)
                    .is_ok_and(|(s, _)| {
                        s.queue_version == version && s.execution_ready && s.status == Status::Idle
                    })
                    || Instant::now() >= deadline
                {
                    return Err(Issue::Stale);
                }
                Ok(())
            };
            let lease = {
                let state = office.session.lock().await;
                self.original(store, &state)?;
                check_click()?;
                self.lease(&state, target, sent)?
            };
            let rows = self.catalog(office, store, false).await?;
            let state = office.session.lock().await;
            self.original(store, &state)?;
            let (_, device) = credentials(&state)?;
            if classify(
                &rows,
                Some(device),
                self.pin.project,
                &self.pin.path,
                Some(self.pin.parallel),
                Some(epoch),
            ) != Grant::Authorized
            {
                return Err(Issue::Conflict);
            }
            check_click()?;
            if !lease.live() {
                return Err(Issue::Stale);
            }
            runtimes
                .install_lease(store, target, lease)
                .map_err(|_| Issue::Stale)?;
            runtimes
                .resume_registered(store, target, version, deadline)
                .map_err(|_| Issue::Stale)
        };
        let result = tokio::time::timeout_at(deadline.into(), guarded)
            .await
            .unwrap_or(Err(Issue::Offline));
        if result.is_err() {
            self.invalidate();
        }
        result
    }

    /// Check a desktop action against the original, current queue, not just an area label.
    /// This reports transport freshness only; caller still needs a user action and the M3 queue checks.
    pub fn confirmed(&self, socket: Uuid, target: QueueTarget, version: u64) -> bool {
        self.checked
            && self.socket == Some(socket)
            && self.probes.get(&target.chat_area).is_some_and(|probe| {
                probe.confirmed
                    && probe.sent.elapsed() < FRESH
                    && probe.version == version
                    && probe.target.project_id == target.project_id
                    && probe.target.generation == target.generation
                    && probe.target.queue_id == target.queue_id
            })
    }
}

#[cfg(test)]
mod tests;
