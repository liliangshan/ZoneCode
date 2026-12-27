//! Project and area scoped paths. A caller supplies typed identities, never a relative file path.
use super::{
    AreaWriter, Error, ProjectState, Result, SCHEMA, Store, atomic, exists, folder, lock, read,
    transcript, write,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
mod todo_file;
mod tool_call;
pub use tool_call::ToolCall;
use uuid::Uuid;

/// Encode the SHA-256 bytes as stable, lowercase hexadecimal without depending on a digest formatter.
pub(crate) fn digest(bytes: &[u8]) -> String {
    digest_hex(Sha256::digest(bytes).into())
}

pub(super) fn digest_hex(bytes: [u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        write!(&mut hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

/// Same closed set of areas as chat-protocol v1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Area {
    Main,
    Parallel,
}

impl Area {
    /// These constants are the only possible area path components.
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Parallel => "parallel",
        }
    }
}

/// An immutable area-local resource. Its display name is metadata, not a filename.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attachment {
    pub id: Uuid,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// Metadata for continuing one area's CLI without treating history as a task queue.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Context {
    pub schema_version: u32,
    pub generation: u64,
    pub resume_id: Option<String>,
}

/// Only verified resource references belong in a persistent draft.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Draft {
    pub schema_version: u32,
    pub revision: u64,
    pub text: String,
    pub attachments: Vec<Attachment>,
}

/// One snapshot owns the queue, idempotency records, results and outstanding reports.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Queue {
    // Decode independently: an unsupported presentation never invalidates dispatch facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) display_batch: Option<serde_json::Value>,
    pub schema_version: u32,
    pub queue_id: Uuid,
    pub version: u64,
    pub head: Option<Uuid>,
    pub paused: Option<String>,
    pub items: Vec<serde_json::Value>,
    pub submissions: Vec<serde_json::Value>,
    pub results: Vec<serde_json::Value>,
    pub pending_reports: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) continuation: Option<super::conversations::Continuation>,
}

/// Only the final, display-enriched snapshot can prove a post-rename save.
/// Keep the prior confirmed queue only while this writer is uncertain.
pub(super) struct QueueWitness {
    baseline: Queue,
    queue: Uuid,
    version: u64,
    fingerprint: String,
    wake: bool,
    /// Same-version outbox removal: an ACK, or the user's decision to end one
    /// delivery. The original record stays in the baseline at this index. This
    /// is never a claim, review, or settlement witness.
    ack: Option<usize>,
}
impl Queue {
    /// A legacy missing row is not a proof of removal. Unknown proof formats
    /// cannot be carried forward or silently overwritten by a live writer.
    pub(crate) fn check_removals(&self) -> Result<()> {
        use std::collections::HashSet;
        let mut removed = HashSet::new();
        let mut submissions = HashSet::new();
        for row in &self.submissions {
            let Some(d) = row.get("removed") else {
                continue;
            };
            let id = |s: &str| {
                row[s]
                    .as_str()
                    .filter(|v| Uuid::parse_str(v).is_ok_and(|id| !id.is_nil()))
                    .ok_or(Error::InvalidData)
            };
            let version = d["version"].as_u64().ok_or(Error::InvalidData)?;
            if d.as_object().is_none_or(|o| o.len() != 6)
                || d["format"] != 1
                || d["action"] != "remove"
                || d["revision"].as_u64().is_none_or(|v| v == 0)
                || version > self.version
                || row["version"]
                    .as_u64()
                    .is_none_or(|v| v == 0 || v >= version)
                || row["queueId"] != self.queue_id.to_string()
                || !row["execution"].is_null()
                || row.get("cleared").is_some()
                || row.get("kind").is_some_and(|k| k != "saved")
                || d["submissionId"] != row["submissionId"]
                || d["itemId"] != row["itemId"]
                || !removed.insert(id("itemId")?)
                || !submissions.insert(id("submissionId")?)
            {
                return Err(Error::InvalidReference);
            }
        }
        if !removed.is_empty()
            && self
                .items
                .iter()
                .chain(&self.results)
                .chain(
                    self.submissions
                        .iter()
                        .filter(|s| s.get("removed").is_none()),
                )
                .any(|v| {
                    v["itemId"].as_str().is_some_and(|s| removed.contains(s))
                        || v["submissionId"]
                            .as_str()
                            .is_some_and(|s| submissions.contains(s))
                })
        {
            return Err(Error::InvalidReference);
        }
        Ok(())
    }

