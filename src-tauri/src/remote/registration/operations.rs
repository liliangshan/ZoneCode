//! Authenticated transport boundary. No UI command can inject queue frames or grant a desktop share.
mod photos;
use super::*;
use crate::remote::{
    protocol::{Control, Operation, OperationBody, OperationKind},
    scheduler::Ask,
};
use crate::runtime::{
    Execution, QuestionReply, QueueAction,
    shared::{Access, Choice, Intent, Origin, Photos, Reply, authorization_deadline},
};
use crate::storage::reports::Provenance;
use std::time::{SystemTime, UNIX_EPOCH};

/// Scope destructive orphan handling to a previously advertised revision and original execution.
struct Review {
    target: QueueTarget,
    viewer: Uuid,
    item: Uuid,
    revision: u64,
    version: u64,
    claim: crate::runtime::shared::Logical,
    sent: Instant,
}

/// The opening holds the only strong clock between heartbeats. A queue or generation change
/// replaces the clock, so a new registration cannot authorize old, disconnected work.
struct Signal {
    queue: Uuid,
    generation: u64,
    until: Arc<Mutex<Until>>,
}

/// One question of a running task that a phone may answer. Only its public number leaves this computer.
pub(super) struct Question {
    owner: Execution,
    key: String,
    id: String,
}

/// The queue in which a viewer edits a message, and the name under which it does so.
type Reserved = (QueueTarget, Uuid);

/// Session-local capabilities. No prompts, answers, credentials or queue snapshots are cached here.
#[derive(Default)]
pub(super) struct Clients {
    pub(super) deliveries: super::reports::Deliveries,
    sockets: HashMap<Area, Signal>,
    seen: HashMap<(String, String), Instant>,
    choices: HashMap<(Area, String), Vec<Choice>>,
    reviews: HashMap<(Area, String), Review>,
    // Opaque revisions only. Never cache result text or grant a new viewer an earlier one's page.
    result_sets: HashMap<(Area, String), (String, Instant)>,
    editors: HashMap<(Area, String), Reserved>,
    /// Viewers that have left, for as long as an earlier request of theirs may still be waiting here.
    gone: HashMap<(Area, String), Instant>,
    pub(super) approvals: HashMap<Area, super::approvals::Issued>,
    questions: HashMap<Area, Vec<Question>>,
}

/// Convert a bounded, absolute controller deadline to a monotonic deadline for local lock waits.
fn limit(ms: u64) -> Option<Instant> {
    let now = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;
    let left = ms.checked_sub(now)?;
    (1..=90000)
        .contains(&left)
        .then(|| steady() + Duration::from_millis(left))
}

impl HostFrame {
    /// What the answer to this counts as, if there is one.
    pub(in crate::remote) fn ask(&self) -> Option<Ask> {
        match self {
            Self::Operation(f) => f.ask(),
            Self::Control(f) => Some(f.ask()),
            _ => None,
        }
    }

    /// The execution whose result the controller has stored.
    pub(in crate::remote) fn saved(&self) -> Option<Uuid> {
        match self {
            Self::Saved(f) => f.result.run_id.parse().ok(),
            _ => None,
        }
    }
}

impl Operation {
    /// This only ends or releases something. It has a place even if everything else has to wait.
    pub(in crate::remote) fn urgent(&self) -> bool {
        let op = self.body.queue.get("op").and_then(Value::as_str);
        matches!(
            self.kind,
            OperationKind::Detach | OperationKind::Approval | OperationKind::WithdrawApproval
        ) || matches!(op, Some("stop" | "stopItem"))
    }

    /// What the answer to this counts as, whether it says yes or no. A picture and a departure have none.
    pub(in crate::remote) fn ask(&self) -> Option<Ask> {
        let op = self.body.queue.get("op").and_then(Value::as_str);
        Some(match (self.kind, op) {
            (
                OperationKind::Preview | OperationKind::Detach | OperationKind::WithdrawApproval,
                _,
            ) => return None,
            (OperationKind::Answer | OperationKind::Approval, _)
            | (_, Some("stop" | "stopItem")) => Ask::Control,
            (
                _,
                Some(
                    "read" | "lookup" | "results" | "resultDetail" | "recentResults"
                    | "recentDetail" | "models",
                ),
            ) => Ask::read(&self.body.browser_id),
            _ => Ask::Write,
        })
    }

    /// The controller does not wait any longer than this.
    pub(in crate::remote) fn until(&self) -> Option<Instant> {
        limit(self.body.deadline)
    }

    /// The answer if this cannot be worked on now. A picture has none; its viewer sees the end of the request.
    pub(in crate::remote) fn busy(&self) -> Option<Value> {
        match self.kind {
            OperationKind::Request => Some(self.reply(Err("BUSY"))),
            OperationKind::Answer => Some(self.reply(Err("TARGET_UNAVAILABLE"))),
            OperationKind::Approval => Some(self.reply(Err("BUSY"))),
            OperationKind::Preview | OperationKind::Detach | OperationKind::WithdrawApproval => {
                None
            }
        }
    }

