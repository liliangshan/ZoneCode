//! Explicit, one-shot side requests. Neither operation can read the CLI transcript, call tools or advance a queue.
use super::{Failure, Result, Store, Target, Turn, Uuid, Value, json, watch};
use crate::storage::Area;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Mutex};

/// An auxiliary agent gets only the supplied prompt; an image model must return one inline PNG.
#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Agent,
    Image,
}

/// The native owner echoes these immutable routing fields, not an ID supplied by an upstream response.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub queue_id: Uuid,
    pub request_id: Uuid,
    pub revision: Uuid,
    pub provider_id: Uuid,
    pub model_id: String,
    pub kind: Kind,
}

/// Only normalized text or validated inline raster bytes cross back into the requesting window.
#[derive(Serialize)]
pub struct Response {
    pub binding: Binding,
    pub content: String,
}

/// Hold only spent identifiers for the process lifetime. A lost response never triggers a new attempt.
#[derive(Default)]
pub struct Shortcuts(Mutex<HashSet<Uuid>>);

impl Shortcuts {
    /// Verify the original open area, configured revision and provider before any billable work.
    pub async fn run(&self, store: &Store, binding: Binding, prompt: String) -> Result<Response> {
        if binding.request_id.is_nil() || prompt.trim().is_empty() || prompt.len() > 16384 {
            return Err(Failure::Configuration);
        }
        let owner = (binding.project_id, binding.chat_area);
        let policy = store
            .request_settings(owner.0, owner.1, |prefs, _| prefs.policy())
            .map_err(|_| Failure::Configuration)?;
        let queue = store
            .session(owner.0, owner.1)
            .and_then(|area| area.queue())
            .map_err(|_| Failure::Configuration)?;
        if queue.queue_id != binding.queue_id {
            return Err(Failure::Configuration);
        }
        let (provider, settings) = store
            .checked_model(binding.provider_id, &binding.model_id, binding.revision)
            .map_err(|_| Failure::Configuration)?;
        let target = Target::bind(store, provider, binding.model_id.clone(), settings)?;
        if !self
            .0
            .lock()
            .map_err(|_| Failure::Invalid)?
            .insert(binding.request_id)
        {
            return Err(Failure::Configuration);
        }
        let content = match binding.kind {
            Kind::Image => target.image(&prompt).await?,
            Kind::Agent => {
                let (_sender, cancel) = watch::channel(false);
                let turn = Turn {
                    prompt: &prompt,
                    tools: &[],
                    stream: false,
                    limit: 2048,
                };
                let answer = target
                    .send(&turn, policy.reasoning_effort, cancel, |_| {})
                    .await?;
                if !answer.calls.is_empty() || answer.text.trim().is_empty() {
                    return Err(Failure::Invalid);
                }
                answer.text
            }
        };
        Ok(Response { binding, content })
    }
}

impl Target {
    /// Keep the configured gateway prefix and vault credential. Reject redirects, remote image URLs,
    /// multiple results, oversized bodies and bad raster bytes rather than following or rendering them.
    async fn image(&self, prompt: &str) -> Result<String> {
        // The chat protocol selects authentication and its own route suffix, not image
        // capability. Keep the same gateway and use its image endpoint without fallback.
        let mut url = self.route()?;
        let base = url
            .path()
            .strip_suffix(self.route_suffix())
            .ok_or(Failure::Configuration)?;
        let path = if base.ends_with("/images/generations") {
            base.to_owned()
        } else {
            format!("{base}/images/generations")
        };
        url.set_path(&path);
        let body = json!({"model":self.model, "prompt":prompt, "n":1, "size":"1024x1024"});
        let mut response = self
            .post_to(url, &body)?
            .send()
            .await
            .map_err(|_| Failure::Network)?;
        if !response.status().is_success() {
            return Err(Failure::Http(response.status().as_u16()));
        }
        let mut bytes = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
            if bytes.len() + chunk.len() > 6 * 1024 * 1024 {
                return Err(Failure::TooLarge);
            }
            bytes.extend_from_slice(&chunk);
        }
        let decoded: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Invalid)?;
        let [row] = decoded["data"]
            .as_array()
            .ok_or(Failure::Invalid)?
            .as_slice()
        else {
            return Err(Failure::Invalid);
        };
        let encoded = row["b64_json"].as_str().ok_or(Failure::Invalid)?;
        let png = STANDARD.decode(encoded).map_err(|_| Failure::Invalid)?;
        crate::runtime::attachments::check("generated.png", &png).map_err(|_| Failure::Invalid)?;
        Ok(format!("data:image/png;base64,{encoded}"))
    }
}
