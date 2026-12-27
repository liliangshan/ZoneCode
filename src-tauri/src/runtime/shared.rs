//! The shared queue uses the same per-area writer, receipt index, scheduler and CLI as local chat.
//! No caller-supplied path, provider, account, editor UUID or process handle is authoritative here.
pub(crate) mod approvals;
mod controls;
mod images;
mod results;
use super::{
    ControlDecision, Execution, Instance, Output, QuestionReply, QueueAction, QueueTarget,
    Runtimes, Status, TextSubmission, TurnOutcome, context::safe_text, queue::increment,
    submission::command,
};
use crate::storage::{
    Area, Error, Queue, Result, Store, digest,
    reports::{Provenance, Report},
};
pub(crate) use controls::Logical;
use controls::controls;
pub(crate) use images::{Origin, Photos};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const SAFE: u64 = 9_007_199_254_740_991;
const STALE: &str = "QUEUE_CONFLICT";
pub(crate) type Reply = std::result::Result<Value, &'static str>;

/// The clock of all timers and deadlines here. Tests move it forward.
pub(crate) fn steady() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// When a right ends, on two clocks. The steady one may stand still while the computer sleeps, and the calendar may be set
/// back. Whichever ends first counts, so nothing that was confirmed before a long sleep is still allowed after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Until {
    pub steady: Instant,
    calendar: SystemTime,
}
impl Until {
    pub fn after(span: Duration) -> Self {
        Self {
            steady: steady() + span,
            calendar: SystemTime::now() + span,
        }
    }
    pub fn past(&self) -> bool {
        steady() >= self.steady || SystemTime::now() >= self.calendar
    }
}

/// Weak lifetimes are never saved to disk. Dropping any one of them removes permission to advance.
#[derive(Clone)]
pub(crate) struct Lease {
    pub scope: String,
    /// What the scope is a digest of. Every accepted message keeps it until its result has arrived. Only a fixture that
    /// invents its scope has none.
    pub provenance: Option<Arc<Provenance>>,
    /// The grant of this directory under this login. A new decision about the directory ends it, and one about another
    /// directory does not.
    pub account: Weak<()>,
    /// The connection below. It ends for all directories at once, also for one that is still busy.
    pub link: Weak<()>,
    /// The registration of this area in one opening of the directory. Closing the directory ends it, and so does a
    /// registration that was not renewed in time.
    pub connection: Weak<Mutex<Until>>,
    pub expires: u64,
}
impl Lease {
    /// Compare the complete original binding and both clocks, not just the directory name.
    pub(super) fn permits(&self, scope: &Value) -> bool {
        scope.as_str() == Some(self.scope.as_str()) && self.live()
    }
    /// The queued answer can outlive the snapshot that first displayed the
    /// question. Verify the original execution on the locked writer's view.
    pub(super) fn confirms_run(&self, area: &Instance, q: &Queue, owner: Execution) -> bool {
        let target = QueueTarget {
            project_id: owner.project_id,
            chat_area: owner.chat_area,
            generation: owner.generation,
            queue_id: q.queue_id,
        };
        let binding = Binding {
            target,
            scope: &self.scope,
        };
        q.version <= SAFE && controls::live(binding, area, q) == Some(owner) && self.live()
    }

    fn accepts_queue(&self, q: &Queue) -> bool {
        q.items.iter().all(|row| {
            row.get("sharedScope")
                .is_none_or(|scope| self.permits(scope))
        })
    }
    /// A cached ACK cannot outlive the session, controller connection or registration window.
    pub(crate) fn live(&self) -> bool {
        self.account.strong_count() > 0
            && self.link.strong_count() > 0
            && self
                .connection
                .upgrade()
                .is_some_and(|clock| clock.lock().is_ok_and(|until| !until.past()))
            && SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .is_ok_and(|now| now.as_millis() < u128::from(self.expires))
    }
}

/// Native-only origin marker stored atomically with the receipt and task, never accepted by desktop IPC.
pub(super) struct Submission<'a> {
    pub access: &'a Access,
    pub id: String,
    pub desktop: bool,
    hashes: Vec<String>,
}

/// Freeze the shortest authorization window on a monotonic clock. Registration can
/// bound the first login wait even before it is possible to read the live account.
pub(crate) fn authorization_deadline(
    request: Instant,
    registration: Instant,
    expires: u64,
) -> Option<Instant> {
    authorization_deadline_with(request, registration, expires, steady, SystemTime::now)
}

fn authorization_deadline_with(
    request: Instant,
    registration: Instant,
    expires: u64,
    monotonic: impl FnOnce() -> Instant,
    wall: impl FnOnce() -> SystemTime,
) -> Option<Instant> {
    let start = monotonic();
    let now = wall().duration_since(UNIX_EPOCH).ok()?;
    let remaining = Duration::from_millis(expires).checked_sub(now)?;
    let end = request.min(registration);
    (start < end && !remaining.is_zero()).then(|| start + remaining.min(end - start))
}

/// Caller information comes from the validated controller envelope or an explicit native desktop gesture.
#[derive(Clone)]
pub(crate) struct Access {
    pub target: QueueTarget,
    pub lease: Lease,
    pub viewer: String,
    pub socket: Uuid,
    pub deadline: Instant,
    pub models: bool,
}
impl Access {
    fn binding(&self) -> Binding<'_> {
        Binding {
            target: self.target,
            scope: &self.lease.scope,
        }
    }

    /// Never expose the native queue identifier or a secret. The external ID changes on a real rebind.
    pub(crate) fn queue_id(&self) -> String {
        self.binding().queue_id()
    }
    /// One editor per viewer, connection, queue and area. A second viewer cannot release the first lock.
    pub(crate) fn editor(&self) -> Uuid {
        scoped_id(
            &self.queue_id(),
            &format!("edit:{}:{}", self.socket, self.viewer),
        )
    }
    /// A heartbeat may extend dispatch rights, but cannot extend this stop. Freeze the
    /// earliest of the original command, connection and account deadlines before queuing it.
    pub(crate) fn stop_deadline(&self) -> Option<Instant> {
        let connection = *self.lease.connection.upgrade()?.try_lock().ok()?;
        (!connection.past())
            .then(|| authorization_deadline(self.deadline, connection.steady, self.lease.expires))
            .flatten()
    }

    /// Recheck the request deadline after taking the writer, including for reads and lookup.
    fn check(&self, q: &Queue) -> Result<()> {
        if !self.lease.live()
            || self.deadline <= steady()
            || self.target.queue_id != q.queue_id
            || q.version > SAFE
        {
            return Err(Error::InvalidReference);
        }
        Ok(())
    }
    /// Checking a duplicate must not install a new scheduler grant.
    pub(super) fn check_submit(&self, q: &Queue) -> Result<()> {
        self.check(q)?;
        if !self.lease.accepts_queue(q) {
            return Err(Error::InvalidReference);
        }
        Ok(())
    }

    /// A scoped key and its persisted client binding must identify the same single
    /// record. Another scope's use of the same client ID is not a match.
    pub(super) fn receipt(
        &self,
        area: &Instance,
        q: &Queue,
        id: &str,
        retry: Option<(u64, &str)>,
    ) -> Result<Option<super::SubmissionReceipt>> {
        let native = scoped_id(&self.queue_id(), id);
        let saved = super::submission::resolved(area, q, self.target, native)?;
        self.binding().bound_receipt(q, id, native, saved, retry)
    }

    fn owns(&self, row: &Value) -> bool {
        self.lease.live() && self.binding().owns(row)
    }
    fn all(&self, q: &Queue) -> bool {
        q.items.iter().all(|row| self.owns(row))
    }
}

