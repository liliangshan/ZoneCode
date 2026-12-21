//! Read-only control decisions on the caller's confirmed queue and locked slot.
use super::*;
use crate::runtime::{
    queue::{ReviewCommit, can_resume},
    submission,
};

/// Native-only: a stopItem request does not include an execution ID. Bind it
/// to the exact claim without publishing a runId for an idle process. An ACK
/// may change the outbox, not this identity.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Logical {
    owner: Execution,
    submission: Uuid,
    review: bool,
}

impl Logical {
    pub(crate) fn review_id(self) -> Option<Uuid> {
        self.review.then_some(self.owner.execution_id)
    }

    pub(super) fn execution(self) -> Uuid {
        self.owner.execution_id
    }
}

/// Row edits do not require whole-queue control. Keep each denial reason for
/// the writer; the snapshot projects only whether the operation is allowed.
pub(super) struct RowActions {
    pub begin: Result<()>,
    pub remove: Result<()>,
    pub cancel: Result<()>,
    pub save: Result<()>,
}

impl RowActions {
    fn denied(reason: Error) -> Self {
        Self {
            begin: Err(reason),
            remove: Err(reason),
            cancel: Err(reason),
            save: Err(reason),
        }
    }
}

/// A stale item/revision pair is a conflict, even if a later revision is
/// private. Only classify ownership and evidence on an exact match.
pub(super) fn action_row<'a>(
    access: &Access,
    area: &Instance,
    q: &'a Queue,
    item: Uuid,
    revision: u64,
) -> Result<(&'a Value, RowActions)> {
    let id = item.to_string();
    let row = q
        .items
        .iter()
        .find(|row| row["itemId"] == id && row["revision"] == revision)
        .ok_or(Error::StaleRevision)?;
    Ok((row, row_actions(access, area, q, row)))
}

pub(super) fn row_actions(access: &Access, area: &Instance, q: &Queue, row: &Value) -> RowActions {
    let invalid = RowActions::denied(Error::InvalidReference);
    if !access.owns(row)
        || !row["revision"]
            .as_u64()
            .is_some_and(|n| (1..SAFE).contains(&n))
    {
        return invalid;
    }
    let binding = access.binding();
    let Ok(receipt) = binding.row_receipt(q, row) else {
        return invalid;
    };
    // A state label alone does not prove that a competing writer won. Verify
    // the unique submission, physical claim, phase and result first.
    let mut actions = RowActions::denied(Error::StaleRevision);
    match submission::disposition(q, &receipt) {
        Ok("active") => {
            // A legitimate claim conflicts even before its first user write.
            // A rebound execution or contradictory report is not that claim.
            if receipt.execution.is_some_and(|owner| {
                area.owns_turn(owner) && binding.check_reports(q, &row["itemId"], owner).is_ok()
            }) {
                return actions;
            }
            return invalid;
        }
        Ok("waiting") => (),
        _ => return invalid,
    }
    let caption = row["text"].as_str().is_some_and(|text| {
        images::caption(
            text,
            row["attachments"].as_array().is_some_and(|a| !a.is_empty()),
        )
    });
    // A caption cannot grant an edit, but it need not be displayed to
    // remove a waiting item or release the caller's own edit lock.
    if row["state"] == "waiting" {
        actions.begin = caption.then_some(()).ok_or(Error::InvalidReference);
        actions.remove = (row["taskFlow"] != true)
            .then_some(())
            .ok_or(Error::InvalidReference);
    } else if row["editorId"] == access.editor().to_string() {
        actions.cancel = Ok(());
        actions.save = caption.then_some(()).ok_or(Error::InvalidReference);
    } else if !Uuid::deserialize(&row["editorId"]).is_ok_and(|id| !id.is_nil()) {
        return invalid;
    }
    actions
}

#[derive(Default)]
pub(super) struct Controls {
    pub whole: bool,
    pub live: Option<Execution>,
    pub idle: Option<Logical>,
}

pub(super) fn controls(access: &Access, area: &Instance, q: &Queue) -> Controls {
    if !access.lease.live() {
        return Controls::default();
    }
    checked(access.binding(), area, q).unwrap_or_default()
}

/// The registration heartbeat precedes the viewer lease, so it can only
/// compare the pinned scope. This check cannot create a grant or run a stop.
pub(super) fn live(binding: Binding<'_>, area: &Instance, q: &Queue) -> Option<Execution> {
    checked(binding, area, q).ok()?.live
}

fn checked(access: Binding<'_>, area: &Instance, q: &Queue) -> Result<Controls> {
    let mut grants = Controls::default();
    let Some(row) = q.items.first() else {
        q.check_removals()?;
        grants.whole = q.head.is_none() && (q.paused.is_none() || can_resume(q));
        return Ok(grants);
    };
    if !access.owns(row) {
        return Err(Error::InvalidReference);
    }
    let receipt = access.row_receipt(q, row)?;
    let result = submission::shared_front(q, &receipt)?;
    let review = row["state"] == "unknown";
    grants.whole = !review && (q.paused.is_none() || can_resume(q)) && access.all(q);
    let Some(owner) = receipt.execution else {
        return Ok(grants);
    };
    access.check_reports(q, &row["itemId"], owner)?;
    let idle = area.can_send_direct() && area.driver.is_none() && area.early_result.is_none();
    if !review
        && let Some(saved) = result
        && (!idle
            || saved["sharedScope"] != access.scope
            || !matches!(
                saved["status"].as_str(),
                Some("failed" | "cancelled" | "succeeded")
            ))
    {
        return Err(Error::InvalidReference);
    }
    if !idle {
        if area.current.is_some() && area.state.execution != Some(owner) {
            return Err(Error::InvalidReference);
        }
        grants.live = live_run(access, area, q).filter(|run| *run == owner);
        return Ok(grants);
    }
    if !row["revision"]
        .as_u64()
        .is_some_and(|n| (1..SAFE).contains(&n))
    {
        return Err(Error::InvalidReference);
    }
    if review {
        let action = QueueAction::Review {
            version: q.version,
            execution_id: owner.execution_id,
            keep_paused: true,
        };
        if !ReviewCommit::capture(access.target, q, &action)?.is_some_and(|d| d.matches(area)) {
            return Err(Error::InvalidReference);
        }
    } else if row["phase"] != "written" {
        return Ok(grants);
    }
    grants.idle = Some(Logical {
        owner,
        submission: receipt.submission_id,
        review,
    });
    Ok(grants)
}
