//! One directory of this application on the shared connection. The connection, its greeting and its numbers belong to `hub`
//! and `link`. What is kept here belongs to one opening of the directory and ends with it: the mount, what the controller
//! has confirmed for each area, and the permissions of every viewer. No confirmation starts work by itself.
use super::{
    Account, Binding, Epoch, Issue, Machine, Office, Result, Session, digest,
    link::{Identity, Link},
    protocol::{
        ChatRoute, HostFrame, MAX_SAFE, MountReceipt, Receipt, Refused, Revoked, RouteProof,
        envelope, fresh_request, identifier,
    },
};
use crate::{
    runtime::{QueueTarget, Runtimes, State, Status, TurnOutcome, WaitKind},
    storage::{Area, Store},
};
mod approvals;
mod handoff;
mod operations;
mod reports;
use crate::runtime::shared::{Lease, Until, steady};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// The controller's freshness window starts at send time, not at acknowledgement time.
pub(super) const FRESH: Duration = Duration::from_secs(90);
/// A desktop click may wait for a new receipt but not indefinitely for a disconnected phone.
pub const RESUME_WAIT: Duration = Duration::from_millis(4500);

/// Immutable original account, machine and two-area directory. Never constructed from an ACK.
#[derive(Clone, PartialEq, Eq)]
struct Pin {
    account: String,
    identity: Identity,
    project: Uuid,
    path: String,
    parallel: Uuid,
    /// The recorded grant. Another decision about this directory gives it a higher revision. That includes a changed answer
    /// about which computers are the same machine, if it concerns this directory.
    binding_id: String,
    owner_revision: u64,
}

impl Pin {
    /// Reject a closed, moved, incomplete or revoked directory. Reconnect cannot create an ID or grant.
    fn read(store: &Store, state: &Session, project: Uuid) -> Result<Self> {
        let (user, _) = credentials(state)?;
        // A decision about this directory has ended its rights before it was sent. Those about others do not matter here.
        // An earlier grant has no record. The controller does not mount it before the user has confirmed it again.
        let allowed = state.allowed.get(&project).ok_or(Issue::Conflict)?;
        let (binding_id, owner_revision) = allowed.record.clone().ok_or(Issue::Conflict)?;
        let (path, parallel) = store.office_chats(project).map_err(|_| Issue::Stale)?;
        Ok(Self {
            account: user.machine_key(),
            identity: Identity::read(state)?,
            project,
            path,
            parallel,
            binding_id,
            owner_revision,
        })
    }

    /// Select from persisted identities, not from the focused chat or a remote session ID.
    fn binding(&self, area: Area) -> Binding {
        match area {
            Area::Main => Binding::main(self.project),
            Area::Parallel => Binding::parallel(self.project, self.parallel),
        }
    }

    /// The same area as every frame names it.
    fn route(&self, area: Area) -> ChatRoute {
        let Binding {
            area,
            conversation,
            target,
            version,
        } = self.binding(area);
        ChatRoute {
            computer_id: self.identity.computer.clone(),
            workspace_path: self.path.clone(),
            chat_area: area,
            conversation_id: conversation,
            target,
            target_version: version,
        }
    }
}

/// Resolve authenticated state without exposing a bearer token or machine proof to the transport peer.
pub(super) fn credentials(state: &Session) -> Result<(&Account, &Machine)> {
    let user = state.user.as_ref().ok_or(Issue::Expired)?;
    let device = state.machine.as_ref().ok_or(Issue::Conflict)?;
    if state.locked || user.expired() || !user.valid() || !device.valid() {
        return Err(Issue::Expired);
    }
    Ok((user, device))
}

/// One attach or detach that waits for its answer. Sending the same request again, because the answer was lost, does
/// nothing twice.
pub struct MountRequest {
    proof: RouteProof,
    id: String,
    frame: Value,
}
impl MountRequest {
    fn new(kind: &str, proof: &RouteProof) -> Self {
        let id = fresh_request();
        let mut frame = json!(proof);
        frame["type"] = json!(kind);
        frame["requestId"] = json!(id);
        Self {
            proof: proof.clone(),
            id,
            frame,
        }
    }

