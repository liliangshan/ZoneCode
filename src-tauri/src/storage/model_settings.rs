//! Model parameters are catalog metadata, not routing keys. Older rows inherit desktop defaults.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SamplingMode {
    Both,
    #[default]
    Temperature,
    TopP,
    None,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheMode {
    #[default]
    Auto,
    Passthrough,
    Off,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningMode {
    #[default]
    Passthrough,
    Off,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelSettings {
    pub display_name: String,
    pub context_length: u32,
    pub max_tokens: u32,
    pub temperature: f64,
    pub top_p: f64,
    pub sampling_mode: SamplingMode,
    pub cache_mode: CacheMode,
    pub explicit_cache: bool,
    pub reasoning_mode: ReasoningMode,
}
impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            context_length: 512_000,
            max_tokens: 0,
            temperature: 1.,
            top_p: 1.,
            sampling_mode: SamplingMode::Temperature,
            cache_mode: CacheMode::Auto,
            explicit_cache: false,
            reasoning_mode: ReasoningMode::Passthrough,
        }
    }
}
impl ModelSettings {
    // Older model files omitted the settings block when the window was one million.
    pub(super) fn legacy() -> Self {
        Self {
            context_length: 1_000_000,
            ..Self::default()
        }
    }
    pub(super) fn is_legacy(&self) -> bool {
        self == &Self::legacy()
    }
    pub(super) fn apply_context(&mut self, length: u32) {
        self.context_length = length;
        self.max_tokens = self.max_tokens.min(length);
    }
    pub(super) fn validate(&self) -> Result<()> {
        if self.context_length == 0
            || self.max_tokens > self.context_length
            || !(0.0..=2.0).contains(&self.temperature)
            || !(0.0..=1.0).contains(&self.top_p)
            || (!self.display_name.is_empty()
                && import::label(&self.display_name)? != self.display_name)
        {
            return Err(Error::InvalidData);
        }
        Ok(())
    }
    /// Match the extension's response reserve and 90% / 80% split. For small windows
    /// where its fixed reserves would leave no input, keep a proportional margin.
    pub fn compact_at(&self) -> u64 {
        let window = u64::from(self.context_length);
        let reserve = if self.max_tokens == 0 {
            20_000
        } else {
            u64::from(self.max_tokens).min(20_000)
        };
        let effective = window.saturating_sub(reserve);
        let pct = if window <= 200_000 { 90 } else { 80 };
        if effective <= 13_000 {
            return (window * pct / 100).max(1);
        }
        (effective * pct / 100).min(effective - 13_000)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRow {
    pub model_id: String,
    pub enabled: bool,
    pub settings: ModelSettings,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum CatalogAction {
    Create {
        model_id: String,
        enabled: bool,
        settings: ModelSettings,
    },
    Save {
        model_id: String,
        enabled: bool,
        settings: ModelSettings,
    },
    Toggle {
        model_id: String,
        enabled: bool,
    },
    Remove {
        model_id: String,
    },
    Add {
        model_ids: Vec<String>,
    },
    DeleteProvider,
}
impl Model {
    pub(crate) fn listed(&self) -> bool {
        self.enabled || self.disabled
    }
}
impl Store {
    /// Apply exactly one change against the displayed revision. Keep retired UUIDs for old
    /// project bindings. A model list refresh may only add missing IDs, never replace edits.
    pub fn change_catalog(
        &self,
        id: Uuid,
        expected: Uuid,
        action: CatalogAction,
    ) -> Result<Vec<ProviderRow>> {
        let _writer = lock(&self.projects)?;
        let _guard = lock(&self.catalog)?;
        let mut restored = HashSet::new();
        let dir = self.dir("models")?;
        let (revision, mut data) = load(&dir)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        let context = data.default_context_length();
        let p = data
            .providers
            .iter_mut()
            .find(|p| p.id == id && !p.removed)
            .ok_or(Error::InvalidReference)?;
        let mut remove_key = None;
        match action {
            CatalogAction::DeleteProvider => {
                remove_key = p.credential_ref.take().map(|r| (r, p.scope()));
                p.enabled = false;
                p.removed = true;
                for m in data.models.iter_mut().filter(|m| m.provider_id == id) {
                    m.enabled = false;
                    m.disabled = false;
                }
            }
            CatalogAction::Create {
                model_id,
                enabled,
                mut settings,
            } => {
                let name = import::label(&model_id)?;
                settings.display_name = settings.display_name.trim().to_owned();
                if settings.display_name == name {
                    settings.display_name.clear();
                }
                if p.protocol == Protocol::Anthropic {
                    settings.explicit_cache = false;
                }
                settings.validate()?;
                let mut model = Model::new(id, name, context);
                model.enabled = enabled;
                model.disabled = !enabled;
                model.settings = settings;
                if let Some(existing) = data
                    .models
                    .iter_mut()
                    .find(|m| m.provider_id == id && m.model_id == model.model_id)
                {
                    if existing.listed() {
                        return Err(Error::InvalidData);
                    }
                    model.id = existing.id;
                    restored.insert(existing.id);
                    *existing = model;
                } else {
                    data.models.push(model);
                }
            }
            CatalogAction::Add { model_ids } => {
                if model_ids.is_empty() || model_ids.len() > 4096 {
                    return Err(Error::InvalidData);
                }
                let mut positions: std::collections::HashMap<_, _> = data
                    .models
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.provider_id == id)
                    .map(|(i, m)| (m.model_id.clone(), i))
                    .collect();
                for raw in model_ids {
                    let name = import::label(&raw)?;
                    if let Some(&i) = positions.get(&name) {
                        if !data.models[i].listed() {
                            restored.insert(data.models[i].id);
                            data.models[i].enabled = true;
                        }
                    } else {
                        positions.insert(name.clone(), data.models.len());
                        data.models.push(Model::new(id, name, context));
                    }
                }
            }
            action => {
                let (name, enabled, disabled, settings) = match action {
                    CatalogAction::Save {
                        model_id,
                        enabled,
                        settings,
                    } => (model_id, enabled, !enabled, Some(settings)),
                    CatalogAction::Toggle { model_id, enabled } => {
                        (model_id, enabled, !enabled, None)
                    }
                    CatalogAction::Remove { model_id } => (model_id, false, false, None),
                    _ => unreachable!(),
                };
                let m = data
                    .models
                    .iter_mut()
                    .find(|m| m.provider_id == id && m.model_id == name && m.listed())
                    .ok_or(Error::InvalidReference)?;
                if let Some(mut settings) = settings {
                    settings.display_name = settings.display_name.trim().to_owned();
                    if settings.display_name == m.model_id {
                        settings.display_name.clear();
                    }
                    if p.protocol == Protocol::Anthropic {
                        settings.explicit_cache = m.settings.explicit_cache;
                    }
                    settings.validate()?;
                    m.settings = settings;
                }
                m.enabled = enabled;
                m.disabled = disabled;
            }
        }
        if data
            .models
            .iter()
            .any(|m| Some(m.id) == data.default_model_id && !m.enabled)
        {
            data.default_model_id = None;
        }
        self.restored_contexts(&mut data, &restored)?;
        data.validate()?;
        publish(&dir, data)?;
        if let Some((key, scope)) = remove_key {
            key.remove(self, scope)
                .map_err(|_| Error::DurabilityUncertain)?;
        }
        let (revision, data) = self.effective_catalog()?;
        Ok(data.rows(revision))
    }
}
