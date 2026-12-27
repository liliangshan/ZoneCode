//! Global model metadata. Credentials have a separate native-only path and cannot be supplied by IPC.
use super::{
    Error, Result, SCHEMA, Store, atomic, exists, lock, read, system::CredentialRef, write,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;
#[path = "backup.rs"]
mod backup;
pub use backup::RestorePlan;
#[path = "import.rs"]
mod import;
pub use import::ImportPlan;
#[path = "management.rs"]
mod management;
#[path = "model_settings.rs"]
mod model_settings;
pub(crate) use import::endpoint;
pub use management::{ModelChoices, ModelKey, ProviderEdit, ProviderRow};
pub use model_settings::{
    CacheMode, CatalogAction, ModelRow, ModelSettings, ReasoningMode, SamplingMode,
};
#[path = "context_commit.rs"]
mod context_commit;
#[path = "context_groups.rs"]
mod context_groups;
#[path = "defaults.rs"]
mod defaults;
pub(super) use context_commit::recover as recover_context;
pub use context_groups::{ContextGroup, ContextPreview, SelectionPreview};
pub use defaults::WorkspaceDefaults;

/// Wire protocol names are configuration, not a claim that an endpoint has been tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    Anthropic,
    OpenaiCompatible,
    V1Response,
}

/// Public creation request and list projection. Neither direction exposes the credential reference.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderInput {
    pub id: Uuid,
    pub name: String,
    pub protocol: Protocol,
    pub models: Vec<String>,
}

/// Stored provider metadata contains only an optional service-bound key identifier.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Provider {
    pub id: Uuid,
    pub name: String,
    pub protocol: Protocol,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    pub credential_ref: Option<CredentialRef>,
    /// Only a public endpoint from an independently reviewed export; never headers or API keys.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
}

/// Internal model identity remains stable even when two providers use the same upstream name.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Model {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub model_id: String,
    pub enabled: bool,
    /// Older disabled rows were tombstones. A user-disabled row stays in management only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    #[serde(
        default = "ModelSettings::legacy",
        skip_serializing_if = "ModelSettings::is_legacy"
    )]
    pub settings: ModelSettings,
}
impl Model {
    fn new(provider_id: Uuid, model_id: String, context_length: u32) -> Self {
        Self {
            id: Uuid::new_v4(),
            provider_id,
            model_id,
            enabled: true,
            disabled: false,
            settings: ModelSettings {
                context_length,
                ..Default::default()
            },
        }
    }
}

/// In-memory, validated join of providers.json and models.json.
#[derive(Default)]
pub struct Catalog {
    pub providers: Vec<Provider>,
    pub models: Vec<Model>,
    pub default_model_id: Option<Uuid>,
    default_context_length: Option<u32>,
    default_compaction_context_length: Option<u32>,
}

/// One catalog snapshot, including the revision even before the first provider exists.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogView {
    pub revision: Uuid,
    pub default_context_length: u32,
    pub default_compaction_context_length: u32,
    pub providers: Vec<ProviderRow>,
}

/// The provider half of a catalog revision. No free-form options or credential bytes.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Providers {
    schema_version: u32,
    revision: Uuid,
    providers: Vec<Provider>,
}

/// The model half must carry the same revision, including for an empty catalog.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Models {
    schema_version: u32,
    revision: Uuid,
    models: Vec<Model>,
    default_model_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_context_length: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    default_compaction_context_length: Option<u32>,
}

impl Provider {
    pub(super) fn scope(&self) -> super::vault::Scope {
        super::vault::Scope::provider(self.id, self.protocol, self.base_url.as_deref())
    }
}
impl Catalog {
    pub fn default_context_length(&self) -> u32 {
        self.default_context_length
            .unwrap_or_else(|| ModelSettings::default().context_length)
    }

    fn view(&self, revision: Uuid) -> CatalogView {
        CatalogView {
            revision,
            default_compaction_context_length: self.default_compaction_context_length(),
            default_context_length: self.default_context_length(),
            providers: self.rows(revision),
        }
    }