    pub(crate) fn fingerprint(&self) -> Result<String> {
        Ok(digest(
            &serde_json::to_vec(self).map_err(|_| Error::InvalidData)?,
        ))
    }

    /// The executions whose delivery the user has ended, each with the reason.
    fn undelivered(&self) -> impl Iterator<Item = (&serde_json::Value, &serde_json::Value)> {
        let rows = self.results.iter();
        rows.filter_map(|r| Some((&r["executionId"], r.get("undelivered")?)))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Publication<'a> {
    Ordinary,
    Barrier,
    /// A preflight pause is a user-visible barrier, not a claim. Require the
    /// exact predecessor even though there is no execution to settle.
    Checked(&'a str),
    /// Compare the exact predecessor under the writer, and bind the actual
    /// display-enriched image to the caller even if its directory sync fails.
    Guarded {
        before: &'a str,
        published: &'a std::cell::OnceCell<String>,
        defer: bool,
    },
}

/// Append-only transcript event; a message can have multiple independently updated segments.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Event {
    pub sequence: u64,
    pub message_id: String,
    pub segment_id: Option<String>,
    pub created_at: u64,
    pub role: String,
    pub text: String,
    pub result_id: Option<String>,
    /// The last usage shown for this reply, not the session's context window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<crate::providers::Usage>,
    /// Optional display metadata; an unsupported trace must not invalidate the original text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_trace: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_result: Option<crate::providers::images::ImageResult>,
    pub attachments: Vec<Attachment>,
}

/// Initialize a new area only. Existing projects are never reset by registration or listing.
pub(super) fn initialize(project: &Path, area: Area) -> Result<()> {
    initialize_at(project, area.name(), Uuid::new_v4())
}

pub(super) fn initialize_at(project: &Path, name: &str, queue_id: Uuid) -> Result<()> {
    let dir = folder(project, name)?;
    folder(&dir, "attachments")?;
    atomic::stage(&dir.join("messages.jsonl"), |_| Ok(()))?.create()?;
    atomic::json(
        &dir.join("context.json"),
        &Context {
            schema_version: SCHEMA,
            generation: 0,
            resume_id: None,
        },
    )?
    .create()?;
    atomic::json(
        &dir.join("draft.json"),
        &Draft {
            schema_version: SCHEMA,
            revision: 0,
            text: String::new(),
            attachments: vec![],
        },
    )?
    .create()?;
    atomic::json(
        &dir.join("queue.json"),
        &Queue {
            display_batch: None,
            schema_version: SCHEMA,
            queue_id,
            continuation: None,
            version: 1,
            head: None,
            paused: None,
            items: vec![],
            submissions: vec![],
            results: vec![],
            pending_reports: vec![],
        },
    )?
    .create()
}

/// A handle bound to an existing project, an area and the owning process lease.
pub struct Session<'a> {
    store: &'a Store,
    project_id: Uuid,
    area: Area,
    writer: AreaWriter,
    location: super::conversations::Location,
}

impl Store {
    /// Refuse unknown IDs, without creating missing history or reading any other area.
    pub fn session(&self, project_id: Uuid, area: Area) -> Result<Session<'_>> {
        self.project(project_id)?;
        let location = self.location(project_id, area)?;
        let writer = self.session_writer(project_id, area)?;
        let handle = Session {
            store: self,
            project_id,
            area,
            writer,
            location,
        };
        handle.dir()?;
        Ok(handle)
    }
    pub(super) fn session_writer(&self, project_id: Uuid, area: Area) -> Result<AreaWriter> {
        Ok(lock(&self.sessions)?
            .entry((project_id, area))
            .or_default()
            .clone())
    }
}