/// Durable facts only. A status heartbeat has a pinned scope, not a viewer
/// lease. This binding cannot renew a lease or authorize an operation.
#[derive(Clone, Copy)]
struct Binding<'a> {
    target: QueueTarget,
    scope: &'a str,
}

impl Binding<'_> {
    fn queue_id(&self) -> String {
        crate::storage::reports::public_queue(self.scope, self.target.queue_id)
    }

    fn row_receipt(&self, q: &Queue, row: &Value) -> Result<super::SubmissionReceipt> {
        let entry = q
            .submissions
            .iter()
            .find(|s| s["submissionId"] == row["submissionId"])
            .ok_or(Error::InvalidReference)?;
        let id = entry["clientSubmission"]
            .as_str()
            .ok_or(Error::InvalidReference)?;
        let native = scoped_id(&self.queue_id(), id);
        let saved = super::submission::lookup(q, self.target, native)?;
        self.bound_receipt(q, id, native, saved, None)?
            .filter(|receipt| {
                row["itemId"] == json!(receipt.item_id)
                    && row["submissionId"] == json!(receipt.submission_id)
            })
            .ok_or(Error::InvalidReference)
    }

    fn bound_receipt(
        &self,
        q: &Queue,
        id: &str,
        native: Uuid,
        saved: Option<super::SubmissionReceipt>,
        retry: Option<(u64, &str)>,
    ) -> Result<Option<super::SubmissionReceipt>> {
        let mut records = q
            .submissions
            .iter()
            .filter(|s| s["sharedScope"] == self.scope && s["clientSubmission"] == id);
        let (receipt, row) = match (saved, records.next()) {
            (None, None) => return Ok(None),
            (Some(r), Some(row))
                if records.next().is_none()
                    && row["submissionId"] == json!(native)
                    && row["itemId"] == json!(r.item_id) =>
            {
                (r, row)
            }
            _ => return Err(Error::DurabilityUncertain),
        };
        let original = row["fingerprint"]
            .as_str()
            .filter(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or(Error::DurabilityUncertain)?;
        // Shared submissions are FIFO saves, never direct-only command receipts.
        if receipt.kind != super::ReceiptKind::Saved || receipt.draft_revision > SAFE {
            return Err(Error::DurabilityUncertain);
        }
        if let Some(item) = q.items.iter().find(|v| v["itemId"] == row["itemId"]) {
            // Later edits may have replaced or privatized the original payload.
            if item["revision"] == 1 {
                images::verify_original(item, id, receipt.draft_revision, self.scope, original)
                    .map_err(|_| Error::DurabilityUncertain)?;
            }
        } else if let Some(owner) = receipt.execution {
            // resolved() already proved a unique retired item and execution. A desktop
            // rewrite can leave an unscoped result. It proves no sharing rights, but
            // does not erase the original submission. Explicit null is not absence.
            let result = q
                .results
                .iter()
                .find(|v| v["itemId"] == row["itemId"])
                .ok_or(Error::DurabilityUncertain)?;
            if result
                .get("sharedScope")
                .is_some_and(|scope| scope != &row["sharedScope"])
            {
                return Err(Error::DurabilityUncertain);
            }
            self.check_reports(q, &row["itemId"], owner)
                .map_err(|_| Error::DurabilityUncertain)?;
        }
        if let Some((revision, fingerprint)) = retry {
            if original != fingerprint {
                return Err(Error::StaleRevision);
            }
            if receipt.draft_revision != revision {
                return Err(Error::DurabilityUncertain);
            }
        }
        Ok(Some(receipt))
    }

    /// ACK may remove the event. Any remaining reference must agree with both
    /// the original execution and its result in this very same request snapshot.
    fn check_reports(&self, q: &Queue, item: &Value, owner: Execution) -> Result<()> {
        let run = json!(owner.execution_id);
        for event in &q.pending_reports {
            if event["itemId"] == *item || event["executionId"] == run || event["runId"] == run {
                let report = crate::storage::reports::Report::checked(
                    q,
                    event,
                    owner.project_id,
                    owner.chat_area,
                )?;
                if report.execution_id != owner.execution_id || report.shared_scope != self.scope {
                    return Err(Error::InvalidReference);
                }
            }
        }
        Ok(())
    }

    /// Use the original scope and the exact authorized image manifest. An ordinary desktop file
    /// or a local rewrite never inherits remote rights from an older version of this row.
    fn owns(&self, row: &Value) -> bool {
        row["sharedScope"] == self.scope
            && row["projectId"] == self.target.project_id.to_string()
            && row["chatArea"] == self.target.chat_area.name()
            && row["queueId"] == self.target.queue_id.to_string()
            && valid_shared_payload(row)
            && row.get("flowDone").is_none()
            && row["directOnly"] != true
            && row["autoCompacting"] != true
    }
    /// Position and state are not permissions. A private row prevents remote whole-queue changes.
    fn all(&self, q: &Queue) -> bool {
        q.items.iter().all(|row| self.owns(row))
    }
}

/// Check the same ordered image grant before rendering, publishing live controls or dispatching.
/// A missing or reordered manifest must not turn a photo job into a text-only request.
pub(crate) fn valid_shared_payload(row: &Value) -> bool {
    row["sharedDesktop"].is_boolean() && images::authorized(row).is_ok()
}

/// Map the protocol's 16–80 character identifiers to native keys, scoped to the queue and operation.
fn scoped_id(scope: &str, id: &str) -> Uuid {
    let key = digest(format!("{scope}:{id}").as_bytes());
    Uuid::parse_str(&key[..32]).expect("SHA-256 prefix is 32 hexadecimal digits")
}

fn wire_receipt(id: &str, saved: &super::SubmissionReceipt) -> Value {
    json!({"submissionId":id,"itemId":saved.item_id,"draftRevision":saved.draft_revision,"queueVersion":saved.version})
}

/// Only complete, safe, bounded display text is eligible for a remote edit. Never edit a summary.
fn visible(text: &str) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= 16000
        && safe_text(text) == text
        && !text.contains(['\\', '\0'])
        && !text.to_ascii_lowercase().contains("file:")
        && !["/Users/", "/home/", "/private/", "/tmp/", "~/"]
            .iter()
            .any(|p| text.contains(p))
        && !text
            .split(|c: char| c.is_whitespace() || "(【[\"'`=:：，".contains(c))
            .any(|word| word.starts_with('/') || word.starts_with("../") || word.starts_with("./"))
}

/// Map only fixed failure classes. An uncertain disk or transport outcome is not a retryable rejection.
fn code(error: Error) -> &'static str {
    match error {
        Error::StaleRevision => STALE,
        Error::ProjectBusy => "BUSY",
        Error::Attachment => "INVALID_IMAGE",
        Error::InvalidData => "INVALID_REQUEST",
        Error::InvalidDirectory | Error::InvalidReference | Error::UnknownProject => {
            "QUEUE_TARGET_CHANGED"
        }
        _ => "QUEUE_OUTCOME_UNKNOWN",
    }
}

