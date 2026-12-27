//! Wake-ups that the AI has set. One private file for all projects, written before the timer that uses it.
use super::{Area, Error, Result, Store, atomic, exists, lock, read};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Condvar, Mutex},
    time::Duration,
};
use uuid::Uuid;

const SCHEMA: u32 = 1;
const FILE: &str = "wakeups.json";
/// More than this in one project is a loop, not a plan.
const PER_PROJECT: usize = 100;
const RECEIPTS: usize = 50;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Wakeup {
    pub id: Uuid,
    pub project_id: Uuid,
    pub chat_area: Area,
    /// The message goes to the conversation that asked for it and to no other one.
    pub conversation_id: Uuid,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Milliseconds since 1970, like every other time here.
    pub created_at: i64,
    pub fire_at: i64,
    /// The one that comes next, starting at 1.
    pub round: u64,
    /// How often it still fires, the next one included.
    pub remaining: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_ms: Option<i64>,
}

impl Wakeup {
    /// Always the same for one round, so that a restart between sending and saving cannot send it twice.
    pub(crate) fn submission(&self, round: u64) -> Uuid {
        let key = super::sessions::digest(format!("wakeup:{}:{round}", self.id).as_bytes());
        Uuid::parse_str(&key[..32]).expect("SHA-256 prefix is 32 hexadecimal digits")
    }
}

/// What became of a round. It never repeats the prompt or the reason.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub id: Uuid,
    pub project_id: Uuid,
    pub round: u64,
    pub fire_at: i64,
    pub sent_at: i64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Saved {
    schema_version: u32,
    jobs: Vec<Wakeup>,
    receipts: Vec<Receipt>,
}

#[derive(Default)]
pub(super) struct Book {
    /// None until the first use and after a failed write, whose outcome only the file can tell.
    saved: Mutex<Option<Saved>>,
    changed: Mutex<bool>,
    bell: Condvar,
}

impl Store {
    fn read_wakeups(&self) -> Result<Saved> {
        let path = self.root.join(FILE);
        if !exists(&path, false)? {
            return Ok(Saved {
                schema_version: SCHEMA,
                jobs: vec![],
                receipts: vec![],
            });
        }
        let saved: Saved = read(&path)?;
        let valid = |job: &Wakeup| {
            !job.id.is_nil()
                && job.round > 0
                && job.remaining > 0
                && (job.remaining == 1 || job.interval_ms.is_some_and(|ms| ms > 0))
        };
        if !saved.jobs.iter().all(valid) {
            return Err(Error::InvalidData);
        }
        Ok(saved)
    }

    /// `change` returns None when there is nothing to write.
    fn with_wakeups<T>(
        &self,
        change: impl FnOnce(&mut Saved) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        let mut guard = lock(&self.wakeups.saved)?;
        let mut next = match guard.take() {
            Some(saved) => saved,
            None => self.read_wakeups()?,
        };
        let before = next.clone();
        let result = change(&mut next);
        if !matches!(result, Ok(Some(_))) {
            *guard = Some(before);
            return result;
        }
        let path = self.root.join(FILE);
        let staged = atomic::json(&path, &next)?;
        if exists(&path, false)? {
            staged.replace()?;
        } else {
            staged.create()?;
        }
        *guard = Some(next);
        drop(guard);
        *lock(&self.wakeups.changed)? = true;
        self.wakeups.bell.notify_all();
        result
    }

    pub fn wakeups(&self) -> Result<Vec<Wakeup>> {
        Ok(self.wakeup_view()?.0)
    }

    pub(crate) fn wakeup_view(&self) -> Result<(Vec<Wakeup>, Vec<Receipt>)> {
        let mut view = Default::default();
        self.with_wakeups(|saved| {
            view = (saved.jobs.clone(), saved.receipts.clone());
            Ok(None::<()>)
        })?;
        Ok(view)
    }

    /// False means that the project has too many already.
    pub(crate) fn add_wakeup(&self, job: Wakeup) -> Result<bool> {
        let added = self.with_wakeups(|saved| {
            let same = |row: &&Wakeup| row.project_id == job.project_id;
            if saved.jobs.iter().filter(same).count() >= PER_PROJECT {
                return Ok(None);
            }
            saved.jobs.push(job);
            Ok(Some(()))
        })?;
        Ok(added.is_some())
    }

    /// Only within the project that asks.
    pub(crate) fn cancel_wakeup(&self, project: Uuid, id: Uuid) -> Result<bool> {
        let removed = self.with_wakeups(|saved| {
            let count = saved.jobs.len();
            saved
                .jobs
                .retain(|job| job.id != id || job.project_id != project);
            Ok((saved.jobs.len() < count).then_some(()))
        })?;
        Ok(removed.is_some())
    }

    /// The round is in the chat queue. The next one counts from now, so rounds that were missed while the
    /// application was closed do not all arrive at once.
    pub(crate) fn settle_wakeup(&self, sent: &Wakeup, now: i64) -> Result<()> {
        self.with_wakeups(|saved| {
            let Some(at) = saved
                .jobs
                .iter()
                .position(|job| job.id == sent.id && job.round == sent.round)
            else {
                return Ok(None);
            };
            let job = &mut saved.jobs[at];
            saved.receipts.push(Receipt {
                id: job.id,
                project_id: job.project_id,
                round: job.round,
                fire_at: job.fire_at,
                sent_at: now,
            });
            let excess = saved.receipts.len().saturating_sub(RECEIPTS);
            saved.receipts.drain(..excess);
            match job.interval_ms {
                Some(ms) if job.remaining > 1 => {
                    job.remaining -= 1;
                    job.round += 1;
                    job.fire_at = now.saturating_add(ms);
                }
                _ => {
                    saved.jobs.remove(at);
                }
            }
            Ok(Some(()))
        })?;
        Ok(())
    }

    /// A project that was taken off the list no longer gets messages.
    pub(crate) fn drop_removed_wakeups(&self, project: Uuid) -> Result<()> {
        match self.project(project) {
            Ok(row) if !row.removed => return Ok(()),
            Ok(_) | Err(Error::UnknownProject) => {}
            Err(error) => return Err(error),
        }
        self.with_wakeups(|saved| {
            let count = saved.jobs.len();
            saved.jobs.retain(|job| job.project_id != project);
            Ok((saved.jobs.len() < count).then_some(()))
        })?;
        Ok(())
    }

    /// Read the file again, as after a restart.
    #[cfg(test)]
    pub(crate) fn forget_wakeups(&self) {
        *lock(&self.wakeups.saved).unwrap() = None;
    }

    /// Sleep until the time is up or the list has changed, whichever comes first.
    pub fn await_wakeup(&self, limit: Duration) {
        let Ok(changed) = lock(&self.wakeups.changed) else {
            return std::thread::sleep(limit);
        };
        if let Ok((mut changed, _)) =
            self.wakeups
                .bell
                .wait_timeout_while(changed, limit, |changed| !*changed)
        {
            *changed = false;
        }
    }
}
