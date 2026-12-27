//! Portable model settings only. No project, queue, credential reference or executable is serializable here.
use super::*;
use crate::storage::{Header, folder};
use std::io::Read;

const LIMIT: u64 = 2 * 1024 * 1024;
const FORMAT: &str = "zonecode.model-config";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PublicProvider {
    id: Uuid,
    name: String,
    protocol: Protocol,
    enabled: bool,
    base_url: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snapshot {
    format: String,
    schema_version: u32,
    providers: Vec<PublicProvider>,
    models: Vec<Model>,
    default_model_id: Option<Uuid>,
}

// The legacy fixture uses a single list with models nested inside the provider. Never
// infer the owner from a filename or treat a VS Code export as a ZoneCode backup.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Legacy {
    format: String,
    schema_version: u32,
    providers: Vec<LegacyProvider>,
    default_model_id: Option<Uuid>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacyProvider {
    id: Uuid,
    name: String,
    protocol: Protocol,
    base_url: Option<String>,
    models: Vec<LegacyModel>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LegacyModel {
    id: Uuid,
    name: String,
}

impl Snapshot {
    fn capture(data: &Catalog) -> Self {
        Self {
            format: FORMAT.into(),
            schema_version: SCHEMA,
            providers: data
                .providers
                .iter()
                .filter(|p| !p.removed)
                .map(|p| PublicProvider {
                    id: p.id,
                    name: p.name.clone(),
                    protocol: p.protocol,
                    base_url: p.base_url.clone(),
                    enabled: p.enabled,
                })
                .collect(),
            models: data
                .models
                .iter()
                .filter(|m| {
                    data.providers
                        .iter()
                        .any(|p| p.id == m.provider_id && !p.removed)
                })
                .cloned()
                .collect(),
            default_model_id: data.default_model_id,
        }
    }

    fn parse(bytes: &[u8]) -> Result<(Self, u64)> {
        let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::InvalidData)?;
        let snapshot = match header.schema_version {
            0 => {
                let old: Legacy = serde_json::from_slice(bytes).map_err(|_| Error::InvalidData)?;
                if old.format != FORMAT || old.schema_version != 0 {
                    return Err(Error::InvalidData);
                }
                let mut next = Self::capture(&Catalog::default());
                next.default_model_id = old.default_model_id;
                for p in old.providers {
                    next.providers.push(PublicProvider {
                        id: p.id,
                        name: p.name,
                        protocol: p.protocol,
                        base_url: p.base_url,
                        enabled: true,
                    });
                    next.models.extend(p.models.into_iter().map(|m| Model {
                        id: m.id,
                        provider_id: p.id,
                        model_id: m.name,
                        disabled: false,
                        settings: ModelSettings::legacy(),
                        enabled: true,
                    }));
                }
                next
            }
            1 => serde_json::from_slice(bytes).map_err(|_| Error::InvalidData)?,
            _ => return Err(Error::UnsupportedVersion),
        };
        snapshot.checked()?;
        Ok((snapshot, header.schema_version))
    }

    fn checked(&self) -> Result<()> {
        if self.format != FORMAT || self.schema_version != SCHEMA {
            return Err(Error::InvalidData);
        }
        let mut names = HashSet::new();
        let mut data = Catalog {
            models: self.models.clone(),
            default_model_id: self.default_model_id,
            ..Default::default()
        };
        for p in &self.providers {
            if p.id.is_nil()
                || import::label(&p.name)? != p.name
                || !names.insert(p.name.to_lowercase())
            {
                return Err(Error::InvalidName);
            }
            let base_url = p.base_url.as_deref().map(endpoint).transpose()?;
            data.providers.push(Provider {
                id: p.id,
                name: p.name.clone(),
                protocol: p.protocol,
                enabled: p.enabled,
                base_url,
                removed: false,
                credential_ref: None,
            });
        }
        for m in &data.models {
            if m.id.is_nil() || import::label(&m.model_id)? != m.model_id {
                return Err(Error::InvalidData);
            }
            if Some(m.id) == self.default_model_id {
                data.active_model(m.provider_id, &m.model_id)?;
            }
        }
        data.validate()
    }

    /// Stable identities cannot be reassigned. Keep later local entries so an area never loses its references.
    fn merge(self, mut data: Catalog) -> Result<Catalog> {
        for p in self.providers {
            let base_url = p.base_url.as_deref().map(endpoint).transpose()?;
            if let Some(current) = data.providers.iter_mut().find(|row| row.id == p.id) {
                if current.protocol != p.protocol || current.base_url != base_url {
                    return Err(Error::InvalidReference);
                }
                current.name = p.name;
                current.enabled = p.enabled;
                current.removed = false;
            } else {
                data.providers.push(Provider {
                    id: p.id,
                    name: p.name,
                    protocol: p.protocol,
                    enabled: p.enabled,
                    base_url,
                    removed: false,
                    credential_ref: None,
                });
            }
        }
        for m in self.models {
            if let Some(current) = data.models.iter_mut().find(|row| row.id == m.id) {
                if current.provider_id != m.provider_id || current.model_id != m.model_id {
                    return Err(Error::InvalidReference);
                }
                *current = m;
            } else {
                data.models.push(m);
            }
        }
        data.default_model_id = self.default_model_id;
        Self::capture(&data).checked()?;
        data.validate()?;
        Ok(data)
    }
}

/// Only a non-secret preview is returned to the renderer. The native side owns the parsed bytes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestorePlan {
    pub token: Uuid,
    pub source_version: u64,
    pub rows: Vec<ProviderRow>,
    #[serde(skip)]
    revision: Uuid,
    #[serde(skip)]
    prior_default: Option<Uuid>,
    #[serde(skip)]
    roles: String,
    #[serde(skip)]
    snapshot: Snapshot,
}

