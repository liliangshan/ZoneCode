//! Per-execution task time. Only elapsed intervals survive a handoff, never
//! an Instant, a running flag, or permission to resume the next execution.
use super::{Execution, WaitKind};
use serde::Serialize;
use serde_json::Value;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const MAX_MS: u64 = 9_007_199_254_740_991;
pub(crate) fn wall_ms() -> Option<u64> {
    let ms = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;
    (ms <= 8_640_000_000_000_000).then_some(ms)
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Activity {
    #[serde(flatten)]
    pub owner: Execution,
    pub queue_id: Uuid,
    pub item_id: Uuid,
    pub activity_seq: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_model_response_at_ms: Option<u64>,
    pub elapsed_ms: u64,
    pub counting: bool,
    pub clock_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<WaitKind>,
}

impl Activity {
    /// Only augment a write already authorized by the scheduler.
    pub(crate) fn save(self, queue_id: Uuid, row: &mut Value) {
        if self.queue_id != queue_id
            || row["itemId"] != self.item_id.to_string()
            || row["executionId"] != self.owner.execution_id.to_string()
        {
            return;
        }
        row["elapsedMs"] = self.elapsed_ms.into();
        if let Some(at) = self.last_model_response_at_ms {
            row["lastModelResponseAtMs"] = at.into();
        }
    }
}

impl super::Instance {
    pub(super) fn live_activity(&self) -> Option<Activity> {
        let stream = self.stream.as_ref()?;
        if self.state.status != super::Status::Running
            || !self.matches(stream.owner)
            || stream.outcome.is_some()
        {
            return None;
        }
        Some(stream.clock.as_ref()?.snapshot())
    }
}

pub(super) struct TaskClock {
    view: Activity,
    written: bool,
    paused: bool,
    stopped: bool,
    /// The live receipt and saved reply must use the same wall time, even on replay.
    pub(super) stopped_at_ms: Option<u64>,
    accumulated: Duration,
    started: Option<Instant>,
    #[cfg(test)]
    pub(super) sample: Option<(Instant, u64)>,
}
impl TaskClock {
    pub(super) fn new(owner: Execution, queue_id: Uuid, item_id: Uuid, item: &Value) -> Self {
        let elapsed_ms = item["elapsedMs"]
            .as_u64()
            .filter(|n| *n <= MAX_MS)
            .unwrap_or_default();
        let last_model_response_at_ms = item["lastModelResponseAtMs"]
            .as_u64()
            .filter(|n| *n <= 8_640_000_000_000_000);
        // A carried timestamp is a snapshot baseline, not a response in this execution.
        let activity_seq = u64::from(last_model_response_at_ms.is_some());
        Self {
            view: Activity {
                owner,
                queue_id,
                item_id,
                activity_seq,
                last_model_response_at_ms,
                elapsed_ms,
                counting: false,
                clock_revision: 0,
                waiting_for: None,
            },
            written: false,
            paused: false,
            stopped: false,
            stopped_at_ms: None,
            accumulated: Duration::from_millis(elapsed_ms),
            started: None,
            #[cfg(test)]
            sample: None,
        }
    }
    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some((now, _)) = self.sample {
            return now;
        }
        Instant::now()
    }
    fn wall(&self) -> Option<u64> {
        #[cfg(test)]
        if let Some((_, wall)) = self.sample {
            return Some(wall);
        }
        wall_ms()
    }
    pub(super) fn snapshot(&self) -> Activity {
        let elapsed = self
            .accumulated
            .saturating_add(self.started.map_or(Duration::ZERO, |at| {
                self.now().saturating_duration_since(at)
            }));
        Activity {
            elapsed_ms: elapsed.as_millis().min(MAX_MS as u128) as u64,
            ..self.view
        }
    }
    fn sync(&mut self, wait: Option<WaitKind>) {
        let counting = self.written && !self.paused && !self.stopped && wait.is_none();
        if counting == self.view.counting && wait == self.view.waiting_for {
            return;
        }
        let now = self.now();
        if let Some(start) = self.started.take() {
            self.accumulated = self
                .accumulated
                .saturating_add(now.saturating_duration_since(start));
        }
        self.started = counting.then_some(now);
        self.view.counting = counting;
        self.view.waiting_for = wait;
        self.view.clock_revision += 1;
    }
    pub(super) fn written(&mut self) {
        self.written = true;
        self.sync(self.view.waiting_for);
    }
    pub(super) fn pause(&mut self, paused: bool) {
        self.paused = paused;
        self.sync(self.view.waiting_for);
    }
    pub(super) fn wait(&mut self, wait: Option<WaitKind>) {
        if !self.stopped {
            self.sync(wait);
        }
    }
    pub(super) fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped_at_ms = self.wall();
        self.stopped = true;
        self.sync(None);
    }
    /// Preserve the latest millisecond in memory, but attach at most one
    /// timestamp per second to the ordered stream. The state poll repairs gaps.
    pub(super) fn response(&mut self) -> Option<Activity> {
        if self.stopped {
            return None;
        }
        let at = self.wall()?;
        let previous = self.view.last_model_response_at_ms.replace(at);
        self.view.activity_seq += 1;
        (self.view.activity_seq == 1 || previous.map(|old| old / 1000) != Some(at / 1000))
            .then(|| self.snapshot())
    }
}
