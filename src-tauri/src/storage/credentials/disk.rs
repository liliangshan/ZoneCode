//! Private profile storage. Project removal and every publication share the project writer.
use super::{
    Fault, List, Records, Result,
    sealed::{Cipher, LIMIT},
};
use crate::storage::{
    self, Error, ProjectState, Store, atomic, digest, exists, files, folder, lock, vault,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const DIR: &str = "project-credentials";

#[cfg(test)]
mod tests;

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        match error {
            Error::KeyStore => Self::Locked,
            Error::UnsafePath => Self::UnsafePath,
            Error::StaleRevision => Self::StaleRevision,
            Error::StorageFull => Self::StorageFull,
            Error::DurabilityUncertain => Self::DurabilityUncertain,
            Error::UnknownProject | Error::InvalidReference | Error::ProjectBusy => {
                Self::Unavailable
            }
            _ => Self::Storage,
        }
    }
}

/// Two successive directory registrations can have the same project ID and identical
/// detached bytes. A digest alone must not let a decision cross that boundary.
#[derive(Default)]
pub(in crate::storage) struct Reviews(std::collections::HashMap<Uuid, Review>);

struct Review {
    token: String,
    digest: String,
}

/// An opaque witness for the *file* the user reviewed, not permission to use a detached row.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    pub revision: String,
    pub reason: Fault,
    pub count: Option<usize>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Restore {
    Restore,
    Clear,
    /// Keep an unreadable file under a fresh name; never interpret a bad file as an empty list.
    SetAside,
}

struct Paths {
    active: PathBuf,
    removed: PathBuf,
}

impl Paths {
    fn new(store: &Store, project: Uuid) -> Self {
        let dir = store.root.join(DIR);
        Self {
            active: dir.join(format!("{project}.enc")),
            removed: dir.join(format!("{project}.removed.enc")),
        }
    }

    fn state(&self, store: &Store) -> storage::Result<(bool, bool)> {
        if !exists(&store.root, true)? {
            return Err(Error::UnsafePath);
        }
        if !exists(&store.root.join(DIR), true)? {
            return Ok((false, false));
        }
        Ok((exists(&self.active, false)?, exists(&self.removed, false)?))
    }

    fn active_bytes(&self, store: &Store) -> Result<Option<Vec<u8>>> {
        match self.state(store)? {
            (false, false) => Ok(None),
            (true, false) => read(store, &self.active).map(Some),
            (false, true) => Err(Fault::RestoreRequired),
            (true, true) => Err(Fault::RecoveryConflict),
        }
    }
}

fn read(store: &Store, path: &Path) -> Result<Vec<u8>> {
    let leaf = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Fault::UnsafePath)?;
    files::private_bytes(&store.root, DIR, leaf, LIMIT)
        .map_err(|e| match e {
            files::Issue::Limit => Fault::Limit,
            files::Issue::Conflict => Fault::StaleRevision,
            _ => Fault::UnsafePath,
        })?
        .ok_or(Fault::StaleRevision)
}

/// Only ciphertext reaches staging. After a late failure, confirm the exact bytes and retry
/// the directory barrier once; never repeat a write that may have already been committed.
fn publish(store: &Store, path: &Path, bytes: &[u8], create: bool) -> Result<()> {
    store.vault_open()?;
    let result = vault::publish(path, bytes, create);
    if let Err(error) = result
        && error != Error::DurabilityUncertain
    {
        return Err(error.into());
    }
    if read(store, path).as_deref() != Ok(bytes) {
        return Err(Fault::DurabilityUncertain);
    }
    if result.is_err() {
        atomic::sync_dir(&store.root.join(DIR)).map_err(|_| Fault::DurabilityUncertain)?;
    }
    Ok(())
}

