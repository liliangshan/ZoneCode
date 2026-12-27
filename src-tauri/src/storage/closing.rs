//! Project-file journal for intentional shutdown. Queue pause reasons belong to the user, not the dialog.
use super::{Area, Error, Project, ProjectState, Result, Store, lock, write};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

/// Exit keeps the project's previous open state, unlike a close or archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseKind {
    Close,
    Archive,
    Remove,
    Exit,
}

/// Stable operation identity, never an instruction to finish an old operation on startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloseIntent {
    pub token: Uuid,
    pub kind: CloseKind,
}

/// Only the original operation may confirm an already visible release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CloseDecision {
    Cancel,
    Stop,
    Review,
}

pub(super) struct Release {
    before: Project,
    after: Project,
    decision: CloseDecision,
}

/// This receipt never crosses IPC. Only a new durable transition can notify or advance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Commit {
    Terminal,
    Checkpoint,
    Review,
    Duplicate,
}
pub(crate) struct HeadCommit {
    pub kind: Commit,
    pub queue: super::Queue,
}

impl Store {
    /// Readers must not treat a visible cancel as permission to dispatch or
    /// hide a removed project before its last sync. No reader consumes a receipt.
    pub(super) fn project(&self, id: Uuid) -> Result<Project> {
        let actual = self.project_file(id)?;
        let releases = lock(&self.releases)?;
        match releases.get(&id) {
            Some(r) if actual == r.after || actual == r.before => Ok(r.before.clone()),
            Some(_) => Err(Error::StaleRevision),
            None => Ok(actual),
        }
    }

    /// Desktop hint only. The caller cannot supply a replacement record.
    pub fn pending_release(&self, id: Uuid, token: Uuid) -> Option<CloseDecision> {
        lock(&self.releases)
            .ok()?
            .get(&id)
            .filter(|r| {
                r.before.closing.is_some_and(|i| {
                    i.token == token
                        && (i.kind != CloseKind::Exit || r.decision == CloseDecision::Review)
                })
            })
            .map(|r| r.decision)
    }

    /// Retry a failed directory flush once, only after re-reading the exact project revision.
    /// Repeating a rename after it became visible would risk reapplying a lifecycle operation.
    fn write_lifecycle(&self, row: &Project) -> Result<()> {
        let dir = self.dir("projects")?;
        match write(&dir.join(format!("{}.json", row.project_id)), row) {
            Err(Error::DurabilityUncertain) => {
                #[cfg(test)]
                if super::tests::fault(&dir, super::tests::Fault::Read) {
                    return Err(Error::DurabilityUncertain);
                }
                if self.project_file(row.project_id).as_ref() != Ok(row) {
                    return Err(Error::DurabilityUncertain);
                }
                super::atomic::sync_dir(&dir).map_err(|_| Error::DurabilityUncertain)
            }
            result => result,
        }
    }

