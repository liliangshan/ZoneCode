//! Catalog edits and selection are local transactions. No model request or endpoint probe is made here.
use super::*;
use crate::storage::{Area, AreaPreferences, ProjectState};
use zeroize::Zeroizing;

/// Public settings view. Internal keychain references and secret bytes are never serialized here.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRow {
    pub id: Uuid,
    pub name: String,
    pub protocol: Protocol,
    pub base_url: Option<String>,
    pub enabled: bool,
    pub has_key: bool,
    pub needs_key: bool,
    pub models: Vec<String>,
    pub model_details: Vec<ModelRow>,
    pub default_model: Option<String>,
    pub revision: Uuid,
}

/// Only explicit fields may be changed. A missing revision is valid for creation only.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProviderEdit {
    pub id: Uuid,
    pub name: String,
    pub protocol: Protocol,
    pub models: Vec<String>,
    pub base_url: Option<String>,
    pub enabled: Option<bool>,
    pub revision: Option<Uuid>,
}

/// Upstream names are meaningful only within their provider.
#[derive(Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelKey {
    pub provider_id: Uuid,
    pub model_id: String,
}

/// All three toolbar choices are committed together to one area, never to the provider catalog.
#[derive(Deserialize, Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelChoices {
    pub normal: Option<ModelKey>,
    pub task_flow: Option<ModelKey>,
    pub compaction: Option<ModelKey>,
}

impl Catalog {
    /// Include disabled providers in management only. Retired model names never appear in the picker.
    pub(super) fn rows(&self, revision: Uuid) -> Vec<ProviderRow> {
        self.providers
            .iter()
            .filter(|p| !p.removed)
            .map(|p| {
                let available = || {
                    self.models
                        .iter()
                        .filter(|m| m.provider_id == p.id && m.enabled)
                };
                ProviderRow {
                    id: p.id,
                    name: p.name.clone(),
                    protocol: p.protocol,
                    base_url: p.base_url.clone(),
                    enabled: p.enabled,
                    has_key: p.credential_ref.is_some_and(CredentialRef::current),
                    needs_key: p.credential_ref.is_some_and(|r| !r.current()),
                    model_details: self
                        .models
                        .iter()
                        .filter(|m| m.provider_id == p.id && m.listed())
                        .map(|m| ModelRow {
                            model_id: m.model_id.clone(),
                            enabled: m.enabled,
                            settings: m.settings.clone(),
                        })
                        .collect(),
                    models: available().map(|m| m.model_id.clone()).collect(),
                    default_model: available()
                        .find(|m| Some(m.id) == self.default_model_id)
                        .map(|m| m.model_id.clone()),
                    revision,
                }
            })
            .collect()
    }

    /// Resolve only enabled pairs. A missing selection never guesses another provider by model name.
    pub fn active_model(&self, provider: Uuid, name: &str) -> Result<(&Provider, &Model)> {
        let p = self
            .providers
            .iter()
            .find(|p| p.id == provider && p.enabled)
            .ok_or(Error::InvalidReference)?;
        let m = self
            .models
            .iter()
            .find(|m| m.provider_id == provider && m.enabled && m.model_id == name)
            .ok_or(Error::InvalidReference)?;
        Ok((p, m))
    }

    /// Keep retired selections identifiable so the user can explicitly replace them, never reroute them.
    pub fn choices(&self, prefs: &AreaPreferences) -> ModelChoices {
        let key = |id: Option<Uuid>| self.model_key(id);
        ModelChoices {
            normal: key(prefs.normal_model_id),
            task_flow: key(prefs.task_flow_model_id),
            compaction: key(prefs.compaction_model_id),
        }
    }

    pub fn model_key(&self, id: Option<Uuid>) -> Option<ModelKey> {
        self.models
            .iter()
            .find(|m| Some(m.id) == id)
            .map(|m| ModelKey {
                provider_id: m.provider_id,
                model_id: m.model_id.clone(),
            })
    }
}

impl Store {
    /// Read a consistent catalog and its compare-and-swap token under the existing writer lock.
    pub fn provider_rows(&self) -> Result<Vec<ProviderRow>> {
        let _guard = lock(&self.catalog)?;
        let (revision, data) = self.effective_catalog()?;
        Ok(data.rows(revision))
    }