    /// Never echo an unvalidated payload. Only correlation metadata and the adjudicated result leave the host.
    fn reply(&self, result: Reply) -> Value {
        if self.kind == OperationKind::Approval {
            return self.approval_ack(result.err().unwrap_or(""));
        }
        let answer = self.kind == OperationKind::Answer;
        let kind = if answer {
            "question.answered"
        } else {
            "queue.reply"
        };
        let mut out = envelope(kind, &self.proof, &self.route);
        out["browserId"] = json!(self.body.browser_id);
        out["requestId"] = json!(self.body.request_id);
        out["code"] = json!("");
        if answer {
            out["questionId"] = json!(self.body.question_id);
        } else {
            out["relayId"] = json!(self.body.relay_id);
        }
        match result {
            Ok(payload) if !answer => out["queue"] = payload,
            Ok(_) => (),
            Err(code) => out["code"] = json!(code),
        }
        out
    }
}

impl Control {
    pub(in crate::remote) fn ask(&self) -> Ask {
        if self.answer == "task.stopAck" {
            Ask::Control
        } else {
            Ask::Write
        }
    }

    /// These controls belong to hosts without a shared queue. Here a run is stopped by an operation of the queue.
    fn decline(&self) -> Value {
        let mut out = envelope(self.answer, &self.proof, &self.route);
        out["browserId"] = json!(self.browser_id);
        out["requestId"] = json!(self.request_id);
        out["code"] = json!("TARGET_UNAVAILABLE");
        if let Some(run) = &self.run_id {
            out["runId"] = json!(run);
        }
        out
    }
}

impl Registration {
    /// Include the acknowledged slot generation in edits, queue IDs and results.
    pub(super) fn provenance(&self, area: Area) -> Provenance {
        let Identity {
            computer, version, ..
        } = &self.pin.identity;
        let mut binding = self.pin.binding(area);
        binding.version = self.version(area);
        binding.provenance(&self.pin.account, computer, *version, &self.pin.path)
    }

    pub(super) fn scope(&self, t: QueueTarget) -> String {
        self.provenance(t.chat_area)
            .scope(self.pin.project, t.chat_area, t.queue_id)
    }
}

impl Registration {
    /// Issue a short-lived, non-serializable proof to the native queue, never to a renderer or browser.
    pub(super) fn lease(
        &self,
        socket: Uuid,
        state: &Session,
        target: QueueTarget,
    ) -> Result<Lease> {
        self.epoch.check(state)?;
        let user = state.user.as_ref().ok_or(Issue::Expired)?;
        let now = self.opened(socket)?;
        let mount = now.mount.as_ref().ok_or(Issue::Stale)?;
        let signal = now.clients.sockets.get(&target.chat_area);
        let signal = signal
            .filter(|s| s.queue == target.queue_id && s.generation == target.generation)
            .ok_or(Issue::Stale)?;
        let lease = Lease {
            scope: self.scope(target),
            provenance: Some(Arc::new(self.provenance(target.chat_area))),
            account: self.epoch.authority.clone(),
            link: mount.life.clone(),
            connection: Arc::downgrade(&signal.until),
            expires: user.expires_at,
        };
        lease.live().then_some(lease).ok_or(Issue::Expired)
    }

    /// A verified shared run may announce a desktop wait, not the private control itself.
    /// Idle is explicitly non-generating so the controller can distinguish stopItem.
    pub(super) fn publish_controls(
        &self,
        store: &Store,
        r: &Runtimes,
        state: &State,
        status: &mut Prepared,
    ) -> Result<()> {
        // A running private or unconfirmed turn must not advertise an idle composer. Omit the
        // optional composer flag so the controller uses isRunning and cannot offer direct send.
        if state.status != Status::Running {
            status.body["isGenerating"] = json!(false);
        }
        if !status.shared() || state.status != Status::Running {
            return Ok(());
        }
        let Some(owner) = state.execution else {
            return Err(Issue::Stale);
        };
        let scope = self.scope(status.target);
        let Some((live, tools)) = r
            .shared_status_owner(store, status.target, &scope, state.queue_version)
            .map_err(|_| Issue::Stale)?
        else {
            return Ok(());
        };
        if live != owner {
            return Ok(());
        }
        // Presence means running. Omission on the next full status clears it. No call IDs or payloads.
        if state.waiting_for.is_none() && !tools.is_empty() {
            status.body["toolNames"] = json!(tools);
        }
        status.body["isGenerating"] = json!(true);
        status.body["runId"] = json!(owner.execution_id);
        let (waits, answers) = {
            let now = self.opened(status.socket)?;
            let hello = now.mount.as_ref().ok_or(Issue::Stale)?.link.greeting();
            (hello.desktop_wait, hello.remote_questions)
        };
        // This status describes the same written execution. Never expose its request ID,
        // arguments or options as a substitute for an independently negotiated decision.
        let reason = match state.waiting_for {
            Some(WaitKind::Permission) => Some("desktopApproval"),
            Some(WaitKind::Question) if !answers => Some("desktopQuestion"),
            _ => None,
        };
        if let Some(reason) = reason {
            status.body["waitingApproval"] = json!(reason == "desktopApproval");
            if waits {
                status.body["waitReason"] = json!(reason);
            }
        }
        if !answers || state.waiting_for != Some(WaitKind::Question) {
            return Ok(());
        }
        let mut prompts = Vec::new();
        for (key, questions) in r.shared_questions(owner) {
            let id = digest(
                json!([scope, owner.execution_id, key])
                    .to_string()
                    .as_bytes(),
            );
            prompts.push(json!({"id":id,"questions":questions}));
            status.questions.push(Question { owner, key, id });
        }
        status.body["questions"] = json!(prompts);
        Ok(())
    }