/// Wire commands use exact field sets. In particular a process stop has no item or review identifier.
#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Intent {
    Read {},
    Results {
        item_id: Option<String>,
    },
    ResultDetail {
        item_id: String,
    },
    Models {},
    SetModel {
        queue_version: u64,
        model_key: String,
    },
    Submit {
        submission_id: String,
        draft_revision: u64,
        prompt: String,
    },
    Lookup {
        submission_id: String,
    },
    Begin {
        item_id: Uuid,
        item_revision: u64,
    },
    Save {
        item_id: Uuid,
        item_revision: u64,
        prompt: String,
    },
    Cancel {
        item_id: Uuid,
        item_revision: u64,
    },
    Remove {
        item_id: Uuid,
        item_revision: u64,
    },
    Pause {
        queue_version: u64,
    },
    Resume {
        queue_version: u64,
    },
    Stop {
        queue_version: u64,
        run_id: Uuid,
    },
    StopItem {
        queue_version: u64,
        item_id: Uuid,
        item_revision: u64,
    },
    ReviewStop {
        queue_version: u64,
        item_id: Uuid,
        item_revision: u64,
        review_id: Uuid,
    },
    ReviewResume {
        queue_version: u64,
        item_id: Uuid,
        item_revision: u64,
        review_id: Uuid,
    },
}

/// The only client-editable model value is a one-use key over the previous selection and catalog.
#[derive(Clone)]
pub(crate) struct Choice {
    pub key: String,
    target: QueueTarget,
    version: u64,
    until: Until,
    revision: Uuid,
    prior: Option<Uuid>,
    model: Uuid,
}

impl Choice {
    #[cfg(test)]
    pub(crate) fn expire_for_test(&mut self) {
        self.until = Until::after(Duration::ZERO);
    }

    pub(crate) fn fresh(&self) -> bool {
        !self.until.past()
    }
}

/// Read the eligible ordinary model only. Refuse unsupported or disabled selections instead of guessing.
pub(super) fn ordinary(store: &Store, target: QueueTarget) -> Result<(Uuid, Uuid, String)> {
    let rows = store.provider_rows()?;
    store.request_settings(target.project_id, target.chat_area, |prefs, catalog| {
        let selected = prefs
            .normal_model_id
            .or(catalog.default_model_id)
            .ok_or(Error::InvalidReference)?;
        let model = catalog
            .models
            .iter()
            .find(|m| m.id == selected && m.enabled)
            .ok_or(Error::InvalidReference)?;
        let provider = rows
            .iter()
            .find(|p| p.id == model.provider_id && p.enabled && p.models.contains(&model.model_id))
            .ok_or(Error::InvalidReference)?;
        Ok((provider.revision, provider.id, model.model_id.clone()))
    })
}

/// Validate the durable binding, not a displayed run ID or position, before offering live controls.
fn live_run(access: Binding<'_>, area: &Instance, q: &Queue) -> Option<Execution> {
    if area.interrupt.is_some() {
        return None;
    }
    written_run(access, area, q)
}

/// Unlike admission, a timeout must find the *already interrupted* original written head.
fn written_run(access: Binding<'_>, area: &Instance, q: &Queue) -> Option<Execution> {
    let row = q.items.first()?;
    let run = area.state.execution?;
    (area.state.status == Status::Running
        && area.matches(run)
        && !area.retiring
        && !area.flow_closing
        && !area.state.recovery_pending
        && area.writing.is_none()
        && area.early_result.is_none()
        && area.process.is_some()
        && access.owns(row)
        && row["state"] == "running"
        && row["phase"] == "written"
        && row["claimedRevision"] == row["revision"]
        && row["itemId"] == q.head?.to_string()
        && row["executionId"] == run.execution_id.to_string())
    .then_some(run)
}

/// A busy login is not a grant. The waiter signals availability only, never
/// authorization. Only the read-only cancellation check may poll it.
pub(crate) enum StopLogin {
    Valid,
    Denied,
    Busy(std::pin::Pin<Box<dyn Future<Output = ()> + Send>>),
}

/// One pending stop, never copied into a CLI frame or renewed by another session.
/// Only the waiting call owns this grant. The pipe queue keeps a weak reference.
pub(super) struct StopGrant {
    access: Access,
    version: u64,
    receipt: super::SubmissionReceipt,
    client: String,
    fingerprint: String,
    revision: u64,
    registry: Weak<Mutex<super::Registry>>,
    session: Box<dyn Fn(&Store) -> StopLogin + Send + Sync>,
    #[cfg(test)]
    probe: Option<Arc<stop_probe::Probe>>,
}

impl StopGrant {
    pub(super) fn deadline(&self) -> Instant {
        self.access.deadline
    }

    pub(super) fn live(&self) -> bool {
        self.access.lease.live() && steady() < self.deadline()
    }

    /// A row alone cannot authorize a stop or prove cancellation. Use the same unique
    /// submission, execution generation and result checks as native receipt recovery.
    fn recorded(&self, queue: &Queue, owner: Execution, expected: &str) -> bool {
        let Ok(Some(receipt)) =
            super::submission::lookup(queue, self.access.target, self.receipt.submission_id)
        else {
            return false;
        };
        let mut entries = queue.submissions.iter().filter(|entry| {
            entry["sharedScope"] == self.access.lease.scope
                && entry["clientSubmission"] == self.client
        });
        receipt == self.receipt
            && receipt.execution == Some(owner)
            && super::submission::disposition(queue, &receipt) == Ok(expected)
            && entries.next().is_some_and(|entry| {
                entry["itemId"] == receipt.item_id.to_string()
                    && entry["fingerprint"] == self.fingerprint
            })
            && entries.next().is_none()
    }

    /// Called with the original slot locked. Never wait for the registry or login in reverse
    /// lock order. A busy or poisoned owner cannot authorize a write or escalation.
    pub(super) fn permits(&self, area: &Instance, owner: Execution) -> bool {
        #[cfg(test)]
        if let Some(probe) = &self.probe {
            probe.attempt();
        }
        let target = self.access.target;
        if !self.live()
            || !area.matches(owner)
            || area.state.conversation_id != Some(target.queue_id)
            || area
                .stream
                .as_ref()
                .is_none_or(|s| s.outcome.is_some() || s.has_reply_in_flight())
        {
            return false;
        }
        let Some(store) = &area.driver else {
            return false;
        };
        let Ok(q) = area.read_queue(store) else {
            return false;
        };
        if q.version != self.version
            || q.head != Some(self.receipt.item_id)
            || self.access.check(&q).is_err()
            || written_run(self.access.binding(), area, &q) != Some(owner)
            || q.items[0]["revision"] != self.revision
            || !self.recorded(&q, owner, "active")
            || !matches!((self.session)(store), StopLogin::Valid)
        {
            return false;
        }
        let Some(registry) = self.registry.upgrade() else {
            return false;
        };
        let Ok(registry) = registry.try_lock() else {
            #[cfg(test)]
            if let Some(p) = &self.probe {
                p.registry_busy();
            }
            return false;
        };
        !registry.closed
            && !registry.exiting
            && !registry.closing.contains_key(&target.project_id)
            && registry
                .slots
                .get(&(target.project_id, target.chat_area))
                .is_some_and(|slot| std::ptr::eq(Arc::as_ptr(slot), area.slot.as_ptr()))
            && self.live()
    }
}

/// Resolve an idle, written placeholder without any access to a child process. Only a known
/// terminal result can release it immediately. Otherwise preserve the evidence for explicit review.
fn hold_stranded(q: &mut Queue, execution: Uuid, revision: u64) -> Result<()> {
    let row = q.items.first().ok_or(Error::StaleRevision)?;
    if row["state"] != "running" || row["phase"] != "written" || row["claimedRevision"] != revision
    {
        return Err(Error::StaleRevision);
    }
    let id = execution.to_string();
    let mut results = q
        .results
        .iter()
        .filter(|record| record["executionId"] == id);
    if let Some(saved) = results.next() {
        if results.next().is_some()
            || saved["itemId"] != row["itemId"]
            || !matches!(
                saved["status"].as_str(),
                Some("failed" | "cancelled" | "succeeded")
            )
        {
            return Err(Error::StaleRevision);
        }
        q.items.remove(0);
        q.head = None;
        q.paused = Some("manual".into());
    } else {
        q.items[0]["state"] = json!("unknown");
        q.items[0]["revision"] = json!(increment(revision)?);
        q.paused = Some("unknown".into());
        q.record_shared(execution, "unknown")?;
    }
    crate::storage::recovery::expire_controls(&mut q.submissions, &id);
    Ok(())
}

