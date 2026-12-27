//! Recovery has three independent consumers: startup, history display and the native report outbox.
//! None receives a command sender. In particular a transcript can never become a queue submission.
use super::{
    Area, AreaPreferences, Context, Error, Project, ProjectState, Queue, Result, Store, lock,
    transcript,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};
use uuid::Uuid;

pub(super) mod history;
pub use history::Message;

/// Inputs for an idle runtime, not a task to send. A dispatcher must reread the current queue to claim work.
#[derive(Clone)]
pub struct PreparedArea {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub cwd: PathBuf,
    pub preferences: AreaPreferences,
    pub context: Context,
    pub queue_id: Uuid,
    pub queue_version: u64,
    pub(crate) claim_generation: Option<u64>,
    pub paused: Option<String>,
}

impl PreparedArea {
    /// A preferences save cannot transfer ownership or lower the version floor.
    pub(crate) fn same_target(&self, latest: &Self) -> bool {
        self.project_id == latest.project_id
            && self.chat_area == latest.chat_area
            && self.cwd == latest.cwd
            && self.queue_id == latest.queue_id
            && self.queue_version <= latest.queue_version
            && self.context.generation == latest.context.generation
            && self.context.resume_id == latest.context.resume_id
    }
}

/// One launch snapshot, resolved while the same project writer still protects
/// the selection. No catalog, cache guard or credentials leave preparation.
pub(crate) struct RuntimeInputs {
    pub cwd: PathBuf,
    pub context: Context,
    pub profile: PathBuf,
    pub queue: Queue,
    pub settings: super::ModelSettings,
    pub permission: super::Permission,
    /// Filled in by the runtime when third-party tools are available in chat.
    pub tools: Option<std::sync::Arc<crate::mcp::catalog::Catalog>>,
}

/// Per-area outcomes let a broken parallel queue fail without disabling the main area or another project.
#[derive(Default)]
pub struct Startup {
    pub areas: HashMap<(Uuid, Area), Result<PreparedArea>>,
}

/// Only public display fields reach the renderer. No resume identifier, raw result or report is exposed.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AreaView {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub messages: Vec<Message>,
    pub queue: QueueView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_decision: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub review_decisions: Vec<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub queue_pending: bool,
    pub draft: DraftView,
    /// Picker metadata only. A broken unrelated catalog never prevents reading existing history.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<super::ModelChoices>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_model: Option<super::ModelKey>,
    pub image_tools: Option<super::images::View>,
    /// Known calls only. A read failure must not look like an empty review list.
    #[serde(skip_serializing_if = "is_zero")]
    pub lost_calls: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub receipts_unavailable: bool,
    pub image_context: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_todos: Option<crate::runtime::NativeTodos>,
    /// Expose only recognized controls, never raw project data or key references.
    pub policy: Option<super::AreaPolicy>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl AreaView {
    /// Only acknowledge the requesting document's own confirmed leases.
    pub fn bind_editor(&mut self, editor: Option<Uuid>) {
        for item in &mut self.queue.items {
            item.editable_here = !self.queue_pending
                && item.state == "editing"
                && editor.is_some_and(|id| !id.is_nil() && item.editor == Some(id));
        }
    }
}

/// Only the native project state selects the allowed projection. Archives have no queue or draft fields.
#[derive(Serialize)]
#[serde(
    tag = "state",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum DisplayView {
    Open(Box<AreaView>),
    Archived {
        project_id: Uuid,
        chat_area: Area,
        messages: Vec<Message>,
    },
}

/// A draft contains display names and opaque area-local resource IDs, never absolute file paths.
#[derive(Serialize)]
pub struct DraftView {
    pub text: String,
    pub attachments: Vec<Resource>,
}

/// Presentation data only. A name cannot be used to open any file.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resource {
    pub resource_id: Uuid,
    pub name: String,
    pub image: bool,
}

/// A read-only queue snapshot for the shared renderer; never a second scheduler.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) batch: Option<super::batch::BatchView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<crate::runtime::Activity>,
    pub queue_id: Uuid,
    pub version: u64,
    pub paused: Option<String>,
    pub items: Vec<ItemView>,
}