    /// Require the same checked registration for a deliberate desktop share as for a remote operation.
    /// Local-only sends and saves do not pass through this method and stay private.
    pub async fn submit_shared_desktop(
        &self,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        t: QueueTarget,
        input: crate::runtime::TextSubmission,
    ) -> Result<Value> {
        let state = office.session.read().await;
        let socket = self.now().id.ok_or(Issue::Offline)?;
        let (version, until) = {
            let now = self.opened(socket)?;
            let probe = now.held(t.chat_area).ok_or(Issue::Stale)?;
            (probe.version, probe.until)
        };
        if office.disabled
            || !self.confirmed(socket, t, version)
            || Pin::read(store, &state, t.project_id)? != self.pin
            || input.project_id != t.project_id
            || input.chat_area != t.chat_area
            || input.queue_id != t.queue_id
            || input.generation != t.generation
            || input.workflow
            || !input.attachments.is_empty()
            || input.submission_id.is_nil()
        {
            return Err(Issue::Stale);
        }
        let access = Access {
            target: t,
            lease: self.lease(socket, &state, t)?,
            viewer: "desktop".into(),
            socket,
            deadline: until.steady,
            models: false,
        };
        r.shared_send(
            store,
            &access,
            input.submission_id.to_string(),
            input.draft_revision,
            input.text,
            Origin::Desktop,
        )
        .map_err(|_| Issue::Rejected)
    }

    /// End this opening: revoke per-viewer keys and release only the editing handles that were given out through it. The
    /// last saved payload of a message stays. A late call for an earlier opening finds nothing of its own.
    pub fn release_viewers(&self, store: &Store, r: &Runtimes, socket: Uuid) -> Result<()> {
        let ended = {
            let mut now = self.now();
            if now.id != Some(socket) {
                return Err(Issue::Stale);
            }
            std::mem::take(&mut *now)
        };
        let mut result = Ok(());
        for reserved in ended.clients.editors.into_values() {
            result = release(store, r, reserved).and(result);
        }
        result
    }

