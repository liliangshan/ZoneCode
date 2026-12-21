//! One native catalog for all projects. Reading the list does not open the vault.
mod objects;
mod relay;
mod sign;
#[cfg(test)]
mod tests;
use super::{
    Error, SCHEMA, Store, atomic, exists, lock, read,
    vault::{Binding, Scope, Stamp},
};
pub(crate) use relay::{Admission, Transfer};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
    time::{Duration, Instant},
};
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "INVALID";
const KEYS: &str = "KEYS";
const DISK: &str = "STORAGE";
const STALE: &str = "CONFLICT";
const NETWORK: &str = "NETWORK";
const VERIFY: &str = "VERIFY";
const TIMEOUT: &str = "TIMEOUT";
fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Default)]
pub(super) struct State {
    writer: Mutex<Option<Proof>>,
    testing: Mutex<Option<(Uuid, tokio::sync::oneshot::Sender<()>)>>,
    // The profile lease is unique to this process. Serialize only equal hash stripes.
    flights: [tokio::sync::Mutex<()>; 16],
    links: Mutex<HashMap<String, relay::Link>>,
}
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum Kind {
    AwsS3,
    TencentCos,
    AliyunOss,
    S3Compatible,
}
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Failure {
    Inline,
    Stop,
}
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
enum Access {
    Public,
    Signed,
}
#[derive(Deserialize, Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    name: String,
    kind: Kind,
    region: String,
    bucket: String,
    prefix: String,
    endpoint: String,
    path_style: bool,
    ttl: u32,
    on_failure: Failure,
}
impl Config {
    fn validate(&self) -> Result<()> {
        fn label(v: &str) -> bool {
            !v.is_empty()
                && v.len() <= 63
                && !v.starts_with('-')
                && !v.ends_with('-')
                && v.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        }
        let b = &self.bucket;
        if self.name.is_empty()
            || self.name.trim() != self.name
            || self.name.chars().count() > 64
            || self.name.chars().any(char::is_control)
            || !(3..=63).contains(&b.len())
            || !b.split('.').all(label)
            || b.parse::<std::net::IpAddr>().is_ok()
            || !label(&self.region)
            || !(10..=1440).contains(&self.ttl)
            || self.prefix.len() > 256
            || !self.prefix.ends_with('/')
            || !self.prefix[..self.prefix.len() - 1].split('/').all(|v| {
                !v.is_empty()
                    && !v.starts_with('.')
                    && v.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            })
            || (self.kind != Kind::S3Compatible && (!self.endpoint.is_empty() || self.path_style))
        {
            return Err(INVALID);
        }
        match self.kind {
            Kind::TencentCos
                if b.contains('.')
                    || !b.rsplit_once('-').is_some_and(|(_, n)| {
                        !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
                    }) =>
            {
                return Err(INVALID);
            }
            Kind::AliyunOss
                if !self.region.starts_with("oss-")
                    || self.region.ends_with("-internal")
                    || b.contains('.') =>
            {
                return Err(INVALID);
            }
            Kind::S3Compatible => {
                let url = url::Url::parse(&self.endpoint).map_err(|_| INVALID)?;
                let host = url.domain().ok_or(INVALID)?;
                if url.scheme() != "https"
                    || url.port() == Some(0)
                    || url.origin().ascii_serialization() != self.endpoint
                    || host.len() > 253
                    || !host.contains('.')
                    || !host.split('.').all(label)
                    || matches!(
                        host.rsplit('.').next(),
                        Some("localhost" | "local" | "internal" | "home" | "lan" | "localdomain")
                    )
                    || (b.contains('.') && !self.path_style)
                {
                    return Err(INVALID);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn target(&self) -> String {
        sign::sha(
            &serde_json::to_vec(&(
                self.kind,
                &self.region,
                &self.bucket,
                &self.prefix,
                &self.endpoint,
                self.path_style,
            ))
            .expect("scalar fields"),
        )
    }
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Keys {
    access: String,
    secret: String,
    token: String,
    expires: Option<i64>,
}
impl Drop for Keys {
    fn drop(&mut self) {
        self.access.zeroize();
        self.secret.zeroize();
        self.token.zeroize();
    }
}
impl Keys {
    fn check(&self) -> Result<()> {
        if self.access.is_empty()
            || self.access.len() > 256
            || !self
                .access
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
            || self.secret.is_empty()
            || self.secret.len() > 1024
            || self.token.len() > 16384
            || !self
                .secret
                .bytes()
                .chain(self.token.bytes())
                .all(|c| c.is_ascii_graphic())
            || self.token.is_empty() != self.expires.is_none()
            || self.expires.is_some_and(|n| n <= now() + 60)
        {
            Err(KEYS)
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Profile {
    id: Uuid,
    config: Config,
    credential: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vault: Option<Stamp>,
    access: Option<Access>,
    #[serde(default)]
    revoked: bool,
    expires: Option<i64>,
}
impl Profile {
    fn binding(&self) -> Result<Option<Binding>> {
        self.vault
            .map(|v| {
                v.bind(
                    self.credential.ok_or(KEYS)?,
                    Scope::cloud(self.id, &self.config.target()),
                )
                .map_err(|_| KEYS)
            })
            .transpose()
    }
    fn legacy(&self) -> bool {
        self.credential.is_some() && self.vault.is_none()
    }
    fn ready(&self) -> bool {
        !self.revoked
            && self.vault.is_some()
            && self.credential.is_some()
            && self.access.is_some()
            && self.expires.is_none_or(|n| n > now() + 60)
    }
    fn keys(&self, store: &Store) -> Result<Keys> {
        let raw = store
            .vault_read(self.binding()?.ok_or(KEYS)?)
            .map_err(|_| KEYS)?;
        let (owner, target, access, keys): (Uuid, String, Option<Access>, Keys) =
            serde_json::from_slice(&raw).map_err(|_| KEYS)?;
        if owner != self.id
            || target != self.config.target()
            || access != self.access
            || keys.expires != self.expires
        {
            return Err(KEYS);
        }
        keys.check()?;
        Ok(keys)
    }
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Catalog {
    schema_version: u32,
    revision: Uuid,
    profiles: Vec<Profile>,
    active: Option<Uuid>,
    inline: HashSet<Uuid>,
}
impl Catalog {
    fn profile(&self, id: Uuid) -> Result<&Profile> {
        self.profiles.iter().find(|p| p.id == id).ok_or(STALE)
    }
    fn view(&self) -> View {
        View {
            revision: self.revision,
            profiles: self
                .profiles
                .iter()
                .map(|p| Row {
                    id: p.id,
                    config: p.config.clone(),
                    has_keys: p.vault.is_some(),
                    needs_key: p.legacy(),
                    access: if p.revoked || p.legacy() {
                        None
                    } else {
                        p.access
                    },
                    expires: p.expires,
                })
                .collect(),
            active: self.active,
            inline: self.inline.clone(),
            proof: None,
            access: None,
        }
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: Uuid,
    config: Config,
    has_keys: bool,
    needs_key: bool,
    access: Option<Access>,
    expires: Option<i64>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    revision: Uuid,
    profiles: Vec<Row>,
    active: Option<Uuid>,
    inline: HashSet<Uuid>,
    proof: Option<Uuid>,
    access: Option<Access>,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    id: Option<Uuid>,
    config: Config,
    keep: bool,
    keys: Option<Keys>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    List,
    Cancel { id: Uuid },
    Test { id: Uuid, draft: Draft },
    Save { draft: Draft, proof: Option<Uuid> },
    Remove { id: Uuid },
    Enable { id: Option<Uuid> },
    Inline { id: Uuid, enabled: bool },
}
impl Action {
    fn needs_vault(&self) -> bool {
        matches!(self, Action::Save { draft, .. } if draft.keys.is_some() || draft.keep)
            || matches!(self, Action::Enable { id: Some(_) })
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    revision: Option<Uuid>,
    action: Action,
}
struct Proof {
    token: Uuid,
    stamp: String,
    until: Instant,
    access: Access,
}
impl Draft {
    fn validate(&self, c: &Catalog) -> Result<()> {
        self.config.validate()?;
        let old = self.id.map(|id| c.profile(id)).transpose()?;
        if old.is_none() && c.profiles.len() >= 32 {
            return Err(INVALID);
        }
        if self.keep
            && (self.keys.is_some()
                || !old.is_some_and(|p| {
                    p.vault.is_some() && p.config.target() == self.config.target()
                }))
        {
            return Err(KEYS);
        }
        if let Some(keys) = &self.keys {
            keys.check()?
        }
        Ok(())
    }
    fn stamp(&self, c: &Catalog) -> Result<String> {
        let v = Zeroizing::new(serde_json::to_vec(&(c.revision, self)).map_err(|_| INVALID)?);
        Ok(sign::sha(&v))
    }
}
impl Store {
    pub(super) fn cloud_binding_refs(&self) -> super::Result<Vec<Binding>> {
        let _guard = lock(&self.cloud.writer)?;
        self.cloud_read()
            .map_err(|_| Error::InvalidData)?
            .profiles
            .iter()
            .filter_map(|p| p.binding().transpose())
            .collect::<Result<Vec<_>>>()
            .map_err(|_| Error::InvalidData)
    }
    fn cloud_read(&self) -> Result<Catalog> {
        let path = self.dir("models").map_err(|_| DISK)?.join("cloud.json");
        if !exists(&path, false).map_err(|_| DISK)? {
            return Ok(Catalog {
                schema_version: SCHEMA,
                revision: Uuid::nil(),
                profiles: vec![],
                active: None,
                inline: HashSet::new(),
            });
        }
        let c: Catalog = read(&path).map_err(|_| DISK)?;
        let mut ids = HashSet::new();
        if c.revision.is_nil() || c.profiles.len() > 32 {
            return Err(DISK);
        }
        for p in &c.profiles {
            p.config.validate()?;
            if p.id.is_nil() || !ids.insert(p.id) || (p.access.is_some() && p.credential.is_none())
            {
                return Err(DISK);
            }
        }
        if let Some(id) = c.active {
            let profile = c.profile(id)?;
            if profile.revoked || profile.access.is_none() {
                return Err(DISK);
            }
        }
        Ok(c)
    }
    fn cloud_publish(&self, c: &mut Catalog) -> super::Result<()> {
        let path = self.dir("models")?.join("cloud.json");
        let first = c.revision.is_nil();
        c.revision = Uuid::new_v4();
        let staged = atomic::json(&path, c)?;
        if first {
            staged.create()?
        } else {
            staged.replace()?
        }
        lock(&self.cloud.links)?.clear();
        Ok(())
    }
    fn cloud_commit(&self, cmd: Command) -> Result<View> {
        if cmd.action.needs_vault() {
            self.require_vault().map_err(|_| KEYS)?;
        }
        let mut receipt = lock(&self.cloud.writer).map_err(|_| DISK)?;
        let mut c = self.cloud_read()?;
        if matches!(cmd.action, Action::List) {
            return Ok(c.view());
        }
        if cmd.revision != Some(c.revision) {
            return Err(STALE);
        }
        let mut retire = None;
        let mut staged = None;
        match cmd.action {
            Action::Inline { id, enabled } => {
                if enabled {
                    c.inline.insert(id);
                } else {
                    c.inline.remove(&id);
                }
            }
            Action::Enable { id } => {
                if let Some(id) = id
                    && !c.profile(id)?.ready()
                {
                    return Err(KEYS);
                }
                c.active = id;
            }
            Action::Remove { id } => {
                retire = c.profile(id)?.binding()?;
                c.profiles.retain(|p| p.id != id);
                if c.active == Some(id) {
                    c.active = None;
                }
            }
            Action::Save { draft, proof } => {
                draft.validate(&c)?;
                let id = draft.id.unwrap_or_else(Uuid::new_v4);
                let old = draft.id.map(|id| c.profile(id)).transpose()?;
                let verified = if let Some(token) = proof {
                    let stamp = draft.stamp(&c)?;
                    Some(
                        receipt
                            .as_ref()
                            .filter(|r| {
                                r.token == token && r.until > Instant::now() && r.stamp == stamp
                            })
                            .ok_or(STALE)?
                            .access,
                    )
                } else {
                    None
                };
                let mut credential = old.and_then(|p| p.credential);
                let mut vault = old.and_then(|p| p.vault);
                if old.is_some_and(Profile::legacy) && draft.keys.is_none() {
                    return Err(KEYS);
                }
                let mut expires = old.and_then(|p| p.expires);
                let revoked = draft.keep && verified.is_none() && old.is_some_and(|p| p.revoked);
                let previous = old.and_then(|p| p.access);
                let access = verified.or(if draft.keep { previous } else { None });
                if !draft.keep || previous != access {
                    let keys = if draft.keep {
                        Some(old.ok_or(KEYS)?.keys(self)?)
                    } else {
                        draft.keys
                    };
                    retire = old.map(Profile::binding).transpose()?.flatten();
                    vault = None;
                    credential = None;
                    expires = None;
                    if let Some(keys) = keys {
                        let ref_id = Uuid::new_v4();
                        let value = Zeroizing::new(
                            serde_json::to_vec(&(id, draft.config.target(), access, &keys))
                                .map_err(|_| INVALID)?,
                        );
                        let stamp = self.stamp().map_err(|_| KEYS)?;
                        let b = stamp
                            .bind(ref_id, Scope::cloud(id, &draft.config.target()))
                            .map_err(|_| KEYS)?;
                        self.vault_save(b, &value).map_err(|_| KEYS)?;
                        staged = Some(b);
                        vault = Some(stamp);
                        credential = Some(ref_id);
                        expires = keys.expires;
                    }
                    if c.active == Some(id) {
                        c.active = None;
                    }
                }
                c.profiles.retain(|p| p.id != id);
                c.profiles.push(Profile {
                    id,
                    config: draft.config,
                    credential,
                    vault,
                    access,
                    revoked,
                    expires,
                });
            }
            _ => return Err(INVALID),
        }
        if let Err(e) = self.cloud_publish(&mut c) {
            if e != Error::DurabilityUncertain
                && let Some(id) = staged
            {
                let _ = self.vault_remove(id);
            }
            return Err(DISK);
        }
        *receipt = None;
        if let Some(id) = retire {
            self.vault_remove(id).map_err(|_| "RETIRED")?;
        }
        Ok(c.view())
    }
    async fn cloud_probe(&self, revision: Option<Uuid>, draft: Draft) -> Result<View> {
        if draft.keep {
            self.require_vault_async().await.map_err(|_| KEYS)?;
        }
        let (stamp, stored) = {
            let mut receipt = lock(&self.cloud.writer).map_err(|_| DISK)?;
            let c = self.cloud_read()?;
            if revision != Some(c.revision) {
                return Err(STALE);
            }
            *receipt = None;
            draft.validate(&c)?;
            let stored = if draft.keep {
                Some(c.profile(draft.id.ok_or(KEYS)?)?.keys(self)?)
            } else {
                None
            };
            (draft.stamp(&c)?, stored)
        };
        let keys = stored.as_ref().or(draft.keys.as_ref()).ok_or(KEYS)?;
        let result =
            tokio::time::timeout(Duration::from_secs(30), objects::test(&draft.config, keys))
                .await
                .unwrap_or(Err(TIMEOUT));
        let mut receipt = lock(&self.cloud.writer).map_err(|_| DISK)?;
        let mut c = self.cloud_read()?;
        if revision != Some(c.revision) {
            return Err(STALE);
        }
        if draft.keep
            && let Some(id) = draft.id
            && c.profile(id)?.access.is_some()
            && result.as_ref().ok() != c.profile(id)?.access.as_ref()
        {
            if c.active == Some(id) {
                c.active = None;
            }
            c.profiles
                .iter_mut()
                .find(|p| p.id == id)
                .ok_or(STALE)?
                .revoked = true;
            self.cloud_publish(&mut c).map_err(|_| DISK)?;
        }
        let access = result?;
        let mut view = c.view();
        let token = Uuid::new_v4();
        *receipt = Some(Proof {
            token,
            stamp: if revision == Some(c.revision) {
                stamp
            } else {
                draft.stamp(&c)?
            },
            until: Instant::now() + Duration::from_secs(600),
            access,
        });
        view.proof = Some(token);
        view.access = Some(access);
        Ok(view)
    }
    pub async fn cloud_settings(&self, cmd: Command) -> Result<View> {
        match cmd.action {
            Action::Cancel { id } => {
                let mut running = lock(&self.cloud.testing).map_err(|_| DISK)?;
                if running.as_ref().is_some_and(|p| p.0 == id)
                    && let Some((_, tx)) = running.take()
                {
                    let _ = tx.send(());
                }
                Ok(self.cloud_read()?.view())
            }
            Action::Test { id, draft } => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                {
                    let mut running = lock(&self.cloud.testing).map_err(|_| DISK)?;
                    if running.is_some() {
                        return Err("BUSY");
                    }
                    *running = Some((id, tx));
                }
                let result = tokio::select! {biased;
                    _ = rx => Err("CANCELLED"),
                    _ = self.vault_closed() => Err(KEYS),
                    result = self.cloud_probe(cmd.revision,draft) => result,
                };
                let mut running = lock(&self.cloud.testing).map_err(|_| DISK)?;
                if running.as_ref().is_some_and(|p| p.0 == id) {
                    *running = None;
                }
                result
            }
            _ if cmd.action.needs_vault() => {
                // Do not enqueue a writer while the OS authorization is pending.
                self.require_vault_async().await.map_err(|_| KEYS)?;
                self.vault_io(move |store| store.cloud_commit(cmd))
                    .await
                    .map_err(|_| DISK)?
            }
            _ => self.cloud_commit(cmd),
        }
    }
}
