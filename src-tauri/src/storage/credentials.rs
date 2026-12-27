//! Project credentials. Only native code assigns identity, revisions and origin.
use crate::http_tool::{header_name, scope::Scope};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

pub(crate) mod cookie;
mod disk;
pub(crate) mod receipt;
pub(crate) mod reference;
mod sealed;
#[cfg(test)]
mod tests;
mod value;

pub(super) use disk::Reviews;
pub use disk::{Recovery, Restore};
pub use value::Input;
pub(crate) use value::object as unique_object;

const MAX_ROWS: usize = 200;

/// Safe for a form or tool error. Never carry a value, URL or parser diagnostic.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Fault {
    InvalidRequest,
    RequestExpired,
    DeliveryFailed,
    InvalidId,
    InvalidLabel,
    InvalidUrl,
    InvalidHeader,
    InvalidValue,
    InvalidBody,
    InvalidJson { line: usize, column: usize },
    ScopeMismatch,
    Duplicate,
    Limit,
    Missing,
    StaleRevision,
    Disabled,
    SourceRevoked,
    UserOwned,
    ReplacementRequired,
    Locked,
    Unavailable,
    Damaged,
    Foreign,
    Newer,
    UnsafePath,
    Storage,
    StorageFull,
    DurabilityUncertain,
    RestoreRequired,
    RecoveryConflict,
}

type Result<T> = std::result::Result<T, Fault>;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Inject {
    Header,
    Body,
}

#[derive(Clone, Copy, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    User,
    Automatic,
}

/// Only these fields can be proposed by a caller. In particular there is no authentication scheme.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fields {
    pub id: String,
    pub name: String,
    pub description: String,
    pub url_prefix: String,
    pub inject: Inject,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_key"
    )]
    pub key: Option<String>,
}

fn present_key<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

impl Fields {
    pub(crate) fn validate(&mut self) -> Result<Scope> {
        if !(1..=64).contains(&self.id.len())
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Fault::InvalidId);
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > 120
            || self.description.chars().count() > 1024
            || self
                .name
                .chars()
                .chain(self.description.chars())
                .any(char::is_control)
        {
            return Err(Fault::InvalidLabel);
        }
        match (self.inject, self.key.as_deref()) {
            (Inject::Header, Some(name)) if name.len() <= 256 && header_name(name).is_ok() => {}
            (Inject::Body, None) => {}
            _ => return Err(Fault::InvalidHeader),
        }
        let scope = Scope::prefix(&self.url_prefix).ok_or(Fault::InvalidUrl)?;
        self.url_prefix = scope.address().to_owned();
        Ok(scope)
    }

    fn same_field(&self, other: &Self) -> bool {
        self.inject == other.inject
            && match (&self.key, &other.key) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (None, None) => true,
                _ => false,
            }
    }
}

/// Storage and dispatch use opaque native IDs, never the display label as authority.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    identity: Uuid,
    authority: Uuid,
}

struct Record {
    fields: Fields,
    scope: Scope,
    input: Input,
    link: Link,
    revision: Uuid,
    parent: Option<Link>,
    cookie: Option<cookie::Limits>,
    enabled: bool,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Revocation {
    SourceRemoved,
    SourceDisabled,
    AuthorityChanged,
    CookieEnded,
}

/// The only serializable projection of a record. A disabled parent cannot be revived by its label.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    #[serde(flatten)]
    pub fields: Fields,
    pub domain: String,
    pub source: Source,
    pub revision: Uuid,
    pub enabled: bool,
    pub source_revoked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_format: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revocation: Option<Revocation>,
}

/// Invalidation only. Readers in either area reload a fresh projection, never a patch.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Changed {
    pub project_id: Uuid,
    pub revision: Uuid,
}

#[derive(Serialize)]
pub struct List {
    pub revision: Uuid,
    pub rows: Vec<Row>,
}

/// A snapshot for a single checked target, never accepted from a webview or model.
#[derive(Clone)]
pub struct Selection {
    project: Uuid,
    link: Link,
    revision: Uuid,
    target: Url,
    // Freeze eligible destinations before I/O. Even a response that arrives after a desktop edit
    // must not replace a different version just because the model learned its new revision.
    updates: std::sync::Arc<[(Link, Uuid)]>,
}

impl Selection {
    pub fn target(&self) -> &Url {
        &self.target
    }
}

/// One isolated working set. Only a successful edit rotates the list revision.
pub struct Records {
    project: Uuid,
    revision: Uuid,
    rows: Vec<Record>,
}

impl Records {
    /// Nil denotes a file that has never existed. Clearing a saved list does not recreate this state.
    pub fn empty(project: Uuid) -> Self {
        Self {
            project,
            revision: Uuid::nil(),
            rows: Vec::new(),
        }
    }