    /// Work on one frame that the controller sent for this project, only on its original live opening. Validate the full
    /// route and account before touching a queue. Reject repeated requests instead of replaying writes.
    ///
    /// A photo or an answer may take long, so other frames are worked on meanwhile. Each one checks its own rights again
    /// after every wait.
    pub(in crate::remote) async fn receive(
        &self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        frame: HostFrame,
    ) -> Result<Option<Value>> {
        if office.disabled || !self.is_open(socket) {
            return Err(Issue::Disabled);
        }
        // Receipts and notices are for this host alone. Only the operations and controls of a viewer are answered. When the
        // opening ends, every edit of a viewer is released; the caller reads the catalog again.
        let f = match frame {
            HostFrame::Operation(f) => f,
            HostFrame::Control(f) => {
                self.routed(socket, &f.proof, &f.route)?;
                return Ok(Some(f.decline()));
            }
            HostFrame::Saved(ack) => {
                self.accept_saved(socket, office, store, r, ack).await?;
                return Ok(None);
            }
            HostFrame::Revoked(notice) => {
                self.withdrawn(socket, &notice)?;
                return self.release_viewers(store, r, socket).map(|()| None);
            }
            HostFrame::Refused(refused) => {
                if !self.ended_by(socket, &refused)? {
                    return Err(Issue::Rejected);
                }
                self.release_viewers(store, r, socket)?;
                return Err(Issue::Conflict);
            }
            HostFrame::Attached(_)
            | HostFrame::Detached(_)
            | HostFrame::Registered(_)
            | HostFrame::Renewed(_) => return Err(Issue::Invalid),
        };
        let answer = f.kind == OperationKind::Answer;
        let approval = f.kind == OperationKind::Approval;
        let preview = f.kind == OperationKind::Preview;
        let (target, version, until) = self.routed(socket, &f.proof, &f.route)?;
        if f.kind == OperationKind::WithdrawApproval {
            self.close_approval(socket, &f)?;
            return Ok(None);
        }
        if f.kind == OperationKind::Detach {
            let key = (f.route.chat_area, f.body.browser_id.clone());
            let reserved = self.opened(socket)?.clients.leave(&key);
            if let Some(reserved) = reserved {
                // If this fails, the end of the opening tries once more.
                release(store, r, reserved)?;
                self.opened(socket)?.clients.editors.remove(&key);
            }
            return Ok(None);
        }
        let reject = if answer {
            "QUESTION_EXPIRED"
        } else {
            "STALE_TARGET"
        };
        let rejected = || Ok((!preview).then(|| f.reply(Err(reject))));
        // A local timeout is not evidence of logout. Even without the session
        // lock we can independently detect a fenced epoch or expired account.
        if self.can_publish(socket).is_err()
            || (!answer && !approval && f.body.identity_version != self.pin.identity.version)
        {
            return rejected();
        }
        let Some(deadline) = limit(f.body.deadline) else {
            return rejected();
        };
        let (models, results) = {
            let Ok(mut now) = self.opened(socket) else {
                return rejected();
            };
            if !now.clients.first_sight(&f.body, deadline) {
                return rejected();
            }
            let mount = now.mount.as_ref();
            if answer && !mount.is_some_and(|m| m.link.greeting().remote_questions) {
                return rejected();
            }
            (
                mount.is_some_and(|m| m.link.greeting().remote_models),
                mount.is_some_and(|m| m.link.greeting().remote_results),
            )
        };
        if !self.confirmed(socket, target, version) {
            return rejected();
        }
        // The earliest deadline bounds the wait, not the scope of revocation.
        let Some(login_until) = authorization_deadline(deadline, until.steady, self.expires) else {
            let _ = self.can_publish(socket);
            return rejected();
        };
        #[cfg(test)]
        let _ = LOGIN_WAIT.try_with(|at| at.set(Some((login_until, false))));
        let Ok(state) = tokio::time::timeout_at(login_until.into(), office.session.read()).await
        else {
            let _ = self.can_publish(socket);
            return rejected();
        };
        #[cfg(test)]
        let _ = LOGIN_WAIT.try_with(|at| at.set(Some((login_until, true))));
        // Check the original binding even when the mutex and timer are both ready.
        if self.original(store, &state).is_err() {
            self.disconnect(socket);
            return rejected();
        }
        if self.can_publish(socket).is_err() || steady() >= login_until {
            return rejected();
        }
        // A signal may expire after confirmation but before lease acquisition.
        let Ok(lease) = self.lease(socket, &state, target) else {
            let _ = self.can_publish(socket);
            return rejected();
        };
        let access = Access {
            target,
            lease,
            viewer: f.body.browser_id.clone(),
            socket,
            // A later renewal must not extend a decision already in flight.
            deadline: if answer || approval {
                login_until
            } else {
                deadline
            },
            models,
        };
        if approval {
            drop(state);
            let reply = self.decide_approval(socket, store, r, &access, &f).await;
            return Ok(Some(f.reply(reply)));
        }
        if preview {
            let (user, machine) = credentials(&state)?;
            let request = office
                .service
                .queue_image(user, machine, &f.body.relay_id, None)?;
            drop(state);
            let (body, item) = photos::preview(store, r, &access, &f);
            self.recheck(office, store, r, &access, item.as_ref())
                .await?;
            let result = photos::send_preview(request, &access, body).await;
            self.recheck(office, store, r, &access, item.as_ref())
                .await?;
            result?;
            return Ok(None);
        }
        let result = if answer {
            drop(state);
            let id = &f.body.question_id;
            let asked = self.viewers(&access, |now| now.question(target.chat_area, id));
            answer_question(store, r, &access, asked.ok().flatten(), &f.body).await
        } else if f.body.queue.get("images").is_some() {
            // Do not block revocation during network reads. Revalidate the original account and
            // registration after transfer and before entering the same native FIFO writer.
            drop(state);
            self.with_photos(office, store, r, &access, &f).await
        } else {
            match Clients::parse(&access, &f) {
                Ok(op @ (Intent::Results { .. } | Intent::ResultDetail { .. })) => {
                    drop(state);
                    if !results {
                        return Ok(Some(f.reply(Err("QUEUE_UNAVAILABLE"))));
                    }
                    let key = (target.chat_area, access.viewer.clone());
                    let revision = self.viewers(&access, |now| now.result_sets.get(&key).cloned());
                    let Ok(Some((revision, _))) = revision else {
                        return Ok(Some(f.reply(Err("QUEUE_CONFLICT"))));
                    };
                    let result = r.read_shared_result(store, &access, op, &revision).await;
                    if self.recheck(office, store, r, &access, None).await.is_err() {
                        return rejected();
                    }
                    if result.is_ok() && !r.result_set_current(store, &access, &revision) {
                        return Ok(Some(f.reply(Err("QUEUE_CONFLICT"))));
                    }
                    let same = self.viewers(&access, |now| {
                        now.result_sets
                            .get(&key)
                            .is_some_and(|(v, _)| *v == revision)
                    });
                    return Ok(Some(f.reply(
                        if same == Ok(true) && access.lease.live() && steady() < access.deadline {
                            result
                        } else {
                            Err("QUEUE_CONFLICT")
                        },
                    )));
                }
                Ok(Intent::Stop {
                    queue_version,
                    run_id,
                }) => {
                    let session = self.stop_session(office);
                    drop(state);
                    #[cfg(test)]
                    if STOP_EDGE
                        .try_with(|at| at.set(Some(StopEdge::Leased)))
                        .is_ok()
                    {
                        tokio::task::yield_now().await;
                    }
                    // Neither early exit reaches the final login check. Only retire the
                    // registration if its own account or epoch has also expired.
                    let Some(until) = access.stop_deadline() else {
                        #[cfg(test)]
                        let _ = STOP_EDGE.try_with(|at| at.set(Some(StopEdge::Missing)));
                        let _ = self.can_publish(socket);
                        return rejected();
                    };
                    let access = Access {
                        deadline: login_until.min(until),
                        ..access
                    };
                    // Bound both the pipe wait and the final login check. A timed-out caller
                    // drops the only strong stop grant; it never schedules an unbound retry.
                    let stop = async {
                        let result = r
                            .shared_stop(store, &access, queue_version, run_id, session)
                            .await;
                        self.recheck(office, store, r, &access, None)
                            .await
                            .map_err(|_| reject)?;
                        result
                    };
                    #[cfg(test)]
                    let _ =
                        STOP_EDGE.try_with(|at| at.set(Some(StopEdge::Waiting(access.deadline))));
                    let Ok(result) = tokio::time::timeout_at(access.deadline.into(), stop).await
                    else {
                        #[cfg(test)]
                        let _ = STOP_EDGE
                            .try_with(|at| at.set(Some(StopEdge::Elapsed(access.deadline))));
                        let _ = self.can_publish(socket);
                        return rejected();
                    };
                    return Ok(Some(f.reply(result)));
                }
                immediate => {
                    // Ordinary changes and capability consumption never await. The one task of a directory works on them
                    // one after the other, and the account cannot change meanwhile.
                    let result =
                        immediate.and_then(|op| self.change(store, r, &access, op, results));
                    drop(state);
                    result
                }
            }
        };
        if self.recheck(office, store, r, &access, None).await.is_err() {
            return Ok(Some(f.reply(Err(reject))));
        }
        Ok(Some(f.reply(result)))
    }

