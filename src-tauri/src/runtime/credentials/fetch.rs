//! One-shot credential requests. No area or credential lock is held across DNS or a network wait.
use super::{Claim, DENIED, Reply};
use crate::{
    http_tool::{self, credential},
    runtime::{
        Instance,
        stream::{HttpReport, HttpStage, Output, Stream},
    },
    storage::{
        Store,
        credentials::{
            Fault, Selection,
            receipt::{Receipt, Stage},
        },
        digest,
    },
};
use serde_json::{Value, json};
use std::{
    sync::{Mutex, Weak},
    task::Poll,
};
use tokio::sync::watch;
use uuid::Uuid;

pub(in crate::runtime) struct Flight {
    reply: Reply,
    approval: Option<String>,
    pub(in crate::runtime) model: Uuid,
    stop: watch::Sender<bool>,
    proof: Option<(Store, Receipt, String)>,
    deferred: Option<(Attempt, Value)>,
    pub(in crate::runtime) references: Option<crate::storage::credentials::reference::Lease>,
}

impl Flight {
    #[cfg(test)]
    pub(in crate::runtime) fn is_deferred(&self) -> bool {
        self.deferred.is_some()
    }
    pub(in crate::runtime) fn cancel(&self, id: &Value, rpc: bool) -> bool {
        let matches = if rpc {
            self.reply.rpc == *id
        } else {
            self.reply.request == *id || self.approval.as_deref().is_some_and(|key| key == id)
        };
        if matches {
            self.stop.send_replace(true);
        }
        matches
    }
}

impl super::Permit {
    pub(in crate::runtime) fn bind_selection(&mut self, store: &Store, args: &Value) {
        if self.name == http_tool::UPDATE_NAME {
            self.update = super::reference::update(args)
                .map(|patch| store.prepare_update(&self.claim.reference_owner(), patch));
        } else if self.name == http_tool::NAME
            && let (Some(id), Some(url)) = (args["credential"].as_str(), args["url"].as_str())
        {
            self.selected = Some(store.select_http(self.claim.owner.project_id, id, url));
        }
    }

    pub(in crate::runtime) fn display(&self, input: &Value) -> Option<Value> {
        if self.name == http_tool::UPDATE_NAME {
            let update = self.update.as_ref()?.as_ref().ok()?;
            let fields = &update.fields;
            return Some(
                json!({"automatic":true,"id":fields.id,"credentialName":update.label,
                "target":fields.url_prefix,"key":fields.key,"replace":update.reference.is_some(),
                "name":fields.name,"description":fields.description}),
            );
        }
        let (selection, label) = self.selected.as_ref()?.as_ref().ok()?;
        Some(
            json!({"credentialName":label,"method":credential::method(input)?.as_str(),"target":selection.target().as_str()}),
        )
    }
}

/// The continuation must contain the actual cleaned reply. A CLI cancellation placeholder, a
/// different turn, or a successful write to the pipe alone is not proof of delivery.
impl Stream {
    pub(in crate::runtime) fn report_http(&mut self, id: &str, report: HttpReport) {
        if self.http.reports.insert(id.to_owned(), report) != Some(report) {
            self.push(Output::CredentialHttp {
                id: id.to_owned(),
                report,
            });
        }
    }

    pub(in crate::runtime) fn final_http_report(&self, id: &str) -> Option<HttpReport> {
        let report = self.http.reports.get(id).copied();
        if self.http.unsettled.contains(id) {
            let status = report.and_then(|r| r.status);
            Some(HttpReport {
                stage: if status.is_some() {
                    HttpStage::Undelivered
                } else {
                    HttpStage::Unknown
                },
                status,
            })
        } else {
            report
        }
    }

    pub(in crate::runtime) fn report_outstanding_http(&mut self) {
        let calls: Vec<_> = self.http.unsettled.iter().cloned().collect();
        for id in calls {
            if let Some(report) = self.final_http_report(&id) {
                self.report_http(&id, report);
            }
        }
    }