/// Return only the authorized wire projection; the private queue, prompt index and results remain native.
fn snapshot(
    access: &Access,
    area: &Instance,
    q: &Queue,
    store: &Store,
) -> (Value, Option<Logical>) {
    let controls::Controls { live, idle, whole } = controls(access, area, q);
    let mut rows = Vec::new();
    let mut bytes = 0;
    let waiting = q
        .items
        .iter()
        .filter(|v| matches!(v["state"].as_str(), Some("waiting" | "editing")))
        .count();
    for (i, item) in q.items.iter().take(12).enumerate() {
        // The existing mobile list keys rows by itemId, even in read-only mode. Return a
        // stable placeholder rather than a missing ID (or the private item's native handle).
        let opaque = digest(format!("private:{}:{}", access.queue_id(), item["itemId"]).as_bytes());
        let mut out = json!({
            "itemId": opaque, "revision": 0, "sequence": i+1, "state": item["state"],
            "owned": false, "manageable": false, "canEdit": false, "canRemove": false,
            "canCopy": false, "canStopItem": false, "editableHere": false
        });
        if access.owns(item) {
            let desktop = item["sharedDesktop"] == true;
            let actions = controls::row_actions(access, area, q, item);
            out["itemId"] = item["itemId"].clone();
            out["revision"] = item["revision"].clone();
            out["manageable"] = json!(true);
            out["owned"] = json!(!desktop);
            out["canEdit"] = json!(actions.begin.is_ok());
            out["editableHere"] = json!(actions.begin.is_ok() || actions.cancel.is_ok());
            out["canRemove"] = json!(actions.remove.is_ok());
            if desktop {
                out["desktop"] = json!(true);
                out["hasLocalAttachments"] = json!(false);
            }
            let files = images::authorized(item).unwrap_or_default();
            if let Some(text) = item["text"]
                .as_str()
                .filter(|s| images::caption(s, !files.is_empty()))
            {
                out["canCopy"] = json!(!desktop && !text.is_empty());
                if desktop {
                    out["summary"] = json!(text.chars().take(160).collect::<String>());
                } else {
                    out["text"] = json!(text);
                    if !files.is_empty() {
                        out["images"] = images::project(item, &files);
                    }
                }
            }
            if i == 0
                && let Some(claim) = idle
            {
                if let Some(id) = claim.review_id() {
                    out["reviewId"] = json!(id);
                } else {
                    out["canStopItem"] = json!(true);
                }
            }
        }
        bytes += out.to_string().len() + 1;
        if bytes > 120 * 1024 {
            break;
        }
        rows.push(out);
    }
    let idle = idle.filter(|_| !rows.is_empty());
    let mut snap = json!({"queueId":access.queue_id(),"version":q.version,"paused":q.paused,"waitingCount":waiting,
        "truncated":rows.len()!=q.items.len(),"items":rows,"canControl":whole,
        "canStop":live.is_some(),"modelsAvailable":access.models && access.all(q) && area.can_send_direct() && q.head.is_none() && q.items.is_empty() && q.paused.is_none()});
    let index = results::project_result_index(access, q);
    snap["resultCount"] = json!(index.len());
    snap["resultSet"] = json!(index.revision());
    if let Some(owner) = live {
        snap["runId"] = json!(owner.execution_id);
    }
    if snap["modelsAvailable"] == true {
        let label = ordinary(store, access.target)
            .ok()
            .map(|v| v.2)
            .filter(|s| model_label(s))
            .unwrap_or_default();
        snap["currentModelLabel"] = json!(label);
    }
    (json!({"snapshot":snap}), idle)
}

#[test]
fn model_projection_omits_urls_paths_and_credential_like_labels() {
    for hidden in [
        "/fixture/model",
        "https://fixture.invalid",
        "sk-fixture-label",
        "mcp__private__fixture",
        "0123456789abcdef0123456789abcdef",
    ] {
        assert!(!model_label(hidden));
    }
    assert!(model_label("fixture-2.1+small"));
}

