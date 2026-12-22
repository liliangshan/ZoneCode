//! Binary v1: fixed header, bounded independently sealed records, then a GCM tag
//! over the complete index and ciphertext. Even an empty vault authenticates the key.
use super::{Binding, Error, Result, Scope, Uuid};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    rand::{SecureRandom, SystemRandom},
};
use std::collections::{BTreeMap, HashSet};
use zeroize::Zeroizing;

pub(super) const LIMIT: usize = 16 * 1024 * 1024;
const COUNT: usize = 4096;
const MAX: usize = 64 * 1024;
const MAGIC: &[u8; 8] = b"ZCVAULT\x01";
const TAG: usize = 16;
const NONCE: usize = 12;
const BAD: Error = Error::InvalidData;

pub(super) fn random(bytes: &mut [u8]) -> Result<()> {
    SystemRandom::new().fill(bytes).map_err(|_| Error::KeyStore)
}
fn nonce() -> Result<[u8; NONCE]> {
    let mut n = [0; NONCE];
    random(&mut n)?;
    Ok(n)
}
fn cipher(key: &[u8]) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, key).map_err(|_| BAD)?,
    ))
}
fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N]> {
    let (field, rest) = bytes.split_at_checked(N).ok_or(BAD)?;
    *bytes = rest;
    field.try_into().map_err(|_| BAD)
}
fn aad(vault: Uuid, entry: Uuid, scope: Scope) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.push(1);
    out.extend(vault.as_bytes());
    out.extend(entry.as_bytes());
    out.push(scope.kind);
    out.extend(scope.owner.as_bytes());
    out.extend(scope.target);
    out
}
struct Record {
    scope: Scope,
    nonce: [u8; NONCE],
    sealed: Vec<u8>,
}
pub(super) struct File {
    pub id: Uuid,
    pub revision: u64,
    records: BTreeMap<Uuid, Record>,
}
impl File {
    pub fn empty(id: Uuid) -> Self {
        Self {
            id,
            revision: 0,
            records: BTreeMap::new(),
        }
    }
    /// Only the authenticated index selects the current set. A second selector,
    /// mismatched owner, wrong purpose or non-SHA-256 payload is not a valid vault.
    pub fn runtime(&self) -> Result<Option<Binding>> {
        let mut found = None;
        for (&id, record) in &self.records {
            if record.scope.kind != super::RUNTIME {
                continue;
            }
            let binding = Binding::runtime(self.id, id);
            if found.is_some() || record.scope != binding.scope || record.sealed.len() != TAG + 32 {
                return Err(BAD);
            }
            found = Some(binding);
        }
        Ok(found)
    }
    pub fn contains(&self, b: Binding) -> bool {
        b.vault == self.id
            && self
                .records
                .get(&b.entry)
                .is_some_and(|v| v.scope == b.scope)
    }
    pub fn open(&self, key: &[u8], b: Binding) -> Result<Zeroizing<Vec<u8>>> {
        if !self.contains(b) {
            return Err(BAD);
        }
        let r = self.records.get(&b.entry).ok_or(BAD)?;
        let mut data = Zeroizing::new(r.sealed.clone());
        let len = cipher(key)?
            .open_in_place(
                Nonce::assume_unique_for_key(r.nonce),
                Aad::from(aad(self.id, b.entry, b.scope)),
                &mut data,
            )
            .map_err(|_| BAD)?
            .len();
        data.truncate(len);
        Ok(data)
    }
    pub fn insert(&mut self, key: &[u8], b: Binding, secret: &[u8]) -> Result<()> {
        if self.id != b.vault
            || self.records.contains_key(&b.entry)
            || self.records.len() >= COUNT
            || !(1..=MAX).contains(&secret.len())
        {
            return Err(BAD);
        }
        let n = nonce()?;
        if self.records.values().any(|r| r.nonce == n) {
            return Err(Error::KeyStore);
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(secret.len() + TAG));
        bytes.extend_from_slice(secret);
        cipher(key)?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(n),
                Aad::from(aad(self.id, b.entry, b.scope)),
                &mut *bytes,
            )
            .map_err(|_| BAD)?;
        self.records.insert(
            b.entry,
            Record {
                scope: b.scope,
                nonce: n,
                sealed: std::mem::take(&mut *bytes),
            },
        );
        Ok(())
    }
    pub fn remove(&mut self, b: Binding) -> Result<()> {
        if !self.contains(b) {
            return Err(BAD);
        }
        self.records.remove(&b.entry);
        Ok(())
    }
    pub fn retain(&mut self, ids: &HashSet<Uuid>) -> bool {
        let n = self.records.len();
        self.records.retain(|id, _| ids.contains(id));
        self.records.len() != n
    }
    pub fn encode(&mut self, key: &[u8]) -> Result<Vec<u8>> {
        self.revision = self.revision.checked_add(1).ok_or(BAD)?;
        let mut out = MAGIC.to_vec();
        out.push(0);
        out.extend(self.id.as_bytes());
        out.extend(self.revision.to_be_bytes());
        out.extend((self.records.len() as u32).to_be_bytes());
        let n = nonce()?;
        for (entry, r) in &self.records {
            if r.nonce == n {
                return Err(Error::KeyStore);
            }
            out.extend(entry.as_bytes());
            out.push(r.scope.kind);
            out.extend(r.scope.owner.as_bytes());
            out.extend(r.scope.target);
            out.extend(r.nonce);
            out.extend((r.sealed.len() as u32).to_be_bytes());
            out.extend(&r.sealed);
            if out.len() > LIMIT - NONCE - TAG {
                return Err(Error::StorageFull);
            }
        }
        let tag = cipher(key)?
            .seal_in_place_separate_tag(Nonce::assume_unique_for_key(n), Aad::from(&out), &mut [])
            .map_err(|_| BAD)?;
        out.extend(n);
        out.extend(tag.as_ref());
        Ok(out)
    }
    pub fn decode(bytes: &[u8], id: Uuid, key: &[u8]) -> Result<Self> {
        if !(37 + NONCE + TAG..=LIMIT).contains(&bytes.len()) {
            return Err(BAD);
        }
        let (mut body, mut end) = bytes.split_at(bytes.len() - NONCE - TAG);
        let n = take(&mut end)?;
        let mut tag = take::<TAG>(&mut end)?;
        cipher(key)?
            .open_in_place(Nonce::assume_unique_for_key(n), Aad::from(body), &mut tag)
            .map_err(|_| BAD)?;
        if &take::<8>(&mut body)? != MAGIC
            || take::<1>(&mut body)? != [0]
            || Uuid::from_bytes(take(&mut body)?) != id
        {
            return Err(BAD);
        }
        let revision = u64::from_be_bytes(take(&mut body)?);
        let count = u32::from_be_bytes(take(&mut body)?) as usize;
        if revision == 0 || count > COUNT {
            return Err(BAD);
        }
        let mut records = BTreeMap::new();
        let mut nonces = HashSet::from([n]);
        for _ in 0..count {
            let entry = Uuid::from_bytes(take(&mut body)?);
            let scope = Scope {
                kind: take::<1>(&mut body)?[0],
                owner: Uuid::from_bytes(take(&mut body)?),
                target: take(&mut body)?,
            };
            let nonce = take(&mut body)?;
            let len = u32::from_be_bytes(take(&mut body)?) as usize;
            if entry.is_nil()
                || !(1..=super::RUNTIME).contains(&scope.kind)
                || scope.owner.is_nil()
                || !nonces.insert(nonce)
                || !(TAG + 1..=MAX + TAG).contains(&len)
            {
                return Err(BAD);
            }
            let (data, rest) = body.split_at_checked(len).ok_or(BAD)?;
            body = rest;
            if records
                .insert(
                    entry,
                    Record {
                        scope,
                        nonce,
                        sealed: data.to_vec(),
                    },
                )
                .is_some()
            {
                return Err(BAD);
            }
        }
        if !body.is_empty() {
            return Err(BAD);
        }
        Ok(Self {
            id,
            revision,
            records,
        })
    }
}