    /// Validate all foreign keys and uniqueness before returning or publishing either file.
    fn validate(&self) -> Result<()> {
        if self.default_context_length == Some(0)
            || self.default_compaction_context_length == Some(0)
        {
            return Err(Error::InvalidData);
        }
        let mut providers = HashSet::new();
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for row in &self.providers {
            if (row.removed && (row.enabled || row.credential_ref.is_some()))
                || row.name.trim().is_empty()
                || !providers.insert(row.id)
                || row.credential_ref.is_some_and(|r| !r.belongs_to(row.id))
            {
                return Err(Error::InvalidReference);
            }
        }
        for model in &self.models {
            model.settings.validate()?;
            if (model.disabled && model.enabled)
                || !providers.contains(&model.provider_id)
                || !ids.insert(model.id)
                || model.model_id.trim().is_empty()
                || !names.insert((model.provider_id, model.model_id.trim()))
            {
                return Err(Error::InvalidReference);
            }
        }
        if self.default_model_id.is_some_and(|id| !ids.contains(&id)) {
            return Err(Error::InvalidReference);
        }
        Ok(())
    }

    /// Project enabled names only, never serializing system references into the WebView.
    pub fn visible(&self) -> Vec<ProviderInput> {
        self.providers
            .iter()
            .filter(|p| p.enabled)
            .map(|p| ProviderInput {
                id: p.id,
                name: p.name.clone(),
                protocol: p.protocol,
                models: self
                    .models
                    .iter()
                    .filter(|m| m.enabled && m.provider_id == p.id)
                    .map(|m| m.model_id.clone())
                    .collect(),
            })
            .collect()
    }
}

/// Stage both halves before creating the first file. A missing half of existing data is not first use.
pub(super) fn initialize(dir: &Path) -> Result<()> {
    let provider = dir.join("providers.json");
    let model = dir.join("models.json");
    if exists(&provider, false)? || exists(&model, false)? {
        return Ok(());
    }
    let revision = Uuid::new_v4();
    let providers = atomic::json(
        &provider,
        &Providers {
            schema_version: SCHEMA,
            revision,
            providers: vec![],
        },
    )?;
    let models = atomic::json(
        &model,
        &Models {
            schema_version: SCHEMA,
            revision,
            models: vec![],
            default_model_id: None,
            default_context_length: None,
            default_compaction_context_length: None,
        },
    )?;
    let result = providers.create().and_then(|()| models.create());
    if result.is_err() && !exists(&model, false)? && exists(&provider, false)? {
        // Clean up a first publication only if it is ours and no second name was published.
        let first: Providers = read(&provider)?;
        if first.revision == revision {
            fs::remove_file(&provider)?;
            atomic::sync_dir(dir)?;
        }
    }
    result
}

/// Tie the rollback image to the exact pending revision, so a stale copy cannot revive old settings.
fn previous(dir: &Path, pending: Uuid) -> PathBuf {
    dir.join(format!(".providers.{pending}.bak"))
}

/// A matching models revision commits the pair. Recover an interrupted first move under the catalog lock.
fn load(dir: &Path) -> Result<(Uuid, Catalog)> {
    context_commit::ready(dir)?;
    load_pair(dir)
}

fn load_pair(dir: &Path) -> Result<(Uuid, Catalog)> {
    let path = dir.join("providers.json");
    let mut p: Providers = read(&path)?;
    let m: Models = read(&dir.join("models.json"))?;
    let recovery = (p.revision != m.revision).then(|| previous(dir, p.revision));
    if let Some(saved) = &recovery {
        p = read(saved)?;
        if p.revision != m.revision {
            return Err(Error::InvalidData);
        }
    }
    let data = Catalog {
        providers: p.providers,
        models: m.models,
        default_model_id: m.default_model_id,
        default_context_length: m.default_context_length,
        default_compaction_context_length: m.default_compaction_context_length,
    };
    data.validate()?;
    if let Some(saved) = recovery {
        atomic::restore(&saved, &path)?;
    }
    Ok((p.revision, data))
}

