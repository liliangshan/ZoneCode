//! Only complete native responses can contribute an exchangeable value.
use super::response::Echoes;
use crate::storage::credentials::{
    cookie::Limits,
    reference::{Batch, Candidate},
};
use serde_json::{Value, json};
use url::Url;

fn allowed(value: &str, echoes: &Echoes, blocked: &[&str]) -> bool {
    !value.is_empty()
        && value.len() <= super::super::HEADER_LIMIT - "Authorization".len()
        && value.trim() == value
        && !value.chars().any(char::is_control)
        && !value.contains(['\\', '<', '>', '{', '}', '[', ']', '"'])
        && !value.to_ascii_lowercase().contains("private key")
        && !value.contains("-----BEGIN")
        && !value.contains("://")
        && !echoes.reflected(value)
        && !blocked.iter().any(|s| !s.is_empty() && value.contains(s))
}

fn explicit(key: &str) -> bool {
    matches!(
        key,
        "access_token" | "refresh_token" | "token" | "accessToken" | "refreshToken"
    )
}

/// A recognized key under a password, an error structure or a request echo is not an issuer.
/// Never forward arbitrary property names as part of the candidate projection.
fn tokens(value: &Value, echoes: &Echoes, batch: &mut Batch, blocked: &[&str]) -> Option<Value> {
    let fields = value.as_object()?;
    let mut view = serde_json::Map::new();
    for (name, item) in fields {
        if explicit(name) {
            if let Some(raw) = item.as_str()
                && allowed(raw, echoes, blocked)
                && let Some(handle) = batch.add(Candidate {
                    value: raw.to_owned().into(),
                    cookie: None,
                })
            {
                view.insert(name.to_owned(), Value::String(handle));
            }
        } else if matches!(
            name.as_str(),
            "data" | "result" | "auth" | "tokens" | "session" | "response" | "payload"
        ) && let Some(child) = tokens(item, echoes, batch, blocked)
        {
            view.insert(name.to_owned(), child);
        }
    }
    (!view.is_empty()).then_some(Value::Object(view))
}

fn failed(name: &str, item: &Value) -> bool {
    match name {
        "error" | "errors" | "errorcode" => {
            !item.is_null() && *item != false && *item != 0 && *item != ""
        }
        "ok" | "success" => *item != true,
        "status" | "code" | "statuscode" => {
            let number = if let Some(text) = item.as_str() {
                if matches!(
                    text.to_ascii_lowercase().as_str(),
                    "success" | "ok" | "succeeded"
                ) {
                    return false;
                }
                text.parse::<u64>().ok()
            } else {
                item.as_u64()
            };
            !matches!(number, Some(0 | 200..=299))
        }
        _ => false,
    }
}

fn inspect<'a>(value: &'a Value, blocked: &mut Vec<&'a str>, concealed: bool) -> bool {
    match value {
        Value::Array(items) => items.iter().all(|v| inspect(v, blocked, concealed)),
        Value::Object(fields) => fields.iter().all(|(name, item)| {
            let flat = name.to_ascii_lowercase().replace(['-', '_'], "");
            if failed(&flat, item) {
                return false;
            }
            // A password or private key may be nested or repeated under a token-shaped name.
            let container =
                matches!(name.as_str(), "auth" | "tokens" | "session") && item.is_object();
            let hide = concealed
                || (!container
                    && flat != "tokentype"
                    && !explicit(name)
                    && super::response::sensitive(name));
            inspect(item, blocked, hide)
        }),
        Value::String(s) if concealed && !s.is_empty() => {
            blocked.push(s);
            blocked.len() <= 64
        }
        _ => true,
    }
}

/// An explicit expiry is a revocation, not a candidate. Honor it even on a 401 or when the
/// server sends no usable document. The store will check the original authority again.
pub(super) fn deletions(
    headers: &reqwest::header::HeaderMap,
    target: &Url,
    received: i64,
) -> Vec<Limits> {
    headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|raw| {
            let (limits, _) = Limits::parse(raw.to_str().ok()?, target, received)?;
            limits.revoked.then_some(limits)
        })
        .collect()
}

pub(super) fn collect(
    root: &Value,
    headers: &reqwest::header::HeaderMap,
    target: &Url,
    received: i64,
    echoes: &Echoes,
    scope: &super::super::scope::Scope,
    batch: &mut Batch,
) -> Option<Value> {
    let mut parsed = Vec::<(Limits, zeroize::Zeroizing<String>)>::new();
    let mut reliable = true;
    for raw in headers.get_all("set-cookie") {
        let Some((limits, pair)) = raw
            .to_str()
            .ok()
            .and_then(|s| Limits::parse(s, target, received))
        else {
            continue;
        };
        if !limits.intersects(scope) {
            continue;
        }
        if parsed.len() >= 32 {
            reliable = false;
        }
        // Process replacements and deletions in wire order. Different paths never coalesce.
        parsed.retain(|(old, _)| !old.same(&limits));
        if !limits.revoked && reliable {
            parsed.push((limits, pair.into()));
        }
    }
    let mut blocked = Vec::new();
    if !inspect(root, &mut blocked, false) {
        return None;
    }
    let mut view = tokens(root, echoes, batch, &blocked).unwrap_or_else(|| json!({}));
    let mut cookies = Vec::new();
    if !reliable {
        parsed.clear();
    }
    for (limits, pair) in parsed {
        let Some((_, value)) = pair.split_once('=') else {
            continue;
        };
        if !allowed(value, echoes, &blocked)
            || echoes.reflected(&pair)
            || super::response::sensitive(&limits.name)
                && !matches!(
                    limits.name.to_ascii_lowercase().as_str(),
                    "sid"
                        | "session"
                        | "sessionid"
                        | "session_id"
                        | "token"
                        | "access_token"
                        | "refresh_token"
                        | "jwt"
                        | "auth"
                )
        {
            continue;
        }
        if let Some(handle) = batch.add(Candidate {
            value: pair,
            cookie: Some(limits),
        }) {
            cookies.push(json!({"reference":handle}));
        }
    }
    if !cookies.is_empty() {
        view["cookies"] = Value::Array(cookies);
    }
    (!batch.values.is_empty()).then_some(view)
}