    /// Edit one provider, preserving UUIDs for unchanged and re-enabled models. Removed models become
    /// tombstones, so saved area preferences cannot accidentally follow a different upstream name.
    pub fn write_provider(
        &self,
        edit: ProviderEdit,
        create: bool,
        secret: Option<Zeroizing<String>>,
    ) -> Result<Vec<ProviderRow>> {
        if secret.is_some() {
            self.require_vault()?;
        }
        let name = import::label(&edit.name)?;
        let base = edit
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(endpoint)
            .transpose()?;
        let names = edit
            .models
            .iter()
            .map(|s| import::label(s))
            .collect::<Result<Vec<_>>>()?;
        if edit.id.is_nil()
            || names.iter().collect::<HashSet<_>>().len() != names.len()
            || secret.as_ref().is_some_and(|key| {
                base.is_none()
                    || key.is_empty()
                    || key.len() > 8192
                    || !key.bytes().all(|v| v.is_ascii_graphic())
            })
        {
            return Err(Error::InvalidData);
        }
        let _guard = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (revision, mut data) = load(&dir)?;
        let old = data.providers.iter().position(|p| p.id == edit.id);
        if old.is_some_and(|i| data.providers[i].removed)
            || create != old.is_none()
            || (!create && edit.revision != Some(revision))
            || (create && edit.revision.is_some())
        {
            return Err(Error::StaleRevision);
        }
        if data.providers.iter().any(|p| {
            !p.removed && p.id != edit.id && p.name.trim().to_lowercase() == name.to_lowercase()
        }) {
            return Err(Error::InvalidName);
        }
        let previous = old.map(|i| &data.providers[i]);
        let previous_key = previous.and_then(|p| p.credential_ref);
        // Never forward a saved key to an edited destination. A new binding needs a new key.
        if previous_key.is_some()
            && secret.is_none()
            && previous.is_some_and(|p| p.base_url != base || p.protocol != edit.protocol)
        {
            return Err(Error::KeyStore);
        }
        let previous_scope = previous.map(Provider::scope);
        let new_key = secret
            .as_ref()
            .map(|_| CredentialRef::new(self, edit.id))
            .transpose()?;
        let provider = Provider {
            id: edit.id,
            removed: false,
            name,
            protocol: edit.protocol,
            base_url: base,
            enabled: edit.enabled.unwrap_or(true),
            credential_ref: new_key.or(previous_key),
        };
        let scope = provider.scope();
        if let Some(i) = old {
            data.providers[i] = provider;
        } else {
            data.providers.push(provider);
        }
        let selected: HashSet<_> = names.iter().map(String::as_str).collect();
        let mut existing = HashSet::new();
        for model in data.models.iter_mut().filter(|m| m.provider_id == edit.id) {
            existing.insert(model.model_id.clone());
            if !selected.contains(model.model_id.as_str()) {
                model.disabled = false;
                model.enabled = false;
            } else if !model.disabled {
                model.enabled = true;
            }
        }
        for name in names {
            if !existing.contains(&name) {
                data.models.push(Model::new(edit.id, name));
            }
        }
        if data.models.iter().any(|m| {
            Some(m.id) == data.default_model_id
                && m.provider_id == edit.id
                && (!m.enabled || edit.enabled == Some(false))
        }) {
            data.default_model_id = None;
        }
        data.validate()?;
        if let (Some(reference), Some(key)) = (new_key, secret.as_ref()) {
            self.vault_save(reference.bind(scope)?, key.as_bytes())?;
        }
        if let Err(error) = publish(&dir, data) {
            if error != Error::DurabilityUncertain
                && let Some(reference) = new_key
            {
                reference.remove(self, scope)?;
            }
            return Err(error);
        }
        if new_key.is_some()
            && let Some(old) = previous_key
        {
            old.remove(self, previous_scope.ok_or(Error::InvalidReference)?)
                .map_err(|_| Error::DurabilityUncertain)?;
        }
        let (revision, data) = self.effective_catalog()?;
        Ok(data.rows(revision))
    }

