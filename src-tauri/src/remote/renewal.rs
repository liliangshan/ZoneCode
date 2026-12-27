//! A heartbeat can extend an uninterrupted registration, never create one. The
//! queue version, local generation and last full status are captured before the
//! wait for the writer, and compared again after the matching part comes back.
use super::{
    App,
    registration::{Prepared, Registration},
    sync::Batches,
};
use crate::runtime::{Outline, shared::Until};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;
use uuid::Uuid;

pub(super) struct Renewal {
    pub at: Instant,
    pub fresh: Until,
}

impl Batches {
    pub async fn renew(
        &self,
        app: Arc<dyn App>,
        reg: &Arc<Registration>,
        socket: Uuid,
        status: (Outline, Prepared),
        by: Instant,
        within: Duration,
    ) -> Option<Renewal> {
        let (outline, prepared) = status;
        let (item, seq) = reg.prepare_renewal(socket, &prepared)?;
        let weak = Arc::downgrade(reg);
        let runtimes = Arc::downgrade(&app);
        let valid = move || {
            runtimes
                .upgrade()
                .is_some_and(|a| a.runtimes().matches_outline(&outline))
                && weak
                    .upgrade()
                    .is_some_and(|reg| reg.renewable(socket, outline.target, seq))
        };
        let ack = self.submit(item, None, by, within, valid).await?;
        if !ack.code.is_empty() || !app.runtimes().matches_outline(&outline) {
            return None;
        }
        let state = app.office().session.read().await;
        reg.original(app.store(), &state).ok()?;
        if ack.at.elapsed() >= within || !app.runtimes().matches_outline(&outline) {
            return None;
        }
        reg.apply_renewal(socket, outline.target, seq, ack.until)?;
        Some(Renewal {
            at: ack.at,
            fresh: ack.until,
        })
    }
}
