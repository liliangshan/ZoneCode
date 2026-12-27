//! A disposable projection. This module never claims a head, opens a transcript,
//! or treats a display row as permission to modify an item.
use super::{Queue, digest, recovery::ItemView};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const MAX_NUMBER: u64 = 9_007_199_254_740_991;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Batch {
    format: u8,
    at_version: u64,
    id: Uuid,
    next_number: u64,
    rows: Vec<Row>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Row {
    item_id: Uuid,
    number: u64,
    title: String,
    attachment_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    terminal_ref: Option<Terminal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result_preview: Option<String>,
    #[serde(default)]
    preview_truncated: bool,
}
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Terminal {
    execution_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    completed_at_ms: Option<u64>,
}

/// Extract only the public first line. Don't keep URLs, filesystem locations,
/// credential assignments or a partial token cut off by the character limit.
pub(super) fn excerpt(text: &str, limit: usize) -> (String, bool) {
    let line = text.trim().lines().next().unwrap_or_default();
    let safe = crate::runtime::safe_text(line);
    let lower = safe.to_ascii_lowercase();
    if [
        "password",
        "token:",
        "secret",
        "credential",
        "accesskey",
        "access_key",
        "authorization",
        "data:",
        "cookie:",
        "private key",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        return ("[redacted]".into(), true);
    }
    let cleaned = safe
        .split_whitespace()
        .map(|word| {
            if word.contains(['/', '\\']) {
                "[…]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = cleaned.chars().filter(|c| !c.is_control());
    let value = chars.by_ref().take(limit).collect();
    (
        value,
        chars.next().is_some() || line != text.trim() || cleaned != line,
    )
}

pub(crate) struct Preview(String, bool);
impl Preview {
    pub(crate) fn new(answer: &str) -> Option<Self> {
        let (text, short) = excerpt(answer, 160);
        (!text.is_empty()).then_some(Self(text, short))
    }
}
fn uuid(v: &Value) -> Option<Uuid> {
    Uuid::parse_str(v.as_str()?).ok().filter(|u| !u.is_nil())
}
fn ordinary(item: &Value) -> bool {
    item["directOnly"] != true && item["imageTaskId"].is_null()
}
fn source(item: &Value) -> &'static str {
    if item["sharedScope"].is_string() {
        "shared"
    } else if item.get("flowDone").is_some() {
        "workflow"
    } else {
        "local"
    }
}
impl Row {
    fn active(item: &Value, number: u64) -> Option<Self> {
        let item_id = uuid(&item["itemId"])?;
        let files = item["attachments"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let text = item["text"].as_str().unwrap_or_default().trim();
        let name = files
            .first()
            .and_then(|f| f["name"].as_str())
            .filter(|s| !s.contains(['/', '\\']))
            .unwrap_or("附件任务");
        let (title, _) = excerpt(if text.is_empty() { name } else { text }, 120);
        Some(Self {
            item_id,
            number,
            title,
            attachment_count: files.len(),
            terminal_ref: None,
            result_preview: None,
            preview_truncated: false,
        })
    }
    fn proof(&self, queue: Uuid, batch: Uuid) -> String {
        digest(&serde_json::to_vec(&(1, queue, batch, self)).expect("typed display row"))
    }
}

/// Index the queue once, including the distinction between an unresolved
/// shared report (still a head) and a reviewed, skipped result.
struct Facts<'a> {
    live: HashMap<Uuid, &'a Value>,
    results: HashMap<Uuid, (&'a Value, &'static str)>,
    receipts: HashMap<Uuid, usize>,
}
impl<'a> Facts<'a> {
    fn read(q: &'a Queue) -> Self {
        let mut results = HashMap::new();
        for result in &q.results {
            let Some(id) = uuid(&result["itemId"]) else {
                continue;
            };
            let state = match result["status"].as_str() {
                Some("succeeded") => "succeeded",
                Some("failed") => "failed",
                Some("cancelled") => "cancelled",
                Some("unknown") if result["reviewed"] == true && q.head != Some(id) => "skipped",
                _ => continue,
            };
            results.insert(id, (result, state));
        }
        let mut live = HashMap::new();
        for item in q.items.iter().filter(|v| ordinary(v)) {
            let Some(id) = uuid(&item["itemId"]) else {
                continue;
            };
            if !results
                .get(&id)
                .is_some_and(|(r, _)| r["executionId"] == item["executionId"])
            {
                live.insert(id, item);
            }
        }
        let receipts = q
            .submissions
            .iter()
            .enumerate()
            .filter_map(|(i, r)| Some((uuid(&r["itemId"])?, i)))
            .collect();
        Self {
            live,
            results,
            receipts,
        }
    }
    fn terminal(&self, q: &Queue, id: Uuid) -> Option<(Terminal, &'static str)> {
        let (result, state) = self.results.get(&id)?;
        let receipt = &q.submissions[*self.receipts.get(&id)?];
        if receipt["execution"]["executionId"] != result["executionId"]
            || receipt["queueId"] != q.queue_id.to_string()
        {
            return None;
        }
        Some((
            Terminal {
                execution_id: uuid(&result["executionId"])?,
                completed_at_ms: result["completedAtMs"]
                    .as_u64()
                    .filter(|n| *n <= MAX_NUMBER),
            },
            *state,
        ))
    }
}

impl Batch {
    fn checked(q: &Queue, f: &Facts<'_>) -> Option<Self> {
        let raw = q.display_batch.as_ref()?;
        if raw["format"] != 1
            || raw["atVersion"] != q.version
            || raw["rows"].as_array()?.len() > q.submissions.len()
        {
            return None;
        }
        let b = Self::deserialize(raw).ok()?;
        let mut ids = HashSet::new();
        let mut last = 0;
        for row in &b.rows {
            let id = row.item_id;
            let r = &q.submissions[*f.receipts.get(&id)?];
            if !ids.insert(id)
                || row.number <= last
                || row.number >= b.next_number
                || r["displayBatchId"] != b.id.to_string()
                || r["displayNumber"] != row.number
                || r["displayDigest"] != row.proof(q.queue_id, b.id)
                || row.title.chars().count() > 120
                || row
                    .result_preview
                    .as_ref()
                    .is_some_and(|s| s.chars().count() > 160)
            {
                return None;
            }
            last = row.number;
            if let Some(item) = f.live.get(&id) {
                let actual = Row::active(item, row.number)?;
                if row.terminal_ref.is_some()
                    || row.result_preview.is_some()
                    || actual.title != row.title
                    || actual.attachment_count != row.attachment_count
                {
                    return None;
                }
            } else {
                let (terminal, state) = f.terminal(q, id)?;
                if row.terminal_ref.as_ref() != Some(&terminal)
                    || (row.result_preview.is_some() && state != "succeeded")
                {
                    return None;
                }
            }
        }
        if b.rows.is_empty() || !f.live.keys().all(|id| ids.contains(id)) {
            return None;
        }
        // Removed rows leave their numbers on their original receipts. Missing
        // current members or a regressing cursor invalidate the display only.
        let mut next = 1;
        for r in &q.submissions {
            if uuid(&r["displayBatchId"]) != Some(b.id) {
                continue;
            }
            let id = uuid(&r["itemId"])?;
            if r["displayNumber"] != next
                || (next == 1 && id != b.id)
                || (r["displayMember"] == true) != ids.contains(&id)
            {
                return None;
            }
            next += 1;
        }
        (next == b.next_number && next <= MAX_NUMBER).then_some(b)
    }
    /// Legacy or corrupt projection: never reconstruct completed work from a
    /// prompt, wall clock, old result or a recovered terminal message.
    fn pending(q: &Queue, f: &Facts<'_>) -> Option<Self> {
        let mut rows = Vec::new();
        for item in q.items.iter().filter(|v| ordinary(v)) {
            let id = uuid(&item["itemId"])?;
            if !f.live.contains_key(&id) {
                continue;
            }
            rows.push(Row::active(item, rows.len() as u64 + 1)?);
        }
        Some(Self {
            format: 1,
            at_version: q.version,
            id: rows.first()?.item_id,
            next_number: rows.len() as u64 + 1,
            rows,
        })
    }
}

/// Runs under the existing area writer after the version check. No I/O or
/// transcript read here. Failed publication cannot alter the previous batch.
pub(super) fn prepare_display_for_save(
    old: &Queue,
    next: &mut Queue,
    preview: Option<(Uuid, Preview)>,
) {
    next.display_batch = None;
    let before = Facts::read(old);
    let after = Facts::read(next);
    let valid = Batch::checked(old, &before);
    let rebuild = valid.is_none() && !before.live.is_empty();
    let mut batch = valid.or_else(|| Batch::pending(old, &before));
    let mut changes = Vec::new();
    if let Some(b) = batch.as_mut() {
        b.rows.retain_mut(|row| {
            let id = row.item_id;
            if let Some(item) = after.live.get(&id) {
                if let Some(updated) = Row::active(item, row.number) {
                    *row = updated;
                }
                return true;
            }
            if let Some((reference, state)) = after.terminal(next, id) {
                if state == "succeeded"
                    && let Some((exec, answer)) = &preview
                    && *exec == reference.execution_id
                {
                    row.result_preview = Some(answer.0.clone());
                    row.preview_truncated = answer.1;
                }
                row.terminal_ref = Some(reference);
                return true;
            }
            if let Some(pos) = after.receipts.get(&id) {
                changes.push((*pos, None));
            }
            false
        });
    }
    let mut opening = before.live.is_empty();
    for item in next.items.iter().filter(|v| ordinary(v)) {
        let Some(id) = uuid(&item["itemId"]) else {
            return;
        };
        if before.live.contains_key(&id) || !after.live.contains_key(&id) {
            continue;
        }
        if opening || batch.is_none() {
            batch = Some(Batch {
                format: 1,
                at_version: next.version,
                id,
                next_number: 1,
                rows: vec![],
            });
            opening = false;
        }
        let b = batch.as_mut().expect("new or existing batch");
        let Some(row) = Row::active(item, b.next_number) else {
            return;
        };
        b.next_number += 1;
        b.rows.push(row);
    }
    // A force-continue inserts a fresh message *before* the waiting tail. Start
    // a new display batch in actual FIFO order rather than appending it after
    // those rows. Previous terminal receipts stay in task history.
    let follow_up = next.items.first().is_some_and(|head| {
        let Some(id) = uuid(&head["itemId"]) else {
            return false;
        };
        !before.live.contains_key(&id)
            && after
                .receipts
                .get(&id)
                .is_some_and(|pos| next.submissions[*pos].get("followUpOf").is_some())
    });
    if follow_up {
        batch = Batch::pending(next, &after);
    }
    if let Some(b) = batch.as_mut() {
        b.at_version = next.version;
        for row in &b.rows {
            let Some(&pos) = after.receipts.get(&row.item_id) else {
                return;
            };
            let receipt = &next.submissions[pos];
            if receipt["queueId"] != next.queue_id.to_string() {
                return;
            }
            let item = after
                .live
                .get(&row.item_id)
                .or_else(|| before.live.get(&row.item_id));
            if item.is_some_and(|i| i["submissionId"] != receipt["submissionId"]) {
                return;
            }
            changes.push((
                pos,
                Some((
                    b.id,
                    row.number,
                    row.proof(next.queue_id, b.id),
                    item.map(|v| source(v)),
                )),
            ));
        }
    }
    drop(after);
    if rebuild && let Some(b) = &batch {
        for r in &mut next.submissions {
            if uuid(&r["displayBatchId"]) == Some(b.id)
                && let Some(map) = r.as_object_mut()
            {
                for k in [
                    "displayBatchId",
                    "displayNumber",
                    "displayDigest",
                    "displayMember",
                ] {
                    map.remove(k);
                }
            }
        }
    }
    for (pos, meta) in changes {
        let r = &mut next.submissions[pos];
        r["displayMember"] = meta.is_some().into();
        if let Some((id, number, proof, kind)) = meta {
            r["displayBatchId"] = json!(id);
            r["displayNumber"] = number.into();
            r["displayDigest"] = proof.into();
            if let Some(kind) = kind {
                r["displaySource"] = kind.into();
            }
        }
    }
    next.display_batch = batch.filter(|b| !b.rows.is_empty()).map(|b| json!(b));
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchView {
    format: u8,
    at_version: u64,
    id: Uuid,
    phase: &'static str,
    completed: usize,
    total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_item_id: Option<Uuid>,
    rows: Vec<Value>,
}

pub(super) fn contains_terminal(q: &Queue, batch: Uuid, item: Uuid, execution: Uuid) -> bool {
    Batch::checked(q, &Facts::read(q)).is_some_and(|b| {
        b.id == batch
            && b.rows.iter().any(|r| {
                r.item_id == item
                    && r.terminal_ref
                        .as_ref()
                        .is_some_and(|t| t.execution_id == execution)
            })
    })
}

/// Join display numbers to already validated active items and terminal results.
/// The terminal execution ID is a read-only lookup key, never a live head or lease.
pub(super) fn project(q: &Queue, items: &[ItemView]) -> Option<BatchView> {
    let facts = Facts::read(q);
    let batch = Batch::checked(q, &facts).or_else(|| Batch::pending(q, &facts))?;
    let active: HashMap<_, _> = items
        .iter()
        .map(|i| (i.item_id.as_str(), i.state.as_str()))
        .collect();
    let mut rows = Vec::new();
    let mut completed = 0;
    let mut current_item_id = None;
    let mut review = false;
    for row in batch.rows {
        let id = row.item_id;
        let state = if row.terminal_ref.is_some() {
            facts.terminal(q, id)?.1
        } else {
            let state = *active.get(id.to_string().as_str())?;
            current_item_id.get_or_insert(id);
            review |= state == "unknown";
            state
        };
        completed += usize::from(state == "succeeded");
        let mut public = json!({"number":row.number,"itemId":id,"state":state,"title":row.title,
            "attachmentCount":row.attachment_count,"canReadDetail":row.terminal_ref.is_some()});
        if let Some(reference) = row.terminal_ref {
            public["terminalExecutionId"] = json!(reference.execution_id);
        }
        if let Some(text) = row.result_preview {
            public["resultPreview"] = text.into();
            public["previewTruncated"] = row.preview_truncated.into();
        }
        rows.push(public);
    }
    let total = rows.len();
    let phase = if review {
        "review"
    } else if current_item_id.is_some() {
        if q.paused.is_some() {
            "paused"
        } else {
            "active"
        }
    } else if completed == total {
        "succeeded"
    } else {
        "ended"
    };
    Some(BatchView {
        format: 1,
        at_version: q.version,
        id: batch.id,
        phase,
        completed,
        total,
        current_item_id,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reproduce the strict persisted queue reader from before displayBatch. Nested
    /// receipts were opaque Values; the outer record denied unknown keys.
    #[test]
    fn strict_legacy_reader_rejects_new_batch_but_current_reads_both() {
        #[derive(Deserialize, Serialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct BeforeBatch {
            schema_version: u32,
            queue_id: Uuid,
            version: u64,
            head: Option<Uuid>,
            paused: Option<String>,
            items: Vec<Value>,
            submissions: Vec<Value>,
            results: Vec<Value>,
            pending_reports: Vec<Value>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            continuation: Option<Value>,
        }
        let sample = json!({"schemaVersion":crate::storage::SCHEMA,"queueId":Uuid::new_v4(),"version":1,"head":null,"paused":null,"items":[],"submissions":[],"results":[],"pendingReports":[]});
        let old: BeforeBatch = serde_json::from_value(sample.clone()).unwrap();
        let before: Queue = serde_json::from_value(json!(old)).unwrap();
        assert_eq!(json!(before), sample);
        let mut next = before.clone();
        next.version += 1;
        let id = Uuid::new_v4();
        let sub = Uuid::new_v4();
        next.items
            .push(json!({"itemId":id,"submissionId":sub,"text":"one","state":"waiting"}));
        next.submissions
            .push(json!({"queueId":next.queue_id,"submissionId":sub,"itemId":id}));
        prepare_display_for_save(&before, &mut next, None);
        let raw = json!(next);
        assert_eq!(raw["displayBatch"]["rows"][0]["itemId"], json!(id));
        assert!(
            serde_json::from_value::<BeforeBatch>(raw.clone())
                .err()
                .unwrap()
                .to_string()
                .contains("displayBatch")
        );
        for broken in [
            json!({"format":2}),
            json!({"format":1,"atVersion":0}),
            Value::Null,
        ] {
            let mut sample = raw.clone();
            sample["displayBatch"] = broken;
            let decoded: Queue = serde_json::from_value(sample).unwrap();
            assert!(Batch::checked(&decoded, &Facts::read(&decoded)).is_none());
            let fallback = Batch::pending(&decoded, &Facts::read(&decoded)).unwrap();
            assert_eq!(fallback.rows.len(), 1);
            assert_eq!(fallback.rows[0].item_id, id);
            assert_eq!(decoded.items, next.items);
        }
        let mut invalid = raw;
        invalid["queueId"] = json!(false);
        assert!(serde_json::from_value::<Queue>(invalid).is_err());
    }

    #[test]
    fn batch_safe_unicode_limits_and_sources() {
        let mut item =
            json!({"itemId":Uuid::new_v4(),"text":"字🌱".repeat(90),"autoCompacting":true});
        assert!(ordinary(&item));
        assert_eq!(Row::active(&item, 1).unwrap().title.chars().count(), 120);
        let preview = Preview::new(&"🌱".repeat(161)).unwrap();
        assert_eq!(preview.0.chars().count(), 160);
        assert!(preview.1);
        assert_eq!(Preview::new("public\nprivate").unwrap().0, "public");
        for sample in [
            "Bearer PRIVATE",
            "token=PRIVATE",
            "https://PRIVATE/link",
            "/home/PRIVATE/project",
            "C:\\Users\\PRIVATE",
            "data:image/png;base64,PRIVATE",
        ] {
            assert!(!Preview::new(sample).unwrap().0.contains("PRIVATE"));
        }
        item["directOnly"] = true.into();
        assert!(!ordinary(&item));
        item["directOnly"] = false.into();
        item["imageTaskId"] = json!(Uuid::new_v4());
        assert!(!ordinary(&item));
    }
}