/// Keep recovered work visible without transferring execution ownership or editor rights.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemView {
    #[serde(skip)]
    editor: Option<Uuid>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub editable_here: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_generation: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_anchor: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_turn: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_at_ms: Option<u64>,
    /// Committed workflow cursor and maintenance status, never additional queue items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_done: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) plan: Option<crate::runtime::task_mcp::Plan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flow_status: Option<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub task_flow: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub direct_only: bool,
    pub auto_compacting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_task_id: Option<Uuid>,
    pub item_id: String,
    pub revision: u64,
    pub sequence: u64,
    pub state: String,
    pub text: String,
    pub attachments: Vec<Resource>,
}

/// The original envelope stays native until an authenticated transport can verify its binding.
pub struct PendingReport {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub queue_id: Uuid,
    pub execution_id: String,
    pub envelope: Value,
    /// Where its message was authorized, as the result says it.
    pub provenance: Option<Value>,
}

/// Check redundant routing metadata, if present, against the file owner rather than trusting the payload.
fn check_owner(value: &Value, id: Uuid, area: Area, queue: Uuid) -> Result<()> {
    if !value.is_object()
        || value.get("projectId").is_some_and(|v| v != &id.to_string())
        || value.get("chatArea").is_some_and(|v| v != area.name())
        || value
            .get("queueId")
            .is_some_and(|v| v != &queue.to_string())
    {
        return Err(Error::InvalidReference);
    }
    Ok(())
}

/// Stored execution identifiers are opaque. Blank IDs cannot associate a report with a result.
fn identifier(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or(Error::InvalidData)
}

/// Index results by execution, allowing a separate resultId to be used in a transcript event.
pub(super) struct Results<'a> {
    project: Uuid,
    area: Area,
    queue: &'a Queue,
    ordered: Vec<&'a Value>,
    by_execution: HashMap<&'a str, &'a Value>,
    references: HashMap<&'a str, &'a str>,
}

impl<'a> Results<'a> {
    /// Ignore exact replay of a terminal record, but reject any ambiguous identity or conflicting payload.
    pub(super) fn read(queue: &'a Queue, id: Uuid, area: Area) -> Result<Self> {
        if queue.queue_id.is_nil() || queue.version == 0 {
            return Err(Error::InvalidData);
        }
        let mut results = Self {
            project: id,
            area,
            queue,
            ordered: vec![],
            by_execution: HashMap::new(),
            references: HashMap::new(),
        };
        for row in &queue.results {
            let execution = identifier(&row["executionId"])?;
            // An explicit historical route can differ from the viewing area
            // only with a unique, matching retired execution in this queue.
            let mut origin = area;
            if row.get("chatArea").is_some_and(|v| v != area.name()) {
                let mut receipts = queue
                    .submissions
                    .iter()
                    .filter(|s| s["itemId"] == row["itemId"]);
                let receipt = receipts.next().ok_or(Error::InvalidReference)?;
                let owner: crate::runtime::Execution =
                    serde_json::from_value(receipt["execution"].clone())
                        .map_err(|_| Error::InvalidReference)?;
                if receipts.next().is_some()
                    || owner.generation == 0
                    || owner.project_id != id
                    || owner.execution_id.is_nil()
                    || owner.execution_id.to_string() != execution
                    || receipt["chatArea"] != owner.chat_area.name()
                    || receipt["projectId"] != id.to_string()
                    || receipt["queueId"] != queue.queue_id.to_string()
                    || !row["itemId"].is_string()
                    || queue.items.iter().any(|i| i["itemId"] == row["itemId"])
                {
                    return Err(Error::InvalidReference);
                }
                origin = owner.chat_area;
            }
            check_owner(row, id, origin, queue.queue_id)?;
            if let Some(prior) = results.by_execution.insert(execution, row) {
                if prior != row {
                    return Err(Error::InvalidData);
                }
                continue;
            }
            let reference = row
                .get("resultId")
                .map(identifier)
                .transpose()?
                .unwrap_or(execution);
            for key in [execution, reference] {
                if results
                    .references
                    .insert(key, execution)
                    .is_some_and(|prior| prior != execution)
                {
                    return Err(Error::InvalidReference);
                }
            }
            results.ordered.push(row);
        }
        Ok(results)
    }