impl super::WriterState {
    fn queue_pending(&self) -> bool {
        self.uncertain.as_ref().is_some_and(|w| w.ack.is_none())
    }
}

impl Session<'_> {
    /// Recheck each managed path component before access, including on long-lived handles.
    fn dir(&self) -> Result<PathBuf> {
        if self.location != self.store.location(self.project_id, self.area)? {
            return Err(Error::StaleRevision);
        }
        self.store.conversation_dir(self.project_id, self.location)
    }

    /// Only active projects may mutate area files.
    fn writable(&self) -> Result<PathBuf> {
        if self.store.project(self.project_id)?.state != ProjectState::Open {
            return Err(Error::InvalidReference);
        }
        self.dir()
    }

    /// Give only the owning native child a private CLI profile; never use the user's default CLI home.
    pub(crate) fn cli_profile(&self) -> Result<PathBuf> {
        let _guard = lock(&self.writer)?;
        folder(&self.writable()?, "cli")
    }

    /// Read this area's context without touching the queue or messages.
    pub fn context(&self) -> Result<Context> {
        read(&self.dir()?.join("context.json"))
    }

    /// Save a non-regressing context generation without changing any other area.
    pub fn save_context(&self, next: &Context) -> Result<()> {
        let _guard = lock(&self.writer)?;
        if next.schema_version != SCHEMA || next.generation < self.context()?.generation {
            return Err(Error::StaleRevision);
        }
        write(&self.writable()?.join("context.json"), next)
    }

    /// Read the last committed draft; no attachment bytes are loaded.
    pub fn draft(&self) -> Result<Draft> {
        read(&self.dir()?.join("draft.json"))
    }

    /// Commit only against the current draft revision. A stale receipt cannot clear a newer draft.
    pub fn save_draft(
        &self,
        expected: u64,
        text: String,
        attachments: Vec<Attachment>,
    ) -> Result<u64> {
        let _guard = lock(&self.writer)?;
        if self.draft()?.revision != expected {
            return Err(Error::StaleRevision);
        }
        for resource in &attachments {
            self.attachment(resource)?;
        }
        let revision = expected.checked_add(1).ok_or(Error::StaleRevision)?;
        write(
            &self.writable()?.join("draft.json"),
            &Draft {
                schema_version: SCHEMA,
                revision,
                text,
                attachments,
            },
        )?;
        Ok(revision)
    }

    /// This display sidecar moves with the conversation. An absent, obsolete
    /// or unverifiable file never changes queue admission or transcript replay.
    pub(crate) fn todos(
        &self,
        queue: Uuid,
        context: u64,
    ) -> Result<Option<crate::runtime::NativeTodos>> {
        match todo_file::inspect(&self.dir()?, self.project_id, queue, context)? {
            todo_file::Prior::Current(view) => Ok(Some(view)),
            todo_file::Prior::Damaged => Err(Error::InvalidData),
            _ => Ok(None),
        }
    }
    pub(crate) fn save_todos(
        &self,
        mut view: crate::runtime::NativeTodos,
        owner: crate::runtime::Execution,
    ) -> Result<crate::runtime::NativeTodos> {
        let writer = lock(&self.writer)?;
        let path = self.writable()?.join("native-todos.json");
        let q = self.disk_queue(&writer)?;
        let row = q.items.first().ok_or(Error::StaleRevision)?;
        if owner.project_id != self.project_id
            || owner.chat_area != self.area
            || view.project_id != owner.project_id
            || q.queue_id != view.queue_id
            || self.context()?.generation != view.context_generation
            || q.head.is_none_or(|id| row["itemId"] != id.to_string())
            || row["executionId"] != owner.execution_id.to_string()
            || !matches!(row["state"].as_str(), Some("running" | "dispatching"))
            || row["projectId"] != serde_json::json!(owner.project_id)
            || row["chatArea"] != owner.chat_area.name()
            || row["queueId"] != serde_json::json!(q.queue_id)
            || row["claimedRevision"] != row["revision"]
            || !matches!(row["phase"].as_str(), Some("claimed" | "written"))
            || !view.valid()
            || view.revision != 1
            || view.rebuild != 0
        {
            return Err(Error::StaleRevision);
        }
        let mut receipts = q
            .submissions
            .iter()
            .filter(|r| r["itemId"] == row["itemId"]);
        let r = receipts.next().ok_or(Error::InvalidReference)?;
        if receipts.next().is_some()
            || r["submissionId"] != row["submissionId"]
            || r["execution"] != serde_json::json!(owner)
            || r["projectId"] != row["projectId"]
            || r["chatArea"] != row["chatArea"]
            || r["queueId"] != row["queueId"]
        {
            return Err(Error::InvalidReference);
        }
        use todo_file::Prior;
        let dir = self.writable()?;
        let prior = todo_file::inspect(&dir, self.project_id, q.queue_id, view.context_generation)?;
        let missing = matches!(prior, Prior::Missing);
        match prior {
            Prior::Current(previous) => {
                view.rebuild = previous.rebuild;
                view.revision = previous.revision + 1;
            }
            Prior::Older(epoch) => view.rebuild = epoch,
            Prior::Missing | Prior::Damaged => {
                view.rebuild = todo_file::reserve(&dir, self.project_id, q.queue_id)?
            }
        }
        if !view.valid() {
            return Err(Error::InvalidData);
        }
        let data = serde_json::json!(view);
        let saved = serde_json::json!({"schemaVersion":SCHEMA,"snapshot":data,"proof":digest(data.to_string().as_bytes())});
        if missing {
            atomic::json(&path, &saved)?.create()?;
        } else {
            write(&path, &saved)?;
        }
        Ok(view)
    }

    /// Serialize the path checks and the read with atomic replacements by other
    /// handles. Recovery needs the physical queue, not the last confirmed view.
    pub fn queue(&self) -> Result<Queue> {
        let writer = lock(&self.writer)?;
        self.disk_queue(&writer)
    }

    /// Callers that already own the area lock must not acquire it a second time.
    fn disk_queue(&self, _writer: &super::WriterState) -> Result<Queue> {
        let path = self.dir()?.join("queue.json");
        #[cfg(test)]
        if super::tests::fault(&path, super::tests::Fault::Read) {
            return Err(Error::Io);
        }
        read(&path)
    }

    /// Prevent cross-area or stale snapshots, keeping all result and report fields together.
    pub fn save_queue(&self, next: &Queue) -> Result<()> {
        self.publish_queue(next, None, Publication::Ordinary)
            .map(drop)
    }

    pub(crate) fn save_change(&self, next: &Queue, mode: Publication<'_>) -> Result<Queue> {
        self.publish_queue(next, None, mode)
    }

    /// A manual decision or recovery pause uses the same exact read-back
    /// barrier as terminal saves. Claims have a separate guarded publication.
    pub(crate) fn save_barrier(&self, next: &Queue) -> Result<Queue> {
        self.publish_queue(next, None, Publication::Barrier)
    }

    pub(super) fn save_with_preview(
        &self,
        next: &Queue,
        preview: Option<(Uuid, super::batch::Preview)>,
    ) -> Result<Queue> {
        self.publish_queue(next, preview, Publication::Barrier)
    }

    fn publish_queue(
        &self,
        next: &Queue,
        preview: Option<(Uuid, super::batch::Preview)>,
        publication: Publication<'_>,
    ) -> Result<Queue> {
        let mut writer = lock(&self.writer)?;
        let path = self.writable()?.join("queue.json");
        let old = match &writer.uncertain {
            Some(w) if w.ack.is_some() => {
                // A live turn must be able to finish without a controller. Fence the
                // exact ACK first; failure here precedes *this* write, so never give
                // its caller the ACK's witness as a pending user publication.
                let (id, version) = (w.queue, w.version);
                self.verify_queue(&mut writer, id, version)
                    .map_err(|_| Error::ProjectBusy)?
            }
            Some(_) => return Err(Error::DurabilityUncertain),
            None => read(&path)?,
        };
        old.check_removals()?;
        next.check_removals()?;
        if next.schema_version != SCHEMA
            || next.queue_id != old.queue_id
            || Some(next.version) != old.version.checked_add(1)
            || matches!(publication, Publication::Checked(before) | Publication::Guarded { before, .. } if old.fingerprint()? != before)
        {
            return Err(Error::StaleRevision);
        }
        // Why a result was never delivered belongs to the history. Only that
        // decision itself writes it, and nothing changes it or takes it back.
        if !old.undelivered().eq(next.undelivered()) {
            return Err(Error::StaleRevision);
        }
        // A version comparison alone cannot see a concurrent same-version ACK.
        // Only `take_report` may remove a report. Appends must accompany a
        // genuinely new result; an old snapshot must not resurrect one.
        let added = next
            .pending_reports
            .strip_prefix(old.pending_reports.as_slice())
            .ok_or(Error::StaleRevision)?;
        if next
            .pending_reports
            .iter()
            .any(|v| v.get("sharedScope").is_some())
        {
            for record in added {
                if old
                    .results
                    .iter()
                    .any(|r| r["executionId"] == record["executionId"])
                {
                    return Err(Error::StaleRevision);
                }
                super::reports::Report::checked(next, record, self.project_id, self.area)?;
            }
        }
        // Never trust the writer's cached display copy. The same atomic replace
        // publishes both the scheduling facts and their read-only projection.
        let mut saved = next.clone();
        super::batch::prepare_display_for_save(&old, &mut saved, preview);
        // A failed directory barrier can follow a successful rename. Re-sync only
        // the exact published revision under the same lease, never repeat the write.
        let digest = if matches!(publication, Publication::Guarded { .. }) {
            Some(saved.fingerprint()?)
        } else {
            None
        };
        let result = write(&path, &saved);
        if let Publication::Guarded { published, .. } = publication
            && matches!(result, Ok(()) | Err(Error::DurabilityUncertain))
        {
            published
                .set(digest.ok_or(Error::InvalidData)?)
                .map_err(|_| Error::DurabilityUncertain)?;
        }
        match result {
            Err(Error::DurabilityUncertain) if !matches!(publication, Publication::Ordinary) => {
                writer.uncertain = Some(QueueWitness {
                    queue: saved.queue_id,
                    version: saved.version,
                    fingerprint: saved.fingerprint()?,
                    wake: saved.pending_reports.len() > old.pending_reports.len(),
                    ack: None,
                    baseline: old,
                });
                if matches!(publication, Publication::Guarded { defer: true, .. }) {
                    return Err(Error::DurabilityUncertain);
                }
                let confirmed = self
                    .verify_queue(&mut writer, saved.queue_id, saved.version)
                    .map_err(|_| Error::DurabilityUncertain)?;
                #[cfg(test)]
                super::tests::published(&path);
                return Ok(confirmed);
            }
            result => result?,
        }
        #[cfg(test)]
        super::tests::published(&path);
        // Notify only after the complete snapshot is durable, never on a failed save or an ACK.
        if next.pending_reports.len() > old.pending_reports.len() {
            self.store.report_wake.send_replace(());
        }
        Ok(saved)
    }

    /// Verify the entire prepared output under the original area lock. Reads,
    /// even of the right version, never clear the barrier by themselves.
    fn verify_queue(
        &self,
        writer: &mut super::WriterState,
        queue: Uuid,
        version: u64,
    ) -> Result<Queue> {
        let witness = writer.uncertain.as_ref().ok_or(Error::StaleRevision)?;
        if (witness.queue, witness.version) != (queue, version) {
            return Err(Error::StaleRevision);
        }
        let actual = self.disk_queue(writer)?;
        if actual.fingerprint()? != witness.fingerprint {
            return Err(Error::StaleRevision);
        }
        atomic::sync_dir(&self.writable()?).map_err(|_| Error::DurabilityUncertain)?;
        if witness.wake {
            self.store.report_wake.send_replace(());
        }
        writer.uncertain = None;
        Ok(actual)
    }

    /// An unconfirmed publication must still be witnessed by this writer.
    pub(crate) fn confirm_witness(&self, q: &Queue) -> Result<()> {
        let mut writer = lock(&self.writer)?;
        if writer
            .uncertain
            .as_ref()
            .filter(|w| w.ack.is_none())
            .ok_or(Error::StaleRevision)?
            .fingerprint
            != q.fingerprint()?
        {
            return Err(Error::StaleRevision);
        }
        self.verify_queue(&mut writer, q.queue_id, q.version)
            .map(drop)
    }
    pub(crate) fn confirm_queue(&self, q: &Queue) -> Result<()> {
        let mut writer = lock(&self.writer)?;
        if let Some(witness) = &writer.uncertain {
            if witness.fingerprint != q.fingerprint()? {
                return Err(Error::StaleRevision);
            }
            self.verify_queue(&mut writer, q.queue_id, q.version)?;
        }
        Ok(())
    }

    /// Explicit local switches can outlive the transport. Only a witnessed
    /// ACK for the still-selected queue may be flushed here, never a claim.
    pub(super) fn before_switch(&self, writer: &mut super::WriterState, queue: Uuid) -> Result<()> {
        if let Some(w) = &writer.uncertain {
            if w.ack.is_none() || w.queue != queue {
                return Err(Error::DurabilityUncertain);
            }
            // The conversation pointer has not been staged. Its caller must not
            // interpret the previous ACK's sync failure as a published switch.
            self.verify_queue(writer, queue, w.version)
                .map_err(|_| Error::ProjectBusy)?;
        }
        Ok(())
    }

    /// Both display and outbox readers must stay on the last confirmed version.
    fn confirmed_queue(&self, writer: &super::WriterState) -> Result<Queue> {
        match &writer.uncertain {
            Some(w) => Ok(w.baseline.clone()),
            None => self.disk_queue(writer),
        }
    }

    pub(crate) fn report_snapshot(&self) -> Result<Queue> {
        let writer = lock(&self.writer)?;
        self.confirmed_queue(&writer)
    }

    /// Freeze the confirmation bit with the queue and transcript boundary. A
    /// strict internal reader must still see the actual disk revision.
    pub(super) fn view_snapshot(&self) -> Result<(Queue, std::io::Take<fs::File>, bool)> {
        let writer = lock(&self.writer)?;
        let queue = self.confirmed_queue(&writer)?;
        let history = transcript::snapshot(&self.dir()?.join("messages.jsonl"))?;
        // An outbox-only ACK has no visible queue delta and needs no composer
        // recovery. Keep projecting the baseline until it is confirmed.
        Ok((queue, history, writer.queue_pending()))
    }

    /// Read the physical image and its publication proof under one writer. A pending
    /// receipt cannot be inferred from the older baseline, even on a lookup miss.
    /// An outbox-only rename is harmless only while its exact after-image remains.
    pub(crate) fn request_queue(&self) -> Result<Queue> {
        let writer = lock(&self.writer)?;
        self.request_queue_locked(&writer)
    }

    /// For a live delivery, prove the physical queue and select the confirmed
    /// outbox under the same writer. An unconfirmed ACK has the same queue ID
    /// and version, but its removed report must stay visible until verified.
    pub(crate) fn delivery_queue(&self) -> Result<Queue> {
        let writer = lock(&self.writer)?;
        let physical = self.request_queue_locked(&writer)?;
        match &writer.uncertain {
            None => Ok(physical),
            Some(w)
                if w.baseline.queue_id == physical.queue_id
                    && w.baseline.version == physical.version =>
            {
                Ok(w.baseline.clone())
            }
            Some(_) => Err(Error::DurabilityUncertain),
        }
    }

    fn request_queue_locked(&self, writer: &super::WriterState) -> Result<Queue> {
        if writer.queue_pending() {
            return Err(Error::DurabilityUncertain);
        }
        let q = self.disk_queue(writer)?;
        if let Some(w) = &writer.uncertain
            && w.fingerprint != q.fingerprint()?
        {
            return Err(Error::DurabilityUncertain);
        }
        Ok(q)
    }

    /// Whether a user-visible queue publication is pending (not a transport ACK).
    #[cfg(test)]
    pub(crate) fn queue_pending(&self) -> Result<bool> {
        Ok(lock(&self.writer)?.queue_pending())
    }

    /// The controller has saved exactly this report.
    pub(crate) fn confirm_report(
        &self,
        expected: &serde_json::Value,
        ticket: Option<&mut String>,
    ) -> Result<()> {
        self.take_report(expected, ticket, None).map(drop)
    }

    /// End the delivery of exactly the report that the user has looked at. This never
    /// claims an arrival: the result keeps its outcome and says why nobody was told.
    pub(crate) fn retire_report(
        &self,
        expected: &serde_json::Value,
        reason: &str,
        ticket: Option<&mut String>,
    ) -> Result<()> {
        let queue = self.take_report(expected, ticket, Some(reason))?;
        // An ACK whose directory sync had failed may have removed the same record
        // before. Then the result was delivered, and there was nothing to decide.
        if queue
            .undelivered()
            .any(|(id, _)| *id == expected["executionId"])
        {
            Ok(())
        } else {
            Err(Error::StaleRevision)
        }
    }

    /// Remove exactly one already-validated outbox entry while the live area writer is held.
    /// This is not a queue action: do not invalidate a concurrent editor or the next run's stop token.
    fn take_report(
        &self,
        expected: &serde_json::Value,
        ticket: Option<&mut String>,
        reason: Option<&str>,
    ) -> Result<Queue> {
        let mut writer = lock(&self.writer)?;
        if let Some(witness) = &writer.uncertain {
            let index = witness.ack.ok_or(Error::DurabilityUncertain)?;
            if witness.baseline.pending_reports.get(index) != Some(expected)
                || ticket.is_some_and(|proof| *proof != witness.fingerprint)
            {
                return Err(Error::StaleRevision);
            }
            let (id, version) = (witness.queue, witness.version);
            return self.verify_queue(&mut writer, id, version);
        }
        let path = self.writable()?.join("queue.json");
        let queue: Queue = read(&path)?;
        queue.check_removals()?;
        // Only this writer can rebase a live delay ticket across a same-version
        // removal. A matching report alone cannot validate a changed queue.
        if let Some(before) = ticket.as_deref()
            && *before != queue.fingerprint()?
        {
            return Err(Error::StaleRevision);
        }
        let index = queue
            .pending_reports
            .iter()
            .position(|v| v == expected)
            .ok_or(Error::StaleRevision)?;
        super::reports::Report::checked(&queue, expected, self.project_id, self.area)?;
        let mut next = queue.clone();
        next.pending_reports.remove(index);
        // An ACK leaves the result itself alone: a confirmed stop compares it before
        // and after waiting for the login. Only an ended delivery adds its reason.
        if let Some(reason) = reason {
            let at = crate::runtime::timing::wall_ms().ok_or(Error::Io)?;
            let result = next
                .results
                .iter_mut()
                .find(|r| r["executionId"] == expected["executionId"])
                .ok_or(Error::InvalidReference)?;
            result["undelivered"] = serde_json::json!({"reason": reason, "at": at});
        }
        let fingerprint = next.fingerprint()?;
        let result = write(&path, &next);
        // Record the exact rename, not a later read. If sync failed the ACK
        // witness still fences any claim or pause before it can be published.
        if let Some(proof) = ticket
            && matches!(result, Ok(()) | Err(Error::DurabilityUncertain))
        {
            proof.clone_from(&fingerprint);
        }
        match result {
            Err(Error::DurabilityUncertain) => {
                let (id, version) = (queue.queue_id, queue.version);
                writer.uncertain = Some(QueueWitness {
                    queue: id,
                    version,
                    fingerprint,
                    wake: false,
                    baseline: queue,
                    ack: Some(index),
                });
                self.verify_queue(&mut writer, id, version)
                    .map_err(|_| Error::DurabilityUncertain)
            }
            result => result.map(|()| next),
        }
    }

    /// Resolve an opaque resource strictly below the bound area's attachments directory.
    fn resource(&self, id: Uuid) -> Result<PathBuf> {
        let dir = self.dir()?.join("attachments");
        if !exists(&dir, true)? {
            return Err(Error::UnsafePath);
        }
        Ok(dir.join(id.to_string()))
    }

    /// Verify size and content before returning the bytes to the native consumer.
    pub fn attachment(&self, resource: &Attachment) -> Result<Vec<u8>> {
        let path = self.resource(resource.id)?;
        if !exists(&path, false)? {
            return Err(Error::InvalidReference);
        }
        if fs::metadata(&path)?.len() != resource.size {
            return Err(Error::InvalidReference);
        }
        let bytes = fs::read(path)?;
        if bytes.len() as u64 != resource.size || digest(&bytes) != resource.sha256 {
            return Err(Error::InvalidReference);
        }
        Ok(bytes)
    }

    /// Publish a file under a random identifier, never a user-supplied name, and verify it before use.
    pub fn store_attachment(&self, name: String, bytes: &[u8]) -> Result<Attachment> {
        let _guard = lock(&self.writer)?;
        self.writable()?;
        let resource = Attachment {
            id: Uuid::new_v4(),
            name,
            size: bytes.len() as u64,
            sha256: digest(bytes),
        };
        let path = self.resource(resource.id)?;
        atomic::stage(&path, |file| {
            file.write_all(bytes)?;
            Ok(())
        })?
        .create()?;
        self.attachment(&resource)?;
        Ok(resource)
    }

    /// Check attachments before touching the transcript. All handles share the same recovery lock.
    pub fn append(&self, batch: &[Event]) -> Result<()> {
        let mut checkpoint = lock(&self.writer)?;
        let path = self.writable()?.join("messages.jsonl");
        for event in batch {
            for resource in &event.attachments {
                self.attachment(resource)?;
            }
        }
        transcript::append(&path, &mut checkpoint.transcript, batch)
    }

    /// Launch is not recovery: never admit an unconfirmed user publication or
    /// clear its witness. Check the context and queue under the same area lock.
    pub(super) fn launch_snapshot(&self) -> Result<(Context, Queue)> {
        let writer = lock(&self.writer)?;
        Ok((self.checked_context()?, self.request_queue_locked(&writer)?))
    }

    /// Read the context before the authoritative queue, without a concurrent save between them.
    pub(super) fn recovery_snapshot(&self) -> Result<(Context, Queue)> {
        let writer = lock(&self.writer)?;
        Ok((self.checked_context()?, self.disk_queue(&writer)?))
    }

    fn checked_context(&self) -> Result<Context> {
        let context = self.context()?;
        if context
            .resume_id
            .as_deref()
            .is_some_and(|id| id.trim().is_empty())
        {
            return Err(Error::InvalidData);
        }
        Ok(context)
    }

    /// Freeze the queue and the transcript's read boundary together. Readers never fix or truncate files.
    pub(super) fn history_snapshot(&self) -> Result<(Queue, std::io::Take<fs::File>)> {
        let writer = lock(&self.writer)?;
        let queue = self.disk_queue(&writer)?;
        let history = transcript::snapshot(&self.dir()?.join("messages.jsonl"))?;
        Ok((queue, history))
    }

    /// Used only at an explicit review or seal, never to repair or replay a log.
    pub(crate) fn visit_complete(&self, visit: impl FnMut(Event)) -> Result<()> {
        let (_, input) = self.history_snapshot()?;
        transcript::strict(input, visit)
    }

    /// Freeze the read horizon under the writer lock, then stream without holding a lock across callbacks.
    pub fn visit_events(&self, visit: impl FnMut(Event)) -> Result<()> {
        let snapshot = {
            let _guard = lock(&self.writer)?;
            transcript::snapshot(&self.dir()?.join("messages.jsonl"))?
        };
        transcript::visit(snapshot, visit)
    }
}
