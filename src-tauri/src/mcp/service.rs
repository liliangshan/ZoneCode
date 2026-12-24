//! The services of one workspace, encrypted as a whole in `.LLSOAI/zonecode-mcp/servers.enc`.
//! The model can write workspace files, so nothing here is used unless it authenticates.
use super::{
    catalog::{Budget, Catalog},
    search::common_fits,
    snapshot::Snapshot,
};
use crate::storage::{
    Area, Store,
    files::{Issue as FileIssue, mcp::Space},
};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;
use zeroize::Zeroizing;

const FILE: &str = "servers.enc";
const OLD: &str = "servers.old.enc";
const TOOLS: &str = "tools";
const MAGIC: &[u8; 5] = b"ZCMCP";
const FORMAT: u8 = 1;
const SCHEMA: u32 = 1;
const NONCE: usize = 12;
/// Magic, format and vault ID. Readable without the key, and authenticated with it.
const HEADER: usize = MAGIC.len() + 1 + 16;
const LIMIT: usize = 1024 * 1024;
const SNAPSHOT: usize = 32 * 1024 * 1024;
const SERVICES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Fault {
    /// Unlock the credential vault first.
    Locked,
    /// The project is closed, or the directory is a link or cannot be accessed.
    Unavailable,
    /// The file was changed outside ZoneCode, or is incomplete.
    Damaged,
    /// Written by a newer ZoneCode.
    Newer,
    /// Encrypted with the key of another computer or of a reset credential vault.
    Foreign,
    /// Another window or area saved first. Reload before editing again.
    Conflict,
    /// The label breaks the naming rules.
    Label,
    /// The label is already used in this workspace, ignoring case.
    Duplicate,
    Missing,
    /// Too many services or too much text.
    Limit,
    /// Enabling this would exceed the number or size of tools the model can be given.
    Budget,
    /// Writing failed. Reload to see what was saved.
    Storage,
}

impl From<FileIssue> for Fault {
    fn from(issue: FileIssue) -> Self {
        match issue {
            FileIssue::Conflict => Self::Conflict,
            FileIssue::Limit => Self::Damaged,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct State {
    pub enabled: bool,
    /// Which built-in template it started from. Display only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Digest of the snapshot file. An edited snapshot is not used.
    pub tools: String,
    /// Tools switched off one by one, by the service's own names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
    /// Offered directly even when the others have to be searched for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub common: Vec<String>,
    /// Chat areas that do not get this service.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<Area>,
}

/// Holds passwords. It has no Debug on purpose.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Config {
    schema_version: u32,
    /// Exactly what the user typed, including order and spacing.
    pub servers: BTreeMap<String, Box<RawValue>>,
    pub state: BTreeMap<String, State>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA,
            servers: BTreeMap::new(),
            state: BTreeMap::new(),
        }
    }
}

/// Identifies the exact saved file. Empty while nothing has been saved.
pub(crate) type Revision = String;

/// Also a file name and part of the tool name, on every platform.
pub(crate) fn valid_label(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    let device = matches!(&*lower, "con" | "prn" | "aux" | "nul")
        || (lower.len() == 4
            && (lower.starts_with("com") || lower.starts_with("lpt"))
            && lower.as_bytes()[3].is_ascii_digit());
    (1..=24).contains(&label.len())
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        && !label.contains("__")
        && !device
}

struct Cipher {
    vault: Uuid,
    key: LessSafeKey,
}

impl Cipher {
    fn new(store: &Store) -> Result<Self, Fault> {
        let (vault, key) = store.mcp_key().map_err(|_| Fault::Locked)?;
        let key = UnboundKey::new(&AES_256_GCM, &*key).map_err(|_| Fault::Locked)?;
        Ok(Self {
            vault,
            key: LessSafeKey::new(key),
        })
    }

    fn seal(&self, config: &Config) -> Result<Vec<u8>, Fault> {
        let mut body = Zeroizing::new(serde_json::to_vec(config).map_err(|_| Fault::Storage)?);
        if body.len() > LIMIT || config.servers.len() > SERVICES {
            return Err(Fault::Limit);
        }
        let mut out = MAGIC.to_vec();
        out.push(FORMAT);
        out.extend(self.vault.as_bytes());
        let mut nonce = [0; NONCE];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Fault::Storage)?;
        let tag = self
            .key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(&out),
                &mut body,
            )
            .map_err(|_| Fault::Storage)?;
        out.extend(nonce);
        out.extend(&*body);
        out.extend(tag.as_ref());
        Ok(out)
    }

    fn open(&self, data: &[u8]) -> Result<Config, Fault> {
        let rest = data.strip_prefix(MAGIC).ok_or(Fault::Damaged)?;
        match rest.first() {
            Some(&FORMAT) => {}
            Some(format) if *format > FORMAT => return Err(Fault::Newer),
            _ => return Err(Fault::Damaged),
        }
        let (header, rest) = data.split_at_checked(HEADER).ok_or(Fault::Damaged)?;
        if &header[MAGIC.len() + 1..] != self.vault.as_bytes() {
            return Err(Fault::Foreign);
        }
        let (nonce, body) = rest.split_at_checked(NONCE).ok_or(Fault::Damaged)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| Fault::Damaged)?;
        let mut body = Zeroizing::new(body.to_vec());
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(header), &mut body)
            .map_err(|_| Fault::Damaged)?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Version {
            schema_version: u32,
        }
        let version: Version = serde_json::from_slice(plain).map_err(|_| Fault::Damaged)?;
        if version.schema_version > SCHEMA {
            return Err(Fault::Newer);
        }
        let config: Config = serde_json::from_slice(plain).map_err(|_| Fault::Damaged)?;
        if !config.servers.keys().eq(config.state.keys())
            || !config.servers.keys().all(|label| valid_label(label))
        {
            return Err(Fault::Damaged);
        }
        Ok(config)
    }
}