    /// The registered chat that a frame belongs to, as it was confirmed last. The mount is compared before the chat: after
    /// closing and opening a project again, the chat alone looks the same.
    fn routed(
        &self,
        socket: Uuid,
        proof: &RouteProof,
        route: &ChatRoute,
    ) -> Result<(QueueTarget, u64, Until)> {
        let now = self.opened(socket)?;
        let mount = now.mount.as_ref().ok_or(Issue::Stale)?;
        mount.proof.matches(proof)?;
        let probe = now.held(route.chat_area);
        let probe = probe.filter(|probe| probe.receipt.route == *route);
        probe
            .map(|probe| (probe.target, probe.version, probe.until))
            .ok_or(Issue::Stale)
    }

    /// The controller took this grant away. A late notice about an earlier opening is not about this one.
    fn withdrawn(&self, socket: Uuid, notice: &Revoked) -> Result<()> {
        self.names(socket, &notice.proof)?;
        if notice.computer_id != self.pin.identity.computer
            || notice.workspace_path != self.pin.path
        {
            return Err(Issue::Stale);
        }
        Ok(())
    }

    /// One of our frames was refused. Most codes concern that frame alone, and it is repeated or replaced in time. Only a
    /// refusal of the grant or of the mount itself ends this opening.
    fn ended_by(&self, socket: Uuid, refused: &Refused) -> Result<bool> {
        self.names(socket, refused.proof.as_ref().ok_or(Issue::Rejected)?)?;
        Ok(matches!(
            refused.code.as_str(),
            "STALE_MOUNT" | "STALE_OWNER" | "DIRECTORY_OWNED" | "RECEIVER_CONFLICT"
        ))
    }

    fn names(&self, socket: Uuid, proof: &RouteProof) -> Result<()> {
        let now = self.opened(socket)?;
        let mount = now.mount.as_ref().ok_or(Issue::Stale)?;
        Ok(mount.proof.matches(proof)?)
    }

