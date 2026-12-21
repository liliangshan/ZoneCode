//! Read-only model discovery. The native side builds the route and returns only model IDs.
use super::{Failure, Protocol, Result, Store, Target, Uuid, Value, Zeroizing, endpoint, watch};
use serde::Deserialize;
use std::{collections::BTreeSet, time::Duration};

#[cfg(test)]
#[path = "discovery_tests.rs"]
mod tests;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModelSource {
    protocol: Protocol,
    base_url: String,
    saved: Option<SavedSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SavedSource {
    provider_id: Uuid,
    revision: Uuid,
}

impl ModelSource {
    fn target(&self, store: &Store, key: Option<Zeroizing<String>>) -> Result<Target> {
        let url = endpoint(self.base_url.trim()).map_err(|_| Failure::Configuration)?;
        if let Some(saved) = &self.saved {
            if key.is_some() {
                return Err(Failure::Configuration);
            }
            let provider = store
                .model_source(saved.provider_id, saved.revision, self.protocol, &url)
                .map_err(|_| Failure::Configuration)?;
            if provider.credential_ref.is_none() {
                return Err(Failure::Credential);
            }
            return Target::bind(store, provider, String::new(), Default::default());
        }
        if key.as_ref().is_some_and(|k| {
            k.is_empty() || k.len() > 8192 || !k.bytes().all(|b| b.is_ascii_graphic())
        }) {
            return Err(Failure::Credential);
        }
        Ok(Target {
            protocol: self.protocol,
            url,
            model: String::new(),
            settings: Default::default(),
            key: key.map(|k| Zeroizing::new(k.as_bytes().to_vec())),
        })
    }
}

fn list_url(target: &Target) -> Result<url::Url> {
    let mut url = url::Url::parse(&target.url).map_err(|_| Failure::Configuration)?;
    let suffix = target.route_suffix();
    let base = url.path().trim_end_matches('/');
    let prefix = base
        .strip_suffix(suffix)
        .or_else(|| base.strip_suffix("/models"))
        .unwrap_or(base);
    url.set_path(&format!("{prefix}/models"));
    Ok(url)
}

fn parse_page(body: &[u8], ids: &mut BTreeSet<String>) -> Result<Option<String>> {
    let json: Value = serde_json::from_slice(body).map_err(|_| Failure::Invalid)?;
    if !json["error"].is_null() {
        return Err(Failure::Upstream);
    }
    let rows = json
        .as_array()
        .or_else(|| json["data"].as_array())
        .or_else(|| json["models"].as_array())
        .ok_or(Failure::Invalid)?;
    let mut valid = false;
    for row in rows {
        let Some(id) = row
            .as_str()
            .or_else(|| row["id"].as_str())
            .or_else(|| row["name"].as_str())
        else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || id.len() > 512 || id.chars().any(char::is_control) {
            continue;
        }
        valid = true;
        ids.insert(id.to_owned());
        if ids.len() > 4096 {
            return Err(Failure::TooLarge);
        }
    }
    if !rows.is_empty() && !valid {
        return Err(Failure::Invalid);
    }
    if json["has_more"] == true {
        let cursor = json["last_id"]
            .as_str()
            .filter(|s| ids.contains(*s))
            .ok_or(Failure::Invalid)?;
        return Ok(Some(cursor.to_owned()));
    }
    Ok(None)
}

/// Do not follow URLs supplied by a gateway. Only a bounded cursor may vary between pages.
async fn list(target: &Target) -> Result<Vec<String>> {
    let base = list_url(target)?;
    let mut url = base.clone();
    let mut ids = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut remaining = 2 * 1024 * 1024usize;
    for _ in 0..16 {
        let mut response = target
            .request(reqwest::Method::GET, url)?
            .send()
            .await
            .map_err(|_| Failure::Network)?;
        if !response.status().is_success() {
            return Err(Failure::Http(response.status().as_u16()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
            remaining = remaining
                .checked_sub(chunk.len())
                .ok_or(Failure::TooLarge)?;
            body.extend_from_slice(&chunk);
        }
        let Some(cursor) = parse_page(&body, &mut ids)? else {
            return Ok(ids.into_iter().collect());
        };
        if target.protocol != Protocol::Anthropic || !cursors.insert(cursor.clone()) {
            return Err(Failure::Invalid);
        }
        url = base.clone();
        url.query_pairs_mut().append_pair("after_id", &cursor);
    }
    Err(Failure::TooLarge)
}

pub async fn fetch_models(
    store: &Store,
    source: ModelSource,
    key: Option<Zeroizing<String>>,
    mut cancel: watch::Receiver<bool>,
) -> Result<Vec<String>> {
    if *cancel.borrow() {
        return Err(Failure::Cancelled);
    }
    let target = source.target(store, key)?;
    let ids = tokio::select! { biased;
        _ = cancel.wait_for(|stop| *stop) => return Err(Failure::Cancelled),
        outcome = tokio::time::timeout(Duration::from_secs(15), list(&target)) => outcome.map_err(|_| Failure::Network)??,
    };
    if let Some(saved) = source.saved {
        store
            .model_source(
                saved.provider_id,
                saved.revision,
                source.protocol,
                &target.url,
            )
            .map_err(|_| Failure::Configuration)?;
    }
    Ok(ids)
}
