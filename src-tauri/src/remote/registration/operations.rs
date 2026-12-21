//! Authenticated transport boundary. No UI command can inject queue frames or grant a desktop share.
mod photos;
use super::*;
use crate::runtime::{
    Execution, QuestionReply, QueueAction,
    shared::{Access, Choice, Intent, Origin, Photos, Reply, authorization_deadline},
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

/// Only controller-forwarded fields are accepted. Neither a cookie nor an IPC identity is a route.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Frame {
    #[serde(rename = "type")]
    kind: String,
    computer_id: String,
    workspace_path: String,
    chat_area: Area,
    conversation_id: String,
    target: String,
    target_version: u64,
    epoch: String,
    browser_id: String,
    #[serde(default)]
    request_id: String,
    #[serde(default)]
    relay_id: String,
    #[serde(default)]
    deadline: u64,
    #[serde(default)]
    identity_version: u64,
    #[serde(default)]
    queue: Value,
    #[serde(default)]
    question_id: String,
    #[serde(default)]
    selections: Vec<Selection>,
    #[serde(default)]
    notes: String,
}

/// A remote answer supplies only indices into the local question and optional user-entered text.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    selected: Vec<usize>,
    #[serde(default)]
    text: String,
}

/// Scope destructive orphan handling to a previously advertised revision and original execution.
struct Review {
    item: Uuid,
    revision: u64,
    version: u64,
    claim: crate::runtime::shared::Logical,
    sent: Instant,
}

/// The sender holds the only strong clock between heartbeats. A queue or generation change
/// replaces the clock, so a new registration cannot authorize old, disconnected work.
struct Signal {
    queue: Uuid,
    generation: u64,
    until: Arc<std::sync::Mutex<Instant>>,
}

/// Session-local capabilities. No prompts, answers, credentials or queue snapshots are cached here.
#[derive(Default)]
pub(super) struct Clients {
    pub(super) deliveries: super::reports::Deliveries,
    sockets: HashMap<Area, Signal>,
    seen: HashMap<(String, String), Instant>,
    choices: HashMap<(Area, String), Vec<Choice>>,
    reviews: HashMap<(Area, String), Review>,
    editors: HashMap<(Area, String), (QueueTarget, Uuid)>,
    questions: HashMap<Area, Vec<(Execution, String, String)>>,
}

/// Reject empty, oversized and non-opaque command identifiers before indexing or echoing them.
fn identifier(value: &str) -> bool {
    (16..=80).contains(&value.len()) && opaque(value)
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
        .then(|| Instant::now() + Duration::from_millis(left))
}

impl Frame {
    /// Never echo an unvalidated payload. Only correlation metadata and the adjudicated result leave the host.
    fn reply(&self, answer: bool, result: Reply) -> Value {
        let mut out = json!({"type":if answer {"question.answered"} else {"queue.reply"},
            "computerId":self.computer_id,"workspacePath":self.workspace_path,"chatArea":self.chat_area,
            "conversationId":self.conversation_id,"target":self.target,"targetVersion":self.target_version,
            "epoch":self.epoch,"browserId":self.browser_id,"requestId":self.request_id,"code":""});
        if answer {
            out["questionId"] = json!(self.question_id);
        } else {
            out["relayId"] = json!(self.relay_id);
        }
        match result {
            Ok(payload) if !answer => out["queue"] = payload,
            Ok(_) => (),
            Err(code) => out["code"] = json!(code),
        }
        out
    }

    /// Match the active registration without borrowing a route from whichever area is currently selected.
    fn matches(&self, receipt: &Receipt) -> bool {
        self.computer_id == receipt.computer_id
            && self.workspace_path == receipt.workspace_path
            && self.chat_area == receipt.chat_area
            && self.conversation_id == receipt.conversation_id
            && self.target == receipt.target
            && self.target_version == receipt.target_version
            && self.epoch == receipt.epoch
    }
}

