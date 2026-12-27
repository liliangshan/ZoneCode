//! Result reads are independent of the scheduler, the outbox and the desktop's history cursors.
use super::*;
use crate::runtime::{ReceiptKind, SubmissionReceipt, submission};
use crate::storage::task_history::SharedReply;
use std::collections::{HashMap, HashSet};

const LIMIT: usize = 20;
const PAGE: usize = 10;

/// Positions are local to a single owned Queue. They never cross the wire or identify a later read.
struct Row {
    item: Uuid,
    receipt: usize,
    result: usize,
    number: usize,
}

pub(super) struct Index {
    rows: Vec<Row>,
    revision: String,
}
impl Index {
    pub(super) fn len(&self) -> usize {
        self.rows.len()
    }
    pub(super) fn revision(&self) -> &str {
        &self.revision
    }
}

/// A queue read must not walk transcripts or validate each result by scanning the entire queue again.
/// Build the join once. Even a private or malformed duplicate invalidates the public identity it shadows.
pub(super) fn project_result_index(a: &Access, q: &Queue) -> Index {
    let target = a.target;
    let queue = a.queue_id();
    let mut rows = std::collections::VecDeque::with_capacity(LIMIT);
    let mut number = 0;
    let mut receipts = HashMap::new();
    let mut blocked = HashSet::new();
    let mut runs = HashMap::new();
    let mut submissions = HashMap::new();
    let mut terminal = HashSet::new();
    let uuid = |v: &Value| Uuid::deserialize(v).ok().filter(|id| !id.is_nil());
    blocked.extend(q.head);
    for row in &q.items {
        blocked.extend(uuid(&row["itemId"]));
    }
    for (i, s) in q.submissions.iter().enumerate() {
        let Some(item) = uuid(&s["itemId"]) else {
            continue;
        };
        if receipts.insert(item, i).is_some() {
            blocked.insert(item);
        }
        if let Some(run) = uuid(&s["execution"]["executionId"])
            && let Some(other) = runs.insert(run, item)
        {
            blocked.extend([item, other]);
        }
        if let Some(id) = uuid(&s["submissionId"])
            && let Some(other) = submissions.insert(id, item)
        {
            blocked.extend([item, other]);
        }
    }
    for r in &q.results {
        let Some(item) = uuid(&r["itemId"]) else {
            continue;
        };
        if !terminal.insert(item) {
            blocked.insert(item);
        }
        if let Some(run) = uuid(&r["executionId"])
            && let Some(&other) = runs.get(&run)
            && other != item
        {
            blocked.extend([item, other]);
        }
    }
    let from = a.lease.provenance.as_deref().filter(|p| {
        p.format == Provenance::FORMAT
            && p.scope(target.project_id, target.chat_area, target.queue_id) == a.lease.scope
    });
    let provenance = from.map(|p| json!(p));
    for (i, r) in q.results.iter().enumerate() {
        if r["sharedScope"] != a.lease.scope
            || provenance.as_ref() != Some(&r["sharedProvenance"])
            || r.get("undelivered").is_some()
            || !matches!(
                r["status"].as_str(),
                Some("succeeded" | "failed" | "cancelled")
            )
        {
            continue;
        }
        let Some(item) = uuid(&r["itemId"]) else {
            continue;
        };
        let Some(&receipt) = receipts.get(&item) else {
            continue;
        };
        let s = &q.submissions[receipt];
        let Some(client) = s["clientSubmission"].as_str() else {
            continue;
        };
        let Ok(saved) = SubmissionReceipt::deserialize(s) else {
            continue;
        };
        let Some(owner) = saved.execution else {
            continue;
        };
        if blocked.contains(&item)
            || s["sharedScope"] != a.lease.scope
            || s.get("removed").is_some()
            || s.get("cleared").is_some()
            || saved.kind != ReceiptKind::Saved
            || saved.submission_id != scoped_id(&queue, client)
            || saved.queue_id != target.queue_id
            || saved.project_id != target.project_id
            || saved.chat_area != target.chat_area
            || saved.version == 0
            || saved.version > q.version
            || saved.generation == 0
            || owner.project_id != target.project_id
            || owner.chat_area != target.chat_area
            || owner.generation < saved.generation
            || owner.generation > target.generation
            || owner.execution_id.is_nil()
            || r["executionId"] != json!(owner.execution_id)
            || ["projectId", "chatArea", "queueId", "submissionId"]
                .iter()
                .any(|key| r.get(*key).is_some_and(|v| v != &s[*key]))
        {
            continue;
        }
        number += 1;
        if rows.len() == LIMIT {
            rows.pop_back();
        }
        rows.push_front(Row {
            item,
            receipt,
            result: i,
            number,
        });
    }
    let rows: Vec<_> = rows.into();
    // ACKs cannot change this value. Neither can a private turn or a new waiting item.
    let facts: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.number,
                &q.submissions[row.receipt],
                &q.results[row.result],
            )
        })
        .collect();
    let revision = digest(&serde_json::to_vec(&(queue, facts)).expect("typed result index"));
    Index { rows, revision }
}