    fn expect(&self, revision: Uuid) -> Result<()> {
        if revision != self.revision {
            return Err(Fault::StaleRevision);
        }
        Ok(())
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.rows
            .iter()
            .position(|r| r.fields.id.eq_ignore_ascii_case(id))
            .ok_or(Fault::Missing)
    }

    fn check_session(&mut self, session: Uuid) {
        for row in &mut self.rows {
            if let Some(c) = &mut row.cookie
                && !c.active(session)
            {
                c.revoked = true;
            }
        }
    }

    fn revocation(&self, row: &Record) -> Option<Revocation> {
        let link = row.parent?;
        let Some(parent) = self.rows.iter().find(|p| p.link.identity == link.identity) else {
            return Some(Revocation::SourceRemoved);
        };
        if !parent.enabled {
            return Some(Revocation::SourceDisabled);
        }
        if parent.link != link || parent.parent.is_some() || !parent.scope.includes(&row.scope) {
            return Some(Revocation::AuthorityChanged);
        }
        row.cookie
            .as_ref()
            .is_some_and(|c| c.revoked || c.expires.is_some_and(|end| end <= cookie::now()))
            .then_some(Revocation::CookieEnded)
    }

    fn revoked(&self, row: &Record) -> bool {
        self.revocation(row).is_some()
    }

    fn usable(&self, row: &Record) -> Result<()> {
        if !row.enabled {
            return Err(Fault::Disabled);
        }
        if self.revoked(row) {
            return Err(Fault::SourceRevoked);
        }
        Ok(())
    }

    pub fn count(&self) -> usize {
        self.rows.len()
    }

    pub fn revoked_count(&self) -> usize {
        self.rows.iter().filter(|row| self.revoked(row)).count()
    }

    pub fn list(&self) -> List {
        let rows = self
            .rows
            .iter()
            .map(|row| {
                let revocation = self.revocation(row);
                Row {
                    fields: row.fields.clone(),
                    domain: row.scope.domain().to_owned(),
                    source: if row.parent.is_some() {
                        Source::Automatic
                    } else {
                        Source::User
                    },
                    revision: row.revision,
                    enabled: row.enabled,
                    source_revoked: revocation.is_some(),
                    body_format: (row.fields.inject == Inject::Body).then_some(match row.input {
                        Input::Json(_) => "json",
                        Input::Text(_) => "text",
                    }),
                    revocation,
                }
            })
            .collect();
        List {
            revision: self.revision,
            rows,
        }
    }

    /// No guessing by domain, prefix length, or position. Never fall back to an anonymous request.
    pub fn select(&self, id: &str, raw: &str) -> Result<Selection> {
        let row = &self.rows[self.index(id)?];
        self.usable(row)?;
        let target = row.scope.target(raw).ok_or(Fault::ScopeMismatch)?;
        let updates = self
            .rows
            .iter()
            .filter(|candidate| {
                candidate.parent.is_some()
                    && (candidate.link == row.link || candidate.parent == Some(row.link))
                    && self.usable(candidate).is_ok()
            })
            .map(|candidate| (candidate.link, candidate.revision))
            .collect();
        Ok(Selection {
            project: self.project,
            link: row.link,
            revision: row.revision,
            target,
            updates,
        })
    }

    fn current(&self, selected: &Selection) -> Result<&Record> {
        if selected.project != self.project {
            return Err(Fault::ScopeMismatch);
        }
        let row = self
            .rows
            .iter()
            .find(|row| row.link == selected.link && row.revision == selected.revision)
            .ok_or(Fault::StaleRevision)?;
        self.usable(row)?;
        Ok(row)
    }

    pub fn recheck(&self, selected: &Selection) -> Result<()> {
        self.current(selected).map(|_| ())
    }

    /// A desktop form always supplies a user-owned value, even for a model-initiated request.
    pub fn create(&mut self, expected: Uuid, fields: Fields, input: Input) -> Result<()> {
        self.create_from_fill(expected, fields, input, Uuid::new_v4())
    }

    /// A one-shot operation is identified by its native, randomly allocated initial revision.
    /// Neither the model nor the form supplies that revision. It is part of the same sealed write.
    pub(crate) fn create_from_fill(
        &mut self,
        expected: Uuid,
        fields: Fields,
        input: Input,
        operation: Uuid,
    ) -> Result<()> {
        self.expect(expected)?;
        if operation.is_nil() || self.rows.iter().any(|row| row.revision == operation) {
            return Err(Fault::StaleRevision);
        }
        self.insert(fields, input, None, operation)
    }

    /// Native call only, after consuming a response reference. The parent is never a caller-supplied ID.
    pub fn derive(&mut self, from: &Selection, fields: Fields, input: Input) -> Result<()> {
        self.derive_at(from, fields, input, Uuid::new_v4())
    }

