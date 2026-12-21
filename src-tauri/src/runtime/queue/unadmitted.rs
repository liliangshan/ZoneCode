//! One unadmitted publication, carried through both directory barriers. No stdin here.
use super::{Error, Execution, Instance, Queue, Result, Store, TurnOutcome, Uuid, increment, json};
use crate::{runtime::Failure, storage::conversations::Settlement};
use std::cell::OnceCell;

pub(in crate::runtime) struct PendingClaim {
    owner: Execution,
    queue: Uuid,
    version: u64,
    item: Uuid,
    submission: Uuid,
    draft: u64,
    origin: u64,
    revision: u64,
    claim: String,
    phase: Phase,
}

enum Phase {
    ConfirmClaim,
    Settle,
    ConfirmSettlement(String),
}

impl PendingClaim {
    pub(super) fn capture(q: &Queue, owner: Execution) -> Result<Self> {
        let item = q.head.ok_or(Error::StaleRevision)?;
        let row = q.items.first().ok_or(Error::StaleRevision)?;
        let submission = serde_json::from_value(row["submissionId"].clone())
            .map_err(|_| Error::InvalidReference)?;
        let mut matches = q
            .submissions
            .iter()
            .filter(|r| r["itemId"] == json!(item) || r["submissionId"] == row["submissionId"]);
        let record = matches.next().ok_or(Error::InvalidReference)?;
        if matches.next().is_some()
            || record["itemId"] != json!(item)
            || record["submissionId"] != row["submissionId"]
            || record["queueId"] != json!(q.queue_id)
            || record["chatArea"] != owner.chat_area.name()
            || record["projectId"] != json!(owner.project_id)
            || record["execution"] != json!(owner)
            || q.results
                .iter()
                .any(|r| r["executionId"] == json!(owner.execution_id))
        {
            return Err(Error::StaleRevision);
        }
        Ok(Self {
            owner,
            queue: q.queue_id,
            version: increment(q.version)?,
            item,
            submission,
            draft: record["draftRevision"].as_u64().ok_or(Error::InvalidData)?,
            origin: record["generation"].as_u64().ok_or(Error::InvalidData)?,
            revision: row["claimedRevision"].as_u64().ok_or(Error::InvalidData)?,
            claim: String::new(),
            phase: Phase::Settle,
        })
    }
    pub(super) fn published(mut self, digest: String, confirmed: bool) -> Self {
        self.claim = digest;
        if !confirmed {
            self.phase = Phase::ConfirmClaim;
        }
        self
    }
    pub(in crate::runtime) fn check(&self, q: &Queue) -> Result<()> {
        let (version, digest, revision, state) = match &self.phase {
            Phase::ConfirmSettlement(proof) => (
                increment(self.version)?,
                proof,
                increment(self.revision)?,
                "unknown",
            ),
            _ => (self.version, &self.claim, self.revision, "dispatching"),
        };
        let item = q.items.first().ok_or(Error::StaleRevision)?;
        if q.version != version
            || q.queue_id != self.queue
            || q.head != Some(self.item)
            || q.fingerprint()? != *digest
            || item["itemId"] != json!(self.item)
            || item["submissionId"] != json!(self.submission)
            || item["executionId"] != json!(self.owner.execution_id)
            || item["state"] != state
            || item["phase"] != "claimed"
            || item["revision"] != revision
            || item["claimedRevision"] != self.revision
            || q.paused.as_deref() != (state == "unknown").then_some("unknown")
            || !q.submissions.iter().any(|r| {
                r["itemId"] == json!(self.item)
                    && r["submissionId"] == json!(self.submission)
                    && r["execution"] == json!(self.owner)
                    && r["draftRevision"] == self.draft
                    && r["generation"] == self.origin
            })
        {
            return Err(Error::StaleRevision);
        }
        Ok(())
    }
    pub(super) fn settle(&mut self, store: &Store) -> Result<u64> {
        let published = OnceCell::new();
        let result = store.settle_head(
            self.owner.project_id,
            self.owner.chat_area,
            self.queue,
            self.owner.execution_id,
            "unknown",
            (
                Settlement::Unadmitted {
                    before: &self.claim,
                    published: &published,
                },
                None,
                None,
                true,
            ),
        );
        if let Some(proof) = published.into_inner() {
            self.phase = Phase::ConfirmSettlement(proof);
        } else if result.is_ok() {
            return Err(Error::StaleRevision);
        }
        result.map(|receipt| receipt.queue.version)
    }
    /// The directory witness is required once per uncertain rename. If settling
    /// fails before replacement, keep the original claim proof but not a spent witness.
    pub(in crate::runtime) fn recover(
        &mut self,
        area: &mut Instance,
        store: &Store,
        session: &crate::storage::Session<'_>,
        q: &Queue,
    ) -> Result<()> {
        let owner = self.owner;
        if owner.generation != area.state.generation
            || (owner.project_id, owner.chat_area) != area.key()
            || area.current.is_some()
            || area.driver.is_some()
            || area.writing.is_some()
        {
            return Err(Error::StaleRevision);
        }
        self.check(q)?;
        // restore_phase supplied the original slot's context-checked session.
        if !matches!(self.phase, Phase::Settle) {
            session.confirm_witness(q)?;
        }
        area.state.queue_version = if matches!(self.phase, Phase::ConfirmSettlement(_)) {
            q.version
        } else {
            self.phase = Phase::Settle;
            self.settle(store)?
        };
        area.state.execution = Some(owner);
        area.state.outcome = Some(TurnOutcome::Unknown);
        Ok(())
    }
}
impl Instance {
    pub(super) fn defer_claim(
        &mut self,
        pending: PendingClaim,
        source: &super::Dispatch<'_>,
    ) -> Error {
        self.flow_recovery = Some(crate::runtime::flow_delay::Recovery::Claim(Box::new(
            pending,
        )));
        // Flow callers already own a synchronous recovery attempt. Other
        // callers must wait for an explicit retry, not retry in the scheduler.
        if !matches!(
            source,
            super::Dispatch::Delayed(_) | super::Dispatch::Resumed(..)
        ) {
            self.fail(Failure::Preparation);
        }
        Error::DurabilityUncertain
    }
}