    /// Check the original login, device, grant, project and both conversation bindings at
    /// each irreversible stop boundary. Never keep a login alive or wait on it under the slot.
    pub(super) fn stop_session(
        &self,
        office: &Office,
    ) -> impl Fn(&Store) -> crate::runtime::shared::StopLogin + Send + Sync + use<> {
        use crate::runtime::shared::StopLogin;
        let session = Arc::downgrade(&office.session);
        let pin = self.pin.clone();
        let authority = self.epoch.authority.clone();
        #[cfg(test)]
        let probe = crate::runtime::shared::stop_probe::ACTIVE
            .try_with(Arc::clone)
            .ok();
        move |store| {
            let Some(session) = session.upgrade() else {
                return StopLogin::Denied;
            };
            let Ok(state) = session.try_read() else {
                #[cfg(test)]
                if let Some(p) = &probe {
                    p.session_denials
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                return StopLogin::Busy(Box::pin(async move { drop(session.read().await) }));
            };
            let allowed = state.allowed.get(&pin.project);
            if allowed.is_some_and(|a| authority.ptr_eq(&Arc::downgrade(&a.rights)))
                && Pin::read(store, &state, pin.project).as_ref() == Ok(&pin)
            {
                StopLogin::Valid
            } else {
                StopLogin::Denied
            }
        }
    }

    /// An operation which has already reached a writer must never be resubmitted. Discard
    /// its response if its original login, grant, route or slot disappeared while waiting.
    async fn recheck(
        &self,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        a: &Access,
        preview: Option<&photos::Preview>,
    ) -> Result<()> {
        // The target may have changed while waiting for the session lock. Do not
        // reuse a pre-wait snapshot, or hold the session across queue I/O.
        let state = office.session.read().await;
        if self.original(store, &state).is_err() {
            self.disconnect(a.socket);
            return Err(Issue::Stale);
        }
        drop(state);
        let unchanged = preview.is_none_or(|p| p.current(store, r, a));
        if !r.matches_history_view(a.target) {
            // Another conversation took the place of this one. The other area has nothing to do with it.
            self.opened(a.socket)?.withdraw(a.target.chat_area);
            return Err(Issue::Stale);
        }
        // An expired area signal alone says nothing about the peer. Check
        // the common authority again after queue I/O before returning data.
        self.can_publish(a.socket)?;
        if !self.is_open(a.socket) || !a.lease.live() || !unchanged || steady() >= a.deadline {
            return Err(Issue::Stale);
        }
        Ok(())
    }
}

/// Free the message that a viewer was editing. Its last saved text stays. The reservation belongs to the queue and not to the
/// process of its CLI, which may have been started again since.
fn release(store: &Store, r: &Runtimes, (target, editor_id): Reserved) -> Result<()> {
    let now = r.outline(target.project_id, target.chat_area);
    let now = now.map(|outline| outline.target);
    let now = now.filter(|now| now.queue_id == target.queue_id);
    r.change_queue(
        store,
        now.unwrap_or(target),
        QueueAction::Detach { editor_id },
    )
    .map_err(|_| Issue::Unconfirmed)
}

/// Convert a strictly correlated question response to a positional native answer, never an Allow decision.
async fn answer_question(
    store: &Store,
    r: &Runtimes,
    a: &Access,
    asked: Option<(Execution, String)>,
    f: &OperationBody,
) -> Reply {
    let Some((owner, key)) = asked else {
        return Err("QUESTION_EXPIRED");
    };
    if f.notes.chars().count() > 4000 || !(1..=4).contains(&f.selections.len()) {
        return Err("INVALID_ANSWER");
    }
    let mut replies = Vec::new();
    for (index, s) in f.selections.iter().enumerate() {
        if s.selected.len() > 4 || s.text.chars().count() > 4000 {
            return Err("INVALID_ANSWER");
        }
        let mut custom = s.text.clone();
        if index + 1 == f.selections.len() && !f.notes.trim().is_empty() {
            custom.push('\n');
            custom.push_str(&f.notes);
        }
        replies.push(QuestionReply {
            index,
            choices: s.selected.clone(),
            custom,
        });
    }
    tokio::time::timeout_at(
        a.deadline.into(),
        r.shared_answer(store, a, owner, &key, replies),
    )
    .await
    .unwrap_or(Err("TARGET_UNAVAILABLE"))
}

impl Clients {
    /// A heartbeat may only extend the existing live signal, not issue a replacement.
    pub(super) fn extend(&self, target: QueueTarget, until: Until) -> Option<()> {
        let signal = self.sockets.get(&target.chat_area)?;
        if signal.queue != target.queue_id || signal.generation != target.generation {
            return None;
        }
        let mut previous = signal.until.lock().ok()?;
        if previous.past() {
            return None;
        }
        *previous = until;
        Some(())
    }

    /// Extend the same slot only on a timely, matching ACK. A missed window requires a new
    /// signal: holders of the previous weak reference must not regain dispatch rights.
    pub(super) fn acknowledge(&mut self, target: QueueTarget, until: Until) {
        if self.extend(target, until).is_some() {
            return;
        }
        self.approvals.remove(&target.chat_area);
        self.result_sets
            .retain(|(area, _), _| *area != target.chat_area);
        self.choices
            .retain(|(area, _), _| *area != target.chat_area);
        self.reviews
            .retain(|(area, _), _| *area != target.chat_area);
        self.sockets.insert(
            target.chat_area,
            Signal {
                queue: target.queue_id,
                generation: target.generation,
                until: Arc::new(Mutex::new(until)),
            },
        );
    }

    /// Nothing is allowed any more. Only what still has to be released stays.
    pub(super) fn end(&mut self) {
        *self = Self {
            editors: std::mem::take(&mut self.editors),
            ..Self::default()
        };
    }

    /// This area may not be used from a phone any more. The next registration starts anew.
    pub(super) fn end_area(&mut self, area: Area) {
        self.result_sets.retain(|(chat, _), _| *chat != area);
        self.reviews.retain(|(chat, _), _| *chat != area);
        self.choices.retain(|(chat, _), _| *chat != area);
        self.questions.remove(&area);
        self.approvals.remove(&area);
        self.sockets.remove(&area);
        self.deliveries.remove(area);
    }

    /// Exactly the questions of the last status may be answered.
    pub(super) fn ask(&mut self, area: Area, questions: Vec<Question>) {
        self.questions.insert(area, questions);
    }

    fn question(&self, area: Area, id: &str) -> Option<(Execution, String)> {
        let asked = self.questions.get(&area)?;
        let asked = asked.iter().find(|question| question.id == id)?;
        Some((asked.owner, asked.key.clone()))
    }

    /// A viewer has gone, and its name is never used again. Returns what it has reserved for editing.
    fn leave(&mut self, key: &(Area, String)) -> Option<Reserved> {
        let now = steady();
        self.gone.retain(|_, until| *until > now);
        self.gone.insert(key.clone(), now + FRESH);
        self.result_sets.remove(key);
        self.choices.remove(key);
        self.reviews.remove(key);
        self.editors.get(key).copied()
    }