pub(super) fn revision(data: &[u8]) -> Revision {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn read(space: &Space, cipher: &Cipher) -> Result<(Config, Revision), Fault> {
    // The sealed file is slightly larger than its contents.
    match space.read(None, FILE, LIMIT + 1024)? {
        Some(data) => Ok((cipher.open(&data)?, revision(&data))),
        None => Ok((Config::default(), Revision::new())),
    }
}

fn file(label: &str) -> String {
    format!("{label}.json")
}

/// No file is created and no service is started by looking.
pub(crate) fn load(store: &Store, project: Uuid) -> Result<(Config, Revision), Fault> {
    let cipher = Cipher::new(store)?;
    store.mcp_space(project, |space| read(space, &cipher))?
}

/// The saved tools of one service, or None when the file no longer matches the configuration.
pub(crate) fn snapshot(
    store: &Store,
    project: Uuid,
    config: &Config,
    label: &str,
) -> Result<Option<Snapshot>, Fault> {
    let state = config.state.get(label).ok_or(Fault::Missing)?;
    let data = store.mcp_space(project, |space| {
        space.read(Some(TOOLS), &file(label), SNAPSHOT)
    })?;
    Ok(match data {
        Ok(Some(data)) => Snapshot::decode(&data, &state.tools),
        _ => None,
    })
}

/// The smaller of the two areas counts: both use the same tools.
pub(crate) fn budget(store: &Store, project: Uuid) -> Result<Budget, Fault> {
    store
        .normal_context(project)
        .map(Budget::of)
        .map_err(|_| Fault::Unavailable)
}

/// Current tools inside an open edit, before anything is written.
fn catalog(space: &Space, config: &Config) -> Catalog {
    Catalog::build(config, "", None, |label, state| {
        let data = space.read(Some(TOOLS), &file(label), SNAPSHOT).ok()??;
        Snapshot::decode(&data, &state.tools)
    })
}

/// Nothing is written unless the current file is readable and is the one the caller saw.
fn change(
    store: &Store,
    project: Uuid,
    expected: &str,
    edit: impl FnOnce(&mut Config, &Space) -> Result<(), Fault>,
) -> Result<Revision, Fault> {
    let cipher = Cipher::new(store)?;
    store.mcp_space(project, |space| {
        let (mut config, current) = read(space, &cipher)?;
        if current != expected {
            return Err(Fault::Conflict);
        }
        edit(&mut config, space)?;
        let data = cipher.seal(&config)?;
        space.ignore()?;
        space.write(None, FILE, &data).map_err(|_| Fault::Storage)?;
        Ok(revision(&data))
    })?
}

pub(crate) struct Entry<'a> {
    pub label: &'a str,
    pub content: Box<RawValue>,
    pub preset: Option<String>,
    pub snapshot: &'a Snapshot,
}