    pub(in crate::runtime) fn settle_fetches(&mut self, body: &Value) {
        if self.http.fetches.is_empty() {
            return;
        }
        for part in body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["role"] == "user")
            .flat_map(|m| m["content"].as_array().into_iter().flatten())
        {
            if part["type"] != "tool_result"
                || part.get("is_error").is_some_and(|failed| *failed != false)
            {
                continue;
            }
            let Some(id) = part["tool_use_id"].as_str() else {
                continue;
            };
            let Some((store, receipt, hash)) =
                self.http.fetches.get(id).and_then(|f| f.proof.as_ref())
            else {
                continue;
            };
            let content = &part["content"];
            let text = content
                .as_str()
                .or_else(|| match content.as_array()?.as_slice() {
                    [part] if part["type"] == "text" => part["text"].as_str(),
                    _ => None,
                });
            if text.is_some_and(|s| digest(s.as_bytes()) == *hash) && receipt.settle(store).is_ok()
            {
                if let Some(lease) = self.http.fetches.remove(id).and_then(|f| f.references) {
                    lease.activate();
                    self.http.references.push(lease);
                }
                self.http.unsettled.remove(id);
            }
        }
    }
}

/// Only for a verified, single-use project call. Never serialize the raw storage error.
pub(super) fn reason(error: Fault) -> &'static str {
    match error {
        Fault::Missing => "missing",
        Fault::Disabled => "disabled",
        Fault::Locked => "locked",
        Fault::ScopeMismatch => "scopeMismatch",
        Fault::SourceRevoked => "sourceRevoked",
        Fault::StaleRevision => "staleRevision",
        Fault::Damaged => "damaged",
        Fault::Newer => "newer",
        Fault::Foreign => "foreign",
        Fault::RestoreRequired => "restoreRequired",
        _ => DENIED,
    }
}

pub(super) fn failure(code: &str, sent: bool) -> Value {
    let stage = if sent { "unknown" } else { "notSent" };
    let text = json!({"error":code,"stage":stage,"retryAutomatic":false,
        "note":"Do not replay. Check effects before making another request."});
    json!({"isError":true,"content":[{"type":"text","text":text.to_string()}]})
}

struct Attempt {
    claim: Claim,
    model: Uuid,
    full: bool,
    selected: Selection,
    store: Store,
    slot: Weak<Mutex<Instance>>,
    receipt: Receipt,
    attempted: bool,
    batch: crate::storage::credentials::reference::Batch,
}

impl Attempt {
    fn live(&self, area: &Instance) -> bool {
        area.current_credential_claim(&self.claim)
            && area.stream.as_ref().is_some_and(|s| {
                s.full_access == self.full
                    && s.current_call(&self.receipt.call, self.model)
                    && s.http
                        .fetches
                        .get(&self.receipt.call)
                        .is_some_and(|f| f.model == self.model && !*f.stop.borrow())
                    && !*s.cancel.borrow()
            })
    }

    async fn run(&mut self, prepared: credential::Prepared) -> Value {
        let deadline = tokio::time::Instant::now() + http_tool::DEADLINE;
        let result = tokio::time::timeout_at(deadline, async {
            let send = prepared.connect(deadline).await?;
            tokio::pin!(send);
            // Poll exactly once while admitted. This is the handoff to reqwest, not an assertion
            // that any byte reached the peer. Every subsequent poll happens outside both locks.
            let first = std::future::poll_fn(|cx| {
                let mut admit = || {
                    let slot = self.slot.upgrade().ok_or(DENIED)?;
                    let mut area = slot.lock().map_err(|_| DENIED)?;
                    if !self.live(&area) || !area.credential_queue_current(&self.claim) {
                        return Err(DENIED);
                    }
                    if tokio::time::Instant::now() >= deadline {
                        return Err("HTTP_TIMEOUT");
                    }
                    self.store
                        .admit_http(&self.selected, &self.receipt, self.full, || {
                            self.attempted = true;
                            area.stream
                                .as_mut()
                                .expect("admitted execution")
                                .http
                                .unsettled
                                .insert(self.receipt.call.clone());
                            send.as_mut().poll(cx)
                        })
                        .map_err(|_| "HTTP_CREDENTIAL_ADMISSION_FAILED")
                };
                Poll::Ready(admit())
            })
            .await?;
            match first {
                Poll::Ready(answer) => answer,
                Poll::Pending => send.await,
            }
        })
        .await
        .unwrap_or(Err("HTTP_TIMEOUT"));
        match result {
            Ok(out) => {
                if self.receipt.received(&self.store, out.withheld).is_ok() {
                    self.batch = out.batch;
                } else if !out.batch.values.is_empty() {
                    return failure("HTTP_CREDENTIAL_ADMISSION_FAILED", true);
                }
                out.result
            }
            Err(code) => failure(code, self.attempted),
        }
    }

