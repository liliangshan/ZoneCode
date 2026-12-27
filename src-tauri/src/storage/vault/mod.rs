//! One master-key decision per profile and unlock session. The worker does not
//! hold a catalog, queue or state lock while the system prompts the user.
mod backend;
mod format;
#[cfg(test)]
mod tests;
use super::{Error, Result, Store, atomic, exists, lock};
use backend::{Backend, Issue, Key};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{Read, Write},
    path::Path,
    sync::{Arc, Mutex, OnceLock, TryLockError},
};
use tokio::sync::{Notify, Semaphore};
use uuid::Uuid;
use zeroize::Zeroizing;

const VAULT: &str = "credentials.enc";
const META: &str = "credentials.owner";
const BAD: Error = Error::InvalidData;
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Scope {
    kind: u8,
    pub(super) owner: Uuid,
    target: [u8; 32],
}
impl Scope {
    fn new(kind: u8, owner: Uuid, target: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        Self {
            kind,
            owner,
            target: Sha256::digest(target).into(),
        }
    }
    pub(super) fn provider(id: Uuid, protocol: super::Protocol, url: Option<&str>) -> Self {
        Self::new(
            1,
            id,
            &serde_json::to_vec(&(protocol, url)).expect("scalar fields"),
        )
    }
    pub(super) fn image(url: &str) -> Self {
        Self::new(2, super::images::IMAGE_OWNER, url.as_bytes())
    }
    pub(super) fn cloud(id: Uuid, target: &str) -> Self {
        Self::new(3, id, target.as_bytes())
    }
}
#[derive(Clone, Copy)]
pub(super) struct Binding {
    vault: Uuid,
    entry: Uuid,
    scope: Scope,
}
const RUNTIME: u8 = 4;
impl Binding {
    // The authenticated owner is the immutable set ID, not a path from disk or IPC.
    fn runtime(vault: Uuid, id: Uuid) -> Self {
        Self {
            vault,
            entry: id,
            scope: Scope::new(RUNTIME, id, b"zonecode/runtime/receipt/sha256/v1"),
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Stamp {
    version: u8,
    vault_id: Uuid,
}
impl Stamp {
    pub(super) fn bind(self, entry: Uuid, scope: Scope) -> Result<Binding> {
        if self.version != 1 || self.vault_id.is_nil() || entry.is_nil() || scope.owner.is_nil() {
            return Err(BAD);
        }
        Ok(Binding {
            vault: self.vault_id,
            entry,
            scope,
        })
    }
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Owner {
    schema_version: u32,
    id: Uuid,
    committed: bool,
}
struct Session {
    key: Key,
    id: Uuid,
    revision: u64,
    retired: HashSet<Uuid>,
}
// Keep the decision with the attempt. A slow waiter must not inherit a later
// explicit retry, even when that retry succeeds before the waiter runs again.
#[derive(Default)]
struct Attempt {
    result: OnceLock<&'static str>,
    done: Notify,
}
impl Attempt {
    fn finish(&self, status: &'static str) {
        let _ = self.result.set(status);
        self.done.notify_waiters();
    }
}
enum Decision {
    Known(&'static str),
    Wait(Arc<Attempt>),
}
enum State {
    Cold,
    Opening(Arc<Attempt>),
    Ready(Session),
    Locked,
    Recovery,
    Closed,
}
impl State {
    fn decision(&self) -> Decision {
        match self {
            State::Opening(attempt) => Decision::Wait(attempt.clone()),
            State::Ready(_) => Decision::Known("ready"),
            State::Recovery => Decision::Known("recoveryRequired"),
            _ => Decision::Known("locked"),
        }
    }
}
pub(super) struct Vault {
    state: Mutex<State>,
    closed: Notify,
    io: Arc<Semaphore>,
    backend: Arc<dyn Backend>,
}
impl Default for Vault {
    fn default() -> Self {
        #[cfg(any(test, feature = "lifecycle-probe"))]
        let backend = Arc::new(backend::Memory::default());
        #[cfg(not(any(test, feature = "lifecycle-probe")))]
        let backend = Arc::new(backend::Native);
        Self::new(backend)
    }
}
impl Vault {
    fn new(backend: Arc<dyn Backend>) -> Self {
        Self {
            backend,
            state: Mutex::new(State::Cold),
            closed: Notify::new(),
            io: Arc::new(Semaphore::new(2)),
        }
    }
}

// The marker remains after publication so a missing committed file is never
// confused with first use, even after the last saved credential was removed.
fn bounded(path: &Path, max: usize) -> Result<Vec<u8>> {
    if !exists(path, false)? {
        return Err(BAD);
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > max as u64 {
        return Err(BAD);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 || metadata.mode() & 0o077 != 0 {
            return Err(Error::UnsafePath);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(Error::UnsafePath);
        }
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(BAD);
    }
    Ok(bytes)
}
pub(super) fn publish(path: &Path, data: &[u8], create: bool) -> Result<()> {
    let staged = atomic::stage(path, |file| {
        #[cfg(windows)]
        super::system::platform::protect(file)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        file.write_all(data)?;
        Ok(())
    })?;
    if create {
        staged.create()
    } else {
        staged.replace()
    }
}
impl Session {
    fn load(&self, path: &Path) -> Result<format::File> {
        let data = format::File::decode(&bounded(path, format::LIMIT)?, self.id, &self.key)?;
        if self.revision != 0 && data.revision != self.revision {
            return Err(BAD);
        }
        Ok(data)
    }
    fn commit(&mut self, path: &Path, data: &mut format::File, create: bool) -> Result<()> {
        let bytes = data.encode(&self.key)?;
        if !create {
            self.load(path)?;
        }
        publish(path, &bytes, create)?;
        self.revision = data.revision;
        if bounded(path, format::LIMIT).map_err(|_| Error::DurabilityUncertain)? != bytes {
            return Err(Error::DurabilityUncertain);
        }
        Ok(())
    }
}
impl Store {
    /// Restart on the same profile while keeping the synthetic OS key store.
    #[cfg(test)]
    pub(crate) fn restarted(self) -> Self {
        let (root, backend) = (self.root.clone(), self.vault.backend.clone());
        drop(self);
        let mut store = Self::open(&root).unwrap();
        store.vault = Arc::new(Vault::new(backend));
        store
    }
    fn bindings(&self) -> Result<Vec<Binding>> {
        let mut entries = Vec::new();
        for p in self.catalog()?.providers {
            if let Some(r) = p.credential_ref
                && r.current()
            {
                entries.push(r.bind(Scope::provider(p.id, p.protocol, p.base_url.as_deref()))?)
            }
        }
        if let Some(b) = self.image_binding_ref()? {
            entries.push(b)
        }
        entries.extend(self.cloud_binding_refs()?);
        Ok(entries)
    }
    pub(super) async fn vault_closed(&self) {
        let closed = self.vault.closed.notified();
        if !self.vault.io.is_closed() {
            closed.await;
        }
    }
    pub(super) fn vault_open(&self) -> Result<()> {
        if self.vault.io.is_closed() {
            Err(Error::KeyStore)
        } else {
            Ok(())
        }
    }
    fn start_vault(&self) -> Result<Session> {
        self.vault_open()?;
        if !exists(&self.root, true)? {
            return Err(Error::UnsafePath);
        }
        let path = self.root.join(VAULT);
        let meta = self.root.join(META);
        let refs = self.bindings()?;
        let has_file = exists(&path, false)?;
        let mut owner = if exists(&meta, false)? {
            let saved: Owner = serde_json::from_slice(&bounded(&meta, 512)?).map_err(|_| BAD)?;
            if saved.schema_version != 1 || saved.id.is_nil() || (!has_file && saved.committed) {
                return Err(BAD);
            }
            saved
        } else {
            if has_file || !refs.is_empty() {
                return Err(BAD);
            }
            let saved = Owner {
                schema_version: 1,
                id: Uuid::new_v4(),
                committed: false,
            };
            publish(&meta, &serde_json::to_vec(&saved).map_err(|_| BAD)?, true)?;
            saved
        };
        if !has_file && !refs.is_empty() {
            return Err(BAD);
        }
        let id = owner.id;
        let backend = &self.vault.backend;
        self.vault_open()?;
        let read = backend.read(id);
        // OS prompts cannot be interrupted portably. A late result is never a
        // grant to create, verify or reconcile credentials after shutdown.
        self.vault_open()?;
        let key = match read {
            Ok(k) => k,
            Err(Issue::Missing) if !owner.committed && !has_file => {
                let mut key = Zeroizing::new(vec![0; 32]);
                format::random(&mut key)?;
                backend.create(id, &key).map_err(|_| Error::KeyStore)?;
                self.vault_open()?;
                let verified = backend.read(id).map_err(|_| Error::KeyStore)?;
                self.vault_open()?;
                if verified != key {
                    return Err(BAD);
                }
                verified
            }
            Err(Issue::Missing) => return Err(BAD),
            Err(_) => return Err(Error::KeyStore),
        };
        if key.len() != 32 {
            return Err(BAD);
        }
        let mut session = Session {
            key,
            id,
            revision: 0,
            retired: HashSet::new(),
        };
        if !has_file {
            session.commit(&path, &mut format::File::empty(id), true)?
        }
        let mut file = session.load(&path)?;
        session.revision = file.revision;
        let mut live = HashSet::new();
        // Unlike provider bindings, the active runtime has no external selector.
        if let Some(runtime) = file.runtime()? {
            live.insert(runtime.entry);
        }
        for b in refs {
            if !live.insert(b.entry) || !file.contains(b) {
                return Err(BAD);
            }
        }
        if !owner.committed {
            owner.committed = true;
            publish(&meta, &serde_json::to_vec(&owner).map_err(|_| BAD)?, false)?;
        }
        // Only reconcile on open, after catalog rollback recovery and before any
        // new credentials can be staged. Failed retirements are retried here.
        if file.retain(&live) {
            session.commit(&path, &mut file, false)?
        }
        Ok(session)
    }
    // The only blocking prompt runs on one profile-owned thread, never on a
    // relay runtime's blocking pool (dropping that runtime would join it).
    fn begin_unlock(&self, state: &mut State, retry: bool) -> Decision {
        if self.vault.io.is_closed() {
            return Decision::Known("locked");
        }
        if matches!(state, State::Cold) || (retry && matches!(state, State::Locked)) {
            let attempt = Arc::new(Attempt::default());
            *state = State::Opening(attempt);
            let store = self.clone();
            let worker = std::thread::Builder::new()
                .name("vault-open".into())
                .spawn(move || {
                    let opened = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        store.start_vault()
                    }))
                    .unwrap_or(Err(BAD));
                    // Do not retain a writer lease after publishing completion.
                    let vault = store.vault.clone();
                    drop(store);
                    let mut state = vault.state.lock().unwrap_or_else(|p| p.into_inner());
                    if let State::Opening(attempt) = &*state {
                        let attempt = attempt.clone();
                        let (next, status) = match opened {
                            _ if vault.io.is_closed() => (State::Closed, "locked"),
                            Ok(s) => (State::Ready(s), "ready"),
                            Err(
                                Error::KeyStore
                                | Error::Io
                                | Error::StorageFull
                                | Error::DurabilityUncertain,
                            ) => (State::Locked, "locked"),
                            Err(_) => (State::Recovery, "recoveryRequired"),
                        };
                        *state = next;
                        attempt.finish(status);
                    }
                });
            if worker.is_err() {
                *state = State::Locked;
            }
        }
        state.decision()
    }
    /// Called by the native startup worker. Concurrent callers share success and
    /// failure. Only an explicit main-window retry can start another attempt.
    pub fn unlock_vault(&self, retry: bool) -> &'static str {
        let Ok(mut state) = self.vault.state.lock() else {
            return "recoveryRequired";
        };
        let decision = self.begin_unlock(&mut state, retry);
        drop(state);
        match decision {
            Decision::Known(status) => status,
            Decision::Wait(attempt) => attempt.result.wait(),
        }
    }
    /// Bound the number of actual blocking jobs across all relay generations.
    /// A cancelled waiter never leaves a job waiting for a prompt in the pool.
    pub(super) async fn vault_io<T: Send + 'static>(
        &self,
        job: impl FnOnce(Store) -> T + Send + 'static,
    ) -> Result<T> {
        let permit = self
            .vault
            .io
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| Error::KeyStore)?;
        let store = self.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            job(store)
        })
        .await
        .map_err(|_| Error::KeyStore)
    }
    pub(super) async fn require_vault_async(&self) -> Result<()> {
        let decision = match self.vault.state.try_lock() {
            Ok(mut state) => Some(self.begin_unlock(&mut state, false)),
            Err(TryLockError::WouldBlock) => None,
            Err(TryLockError::Poisoned(_)) => return Err(Error::KeyStore),
        };
        let decision = match decision {
            Some(decision) => decision,
            None => {
                self.vault_io(|store| -> Result<Decision> {
                    let mut state = lock(&store.vault.state)?;
                    Ok(store.begin_unlock(&mut state, false))
                })
                .await??
            }
        };
        let status = match decision {
            Decision::Known(status) => status,
            Decision::Wait(attempt) => {
                let notified = attempt.done.notified();
                if attempt.result.get().is_none() {
                    notified.await;
                }
                *attempt.result.get().ok_or(Error::KeyStore)?
            }
        };
        if status != "ready" {
            return Err(Error::KeyStore);
        }
        self.vault_open()
    }
    pub fn close_vault(&self) {
        self.vault.io.close();
        self.credential_references
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.vault.closed.notify_waiters();
        let mut state = self.vault.state.lock().unwrap_or_else(|p| p.into_inner());
        if let State::Opening(attempt) = std::mem::replace(&mut *state, State::Closed) {
            attempt.finish("locked");
        }
    }
    pub(super) fn require_vault(&self) -> Result<()> {
        if self.unlock_vault(false) == "ready" {
            Ok(())
        } else {
            Err(Error::KeyStore)
        }
    }
    pub(super) fn stamp(&self) -> Result<Stamp> {
        let guard = lock(&self.vault.state)?;
        let State::Ready(session) = &*guard else {
            return Err(Error::KeyStore);
        };
        Ok(Stamp {
            version: 1,
            vault_id: session.id,
        })
    }
    fn with_vault<T>(
        &self,
        action: impl FnOnce(&mut Session, &Path, &mut format::File) -> Result<T>,
    ) -> Result<T> {
        let mut state = lock(&self.vault.state)?;
        let State::Ready(session) = &mut *state else {
            return Err(Error::KeyStore);
        };
        let path = self.root.join(VAULT);
        let result = (|| {
            if !exists(&self.root, true)? {
                return Err(BAD);
            }
            let mut data = session.load(&path)?;
            action(session, &path, &mut data)
        })();
        if matches!(
            result,
            Err(Error::InvalidData | Error::UnsafePath | Error::DurabilityUncertain)
        ) {
            *state = State::Recovery;
        }
        result
    }
    /// A key for workspace MCP files, derived from the master so no second OS entry or prompt
    /// is needed. The vault ID tells files from another computer apart from damaged ones.
    pub(crate) fn mcp_key(&self) -> Result<(Uuid, Zeroizing<[u8; 32]>)> {
        self.derive_file_key(&[b"zonecode/mcp/servers/v1"])
    }
    /// A separate purpose and a fixed-length, native project identity. No prompt or new OS entry.
    pub(super) fn project_credential_key(
        &self,
        project: Uuid,
    ) -> Result<(Uuid, Zeroizing<[u8; 32]>)> {
        self.derive_file_key(&[b"zonecode/project-credentials/v1", project.as_bytes()])
    }
    fn derive_file_key(&self, info: &[&[u8]]) -> Result<(Uuid, Zeroizing<[u8; 32]>)> {
        use ring::hkdf::{HKDF_SHA256, Salt};
        self.vault_open()?;
        let state = lock(&self.vault.state)?;
        let State::Ready(session) = &*state else {
            return Err(Error::KeyStore);
        };
        let mut key = Zeroizing::new([0; 32]);
        Salt::new(HKDF_SHA256, session.id.as_bytes())
            .extract(&session.key)
            .expand(info, HKDF_SHA256)
            .and_then(|okm| okm.fill(&mut *key))
            .map_err(|_| Error::KeyStore)?;
        Ok((session.id, key))
    }
    /// The startup worker already unlocked this profile. Never prompt while inspecting
    /// tools, and never interpret a locked or damaged vault as a fresh install.
    pub(crate) fn runtime_seal(&self) -> Result<Option<(Uuid, [u8; 32])>> {
        self.with_vault(|s, _, file| {
            let Some(binding) = file.runtime()? else {
                return Ok(None);
            };
            let digest = file.open(&s.key, binding)?;
            Ok(Some((
                binding.entry,
                digest.as_slice().try_into().map_err(|_| BAD)?,
            )))
        })
    }

    /// Publish the selected set and its receipt together, only after staging has
    /// completed. Keep the previous selection on a pre-publication failure.
    pub(crate) fn save_runtime_seal(
        &self,
        previous: Option<Uuid>,
        id: Uuid,
        digest: &[u8; 32],
    ) -> Result<()> {
        self.with_vault(|s, path, file| {
            let current = file.runtime()?;
            if current.map(|b| b.entry) != previous || previous == Some(id) || id.is_nil() {
                return Err(Error::StaleRevision);
            }
            let binding = Binding::runtime(s.id, id);
            // Seal before retiring the old record, including its nonce in collision checks.
            file.insert(&s.key, binding, digest)?;
            if let Some(old) = current {
                file.remove(old)?;
            }
            s.commit(path, file, false)?;
            let saved = s.load(path)?;
            if saved.runtime()?.map(|b| b.entry) != Some(id)
                || saved.open(&s.key, binding)?.as_slice() != digest
            {
                return Err(BAD);
            }
            Ok(())
        })
    }

    pub(super) fn vault_save(&self, b: Binding, key: &[u8]) -> Result<()> {
        self.with_vault(|s, path, file| {
            file.insert(&s.key, b, key)?;
            s.commit(path, file, false)?;
            if s.load(path)?.open(&s.key, b)?.as_slice() != key {
                return Err(BAD);
            }
            Ok(())
        })
    }
    pub(super) fn vault_read(&self, b: Binding) -> Result<Key> {
        // The caller may already own the cloud writer. Never reacquire a
        // catalog lock from here. A late reader of a retired snapshot must not
        // lock the whole vault or use the replacement's key.
        self.with_vault(|s, _, file| {
            if s.retired.contains(&b.entry) {
                return Err(Error::StaleRevision);
            }
            file.open(&s.key, b)
        })
    }
    pub(super) fn vault_remove(&self, b: Binding) -> Result<()> {
        self.with_vault(|s, path, file| {
            file.remove(b)?;
            // The configuration has already stopped referencing this entry.
            // Revocation takes effect even if disk cleanup has to wait.
            s.retired.insert(b.entry);
            s.commit(path, file, false)
        })
    }
}