impl Store {
    /// Called under `projects` before either removal path commits, and again on re-registration.
    /// A detached name itself is the durable barrier. Neither removal nor a retry needs a key.
    pub(in crate::storage) fn detach_credentials(&self, id: Uuid) -> storage::Result<()> {
        lock(&self.credential_reviews)?.0.remove(&id);
        lock(&self.credential_references)?.revoke(id, None);
        let paths = Paths::new(self, id);
        match paths.state(self)? {
            (false, false) => Ok(()),
            (true, true) => Err(Error::InvalidData),
            (true, false) => atomic::move_new(&paths.active, &paths.removed),
            // A previous move may have been visible but not yet durable.
            (false, true) => {
                atomic::sync_dir(&self.dir(DIR)?).map_err(|_| Error::DurabilityUncertain)
            }
        }
    }

    /// Picker hint only: do not unlock the vault, read records or issue a recovery token.
    pub fn has_detached_credentials(&self, id: Uuid) -> bool {
        let Ok(_writer) = lock(&self.projects) else {
            return false;
        };
        self.credential_paths(id)
            .is_ok_and(|paths| matches!(paths.state(self), Ok((_, true))))
    }

    fn credential_paths(&self, id: Uuid) -> Result<Paths> {
        let project = self.project(id)?;
        if project.state != ProjectState::Open
            || project.removed
            || project.closing.is_some()
            || !project.path.is_dir()
            || project.path.canonicalize().ok().as_ref() != Some(&project.path)
            || project.path.starts_with(&self.root)
            || self.root.starts_with(&project.path)
        {
            return Err(Fault::Unavailable);
        }
        Ok(Paths::new(self, id))
    }

    /// Bind approval to the exact encrypted snapshot, including all record identities and revisions.
    /// Neither an unlock attempt nor a plaintext projection is needed to issue the challenge.
    pub(crate) fn credential_stamp(&self, id: Uuid) -> Result<String> {
        let _writer = lock(&self.projects)?;
        let bytes = self.credential_paths(id)?.active_bytes(self)?;
        Ok(bytes.as_deref().map(digest).unwrap_or_default())
    }

    pub(crate) fn credential_list_at(&self, id: Uuid, stamp: Option<&str>) -> Result<List> {
        self.credentials_at(id, stamp, |records| Ok(records.list()))
    }

