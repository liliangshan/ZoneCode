//! The tools a service offered when it was saved. The chat uses this list while the service
//! is not running, so every start compares it with what the service offers now.
use super::{Issue, PREFIX, client::Client, schema::Schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

const VERSION: u32 = 1;
/// Longest function name that all three provider protocols accept.
const NAME: usize = 64;
const DESCRIPTION: usize = 16 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Tool {
    /// The service's own name. Calls use exactly this.
    pub name: String,
    /// Unique within the service and safe for every provider.
    pub alias: String,
    pub description: String,
    pub input_schema: Value,
    /// A claim made by the service. It is shown and lets calls run in parallel, nothing more.
    pub read_only: bool,
    /// Why this tool cannot be used. The other tools are unaffected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// Covers what decides how a call behaves: name, parameters and the read-only claim.
    pub digest: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Snapshot {
    schema_version: u32,
    pub protocol: String,
    pub server: String,
    /// Unix milliseconds.
    pub read_at: u64,
    pub tools: Vec<Tool>,
}

/// What a fresh list says about one tool that is about to be called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    Same,
    Changed,
    Missing,
}

fn sha256(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Key order never changes a digest, whichever serde_json features are enabled.
fn canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.iter().collect();
            fields.sort_by_key(|(key, _)| *key);
            out.push('{');
            for (key, value) in fields {
                out.push_str(&Value::from(key.as_str()).to_string());
                out.push(':');
                canonical(value, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                canonical(item, out);
                out.push(',');
            }
            out.push(']');
        }
        plain => out.push_str(&plain.to_string()),
    }
}

/// The full model-facing name is `mcp__zonecodeMcp__<label>__<alias>`.
fn aliases(label: &str, names: &[String]) -> Vec<String> {
    let room = NAME.saturating_sub(PREFIX.len() + label.len() + 2);
    let fits = |name: &str| {
        name.len() <= room
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
    };
    // Names that need no change keep it, whatever order the service lists them in.
    let mut used: HashSet<String> = names.iter().filter(|n| fits(n)).cloned().collect();
    names
        .iter()
        .map(|name| {
            if fits(name) {
                return name.clone();
            }
            let head: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(room.saturating_sub(9))
                .collect();
            let digest = sha256(name.as_bytes());
            // Only a service that imitates our own suffix needs the second position.
            (0..digest.len() - 8)
                .map(|at| format!("{head}_{}", &digest[at..at + 8]))
                .find(|alias| used.insert(alias.clone()))
                .unwrap_or_default()
        })
        .collect()
}

impl Snapshot {
    /// Handshake must be complete. Only reads the list; no business tool is called.
    pub(crate) async fn capture(
        client: &Client,
        label: &str,
        limit: Duration,
    ) -> Result<Self, Issue> {
        let items = client.tools(limit).await?;
        Ok(Self {
            schema_version: VERSION,
            protocol: client.protocol.clone(),
            server: client.server.clone(),
            read_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
            tools: tools(label, items)?,
        })
    }

    /// Compare one stored tool with a list read after starting the service.
    pub(crate) fn check(&self, fresh: &Self, name: &str) -> Check {
        let find = |s: &Self| s.tools.iter().find(|t| t.name == name).cloned();
        match (find(self), find(fresh)) {
            (_, None) => Check::Missing,
            (Some(old), Some(new)) if old.digest == new.digest && new.problem.is_none() => {
                Check::Same
            }
            _ => Check::Changed,
        }
    }

    /// File contents and the digest that belongs in the encrypted configuration.
    pub(crate) fn encode(&self) -> (Vec<u8>, String) {
        let data = serde_json::to_vec_pretty(self).unwrap_or_default();
        let digest = format!("sha256-{}", sha256(&data));
        (data, digest)
    }

    /// The model can write workspace files, so anything but the exact saved bytes is refused.
    pub(crate) fn decode(data: &[u8], digest: &str) -> Option<Self> {
        if format!("sha256-{}", sha256(data)) != digest {
            return None;
        }
        serde_json::from_slice::<Self>(data)
            .ok()
            .filter(|s| s.schema_version == VERSION)
    }
}

fn tools(label: &str, items: Vec<Value>) -> Result<Vec<Tool>, Issue> {
    let mut names = Vec::with_capacity(items.len());
    let mut counts = HashMap::new();
    let mut unique = Vec::with_capacity(items.len());
    for item in items {
        let name = item["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            .ok_or(Issue::Protocol)?
            .to_owned();
        let count = counts.entry(name.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            names.push(name);
            unique.push(item);
        }
    }
    let aliases = aliases(label, &names);
    Ok(names
        .into_iter()
        .zip(aliases)
        .zip(unique)
        .map(|((name, alias), mut item)| {
            let hints = &item["annotations"];
            let read_only = hints["readOnlyHint"] == true && hints["destructiveHint"] != true;
            let mut description = item["description"].as_str().unwrap_or_default().to_owned();
            if description.len() > DESCRIPTION {
                let end = (0..=DESCRIPTION)
                    .rev()
                    .find(|i| description.is_char_boundary(*i))
                    .unwrap_or(0);
                description.truncate(end);
                description.push_str("… [truncated]");
            }
            let mut input_schema = item["inputSchema"].take();
            let mut text = String::new();
            canonical(&json!([name, input_schema, read_only]), &mut text);
            let digest = sha256(text.as_bytes());
            let problem = if counts[&name] > 1 {
                Some("The service lists this name more than once.".into())
            } else {
                Schema::compile(&input_schema).err()
            };
            if problem.is_some() {
                // Never used, and possibly the very thing that is too large to keep.
                input_schema = Value::Null;
            }
            Tool {
                name,
                alias,
                description,
                input_schema,
                read_only,
                problem,
                digest,
            }
        })
        .collect())
}

#[cfg(test)]
pub(crate) mod tests;