    /// The controller sends a request to edit before the news that its viewer has left, but this side may get to the second
    /// one first. Then nobody would release the message any more.
    fn may_edit(&self, key: &(Area, String)) -> std::result::Result<(), &'static str> {
        if self.gone.contains_key(key) {
            return Err("STALE_TARGET");
        }
        let full = self.editors.len() >= 64 && !self.editors.contains_key(key);
        (!full).then_some(()).ok_or("BUSY")
    }

    /// Bind the validated correlation before a probe can time out. A later
    /// heartbeat must not turn a rejected, still-unexpired frame into a write.
    fn first_sight(&mut self, f: &OperationBody, deadline: Instant) -> bool {
        let now = steady();
        self.seen.retain(|_, expires| *expires > now);
        let correlation = (f.browser_id.clone(), f.request_id.clone());
        if self.seen.len() >= 4096 || self.seen.contains_key(&correlation) {
            return false;
        }
        self.seen.insert(correlation, deadline);
        true
    }

    /// Parse the allowlisted operation once; commands and unsupported media never fall through to direct send.
    fn parse(a: &Access, f: &Operation) -> std::result::Result<Intent, &'static str> {
        let mut value = f.body.queue.clone();
        let fields = value.as_object_mut().ok_or("INVALID_REQUEST")?;
        let read = fields.get("op").is_some_and(|v| v == "read");
        if !read
            && fields.remove("queueId").as_ref().and_then(Value::as_str)
                != Some(a.queue_id().as_str())
        {
            return Err("QUEUE_CONFLICT");
        }
        // A present cursor must be a protocol identifier. Serde Option alone would accept null.
        if matches!(
            fields.get("op").and_then(Value::as_str),
            Some("results" | "resultDetail")
        ) && fields
            .get("itemId")
            .is_some_and(|id| !id.as_str().is_some_and(identifier))
        {
            return Err("INVALID_REQUEST");
        }
        serde_json::from_value(value).map_err(|_| "INVALID_REQUEST")
    }
}