    fn deliver(mut self, mut value: Value) {
        let Some(slot) = self.slot.upgrade() else {
            return;
        };
        let Ok(mut area) = slot.lock() else {
            return;
        };
        if area.flow_closing {
            // Keep only a terminal reply; never retain a response body, candidate or send future
            // across a close decision. Cancellation of the original RPC drops this flight.
            if let Some(stream) = area.stream.as_mut().filter(|s| s.owner == self.claim.owner)
                && let Some(flight) = stream.http.fetches.get_mut(&self.receipt.call)
                && flight.model == self.model
                && !*flight.stop.borrow()
            {
                self.batch.values.clear();
                if self.receipt.stage != Stage::Unknown {
                    let status = serde_json::from_str::<Value>(
                        value["content"][0]["text"].as_str().unwrap_or_default(),
                    )
                    .ok()
                    .and_then(|v| v["status"].as_u64());
                    let result = json!({"status":status,"stage":"received","responseWithheld":true,"retryAutomatic":false,"reason":"projectClosing"});
                    value = json!({"isError":false,"content":[{"type":"text","text":result.to_string()}]});
                } else {
                    value = failure("projectClosing", self.attempted);
                }
                flight.deferred = Some((self, value));
            }
            return;
        }
        self.finish(&mut area, value);
    }

    fn finish(&mut self, area: &mut Instance, mut value: Value) {
        if !self.live(area) {
            return;
        }
        let id = &self.receipt.call;
        let reply = area.stream.as_ref().unwrap().http.fetches[id].reply.clone();
        let batch = std::mem::take(&mut self.batch);
        let references = if batch.values.is_empty() && batch.removals.is_empty() {
            None
        } else {
            let offered = !batch.values.is_empty();
            match self
                .store
                .pending_references(self.claim.reference_owner(), &self.selected, batch)
            {
                Ok(Some(lease)) => Some(lease),
                Ok(None) if !offered => None,
                _ => {
                    // Drop orphaned handles without discarding an independently sanitized body.
                    if let Some(text) = value["content"][0]["text"].as_str()
                        && let Ok(mut result) = serde_json::from_str::<Value>(text)
                    {
                        if let Some(map) = result.as_object_mut() {
                            map.remove("references");
                        }
                        if result.get("body").is_none() {
                            result["responseWithheld"] = true.into();
                        }
                        value["content"][0]["text"] = result.to_string().into();
                    } else {
                        value = failure("referenceUnavailable", true);
                    }
                    None
                }
            }
        };
        let proof = (self.receipt.stage != Stage::Unknown).then(|| {
            let text = value["content"][0]["text"].as_str().unwrap_or_default();
            (
                self.store.clone(),
                self.receipt.clone(),
                digest(text.as_bytes()),
            )
        });
        if self.attempted
            && self.receipt.stage == Stage::Unknown
            && let Some(stream) = area.stream.as_mut()
        {
            stream.flow_review = true;
        }
        let cleaned = value["content"][0]["text"]
            .as_str()
            .and_then(|s| serde_json::from_str::<Value>(s).ok());
        let status = cleaned
            .as_ref()
            .and_then(|v| v["status"].as_u64())
            .and_then(|n| u16::try_from(n).ok());
        let stage = if !self.attempted {
            HttpStage::NotSent
        } else if self.receipt.stage == Stage::Unknown {
            HttpStage::Unknown
        } else if cleaned
            .as_ref()
            .is_some_and(|v| v["responseWithheld"] == true)
        {
            HttpStage::Withheld
        } else {
            HttpStage::Received
        };
        if let Some(stream) = area.stream.as_mut() {
            stream.report_http(id, HttpReport { stage, status });
        }
        if reply.send(area, value).is_err() {
            area.fail(crate::runtime::Failure::Exited);
        } else if let Some(s) = area.stream.as_mut() {
            if let Some(proof) = proof {
                let flight = s.http.fetches.get_mut(id).unwrap();
                flight.proof = Some(proof);
                flight.references = references;
            } else {
                s.http.fetches.remove(id);
            }
        }
    }
}