/// A model nickname must be a display identifier, never a URL, credential or filesystem path.
fn model_label(s: &str) -> bool {
    s.len() <= 100
        && visible(s)
        && !["sk-", "sk_", "bearer-", "ghp_", "github_pat_", "mcp__"]
            .iter()
            .any(|prefix| s.to_ascii_lowercase().starts_with(prefix))
        && !(s.len() >= 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-+".contains(&c))
}

impl Runtimes {
    /// Read only confirmed delivery state. Release the area before consulting the
    /// scheduler: a busy project must not hold up the writer of another project.
    fn report_queue(&self, store: &Store, target: QueueTarget, lease: &Lease) -> Result<Queue> {
        self.with_queue_reader(
            store,
            target,
            |s| s.delivery_queue(),
            |_, queue| lease.live().then_some(queue).ok_or(Error::InvalidReference),
        )
    }

    /// A candidate ID is only a scheduling hint. Validate the selected report
    /// against the complete submission, result and outbox before it can leave.
    /// Checking all N candidates against N rows on every wake starves controls.
    pub(crate) fn first_due_report(
        &self,
        store: &Store,
        target: QueueTarget,
        lease: &Lease,
        mut due: impl FnMut(Uuid) -> bool,
    ) -> Result<Option<Report>> {
        let q = self.report_queue(store, target, lease)?;
        for record in &q.pending_reports {
            if record["sharedScope"] != lease.scope {
                continue;
            }
            let run = Uuid::deserialize(&record["executionId"]).map_err(|_| Error::InvalidData)?;
            if due(run) {
                let report = Report::checked(&q, record, target.project_id, target.chat_area)?;
                return lease
                    .live()
                    .then_some(Some(report))
                    .ok_or(Error::InvalidReference);
            }
        }
        Ok(None)
    }

    /// Inspect the whole outbox only in tests of disk recovery and account isolation.
    #[cfg(test)]
    pub(crate) fn queued_reports(
        &self,
        store: &Store,
        target: QueueTarget,
        lease: &Lease,
    ) -> Result<Vec<Report>> {
        let q = self.report_queue(store, target, lease)?;
        q.pending_reports
            .iter()
            .filter(|record| record["sharedScope"] == lease.scope)
            .map(|record| Report::checked(&q, record, target.project_id, target.chat_area))
            .collect()
    }

    /// Commit a transport ACK without ticking the scheduler, changing the visible queue version,
    /// clearing any pause, or overwriting a successor's claim, control or result.
    pub(crate) fn save_report_ack(
        &self,
        store: &Store,
        target: QueueTarget,
        lease: &Lease,
        report: &crate::storage::reports::Report,
    ) -> Result<()> {
        self.with_queue(store, target, |area, q| {
            if !lease.live()
                || report.shared_scope != lease.scope
                || report.project_id != target.project_id
                || report.chat_area != target.chat_area
                || q.queue_id != report.queue_id
            {
                return Err(Error::InvalidReference);
            }
            store
                .session(target.project_id, target.chat_area)?
                .confirm_report(&json!(report), area.ticket_snapshot())
        })
    }

    /// End one delivery that the user has looked at. `judge` sees the record as it is now, under the lock of its area, and
    /// gives the reason that stays with the result. Without one nothing is written. This says nothing to the controller
    /// and claims no arrival. A pause, the other tasks and the result itself stay as they are. The project's folder may be
    /// gone and its assistant may never have started.
    pub(crate) fn review_undeliverable(
        &self,
        store: &Store,
        (project, area): (Uuid, Area),
        record: &str,
        judge: impl FnOnce(&Report) -> Option<String>,
    ) -> Result<()> {
        let slot = self.outlined(project, area).ok_or(Error::ProjectBusy)?;
        let mut live = super::checked(&slot)?;
        if live.retiring {
            return Err(Error::ProjectBusy);
        }
        if live.state.recovery_pending {
            return Err(Error::DurabilityUncertain);
        }
        // A close may have begun since the slot was found. It marks the project while it holds this lock.
        let q = store.outbox_queue(project, area)?;
        let mut rows = q.pending_reports.iter();
        let row = rows.find(|row| Report::name(row) == record);
        let row = row.ok_or(Error::StaleRevision)?;
        let report = Report::checked(&q, row, project, area)?;
        let reason = judge(&report).ok_or(Error::StaleRevision)?;
        store
            .session(project, area)?
            .retire_report(row, &reason, live.ticket_snapshot())
    }

    /// Install only a native registration proof. Reconnect never starts work or clears a hold.
    pub(crate) fn install_lease(
        &self,
        store: &Store,
        target: QueueTarget,
        lease: Lease,
    ) -> Result<()> {
        self.with_queue(store, target, |area, _| {
            if !lease.live() {
                return Err(Error::InvalidReference);
            }
            area.shared_lease = Some(lease);
            Ok(())
        })
    }

    /// Capture the viewer's native proof and the public projection in one slot read.
    pub(crate) fn shared_snapshot(
        &self,
        store: &Store,
        access: &Access,
    ) -> std::result::Result<(Value, Option<Logical>), &'static str> {
        self.with_queue(store, access.target, |area, q| {
            access.check(&q)?;
            Ok(snapshot(access, area, &q, store))
        })
        .map_err(code)
    }

    /// Read and lookup are side-effect free, even when a client reconnects with the original ID.
    pub(crate) fn shared_read(
        &self,
        store: &Store,
        access: &Access,
        lookup: Option<&str>,
    ) -> Reply {
        let Some(id) = lookup else {
            return self.shared_snapshot(store, access).map(|(body, _)| body);
        };
        self.with_queue(store, access.target, |area, q| {
            access.check(&q)?;
            let found = access.receipt(area, &q, id, None)?;
            Ok(json!({"receipt":found.as_ref().map(|saved| wire_receipt(id, saved))}))
        })
        .map_err(code)
    }

    /// Submit an explicitly shared prompt through the ordinary append and idempotency path, never direct send.
    pub(crate) fn shared_send(
        &self,
        store: &Store,
        access: &Access,
        id: String,
        revision: u64,
        text: String,
        origin: Origin,
    ) -> Reply {
        if command(&text).is_some() {
            return Err("QUEUE_COMMAND_UNSUPPORTED");
        }
        let desktop = matches!(origin, Origin::Desktop);
        let (attachments, hashes) = match origin {
            Origin::Desktop => (vec![], vec![]),
            Origin::Mobile(photos) => photos.resolve(None).map_err(code)?,
        };
        if revision > SAFE || !images::caption(&text, !attachments.is_empty()) {
            return Err("INVALID_TASK");
        }
        let target = access.target;
        let (catalog, provider, model) = ordinary(store, target).map_err(code)?;
        let submission = Submission {
            access,
            id,
            desktop,
            hashes,
        };
        let input = TextSubmission {
            project_id: target.project_id,
            chat_area: target.chat_area,
            generation: target.generation,
            queue_id: target.queue_id,
            submission_id: scoped_id(&access.queue_id(), &submission.id),
            draft_revision: revision,
            revision: catalog,
            provider_id: provider,
            model_id: model,
            text,
            workflow: false,
            attachments,
        };
        let saved = self
            .enqueue(store, input, Some(&submission))
            .map_err(|err| {
                if err == Error::StaleRevision {
                    "SUBMISSION_CONFLICT"
                } else {
                    code(err)
                }
            })?;
        Ok(json!({"receipt":wire_receipt(&submission.id, &saved)}))
    }

    /// Apply an operation without a replacement image list. A caption-only save retains its images.
    pub(crate) fn shared_change(&self, store: &Store, access: &Access, op: Intent) -> Reply {
        self.shared_edit(store, access, op, None)
    }

    pub(crate) fn shared_logical(
        &self,
        store: &Store,
        access: &Access,
        op: Intent,
        claim: Logical,
    ) -> Reply {
        self.apply_shared(store, access, op, None, Some(claim))
    }

    pub(crate) fn shared_edit(
        &self,
        store: &Store,
        access: &Access,
        op: Intent,
        photos: Option<Photos>,
    ) -> Reply {
        self.apply_shared(store, access, op, photos, None)
    }

    /// Check authorization and the original edit revision under the FIFO writer. Persist all files
    /// before committing one new manifest, text and row revision. No network I/O runs under this lock.
    fn apply_shared(
        &self,
        store: &Store,
        access: &Access,
        op: Intent,
        photos: Option<Photos>,
        expected: Option<Logical>,
    ) -> Reply {
        use Intent::*;
        if photos.is_some() && !matches!(op, Save { .. }) {
            return Err("INVALID_IMAGE");
        }
        let target = access.target;
        let mut failure = STALE;
        self.with_queue(store, target, |area, mut q| {
            access.check(&q)?;
            let mut replacement = None;
            let editor_id = access.editor();
            let mut reply = json!({});
            let review = matches!(op, ReviewStop { .. } | ReviewResume { .. });
            let action = match op {
                Pause { queue_version } | Resume { queue_version } => {
                    if !access.all(&q) {
                        return Err(Error::InvalidReference);
                    }
                    if q.items.iter().any(|row| row["state"] == "unknown") {
                        failure = "REVIEW_REQUIRED";
                        return Err(Error::StaleRevision);
                    }
                    if !controls(access, area, &q).whole {
                        return Err(Error::StaleRevision);
                    }
                    if matches!(op, Pause { .. }) {
                        QueueAction::Pause { version: queue_version }
                    } else {
                        QueueAction::Resume { version: queue_version }
                    }
                }
                Begin { item_id, item_revision }
                | Cancel { item_id, item_revision }
                | Remove { item_id, item_revision }
                | Save { item_id, item_revision, .. } => {
                    let (row, actions) = controls::action_row(access, area, &q, item_id, item_revision)?;
                    let revision = item_revision;
                    let action = match op {
                        Begin { .. } => {
                            actions.begin?;
                            let files = images::authorized(row)?;
                            let text = row["text"].as_str().filter(|s| images::caption(s, !files.is_empty()))
                                .ok_or(Error::InvalidReference)?;
                            if row["sharedDesktop"] == true {
                                reply["desktopText"] = json!(text);
                            }
                            QueueAction::Begin { item_id, revision, editor_id }
                        }
                        Save { prompt, .. } => {
                            actions.save?;
                            if command(&prompt).is_some() {
                                failure = "QUEUE_COMMAND_UNSUPPORTED";
                                return Err(Error::StaleRevision);
                            }
                            let (attachments, hashes) = images::replacement(row, &prompt, photos)?;
                            replacement = Some((item_id, hashes));
                            QueueAction::Save { item_id, revision, editor_id, text: prompt, attachments }
                        }
                        Cancel { .. } => {
                            actions.cancel?;
                            QueueAction::Cancel { item_id, revision, editor_id }
                        }
                        Remove { .. } => {
                            actions.remove?;
                            QueueAction::Remove { item_id, revision }
                        }
                        _ => return Err(Error::InvalidData),
                    };
                    reply["itemRevision"] = json!(revision + 1);
                    action
                }
                StopItem { queue_version, item_id, item_revision }
                | ReviewStop { queue_version, item_id, item_revision, .. }
                | ReviewResume { queue_version, item_id, item_revision, .. } => {
                    let claim = controls(access, area, &q).idle.ok_or(Error::StaleRevision)?;
                    let execution_id = claim.execution();
                    if expected.is_some_and(|proof| proof != claim) || review != claim.review_id().is_some()
                        || q.version != queue_version || q.head != Some(item_id)
                        || q.items[0]["revision"] != item_revision || !(1..SAFE).contains(&item_revision)
                    {
                        return Err(Error::StaleRevision);
                    }
                    if !review {
                        hold_stranded(&mut q, execution_id, item_revision)?;
                        access.check(&q)?;
                        area.commit_user(store, &mut q)?;
                        return Ok(reply);
                    }
                    let keep_paused = matches!(op, ReviewStop { .. });
                    let matches_run = matches!(op, ReviewStop { review_id, .. } | ReviewResume { review_id, .. } if review_id == execution_id);
                    if !matches_run || (!keep_paused && !access.all(&q)) {
                        return Err(Error::StaleRevision);
                    }
                    QueueAction::Review { version: queue_version, execution_id, keep_paused }
                }
                _ => return Err(Error::InvalidData),
            };
            let decision = super::queue::ReviewCommit::capture(target, &q, &action)?;
            let session = store.session(target.project_id, target.chat_area)?;
            if !action.apply(&mut q, &session)? {
                return Err(Error::StaleRevision);
            }
            if let Some((item_id, hashes)) = replacement {
                let row = q.items.iter_mut().find(|row| row["itemId"] == item_id.to_string())
                    .ok_or(Error::StaleRevision)?;
                images::bind(row, &hashes)?;
            }
            access.check(&q)?;
            area.shared_lease = Some(access.lease.clone());
            area.commit_change(store, &mut q, decision)?;
            Ok(reply)
        })
        .map_err(|error| if error == Error::StaleRevision { failure } else { code(error) })
    }

    /// Controlled pipe for the shared answer/stop tests. No model, secrets or raw input logging.
    #[cfg(test)]
    pub(crate) fn control_fixture(store: &Store, project: Uuid) -> (Self, QueueTarget) {
        let r = Self::control_fixtures(store, &[project]);
        let target = r.control_target((project, crate::storage::Area::Main));
        (r, target)
    }

    /// The same for several projects, with both chats of each.
    #[cfg(test)]
    pub(crate) fn control_fixtures(store: &Store, projects: &[Uuid]) -> Self {
        let r = Self {
            registry: Default::default(),
            timeout: Duration::from_secs(5),
            launcher: |plan| {
                let mut cmd = std::process::Command::new("node");
                cmd.env_clear()
                    .env("PATH", std::env::var_os("PATH").unwrap());
                #[cfg(windows)]
                cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
                cmd.arg("-e").arg(r#"
                    const out = x => console.log(JSON.stringify({...x, session_id:process.argv[1]}));
                    let id;
                    require('node:readline').createInterface({input:process.stdin}).on('line', line => {
                        const m = JSON.parse(line);
                        if (m.type === 'user') {
                            id = m.uuid;
                            // Only the task probe creates this directory in its disposable projects.
                            // Record what the child actually received, never the message or image itself.
                            const fs = require('node:fs');
                            if (fs.existsSync('probe-inputs')) {
                                const digest = data => require('node:crypto').createHash('sha256').update(data).digest('hex');
                                const blocks = m.message.content.map(b => b.type === 'image'
                                    ? digest(Buffer.from(b.source.data,'base64')) : digest(b.text));
                                fs.appendFileSync('probe-inputs/'+process.argv[2], JSON.stringify({id,blocks})+'\n');
                            }
                            if (fs.existsSync('permission-on-input')) {
                                out({type:'control_request',executionId:id,request_id:'grant',
                                    request:{subtype:'can_use_tool',tool_name:'Write',tool_use_id:'marker',
                                    input:{file_path:fs.existsSync('document-on-input')?'NOTES.md':'approved-marker',content:'fixture'}}});
                                return;
                            }
                            out({type:'control_request', executionId:id, request_id:'q',
                                request:{subtype:'can_use_tool',tool_name:'AskUserQuestion',
                                    input:{questions:[{question:'Q', options:[{label:'X'}]}]}}});
                        } else if (m.type === 'control_response' && m.response.request_id === 'grant') {
                            if (m.response.response?.behavior === 'allow') {
                                const fs=require('node:fs'), input=m.response.response.updatedInput;
                                if(fs.existsSync('document-on-input')){
                                    if(input.file_path!=='NOTES.md'||input.content!=='fixture')process.exit(6);
                                    fs.writeFileSync('NOTES.md','fixture');
                                }
                                fs.writeFileSync('approved-marker','fixture');
                            }
                        } else if (m.type === 'control_response' && m.response.request_id === 'q'
                                   && require('node:fs').existsSync('finish-on-answer')) {
                            const failed = require('node:fs').existsSync('fail-on-answer');
                            if (require('node:fs').existsSync('answer-with-text')) {
                                for (const [message,text] of [['stage','internal-progress'],['final','## Ready\n\nVerified reply 🧪']]) {
                                    out({type:'assistant',executionId:id,message:{id:message,content:[{type:'text',text}]}});
                                }
                            }
                            out({type:'result',executionId:id,is_error:failed,
                                subtype:failed?'error_during_execution':'success',uuid:require('node:crypto').randomUUID()});
                        } else if (m.type === 'control_request') {
                            out({type:'control_response', response:{request_id:m.request_id,
                                subtype:'success',response:{pid:process.pid}}});
                            if (m.request.subtype === 'interrupt') {
                                const finish = () => out({type:'result',executionId:id,is_error:true,subtype:'cancelled',uuid:require('node:crypto').randomUUID()});
                                const fs = require('node:fs');
                                if (fs.existsSync('burst-before-terminal')) {
                                    for (let i = 0; i < 640; ++i) out({type:'stream_event',executionId:id,
                                        event:{type:'content_block_delta',index:0,delta:{type:'text_delta',text:'x'}}});
                                }
                                if (!fs.existsSync('hold-terminal')) finish();
                                else {
                                    const timer = setInterval(() => {
                                        if (fs.existsSync('release-terminal')) { clearInterval(timer); finish(); }
                                    }, 5);
                                    timer.unref();
                                }
                            }
                        }
                    });
                "#).arg(plan.session.to_string()).arg(match plan.key.1 {
                    crate::storage::Area::Main => "main",
                    crate::storage::Area::Parallel => "parallel",
                });
                Ok(cmd)
            },
            external: false,
            manager: Default::default(),
            browsers: Default::default(),
        };
        let startup = store.recover_open().unwrap();
        for project in projects {
            r.open(store, &startup, *project);
        }
        r
    }

    /// Synthetic provider receipts only. The separate CLI must still deliver the same text
    /// over its real pipe, and the normal terminal writer must seal it before a read can succeed.
    #[cfg(test)]
    pub(crate) fn control_document(&self, store: &Store, owner: Execution, end: bool) {
        use crate::providers::{Answer, Call, RequestSignal};
        let slot =
            self.registry.lock().unwrap().slots[&(owner.project_id, owner.chat_area)].clone();
        let mut area = slot.lock().unwrap();
        let stream = area.stream.as_mut().unwrap();
        let request = Uuid::new_v4();
        let mut answer = Answer::default();
        if !end {
            answer.calls.push(Call {
                id: "marker".into(),
                name: "Write".into(),
                arguments: json!({"file_path":"NOTES.md","content":"fixture"}),
            });
        }
        stream.observe_request(owner, request, None, false, RequestSignal::Sending);
        stream.bind_calls(request, &answer.calls, store, false, None);
        stream.observe_request(
            owner,
            request,
            None,
            false,
            RequestSignal::Completed(&answer),
        );
    }

    #[cfg(test)]
    pub(crate) fn control_reply(&self, owner: Execution) {
        use crate::providers::{Answer, RequestSignal};
        let slot =
            self.registry.lock().unwrap().slots[&(owner.project_id, owner.chat_area)].clone();
        let mut area = slot.lock().unwrap();
        let stream = area.stream.as_mut().unwrap();
        assert_eq!(stream.owner, owner);
        for (message, text) in [
            ("stage", "internal-progress"),
            ("final", "## Ready\n\nVerified reply 🧪"),
        ] {
            let answer = Answer {
                text: text.into(),
                ..Default::default()
            };
            let id = Uuid::new_v4();
            for signal in [
                RequestSignal::Sending,
                RequestSignal::Response(message),
                RequestSignal::Completed(&answer),
            ] {
                stream.observe_request(owner, id, None, false, signal);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn control_target(&self, key: super::Key) -> QueueTarget {
        let slot = self.registry.lock().unwrap().slots[&key].clone();
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let mut area = slot.lock().unwrap();
            if area.state.status == Status::Idle {
                area.state.execution_ready = true;
                return QueueTarget {
                    project_id: key.0,
                    chat_area: key.1,
                    generation: area.state.generation,
                    queue_id: area.queue.as_ref().unwrap().queue_id,
                };
            }
            assert!(Instant::now() < end && area.state.failure.is_none());
            drop(area);
            std::thread::yield_now();
        }
    }

    #[cfg(test)]
    pub(crate) fn control_timeout(&mut self, budget: Duration) {
        self.timeout = budget;
    }

    #[cfg(test)]
    pub(crate) fn hold_user_write(
        &self,
        t: QueueTarget,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let slot = self.registry.lock().unwrap().slots[&(t.project_id, t.chat_area)].clone();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, gate) = std::sync::mpsc::channel();
        let mut area = slot.lock().unwrap();
        assert_eq!(area.state.generation, t.generation);
        assert!(area.before_user_write.replace((entered, gate)).is_none());
        (ready, release)
    }

    #[cfg(test)]
    pub(crate) fn control_gate_taken(&self, t: QueueTarget) -> bool {
        let slot = self.registry.lock().unwrap().slots[&(t.project_id, t.chat_area)].clone();
        slot.lock().unwrap().write_gate.is_none()
    }

    #[cfg(test)]
    pub(crate) fn control_counts(
        &self,
        t: QueueTarget,
        gate: Option<std::sync::mpsc::Receiver<()>>,
    ) -> [usize; 3] {
        let slot = self.registry.lock().unwrap().slots[&(t.project_id, t.chat_area)].clone();
        let mut area = slot.lock().unwrap();
        if gate.is_some() {
            area.write_gate = gate;
        }
        area.flushed
    }

    /// A real stop is the sole remote path to an interrupt. Require the exact live written execution
    /// and queue version at signal time and a durable cancellation before reporting success.
    pub(crate) async fn shared_stop(
        &self,
        store: &Store,
        access: &Access,
        version: u64,
        run: Uuid,
        session: impl Fn(&Store) -> StopLogin + Send + Sync + 'static,
    ) -> Reply {
        let t = access.target;
        let owner = Execution {
            project_id: t.project_id,
            chat_area: t.chat_area,
            generation: t.generation,
            execution_id: run,
        };
        let mut access = access.clone();
        access.deadline = access.stop_deadline().ok_or(STALE)?;
        let (receipt, client, fingerprint, revision) = self
            .with_queue(store, t, |area, q| {
                access.check(&q)?;
                if q.version != version || controls(&access, area, &q).live != Some(owner) {
                    return Err(Error::StaleRevision);
                }
                let head = &q.items[0];
                let entry = q
                    .submissions
                    .iter()
                    .find(|s| s["submissionId"] == head["submissionId"])
                    .ok_or(Error::InvalidReference)?;
                let id = entry["clientSubmission"]
                    .as_str()
                    .ok_or(Error::InvalidReference)?;
                let receipt = access
                    .receipt(area, &q, id, None)?
                    .filter(|r| Some(r.item_id) == q.head && r.execution == Some(owner))
                    .ok_or(Error::InvalidReference)?;
                Ok((
                    receipt,
                    id.to_owned(),
                    entry["fingerprint"]
                        .as_str()
                        .ok_or(Error::InvalidReference)?
                        .to_owned(),
                    head["revision"].as_u64().ok_or(Error::InvalidReference)?,
                ))
            })
            .map_err(|_| STALE)?;
        let grant = Arc::new(StopGrant {
            access,
            version,
            receipt,
            client,
            fingerprint,
            revision,
            registry: Arc::downgrade(&self.registry),
            session: Box::new(session),
            #[cfg(test)]
            probe: stop_probe::ACTIVE.try_with(Arc::clone).ok(),
        });
        match self.stop_checked(owner, None, Some(&grant)).await {
            None => return Err(STALE),
            Some(TurnOutcome::Cancelled) => (),
            _ => return Err("QUEUE_OUTCOME_UNKNOWN"),
        }
        // A successor or a report ACK may have changed the queue. Match this
        // cancellation, never the current head or merely the outer login check.
        let confirm = || {
            #[cfg(test)]
            self.final_registry();
            self.with_queue(store, t, |_, q| {
                grant.access.check(&q)?;
                if !grant.recorded(&q, owner, "settled") {
                    return Err(Error::DurabilityUncertain);
                }
                let result = q
                    .results
                    .into_iter()
                    .find(|r| {
                        r["executionId"] == run.to_string()
                            && r["status"] == "cancelled"
                            && r["sharedScope"] == grant.access.lease.scope
                    })
                    .ok_or(Error::DurabilityUncertain)?;
                let login = (grant.session)(store);
                if !grant.live() {
                    return Err(Error::DurabilityUncertain);
                }
                Ok((result, login))
            })
        };
        match confirm() {
            Ok((_, StopLogin::Valid)) => return Ok(json!({})),
            Ok((saved, StopLogin::Busy(available))) => {
                // No slot or registry guard crosses this wait. Another change of the login
                // can win again; never loop, extend the grant or send a signal.
                if tokio::time::timeout_at(grant.deadline().into(), available)
                    .await
                    .is_ok()
                    && grant.live()
                    && let Ok((current, StopLogin::Valid)) = confirm()
                    && current == saved
                    && grant.live()
                {
                    return Ok(json!({}));
                }
            }
            _ => (),
        }
        Err("QUEUE_OUTCOME_UNKNOWN")
    }

    /// Recheck the exact version sampled for workspace.status. Do not create a
    /// viewer or renew a lease just to decide whether a question is visible.
    pub(crate) fn shared_status_owner(
        &self,
        store: &Store,
        target: QueueTarget,
        scope: &str,
        version: u64,
    ) -> Result<Option<(Execution, Vec<&'static str>)>> {
        self.with_queue(store, target, |area, q| {
            if q.version != version || q.version > SAFE {
                return Err(Error::StaleRevision);
            }
            let owner = controls::live(Binding { target, scope }, area, &q);
            Ok(owner.map(|owner| {
                let names = area
                    .stream
                    .as_ref()
                    .filter(|s| s.owner == owner && s.shared_written)
                    .map(|s| s.progress_names())
                    .unwrap_or_default();
                (owner, names)
            }))
        })
    }

    /// Only an explicitly shared active run may advertise its ID or pending questions.
    pub(crate) fn shared_owner(&self, store: &Store, access: &Access) -> Option<Execution> {
        self.with_queue(store, access.target, |area, q| {
            access.check(&q)?;
            Ok(controls(access, area, &q).live)
        })
        .ok()
        .flatten()
    }

    /// Filter to complete pending AskUserQuestion inputs. A permission modal can never be projected.
    pub(crate) fn shared_questions(&self, owner: Execution) -> Vec<(String, Value)> {
        let Some((packets, receiver)) = self.observe_view(owner) else {
            return Vec::new();
        };
        #[cfg(test)]
        super::tests::reservations::step(super::tests::reservations::Step::QuestionsCopied);
        let rows = packets.iter().filter_map(|packet| {
            let Output::Question { request_id, questions } = &packet.event else {
                return None;
            };
            let questions = questions.as_array()?;
            if !(1..=4).contains(&questions.len()) {
                return None;
            }
            let mut projected = Vec::new();
            for question in questions {
                let text = question["question"].as_str().filter(|s| s.len() <= 2000 && visible(s))?;
                let choices = question["options"].as_array()?;
                if !(1..=4).contains(&choices.len()) {
                    return None;
                }
                let mut options = Vec::new();
                for choice in choices {
                    let label = choice["label"].as_str().filter(|s| s.len() <= 300 && visible(s))?;
                    options.push(json!({"label":label}));
                }
                projected.push(json!({"question":text,"multiSelect":question["multiSelect"]==true,"options":options}));
            }
            let body = Value::Array(projected);
            (body.to_string().len() < 31000).then(|| (request_id.clone(), body))
        }).take(4).collect();
        if receiver.available() {
            rows
        } else {
            Vec::new()
        }
    }

    /// Reserve only an answer, never permission approval, and wait for the original writer's checkpoint.
    pub(crate) async fn shared_answer(
        &self,
        store: &Store,
        access: &Access,
        owner: Execution,
        key: &str,
        replies: Vec<QuestionReply>,
    ) -> Reply {
        if self.shared_owner(store, access) != Some(owner) {
            return Err("QUESTION_EXPIRED");
        }
        let receipt = self
            .reserve_checked_answer(
                owner,
                key,
                ControlDecision::Respond { replies },
                Some(access),
            )
            .ok_or("QUESTION_EXPIRED")?;
        let saved = receipt.await.map_err(|_| "QUESTION_EXPIRED")?;
        if saved.execution != owner
            || saved.request_id != key
            || !self.matches_history_view(access.target)
            || !access.lease.live()
            || steady() >= access.deadline
        {
            return Err("QUESTION_EXPIRED");
        }
        Ok(json!({}))
    }

    /// Build a private capability list only for the requesting viewer. No provider endpoint, credential
    /// or internal model ID leaves the host. Unavailable choices are omitted rather than substituted.
    pub(crate) fn shared_models(
        &self,
        store: &Store,
        access: &Access,
        choices: &mut Vec<Choice>,
    ) -> Reply {
        if !access.models {
            return Err("QUEUE_UNAVAILABLE");
        }
        self.with_queue(store, access.target, |area, q| {
            access.check(&q)?;
            if !access.all(&q) {
                return Err(Error::InvalidReference);
            }
            if !area.can_send_direct() || q.head.is_some() || !q.items.is_empty() || q.paused.is_some() {
                return Err(Error::ProjectBusy);
            }
            let rows = store.provider_rows()?;
            let revision = rows.first().ok_or(Error::InvalidReference)?.revision;
            store.request_settings(access.target.project_id, access.target.chat_area, |prefs, catalog| {
                let mut options = Vec::new();
                let mut partial = false;
                let selected = prefs.normal_model_id.or(catalog.default_model_id);
                for model in &catalog.models {
                    if catalog.active_model(model.provider_id, &model.model_id).is_err() {
                        continue;
                    }
                    if !model_label(&model.model_id) || options.len() >= 100 {
                        partial = true;
                        continue;
                    }
                    let key = digest(Uuid::new_v4().as_bytes());
                    choices.push(Choice {
                        key: key.clone(), target: access.target, version: q.version,
                        until: Until::after(Duration::from_secs(60)),
                        revision, prior: prefs.normal_model_id, model: model.id,
                    });
                    options.push(json!({"key":key,"label":model.model_id,"selected":selected==Some(model.id)}));
                }
                Ok(json!({"models":{"options":options,"partial":partial}}))
            })
        }).map_err(code)
    }

    /// Compare the viewer's choice and current queue while idle. This never sends a test request or wakes work.
    pub(crate) fn shared_model_save(
        &self,
        store: &Store,
        access: &Access,
        version: u64,
        choice: Choice,
    ) -> Reply {
        if !access.models {
            return Err("QUEUE_UNAVAILABLE");
        }
        self.with_queue(store, access.target, |area, q| {
            access.check(&q)?;
            if q.version != version
                || choice.version != version
                || choice.target != access.target
                || choice.until.past()
                || !access.all(&q)
            {
                return Err(Error::StaleRevision);
            }
            if !area.can_send_direct()
                || q.head.is_some()
                || !q.items.is_empty()
                || q.paused.is_some()
            {
                return Err(Error::ProjectBusy);
            }
            store.choose_remote_normal(
                access.target.project_id,
                access.target.chat_area,
                choice.revision,
                choice.prior,
                choice.model,
            )?;
            Ok(json!({"appliedModelKey":choice.key}))
        })
        .map_err(code)
    }
}

