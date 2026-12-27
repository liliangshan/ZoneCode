//! Project-private history. The only durable facts are the original receipt, result and
//! transcript. Native query snapshots and per-conversation summary caches are disposable.
use super::{
    Area, Error, ProjectState, Queue, Result, Session, Store, batch,
    conversations::Location,
    digest, exists, lock,
    transcript::{self, Stamp},
};
use crate::runtime::Execution;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

mod detail;
#[cfg(test)]
mod tests;
use detail::{Collector, Detail};
const PAGE: usize = 10;
const TTL: Duration = Duration::from_secs(300);
type Key = (Uuid, Uuid);

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Target {
    History {
        snapshot_id: Uuid,
        entry_id: Uuid,
    },
    Batch {
        chat_area: Area,
        generation: u64,
        queue_id: Uuid,
        batch_id: Uuid,
        item_id: Uuid,
        execution_id: Uuid,
    },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    project_id: Uuid,
    query_id: Uuid,
    target: Target,
    state: &'static str,
    detail: Option<Detail>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    project_id: Uuid,
    query_id: Uuid,
    rows: Vec<Summary>,
    next_cursor: Option<Uuid>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    entry_id: Uuid,
    chat_area: Area,
    conversation: String,
    completed_at_ms: u64,
    outcome: &'static str,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ended_reason: Option<&'static str>,
}

/// An ended delivery is separate from the task outcome. Never forward a stored
/// string, account, location or routing proof into the chat document.
fn ended_reason(result: &Value) -> Option<&'static str> {
    let marker = result.get("undelivered")?;
    Some(match marker["reason"].as_str() {
        Some("moved" | "bindingMoved") => "moved",
        Some("identity") => "identity",
        Some("target") => "target",
        Some("revoked") => "revoked",
        Some("unclear") => "unclear",
        Some("signedOut") => "signedOut",
        Some("otherAccount") => "otherAccount",
        Some("unproven") => "unproven",
        _ => "unknown",
    })
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    project: Uuid,
    area: Area,
    queue: Uuid,
    batch: Uuid,
    item: Uuid,
    execution: Uuid,
    completed: u64,
    outcome: &'static str,
}
fn id(v: &Value) -> Option<Uuid> {
    Uuid::parse_str(v.as_str()?).ok().filter(|x| !x.is_nil())
}
impl Identity {
    fn checked(project: Uuid, q: &Queue, r: &Value, s: &Value) -> Option<Self> {
        let owner = Execution::deserialize(&s["execution"]).ok()?;
        let item = id(&r["itemId"])?;
        let execution = id(&r["executionId"])?;
        if owner.project_id != project
            || owner.execution_id != execution
            || owner.generation == 0
            || id(&s["projectId"]) != Some(project)
            || s["chatArea"] != owner.chat_area.name()
            || id(&s["queueId"]) != Some(q.queue_id)
            || id(&s["itemId"]) != Some(item)
            || s["displayMember"] != true
            || !matches!(
                s["displaySource"].as_str(),
                Some("local" | "workflow" | "shared")
            )
            || r.get("projectId").is_some_and(|v| id(v) != Some(project))
            || r.get("queueId").is_some_and(|v| id(v) != Some(q.queue_id))
            || r.get("chatArea")
                .is_some_and(|v| v != owner.chat_area.name())
            || r["sharedScope"] != s["sharedScope"]
        {
            return None;
        }
        let outcome = match r["status"].as_str()? {
            "succeeded" => "succeeded",
            "failed" => "failed",
            "cancelled" => "cancelled",
            "unknown" if r["reviewed"] == true => "skipped",
            _ => return None,
        };
        Some(Self {
            project,
            area: owner.chat_area,
            queue: q.queue_id,
            batch: id(&s["displayBatchId"])?,
            item,
            execution,
            completed: r["completedAtMs"]
                .as_u64()
                .filter(|t| *t <= 8_640_000_000_000_000)?,
            outcome,
        })
    }
    fn proof(&self, detail: &Detail) -> String {
        if let Some(evidence) = &detail.evidence {
            return digest(
                &serde_json::to_vec(&(
                    2,
                    self.project,
                    self.area,
                    self.queue,
                    self.batch,
                    self.item,
                    self.execution,
                    self.completed,
                    self.outcome,
                    evidence,
                    detail,
                ))
                .expect("typed proof"),
            );
        }
        // Fixed-order UTF-8 tuple, independent of serde_json::Map ordering.
        digest(
            &serde_json::to_vec(&(
                1,
                self.project,
                self.queue,
                self.batch,
                self.item,
                self.execution,
                self.completed,
                self.outcome,
                detail,
            ))
            .expect("typed task detail"),
        )
    }
}