    fn derive_at(
        &mut self,
        from: &Selection,
        fields: Fields,
        input: Input,
        operation: Uuid,
    ) -> Result<()> {
        let parent = self.current(from)?;
        if parent.parent.is_some()
            || operation.is_nil()
            || self.rows.iter().any(|row| row.revision == operation)
        {
            return Err(Fault::ScopeMismatch);
        }
        self.insert(fields, input, Some(from.link), operation)
    }

    fn insert(
        &mut self,
        mut fields: Fields,
        input: Input,
        parent: Option<Link>,
        revision: Uuid,
    ) -> Result<()> {
        let scope = fields.validate()?;
        if self.index(&fields.id).is_ok() {
            return Err(Fault::Duplicate);
        }
        if self.rows.len() >= MAX_ROWS {
            return Err(Fault::Limit);
        }
        input.validate(&fields)?;
        let row = Record {
            fields,
            scope,
            input,
            link: Link {
                identity: Uuid::new_v4(),
                authority: Uuid::new_v4(),
            },
            revision,
            parent,
            cookie: None,
            enabled: true,
        };
        if self.revoked(&row) {
            return Err(Fault::ScopeMismatch);
        }
        self.rows.push(row);
        self.revision = Uuid::new_v4();
        Ok(())
    }

    /// Omitted input means keep, never make a new copy. An automatic value cannot silently
    /// acquire broader permissions or change its destination field through an editor.
    pub fn edit(
        &mut self,
        expected: Uuid,
        id: &str,
        fields: Fields,
        replacement: Option<Input>,
    ) -> Result<()> {
        self.expect(expected)?;
        let index = self.index(id)?;
        self.change(index, fields, replacement, true)
    }

    /// The candidate, if any, must have come from this entry or its original user-owned parent.
    /// The row's revision, rather than the whole list's, guards cross-conversation refreshes.
    fn update_automatic(
        &mut self,
        expected: Uuid,
        fields: Fields,
        replacement: Option<(&Selection, Input)>,
    ) -> Result<()> {
        let index = self.index(&fields.id)?;
        let row = &self.rows[index];
        let parent = row.parent.ok_or(Fault::UserOwned)?;
        if row.revision != expected {
            return Err(Fault::StaleRevision);
        }
        self.usable(row)?;
        let input = match replacement {
            None => None,
            Some((from, input)) => {
                let source = self.current(from)?;
                if (source.link != row.link && source.link != parent)
                    || !from.updates.contains(&(row.link, row.revision))
                {
                    return Err(Fault::ScopeMismatch);
                }
                Some(input)
            }
        };
        self.change(index, fields, input, false)
    }

    fn change(
        &mut self,
        index: usize,
        mut fields: Fields,
        replacement: Option<Input>,
        user: bool,
    ) -> Result<()> {
        let row = &mut self.rows[index];
        if fields.id != row.fields.id {
            return Err(Fault::InvalidId);
        }
        let scope = fields.validate()?;
        let same_field = fields.same_field(&row.fields);
        if (!same_field || !row.scope.includes(&scope)) && (!user || replacement.is_none()) {
            return Err(if user {
                Fault::ReplacementRequired
            } else {
                Fault::ScopeMismatch
            });
        }
        if let Some(input) = &replacement {
            input.validate(&fields)?;
        }
        // No fallible operation below: commit field, value and ownership changes together.
        if replacement.is_some() || !same_field || scope.address() != row.scope.address() {
            row.link.authority = Uuid::new_v4();
        }
        if let Some(input) = replacement {
            row.input = input;
            if user {
                row.parent = None;
                row.cookie = None;
            }
        }
        row.fields = fields;
        row.scope = scope;
        row.revision = Uuid::new_v4();
        self.revision = Uuid::new_v4();
        Ok(())
    }

    pub fn set_enabled(&mut self, expected: Uuid, id: &str, enabled: bool) -> Result<()> {
        self.expect(expected)?;
        let index = self.index(id)?;
        if enabled && self.revoked(&self.rows[index]) {
            return Err(Fault::SourceRevoked);
        }
        let row = &mut self.rows[index];
        if row.enabled != enabled {
            row.enabled = enabled;
            row.link.authority = Uuid::new_v4();
            row.revision = Uuid::new_v4();
            self.revision = Uuid::new_v4();
        }
        Ok(())
    }

    pub fn remove(&mut self, expected: Uuid, id: &str) -> Result<()> {
        self.expect(expected)?;
        let index = self.index(id)?;
        self.rows.remove(index);
        self.revision = Uuid::new_v4();
        Ok(())
    }

    pub fn clear(&mut self, expected: Uuid) -> Result<()> {
        self.expect(expected)?;
        self.rows.clear();
        self.revision = Uuid::new_v4();
        Ok(())
    }
}