#[cfg(test)]
#[path = "tests/backup.rs"]
mod tests;

fn save_new(path: &Path, snapshot: &Snapshot) -> Result<()> {
    snapshot.checked()?;
    let bytes = serde_json::to_vec_pretty(snapshot).map_err(|_| Error::InvalidData)?;
    if bytes.len() as u64 >= LIMIT {
        return Err(Error::InvalidData);
    }
    atomic::stage(path, |out| {
        use std::io::Write;
        out.write_all(&bytes)?;
        out.write_all(b"\n")?;
        Ok(())
    })?
    .create()
}

impl Store {
    /// User exports are create-only, never overwrite source code, an existing backup or live storage.
    pub fn backup_config(&self, path: &Path) -> Result<()> {
        if !path.is_absolute()
            || path
                .extension()
                .is_none_or(|s| !s.eq_ignore_ascii_case("zcbackup"))
        {
            return Err(Error::UnsafePath);
        }
        let parent = path.parent().ok_or(Error::UnsafePath)?.canonicalize()?;
        if parent.starts_with(&self.root)
            || self
                .workspace_roots()?
                .iter()
                .any(|p| parent.starts_with(p))
        {
            return Err(Error::UnsafePath);
        }
        let _guard = lock(&self.catalog)?;
        let (_, data) = self.effective_catalog()?;
        save_new(
            &parent.join(path.file_name().ok_or(Error::UnsafePath)?),
            &Snapshot::capture(&data),
        )
    }

    pub fn config_backups(&self) -> Result<PathBuf> {
        folder(&self.dir("models")?, "backups")
    }

    /// Convert in memory and validate the complete join before creating any rollback file.
    pub fn preview_restore(&self, path: &Path) -> Result<RestorePlan> {
        if !path.is_absolute() || !exists(path, false)? {
            return Err(Error::UnsafePath);
        }
        let mut bytes = zeroize::Zeroizing::new(Vec::new());
        fs::File::open(path)?
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::InvalidData);
        }
        let (snapshot, source_version) = Snapshot::parse(&bytes)?;
        let _writer = lock(&self.projects)?;
        let _guard = lock(&self.catalog)?;
        let (revision, data) = self.effective_catalog()?;
        let prior_default = data.default_model_id;
        let restored = snapshot.models.iter().map(|m| m.id).collect();
        let mut merged = snapshot.merge(data)?;
        let roles = self.context_roles(&merged, None, true)?;
        merged.apply_roles(&roles, &restored);
        // A legacy backup without a choice cannot clear the wizard's required normal role.
        if merged.default_model_id.is_none() && self.default_preferences()?.is_some() {
            merged.default_model_id = prior_default;
            Snapshot::capture(&merged).checked()?;
        }
        Ok(RestorePlan {
            token: Uuid::new_v4(),
            source_version,
            rows: merged.rows(revision),
            revision,
            prior_default,
            roles: roles.token,
            snapshot: Snapshot::capture(&merged),
        })
    }

    /// Restore configuration alone. Never pass through session recovery or overwrite the queue, even on failure.
    pub fn restore_config(&self, plan: RestorePlan, token: Uuid) -> Result<Vec<ProviderRow>> {
        if plan.token != token {
            return Err(Error::StaleRevision);
        }
        let _writer = lock(&self.projects)?;
        let _guard = lock(&self.catalog)?;
        let (revision, data) = self.effective_catalog()?;
        if revision != plan.revision || data.default_model_id != plan.prior_default {
            return Err(Error::StaleRevision);
        }
        let original = Snapshot::capture(&data);
        let merged = plan.snapshot.merge(data)?;
        if self.context_roles(&merged, None, true)?.token != plan.roles {
            return Err(Error::StaleRevision);
        }
        let normal = merged.default_model_id;
        let path = self
            .config_backups()?
            .join(format!("before-{}.zcbackup", Uuid::new_v4()));
        save_new(&path, &original)?;
        let template = self.restored_template(normal)?;
        self.publish_context(revision, merged, None, template)?;
        let (revision, saved) = self.effective_catalog()?;
        Ok(saved.rows(revision))
    }
}