impl Runtimes {
    /// Reacquire the actual writer after the final login wait; a viewer cache alone is not a grant.
    pub(crate) fn result_set_current(&self, store: &Store, a: &Access, revision: &str) -> bool {
        self.with_queue(store, a.target, |_, q| {
            a.check(&q)?;
            let same = project_result_index(a, &q).revision == revision;
            a.check(&q)?;
            Ok(same)
        }) == Ok(true)
    }

    /// Go accepts only queueId and an optional original itemId. The registration supplies the
    /// result set seen by this viewer, never a row number or a browser-supplied file reference.
    pub(crate) async fn read_shared_result(
        &self,
        store: &Store,
        a: &Access,
        op: Intent,
        revision: &str,
    ) -> Reply {
        let (item, detail) = match op {
            Intent::Results { item_id } => (item_id, false),
            Intent::ResultDetail { item_id } => (Some(item_id), true),
            _ => return Err("INVALID_REQUEST"),
        };
        let (q, index) = self
            .with_queue(store, a.target, |_, q| {
                a.check(&q)?;
                let index = project_result_index(a, &q);
                if index.revision != revision {
                    return Err(Error::StaleRevision);
                }
                Ok((q, index))
            })
            .map_err(code)?;
        let offset = match item {
            Some(id) => {
                index
                    .rows
                    .iter()
                    .position(|r| r.item.to_string() == id)
                    .ok_or("NOT_FOUND")?
                    + usize::from(!detail)
            }
            None => 0,
        };
        let count = if detail { 1 } else { PAGE };
        let page = &index.rows[offset..index.len().min(offset + count)];
        let mut keys = vec![];
        for row in page {
            let s = &q.submissions[row.receipt];
            let r = &q.results[row.result];
            let client = s["clientSubmission"].as_str().ok_or(STALE)?;
            let native = scoped_id(&a.queue_id(), client);
            let receipt = submission::lookup(&q, a.target, native).map_err(code)?;
            let receipt = a
                .binding()
                .bound_receipt(&q, client, native, receipt, None)
                .map_err(code)?
                .ok_or(STALE)?;
            if receipt.item_id != row.item
                || submission::disposition(&q, &receipt).map_err(code)? != "settled"
            {
                return Err(STALE);
            }
            if r["status"] == "succeeded" && r["taskDetail"].is_object() {
                keys.push((row.receipt, row.result));
            }
        }
        let result_rows: Vec<_> = page
            .iter()
            .map(|row| {
                (
                    row.item,
                    row.number,
                    q.results[row.result]["status"].clone(),
                )
            })
            .collect();
        let more = offset + page.len() < index.len();
        let mut replies = if keys.is_empty() {
            HashMap::new()
        } else {
            // Transfer an immutable image to the blocking pool. No slot, login, or registration
            // guard is held while decoding the transcript. No background job can send a reply.
            let data = store.clone();
            let access = a.clone();
            let work = tokio::task::spawn_blocking(move || {
                data.read_shared_reply(access.target, &q, &access.lease.scope, &keys, || {
                    access.check(&q).is_ok()
                })
            });
            tokio::time::timeout_at(a.deadline.into(), work)
                .await
                .map_err(|_| STALE)?
                .map_err(|_| "QUEUE_UNAVAILABLE")?
                .unwrap_or_default()
        };
        if detail {
            let id = result_rows[0].0;
            let SharedReply { text, truncated } = replies.remove(&id).ok_or("NOT_FOUND")?;
            return Ok(
                json!({"resultDetail":{"itemId":id,"text":text,"truncated":truncated},"resultSet":revision}),
            );
        }
        // The same short identifier appears in completion notices. Never use a prompt,
        // local display label, filename, model history ID or unverified preview as a title.
        let items: Vec<_> = result_rows.into_iter().map(|(id, number, status)| {
            let title = id.to_string();
            let readable = replies.contains_key(&id);
            json!({"itemId":id,"number":number,"status":status,"title":&title[..8],"readable":readable})
        }).collect();
        Ok(json!({"results":{"items":items,"more":more},"resultSet":revision}))
    }
}