impl Pin {
    /// Stable, non-secret queue scope changes with the account, computer, directory or area, not with a socket.
    pub(super) fn scope(&self, t: QueueTarget) -> String {
        let b = self.binding(t.chat_area);
        digest(
            json!([
                self.account,
                self.computer,
                self.identity_version,
                self.project,
                self.path,
                b.area,
                b.conversation,
                b.target,
                b.version,
                t.queue_id
            ])
            .to_string()
            .as_bytes(),
        )
    }
}

impl Registration {
    /// Issue a short-lived, non-serializable proof to the native queue, never to a renderer or browser.
    pub(super) fn lease(
        &self,
        state: &Session,
        target: QueueTarget,
        sent: Instant,
    ) -> Result<Lease> {
        self.epoch.check(state)?;
        let signal = self
            .clients
            .sockets
            .get(&target.chat_area)
            .ok_or(Issue::Stale)?;
        let user = state.user.as_ref().ok_or(Issue::Expired)?;
        if signal.queue != target.queue_id
            || signal.generation != target.generation
            || signal
                .until
                .lock()
                .map_err(|_| Issue::Stale)?
                .ne(&(sent + FRESH))
        {
            return Err(Issue::Stale);
        }
        let lease = Lease {
            scope: self.pin.scope(target),
            account: Arc::downgrade(&state.authority),
            connection: Arc::downgrade(&signal.until),
            expires: user.expires_at,
        };
        if !lease.live() {
            return Err(Issue::Expired);
        }
        Ok(lease)
    }

