//! Only the randomly generated vault master is held by the operating system.
//! Never derive an account from an IPC argument or scan legacy service entries.
use super::{Uuid, Zeroizing};
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub(super) enum Issue {
    Missing,
    Denied,
    Unavailable,
    Other,
}
pub(super) type Key = Zeroizing<Vec<u8>>;
pub(super) trait Backend: Send + Sync {
    fn read(&self, id: Uuid) -> Result<Key, Issue>;
    fn create(&self, id: Uuid, key: &[u8]) -> Result<(), Issue>;
}
#[cfg(any(target_os = "macos", windows))]
#[cfg_attr(any(test, feature = "lifecycle-probe"), allow(dead_code))]
fn account(id: Uuid) -> String {
    format!("vault/master/v1/{id}")
}
#[cfg_attr(any(test, feature = "lifecycle-probe"), allow(dead_code))]
pub(super) struct Native;
#[cfg(target_os = "macos")]
impl Backend for Native {
    fn read(&self, id: Uuid) -> Result<Key, Issue> {
        // Use the same default keychain for creation and retrieval. Do not
        // search other keychains for a missing master.
        security_framework::os::macos::keychain::SecKeychain::default()
            .map_err(|_| Issue::Unavailable)?
            .find_generic_password(super::super::system::DOMAIN, &account(id))
            .map(|(password, _)| Zeroizing::new(password.as_ref().to_vec()))
            .map_err(|e| match e.code() {
                -25300 => Issue::Missing,
                -128 | -25293 | -25308 => Issue::Denied,
                -25291 | -25294 => Issue::Unavailable,
                _ => Issue::Other,
            })
    }
    fn create(&self, id: Uuid, key: &[u8]) -> Result<(), Issue> {
        // add, never set: a duplicate must not replace an existing master.
        security_framework::os::macos::keychain::SecKeychain::default()
            .map_err(|_| Issue::Unavailable)?
            .add_generic_password(super::super::system::DOMAIN, &account(id), key)
            .map_err(|e| match e.code() {
                -128 | -25293 | -25308 => Issue::Denied,
                -25291 | -25294 => Issue::Unavailable,
                _ => Issue::Other,
            })
    }
}
#[cfg(windows)]
impl Backend for Native {
    fn read(&self, id: Uuid) -> Result<Key, Issue> {
        use super::super::system::{DOMAIN, platform};
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_NO_SUCH_LOGON_SESSION, ERROR_NOT_FOUND,
        };
        platform::read_blob(DOMAIN, &account(id))
            .map(Zeroizing::new)
            .map_err(|e| match e {
                ERROR_NOT_FOUND => Issue::Missing,
                ERROR_CANCELLED | ERROR_ACCESS_DENIED => Issue::Denied,
                ERROR_NO_SUCH_LOGON_SESSION => Issue::Unavailable,
                _ => Issue::Other,
            })
    }
    fn create(&self, id: Uuid, key: &[u8]) -> Result<(), Issue> {
        // CredWrite is an upsert. Only a fresh UUID under the profile's exclusive
        // writer lease and an explicit ERROR_NOT_FOUND permit this write.
        use super::super::system::{DOMAIN, platform};
        match self.read(id) {
            Err(Issue::Missing) => {
                platform::put_secret(DOMAIN, &account(id), key).map_err(|_| Issue::Other)
            }
            Err(e) => Err(e),
            Ok(_) => Err(Issue::Other),
        }
    }
}
#[cfg(not(any(target_os = "macos", windows)))]
impl Backend for Native {
    fn read(&self, _: Uuid) -> Result<Key, Issue> {
        Err(Issue::Unavailable)
    }
    fn create(&self, _: Uuid, _: &[u8]) -> Result<(), Issue> {
        Err(Issue::Unavailable)
    }
}

#[cfg(any(test, feature = "lifecycle-probe"))]
#[derive(Default)]
pub(super) struct Memory {
    pub reads: std::sync::atomic::AtomicUsize,
    pub creates: std::sync::atomic::AtomicUsize,
    pub denied: std::sync::atomic::AtomicBool,
    pub keys: std::sync::Mutex<std::collections::HashMap<Uuid, Key>>,
}
#[cfg(any(test, feature = "lifecycle-probe"))]
impl Backend for Memory {
    fn read(&self, id: Uuid) -> Result<Key, Issue> {
        use std::sync::atomic::Ordering::SeqCst;
        self.reads.fetch_add(1, SeqCst);
        if self.denied.load(SeqCst) {
            return Err(Issue::Denied);
        }
        self.keys
            .lock()
            .unwrap()
            .get(&id)
            .cloned()
            .ok_or(Issue::Missing)
    }
    fn create(&self, id: Uuid, key: &[u8]) -> Result<(), Issue> {
        use std::{collections::hash_map::Entry, sync::atomic::Ordering::SeqCst};
        self.creates.fetch_add(1, SeqCst);
        if self.denied.load(SeqCst) {
            return Err(Issue::Denied);
        }
        let mut keys = self.keys.lock().unwrap();
        let Entry::Vacant(entry) = keys.entry(id) else {
            return Err(Issue::Other);
        };
        entry.insert(Zeroizing::new(key.to_vec()));
        Ok(())
    }
}
