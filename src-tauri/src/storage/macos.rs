//! macOS: one CFPreferences application domain, separate Keychain generic passwords.
use super::{Error, Result};
use core_foundation::{
    base::{CFType, TCFType},
    string::CFString,
};
use core_foundation_sys::preferences::{
    CFPreferencesAppSynchronize, CFPreferencesCopyAppValue, CFPreferencesSetAppValue,
};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

/// Read only the designated preference. A corrupt value must not be treated as a first launch.
pub(super) fn read_preference(domain: &str, key: &str) -> Result<Option<String>> {
    let app = CFString::new(domain);
    let name = CFString::new(key);
    // SAFETY: both CFStrings remain alive through the call. Copy returns a retained value or null.
    let raw =
        unsafe { CFPreferencesCopyAppValue(name.as_concrete_TypeRef(), app.as_concrete_TypeRef()) };
    if raw.is_null() {
        return Ok(None);
    }
    // SAFETY: take ownership exactly once and check the dynamic type before converting it.
    let value = unsafe { CFType::wrap_under_create_rule(raw) };
    value
        .downcast::<CFString>()
        .map(|s| Some(s.to_string()))
        .ok_or(Error::Preferences)
}

/// Persist one property-list string. None removes just this key, used for isolated test cleanup.
pub(super) fn write_preference(domain: &str, key: &str, value: Option<&str>) -> Result<()> {
    let app = CFString::new(domain);
    let name = CFString::new(key);
    let text = value.map(CFString::new);
    let raw = text.as_ref().map_or(std::ptr::null(), |s| s.as_CFTypeRef());
    // SAFETY: all arguments remain live through synchronization. Null is the documented removal value.
    let saved = unsafe {
        CFPreferencesSetAppValue(name.as_concrete_TypeRef(), raw, app.as_concrete_TypeRef());
        CFPreferencesAppSynchronize(app.as_concrete_TypeRef())
    };
    if saved == 0 {
        Err(Error::Preferences)
    } else {
        Ok(())
    }
}

// Share a single *in-progress* Keychain decision between concurrent consumers of
// the same item. No access survives the flight: a new request still consults macOS,
// including after a lock, deletion or denial. Never edit an item's access controls.
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use zeroize::Zeroizing;

type Read = OnceLock<Result<Zeroizing<Vec<u8>>>>;
type Item = (String, String);
static READING: LazyLock<Mutex<HashMap<Item, Arc<Read>>>> = LazyLock::new(Default::default);

fn flight(item: &Item) -> Result<Arc<Read>> {
    let mut reads = READING.lock().map_err(|_| Error::KeyStore)?;
    Ok(reads.entry(item.clone()).or_default().clone())
}

fn resolve(
    item: &Item,
    read: Arc<Read>,
    load: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    // No map lock while the user is interacting with SecurityAgent. Coalesce denial
    // as well as success; one failed attempt must not produce a chain of dialogs.
    let value = read.get_or_init(|| load().map(Zeroizing::new));
    let mut reads = READING.lock().map_err(|_| Error::KeyStore)?;
    if reads.get(item).is_some_and(|v| Arc::ptr_eq(&read, v)) {
        reads.remove(item);
    }
    value.as_ref().map(|v| v.to_vec()).map_err(|e| *e)
}

fn invalidate(service: &str, account: &str) {
    if let Ok(mut reads) = READING.lock() {
        reads.remove(&(service.to_owned(), account.to_owned()));
    }
}

/// Write only the matching service/account entry; never pass secret material to a shell.
pub(super) fn put_secret(service: &str, account: &str, bytes: &[u8]) -> Result<()> {
    let result = set_generic_password(service, account, bytes).map_err(|_| Error::KeyStore);
    invalidate(service, account);
    result
}

/// Resolve only the exact app-owned item; update receipts always get an independent read.
pub(super) fn get_secret(service: &str, account: &str) -> Result<Vec<u8>> {
    let load = || get_generic_password(service, account).map_err(|_| Error::KeyStore);
    if !account.starts_with("provider/") && !account.starts_with("cloud/") {
        return load();
    }
    let item = (service.to_owned(), account.to_owned());
    resolve(&item, flight(&item)?, load)
}

/// Delete one exact Keychain item without exposing the platform's error details.
pub(super) fn remove_secret(service: &str, account: &str) -> Result<()> {
    let result = delete_generic_password(service, account).map_err(|_| Error::KeyStore);
    invalidate(service, account);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_reads_share_only_the_inflight_decision() {
        let id = uuid::Uuid::new_v4().to_string();
        let item = ("fixture".into(), id.clone());
        let first = flight(&item).unwrap();
        let second = flight(&item).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(resolve(&item, first, || Ok(vec![1])).unwrap(), vec![1]);
        let next = flight(&item).unwrap();
        assert!(!Arc::ptr_eq(&second, &next));
        assert_eq!(
            resolve(&item, second, || panic!("second prompt")).unwrap(),
            vec![1]
        );
        let denied = flight(&item).unwrap();
        assert_eq!(
            resolve(&item, next, || Err(Error::KeyStore)),
            Err(Error::KeyStore)
        );
        assert_eq!(
            resolve(&item, denied, || panic!("retried denial")),
            Err(Error::KeyStore)
        );
        let stale = flight(&item).unwrap();
        invalidate("fixture", &id);
        let current = flight(&item).unwrap();
        assert!(!Arc::ptr_eq(&stale, &current));
        assert_eq!(resolve(&item, current, || Ok(vec![2])).unwrap(), vec![2]);
        assert!(!READING.lock().unwrap().contains_key(&item));
    }
}