/// Stage the entire edit and the previous provider bytes before touching either live name.
/// Only a pre-commit failure rolls back the first half; a failed final barrier leaves a matched pair.
fn publish(dir: &Path, data: Catalog) -> Result<()> {
    publish_at(dir, data, Uuid::new_v4())
}
fn publish_at(dir: &Path, data: Catalog, revision: Uuid) -> Result<()> {
    let path = dir.join("providers.json");
    let model = dir.join("models.json");
    let saved = previous(dir, revision);
    let providers = atomic::json(
        &path,
        &Providers {
            schema_version: SCHEMA,
            revision,
            providers: data.providers,
        },
    )?;
    let models = atomic::json(
        &model,
        &Models {
            schema_version: SCHEMA,
            revision,
            models: data.models,
            default_model_id: data.default_model_id,
            default_context_length: data.default_context_length,
            default_compaction_context_length: data.default_compaction_context_length,
        },
    )?;
    atomic::stage(&saved, |out| {
        if !exists(&path, false)? {
            return Err(Error::InvalidData);
        }
        let mut original = fs::File::open(&path)?;
        let len = original.metadata()?.len();
        if io::copy(&mut original, out)? != len {
            return Err(Error::Io);
        }
        Ok(())
    })?
    .create()?;
    if let Err(error) = providers.replace() {
        if error == Error::DurabilityUncertain {
            atomic::restore(&saved, &path)?;
        } else {
            let _ = fs::remove_file(saved);
        }
        return Err(error);
    }
    if let Err(error) = models.replace() {
        if error != Error::DurabilityUncertain {
            atomic::restore(&saved, &path)?;
        }
        return Err(error);
    }
    // The pair has already passed both durability barriers. Cleanup is not a second business write.
    let _ = fs::remove_file(saved);
    Ok(())
}

impl Store {
    /// Read the catalog independently of project discovery and session history.
    pub fn catalog(&self) -> Result<Catalog> {
        let _guard = lock(&self.catalog)?;
        self.effective_catalog().map(|(_, data)| data)
    }

    pub fn catalog_view(&self) -> Result<CatalogView> {
        let _guard = lock(&self.catalog)?;
        let (revision, data) = self.effective_catalog()?;
        Ok(data.view(revision))
    }

    /// A scope is a one-time decision, not a persistent link to future edits.
    pub fn set_default_context(
        &self,
        expected: Uuid,
        length: u32,
        sync_existing: bool,
    ) -> Result<CatalogView> {
        let group = ContextGroup::Normal;
        let token = sync_existing
            .then(|| self.preview_context(expected, group))
            .transpose()?;
        self.save_context(
            expected,
            group,
            length,
            sync_existing,
            token.as_ref().map(|p| p.token.as_str()),
        )
    }

    /// Append one provider without rewriting its peers from a stale UI snapshot or probing the network.
    pub fn add_provider(&self, input: ProviderInput) -> Result<()> {
        let _guard = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (_, mut data) = load(&dir)?;
        data.providers.push(Provider {
            id: input.id,
            removed: false,
            name: input.name,
            protocol: input.protocol,
            enabled: true,
            credential_ref: None,
            base_url: None,
        });
        let context = data.default_context_length();
        data.models.extend(
            input
                .models
                .into_iter()
                .map(|model_id| Model::new(input.id, model_id, context)),
        );
        data.validate()?;
        publish(&dir, data)
    }

    /// Remove a new credential only if its reference definitely was not published.
    pub fn set_provider_credential(&self, id: Uuid, secret: &[u8]) -> Result<()> {
        if secret.is_empty() || secret.len() > 8192 || !secret.iter().all(u8::is_ascii_graphic) {
            return Err(Error::InvalidData);
        }
        self.require_vault()?;
        let _guard = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (revision, mut data) = load(&dir)?;
        let provider = data
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(Error::InvalidReference)?;
        let prior = provider.credential_ref;
        let scope = provider.scope();
        let reference = CredentialRef::new(self, id)?;
        self.vault_save(reference.bind(scope)?, secret)?;
        provider.credential_ref = Some(reference);
        if let Err(error) = write(
            &dir.join("providers.json"),
            &Providers {
                schema_version: SCHEMA,
                revision,
                providers: data.providers,
            },
        ) {
            // The new JSON may already point at this key when only the directory barrier failed.
            if error != Error::DurabilityUncertain {
                reference.remove(self, scope)?;
            }
            return Err(error);
        }
        if let Some(r) = prior {
            r.remove(self, scope)
                .map_err(|_| Error::DurabilityUncertain)?;
        }
        Ok(())
    }
}