    /// A stale item is complete only with a matching, explicit terminal outcome from queue.json.
    fn settled(&self, item: &Value) -> Result<bool> {
        let Some(execution) = item.get("executionId").filter(|v| !v.is_null()) else {
            return Ok(false);
        };
        let Some(result) = self.by_execution.get(identifier(execution)?) else {
            return Ok(false);
        };
        if result
            .get("itemId")
            .is_some_and(|v| Some(v) != item.get("itemId").or_else(|| item.get("id")))
        {
            return Err(Error::InvalidReference);
        }
        Ok(matches!(
            result["status"].as_str(),
            Some("succeeded" | "failed" | "cancelled")
        ))
    }
}

/// Reuse exactly the verified review history exposed by load_area.
pub(crate) fn reviewed(
    queue: &Queue,
    owner: crate::runtime::Execution,
    submission: Uuid,
) -> Result<bool> {
    let results = Results::read(queue, owner.project_id, owner.chat_area)?;
    Ok(history::verified_decisions(&results).iter().any(|d| {
        d["submissionId"] == submission.to_string()
            && d["generation"] == owner.generation
            && d["executionId"] == owner.execution_id.to_string()
            && matches!(d["action"].as_str(), Some("review" | "stop"))
    }))
}

/// Writers and readers must agree on the history behind the same claim.
pub(crate) fn can_append_decision(
    queue: &Queue,
    row: &Value,
    owner: crate::runtime::Execution,
) -> Result<bool> {
    if row.get("reviewDecision").is_none() && row.get("reviewDecisions").is_none() {
        return Ok(true);
    }
    let results = Results::read(queue, owner.project_id, owner.chat_area)?;
    Ok(history::can_append_decision(
        &results,
        row,
        owner.execution_id,
    ))
}

/// A valid history prefix is not proof that the new disposition is valid.
pub(crate) fn valid_new_decision(
    queue: &Queue,
    row: &Value,
    owner: crate::runtime::Execution,
) -> Result<bool> {
    let results = Results::read(queue, owner.project_id, owner.chat_area)?;
    Ok(
        history::decision(&results, row, &row["reviewDecision"]).is_some_and(|d| {
            d["executionId"] == json!(owner.execution_id) && history::active_decision(queue, &d)
        }),
    )
}

/// Expire non-replayable controls when their original process disappears. Keep only opaque audit metadata.
pub(crate) fn expire_controls(submissions: &mut [Value], execution: &str) -> bool {
    let mut changed = false;
    for row in submissions
        .iter_mut()
        .filter(|row| row["execution"]["executionId"] == execution)
    {
        if let Some(records) = row.get_mut("controls").and_then(Value::as_array_mut) {
            for record in records.iter_mut().filter(|v| v["state"] == "pending") {
                record["state"] = "expired".into();
                changed = true;
            }
        }
    }
    changed
}