/// Add a service, or replace an existing one with the same label. Call this only after the
/// service has started, listed its tools and stopped again.
pub(crate) fn put(
    store: &Store,
    project: Uuid,
    expected: &str,
    entry: Entry<'_>,
    replace: bool,
) -> Result<Revision, Fault> {
    let Entry {
        label,
        content,
        preset,
        snapshot,
    } = entry;
    if !valid_label(label) {
        return Err(Fault::Label);
    }
    let (data, digest) = snapshot.encode();
    if data.len() > SNAPSHOT {
        return Err(Fault::Limit);
    }
    let budget = budget(store, project)?;
    let mut before = None;
    let saved = change(store, project, expected, |config, space| {
        let taken = config
            .servers
            .keys()
            .any(|used| used.eq_ignore_ascii_case(label));
        let old = config.state.get(label);
        match (replace, old) {
            (false, _) if taken => return Err(Fault::Duplicate),
            (true, None) => return Err(Fault::Missing),
            _ => {}
        }
        // Tools the user switched off stay off while the service still offers them.
        let kept = |names: Option<&Vec<String>>| -> Vec<String> {
            let offered = |name: &&String| snapshot.tools.iter().any(|t| t.name == **name);
            names
                .into_iter()
                .flatten()
                .filter(offered)
                .cloned()
                .collect()
        };
        let disabled = kept(old.map(|old| &old.disabled));
        let common = kept(old.map(|old| &old.common));
        let state = State {
            enabled: old.is_none_or(|old| old.enabled),
            preset,
            tools: digest,
            disabled,
            common,
            off: old.map_or_else(Vec::new, |old| old.off.clone()),
        };
        config.servers.insert(label.to_owned(), content);
        config.state.insert(label.to_owned(), state);
        if config.servers.len() > SERVICES {
            return Err(Fault::Limit);
        }
        // Written first: the old configuration does not accept it, so a crash in between
        // only makes this service ask for a new test.
        before = space.read(Some(TOOLS), &file(label), SNAPSHOT).ok();
        space.ignore()?;
        space
            .write(Some(TOOLS), &file(label), &data)
            .map_err(|_| Fault::Storage)?;
        // New definitions can be larger. Too many common tools would hide all of them.
        if !common_fits(&catalog(space, config), budget)
            && let Some(state) = config.state.get_mut(label)
        {
            state.common.clear();
        }
        Ok(())
    });
    if saved.is_err()
        && let Some(before) = before
    {
        // The configuration was not saved, so its old snapshot has to come back.
        let _ = store.mcp_space(project, |space| match before {
            Some(data) => space.write(Some(TOOLS), &file(label), &data),
            None => space.remove(Some(TOOLS), &file(label)),
        });
    }
    saved
}

/// A start during a chat found other tools than the saved ones. Store the new list, unless
/// somebody has saved this service in the meantime.
pub(crate) fn renew(
    store: &Store,
    project: Uuid,
    label: &str,
    digest: &str,
    snapshot: &Snapshot,
) -> Result<Revision, Fault> {
    let (config, revision) = load(store, project)?;
    let state = config.state.get(label).ok_or(Fault::Missing)?;
    if state.tools != digest {
        return Err(Fault::Conflict);
    }
    let entry = Entry {
        label,
        content: config.servers.get(label).ok_or(Fault::Missing)?.clone(),
        preset: state.preset.clone(),
        snapshot,
    };
    put(store, project, &revision, entry, true)
}

/// Switch a service or single tools on and off.
pub(crate) fn set_state(
    store: &Store,
    project: Uuid,
    expected: &str,
    label: &str,
    enabled: bool,
    disabled: Vec<String>,
    common: Vec<String>,
) -> Result<Revision, Fault> {
    let budget = budget(store, project)?;
    change(store, project, expected, |config, space| {
        let before = catalog(space, config).common();
        let state = config.state.get_mut(label).ok_or(Fault::Missing)?;
        state.enabled = enabled;
        state.disabled = disabled;
        state.common = common;
        // Any number of tools can be enabled, only the common ones are limited. Switching
        // something off always works, even while still above the limit.
        let after = catalog(space, config);
        if after.common() > before && !common_fits(&after, budget) {
            return Err(Fault::Budget);
        }
        Ok(())
    })
}

/// One chat area of the workspace gets the service, or does not.
pub(crate) fn set_area(
    store: &Store,
    project: Uuid,
    expected: &str,
    label: &str,
    area: Area,
    enabled: bool,
) -> Result<Revision, Fault> {
    change(store, project, expected, |config, _| {
        let state = config.state.get_mut(label).ok_or(Fault::Missing)?;
        state.off.retain(|off| *off != area);
        if !enabled {
            state.off.push(area);
        }
        Ok(())
    })
}

pub(crate) fn remove(
    store: &Store,
    project: Uuid,
    expected: &str,
    label: &str,
) -> Result<Revision, Fault> {
    let saved = change(store, project, expected, |config, _| {
        config.state.remove(label).ok_or(Fault::Missing)?;
        config.servers.remove(label);
        Ok(())
    })?;
    // Without its configuration the snapshot is unused, so a leftover file is harmless.
    let _ = store.mcp_space(project, |space| space.remove(Some(TOOLS), &file(label)));
    Ok(saved)
}

/// After the user confirmed "clear and add again". Only for a file that cannot be used; the
/// unreadable one stays next to it under another name.
pub(crate) fn reset(store: &Store, project: Uuid) -> Result<(), Fault> {
    let cipher = Cipher::new(store)?;
    store.mcp_space(project, |space| match read(space, &cipher) {
        Err(Fault::Damaged | Fault::Newer | Fault::Foreign) => {
            space.rename(FILE, OLD).map_err(|_| Fault::Storage)
        }
        Err(fault) => Err(fault),
        Ok(_) => Err(Fault::Conflict),
    })?
}

#[cfg(test)]
mod tests;
