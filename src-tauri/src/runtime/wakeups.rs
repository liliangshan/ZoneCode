//! The built-in wake-up tools in one chat area, and the messages they send later. Those go through the same
//! saved queue as a message from the phone, so a running answer is never interrupted.
use super::{Instance, QueueTarget, Runtimes, Status, TextSubmission};
use crate::{
    storage::{Error, Result, Store, Wakeup},
    wakeup_tool::{self, CANCEL, LIST, SCHEDULE},
};
use serde_json::{Value, json};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

/// Time does not pass for a waiting thread while the computer sleeps. This finds what became due meanwhile.
const LOOK: Duration = Duration::from_secs(30);
/// Something is due, but its chat cannot take it yet.
const RETRY: Duration = Duration::from_secs(3);

pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_millis() as i64)
}

impl Instance {
    pub(super) fn invoke_wakeup(&mut self, event: &Value) -> Value {
        let result = self.run_wakeup(event);
        let failed = result.is_err();
        super::external_mcp::content(&result.unwrap_or_else(|text| text), failed)
    }

    fn run_wakeup(&mut self, event: &Value) -> std::result::Result<String, String> {
        const DENIED: &str = "Wakeup tool failed: this call does not belong to the current answer.";
        const DISK: &str = "Wakeup tool failed: the list of wake-ups could not be read or saved.";
        if self.flow_closing
            || self.interrupt.is_some()
            || self.state.status != Status::Running
            || !self.owns_callback(event)
        {
            return Err(DENIED.into());
        }
        let params = &event["request"]["message"]["params"];
        let tool = params["name"].as_str().unwrap_or_default();
        let name = format!("{}{tool}", wakeup_tool::PREFIX);
        let args = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let (Some(stream), Ok(Some(id))) =
            (self.stream.as_mut(), super::image_mcp::tool_use_id(params))
        else {
            return Err(DENIED.into());
        };
        if stream.take_http(id, &name, &args) != Some(false) {
            return Err(DENIED.into());
        }
        let owner = stream.owner;
        let (Some(store), Some(here)) = (
            &self.driver,
            self.queue.as_ref().map(|queue| queue.queue_id),
        ) else {
            return Err(DENIED.into());
        };
        let now = now();
        match tool {
            SCHEDULE => {
                let job = wakeup_tool::plan(&args, (owner.project_id, owner.chat_area, here), now)
                    .map_err(|text| format!("Wakeup tool failed: {text}"))?;
                let text = wakeup_tool::scheduled(&job, now);
                match store.add_wakeup(job) {
                    Ok(true) => Ok(text),
                    Ok(false) => Err(
                        "Wakeup tool failed: this project has too many wake-ups. Cancel some first."
                            .into(),
                    ),
                    Err(_) => Err(DISK.into()),
                }
            }
            LIST => {
                let (mut jobs, mut receipts) = store.wakeup_view().map_err(|_| DISK)?;
                jobs.retain(|job| job.project_id == owner.project_id);
                receipts.retain(|row| row.project_id == owner.project_id);
                let receipts = (args["includeReceipts"] == true).then_some(receipts);
                Ok(wakeup_tool::listed(jobs, receipts, here, now))
            }
            CANCEL => {
                let id = args["id"].as_str().unwrap_or_default().trim();
                let found = match Uuid::parse_str(id) {
                    Ok(id) => store
                        .cancel_wakeup(owner.project_id, id)
                        .map_err(|_| DISK)?,
                    Err(_) => false,
                };
                if found {
                    Ok(format!("Wakeup cancelled: id={id}"))
                } else {
                    Err("No scheduled wakeup with this id.".into())
                }
            }
            _ => Err(DENIED.into()),
        }
    }
}

impl Runtimes {
    /// Send what is due, and say when to look again.
    pub fn fire_wakeups(&self, store: &Store, language: usize) -> Duration {
        let Ok(jobs) = store.wakeups() else {
            return LOOK;
        };
        let now = now();
        let mut wait = LOOK;
        for job in jobs {
            let left = if job.fire_at > now {
                Duration::from_millis((job.fire_at - now) as u64)
            } else {
                match self.send_wakeup(store, &job, language) {
                    // Saving can fail after sending. The next look then finds the message and does not repeat it.
                    Ok(true) => match store.settle_wakeup(&job, now) {
                        Ok(()) => continue,
                        Err(_) => RETRY,
                    },
                    _ => {
                        let _ = store.drop_removed_wakeups(job.project_id);
                        RETRY
                    }
                }
            };
            wait = wait.min(left);
        }
        // A round that was just sent has changed the list, which ends the wait at once.
        wait
    }

    /// False while its conversation is not open or still has the previous round to do.
    fn send_wakeup(&self, store: &Store, job: &Wakeup, language: usize) -> Result<bool> {
        let key = (job.project_id, job.chat_area);
        let Some(state) = self.states().into_iter().find(|s| {
            (s.project_id, s.chat_area) == key && s.conversation_id == Some(job.conversation_id)
        }) else {
            return Ok(false);
        };
        let target = QueueTarget {
            project_id: job.project_id,
            chat_area: job.chat_area,
            generation: state.generation,
            queue_id: job.conversation_id,
        };
        let id = job.submission(job.round);
        if self.lookup_submission(store, target, id)?.is_some() {
            return Ok(true);
        }
        let previous = json!(job.submission(job.round - 1));
        if self.with_queue(store, target, |_, q| {
            Ok(q.items.iter().any(|row| row["submissionId"] == previous))
        })? {
            return Ok(false);
        }
        let (revision, provider_id, model_id) = super::shared::ordinary(store, target)?;
        // It may have been cancelled in the meantime.
        if !store.wakeups()?.contains(job) {
            return Err(Error::StaleRevision);
        }
        let input = TextSubmission {
            project_id: job.project_id,
            chat_area: job.chat_area,
            generation: state.generation,
            queue_id: job.conversation_id,
            submission_id: id,
            draft_revision: 0,
            revision,
            provider_id,
            model_id,
            text: wakeup_tool::message(job, language),
            workflow: false,
            attachments: vec![],
        };
        self.submit_text(store, input).map(|_| true)
    }
}