pub(crate) fn payload_digest(text: &Value, manifest: &Value) -> String {
    digest(&serde_json::to_vec(&(text, manifest)).expect("typed payload"))
}

/// Only terminal settlement may issue a proof. Rebuilding the index never calls this.
pub(super) fn seal(
    session: &Session<'_>,
    q: &mut Queue,
    project: Uuid,
    area: Area,
    execution: Uuid,
) {
    let Some(item) = q.items.first() else { return };
    if item["directOnly"] == true
        || !item["imageTaskId"].is_null()
        || item["autoCompacting"] == true
    {
        return;
    }
    let Some(r) = q.results.last() else { return };
    let Some(s) = q.submissions.iter().find(|s| s["itemId"] == r["itemId"]) else {
        return;
    };
    let Some(key) = Identity::checked(project, q, r, s) else {
        return;
    };
    if key.area != area
        || key.execution != execution
        || item["itemId"] != r["itemId"]
        || item["submissionId"] != s["submissionId"]
    {
        return;
    }
    let Some(mut collector) = Collector::new(key, q, s) else {
        return;
    };
    if session.visit_complete(|e| collector.push(&e)).is_err() {
        return;
    }
    let Some(detail) = collector.finish() else {
        return;
    };
    if !detail.matches(item) {
        return;
    }
    let proof = key.proof(&detail);
    let title = batch::excerpt(&crate::runtime::filtered_text(&detail.original, false), 120).0;
    let r = q.results.last_mut().expect("checked result");
    r["taskDetail"] = json!({"format":detail.format(),"proof":proof,"title":title});
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    key: Identity,
    loc: Location,
    title: String,
    proof: Option<(u64, String)>,
    ended_reason: Option<&'static str>,
}
struct Cached {
    stamp: Stamp,
    queue: Uuid,
    entries: Vec<Arc<Entry>>,
}
struct Snapshot {
    created: Instant,
    rows: Vec<Arc<Entry>>,
    cursors: HashMap<Uuid, usize>,
    issued: HashMap<Uuid, usize>,
}
impl Snapshot {
    fn page(&mut self, (project_id, query_id): Key, cursor: Option<Uuid>) -> Result<Page> {
        let start = match cursor {
            None => 0,
            Some(c) => *self.cursors.get(&c).ok_or(Error::StaleRevision)?,
        };
        let rows = self
            .rows
            .iter()
            .enumerate()
            .skip(start)
            .take(PAGE)
            .map(|(pos, e)| {
                let entry_id = Uuid::new_v4();
                self.issued.insert(entry_id, pos);
                Summary {
                    entry_id,
                    chat_area: e.key.area,
                    conversation: e.key.queue.to_string()[..8].into(),
                    completed_at_ms: e.key.completed,
                    outcome: e.key.outcome,
                    title: e.title.clone(),
                    ended_reason: e.ended_reason,
                }
            })
            .collect();
        let next_cursor = (start + PAGE < self.rows.len()).then(|| {
            let c = Uuid::new_v4();
            self.cursors.insert(c, start + PAGE);
            c
        });
        Ok(Page {
            project_id,
            query_id,
            rows,
            next_cursor,
        })
    }
}
#[derive(Default)]
pub(super) struct Index {
    cache: HashMap<(Uuid, Location), Arc<Cached>>,
    snapshots: HashMap<Key, Snapshot>,
    building: HashSet<Key>,
}
impl Index {
    fn active(&mut self, key: Key) -> Result<&mut Snapshot> {
        self.snapshots.retain(|_, s| s.created.elapsed() < TTL);
        self.snapshots.get_mut(&key).ok_or(Error::StaleRevision)
    }
}