/// Preserve queue payloads and revision identities. Claimed or possibly written inputs must be reviewed.
/// An obsolete editor cannot keep its lease; the last saved text remains waiting under a restart pause.
fn hold_previous_work(queue: &mut Queue, id: Uuid, area: Area) -> Result<bool> {
    let results = Results::read(queue, id, area)?;
    let mut changed = false;
    let mut unknown = false;
    let mut updates = Vec::new();
    for (index, item) in queue.items.iter().enumerate() {
        check_owner(item, id, area, queue.queue_id)?;
        if results.settled(item)? {
            continue;
        }
        let state = item["state"].as_str();
        let uncertain = !item["executionId"].is_null()
            || matches!(item["phase"].as_str(), Some("claimed" | "written"))
            || !matches!(state, Some("waiting" | "editing" | "failed" | "cancelled"));
        let next = if uncertain {
            unknown = true;
            "unknown"
        } else if state == Some("editing") {
            "waiting"
        } else {
            continue;
        };
        if state != Some(next) {
            updates.push((index, next));
        }
    }
    // The results index borrows the queue. Finish all settlement checks before mutating its submissions.
    for item in &queue.items {
        if let Some(execution) = item["executionId"].as_str() {
            changed |= expire_controls(&mut queue.submissions, execution);
        }
    }
    for (index, state) in updates {
        let item = &mut queue.items[index];
        if let Some(revision) = item.get_mut("revision") {
            let next = revision
                .as_u64()
                .and_then(|n| n.checked_add(1))
                .ok_or(Error::InvalidData)?;
            *revision = next.into();
        }
        if state == "waiting" {
            item.as_object_mut()
                .ok_or(Error::InvalidData)?
                .remove("editorId");
        }
        item["state"] = state.into();
        changed = true;
    }
    // A shared claim interrupted by a restart is a review notice, not a successful completion.
    // Its result survives confirmation, so a subsequent restart cannot enqueue a second notice.
    if let Some(item) = queue.items.first()
        && item["state"] == "unknown"
        && item.get("sharedScope").is_some()
        && let Some(execution) = item["executionId"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        && !queue
            .results
            .iter()
            .any(|r| r["executionId"] == item["executionId"])
    {
        changed |= queue.record_shared(execution, "unknown")?;
    }
    if queue.paused.is_none() && (!queue.items.is_empty() || queue.head.is_some()) {
        queue.paused = Some(
            if unknown || queue.items.is_empty() {
                "unknown"
            } else {
                "restarted"
            }
            .into(),
        );
        changed = true;
    }
    Ok(changed)
}

/// Deserialize just the item fields required for display. Do not forward arbitrary saved JSON to JS.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedItem {
    #[serde(alias = "id")]
    item_id: String,
    revision: Option<u64>,
    sequence: Option<u64>,
    state: Option<String>,
    #[serde(default)]
    text: String,
    #[serde(default)]
    attachments: Vec<super::Attachment>,
}

/// Discard local resource paths, hashes and other internal attachment metadata at the IPC boundary.
fn resources(attachments: Vec<super::Attachment>) -> Vec<Resource> {
    attachments
        .into_iter()
        .map(|a| Resource {
            resource_id: a.id,
            image: crate::runtime::attachments::image_type(&a.name).is_some(),
            name: a.name,
        })
        .collect()
}

/// Only a uniquely bound unknown head may carry a prior process identity.
fn claim_generation(queue: &Queue, id: Uuid, area: Area) -> Option<u64> {
    let head = queue.items.first()?;
    if head["state"] != "unknown" || head["itemId"] != json!(queue.head?) {
        return None;
    }
    let mut rows = queue
        .submissions
        .iter()
        .filter(|s| s["itemId"] == head["itemId"] || s["submissionId"] == head["submissionId"]);
    let row = rows.next()?;
    let owner: crate::runtime::Execution = serde_json::from_value(row["execution"].clone()).ok()?;
    (rows.next().is_none()
        && row["itemId"] == head["itemId"]
        && row["submissionId"] == head["submissionId"]
        && row["projectId"] == json!(id)
        && row["chatArea"] == area.name()
        && row["queueId"] == json!(queue.queue_id)
        && owner.project_id == id
        && owner.chat_area == area
        && !owner.execution_id.is_nil()
        && json!(owner.execution_id) == head["executionId"]
        && (1..9_007_199_254_740_991).contains(&owner.generation))
    .then_some(owner.generation)
}