    pub fn frame(&self) -> &Value {
        &self.frame
    }

    /// The result code of exactly this request. An answer to another one changes nothing.
    pub(super) fn answer<'a>(&self, frame: &'a HostFrame) -> Result<&'a str> {
        let ack: &MountReceipt = match (frame, self.frame["type"].as_str()) {
            (HostFrame::Attached(ack), Some("workspace.attach"))
            | (HostFrame::Detached(ack), Some("workspace.detach")) => ack,
            _ => return Err(Issue::Invalid),
        };
        self.proof.matches_ack(&self.id, ack)?;
        Ok(&ack.code)
    }
}

/// This directory on one connection. Opening it again there gives it another number, so nothing that was sent for the
/// earlier opening can act on this one.
struct Mount {
    link: Arc<Link>,
    life: Weak<()>,
    proof: RouteProof,
    asked: Option<MountRequest>,
    stage: Stage,
}

/// How far an opening has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Nothing is sent for the two areas before the controller has opened them.
    New,
    Open,
    /// This side has ended it. Only the goodbye is left to say.
    Over,
}

/// One status that asks for a registration. Local queue, version and generation are never taken from the peer.
struct Probe {
    receipt: Receipt,
    permission: Option<(String, String)>,
    target: QueueTarget,
    version: u64,
    state: Option<Value>,
    /// The controller counts from the moment of sending, and so does this side.
    until: Until,
}

/// What the controller knows about one area.
#[derive(Default)]
struct Registered {
    /// A local selection invalidated the registration, even if the local
    /// operation was refused and the runtime outline did not change.
    republish: bool,
    /// The last confirmed status. It counts until a newer one is confirmed, its time is over, or the area itself does not
    /// allow any more what was confirmed.
    held: Option<Probe>,
    /// The last status that was sent, as long as its answer is missing. A later one takes its place.
    asked: Option<Probe>,
}

/// Everything that belongs to one opening of a directory. It ends as a whole.
#[derive(Default)]
struct Opening {
    /// Independent of every number that the controller or a browser knows. A late callback of an earlier opening is
    /// ignored, on the same connection as well.
    id: Option<Uuid>,
    mount: Option<Mount>,
    areas: HashMap<Area, Registered>,
    /// Read grants, replay markers, viewer capabilities and lease invalidation handles.
    clients: operations::Clients,
}
impl Opening {
    fn held(&self, area: Area) -> Option<&Probe> {
        self.areas.get(&area)?.held.as_ref()
    }

    /// End everything that was allowed through this opening. What has to be tidied up afterwards stays known: the mount for
    /// the goodbye, and the messages that viewers were editing.
    fn end(&mut self) {
        if let Some(mount) = &mut self.mount {
            (mount.asked, mount.stage) = (None, Stage::Over);
        }
        self.areas.clear();
        self.clients.end();
    }

    /// End what was allowed for one area. A viewer that still asks for it gets a refusal and does not have to wait.
    fn withdraw(&mut self, area: Area) {
        self.clients.end_area(area);
        if let Some(area) = self.areas.get_mut(&area) {
            area.asked = None;
            area.spend();
        }
    }
}
impl Registered {
    /// What was confirmed is used up or not true any more.
    fn spend(&mut self) {
        if let Some(held) = &mut self.held {
            held.until = Until::after(Duration::ZERO);
        }
    }
}