// Join by ID once per changed conversation. Conflicting receipts and live rows are not history.
fn entries(
    project: Uuid,
    loc: Location,
    q: &Queue,
    mut check: impl FnMut() -> Result<()>,
) -> Result<Vec<Arc<Entry>>> {
    let mut blocked: HashSet<_> = q.items.iter().filter_map(|i| id(&i["itemId"])).collect();
    blocked.extend(q.head);
    let mut receipts = HashMap::new();
    for (n, s) in q.submissions.iter().enumerate() {
        if n % 64 == 0 {
            check()?;
        }
        if let Some(item) = id(&s["itemId"])
            && receipts.insert(item, s).is_some()
        {
            blocked.insert(item);
        }
    }
    let mut seen = HashMap::new();
    for r in &q.results {
        if let Some(execution) = id(&r["executionId"])
            && let Some(prev) = seen.insert(execution, r)
            && prev != r
        {
            return Err(Error::InvalidReference);
        }
    }
    let mut rows = Vec::new();
    for (n, r) in seen.into_values().enumerate() {
        if n % 64 == 0 {
            check()?;
        }
        let Some(item) = id(&r["itemId"]) else {
            continue;
        };
        let Some(s) = receipts.get(&item) else {
            continue;
        };
        let Some(key) = Identity::checked(project, q, r, s) else {
            continue;
        };
        if !blocked.insert(item) {
            continue;
        }
        let meta = &r["taskDetail"];
        let proof = meta["proof"]
            .as_str()
            .filter(|p| {
                matches!(meta["format"].as_u64(), Some(1 | 2))
                    && p.len() == 64
                    && p.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .map(|p| {
                (
                    meta["format"].as_u64().expect("checked format"),
                    p.to_owned(),
                )
            });
        let title = if proof.is_some() {
            batch::excerpt(meta["title"].as_str().unwrap_or_default(), 120).0
        } else {
            String::new()
        };
        let ended_reason = if s["displaySource"] == "shared" && r["sharedScope"].is_string() {
            ended_reason(r)
        } else {
            None
        };
        rows.push(Arc::new(Entry {
            key,
            loc,
            title,
            proof,
            ended_reason,
        }));
    }
    Ok(rows)
}

/// The only history fields the queue reader can receive. Never make the local Detail a wire type.
pub(crate) struct SharedReply {
    pub text: String,
    pub truncated: bool,
}

impl Store {
    /// Only the caller's checked queue supplies positions. Read a page in one strict scan of
    /// the selected conversation, not the project-wide history or a location chosen by a viewer.
    pub(crate) fn read_shared_reply(
        &self,
        target: crate::runtime::QueueTarget,
        q: &Queue,
        scope: &str,
        rows: &[(usize, usize)],
        current: impl Fn() -> bool,
    ) -> Result<HashMap<Uuid, SharedReply>> {
        if !current() || scope.is_empty() || rows.len() > PAGE || q.queue_id != target.queue_id {
            return Err(Error::StaleRevision);
        }
        let mut collectors = Vec::new();
        for &(receipt, result) in rows {
            let s = q.submissions.get(receipt).ok_or(Error::InvalidReference)?;
            let r = q.results.get(result).ok_or(Error::InvalidReference)?;
            let Some(key) = Identity::checked(target.project_id, q, r, s) else {
                continue;
            };
            if key.area != target.chat_area
                || key.outcome != "succeeded"
                || r["sharedScope"] != scope
                || s["displaySource"] != "shared"
                || r.get("undelivered").is_some()
            {
                continue;
            }
            let meta = &r["taskDetail"];
            if let Some(collector) = Collector::new(key, q, s) {
                collectors.push((key, meta, collector));
            }
        }
        let mut replies = HashMap::new();
        if collectors.is_empty() {
            return Ok(replies);
        }
        let session = self.session(target.project_id, target.chat_area)?;
        let (now, input) = session.history_snapshot()?;
        if now.queue_id != target.queue_id || !current() {
            return Err(Error::StaleRevision);
        }
        transcript::strict_while(input, |event| {
            if !current() {
                return Err(Error::StaleRevision);
            }
            for (_, _, collector) in &mut collectors {
                collector.push(&event);
            }
            Ok(())
        })?;
        if !current() {
            return Err(Error::StaleRevision);
        }
        for (key, meta, collector) in collectors {
            if let Some(detail) = collector.finish()
                && meta["format"] == detail.format()
                && meta["proof"] == key.proof(&detail)
                && let Some((text, truncated)) = detail.into_reply()
            {
                replies.insert(key.item, SharedReply { text, truncated });
            }
        }
        Ok(replies)
    }

    fn history_access(&self, project: Uuid) -> Result<()> {
        let p = self.project(project)?;
        if p.removed
            || p.closing.is_some()
            || !matches!(p.state, ProjectState::Open | ProjectState::Archived)
        {
            return Err(Error::UnknownProject);
        }
        Ok(())
    }
    fn build_history(&self, key: Key) -> Result<Snapshot> {
        let check = || {
            if lock(&self.task_history)?.building.contains(&key) {
                Ok(())
            } else {
                Err(Error::StaleRevision)
            }
        };
        let mut rows = vec![];
        let mut queues = HashSet::new();
        for loc in self.history_locations(key.0)? {
            check()?;
            let path = self.conversation_dir(key.0, loc)?.join("queue.json");
            if !exists(&path, false)? {
                return Err(Error::InvalidData);
            }
            let stamp = Stamp::from_metadata(&fs::metadata(&path)?).ok_or(Error::Io)?;
            let cache_key = (key.0, loc);
            let cached = lock(&self.task_history)?
                .cache
                .get(&cache_key)
                .filter(|c| c.stamp == stamp)
                .cloned();
            let data = if let Some(c) = cached {
                c
            } else {
                let q = self.history_queue(key.0, loc)?;
                let c = Arc::new(Cached {
                    stamp,
                    queue: q.queue_id,
                    entries: entries(key.0, loc, &q, check)?,
                });
                if exists(&path, false)?
                    && Stamp::from_metadata(&fs::metadata(&path)?).as_ref() == Some(&c.stamp)
                {
                    let mut index = lock(&self.task_history)?;
                    if index.cache.len() >= 256 {
                        index.cache.clear();
                    }
                    index.cache.insert(cache_key, c.clone());
                }
                c
            };
            if !queues.insert(data.queue) {
                return Err(Error::InvalidReference);
            }
            rows.extend(data.entries.iter().cloned());
        }
        rows.sort_unstable_by_key(|r| {
            (
                std::cmp::Reverse(r.key.completed),
                r.key.queue,
                r.key.item,
                r.key.execution,
            )
        });
        self.history_access(key.0)?;
        Ok(Snapshot {
            created: Instant::now(),
            rows,
            cursors: HashMap::new(),
            issued: HashMap::new(),
        })
    }
    pub fn list_task_history(
        &self,
        project: Uuid,
        query: Uuid,
        cursor: Option<Uuid>,
    ) -> Result<Page> {
        self.history_access(project)?;
        let key = (project, query);
        {
            let mut index = lock(&self.task_history)?;
            if cursor.is_some() {
                return index.active(key)?.page(key, cursor);
            }
            index.snapshots.retain(|_, s| s.created.elapsed() < TTL);
            if query.is_nil()
                || index.snapshots.contains_key(&key)
                || index.building.len() >= 16
                || !index.building.insert(key)
            {
                return Err(Error::StaleRevision);
            }
        }
        let built = self.build_history(key);
        let mut index = lock(&self.task_history)?;
        if !index.building.remove(&key) {
            return Err(Error::StaleRevision);
        }
        let mut snapshot = built?;
        let page = snapshot.page(key, None)?;
        if index.snapshots.len() >= 16
            && let Some(old) = index
                .snapshots
                .iter()
                .min_by_key(|(_, s)| s.created)
                .map(|(k, _)| *k)
        {
            index.snapshots.remove(&old);
        }
        index.snapshots.insert(key, snapshot);
        Ok(page)
    }
    pub fn cancel_task_history(&self, project: Uuid, query: Uuid) {
        if let Ok(mut index) = self.task_history.lock() {
            index.building.remove(&(project, query));
            index.snapshots.remove(&(project, query));
        }
    }
    fn reference(&self, project: Uuid, target: Target) -> Result<(Queue, Arc<Entry>)> {
        self.history_access(project)?;
        let (loc, item, expected) = match target {
            Target::History {
                entry_id,
                snapshot_id,
            } => {
                let e = {
                    let mut index = lock(&self.task_history)?;
                    let s = index.active((project, snapshot_id))?;
                    s.issued
                        .get(&entry_id)
                        .and_then(|n| s.rows.get(*n))
                        .ok_or(Error::InvalidReference)?
                        .clone()
                };
                if !self.history_locations(project)?.contains(&e.loc) {
                    return Err(Error::InvalidReference);
                }
                (e.loc, e.key.item, Some(e))
            }
            Target::Batch {
                chat_area, item_id, ..
            } => (self.location(project, chat_area)?, item_id, None),
        };
        let q = self.history_queue(project, loc)?;
        if let Target::Batch {
            queue_id,
            batch_id,
            execution_id,
            ..
        } = target
            && (q.queue_id != queue_id
                || !batch::contains_terminal(&q, batch_id, item, execution_id))
        {
            return Err(Error::StaleRevision);
        }
        let e = entries(project, loc, &q, || Ok(()))?
            .into_iter()
            .find(|e| e.key.item == item)
            .ok_or(Error::InvalidReference)?;
        if expected.is_some_and(|prior| prior != e) {
            return Err(Error::StaleRevision);
        }
        Ok((q, e))
    }
    pub fn read_task_detail(
        &self,
        project_id: Uuid,
        query_id: Uuid,
        target: Target,
    ) -> Result<Reply> {
        if query_id.is_nil() {
            return Err(Error::InvalidReference);
        }
        let (q, e) = self.reference(project_id, target)?;
        let mut reply = Reply {
            project_id,
            query_id,
            target,
            state: "invalid",
            detail: None,
        };
        if e.key.outcome == "skipped" {
            reply.state = "skipped";
        } else if let Some((format, proof)) = &e.proof {
            let path = self
                .conversation_dir(project_id, e.loc)?
                .join("messages.jsonl");
            let s = q
                .submissions
                .iter()
                .find(|s| id(&s["itemId"]) == Some(e.key.item))
                .ok_or(Error::InvalidReference)?;
            if matches!(exists(&path, false), Ok(false)) {
                reply.state = "missing";
            } else if let Some(mut collector) = Collector::new(e.key, &q, s)
                && let Ok(input) = transcript::snapshot(&path)
                && (if *format == 2 {
                    transcript::strict(input, |event| collector.push(&event))
                } else {
                    transcript::visit(input, |event| collector.push(&event))
                })
                .is_ok()
                && let Some(mut d) = collector.finish()
                && d.format() == *format
                && e.key.proof(&d) == *proof
            {
                d.filter();
                reply.state = "ready";
                reply.detail = Some(d);
            }
        } else {
            reply.state = "unavailable";
        }
        if self.reference(project_id, target)?.1 != e {
            return Err(Error::StaleRevision);
        }
        Ok(reply)
    }
}
