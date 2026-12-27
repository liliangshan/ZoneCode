//! File-backed UI preferences and system-only secret storage.
use super::{Error, Result, SCHEMA, Store, atomic, exists, lock, read};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;
use zeroize::Zeroizing;

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
pub(super) mod platform;

/// Use a distinct test domain, even for integration checks that exercise the real OS APIs.
#[cfg(test)]
pub(super) const DOMAIN: &str = "dev.zonecode.desktop.storage-tests";
#[cfg(not(test))]
pub(super) const DOMAIN: &str = "dev.zonecode.desktop";
const PREFERENCES: &str = "preferences.json";
const SETUP: &str = "setup.json";
const LAST_WORKSPACE: &str = "last-workspace.json";
const REMOTE_OFFICE: &str = "remote-office.json";
/// Accounts and computers whose choice is kept. An older one is dropped, which only means that it connects again.
const CHOICES: usize = 64;

/// UI selection only. No paths, history, queue handles or execution rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceLocation {
    pub project_id: Uuid,
    pub chat_area: super::Area,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkspaceFile {
    schema_version: u32,
    target: WorkspaceLocation,
}

/// The connections that the user ended by hand, each under an opaque digest of account, service and computer. Losing the
/// network or closing the application never writes here.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemoteOffice {
    schema_version: u32,
    paused: Vec<String>,
}

/// Non-sensitive setup state, kept separate so ordinary UI preference writes cannot reset onboarding.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Setup {
    pub project_id: Option<Uuid>,
    pub mode: Option<Usage>,
    pub finished: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<crate::runtime::environment::Region>,
    /// Legacy only. The private installer ignores all external paths.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cli: Option<std::path::PathBuf>,
}

/// Select a new local configuration or reuse compatible settings from a user-selected export.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Usage {
    Local,
    Import,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetupFile {
    schema_version: u32,
    setup: Setup,
}

/// Fixed actions are independent of both UI translations and the active project.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shortcut {
    Send,
    Stop,
    SwitchProject,
    SwitchArea,
    Settings,
}

/// Whether the model may give a website files from outside the project without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Upload {
    #[default]
    Ask,
    Allow,
}

/// Non-sensitive global settings. Optional language means follow the system until explicitly selected.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    pub schema_version: u32,
    pub theme: String,
    pub language: Option<String>,
    pub size: String,
    pub ui_font: String,
    pub chat_font: String,
    pub startup: bool,
    pub finished: bool,
    pub question: bool,
    pub authorization: bool,
    #[serde(default)]
    pub browser_upload: Upload,
    #[serde(default)]
    pub shortcuts: BTreeMap<Shortcut, String>,
}

impl Preferences {
    /// Accept only values understood by the desktop UI, never a free-form configuration payload.
    fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA {
            return Err(Error::UnsupportedVersion);
        }
        let font = |value: &str| matches!(value, "system" | "mono" | "serif" | "sans");
        if !matches!(self.theme.as_str(), "system" | "light" | "dark")
            || !matches!(
                self.language.as_deref(),
                None | Some("zh-cn" | "zh-tw" | "en" | "fr" | "de" | "ko" | "ja")
            )
            || !matches!(self.size.as_str(), "small" | "normal" | "large" | "largest")
            || !font(&self.ui_font)
            || !(self.chat_font == "inherit" || font(&self.chat_font))
        {
            return Err(Error::InvalidData);
        }
        Ok(())
    }
}

impl Store {
    fn profile_value<T: serde::de::DeserializeOwned>(&self, file: &str) -> Result<Option<T>> {
        let path = self.root.join(file);
        if !exists(&self.root, true)? {
            return Err(Error::UnsafePath);
        }
        if !exists(&path, false)? {
            return Ok(None);
        }
        read(&path).map(Some)
    }

    fn save_value(&self, file: &str, value: &impl Serialize, replace: bool) -> Result<()> {
        let path = self.root.join(file);
        let staged = atomic::json(&path, value)?;
        if replace {
            staged.replace()
        } else {
            staged.create()
        }
    }

    pub fn last_workspace(&self) -> Result<Option<WorkspaceLocation>> {
        let Some(saved) = self.profile_value::<WorkspaceFile>(LAST_WORKSPACE)? else {
            return Ok(None);
        };
        let p = self.project(saved.target.project_id)?;
        Ok(
            (p.state == super::ProjectState::Open && !p.removed && p.closing.is_none())
                .then_some(saved.target),
        )
    }