/// What a status would say now. It has no number and no time yet, because it may still have to wait for its turn.
pub struct Prepared {
    socket: Uuid,
    target: QueueTarget,
    version: u64,
    body: Value,
    questions: Vec<operations::Question>,
}
impl Prepared {
    /// A phone may use the queue of this area.
    pub(super) fn shared(&self) -> bool {
        self.body["remoteQueueV1"] == true
    }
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

/// One project on the shared connection. Several requests are worked on side by side, so whatever changes is behind a lock.
/// It is never held while something waits.
pub struct Registration {
    pin: Pin,
    // Synchronous status publication cannot wait for the async session lock. Never borrow fresh rights for an older
    // registration, even for an otherwise identical login and grant.
    epoch: Epoch,
    expires: u64,
    now: Mutex<Opening>,
    versions: [std::sync::atomic::AtomicU64; 2],
    changing: Mutex<HashMap<Area, Uuid>>,
}

impl Office {
    /// Freeze an explicitly authorized local project only. This does not occupy a server receiver slot.
    pub async fn registration(&self, store: &Store, project: Uuid) -> Result<Registration> {
        if self.disabled {
            return Err(Issue::Disabled);
        }
        let state = self.session.read().await;
        Registration::new(Pin::read(store, &state, project)?, &state)
    }
}

impl Registration {
    /// The grant, the directory and the login are still those that this was made for.
    pub(super) fn original(&self, store: &Store, state: &Session) -> Result<()> {
        if Pin::read(store, state, self.pin.project)? != self.pin {
            return Err(Issue::Conflict);
        }
        self.epoch.check(state)
    }

    /// Start without a connection. Nothing may be sent before the directory is opened on one.
    fn new(pin: Pin, state: &Session) -> Result<Self> {
        Ok(Self {
            epoch: Epoch::project(state, pin.project)?,
            versions: [Area::Main, Area::Parallel].map(|area| {
                std::sync::atomic::AtomicU64::new(
                    *state.slots.get(&(pin.project, area)).unwrap_or(&1),
                )
            }),
            changing: Mutex::default(),
            pin,
            expires: state.user.as_ref().map_or(0, |u| u.expires_at),
            now: Mutex::default(),
        })
    }

    fn now(&self) -> MutexGuard<'_, Opening> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn project(&self) -> Uuid {
        self.pin.project
    }

    /// The record behind this grant and its revision. Every frame of the controller names them.
    pub(super) fn record(&self) -> (String, u64) {
        (self.pin.binding_id.clone(), self.pin.owner_revision)
    }

    /// Open this project on a connection. Everything of its previous opening ends first, including unanswered probes and
    /// confirmations; other projects on the same connection are not affected.
    pub fn begin(&self, link: &Arc<Link>) -> Result<Uuid> {
        *self.now() = Opening::default();
        if !link.serves(&self.pin.identity) {
            return Err(Issue::Stale);
        }
        let mount = Mount {
            link: link.clone(),
            life: link.life(),
            proof: link.next_mount(&self.pin.binding_id, self.pin.owner_revision)?,
            asked: None,
            stage: Stage::New,
        };
        let id = Uuid::new_v4();
        let mut now = self.now();
        (now.id, now.mount) = (Some(id), Some(mount));
        Ok(id)
    }

    /// End this opening on this side: use it on revocation, logout or conflict. A late call for an earlier opening is
    /// harmless. There is intentionally no queue or pause mutation here; `release_viewers` follows once nothing is locked.
    /// The numbers stay with the connection, so the next opening continues after them.
    pub fn disconnect(&self, socket: Uuid) {
        let mut now = self.now();
        if now.id == Some(socket) {
            now.end();
        }
    }