    /// Seed a pre-setup catalog in isolated fixtures. Production writes go through workspace settings.
    #[cfg(test)]
    pub(crate) fn choose_default(
        &self,
        provider: Uuid,
        model: &str,
        expected: Uuid,
    ) -> Result<Vec<ProviderRow>> {
        let _writer = lock(&self.projects)?;
        let _guard = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (revision, mut data) = load(&dir)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        let id = data.active_model(provider, model)?.1.id;
        data.default_model_id = Some(id);
        data.validate()?;
        publish(&dir, data)?;
        let (revision, data) = load(&dir)?;
        Ok(data.rows(revision))
    }

    /// Listing models must also work before the first model has been added. A saved key
    /// stays bound to the exact reviewed provider, protocol and canonical service URL.
    pub(crate) fn model_source(
        &self,
        id: Uuid,
        expected: Uuid,
        protocol: Protocol,
        base: &str,
    ) -> Result<Provider> {
        let _guard = lock(&self.catalog)?;
        let (revision, data) = load(&self.dir("models")?)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        let provider = data
            .providers
            .into_iter()
            .find(|p| p.id == id && !p.removed)
            .ok_or(Error::InvalidReference)?;
        if provider.protocol != protocol || provider.base_url.as_deref() != Some(base) {
            return Err(Error::InvalidReference);
        }
        Ok(provider)
    }

    /// Snapshot for an explicit network request, with the same revision as the saved detail page.
    pub fn checked_provider(&self, id: Uuid, name: &str, expected: Uuid) -> Result<Provider> {
        self.checked_model(id, name, expected).map(|m| m.0)
    }
    pub(crate) fn checked_model(
        &self,
        id: Uuid,
        name: &str,
        expected: Uuid,
    ) -> Result<(Provider, ModelSettings)> {
        let _guard = lock(&self.catalog)?;
        let (revision, data) = load(&self.dir("models")?)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        let (provider, model) = data.active_model(id, name)?;
        Ok((provider.clone(), model.settings.clone()))
    }

    /// Mirror the normal model to the workspace only after checking both revision and prior
    /// selection under the same locks as local selection. Keep other roles and areas intact.
    pub(crate) fn choose_remote_normal(
        &self,
        id: Uuid,
        area: Area,
        expected: Uuid,
        prior: Option<Uuid>,
        selected: Uuid,
    ) -> Result<()> {
        let _writer = lock(&self.projects)?;
        let mut project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        let _guard = lock(&self.catalog)?;
        let (revision, data) = load(&self.dir("models")?)?;
        let prefs = match area {
            Area::Main => &mut project.main,
            Area::Parallel => &mut project.parallel,
        };
        if expected != revision || prior != prefs.normal_model_id {
            return Err(Error::StaleRevision);
        }
        let model = data
            .models
            .iter()
            .find(|m| m.id == selected && m.enabled)
            .ok_or(Error::InvalidReference)?;
        data.active_model(model.provider_id, &model.model_id)?;
        prefs.normal_model_id = Some(selected);
        self.commit_area(&project, |global| global.normal_model_id = Some(selected))
    }

    /// Atomically resolve the public pair to stable IDs and merge it under the project writer.
    pub fn choose_models(
        &self,
        id: Uuid,
        area: Area,
        choices: &ModelChoices,
        expected: Uuid,
    ) -> Result<AreaPreferences> {
        let _writer = lock(&self.projects)?;
        let mut project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        let _guard = lock(&self.catalog)?;
        let (revision, data) = load(&self.dir("models")?)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        let resolve = |key: &ModelKey| {
            data.active_model(key.provider_id, &key.model_id)
                .map(|(_, m)| m.id)
        };
        let prefs = match area {
            Area::Main => &mut project.main,
            Area::Parallel => &mut project.parallel,
        };
        prefs.normal_model_id = Some(resolve(
            choices.normal.as_ref().ok_or(Error::InvalidReference)?,
        )?);
        prefs.task_flow_model_id = choices.task_flow.as_ref().map(resolve).transpose()?;
        prefs.compaction_model_id = choices.compaction.as_ref().map(resolve).transpose()?;
        let result = prefs.clone();
        self.commit_area(&project, |global| {
            global.normal_model_id = result.normal_model_id;
            global.task_flow_model_id = result.task_flow_model_id;
            global.compaction_model_id = result.compaction_model_id;
        })?;
        Ok(result)
    }
}