impl Registration {
    /// The capabilities of the viewers of this opening. The connection waits for this lock, so nobody holds it while a queue
    /// is read or written.
    fn viewers<T>(
        &self,
        a: &Access,
        work: impl FnOnce(&mut Clients) -> T,
    ) -> std::result::Result<T, &'static str> {
        let mut now = self.opened(a.socket).map_err(|_| "STALE_TARGET")?;
        // A delayed snapshot must not restore a departed viewer's rights, or
        // overwrite the review of the replacement generation in the same area.
        let key = (a.target.chat_area, a.viewer.clone());
        if !a.lease.live()
            || !now
                .held(key.0)
                .is_some_and(|p| p.target == a.target && !p.until.past())
            || now
                .clients
                .gone
                .get(&key)
                .is_some_and(|until| steady() < *until)
        {
            return Err("STALE_TARGET");
        }
        Ok(work(&mut now.clients))
    }

    fn change(&self, store: &Store, r: &Runtimes, a: &Access, op: Intent, results: bool) -> Reply {
        let key = (a.target.chat_area, a.viewer.clone());
        match op {
            Intent::Read {} => {
                let (mut body, claim) = r.shared_snapshot(store, a)?;
                if !results {
                    let fields = body["snapshot"]
                        .as_object_mut()
                        .ok_or("QUEUE_UNAVAILABLE")?;
                    fields.remove("resultCount");
                    fields.remove("resultSet");
                }
                let snap = &body["snapshot"];
                let row = &snap["items"][0];
                let review = claim.map(|claim| {
                    Some(Review {
                        target: a.target,
                        viewer: a.editor(),
                        item: serde_json::from_value(row["itemId"].clone()).ok()?,
                        version: snap["version"].as_u64()?,
                        revision: row["revision"].as_u64()?,
                        claim,
                        sent: steady(),
                    })
                });
                let set = snap["resultSet"].as_str().map(str::to_owned);
                self.viewers(a, |now| {
                    now.result_sets.remove(&key);
                    if let Some(revision) = set {
                        let at = steady();
                        if now.result_sets.len() >= 64 {
                            now.result_sets.retain(|_, (_, seen)| *seen + FRESH > at);
                            if now.result_sets.len() >= 64
                                && let Some(oldest) = now
                                    .result_sets
                                    .iter()
                                    .min_by_key(|(_, (_, when))| *when)
                                    .map(|(k, _)| k.clone())
                            {
                                now.result_sets.remove(&oldest);
                            }
                        }
                        now.result_sets.insert(key.clone(), (revision, at));
                    }
                    now.reviews.remove(&key);
                    if let Some(review) = review {
                        now.reviews.insert(key, review.ok_or("QUEUE_UNAVAILABLE")?);
                    }
                    Ok(body)
                })?
            }
            Intent::Submit {
                submission_id,
                draft_revision,
                prompt,
            } if identifier(&submission_id) => r.shared_send(
                store,
                a,
                submission_id,
                draft_revision,
                prompt,
                Origin::Mobile(Photos::default()),
            ),
            Intent::Lookup { submission_id } if identifier(&submission_id) => {
                r.shared_read(store, a, Some(&submission_id))
            }
            Intent::Submit { .. } | Intent::Lookup { .. } => Err("INVALID_REQUEST"),
            Intent::Models {} => {
                self.viewers(a, |now| {
                    now.choices
                        .retain(|_, options| options.iter().any(Choice::fresh));
                    now.choices.remove(&key);
                    (now.choices.len() < 64).then_some(()).ok_or("BUSY")
                })??;
                let mut tokens = Vec::new();
                let body = r.shared_models(store, a, &mut tokens)?;
                self.viewers(a, |now| now.choices.insert(key, tokens))?;
                Ok(body)
            }
            Intent::SetModel {
                queue_version,
                model_key,
            } => {
                let offered = self.viewers(a, |now| now.choices.remove(&key))?;
                let selected = offered
                    .and_then(|v| v.into_iter().find(|c| c.key == model_key))
                    .ok_or("QUEUE_CONFLICT")?;
                r.shared_model_save(store, a, queue_version, selected)
            }
            Intent::StopItem {
                item_id,
                item_revision,
                queue_version,
            }
            | Intent::ReviewResume {
                item_id,
                item_revision,
                queue_version,
                ..
            }
            | Intent::ReviewStop {
                item_id,
                item_revision,
                queue_version,
                ..
            } => {
                let expected = match op {
                    Intent::ReviewStop { review_id, .. }
                    | Intent::ReviewResume { review_id, .. } => Some(review_id),
                    _ => None,
                };
                let proof = self.viewers(a, |now| now.reviews.remove(&key))?;
                let proof = proof.ok_or("QUEUE_CONFLICT")?;
                if steady() >= proof.sent + FRESH
                    || proof.target != a.target
                    || proof.viewer != a.editor()
                    || proof.item != item_id
                    || proof.revision != item_revision
                    || proof.version != queue_version
                    || proof.claim.review_id() != expected
                {
                    return Err("QUEUE_CONFLICT");
                }
                r.shared_logical(store, a, op, proof.claim)
            }
            Intent::Begin { .. } => {
                self.viewers(a, |now| now.may_edit(&key))??;
                let reply = r.shared_change(store, a, op)?;
                let kept = self.viewers(a, |now| {
                    now.editors.insert(key, (a.target, a.editor()));
                });
                if kept.is_err() {
                    // The opening ended just now, so nobody else would release the message.
                    let _ = release(store, r, (a.target, a.editor()));
                }
                kept.map(|()| reply)
            }
            _ => r.shared_change(store, a, op),
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum StopEdge {
    Leased,
    Missing,
    Waiting(Instant),
    Elapsed(Instant),
}

// Observe the real deadline and lock handoff without extending either lifetime.
#[cfg(test)]
tokio::task_local! {
    pub(super) static STOP_EDGE: std::cell::Cell<Option<StopEdge>>;
    pub(super) static LOGIN_WAIT: std::cell::Cell<Option<(Instant, bool)>>;
}

#[cfg(test)]
impl Clients {
    pub(super) fn has_review(&self, a: &Access) -> bool {
        self.reviews
            .get(&(a.target.chat_area, a.viewer.clone()))
            .is_some_and(|r| r.target == a.target && r.viewer == a.editor())
    }

    pub(super) fn viewer_evidence(&self, a: &Access, frame: &Value) -> (bool, Option<Instant>) {
        let key = (a.target.chat_area, a.viewer.clone());
        let editing = self.editors.get(&key).is_some_and(|(target, editor)| {
            target.project_id == a.target.project_id
                && target.generation == a.target.generation
                && target.queue_id == a.target.queue_id
                && *editor == a.editor()
        });
        let request = frame["requestId"].as_str().unwrap();
        (
            editing,
            self.seen.get(&(a.viewer.clone(), request.into())).copied(),
        )
    }
}

/// A live heartbeat can keep already accepted work eligible without a phone. It must never revive
/// rights after the registration expired, the local driver changed, or the account signed out.
#[cfg(test)]
#[test]
fn only_unbroken_heartbeats_renew_dispatch() {
    let mut clients = Clients::default();
    let mut target = QueueTarget {
        project_id: Uuid::new_v4(),
        chat_area: Area::Main,
        generation: 1,
        queue_id: Uuid::new_v4(),
    };
    let [half, whole] = [FRESH / 2, FRESH].map(Until::after);
    clients.acknowledge(target, half);
    let [grant, link] = [Arc::new(()), Arc::new(())];
    let lease = Lease {
        scope: "fixture".into(),
        provenance: None,
        account: Arc::downgrade(&grant),
        link: Arc::downgrade(&link),
        expires: u64::MAX,
        connection: Arc::downgrade(&clients.sockets[&target.chat_area].until),
    };
    clients.acknowledge(target, whole);
    assert!(lease.live());
    let until = clients.sockets[&target.chat_area].until.clone();
    assert_eq!(*until.lock().unwrap(), whole);
    *until.lock().unwrap() = Until::after(Duration::ZERO);
    drop(until);
    assert!(!lease.live());
    clients.acknowledge(target, whole);
    assert!(!lease.live());
    let mut current = Lease {
        connection: Arc::downgrade(&clients.sockets[&target.chat_area].until),
        ..lease
    };
    assert!(current.live());
    target.generation += 1;
    clients.acknowledge(target, whole);
    assert!(!current.live());
    current.connection = Arc::downgrade(&clients.sockets[&target.chat_area].until);
    assert!(current.live());
    drop(grant);
    assert!(!current.live());
}
