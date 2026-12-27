//! Authenticated, project-bound snapshots. Only this module handles the plaintext wire format.
use super::{Fault, Fields, Input, Link, MAX_ROWS, Record, Records, Result};
use crate::storage::Store;
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(super) const LIMIT: usize = 4 * 1024 * 1024;
const MAGIC: &[u8; 5] = b"ZCRED";
const VERSION: u8 = 1;
const HEADER: usize = MAGIC.len() + 1 + 16 + 16;
const NONCE: usize = 12;
const TAG: usize = 16;
const BAD: Fault = Fault::Damaged;

pub(super) struct Cipher {
    vault: Uuid,
    project: Uuid,
    key: LessSafeKey,
}

impl Cipher {
    pub(super) fn new(store: &Store, project: Uuid) -> Result<Self> {
        let (vault, material) = store
            .project_credential_key(project)
            .map_err(|_| Fault::Locked)?;
        let key = UnboundKey::new(&AES_256_GCM, &*material).map_err(|_| Fault::Locked)?;
        Ok(Self {
            vault,
            project,
            key: LessSafeKey::new(key),
        })
    }

    pub(super) fn seal(&self, records: &Records) -> Result<Vec<u8>> {
        if self.project != records.project || records.revision.is_nil() {
            return Err(Fault::ScopeMismatch);
        }
        let mut body = encode(records)?;
        let mut out = Vec::with_capacity(HEADER + NONCE + body.len() + TAG);
        out.extend(MAGIC);
        out.push(VERSION);
        out.extend(self.vault.as_bytes());
        out.extend(self.project.as_bytes());
        let mut nonce = [0; NONCE];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| Fault::Storage)?;
        let tag = self
            .key
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(&out),
                &mut body,
            )
            .map_err(|_| Fault::Storage)?;
        out.extend(nonce);
        out.extend_from_slice(&body);
        out.extend(tag.as_ref());
        Ok(out)
    }

    pub(super) fn open(&self, bytes: &[u8]) -> Result<Records> {
        if bytes.len() > LIMIT || !bytes.starts_with(MAGIC) {
            return Err(BAD);
        }
        match bytes.get(MAGIC.len()) {
            Some(&VERSION) => (),
            Some(&v) if v > VERSION => return Err(Fault::Newer),
            _ => return Err(BAD),
        }
        let (header, rest) = bytes.split_at_checked(HEADER).ok_or(BAD)?;
        if &header[MAGIC.len() + 1..HEADER - 16] != self.vault.as_bytes()
            || &header[HEADER - 16..] != self.project.as_bytes()
        {
            return Err(Fault::Foreign);
        }
        let (nonce, encrypted) = rest.split_at_checked(NONCE).ok_or(BAD)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| BAD)?;
        let mut body = Zeroizing::new(encrypted.to_vec());
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(header), &mut body)
            .map_err(|_| BAD)?;
        decode(self.project, plain)
    }
}

/// No value in this type. The value bytes follow the metadata and are never JSON-escaped or trimmed.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Metadata {
    fields: Fields,
    link: Link,
    parent: Option<Link>,
    revision: Uuid,
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cookie: Option<super::cookie::Limits>,
    json: bool,
}

/// v1 payload: list revision, then a length-prefixed metadata/value pair per row until EOF.
/// Compute capacity first so a Vec growth never leaves a discarded copy of a secret.
fn encode(records: &Records) -> Result<Zeroizing<Vec<u8>>> {
    let mut size = 16;
    let mut parts = Vec::with_capacity(records.rows.len());
    for row in &records.rows {
        let (json, value) = match &row.input {
            Input::Text(s) => (false, s.as_bytes()),
            Input::Json(s) => (true, s.as_bytes()),
        };
        let meta = serde_json::to_vec(&Metadata {
            fields: row.fields.clone(),
            link: row.link,
            parent: row.parent,
            revision: row.revision,
            enabled: row.enabled,
            cookie: row.cookie.clone(),
            json,
        })
        .map_err(|_| Fault::Storage)?;
        size += 8 + meta.len() + value.len();
        if size > LIMIT - HEADER - NONCE - TAG {
            return Err(Fault::Limit);
        }
        parts.push((meta, value));
    }
    let mut out = Zeroizing::new(Vec::with_capacity(size));
    out.extend(records.revision.as_bytes());
    for (meta, value) in parts {
        for part in [meta.as_slice(), value] {
            out.extend((part.len() as u32).to_le_bytes());
            out.extend_from_slice(part);
        }
    }
    Ok(out)
}

fn take<'a>(body: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (field, rest) = body.split_at_checked(len).ok_or(BAD)?;
    *body = rest;
    Ok(field)
}

fn part<'a>(body: &mut &'a [u8]) -> Result<&'a [u8]> {
    let len = u32::from_le_bytes(take(body, 4)?.try_into().map_err(|_| BAD)?) as usize;
    take(body, len)
}

fn decode(project: Uuid, mut body: &[u8]) -> Result<Records> {
    let revision = Uuid::from_slice(take(&mut body, 16)?).map_err(|_| BAD)?;
    if revision.is_nil() {
        return Err(BAD);
    }
    let mut identities = HashSet::new();
    let mut book = Records {
        project,
        revision,
        rows: Vec::new(),
    };
    while !body.is_empty() {
        if book.rows.len() == MAX_ROWS {
            return Err(BAD);
        }
        let Metadata {
            mut fields,
            link,
            parent,
            revision,
            enabled,
            cookie,
            json,
        } = serde_json::from_slice(part(&mut body)?).map_err(|_| BAD)?;
        if link.identity.is_nil()
            || link.authority.is_nil()
            || revision.is_nil()
            || !identities.insert(link.identity)
            || book.index(&fields.id).is_ok()
            || parent.is_some_and(|p| {
                p.identity.is_nil() || p.authority.is_nil() || p.identity == link.identity
            })
        {
            return Err(BAD);
        }
        let scope = fields.validate().map_err(|_| BAD)?;
        let value = Zeroizing::new(
            std::str::from_utf8(part(&mut body)?)
                .map_err(|_| BAD)?
                .to_owned(),
        );
        let input = if json {
            Input::Json(value)
        } else {
            Input::Text(value)
        };
        input.validate(&fields).map_err(|_| BAD)?;
        if let Some(c) = &cookie
            && (parent.is_none()
                || !c.includes(&scope)
                || !fields
                    .key
                    .as_deref()
                    .is_some_and(|key| key.eq_ignore_ascii_case("cookie"))
                || c.expires.is_none() == c.session.is_none()
                || !matches!(&input,Input::Text(pair) if pair.split_once('=').is_some_and(|(name,_)|name==c.name)))
        {
            return Err(BAD);
        }
        book.rows.push(Record {
            fields,
            scope,
            input,
            link,
            revision,
            parent,
            cookie,
            enabled,
        });
    }
    // Missing or superseded parents are intentional: the child stays visible but unusable.
    Ok(book)
}
