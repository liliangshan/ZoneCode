//! Bind a request at handoff, never on view selection or when a pending item is first queued.
use super::{
    Answer, Area, AreaPolicy, Failure, Provider, Result, Store, Target, Turn, Uuid, watch,
};
use crate::storage::Error;

/// Optional roles inherit the ordinary model only if they have never been explicitly bound or were cleared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelRole {
    Normal,
    TaskFlow,
    Compaction,
}

/// A single-use native request. No Debug, Clone, serialization, mutable target or live catalog references.
pub struct BoundRequest {
    owner: (Uuid, Area),
    role: ModelRole,
    provider: Uuid,
    policy: AreaPolicy,
    pub(super) cloud: Option<crate::storage::cloud::Admission>,
    pub(super) target: Target,
    pub(super) session: Option<Uuid>,
    /// Copied from the validated head, never supplied by a later transport callback.
    pub(super) prompt: String,
    /// The exact checked stdin blocks for a multimodal turn, never exposed by the catalog.
    pub(super) blocks: Option<Vec<serde_json::Value>>,
}

impl Target {
    /// Resolve credentials once for this destination. A missing vault entry is not an anonymous retry.
    pub(super) fn bind(
        store: &Store,
        provider: Provider,
        model: String,
        settings: crate::storage::ModelSettings,
    ) -> Result<Self> {
        let key = store
            .provider_key(&provider)
            .map_err(|_| Failure::Credential)?;
        let url = provider.base_url.ok_or(Failure::Configuration)?;
        Ok(Self {
            protocol: provider.protocol,
            settings,
            url,
            model,
            key,
        })
    }
}

impl BoundRequest {
    /// Select the stable UUID first, then require its original provider and model to be enabled.
    /// A stale explicit choice fails before the transport sees the prompt, even for same-name alternatives.
    pub(crate) fn prepare(
        store: &Store,
        owner: (Uuid, Area),
        role: ModelRole,
        prompt: &str,
    ) -> Result<Self> {
        if prompt.trim().is_empty() {
            return Err(Failure::Configuration);
        }
        let (provider, model, settings, policy) = store
            .request_settings(owner.0, owner.1, |prefs, catalog| {
                let ordinary = prefs.normal_model_id.or(catalog.default_model_id);
                let id = match role {
                    ModelRole::Normal => ordinary,
                    ModelRole::TaskFlow => prefs.task_flow_model_id.or(ordinary),
                    ModelRole::Compaction => prefs.compaction_model_id.or(ordinary),
                }
                .ok_or(Error::InvalidReference)?;
                let entry = catalog
                    .models
                    .iter()
                    .find(|model| model.id == id)
                    .ok_or(Error::InvalidReference)?;
                let (provider, model) = catalog.active_model(entry.provider_id, &entry.model_id)?;
                Ok((
                    provider.clone(),
                    model.model_id.clone(),
                    model.settings.clone(),
                    prefs.policy()?,
                ))
            })
            .map_err(|_| Failure::Configuration)?;
        Ok(Self {
            owner,
            role,
            provider: provider.id,
            policy,
            cloud: store
                .cloud_admit(owner.0, provider.id)
                .map_err(|_| Failure::Configuration)?,
            target: Target::bind(store, provider, model, settings)?,
            session: None,
            prompt: prompt.to_owned(),
            blocks: None,
        })
    }

    pub(crate) fn bind_session(&mut self, id: Uuid) {
        self.session = Some(id);
    }
    pub(crate) fn session(&self) -> Option<Uuid> {
        self.session
    }
    pub(crate) fn context_limit(&self) -> u32 {
        self.target.settings.context_length
    }
    pub(crate) fn compact_at(&self) -> u64 {
        self.target.settings.compact_at()
    }

    /// Bind verified attachment blocks without synthesizing any text in the CLI message. Pure image
    /// turns use a private nonempty routing label only while resolving the provider configuration.
    pub(crate) fn prepare_blocks(
        store: &Store,
        owner: (Uuid, Area),
        role: ModelRole,
        text: &str,
        blocks: Vec<serde_json::Value>,
    ) -> Result<Self> {
        if blocks.is_empty() {
            return Err(Failure::Configuration);
        }
        let mut request = Self::prepare(
            store,
            owner,
            role,
            if text.trim().is_empty() {
                "attachment"
            } else {
                text
            },
        )?;
        request.prompt = text.to_owned();
        request.blocks = Some(blocks);
        Ok(request)
    }

    /// Return the immutable frame payload. The queue head decides whether an attachment is required.
    pub(crate) fn cli_content(&self, attached: bool) -> Option<serde_json::Value> {
        match (&self.blocks, attached) {
            (Some(blocks), true) => Some(serde_json::Value::Array(blocks.clone())),
            (None, false) if !self.prompt.trim().is_empty() => {
                Some(serde_json::json!([{"type":"text","text":self.prompt}]))
            }
            _ => None,
        }
    }

    /// A prepared desktop request can be consumed only for the original text, area and role.
    pub(crate) fn matches_claim(&self, key: (Uuid, Area), role: ModelRole, text: &str) -> bool {
        self.owner == key && self.role == role && self.prompt == text
    }

    /// Return identifiers only to the native owner, not the URL, key or credential reference.
    pub fn identity(&self) -> (Uuid, Area, ModelRole, Uuid, &str) {
        (
            self.owner.0,
            self.owner.1,
            self.role,
            self.provider,
            &self.target.model,
        )
    }

    pub(crate) fn protocol(&self) -> super::Protocol {
        self.target.protocol
    }

    /// Permission and compaction are local execution decisions, never provider headers or prompt text.
    pub fn policy(&self) -> AreaPolicy {
        self.policy
    }

    /// Consume the original queue text and route together, with no caller-supplied substitute prompt.
    pub async fn send(
        self,
        tools: &[super::Tool<'_>],
        stream: bool,
        limit: u32,
        cancel: watch::Receiver<bool>,
        on_text: impl FnMut(&str),
    ) -> Result<Answer> {
        // This API only accepts a string. Multimodal claims must go through the verified CLI body.
        if self.blocks.is_some() {
            return Err(Failure::Configuration);
        }
        let turn = Turn {
            prompt: &self.prompt,
            tools,
            stream,
            limit,
        };
        self.target
            .send(&turn, self.policy.reasoning_effort, cancel, on_text)
            .await
    }
}