    /// Navigation is independent of both area snapshots and general preference saves.
    pub fn remember_workspace(&self, target: WorkspaceLocation) -> Result<()> {
        let _writer = lock(&self.preferences)?;
        let p = self.project(target.project_id)?;
        if p.state != super::ProjectState::Open || p.removed || p.closing.is_some() {
            return Err(Error::StaleRevision);
        }
        let previous = self.profile_value::<WorkspaceFile>(LAST_WORKSPACE)?;
        if previous
            .as_ref()
            .is_some_and(|saved| saved.target == target)
        {
            return Ok(());
        }
        self.save_value(
            LAST_WORKSPACE,
            &WorkspaceFile {
                schema_version: SCHEMA,
                target,
            },
            previous.is_some(),
        )
    }

    fn remote_office(&self) -> Result<Option<RemoteOffice>> {
        let saved = self.profile_value::<RemoteOffice>(REMOTE_OFFICE)?;
        match &saved {
            Some(value) if value.schema_version != SCHEMA => Err(Error::UnsupportedVersion),
            _ => Ok(saved),
        }
    }

    /// Whether the user ended this connection and has not resumed it.
    pub(crate) fn office_paused(&self, owner: &str) -> Result<bool> {
        let saved = self.remote_office()?;
        Ok(saved.is_some_and(|value| value.paused.iter().any(|p| p == owner)))
    }

    /// Remember the choice. An unreadable file is replaced only by an explicit choice, never by looking at it.
    pub(crate) fn pause_office(&self, owner: &str, pause: bool) -> Result<()> {
        let _writer = lock(&self.preferences)?;
        let saved = self.remote_office();
        let damaged = matches!(saved, Err(Error::InvalidData));
        let mut paused = match saved {
            Err(Error::InvalidData) => Vec::new(),
            other => other?.map_or_else(Vec::new, |value| value.paused),
        };
        if !damaged && pause == paused.iter().any(|p| p == owner) {
            return Ok(());
        }
        paused.retain(|p| p != owner);
        if pause {
            paused.push(owner.into());
        }
        let outdated = paused.len().saturating_sub(CHOICES);
        paused.drain(..outdated);
        let value = RemoteOffice {
            schema_version: SCHEMA,
            paused,
        };
        let existing = exists(&self.root.join(REMOTE_OFFICE), false)?;
        self.save_value(REMOTE_OFFICE, &value, existing)
    }

    pub fn load_preferences(&self) -> Result<Option<Preferences>> {
        let saved = self.profile_value::<Preferences>(PREFERENCES)?;
        if let Some(value) = &saved {
            value.validate()?;
        }
        Ok(saved)
    }

    pub fn save_preferences(&self, value: &Preferences) -> Result<()> {
        let _writer = lock(&self.preferences)?;
        value.validate()?;
        self.save_value(PREFERENCES, value, self.load_preferences()?.is_some())
    }

    pub fn load_setup(&self) -> Result<Option<Setup>> {
        Ok(self.profile_value::<SetupFile>(SETUP)?.map(|row| row.setup))
    }

    pub fn save_setup(&self, value: &Setup) -> Result<()> {
        let _writer = lock(&self.preferences)?;
        let row = SetupFile {
            schema_version: SCHEMA,
            setup: Setup {
                cli: None,
                ..value.clone()
            },
        };
        self.save_value(SETUP, &row, self.load_setup()?.is_some())
    }
}

/// Native-only office secrets. Preferences contain a random pointer, never an email, session or
/// computer credential. A missing pointer is a signed-out state; a locked vault is not.
pub(crate) struct OfficeVault;

impl OfficeVault {
    /// Read one validated vault pointer. Never enumerate credentials or look in model settings.
    fn pointer(key: &str) -> Result<Option<Uuid>> {
        platform::read_preference(DOMAIN, key)?
            .map(|s| Uuid::parse_str(&s).map_err(|_| Error::Preferences))
            .transpose()
    }

    /// Retrieve an app-owned session or machine proof into a short-lived zeroizing buffer.
    pub(crate) fn read(key: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        Self::pointer(key)?
            .map(|id| platform::get_secret(DOMAIN, &format!("office/{id}")).map(Zeroizing::new))
            .transpose()
    }

    /// Publish only after the secure write succeeds. A failed preference write preserves the old reference.
    pub(crate) fn replace(key: &str, bytes: Option<&[u8]>) -> Result<()> {
        let old = Self::pointer(key)?;
        let next = bytes.map(|_| Uuid::new_v4());
        if let (Some(id), Some(bytes)) = (next, bytes) {
            platform::put_secret(DOMAIN, &format!("office/{id}"), bytes)?;
        }
        if let Err(error) =
            platform::write_preference(DOMAIN, key, next.map(|id| id.to_string()).as_deref())
        {
            if let Some(id) = next {
                let _ = platform::remove_secret(DOMAIN, &format!("office/{id}"));
            }
            return Err(error);
        }
        if let Some(id) = old {
            let _ = platform::remove_secret(DOMAIN, &format!("office/{id}"));
        }
        Ok(())
    }
}