/// Rebuild visible rows only from the stored queue, suppressing already-settled executions.
fn queue_view(queue: &Queue, results: &Results<'_>, id: Uuid, area: Area) -> Result<QueueView> {
    let mut items = Vec::new();
    let mut ids = HashSet::new();
    for (index, raw) in queue.items.iter().enumerate() {
        check_owner(raw, id, area, queue.queue_id)?;
        if results.settled(raw)? {
            continue;
        }
        let row = SavedItem::deserialize(raw).map_err(|_| Error::InvalidData)?;
        if row.item_id.trim().is_empty() || !ids.insert(row.item_id.clone()) {
            return Err(Error::InvalidData);
        }
        let state = match row.state.as_deref() {
            Some("waiting" | "editing" | "dispatching" | "running" | "failed" | "cancelled") => {
                row.state.unwrap()
            }
            _ => "unknown".into(),
        };
        if raw.get("flowDone").is_some() {
            crate::runtime::workflow::prompt(raw)?;
        }
        items.push(ItemView {
            editor: raw["editorId"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok()),
            editable_here: false,
            claim_generation: if index == 0 {
                claim_generation(queue, id, area)
            } else {
                None
            },
            display_anchor: raw["displayAnchor"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok()),
            display_turn: raw["displayTurn"]
                .as_u64()
                .filter(|n| (1..=1_000_000).contains(n)),
            submitted_at_ms: raw["submittedAtMs"].as_u64(),
            flow_done: raw["flowDone"].as_u64(),
            flow_status: crate::runtime::task_mcp::display(raw)?,
            plan: crate::runtime::task_mcp::plan(raw)?,
            task_flow: raw["taskFlow"] == true,
            direct_only: raw["directOnly"] == true,
            auto_compacting: raw["autoCompacting"] == true,
            failure_reason: match raw["failureReason"].as_str() {
                Some("attachment") => Some("attachment"),
                Some("autoContinue")
                    if raw["taskFlow"] == true && state == "waiting" && queue.paused.is_some() =>
                {
                    Some("autoContinue")
                }
                _ => None,
            },
            execution_id: raw["executionId"]
                .as_str()
                .and_then(|v| Uuid::parse_str(v).ok()),
            image_task_id: raw["imageTaskId"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok()),
            item_id: row.item_id,
            revision: row.revision.unwrap_or(0),
            sequence: row.sequence.unwrap_or(index as u64 + 1),
            state,
            text: if raw.get("imageTaskId").is_some() {
                raw["imageSummary"].as_str().unwrap_or_default().to_owned()
            } else {
                row.text
            },
            attachments: resources(row.attachments),
        });
    }
    Ok(QueueView {
        batch: super::batch::project(queue, &items),
        activity: None,
        queue_id: queue.queue_id,
        version: queue.version,
        paused: queue.paused.clone(),
        items,
    })
}

impl AreaPreferences {
    fn model_ids(&self) -> impl Iterator<Item = Uuid> {
        [
            self.normal_model_id,
            self.task_flow_model_id,
            self.compaction_model_id,
            self.image_model_id,
        ]
        .into_iter()
        .flatten()
    }

    fn validate_selection(&self, catalog: &super::Catalog) -> Result<()> {
        for id in self.model_ids() {
            if !catalog.models.iter().any(|m| m.id == id) {
                return Err(Error::InvalidReference);
            }
        }
        Ok(())
    }
}

impl Store {
    /// Check identity without turning a disabled model into an unreadable history. Request routing
    /// separately requires an enabled pair and must not substitute a default for a retired choice.
    pub(super) fn check_selection(&self, prefs: &AreaPreferences) -> Result<()> {
        if prefs.model_ids().next().is_none() {
            return Ok(());
        }
        prefs.validate_selection(&self.catalog()?)
    }

    /// Read one already-checked project's preferences, context and queue, in that order. Never open history.
    fn prepare_area(&self, project: &Project, area: Area) -> Result<PreparedArea> {
        let prefs = match area {
            Area::Main => &project.main,
            Area::Parallel => &project.parallel,
        };
        self.check_selection(prefs)?;
        let session = self.session(project.project_id, area)?;
        let (context, mut queue) = session.recovery_snapshot()?;
        if hold_previous_work(&mut queue, project.project_id, area)? {
            queue.version = queue.version.checked_add(1).ok_or(Error::StaleRevision)?;
            // The area owner checks queue identity and version again, including after concurrent updates.
            session.save_queue(&queue)?;
        }
        Ok(PreparedArea {
            project_id: project.project_id,
            chat_area: area,
            cwd: project.path.clone(),
            preferences: prefs.clone(),
            context,
            queue_id: queue.queue_id,
            queue_version: queue.version,
            claim_generation: claim_generation(&queue, project.project_id, area),
            paused: queue.paused,
        })
    }