impl Instance {
    pub(in crate::runtime) fn resume_credential_replies(&mut self) {
        let Some(stream) = self.stream.as_mut() else {
            return;
        };
        let pending = stream
            .http
            .fetches
            .values_mut()
            .filter_map(|f| f.deferred.take())
            .collect::<Vec<_>>();
        for (mut attempt, value) in pending {
            attempt.finish(self, value);
        }
    }

    pub(super) fn start_fetch(
        &mut self,
        claim: Claim,
        id: &str,
        input: &Value,
        reply: Reply,
        selected: Selection,
        approval: Option<String>,
    ) -> Option<Value> {
        let reject = |code| Some(failure(code, false));
        let Some(store) = self.driver.clone() else {
            return reject(DENIED);
        };
        let Some(stream) = self.stream.as_mut() else {
            return reject(DENIED);
        };
        let Some(model) = stream.trace.call(id) else {
            return reject(DENIED);
        };
        if stream
            .http
            .fetches
            .values()
            .any(|f| f.reply.rpc == reply.rpc || f.reply.request == reply.request)
        {
            return reject(DENIED);
        }
        let receipt = Receipt {
            project: claim.owner.project_id,
            area: claim.owner.chat_area,
            conversation: claim.queue,
            context: claim.context,
            execution: claim.owner.execution_id,
            call: id.to_owned(),
            stage: Stage::Unknown,
        };
        // Do not even resolve a new destination while the same conversation awaits review.
        // Registration repeats this check under the writer to close the concurrent-send race.
        let Ok(rows) = Receipt::read(&store, receipt.project) else {
            return reject("HTTP_CREDENTIAL_ADMISSION_FAILED");
        };
        // RetryStep records the original execution in the immutable submission history. After
        // the user confirms an effect, resuming that same step must not silently repeat it, even
        // with a fresh tool ID. No arguments are retained to guess which operation was intended.
        let applied_step = |execution: Uuid| {
            claim.step.as_ref().is_some_and(|step| {
                self.queue.as_ref().is_some_and(|q| {
                    q.submissions
                        .iter()
                        .filter(|entry| entry["itemId"] == json!(claim.item))
                        .flat_map(|entry| entry["attempts"].as_array().into_iter().flatten())
                        .any(|attempt| {
                            attempt["executionId"] == json!(execution) && attempt["stepId"] == *step
                        })
                })
            })
        };
        if rows.iter().any(|r| {
            r.area == receipt.area
                && r.conversation == receipt.conversation
                && r.stage == Stage::CheckedApplied
                && applied_step(r.execution)
        }) {
            return reject("HTTP_CREDENTIAL_ALREADY_APPLIED");
        }
        if rows.iter().any(|r| {
            r.area == receipt.area
                && r.conversation == receipt.conversation
                && r.context == receipt.context
                && (r.stage.pending() || r.call == receipt.call)
        }) {
            // The held operation already has a durable review. This refusal is not a new effect.
            if claim.step.is_some() {
                stream.flow_review = true;
            }
            return reject("HTTP_CREDENTIAL_REVIEW_REQUIRED");
        }
        let mut attempt = Attempt {
            claim,
            model,
            full: stream.full_access,
            selected,
            store,
            slot: self.slot.clone(),
            receipt,
            attempted: false,
            batch: Default::default(),
        };
        let args = input.clone();
        let (stop, mut stopped) = watch::channel(false);
        let mut ended = stream.cancel.subscribe();
        let work = async move {
            let prepare = attempt.store.prepare_http(&attempt.selected, &args);
            let result = match prepare {
                Ok(Ok(packet)) => tokio::select! { biased;
                    _ = ended.wait_for(|end| *end) => return,
                    _ = stopped.wait_for(|stop| *stop) => return,
                    result = attempt.run(packet) => result,
                },
                Ok(Err(code)) => failure(code, false),
                Err(error) => failure(reason(error), false),
            };
            attempt.deliver(result);
        };
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return reject("HTTP_NETWORK_ERROR");
        };
        if std::thread::Builder::new()
            .name("project-http".into())
            .spawn(move || {
                runtime.block_on(work);
                runtime.shutdown_background();
            })
            .is_err()
        {
            return reject("HTTP_NETWORK_ERROR");
        }
        stream.http.fetches.insert(
            id.to_owned(),
            Flight {
                reply,
                approval,
                model,
                stop,
                proof: None,
                deferred: None,
                references: None,
            },
        );
        None
    }
}