/// Tests set the steady clock. The calendar follows it.
#[cfg(test)]
impl From<Instant> for Until {
    fn from(steady: Instant) -> Self {
        let (now, today) = (Instant::now(), SystemTime::now());
        let calendar = match steady.checked_duration_since(now) {
            Some(left) => today + left,
            None => today - now.duration_since(steady),
        };
        Self { steady, calendar }
    }
}

/// A computer that slept for a night finds its rights ended, although the steady clock has hardly moved. A clock that was set
/// back prolongs nothing. Each of the other parts ends them alone as well.
#[cfg(test)]
#[test]
fn rights_end_with_the_first_of_their_parts() {
    let hour = Duration::from_secs(3600);
    let [grant, link] = [Arc::new(()), Arc::new(())];
    let clock = Arc::new(Mutex::new(Until::after(hour)));
    let lease = Lease {
        scope: "fixture".into(),
        provenance: None,
        account: Arc::downgrade(&grant),
        link: Arc::downgrade(&link),
        connection: Arc::downgrade(&clock),
        expires: u64::MAX,
    };
    for (steady, calendar) in [
        (Instant::now() + hour, SystemTime::now() - hour),
        (Instant::now(), SystemTime::now() + hour),
    ] {
        *clock.lock().unwrap() = Until { steady, calendar };
        assert!(!lease.live());
    }
    *clock.lock().unwrap() = Until::after(hour);
    assert!(lease.live());
    for part in 0..4 {
        let mut other = lease.clone();
        match part {
            0 => other.account = Weak::new(),
            1 => other.link = Weak::new(),
            2 => other.connection = Weak::new(),
            _ => other.expires = 0,
        }
        assert!(!other.live(), "{part}");
    }
}

#[cfg(test)]
pub(crate) mod stop_probe;