    /// Return only a still-open, canonical project. Callers hold the project writer through preparation.
    pub(super) fn recovery_project(&self, id: Uuid) -> Result<Option<Project>> {
        let project = self.project(id)?;
        if project.state != ProjectState::Open || project.closing.is_some() {
            return Ok(None);
        }
        if !project.path.is_dir()
            || project
                .path
                .canonicalize()
                .map_err(|_| Error::InvalidDirectory)?
                != project.path
        {
            return Err(Error::InvalidDirectory);
        }
        Ok(Some(project))
    }

    /// Read only a still-open area's authoritative queue for a native handoff, never for history replay.
    pub(crate) fn active_queue(
        &self,
        id: Uuid,
        area: Area,
        cwd: &std::path::Path,
    ) -> Result<Queue> {
        self.read_active_queue(id, area, cwd, |s| s.queue())
    }

    pub(crate) fn read_active_queue(
        &self,
        id: Uuid,
        area: Area,
        cwd: &std::path::Path,
        read: impl FnOnce(&super::Session<'_>) -> Result<Queue>,
    ) -> Result<Queue> {
        let _guard = lock(&self.projects)?;
        if self
            .recovery_project(id)?
            .is_none_or(|project| project.path != cwd)
        {
            return Err(Error::InvalidDirectory);
        }
        read(&self.session(id, area)?)
    }

    /// Read one validated catalog for both model identity and launch parameters.
    /// A visible but unconfirmed preference write cannot replace the caller's
    /// confirmed snapshot, even if the new selection would otherwise be valid.
    pub(crate) fn runtime_inputs(&self, prepared: &PreparedArea) -> Result<RuntimeInputs> {
        let _guard = lock(&self.projects)?;
        let project = self
            .recovery_project(prepared.project_id)?
            .filter(|project| !project.removed)
            .ok_or(Error::InvalidReference)?;
        let prefs = match prepared.chat_area {
            Area::Main => project.main,
            Area::Parallel => project.parallel,
        };
        if project.path != prepared.cwd || prefs != prepared.preferences {
            return Err(Error::StaleRevision);
        }
        let catalog = self.catalog()?;
        prefs.validate_selection(&catalog)?;
        let selected = prefs.normal_model_id.or(catalog.default_model_id);
        let settings = catalog
            .models
            .iter()
            .find(|m| Some(m.id) == selected && m.enabled)
            .map(|m| m.settings.clone())
            .unwrap_or_else(|| super::ModelSettings {
                context_length: catalog.default_context_length(),
                ..Default::default()
            });
        let permission = prefs.policy()?.permission_mode;
        let session = self.session(prepared.project_id, prepared.chat_area)?;
        let (context, queue) = session.launch_snapshot()?;
        if context.generation != prepared.context.generation
            || context.resume_id != prepared.context.resume_id
            || queue.queue_id != prepared.queue_id
            || queue.version < prepared.queue_version
        {
            return Err(Error::StaleRevision);
        }
        Ok(RuntimeInputs {
            cwd: project.path,
            context,
            profile: session.cli_profile()?,
            queue,
            settings,
            permission,
            tools: None,
        })
    }

    /// Reconcile an interrupted operation before explicitly releasing its hold. Never plan a launch here.
    pub(crate) fn hold_interrupted(&self, id: Uuid) -> Result<()> {
        for area in [Area::Main, Area::Parallel] {
            let session = self.session(id, area)?;
            let mut queue = session.queue()?;
            session.confirm_queue(&queue)?;
            if hold_previous_work(&mut queue, id, area)? {
                queue.version = queue.version.checked_add(1).ok_or(Error::StaleRevision)?;
                session.save_barrier(&queue)?;
            }
        }
        Ok(())
    }

    /// Recheck lifecycle and canonical source before touching either area. Never follow a relocated alias.
    pub fn recover_project(&self, id: Uuid) -> Result<Option<[Result<PreparedArea>; 2]>> {
        let _guard = lock(&self.projects)?;
        let Some(mut project) = self.recovery_project(id)? else {
            return Ok(None);
        };
        self.inherit_workspace(&mut project)?;
        Ok(Some(
            [Area::Main, Area::Parallel].map(|area| self.prepare_area(&project, area)),
        ))
    }

    /// Prepare only open projects at cold start. An unreadable area does not take the other areas down.
    pub fn recover_open(&self) -> Result<Startup> {
        let mut startup = Startup::default();
        for project in self.list_projects()? {
            if project.state == ProjectState::Open {
                startup.prepare(self, project.project_id);
            }
        }
        Ok(startup)
    }

    /// Display-only access also works for archived projects without a source folder, context or CLI.
    pub fn history(&self, id: Uuid, area: Area) -> Result<Vec<Message>> {
        let (queue, snapshot, _) = self.session(id, area)?.view_snapshot()?;
        let results = Results::read(&queue, id, area)?;
        let mut messages = history::rebuild(snapshot, &results)?;
        if queue.paused.as_deref() == Some("manual") {
            history::project_kept(
                &mut messages,
                &results,
                &history::verified_decisions(&results),
            );
        }
        Ok(messages)
    }

    /// Whether finished work that a phone has not heard about is all that keeps this chat open. It only explains a refused
    /// switch, which decides under its own locks.
    pub fn waits_for_delivery(&self, id: Uuid, area: Area) -> bool {
        self.session(id, area)
            .and_then(|session| session.report_snapshot())
            .is_ok_and(|q| q.head.is_none() && q.items.is_empty() && !q.pending_reports.is_empty())
    }

    /// The queue of an open project that is not being closed. Its folder may be gone: what a phone has not heard is not in
    /// there.
    pub(crate) fn outbox_queue(&self, id: Uuid, area: Area) -> Result<Queue> {
        let _guard = lock(&self.projects)?;
        let project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::ProjectBusy);
        }
        self.session(id, area)?.request_queue()
    }

    /// Read the outbox independently of launch and display. Keep every original report until matched ACK.
    pub fn pending_reports(&self, id: Uuid, area: Area) -> Result<Vec<PendingReport>> {
        let queue = self.session(id, area)?.report_snapshot()?;
        let results = Results::read(&queue, id, area)?;
        let mut seen = HashMap::new();
        let mut pending = vec![];
        for envelope in &queue.pending_reports {
            check_owner(envelope, id, area, queue.queue_id)?;
            let execution = identifier(&envelope["executionId"])?;
            let result = results
                .by_execution
                .get(execution)
                .ok_or(Error::InvalidReference)?;
            if envelope.get("runId").is_some_and(|v| v != execution)
                || ["itemId", "resultId", "status"].iter().any(|key| {
                    envelope
                        .get(key)
                        .is_some_and(|v| Some(v) != result.get(key))
                })
            {
                return Err(Error::InvalidReference);
            }
            if let Some(prior) = seen.insert(execution, envelope) {
                if prior != envelope {
                    return Err(Error::InvalidData);
                }
                continue;
            }
            pending.push(PendingReport {
                project_id: id,
                chat_area: area,
                queue_id: queue.queue_id,
                execution_id: execution.into(),
                envelope: envelope.clone(),
                provenance: result.get("sharedProvenance").cloned(),
            });
        }
        Ok(pending)
    }
}