    /// This opening, if the controller has confirmed it and the connection still exists. Nothing else may send or receive
    /// for this project.
    fn opened(&self, socket: Uuid) -> Result<MutexGuard<'_, Opening>> {
        let now = self.now();
        let mount = now.mount.as_ref().filter(|_| now.id == Some(socket));
        if !mount.is_some_and(|m| m.stage == Stage::Open && m.life.strong_count() > 0) {
            return Err(Issue::Stale);
        }
        Ok(now)
    }

    pub fn is_open(&self, socket: Uuid) -> bool {
        self.opened(socket).is_ok()
    }

    /// The last look before something is written for this opening. Its rights may have ended since it was put together.
    pub(super) fn may_speak(&self, socket: Uuid) -> bool {
        self.can_publish(socket).is_ok() && self.is_open(socket)
    }

    /// Ask the controller to open both areas together. Asking again repeats the same request.
    pub fn attach(&self, socket: Uuid) -> Result<Value> {
        self.can_publish(socket)?;
        let pin = &self.pin;
        let mut now = self.now();
        let mine = now.id == Some(socket);
        let unanswered = |m: &&mut Mount| mine && m.stage == Stage::New;
        let mount = now.mount.as_mut().filter(unanswered);
        let mount = mount.ok_or(Issue::Stale)?;
        let asked = mount.asked.get_or_insert_with(|| {
            let mut request = MountRequest::new("workspace.attach", &mount.proof);
            request.frame["computerId"] = json!(pin.identity.computer);
            request.frame["workspacePath"] = json!(pin.path);
            request.frame["targets"] = [Area::Main, Area::Parallel]
                .map(|area| {
                    let b = self.route(area);
                    json!({"chatArea":b.chat_area,"conversationId":b.conversation_id,"target":b.target,"targetVersion":b.target_version})
                })
                .into_iter()
                .collect();
            request
        });
        Ok(asked.frame.clone())
    }

    /// Only the answer to the request of this opening counts. A refusal ends the opening: the next one needs another
    /// number and a new look at the catalog.
    pub(super) fn accept_attached(&self, socket: Uuid, answer: &HostFrame) -> Result<()> {
        self.can_publish(socket)?;
        let mut now = self.now();
        let mine = now.id == Some(socket);
        let mount = now
            .mount
            .as_mut()
            .filter(|m| mine && m.stage == Stage::New && m.life.strong_count() > 0)
            .ok_or(Issue::Stale)?;
        let code = mount.asked.as_ref().ok_or(Issue::Stale)?.answer(answer)?;
        if code.is_empty() {
            (mount.asked, mount.stage) = (None, Stage::Open);
            return Ok(());
        }
        *now = Opening::default();
        Err(match code {
            "BUSY" | "RATE_LIMITED" | "OFFLINE" | "INTERNAL_ERROR" => Issue::Offline,
            _ => Issue::Conflict,
        })
    }

    /// The batch decoder has already checked the entire echoed directory, including both targets.
    pub(super) fn accept_sync(&self, socket: Uuid, request_id: String, code: String) -> Result<()> {
        let proof = self.now().mount.as_ref().ok_or(Issue::Stale)?.proof.clone();
        self.accept_attached(
            socket,
            &HostFrame::Attached(MountReceipt {
                proof,
                request_id,
                code,
            }),
        )
    }

    pub(super) fn opening_revoked(&self, socket: Uuid, notice: &Revoked) -> bool {
        let now = self.now();
        now.id == Some(socket)
            && now.mount.as_ref().is_some_and(|m| m.proof == notice.proof)
            && notice.computer_id == self.pin.identity.computer
            && notice.workspace_path == self.pin.path
    }

    pub(super) fn pending_attach(&self, socket: Uuid) -> bool {
        if self.can_publish(socket).is_err() {
            return false;
        }
        let now = self.now();
        now.id == Some(socket)
            && now.mount.as_ref().is_some_and(|m| {
                m.life.strong_count() > 0 && m.stage == Stage::New && m.asked.is_some()
            })
    }

    /// The request that closes this opening at the controller while the connection stays, also after this side has ended it.
    /// Take it first, end the local rights with `release_viewers` and only then send it.
    pub fn detach(&self, socket: Uuid) -> Result<MountRequest> {
        let now = self.now();
        let mount = now.mount.as_ref().filter(|_| now.id == Some(socket));
        let proof = &mount.ok_or(Issue::Stale)?.proof;
        Ok(MountRequest::new("workspace.detach", proof))
    }

    /// Look at one area and put together what the controller should hear. This sends nothing, takes no number and leaves
    /// the last confirmation as it is. But if the area does not allow any more what was confirmed, that ends here and not
    /// only with the next answer. An area that cannot be read at the moment proves nothing either way.
    pub fn prepare_status(
        &self,
        socket: Uuid,
        store: &Store,
        runtimes: &Runtimes,
        target: QueueTarget,
        queue_capable: bool,
    ) -> Result<Prepared> {
        self.can_publish(socket)?;
        let prepared = self.look(socket, store, runtimes, target, queue_capable);
        self.compare(socket, target, prepared.as_ref().ok())?;
        prepared
    }

    /// End what was confirmed for an area if that is not usable any more, or if another conversation has taken its place.
    fn compare(&self, socket: Uuid, target: QueueTarget, seen: Option<&Prepared>) -> Result<()> {
        let mut now = self.opened(socket)?;
        let replaced = |held: &Probe| held.target != target;
        if seen.is_some_and(|status| !status.shared())
            || now.held(target.chat_area).is_some_and(replaced)
        {
            now.withdraw(target.chat_area);
        }
        Ok(())
    }

    /// Take a consistent snapshot from the exact local slot. Never send drafts, tool arguments,
    /// task text, model settings or the local queue body as part of workspace.status.
    fn look(
        &self,
        socket: Uuid,
        store: &Store,
        runtimes: &Runtimes,
        target: QueueTarget,
        queue_capable: bool,
    ) -> Result<Prepared> {
        if target.project_id != self.pin.project {
            return Err(Issue::Stale);
        }
        if store.office_directory(target.project_id).as_deref() != Ok(self.pin.path.as_str()) {
            self.disconnect(socket);
            return Err(Issue::Stale);
        }
        if self.frozen(target.chat_area)
            || store
                .office_slot(target.project_id, target.chat_area)
                .map_err(|_| Issue::Stale)?
                .0
                != self.version(target.chat_area)
        {
            return Err(Issue::Unconfirmed);
        }
        let (state, session) = runtimes
            .registration_state(store, target)
            .map_err(|_| Issue::Stale)?;
        let mut prepared = self.describe(socket, target, &state, session, queue_capable)?;
        self.publish_controls(store, runtimes, &state, &mut prepared)?;
        Ok(prepared)
    }

    /// Derive readiness and activity independently. A running task may be awaiting an answer;
    /// a paused idle queue is not a running task. Only a mutually supported queue may be used by a phone.
    fn describe(
        &self,
        socket: Uuid,
        target: QueueTarget,
        state: &State,
        session: Option<Uuid>,
        capable: bool,
    ) -> Result<Prepared> {
        if state.project_id != self.pin.project
            || target.project_id != state.project_id
            || state.chat_area != target.chat_area
            || state.generation != target.generation
            || target.queue_id.is_nil()
            || state.queue_version > MAX_SAFE
        {
            return Err(Issue::Stale);
        }
        let now = self.opened(socket)?;
        let mount = now.mount.as_ref().ok_or(Issue::Stale)?;
        let running = state.status == Status::Running;
        let ready = matches!(state.status, Status::Idle | Status::Running)
            && state.execution_ready
            && state.failure.is_none()
            && session.is_some()
            && state.outcome != Some(TurnOutcome::Unknown);
        let supported = capable && mount.link.greeting().shared_queue && ready;
        let route = self.route(target.chat_area);
        let mut body = envelope("workspace.status", &mount.proof, &route);
        body["ready"] = json!(ready);
        body["isRunning"] = json!(running);
        // A private turn may be busy but must never disclose the kind of local interaction.
        body["waitingApproval"] = json!(false);
        body["remoteQueueV1"] = json!(supported);
        if let Some(session) = session {
            body["sessionId"] = json!(session);
        }
        if supported {
            body["queueVersion"] = json!(state.queue_version);
            // Only JPEG handoff is implemented. Never infer Markdown or generated files from the queue.
            body["inputImages"] = json!(true);
            body["maxInputImages"] = json!(5);
        }
        Ok(Prepared {
            socket,
            target,
            version: state.queue_version,
            body,
            questions: Vec::new(),
        })
    }

    /// The last moment before a status is sent, in the writer itself. Only if the directory is still open, the status gets its
    /// number and its time starts. The caller has just seen that the area is still as described. Nothing here waits.
    pub fn commit_probe(&self, prepared: Prepared) -> Result<Value> {
        self.can_publish(prepared.socket)?;
        self.number(prepared, Until::after(FRESH))
    }

    fn number(&self, prepared: Prepared, until: Until) -> Result<Value> {
        let mut now = self.opened(prepared.socket)?;
        let Opening {
            mount: Some(mount),
            areas,
            clients,
            ..
        } = &mut *now
        else {
            return Err(Issue::Stale);
        };
        if self.frozen(prepared.target.chat_area)
            || prepared.body["targetVersion"] != self.version(prepared.target.chat_area)
        {
            return Err(Issue::Stale);
        }
        let seq = mount.link.next_status()?;
        let shared = prepared.shared();
        let permission = (mount.link.greeting().remote_approval
            && prepared.body["waitReason"] == "desktopApproval")
            .then(|| {
                Some((
                    prepared.body["sessionId"].as_str()?.to_owned(),
                    prepared.body["runId"].as_str()?.to_owned(),
                ))
            })
            .flatten();
        let chat_area = prepared.target.chat_area;
        let state = (shared && mount.link.greeting().batch_sync).then(|| prepared.body.clone());
        let mut frame = prepared.body;
        frame["seq"] = json!(seq);
        clients.ask(chat_area, prepared.questions);
        let registration = areas.entry(chat_area).or_default();
        registration.republish = false;
        registration.asked = shared.then(|| {
            let receipt = Receipt {
                proof: mount.proof.clone(),
                route: self.route(chat_area),
                request_id: fresh_request(),
                seq,
            };
            frame["requestId"] = json!(receipt.request_id);
            Probe {
                permission,
                receipt,
                target: prepared.target,
                version: prepared.version,
                state,
                until,
            }
        });
        Ok(frame)
    }

    fn can_publish(&self, socket: Uuid) -> Result<()> {
        if self.epoch.live().is_err()
            || std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(true, |t| t.as_millis() >= u128::from(self.expires))
        {
            self.disconnect(socket);
            return Err(Issue::Stale);
        }
        Ok(())
    }

    /// Take the answer to the last status of an area. An answer to an earlier one, of an earlier opening or after its time
    /// changes nothing. Neither an answer nor a heartbeat continues a queue. Returns the area and the number it answers.
    pub(super) fn accept_registered(&self, socket: Uuid, ack: &Receipt) -> Result<(Area, u64)> {
        let mut now = self.opened(socket)?;
        let Opening { areas, clients, .. } = &mut *now;
        // The receipt names the mount as well, so an answer to an earlier opening equals none of these.
        let registered = areas.get_mut(&ack.route.chat_area).ok_or(Issue::Stale)?;
        let answers = |probe: &mut Probe| probe.receipt == *ack && !probe.until.past();
        let probe = registered.asked.take_if(answers).ok_or(Issue::Stale)?;
        // Renew only an unbroken registration on this slot. No queue is woken or unpaused by an ACK.
        clients.acknowledge(probe.target, probe.until);
        clients.deliveries.register(probe.target, probe.until);
        registered.held = Some(probe);
        Ok((ack.route.chat_area, ack.seq))
    }

    /// A renewal refers to a confirmed full status. It is never a status itself.
    pub(super) fn prepare_renewal(
        &self,
        socket: Uuid,
        prepared: &Prepared,
    ) -> Option<(Value, u64)> {
        let target = prepared.target;
        if prepared.socket != socket {
            return None;
        }
        self.can_publish(socket).ok()?;
        let now = self.opened(socket).ok()?;
        let mount = now.mount.as_ref()?;
        let area = now.areas.get(&target.chat_area)?;
        let held = area.held.as_ref()?;
        if !mount.link.greeting().batch_sync
            || area.asked.is_some()
            || held.until.past()
            || held.target != target
            || held.version != prepared.version
            || held.state.as_ref() != Some(&prepared.body)
        {
            return None;
        }
        let ack = &held.receipt;
        let mut item = json!(ack.route);
        item["bindingId"] = json!(ack.proof.binding_id);
        item["ownerRevision"] = json!(ack.proof.owner_revision);
        item["mountId"] = json!(ack.proof.mount_id);
        item["requestId"] = json!(fresh_request());
        item["seq"] = json!(ack.seq);
        item["sessionId"] = json!(prepared.body["sessionId"].as_str()?);
        item["queueVersion"] = json!(held.version);
        Some((item, ack.seq))
    }

    pub(super) fn renewable(&self, socket: Uuid, target: QueueTarget, seq: u64) -> bool {
        self.can_publish(socket).is_ok()
            && self.opened(socket).is_ok_and(|now| {
                now.areas.get(&target.chat_area).is_some_and(|a| {
                    a.asked.is_none()
                        && a.held.as_ref().is_some_and(|h| {
                            h.target == target && h.receipt.seq == seq && !h.until.past()
                        })
                })
            })
    }

    pub(super) fn apply_renewal(
        &self,
        socket: Uuid,
        target: QueueTarget,
        seq: u64,
        until: Until,
    ) -> Option<()> {
        self.can_publish(socket).ok()?;
        let mut now = self.opened(socket).ok()?;
        let Opening { areas, clients, .. } = &mut *now;
        let area = areas.get_mut(&target.chat_area)?;
        let held = area.held.as_mut()?;
        if area.asked.is_some()
            || held.target != target
            || held.receipt.seq != seq
            || held.until.past()
            || until.past()
            || until.steady <= held.until.steady
        {
            return None;
        }
        // A broken signal must not be recreated from a heartbeat.
        clients.extend(target, until)?;
        clients.deliveries.register(target, until);
        held.until = until;
        Some(())
    }

    /// The same moment for an explicit desktop continuation. The intent and the outgoing status share one request ID, so even
    /// a successful later heartbeat cannot stand in for this click. The deadline is that of the click: waiting for a turn
    /// does not prolong it.
    pub fn resume_probe(
        &self,
        prepared: Prepared,
        version: u64,
        deadline: Instant,
    ) -> Result<(Value, ResumeIntent)> {
        if !prepared.shared() {
            return Err(Issue::Disabled);
        }
        if prepared.version != version
            || prepared.body["isRunning"] != false
            || steady() >= deadline
        {
            return Err(Issue::Stale);
        }
        let (socket, target) = (prepared.socket, prepared.target);
        let frame = self.commit_probe(prepared)?;
        let intent = ResumeIntent {
            socket,
            target,
            version,
            deadline,
            request_id: frame["requestId"].as_str().ok_or(Issue::Stale)?.into(),
        };
        Ok((frame, intent))
    }

    /// Consume a desktop intent exactly once, on the strength of the answer to its own status. The controller has just
    /// checked the grant and the mount for that answer, so no list has to be read. The login and the grant are checked here
    /// once more, before the existing queue lock takes over.
    pub async fn continue_desktop(
        &self,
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
        if office.disabled || steady() >= deadline {
            return Err(Issue::Stale);
        }
        let state = tokio::time::timeout_at(deadline.into(), office.session.read());
        let state = state.await.map_err(|_| Issue::Offline)?;
        if let Err(issue) = self.original(store, &state) {
            self.disconnect(socket);
            return Err(issue);
        }
        if !self.confirmed(socket, target, version) {
            return Err(Issue::Stale);
        }
        let lease = self.lease(socket, &state, target)?;
        {
            let mut now = self.opened(socket)?;
            let registered = now.areas.get_mut(&target.chat_area);
            let registered = registered.ok_or(Issue::Stale)?;
            let answered = |held: &Probe| held.receipt.request_id == request_id;
            if !registered.held.as_ref().is_some_and(answered) {
                return Err(Issue::Stale);
            }
            registered.spend();
        }
        runtimes
            .install_lease(store, target, lease)
            .map_err(|_| Issue::Stale)?;
        runtimes
            .resume_registered(store, target, version, deadline)
            .map_err(|_| Issue::Stale)
    }

    /// Check a desktop action against the original, current queue, not just an area label.
    /// This reports transport freshness only; caller still needs a user action and the M3 queue checks.
    pub fn confirmed(&self, socket: Uuid, target: QueueTarget, version: u64) -> bool {
        self.opened(socket).is_ok_and(|now| {
            let held = now.held(target.chat_area);
            held.is_some_and(|probe| {
                !probe.until.past() && probe.version == version && probe.target == target
            })
        })
    }
}

#[cfg(test)]
pub(super) mod tests;