/// Only random identifiers are JSON-serializable. The service namespace is never supplied by a caller.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CredentialRef {
    provider_id: Uuid,
    entry_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vault: Option<super::vault::Stamp>,
}

impl CredentialRef {
    pub(super) fn new(store: &Store, provider_id: Uuid) -> Result<Self> {
        Ok(Self {
            provider_id,
            entry_id: Uuid::new_v4(),
            vault: Some(store.stamp()?),
        })
    }
    pub(super) fn belongs_to(self, id: Uuid) -> bool {
        self.provider_id == id && !self.entry_id.is_nil()
    }
    pub(super) fn current(self) -> bool {
        self.vault.is_some()
    }
    pub(super) fn bind(self, scope: super::vault::Scope) -> Result<super::vault::Binding> {
        if !self.belongs_to(scope.owner) {
            return Err(Error::InvalidReference);
        }
        self.vault
            .ok_or(Error::KeyStore)?
            .bind(self.entry_id, scope)
    }
    pub(super) fn remove(self, store: &Store, scope: super::vault::Scope) -> Result<()> {
        if !self.current() {
            return Ok(());
        }
        store.vault_remove(self.bind(scope)?)
    }
}

impl Store {
    pub(crate) fn provider_key(
        &self,
        provider: &super::Provider,
    ) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let Some(reference) = provider.credential_ref else {
            return Ok(None);
        };
        let b = reference.bind(provider.scope())?;
        self.require_vault()?;
        self.vault_read(b).map(Some)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::*;
    /// Unsupported hosts must never fall back to file storage.
    pub fn read_preference(_: &str, _: &str) -> Result<Option<String>> {
        Err(Error::Preferences)
    }
    /// Report unsupported persistence rather than simulating a save.
    pub fn write_preference(_: &str, _: &str, _: Option<&str>) -> Result<()> {
        Err(Error::Preferences)
    }
    /// Do not write secrets on unsupported systems.
    pub fn put_secret(_: &str, _: &str, _: &[u8]) -> Result<()> {
        Err(Error::KeyStore)
    }
    /// Do not search environment variables for a missing vault.
    pub fn get_secret(_: &str, _: &str) -> Result<Vec<u8>> {
        Err(Error::KeyStore)
    }
    /// There is no vault to remove the entry from on this platform.
    pub fn remove_secret(_: &str, _: &str) -> Result<()> {
        Err(Error::KeyStore)
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    /// Test only file-backed preferences, in a disposable profile.
    #[test]
    fn preference_roundtrip() {
        let value = Preferences {
            schema_version: SCHEMA,
            theme: "dark".into(),
            language: Some("zh-tw".into()),
            size: "large".into(),
            ui_font: "sans".into(),
            chat_font: "mono".into(),
            startup: false,
            finished: true,
            question: false,
            authorization: true,
            browser_upload: Upload::Allow,
            shortcuts: BTreeMap::from([(Shortcut::Send, "Enter".into())]),
        };
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path()).unwrap();
        assert!(store.load_preferences().unwrap().is_none());
        store.save_preferences(&value).unwrap();
        drop(store);
        let reopened = Store::open(tmp.path()).unwrap();
        assert!(reopened.load_preferences().unwrap().as_ref() == Some(&value));
    }

    #[test]
    fn vault_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(tmp.path()).unwrap();
        let id = Uuid::new_v4();
        store
            .add_provider(super::super::ProviderInput {
                id,
                name: "Test".into(),
                protocol: super::super::Protocol::Anthropic,
                models: vec![],
            })
            .unwrap();
        let secret = Zeroizing::new(Uuid::new_v4().to_string());
        store
            .set_provider_credential(id, secret.as_bytes())
            .unwrap();
        let provider = store.catalog().unwrap().providers.remove(0);
        assert!(store.provider_key(&provider).unwrap().unwrap().as_slice() == secret.as_bytes());
        for file in [
            "models/providers.json",
            "models/models.json",
            "credentials.enc",
            "credentials.owner",
        ] {
            assert!(
                !std::fs::read(tmp.path().join(file))
                    .unwrap()
                    .windows(secret.len())
                    .any(|b| b == secret.as_bytes())
            );
        }
    }
}