impl Startup {
    /// Hydrate only previously unconfigured areas after the first workspace template is saved.
    /// Never repeat cold queue recovery or change a live session's context.
    pub fn inherit_defaults(&mut self, store: &Store) -> Result<()> {
        let _writer = lock(&store.projects)?;
        for mut project in store
            .list_projects()?
            .into_iter()
            .filter(|p| p.state == ProjectState::Open && p.closing.is_none())
        {
            store.inherit_workspace(&mut project)?;
            for (area, prefs) in [
                (Area::Main, project.main),
                (Area::Parallel, project.parallel),
            ] {
                if let Some(Ok(prepared)) = self.areas.get_mut(&(project.project_id, area)) {
                    prepared.preferences = prefs;
                }
            }
        }
        Ok(())
    }

    /// Register the two outcomes together. Directory errors have no eligible runtime on either side.
    pub fn prepare(&mut self, store: &Store, id: Uuid) {
        let outcomes = match store.recover_project(id) {
            Ok(Some(pair)) => pair,
            Ok(None) => {
                self.areas.retain(|(project, _), _| *project != id);
                return;
            }
            Err(error) => [Err(error), Err(error)],
        };
        for (area, outcome) in [Area::Main, Area::Parallel].into_iter().zip(outcomes) {
            self.areas.insert((id, area), outcome);
        }
    }

