//! Validate without changing the string that will be stored. In particular, JSON-looking text is text.
use super::{Fault, Fields, Inject, Result};
use serde::{Deserialize, Deserializer, de};
use std::{collections::HashSet, fmt};
use zeroize::Zeroizing;

const MAX_VALUE: usize = 64 * 1024;

/// Write-only input. Keep even a JSON object as source text until a merge is required.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Input {
    Text(#[serde(deserialize_with = "secret")] Zeroizing<String>),
    Json(#[serde(deserialize_with = "secret")] Zeroizing<String>),
}

fn secret<'de, D: Deserializer<'de>>(input: D) -> std::result::Result<Zeroizing<String>, D::Error> {
    String::deserialize(input).map(Zeroizing::new)
}

impl Input {
    pub(super) fn validate(&self, fields: &Fields) -> Result<()> {
        let (Self::Text(raw) | Self::Json(raw)) = self;
        if raw.is_empty() {
            return Err(Fault::InvalidValue);
        }
        if raw.len() > MAX_VALUE {
            return Err(Fault::Limit);
        }
        match (fields.inject, self) {
            (Inject::Body, Self::Text(_)) => Ok(()),
            (Inject::Body, Self::Json(_)) => object(raw),
            (Inject::Header, Self::Json(_)) => Err(Fault::InvalidHeader),
            (Inject::Header, Self::Text(_)) => {
                let key = fields.key.as_deref().ok_or(Fault::InvalidHeader)?;
                if key.len() + raw.len() > crate::http_tool::HEADER_LIMIT {
                    return Err(Fault::Limit);
                }
                // Reject HTTP whitespace that a transport could strip. Never repair a value.
                if raw.trim() != raw.as_str()
                    || reqwest::header::HeaderValue::from_str(raw).is_err()
                {
                    return Err(Fault::InvalidHeader);
                }
                Ok(())
            }
        }
    }
}

/// serde_json::Value silently replaces earlier fields. Check names at every depth, including
/// objects in arrays, before anything is collapsed to a map. Don't copy the secret string values.
pub(crate) fn object(raw: &str) -> Result<()> {
    if !raw.trim_start().starts_with('{') {
        return Err(Fault::InvalidBody);
    }
    let mut parser = serde_json::Deserializer::from_str(raw);
    de::Deserializer::deserialize_map(&mut parser, Unique)
        .and_then(|()| parser.end())
        .map_err(|error| {
            // Keep only coordinates. serde_json counts UTF-8 bytes, not visible characters.
            let line = error.line().max(1);
            let text = raw.split('\n').nth(line - 1).unwrap_or_default();
            let offset = text.floor_char_boundary(error.column().saturating_sub(1));
            Fault::InvalidJson {
                line,
                column: text[..offset].chars().count() + 1,
            }
        })
}

struct Unique;
impl<'de> de::DeserializeSeed<'de> for Unique {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, input: D) -> std::result::Result<(), D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> de::Visitor<'de> for Unique {
    type Value = ();
    fn expecting(&self, fmt: &mut fmt::Formatter) -> fmt::Result {
        fmt.write_str("a JSON object with unique keys")
    }
    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
        let mut keys = HashSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if !keys.insert(name) {
                return Err(de::Error::custom("duplicate key"));
            }
            map.next_value_seed(Unique)?;
        }
        Ok(())
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        while seq.next_element_seed(Unique)?.is_some() {}
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_bool<E>(self, _: bool) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> std::result::Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> std::result::Result<(), E> {
        Ok(())
    }
}