    fn credentials<T>(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut Records) -> Result<T>,
    ) -> Result<T> {
        self.credentials_at(id, None, change)
    }

    /// Bind the local display name and opaque identity to the same checked target.
    pub(crate) fn select_http(
        &self,
        project: Uuid,
        id: &str,
        url: &str,
    ) -> Result<(super::Selection, String)> {
        self.credentials(project, |records| {
            let selected = records.select(id, url)?;
            let label = records.current(&selected)?.fields.name.clone();
            Ok((selected, label))
        })
    }

    pub(crate) fn http_current(&self, selected: &super::Selection) -> Result<()> {
        self.credentials(selected.project, |records| records.recheck(selected))
    }

    /// Keep the value inside native request assembly. Neither selection nor receipt contains it.
    pub(crate) fn prepare_http(
        &self,
        selected: &super::Selection,
        args: &serde_json::Value,
    ) -> Result<std::result::Result<crate::http_tool::credential::Prepared, &'static str>> {
        self.credentials(selected.project, |records| {
            let row = records.current(selected)?;
            Ok(crate::http_tool::credential::prepare(
                selected,
                &row.fields,
                &row.input,
                args,
            ))
        })
    }

    /// Serialize final admission with disable, removal, policy changes and credential writes.
    /// `start` may only poll the first send once; neither DNS nor any network wait holds this gate.
    pub(crate) fn admit_http<T>(
        &self,
        selected: &super::Selection,
        receipt: &super::receipt::Receipt,
        full: bool,
        start: impl FnOnce() -> T,
    ) -> Result<T> {
        let _writer = lock(&self.projects)?;
        if selected.project != receipt.project {
            return Err(Fault::ScopeMismatch);
        }
        let paths = self.credential_paths(selected.project)?;
        let project = self.project(selected.project)?;
        let prefs = match receipt.area {
            storage::Area::Main => project.main,
            storage::Area::Parallel => project.parallel,
        };
        if (prefs.policy()?.permission_mode == storage::Permission::BypassPermissions) != full {
            return Err(Fault::StaleRevision);
        }
        let cipher = Cipher::new(self, selected.project)?;
        let bytes = paths.active_bytes(self)?.ok_or(Fault::Missing)?;
        let mut records = cipher.open(&bytes)?;
        records.check_session(self.credential_session);
        let record = records.current(selected)?;
        if record
            .cookie
            .as_ref()
            .is_some_and(|c| !c.matches(&selected.target, self.credential_session))
        {
            return Err(Fault::ScopeMismatch);
        }
        if record.scope.target(selected.target.as_str()).as_ref() != Some(&selected.target) {
            return Err(Fault::ScopeMismatch);
        }
        self.vault_open()?;
        receipt.begin(self)?;
        Ok(start())
    }

    /// No keychain calls here. The startup worker or an explicit unlock owns the prompt.
    /// The closure is synchronous and local: never hold the lifecycle gate across an external call.
    pub(super) fn credentials_at<T>(
        &self,
        id: Uuid,
        stamp: Option<&str>,
        change: impl FnOnce(&mut Records) -> Result<T>,
    ) -> Result<T> {
        let _writer = lock(&self.projects)?;
        let paths = self.credential_paths(id)?;
        let cipher = Cipher::new(self, id)?;
        let original = paths.active_bytes(self)?;
        if stamp
            .is_some_and(|expected| original.as_deref().map(digest).unwrap_or_default() != expected)
        {
            return Err(Fault::StaleRevision);
        }
        let mut records = match &original {
            Some(data) => cipher.open(data)?,
            None => Records::empty(id),
        };
        records.check_session(self.credential_session);
        let previous = records.revision;
        let result = change(&mut records)?;
        self.vault_open()?;
        if previous != records.revision {
            let bytes = cipher.seal(&records)?;
            if original.is_none() {
                folder(&self.root, DIR)?;
            }
            if paths.active_bytes(self)? != original {
                return Err(Fault::StaleRevision);
            }
            let published = publish(self, &paths.active, &bytes, original.is_none());
            if published.is_ok() || published == Err(Fault::DurabilityUncertain) {
                lock(&self.credential_references)?.revoke(id, Some(&records));
            }
            published?;
            self.credentials_changed(id, records.revision);
        }
        Ok(result)
    }

    /// Local invalidation only. Each subscriber must still prove the active document and area.
    pub fn credential_requests(&self) -> tokio::sync::broadcast::Receiver<Uuid> {
        self.credential_requests.subscribe()
    }

    pub fn credential_changes(&self) -> tokio::sync::broadcast::Receiver<super::Changed> {
        self.credential_changes.subscribe()
    }

    fn credentials_changed(&self, project_id: Uuid, revision: Uuid) {
        // No subscriber is normal when the desktop page is reloading. Never repeat a commit.
        let _ = self.credential_changes.send(super::Changed {
            project_id,
            revision,
        });
    }

    pub fn credential_list(&self, id: Uuid) -> Result<List> {
        self.credentials(id, |records| Ok(records.list()))
    }

    /// A failed or stale edit discards the working set. No cache can mask an interrupted write.
    pub fn edit_credentials(
        &self,
        id: Uuid,
        revision: Uuid,
        edit: impl FnOnce(&mut Records) -> Result<()>,
    ) -> Result<List> {
        self.credentials(id, |records| {
            records.expect(revision)?;
            edit(records)?;
            Ok(records.list())
        })
    }

    /// Return only the count and a ciphertext witness. An unreadable file can be preserved
    /// under a new name by the user, never repaired or replaced by an ordinary save.
    pub fn credential_recovery(&self, id: Uuid) -> Result<Option<Recovery>> {
        let _writer = lock(&self.projects)?;
        let paths = self.credential_paths(id)?;
        let cipher = Cipher::new(self, id)?;
        let Some((_, _, mut recovery)) = paths.recovery(self, &cipher)? else {
            lock(&self.credential_reviews)?.0.remove(&id);
            return Ok(None);
        };
        let mut reviews = lock(&self.credential_reviews)?;
        let current = reviews.0.entry(id).or_insert_with(|| Review {
            token: Uuid::new_v4().to_string(),
            digest: recovery.revision.clone(),
        });
        if current.digest != recovery.revision {
            current.digest = recovery.revision;
            current.token = Uuid::new_v4().to_string();
        }
        recovery.revision = current.token.clone();
        Ok(Some(recovery))
    }

    /// Restore requires a fresh, explicit decision about the exact detached file. Refresh all
    /// revisions while it is still detached: an old approval cannot follow it through the move.
    pub fn restore_credentials(&self, id: Uuid, revision: &str, action: Restore) -> Result<List> {
        let _writer = lock(&self.projects)?;
        let paths = self.credential_paths(id)?;
        let cipher = Cipher::new(self, id)?;
        let (path, saved, review) = paths.recovery(self, &cipher)?.ok_or(Fault::StaleRevision)?;
        {
            let mut reviews = lock(&self.credential_reviews)?;
            let current = reviews.0.get(&id).ok_or(Fault::StaleRevision)?;
            if current.token != revision || current.digest != review.revision {
                return Err(Fault::StaleRevision);
            }
            if saved.is_none() != (action == Restore::SetAside) {
                return Err(Fault::RecoveryConflict);
            }
            reviews.0.remove(&id);
        }
        lock(&self.credential_references)?.revoke(id, None);
        let Some(mut records) = saved else {
            let held = path.with_file_name(format!("{id}.{}.unreadable.enc", Uuid::new_v4()));
            self.vault_open()?;
            if digest(&read(self, path)?) != review.revision {
                return Err(Fault::StaleRevision);
            }
            atomic::move_new(path, &held)?;
            self.credentials_changed(id, Uuid::nil());
            return Ok(Records::empty(id).list());
        };
        records.check_session(self.credential_session);
        if action == Restore::Clear {
            records.clear(records.revision)?;
        } else {
            records.revision = Uuid::new_v4();
            for row in &mut records.rows {
                row.revision = Uuid::new_v4();
            }
        }
        let bytes = cipher.seal(&records)?;
        if paths.state(self)? != (false, true) || digest(&read(self, path)?) != review.revision {
            return Err(Fault::StaleRevision);
        }
        publish(self, path, &bytes, false)?;
        self.vault_open()?;
        atomic::move_new(path, &paths.active)?;
        self.credentials_changed(id, records.revision);
        Ok(records.list())
    }
}

impl Paths {
    fn recovery<'a>(
        &'a self,
        store: &Store,
        cipher: &Cipher,
    ) -> Result<Option<(&'a Path, Option<Records>, Recovery)>> {
        let (path, detached) = match self.state(store)? {
            (false, false) => return Ok(None),
            (true, true) => return Err(Fault::RecoveryConflict),
            (true, false) => (&self.active, false),
            (false, true) => (&self.removed, true),
        };
        let bytes = read(store, path)?;
        let (records, reason) = match cipher.open(&bytes) {
            Ok(_) if !detached => return Ok(None),
            Ok(records) => (Some(records), Fault::RestoreRequired),
            Err(reason @ (Fault::Damaged | Fault::Foreign | Fault::Newer)) => (None, reason),
            Err(other) => return Err(other),
        };
        let review = Recovery {
            revision: digest(&bytes),
            reason,
            count: records.as_ref().map(|r| r.rows.len()),
        };
        Ok(Some((path, records, review)))
    }
}