    /// Retry a failed preflight only on explicit request. Never reclassify a prepared area's live queue.
    pub fn retry_failed(&mut self, store: &Store, id: Uuid, area: Area) -> Result<()> {
        let Some(previous) = self.areas.get_mut(&(id, area)) else {
            return Ok(());
        };
        if previous.is_ok() {
            return Ok(());
        }
        let _guard = lock(&store.projects)?;
        let Some(project) = store.recovery_project(id)? else {
            return Ok(());
        };
        *previous = store.prepare_area(&project, area);
        Ok(())
    }

    /// Resolve the lifecycle from disk, not from the calling window. Closed projects are not browseable.
    pub fn display(&self, store: &Store, id: Uuid, area: Area) -> Result<DisplayView> {
        let project = store.project(id)?;
        if project.removed {
            return Err(Error::UnknownProject);
        }
        if project.closing.is_some() {
            return Ok(DisplayView::Archived {
                project_id: id,
                chat_area: area,
                messages: store.history(id, area)?,
            });
        }
        match project.state {
            ProjectState::Open => self
                .view(store, id, area)
                .map(Box::new)
                .map(DisplayView::Open),
            ProjectState::Archived => Ok(DisplayView::Archived {
                project_id: id,
                chat_area: area,
                messages: store.history(id, area)?,
            }),
            ProjectState::Closed => Err(Error::InvalidReference),
        }
    }

    /// Read a selected open area only after its startup checks. No view change restarts recovery or dispatch.
    pub fn view(&self, store: &Store, id: Uuid, area: Area) -> Result<AreaView> {
        if store.project(id)?.state != ProjectState::Open {
            return Err(Error::InvalidReference);
        }
        let prepared = self
            .areas
            .get(&(id, area))
            .ok_or(Error::UnknownProject)?
            .as_ref()
            .map_err(|e| *e)?;
        let session = store.session(id, area)?;
        let (queue, snapshot, queue_pending) = session.view_snapshot()?;
        if queue.queue_id != prepared.queue_id || queue.version < prepared.queue_version {
            return Err(Error::StaleRevision);
        }
        let results = Results::read(&queue, id, area)?;
        let visible = queue_view(&queue, &results, id, area)?;
        let mut messages = history::rebuild(snapshot, &results)?;
        history::bind_review(&mut messages, &results, id, area);
        let draft = session.draft()?;
        let catalog = store.catalog().ok();
        let context = session.context()?.generation;
        // A pending view uses the last confirmed queue. Its historical phase
        // facts still apply locally, but cannot grant any review capability.
        let review_decisions = history::verified_decisions(&results);
        let review_decision = history::project_kept(&mut messages, &results, &review_decisions);
        Ok(AreaView {
            queue_pending,
            review_decision: if queue_pending { None } else { review_decision },
            review_decisions: if queue_pending {
                Vec::new()
            } else {
                review_decisions
            },
            native_todos: session.todos(queue.queue_id, context).ok().flatten(),
            policy: prepared.preferences.policy().ok(),
            image_tools: store.image_config().ok(),
            lost_calls: 0,
            receipts_unavailable: false,
            image_context: context,
            image_model: catalog
                .as_ref()
                .and_then(|c| c.model_key(prepared.preferences.image_model_id)),
            selection: catalog.map(|catalog| catalog.choices(&prepared.preferences)),
            project_id: id,
            chat_area: area,
            messages,
            queue: visible,
            draft: DraftView {
                text: draft.text,
                attachments: resources(draft.attachments),
            },
        })
    }
}