    /// Publish only a checked, shared run's ID and bounded question options. Permissions and private
    /// prompts stay local. Idle is explicitly non-generating so the controller can distinguish stopItem.
    pub(super) fn publish_controls(
        &mut self,
        store: &Store,
        r: &Runtimes,
        t: QueueTarget,
        state: &State,
        frame: &mut Value,
    ) -> Result<()> {
        self.clients.questions.remove(&t.chat_area);
        // A running private or unconfirmed turn must not advertise an idle composer. Omit the
        // optional composer flag so the controller uses isRunning and cannot offer direct send.
        if state.status != Status::Running {
            frame["isGenerating"] = json!(false);
        }
        if frame["remoteQueueV1"] != true {
            self.clients.sockets.remove(&t.chat_area);
            self.clients.deliveries.remove(t.chat_area);
            return Ok(());
        }
        if state.status != Status::Running {
            return Ok(());
        }
        let Some(owner) = state.execution else {
            return Err(Issue::Stale);
        };
        let scope = self.pin.scope(t);
        if r.shared_status_owner(store, t, &scope, state.queue_version)
            .map_err(|_| Issue::Stale)?
            != Some(owner)
        {
            return Ok(());
        }
        frame["isGenerating"] = json!(true);
        frame["runId"] = json!(owner.execution_id);
        let mut prompts = Vec::new();
        for (key, questions) in r.shared_questions(owner) {
            let id = digest(
                json!([scope, owner.execution_id, key])
                    .to_string()
                    .as_bytes(),
            );
            self.clients
                .questions
                .entry(t.chat_area)
                .or_default()
                .push((owner, key, id.clone()));
            prompts.push(json!({"id":id,"questions":questions}));
        }
        frame["questions"] = json!(prompts);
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
        let state = office.session.lock().await;
        let socket = self.socket.ok_or(Issue::Offline)?;
        let probe = self.probes.get(&t.chat_area).ok_or(Issue::Stale)?;
        if office.disabled
            || !self.confirmed(socket, t, probe.version)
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
            lease: self.lease(&state, t, probe.sent)?,
            viewer: "desktop".into(),
            socket,
            deadline: probe.sent + FRESH,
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

    /// Revoke per-viewer keys and release only that connection's editing handles, preserving the last saved payload.
    pub fn release_viewers(&mut self, store: &Store, r: &Runtimes, socket: Uuid) -> Result<()> {
        if self.socket != Some(socket) {
            return Err(Issue::Stale);
        }
        let editors = std::mem::take(&mut self.clients.editors);
        self.disconnect(socket);
        let mut failed = false;
        for (_, (target, editor_id)) in editors {
            failed |= r
                .change_queue(store, target, QueueAction::Detach { editor_id })
                .is_err();
        }
        if failed {
            Err(Issue::Unconfirmed)
        } else {
            Ok(())
        }
    }

    /// Handle an authenticated controller frame only on its original live socket. Validate the full
    /// route and account before touching a queue. Reject repeated requests instead of replaying writes.
    pub async fn handle(
        &mut self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        raw: &[u8],
    ) -> Result<Option<Value>> {
        if office.disabled || !self.checked || self.socket != Some(socket) {
            return Err(Issue::Disabled);
        }
        if raw.len() > 96 * 1024 {
            return Err(Issue::Invalid);
        }
        // Delivery receipts are host-only frames. Never parse them as viewer operations or
        // respond to them with queue.reply. Legacy run.saved cannot consume a queue event.
        if let Ok(ack) = serde_json::from_slice::<super::reports::Saved>(raw) {
            self.accept_saved(socket, office, store, r, ack).await?;
            return Ok(None);
        }
        let f: Frame = serde_json::from_slice(raw).map_err(|_| Issue::Invalid)?;
        let answer = f.kind == "question.answer";
        let detach = f.kind == "queue.detach";
        let preview = f.kind == "queue.preview";
        if !(answer || detach || preview || f.kind == "queue.request")
            || !identifier(&f.browser_id)
            || (!detach && !identifier(&f.request_id))
            || (!answer && !detach && !identifier(&f.relay_id))
        {
            return Err(Issue::Invalid);
        }
        let hello = self.hello.as_ref().ok_or(Issue::Stale)?;
        let probe = self.probes.get(&f.chat_area).ok_or(Issue::Stale)?;
        let target = probe.target;
        if !f.matches(&probe.receipt) || f.epoch != hello.epoch {
            return Err(Issue::Stale);
        }
        let key = (f.chat_area, f.browser_id.clone());
        if detach {
            self.clients.choices.remove(&key);
            self.clients.reviews.remove(&key);
            if let Some((target, editor_id)) = self.clients.editors.remove(&key) {
                r.change_queue(store, target, QueueAction::Detach { editor_id })
                    .map_err(|_| Issue::Unconfirmed)?;
            }
            return Ok(None);
        }
        let reject = if answer {
            "QUESTION_EXPIRED"
        } else {
            "STALE_TARGET"
        };
        let models = hello.remote_models;
        let sent = probe.sent;
        let version = probe.version;
        let rejected = || Ok((!preview).then(|| f.reply(answer, Err(reject))));
        // A local timeout is not evidence of logout. Even without the session
        // lock we can independently detect a fenced epoch or expired account.
        if self.can_publish().is_err()
            || (!answer && f.identity_version != self.pin.identity_version)
        {
            return rejected();
        }
        let Some(deadline) = limit(f.deadline) else {
            return rejected();
        };
        // Bind the validated correlation before a probe can time out. A later
        // heartbeat must not turn a rejected, still-unexpired frame into a write.
        let now = Instant::now();
        self.clients.seen.retain(|_, expires| *expires > now);
        let correlation = (f.browser_id.clone(), f.request_id.clone());
        if self.clients.seen.len() >= 4096 || self.clients.seen.contains_key(&correlation) {
            return rejected();
        }
        self.clients.seen.insert(correlation, deadline);
        if !self.confirmed(socket, target, version) {
            return rejected();
        }
        // The earliest deadline bounds the wait, not the scope of revocation.
        let Some(login_until) = authorization_deadline(deadline, sent + FRESH, self.expires) else {
            let _ = self.can_publish();
            return rejected();
        };
        #[cfg(test)]
        let _ = LOGIN_WAIT.try_with(|at| at.set(Some((login_until, false))));
        let Ok(state) = tokio::time::timeout_at(login_until.into(), office.session.lock()).await
        else {
            let _ = self.can_publish();
            return rejected();
        };
        #[cfg(test)]
        let _ = LOGIN_WAIT.try_with(|at| at.set(Some((login_until, true))));
        // Check the original binding even when the mutex and timer are both ready.
        if self.original(store, &state).is_err() {
            self.invalidate();
            return rejected();
        }
        if self.can_publish().is_err() || Instant::now() >= login_until {
            return rejected();
        }
        // A signal may expire after confirmation but before lease acquisition.
        let Ok(lease) = self.lease(&state, target, sent) else {
            let _ = self.can_publish();
            return rejected();
        };
        let access = Access {
            target,
            lease,
            viewer: f.browser_id.clone(),
            socket,
            deadline,
            models,
        };
        if preview {
            let (user, machine) = credentials(&state)?;
            let request = office
                .service
                .queue_image(user, machine, &f.relay_id, None)?;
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
            self.clients.answer(store, r, &access, &f).await
        } else if f.queue.get("images").is_some() {
            // Do not block revocation during network reads. Revalidate the original account and
            // registration after transfer and before entering the same native FIFO writer.
            drop(state);
            self.with_photos(office, store, r, &access, &f).await
        } else {
            match Clients::parse(&access, &f) {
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
                        let _ = self.can_publish();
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
                        let _ = self.can_publish();
                        return rejected();
                    };
                    return Ok(Some(f.reply(false, result)));
                }
                immediate => {
                    // Ordinary changes and capability consumption are serialized and never await.
                    let result =
                        immediate.and_then(|op| self.clients.queue(store, r, &access, &f, op));
                    drop(state);
                    result
                }
            }
        };
        if self.recheck(office, store, r, &access, None).await.is_err() {
            return Ok(Some(f.reply(answer, Err(reject))));
        }
        Ok(Some(f.reply(answer, result)))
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
            let Ok(state) = session.try_lock() else {
                #[cfg(test)]
                if let Some(p) = &probe {
                    p.session_denials
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                return StopLogin::Busy(Box::pin(async move { drop(session.lock().await) }));
            };
            if authority.ptr_eq(&Arc::downgrade(&state.authority))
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
        &mut self,
        office: &Office,
        store: &Store,
        r: &Runtimes,
        a: &Access,
        preview: Option<&photos::Preview>,
    ) -> Result<()> {
        // The target may have changed while waiting for the session lock. Do not
        // reuse a pre-wait snapshot, or hold the session across queue I/O.
        let state = office.session.lock().await;
        if self.original(store, &state).is_err() || self.socket != Some(a.socket) {
            self.invalidate();
            return Err(Issue::Stale);
        }
        drop(state);
        let unchanged = preview.is_none_or(|p| p.current(store, r, a));
        if !r.matches_history_view(a.target) {
            self.invalidate();
            return Err(Issue::Stale);
        }
        // An expired area signal alone says nothing about the peer. Check
        // the common authority again after queue I/O before returning data.
        self.can_publish()?;
        if !a.lease.live() || !unchanged || Instant::now() >= a.deadline {
            return Err(Issue::Stale);
        }
        Ok(())
    }
}

