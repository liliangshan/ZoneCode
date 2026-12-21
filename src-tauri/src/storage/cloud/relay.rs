//! Only recognized image positions in a validated user turn can enter the cloud path.
use super::*;
use crate::storage::ProjectState;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use objects::{Bucket, Image};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Link {
    url: String,
    until: i64,
}
pub(crate) struct Admission {
    store: Store,
    project: Uuid,
    revision: Uuid,
    profile: Profile,
    warned: AtomicBool,
}
pub(crate) enum Transfer {
    Inline,
    Fallback,
    Linked(Guard),
}
pub(crate) struct Guard {
    patterns: Vec<String>,
}
#[cfg(test)]
impl Transfer {
    /// Test the final response guard without any object access or upload.
    pub(crate) fn linked_fixture(pattern: &str) -> Self {
        Self::Linked(Guard {
            patterns: vec![pattern.to_owned()],
        })
    }
}
impl Guard {
    // Joined decoded SSE fields catch links split across text, thinking and tool argument deltas.
    pub(crate) fn safe(&self, bytes: &[u8]) -> bool {
        fn collect(v: &Value, s: &mut String) {
            match v {
                Value::String(v) => s.push_str(v),
                Value::Object(o) => o
                    .iter()
                    .filter(|(k, _)| !matches!(k.as_str(), "type" | "index" | "id"))
                    .for_each(|(_, v)| collect(v, s)),
                Value::Array(a) => a.iter().for_each(|v| collect(v, s)),
                _ => {}
            }
        }
        let Ok(raw) = std::str::from_utf8(bytes) else {
            return false;
        };
        let mut text = String::new();
        let mut event = String::new();
        for line in raw.lines().chain(std::iter::once("")) {
            if let Some(data) = line.strip_prefix("data:") {
                event.push_str(data);
                event.push('\n');
            } else if line.is_empty() && !event.is_empty() {
                let Ok(value) = serde_json::from_str::<Value>(&event) else {
                    return false;
                };
                collect(&value, &mut text);
                event.clear();
            }
        }
        text.push_str(raw);
        let decoded = percent_encoding::percent_decode_str(&text)
            .decode_utf8_lossy()
            .replace("\\/", "/")
            .to_ascii_lowercase();
        !self.patterns.iter().any(|p| decoded.contains(p))
            && ![
                "x-amz-signature",
                "q-signature",
                "x-oss-signature",
                "security-token",
            ]
            .iter()
            .any(|p| decoded.contains(p))
    }
}
impl Store {
    /// Snapshot the destination at handoff. A later switch cannot enable an older request.
    pub(crate) fn cloud_admit(&self, project: Uuid, provider: Uuid) -> Result<Option<Admission>> {
        let mut c = self.cloud_read()?;
        if c.inline.contains(&provider) {
            return Ok(None);
        }
        let Some(id) = c.active else { return Ok(None) };
        let profile = c
            .profiles
            .swap_remove(c.profiles.iter().position(|p| p.id == id).ok_or(STALE)?);
        Ok(Some(Admission {
            store: self.clone(),
            project,
            revision: c.revision,
            profile,
            warned: AtomicBool::new(false),
        }))
    }
}
#[derive(Clone, Copy)]
struct Position(usize, usize, Option<usize>);
impl Position {
    fn get(self, body: &mut Value) -> &mut Value {
        let block = &mut body["messages"][self.0]["content"][self.1];
        if let Some(n) = self.2 {
            &mut block["content"][n]
        } else {
            block
        }
    }
}
struct Batch {
    images: Vec<Image>,
    slots: Vec<(Position, usize)>,
}
fn scan(body: &Value) -> Result<Batch> {
    let mut batch = Batch {
        images: vec![],
        slots: vec![],
    };
    let mut total = 0;
    let mut add = |p: Position, b: &Value| -> Result<()> {
        let src = &b["source"];
        if b["type"] != "image" || src["type"] != "base64" {
            return Ok(());
        }
        let (mime, ext) = match src["media_type"].as_str() {
            Some("image/png") => ("image/png", "png"),
            Some("image/gif") => ("image/gif", "gif"),
            Some("image/webp") => ("image/webp", "webp"),
            Some("image/jpeg") => ("image/jpeg", "jpg"),
            _ => return Err(INVALID),
        };
        let data = src["data"].as_str().ok_or(INVALID)?;
        total += data.len();
        if total > 32 * 1024 * 1024 || data.len() > 6 * 1024 * 1024 {
            return Err(INVALID);
        }
        let bytes = STANDARD.decode(data).map_err(|_| INVALID)?;
        let image = Image::new(mime, ext, bytes);
        let i = if let Some(index) = batch
            .images
            .iter()
            .position(|o| o.hash == image.hash && o.mime == mime)
        {
            index
        } else {
            crate::runtime::attachments::check(&format!("image.{ext}"), &image.bytes)
                .map_err(|_| INVALID)?;
            batch.images.push(image);
            batch.images.len() - 1
        };
        batch.slots.push((p, i));
        Ok(())
    };
    for (i, row) in body["messages"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .enumerate()
    {
        if row["role"] != "user" {
            continue;
        }
        for (j, b) in row["content"].as_array().into_iter().flatten().enumerate() {
            add(Position(i, j, None), b)?;
            if b["type"] == "tool_result" {
                for (n, v) in b["content"].as_array().into_iter().flatten().enumerate() {
                    add(Position(i, j, Some(n)), v)?;
                }
            }
        }
    }
    Ok(batch)
}
impl Admission {
    pub(crate) fn current(&self) -> Result<()> {
        self.store.vault_open().map_err(|_| KEYS)?;
        let c = self.store.cloud_read()?;
        let row = self.store.project(self.project).map_err(|_| STALE)?;
        if c.revision != self.revision
            || c.active != Some(self.profile.id)
            || c.profile(self.profile.id)?.config != self.profile.config
            || row.removed
            || row.closing.is_some()
            || row.state != ProjectState::Open
            || row.path.canonicalize().ok().as_ref() != Some(&row.path)
        {
            return Err(STALE);
        }
        Ok(())
    }
    pub(crate) fn first_warning(&self) -> bool {
        !self.warned.swap(true, Ordering::Relaxed)
    }
    async fn links(&self, images: &[Image]) -> Result<(Vec<String>, Guard)> {
        self.current()?;
        let config = &self.profile.config;
        let access = self.profile.access.ok_or(STALE)?;
        let mut patterns = Vec::new();
        // Private read URLs can include a temporary session token. Block a standalone
        // echoed signature or token as well as an echoed URL, including cache hits.
        let mut urls = Vec::new();
        let mut account = None;
        let state = &self.store.cloud;
        // A deterministic opaque project/credential namespace is also the restart-safe object index.
        let scope = sign::sha(
            format!("{}/{}", self.project, self.profile.credential.ok_or(KEYS)?).as_bytes(),
        );
        for image in images {
            let key = format!("{}{scope}/{}.{}", config.prefix, image.hash, image.ext);
            let id = format!("{}/{key}", self.revision);
            let _flight = state.flights[image.hash.as_bytes()[0] as usize % state.flights.len()]
                .lock()
                .await;
            self.current()?;
            patterns.push(image.hash.clone());
            if let Some(url) = lock(&state.links)
                .map_err(|_| DISK)?
                .get(&id)
                .filter(|v| v.until > now() + 60)
                .map(|v| v.url.clone())
            {
                urls.push(url);
                continue;
            }
            if account.is_none() {
                let profile = self.profile.clone();
                account = Some(
                    self.store
                        .vault_io(move |store| profile.keys(&store))
                        .await
                        .map_err(|_| KEYS)??,
                );
                self.current()?;
            }
            let keys = account.as_ref().ok_or(KEYS)?;
            let bucket = Bucket::open(config, keys).await?;
            bucket.ensure(&key, image, || self.current()).await?;
            self.current()?;
            let until = (now() + config.ttl as i64 * 60).min(keys.expires.unwrap_or(i64::MAX) - 30);
            let url = bucket.link(&key, access)?;
            // The host is added once for the full batch, including all-cache hits.
            let url = String::from(url);
            let mut cache = lock(&state.links).map_err(|_| DISK)?;
            if cache.len() >= 256 {
                cache.clear()
            }
            cache.insert(
                id,
                Link {
                    url: url.clone(),
                    until,
                },
            );
            urls.push(url);
        }
        for (index, raw) in urls.iter().enumerate() {
            let url = url::Url::parse(raw).map_err(|_| INVALID)?;
            if index == 0 {
                patterns.push(url.host_str().ok_or(INVALID)?.to_owned());
            }
            for (name, value) in url.query_pairs() {
                let name = name.to_ascii_lowercase();
                if name.ends_with("-signature") || (index == 0 && name.ends_with("security-token"))
                {
                    patterns.push(value.to_ascii_lowercase());
                }
                if index == 0
                    && (name.ends_with("-credential") || name == "q-ak")
                    && let Some(id) = value.split('/').next().filter(|s| s.len() >= 8)
                {
                    patterns.push(id.to_ascii_lowercase());
                }
            }
        }
        Ok((urls, Guard { patterns }))
    }
    pub(crate) async fn rewrite(&self, body: &mut Value) -> Result<Transfer> {
        let batch = scan(body)?;
        if batch.images.is_empty() {
            return Ok(Transfer::Inline);
        }
        if self.profile.legacy() {
            return Err(KEYS);
        }
        self.store.require_vault_async().await.map_err(|_| KEYS)?;
        let result = tokio::select! { biased;
            _ = self.store.vault_closed() => return Err(KEYS),
            result = tokio::time::timeout(Duration::from_secs(30), self.links(&batch.images)) => result.unwrap_or(Err(TIMEOUT)),
        };
        self.current()?;
        match result {
            Ok((links, guard)) => {
                for (at, i) in batch.slots {
                    at.get(body)["source"] = json!({"type":"url","url":links[i]});
                }
                Ok(Transfer::Linked(guard))
            }
            Err(e)
                if e != STALE && e != KEYS && self.profile.config.on_failure == Failure::Inline =>
            {
                Ok(Transfer::Fallback)
            }
            Err(e) => Err(e),
        }
    }
}
