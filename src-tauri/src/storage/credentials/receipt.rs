//! Durable evidence, never a request queue. This file contains no arguments or tool output.
use crate::storage::{Area, Error, Result, Store, digest, exists, files, folder, lock, vault};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const DIR: &str = "credential-receipts";
const LIMIT: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Stage {
    Unknown,
    Undelivered,
    Withheld,
    CheckedApplied,
    CheckedNotApplied,
}

impl Stage {
    pub(crate) fn pending(self) -> bool {
        matches!(self, Self::Unknown | Self::Undelivered | Self::Withheld)
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Receipt {
    pub project: Uuid,
    pub area: Area,
    pub conversation: Uuid,
    pub context: u64,
    pub execution: Uuid,
    pub call: String,
    pub stage: Stage,
}

impl Receipt {
    fn load(store: &Store, project: Uuid) -> Result<Option<Vec<Self>>> {
        if !exists(&store.root, true)? {
            return Err(Error::UnsafePath);
        }
        if !exists(&store.root.join(DIR), true)? {
            return Ok(None);
        }
        let leaf = format!("{project}.json");
        let Some(bytes) =
            files::private_bytes(&store.root, DIR, &leaf, LIMIT).map_err(|_| Error::UnsafePath)?
        else {
            return Ok(None);
        };
        let rows: Vec<Self> = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)?;
        if rows.iter().any(|r| {
            r.project != project
                || r.call.is_empty()
                || r.call.len() > 1024
                || r.call.chars().any(char::is_control)
        }) {
            return Err(Error::InvalidData);
        }
        Ok(Some(rows))
    }

    #[cfg(test)]
    pub(crate) fn reopen_after_workers(store: Store) -> Store {
        // Shutdown reaps the CLI, but a cancelled HTTP worker or an archive writer may still
        // own a clone briefly. Wait for the actual lease, not an assumed scheduler delay.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::sync::Arc::strong_count(&store._lease) != 1 {
            assert!(
                std::time::Instant::now() < deadline,
                "fixture writer still active"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        store.restarted()
    }

    pub(crate) fn read(store: &Store, project: Uuid) -> Result<Vec<Self>> {
        let _writer = lock(&store.projects)?;
        Ok(Self::load(store, project)?.unwrap_or_default())
    }

    /// The local answer binds the exact receipt including its stage, not a provider-supplied ID.
    pub(crate) fn witness(&self) -> String {
        digest(&serde_json::to_vec(self).expect("receipt contains only primitives"))
    }

    pub(crate) fn review(&self, store: &Store, applied: bool) -> Result<()> {
        let _writer = lock(&store.projects)?;
        if !self.stage.pending() {
            return Err(Error::StaleRevision);
        }
        self.change(store, |rows| {
            let row = rows
                .iter_mut()
                .find(|r| **r == *self)
                .ok_or(Error::StaleRevision)?;
            row.stage = if applied {
                Stage::CheckedApplied
            } else {
                Stage::CheckedNotApplied
            };
            Ok(())
        })
    }

    /// The caller already owns the project writer. Never discard unknown evidence to make space.
    fn change(&self, store: &Store, edit: impl FnOnce(&mut Vec<Self>) -> Result<()>) -> Result<()> {
        let original = Self::load(store, self.project)?;
        let create = original.is_none();
        let mut rows = original.unwrap_or_default();
        let dir = folder(&store.root, DIR)?;
        let leaf = format!("{}.json", self.project);
        edit(&mut rows)?;
        // Checked entries are retained only to correct old CLI history. Reserve capacity for
        // transitions without ever pruning an unresolved operation.
        let mut excess = rows
            .iter()
            .filter(|r| !r.stage.pending())
            .count()
            .saturating_sub(256);
        rows.retain(|r| {
            if excess > 0 && !r.stage.pending() {
                excess -= 1;
                false
            } else {
                true
            }
        });
        let bytes = serde_json::to_vec(&rows).map_err(|_| Error::InvalidData)?;
        let reserve = rows.iter().filter(|r| r.stage.pending()).count() * 16;
        if bytes.len() + reserve > LIMIT {
            return Err(Error::StorageFull);
        }
        vault::publish(&dir.join(&leaf), &bytes, create)?;
        if files::private_bytes(&store.root, DIR, &leaf, LIMIT)
            .ok()
            .flatten()
            .as_deref()
            != Some(&bytes)
        {
            return Err(Error::DurabilityUncertain);
        }
        Ok(())
    }

    pub(super) fn begin(&self, store: &Store) -> Result<()> {
        self.change(store, |rows| {
            if self.call.is_empty()
                || self.call.len() > 1024
                || self.call.chars().any(char::is_control)
                || self.stage != Stage::Unknown
                || rows.iter().any(|row| {
                    row.area == self.area
                        && row.conversation == self.conversation
                        && row.context == self.context
                        && (row.call == self.call || row.stage.pending())
                })
            {
                return Err(Error::InvalidData);
            }
            rows.push(self.clone());
            Ok(())
        })
    }

    /// A failed transition leaves the more conservative evidence in place. Never resend.
    pub(crate) fn received(&mut self, store: &Store, withheld: bool) -> Result<()> {
        let _writer = lock(&store.projects)?;
        let next = if withheld {
            Stage::Withheld
        } else {
            Stage::Undelivered
        };
        self.change(store, |rows| {
            rows.iter_mut()
                .find(|row| **row == *self)
                .ok_or(Error::StaleRevision)?
                .stage = next;
            Ok(())
        })?;
        self.stage = next;
        Ok(())
    }

    pub(crate) fn settle(&self, store: &Store) -> Result<()> {
        let _writer = lock(&store.projects)?;
        self.change(store, |rows| {
            if self.stage == Stage::Unknown {
                return Err(Error::InvalidData);
            }
            let at = rows
                .iter()
                .position(|row| row == self)
                .ok_or(Error::StaleRevision)?;
            rows.swap_remove(at);
            Ok(())
        })
    }
}