impl Clients {
    /// Extend the same slot only on a timely, matching ACK. A missed window requires a new
    /// signal: holders of the previous weak reference must not regain dispatch rights.
    pub(super) fn acknowledge(&mut self, target: QueueTarget, sent: Instant) {
        let expires = sent + FRESH;
        if let Some(signal) = self.sockets.get(&target.chat_area)
            && signal.queue == target.queue_id
            && signal.generation == target.generation
            && let Ok(mut previous) = signal.until.lock()
            && *previous > Instant::now()
        {
            *previous = expires;
            return;
        }
        self.choices
            .retain(|(area, _), _| *area != target.chat_area);
        self.reviews
            .retain(|(area, _), _| *area != target.chat_area);
        self.sockets.insert(
            target.chat_area,
            Signal {
                queue: target.queue_id,
                generation: target.generation,
                until: Arc::new(std::sync::Mutex::new(expires)),
            },
        );
    }

    /// Convert a strictly correlated question response to a positional native answer, never an Allow decision.
    async fn answer(&self, store: &Store, r: &Runtimes, a: &Access, f: &Frame) -> Reply {
        let Some((owner, key, _)) = self
            .questions
            .get(&f.chat_area)
            .and_then(|qs| qs.iter().find(|(_, _, id)| *id == f.question_id))
        else {
            return Err("QUESTION_EXPIRED");
        };
        if !f.queue.is_null()
            || f.notes.chars().count() > 4000
            || !(1..=4).contains(&f.selections.len())
        {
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
            r.shared_answer(store, a, *owner, key, replies),
        )
        .await
        .unwrap_or(Err("TARGET_UNAVAILABLE"))
    }

