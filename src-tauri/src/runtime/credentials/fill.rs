//! A pending fill is owned by the original execution. No secret ever enters its state.
use super::{Claim, Reply};
use crate::runtime::{Execution, Failure, Instance, Runtimes};
use crate::storage::{
    Area,
    credentials::{Fault, Fields, Input},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const LIFETIME: Duration = Duration::from_secs(240);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FillRequest {
    pub request_id: Uuid,
    pub owner: Execution,
    pub queue_id: Uuid,
    pub context_generation: u64,
    pub revision: Uuid,
    pub expires_at: u64,
    pub fields: Fields,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum FillDecision {
    Cancel {},
    Save { fields: Fields, value: Input },
}

pub(in crate::runtime) struct Fill {
    view: FillRequest,
    /// Initial commit revision, allocated with this operation and never taken from the form.
    operation: Uuid,
    claim: Claim,
    call: String,
    model: Uuid,
    reply: Reply,
    deadline: Instant,
    wake: tokio::sync::broadcast::Sender<Uuid>,
    // Dropping the sender releases the timeout worker immediately, including on shutdown.
    _lifetime: std::sync::mpsc::Sender<()>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(u64::MAX, |t| t.as_millis() as u64)
}

impl Fill {
    pub(in crate::runtime) fn model_request(&self) -> Uuid {
        self.model
    }

    #[cfg(test)]
    pub(in crate::runtime) fn operation(&self) -> Uuid {
        self.operation
    }

    #[cfg(test)]
    pub(in crate::runtime) fn elapse(&mut self) {
        self.deadline = Instant::now();
    }

    fn expired(&self) -> bool {
        Instant::now() >= self.deadline || now() >= self.view.expires_at
    }
}

impl Drop for Fill {
    fn drop(&mut self) {
        let _ = self.wake.send(self.view.request_id);
    }
}

pub(super) fn prefill(input: &Value) -> Option<Fields> {
    let mut fields = Fields::deserialize(input).ok()?;
    fields.validate().ok()?;
    Some(fields)
}

fn result(value: Value, error: bool) -> Value {
    json!({"isError":error,"content":[{"type":"text","text":value.to_string()}]})
}

fn refusal(reason: &str) -> Value {
    result(json!({"error":reason,"retryAutomatic":false}), true)
}

impl Reply {
    pub(super) fn send(&self, area: &Instance, value: Value) -> Result<(), Failure> {
        let frame = json!({"type":"control_response","response":{"subtype":"success",
            "request_id":self.request,"response":{"mcp_response":{"jsonrpc":"2.0","id":self.rpc,"result":value}}}});
        let owner = area.stream.as_ref().ok_or(Failure::Exited)?.owner;
        area.process
            .as_ref()
            .ok_or(Failure::Exited)?
            .respond(owner, frame)
    }
}

impl Instance {
    fn fill_wait(&mut self) {
        if let Some(stream) = &mut self.stream {
            self.wait = stream.wait_kind();
            if let Some(clock) = &mut stream.clock {
                clock.wait(self.wait);
            }
        }
    }

    pub(super) fn start_fill(
        &mut self,
        claim: Claim,
        id: &str,
        input: &Value,
        reply: Reply,
        stamp: Option<&str>,
    ) -> Option<Value> {
        let Some(fields) = prefill(input) else {
            return Some(refusal("invalidRequest"));
        };
        let Some(stream) = self.stream.as_ref() else {
            return Some(refusal(super::DENIED));
        };
        if stream.fill.is_some() {
            return Some(refusal("requestPending"));
        }
        let Some(model) = stream.trace.call(id) else {
            return Some(refusal(super::DENIED));
        };
        let Some(store) = self.driver.as_ref() else {
            return Some(refusal("unavailable"));
        };
        let revision = match store.credential_list_at(claim.owner.project_id, stamp) {
            Ok(list) => list.revision,
            Err(Fault::Locked) => return Some(refusal("locked")),
            Err(Fault::StaleRevision) => return Some(refusal("staleRevision")),
            Err(Fault::RestoreRequired) => return Some(refusal("restoreRequired")),
            Err(_) => return Some(refusal("unavailable")),
        };
        let request_id = Uuid::new_v4();
        let deadline = Instant::now() + LIFETIME;
        let view = FillRequest {
            request_id,
            owner: claim.owner,
            queue_id: claim.queue,
            context_generation: claim.context,
            revision,
            expires_at: now().saturating_add(LIFETIME.as_millis() as u64),
            fields,
        };
        let (keep, done) = std::sync::mpsc::channel();
        let slot = self.slot.clone();
        // The pipe reader must remain available for stop, withdrawal and other tools. This
        // worker holds neither an area/store lock nor a strong reference to the instance.
        if std::thread::Builder::new()
            .name("credential-deadline".into())
            .spawn(move || {
                if done.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    && let Some(slot) = slot.upgrade()
                    && let Ok(mut area) = slot.lock()
                {
                    area.expire_fill(request_id);
                }
            })
            .is_err()
        {
            return Some(refusal("unavailable"));
        }
        let wake = store.credential_requests.clone();
        self.stream.as_mut().expect("validated stream").fill = Some(Fill {
            view,
            operation: Uuid::new_v4(),
            claim,
            call: id.to_owned(),
            model,
            reply,
            deadline,
            wake: wake.clone(),
            _lifetime: keep,
        });
        self.fill_wait();
        let _ = wake.send(request_id);
        None
    }

    fn take_fill(&mut self) -> Option<Fill> {
        let fill = self.stream.as_mut()?.fill.take()?;
        self.fill_wait();
        Some(fill)
    }

    fn complete_fill(&mut self, fill: Fill, response: Value) -> Result<(), Fault> {
        if !self.matches(fill.claim.owner) || self.interrupt.is_some() {
            return Err(Fault::RequestExpired);
        }
        if fill.reply.send(self, response).is_err() {
            self.fail(Failure::Exited);
            return Err(Fault::DeliveryFailed);
        }
        Ok(())
    }

    fn expire_fill(&mut self, id: Uuid) {
        if self
            .stream
            .as_ref()
            .and_then(|s| s.fill.as_ref())
            .is_some_and(|f| f.view.request_id == id)
            && let Some(fill) = self.take_fill()
        {
            let _ = self.complete_fill(fill, refusal("requestExpired"));
        }
    }

    /// A cancellation is already the terminal RPC response from the caller's perspective.
    pub(in crate::runtime) fn withdraw_fill(&mut self, id: &Value, rpc: bool) {
        if self
            .stream
            .as_ref()
            .and_then(|s| s.fill.as_ref())
            .is_some_and(|f| {
                if rpc {
                    f.reply.rpc == *id
                } else {
                    f.reply.request == *id
                }
            })
        {
            self.take_fill();
        }
    }

    pub(in crate::runtime) fn cancel_fill(&mut self) {
        if let Some(fill) = self.take_fill() {
            let _ = self.complete_fill(fill, refusal("cancelled"));
        }
    }

    fn valid_fill(&self, fill: &Fill) -> bool {
        self.current_credential_claim(&fill.claim)
            && self
                .stream
                .as_ref()
                .is_some_and(|stream| stream.current_call(&fill.call, fill.model))
    }

    // The other area may have committed since this form was opened. Never rebase an old draft.
    fn pending_fill(&mut self) -> Option<FillRequest> {
        let view = self.live_fill()?;
        let current = self.driver.as_ref()?.credential_list(view.owner.project_id);
        let reason = match current {
            Ok(list) if list.revision == view.revision => return Some(view),
            Ok(_) => "staleRevision",
            Err(Fault::Locked) => "locked",
            Err(_) => "unavailable",
        };
        if let Some(fill) = self.take_fill() {
            let _ = self.complete_fill(fill, refusal(reason));
        }
        None
    }

    fn live_fill(&mut self) -> Option<FillRequest> {
        let fill = self.stream.as_ref()?.fill.as_ref()?;
        if fill.expired() || !self.valid_fill(fill) {
            self.expire_fill(fill.view.request_id);
            return None;
        }
        Some(fill.view.clone())
    }

    fn resolve_fill(
        &mut self,
        id: Uuid,
        revision: Uuid,
        decision: FillDecision,
    ) -> Result<(), Fault> {
        let view = self
            .live_fill()
            .filter(|f| f.request_id == id)
            .ok_or(Fault::RequestExpired)?;
        if view.revision != revision {
            return Err(Fault::StaleRevision);
        }
        let fill = self
            .stream
            .as_ref()
            .and_then(|s| s.fill.as_ref())
            .ok_or(Fault::RequestExpired)?;
        if !self.credential_queue_current(&fill.claim) {
            self.expire_fill(id);
            return Err(Fault::RequestExpired);
        }
        let response = match decision {
            FillDecision::Cancel {} => refusal("cancelled"),
            FillDecision::Save { fields, value } => {
                let store = self.driver.as_ref().ok_or(Fault::Unavailable)?;
                let saved_id = fields.id.clone();
                // Allocate the operation witness before publication. A lost response is reconciled
                // by the initial row revision, never by creating another item with the same name.
                let operation = fill.operation;
                let saved = store.edit_credentials(view.owner.project_id, revision, |rows| {
                    if fill.expired() {
                        return Err(Fault::RequestExpired);
                    }
                    rows.create_from_fill(revision, fields, value, operation)
                });
                match saved {
                    Ok(list) => {
                        let Some(row) = list
                            .rows
                            .iter()
                            .find(|r| r.fields.id == saved_id && r.revision == operation)
                        else {
                            if let Some(fill) = self.take_fill() {
                                self.complete_fill(fill, refusal("outcomeUnknown"))?;
                            }
                            return Err(Fault::DurabilityUncertain);
                        };
                        result(
                            json!({"id":saved_id,"source":row.source,"revision":row.revision}),
                            false,
                        )
                    }
                    Err(Fault::DurabilityUncertain) => {
                        if let Some(fill) = self.take_fill() {
                            self.complete_fill(fill, refusal("outcomeUnknown"))?;
                        }
                        return Err(Fault::DurabilityUncertain);
                    }
                    Err(
                        error @ (Fault::StaleRevision
                        | Fault::RequestExpired
                        | Fault::RestoreRequired
                        | Fault::Unavailable),
                    ) => {
                        self.expire_fill(id);
                        return Err(error);
                    }
                    Err(error) => return Err(error), // Correctable validation failures leave the original request open.
                }
            }
        };
        let fill = self.take_fill().ok_or(Fault::RequestExpired)?;
        self.complete_fill(fill, response)
    }
}

impl Runtimes {
    /// Never start a process on read, and never fall back to a different area's prompt.
    fn with_fill<T>(
        &self,
        project: Uuid,
        area: Area,
        action: impl FnOnce(&mut Instance) -> T,
    ) -> Option<T> {
        let registry = self.registry.lock().ok()?;
        if registry.exiting || registry.closing.contains_key(&project) {
            return None;
        }
        let slot = registry.observed_slot((project, area))?.clone();
        let mut instance = slot.lock().ok()?;
        drop(registry);
        Some(action(&mut instance))
    }

    pub fn has_credential_request(&self, project: Uuid, area: Area) -> bool {
        self.credential_pending(project, area).is_some()
    }

    pub fn credential_pending(&self, project: Uuid, area: Area) -> Option<FillRequest> {
        self.with_fill(project, area, Instance::pending_fill)
            .flatten()
    }

    pub fn credential_resolve(
        &self,
        project: Uuid,
        area: Area,
        id: Uuid,
        revision: Uuid,
        decision: FillDecision,
    ) -> Result<(), Fault> {
        self.with_fill(project, area, |instance| {
            instance.resolve_fill(id, revision, decision)
        })
        .ok_or(Fault::RequestExpired)?
    }
}