    /// The second value means the move is visible but not yet confirmed. Return
    /// the exact prepared record to the gate owner even if the read-back failed.
    pub(crate) fn gate(&self, id: Uuid, intent: CloseIntent) -> Result<(Project, bool)> {
        let _writer = lock(&self.projects)?;
        let mut row = self.project(id)?;
        if row.state != ProjectState::Open || row.removed || row.closing.is_some() {
            return Err(Error::StaleRevision);
        }
        row.closing = Some(intent);
        match self.write_lifecycle(&row) {
            Ok(()) => Ok((row, false)),
            Err(Error::DurabilityUncertain) => Ok((row, true)),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn confirm_gate(&self, expected: &Project) -> Result<()> {
        let _writer = lock(&self.projects)?;
        let dir = self.dir("projects")?;
        #[cfg(test)]
        if super::tests::fault(&dir, super::tests::Fault::Read) {
            return Err(Error::DurabilityUncertain);
        }
        if expected.closing.is_none() || self.project(expected.project_id)? != *expected {
            return Err(Error::StaleRevision);
        }
        super::atomic::sync_dir(&dir).map_err(|_| Error::DurabilityUncertain)
    }

    /// The ordinary active-queue reader deliberately rejects closing projects.
    /// Only a frozen native stop may read through this exact gate.
    pub(crate) fn closing_queue(
        &self,
        id: Uuid,
        area: Area,
        intent: CloseIntent,
    ) -> Result<super::Queue> {
        let _writer = lock(&self.projects)?;
        let project = self.project(id)?;
        if project.closing != Some(intent) || project.state != ProjectState::Open || project.removed
        {
            return Err(Error::StaleRevision);
        }
        self.session(id, area)?.queue()
    }

    /// The release witness and its prepared contents stay under the same
    /// project writer. A retry may only complete the original decision.
    pub(crate) fn release_gate(
        &self,
        id: Uuid,
        intent: CloseIntent,
        decision: CloseDecision,
    ) -> Result<Project> {
        let _writer = lock(&self.projects)?;
        let before = self.project(id)?;
        if before.closing != Some(intent) || before.state != ProjectState::Open || before.removed {
            return Err(Error::StaleRevision);
        }
        {
            let mut releases = lock(&self.releases)?;
            if let Some(pending) = releases.get(&id) {
                if pending.before != before || pending.decision != decision {
                    return Err(Error::StaleRevision);
                }
                let actual = self.project_file(id)?;
                if actual == pending.after {
                    super::atomic::sync_dir(&self.dir("projects")?)
                        .map_err(|_| Error::DurabilityUncertain)?;
                    releases.remove(&id);
                    return Ok(actual);
                }
                if actual != before {
                    return Err(Error::StaleRevision);
                }
            }
        }
        let mut after = before.clone();
        match decision {
            CloseDecision::Cancel => {}
            CloseDecision::Review => {
                self.hold_interrupted(id)?;
                after.state = ProjectState::Closed;
            }
            CloseDecision::Stop => match intent.kind {
                CloseKind::Close => after.state = ProjectState::Closed,
                CloseKind::Archive => after.state = ProjectState::Archived,
                CloseKind::Remove => {
                    self.detach_credentials(id)?;
                    after.state = ProjectState::Closed;
                    after.removed = true;
                    after.pinned = false;
                }
                CloseKind::Exit => {}
            },
        }
        after.closing = None;
        // Resolve remaining references before taking the release map: project_index reads it.
        if after.state != ProjectState::Open && self.publish_role_change(&after, false)? {
            lock(&self.releases)?.remove(&id);
            return Ok(after);
        }
        // Do not hold this mutex across session operations. A session writer
        // can itself need the read-only project projection.
        let mut releases = lock(&self.releases)?;
        match self.write_lifecycle(&after) {
            Ok(()) => {
                releases.remove(&id);
                Ok(after)
            }
            Err(Error::DurabilityUncertain) => {
                releases.insert(
                    id,
                    Release {
                        before,
                        after,
                        decision,
                    },
                );
                Err(Error::DurabilityUncertain)
            }
            Err(error) => Err(error),
        }
    }

    /// A cold review has only the on-disk intent; revalidate the full identity
    /// again under the writer before touching either queue.
    pub(crate) fn review_gate(&self, id: Uuid, token: Uuid) -> Result<Project> {
        let intent = self
            .project(id)?
            .closing
            .filter(|op| op.token == token)
            .ok_or(Error::StaleRevision)?;
        self.release_gate(id, intent, CloseDecision::Review)
    }

    /// A completed frame may have arrived before the gate. Match it to the exact current head,
    /// without making an older completion a reason to stop or rewrite a newer queue.
    pub(crate) fn flush_finished(
        &self,
        id: Uuid,
        area: Area,
        queue_id: Uuid,
        execution: Uuid,
        outcome: &str,
    ) -> Result<()> {
        let queue = self.session(id, area)?.queue()?;
        if queue.queue_id == queue_id
            && queue
                .items
                .first()
                .is_some_and(|item| item["executionId"] == execution.to_string())
        {
            self.settle_close(id, area, queue_id, execution, outcome)?;
        }
        Ok(())
    }

    /// Settle only the exact execution still at the head. Retries preserve newer items and all outbox entries.
    pub(crate) fn settle_close(
        &self,
        id: Uuid,
        area: Area,
        queue_id: Uuid,
        execution: Uuid,
        outcome: &str,
    ) -> Result<()> {
        self.settle_head(
            id,
            area,
            queue_id,
            execution,
            outcome,
            (super::conversations::Settlement::Closing, None, None, false),
        )
        .map(drop)
    }

    /// Commit one result without clearing an existing pause. Only live, successful or cancelled turns may advance.
    pub(crate) fn settle_head(
        &self,
        id: Uuid,
        area: Area,
        queue_id: Uuid,
        execution: Uuid,
        outcome: &str,
        settlement: (
            super::conversations::Settlement<'_>,
            Option<crate::runtime::Activity>,
            Option<super::batch::Preview>,
            bool,
        ),
    ) -> Result<HeadCommit> {
        let (settlement, timing, preview, needs_review) = settlement;
        let timing = timing.filter(|a| {
            a.owner.project_id == id
                && a.owner.chat_area == area
                && a.owner.execution_id == execution
                && a.queue_id == queue_id
        });
        let closing = matches!(settlement, super::conversations::Settlement::Closing);
        let session = self.session(id, area)?;
        let mut queue = session.queue()?;
        if queue.queue_id != queue_id {
            return Err(Error::StaleRevision);
        }
        let guard = match &settlement {
            super::conversations::Settlement::Unadmitted { before, published } => {
                if outcome != "unknown" || queue.fingerprint()? != *before {
                    return Err(Error::StaleRevision);
                }
                Some(super::Publication::Guarded {
                    before,
                    published,
                    defer: false,
                })
            }
            _ => None,
        };
        // A prior closing attempt may already have published this result or
        // hold. Its duplicate path must still pass the original directory sync.
        if closing {
            session.confirm_queue(&queue)?;
        }
        let key = execution.to_string();
        if let Some(saved) = queue.results.iter().find(|r| r["executionId"] == key) {
            return if saved["status"] == outcome {
                Ok(HeadCommit {
                    kind: if outcome == "unknown" {
                        Commit::Review
                    } else {
                        Commit::Duplicate
                    },
                    queue,
                })
            } else {
                Err(Error::InvalidData)
            };
        }
        // The previous step may already have advanced this same item before a close acknowledgement.
        if crate::runtime::workflow::retired(&queue, execution, outcome) {
            return Ok(HeadCommit {
                kind: Commit::Duplicate,
                queue,
            });
        }
        let Some(head) = queue.head else {
            return Err(Error::StaleRevision);
        };
        let item = queue.items.first_mut().ok_or(Error::StaleRevision)?;
        if item["itemId"] != head.to_string() || item["executionId"] != key {
            return Err(Error::StaleRevision);
        }
        // A durable review barrier cannot be released by an old physical result.
        if item["state"] == "unknown" {
            return Ok(HeadCommit {
                kind: Commit::Review,
                queue,
            });
        }
        let review = outcome == "unknown" || needs_review;
        if let Some(clock) = timing {
            clock.save(queue_id, item);
        }
        if !review && let super::conversations::Settlement::Continue { cli, tokens } = settlement {
            queue.continuation = Some(super::conversations::Continuation {
                generation: session.context()?.generation,
                session: cli,
                tokens,
            });
        }
        // No pending control survives its owner. Record loss, never infer consent on shutdown.
        super::recovery::expire_controls(&mut queue.submissions, &key);
        if review {
            if item["taskFlow"] == true {
                item["physicalOutcome"] = outcome.into();
                item["requiresReview"] = true.into();
            }
            item["state"] = "unknown".into();
            if let Some(revision) = item.get_mut("revision") {
                *revision = revision
                    .as_u64()
                    .and_then(|r| r.checked_add(1))
                    .ok_or(Error::InvalidData)?
                    .into();
            }
            queue.paused.get_or_insert_with(|| "unknown".into());
            queue.record_shared(execution, "unknown")?;
        } else {
            if !matches!(outcome, "succeeded" | "failed" | "cancelled") {
                return Err(Error::InvalidData);
            }
            if crate::runtime::workflow::checkpoint(&mut queue, execution, outcome)? {
                if closing {
                    queue.paused.get_or_insert_with(|| "restarted".into());
                }
                queue.version = queue.version.checked_add(1).ok_or(Error::StaleRevision)?;
                let queue = session.save_with_preview(&queue, None)?;
                return Ok(HeadCommit {
                    kind: Commit::Checkpoint,
                    queue,
                });
            }
            if !queue.record_shared(execution, outcome)? {
                queue
                    .results
                    .push(json!({"executionId":execution,"itemId":head,"status":outcome}));
            }
            if let Some(result) = queue
                .results
                .last_mut()
                .filter(|row| row["executionId"] == key)
            {
                if let Some(clock) = timing {
                    clock.save(queue_id, result);
                }
                if let Some(ms) = crate::runtime::timing::wall_ms() {
                    result["completedAtMs"] = ms.into();
                }
            }
            // The proof is part of this result, not the disposable history index.
            // Unavailable evidence may downgrade display, never undo settlement.
            super::task_history::seal(&session, &mut queue, id, area, execution);
            queue.items.remove(0);
            queue.head = None;
            if outcome == "failed" {
                queue.paused.get_or_insert_with(|| "failed".into());
            } else if closing && !queue.items.is_empty() {
                queue.paused.get_or_insert_with(|| "restarted".into());
            }
        }
        queue.version = queue.version.checked_add(1).ok_or(Error::StaleRevision)?;
        let queue = match guard {
            Some(mode) => session.save_change(&queue, mode)?,
            None => session.save_with_preview(&queue, preview.map(|p| (execution, p)))?,
        };
        // The physical outcome survives only as evidence when the claim is held.
        use super::activity::Kind;
        let kind = match (review, outcome) {
            (false, "succeeded") => Kind::Succeeded,
            (false, "failed") => Kind::Failed,
            (false, "cancelled") => Kind::Cancelled,
            _ => Kind::Unknown,
        };
        self.activity.record(id, area, Some(execution), kind);
        Ok(HeadCommit {
            kind: if review {
                Commit::Review
            } else {
                Commit::Terminal
            },
            queue,
        })
    }
}