    /// Parse the allowlisted operation once; commands and unsupported media never fall through to direct send.
    fn parse(a: &Access, f: &Frame) -> std::result::Result<Intent, &'static str> {
        let mut value = f.queue.clone();
        let fields = value.as_object_mut().ok_or("INVALID_REQUEST")?;
        if !f.question_id.is_empty() || !f.selections.is_empty() || !f.notes.is_empty() {
            return Err("INVALID_REQUEST");
        }
        let read = fields.get("op").is_some_and(|v| v == "read");
        if !read
            && fields.remove("queueId").as_ref().and_then(Value::as_str)
                != Some(a.queue_id().as_str())
        {
            return Err("QUEUE_CONFLICT");
        }
        serde_json::from_value(value).map_err(|_| "INVALID_REQUEST")
    }

    fn queue(&mut self, store: &Store, r: &Runtimes, a: &Access, f: &Frame, op: Intent) -> Reply {
        let key = (f.chat_area, f.browser_id.clone());
        match op {
            Intent::Read {} => {
                let (body, claim) = r.shared_snapshot(store, a)?;
                self.reviews.remove(&key);
                let snap = &body["snapshot"];
                let row = &snap["items"][0];
                if let Some(claim) = claim {
                    self.reviews.insert(
                        key,
                        Review {
                            item: serde_json::from_value(row["itemId"].clone())
                                .map_err(|_| "QUEUE_UNAVAILABLE")?,
                            version: snap["version"].as_u64().ok_or("QUEUE_UNAVAILABLE")?,
                            revision: row["revision"].as_u64().ok_or("QUEUE_UNAVAILABLE")?,
                            claim,
                            sent: Instant::now(),
                        },
                    );
                }
                Ok(body)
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
                if self.choices.len() >= 64 && !self.choices.contains_key(&key) {
                    return Err("BUSY");
                }
                self.choices.remove(&key);
                let mut tokens = Vec::new();
                let body = r.shared_models(store, a, &mut tokens)?;
                self.choices.insert(key, tokens);
                Ok(body)
            }
            Intent::SetModel {
                queue_version,
                model_key,
            } => {
                let selected = self
                    .choices
                    .remove(&key)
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
                let proof = self.reviews.remove(&key).ok_or("QUEUE_CONFLICT")?;
                if proof.sent.elapsed() >= FRESH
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
                if self.editors.len() >= 64 && !self.editors.contains_key(&key) {
                    return Err("BUSY");
                }
                let reply = r.shared_change(store, a, op)?;
                self.editors.insert(key, (a.target, a.editor()));
                Ok(reply)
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
            .contains_key(&(a.target.chat_area, a.viewer.clone()))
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
    let now = Instant::now();
    clients.acknowledge(target, now - FRESH / 2);
    let grant = Arc::new(());
    let lease = Lease {
        scope: "fixture".into(),
        account: Arc::downgrade(&grant),
        expires: u64::MAX,
        connection: Arc::downgrade(&clients.sockets[&target.chat_area].until),
    };
    clients.acknowledge(target, now);
    assert!(lease.live());
    assert_eq!(
        *clients.sockets[&target.chat_area].until.lock().unwrap(),
        now + FRESH
    );
    *clients.sockets[&target.chat_area].until.lock().unwrap() = now;
    assert!(!lease.live());
    clients.acknowledge(target, Instant::now());
    assert!(!lease.live());
    let mut current = Lease {
        connection: Arc::downgrade(&clients.sockets[&target.chat_area].until),
        ..lease
    };
    assert!(current.live());
    target.generation += 1;
    clients.acknowledge(target, Instant::now());
    assert!(!current.live());
    current.connection = Arc::downgrade(&clients.sockets[&target.chat_area].until);
    assert!(current.live());
    drop(grant);
    assert!(!current.live());
}
