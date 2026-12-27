//! Short-lived native response values. Only handles cross the CLI boundary.
use super::cookie::Limits;
use super::{Fault, Fields, Inject, Input, Records, Result, Selection};
use crate::storage::{Area, Store, lock};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use uuid::Uuid;
use zeroize::Zeroizing;

const TTL: Duration = Duration::from_secs(300);
const MAX_PENDING: usize = 128;

/// An owner is frozen at dispatch. A new model round is not a new execution.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Owner {
    pub project: Uuid,
    pub area: Area,
    pub generation: u64,
    pub conversation: Uuid,
    pub context: u64,
    pub execution: Uuid,
    pub item: Uuid,
    pub step: Option<String>,
}

/// Tool input contains no authority. Only the native record supplies the owner, field and link.
pub(crate) struct Patch {
    pub id: String,
    pub revision: Uuid,
    pub name: Option<String>,
    pub description: Option<String>,
    pub url_prefix: Option<String>,
    pub reference: Option<Uuid>,
}

#[derive(Clone)]
pub(crate) struct Update {
    owner: Owner,
    link: super::Link,
    revision: Uuid,
    pub fields: Fields,
    pub label: String,
    pub reference: Option<Uuid>,
}

impl Update {
    fn current<'a>(&self, rows: &'a Records, owner: &Owner) -> Result<&'a super::Record> {
        if self.owner != *owner || owner.project != rows.project {
            return Err(Fault::ScopeMismatch);
        }
        let row = &rows.rows[rows.index(&self.fields.id)?];
        if row.link != self.link || row.revision != self.revision {
            return Err(Fault::StaleRevision);
        }
        row.parent.ok_or(Fault::UserOwned)?;
        rows.usable(row)?;
        Ok(row)
    }
}

pub(crate) struct Candidate {
    pub value: Zeroizing<String>,
    pub cookie: Option<Limits>,
}

#[derive(Default)]
pub(crate) struct Batch {
    pub values: Vec<(Uuid, Candidate)>,
    pub removals: Vec<Limits>,
    deadline: Option<(Instant, i64)>,
}

impl Batch {
    pub(crate) fn with_removals(removals: Vec<Limits>) -> Self {
        Self {
            removals,
            ..Self::default()
        }
    }

    pub(crate) fn add(&mut self, candidate: Candidate) -> Option<String> {
        if self.values.len() >= 16
            || self.values.iter().any(|(_, c)| {
                c.value == candidate.value
                    && match (&c.cookie, &candidate.cookie) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.same(b),
                        _ => false,
                    }
            })
        {
            return None;
        }
        // Start the lifetime at issuance, not after receipt persistence or waiting for the writer.
        self.deadline.get_or_insert_with(|| {
            (
                Instant::now() + TTL,
                super::cookie::now() + TTL.as_secs() as i64,
            )
        });
        let id = Uuid::new_v4();
        self.values.push((id, candidate));
        Some(format!("[credential:{id}]"))
    }
}

#[cfg(test)]
#[test]
fn p07_renewal_cannot_extend_a_batch_beyond_five_minutes() {
    let mut batch = Batch::default();
    let before = Instant::now();
    let candidate = |value: &str| Candidate {
        value: value.to_owned().into(),
        cookie: None,
    };
    batch.add(candidate("first")).unwrap();
    let (until, _) = batch.deadline.unwrap();
    assert!(until >= before + Duration::from_secs(300));
    assert!(until <= Instant::now() + Duration::from_secs(300));
    let elapsed = (before, super::cookie::now());
    batch.deadline = Some(elapsed);
    batch.add(candidate("second")).unwrap();
    assert_eq!(batch.deadline, Some(elapsed));
}

struct Entry {
    owner: Owner,
    source: Selection,
    origin: super::Link,
    derive: bool,
    candidate: Candidate,
    until: Instant,
    expires: i64,
    ready: bool,
}

impl Entry {
    fn permits(&self, fields: &Fields, session: Uuid) -> bool {
        let Some(target) = super::Scope::prefix(&fields.url_prefix) else {
            return false;
        };
        let key = fields.key.as_deref().unwrap_or_default();
        fields.inject == Inject::Header
            && match &self.candidate.cookie {
                Some(limits) => {
                    key.eq_ignore_ascii_case("Cookie")
                        && limits.includes(&target)
                        && limits.active(session)
                }
                None => key.eq_ignore_ascii_case("Authorization"),
            }
    }

    fn live(&self, session: Uuid) -> bool {
        Instant::now() < self.until
            && super::cookie::now() < self.expires
            && self
                .candidate
                .cookie
                .as_ref()
                .is_none_or(|c| c.active(session))
    }
}

#[derive(Default)]
pub(in crate::storage) struct Pool {
    entries: HashMap<Uuid, Entry>,
    wake: Option<std::sync::mpsc::Sender<()>>,
}

/// Owned first by a pending RPC, then by its stream only after exact delivery is proved.
/// No store lease, plaintext or secret copy in the stream or its timers.
pub(crate) struct Lease {
    pool: Weak<Mutex<Pool>>,
    ids: Vec<Uuid>,
}

impl Lease {
    pub(crate) fn activate(&self) {
        if let Some(pool) = self.pool.upgrade()
            && let Ok(mut pool) = pool.lock()
        {
            for id in &self.ids {
                if let Some(entry) = pool.entries.get_mut(id) {
                    entry.ready = true;
                }
            }
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(pool) = self.pool.upgrade()
            && let Ok(mut pool) = pool.lock()
        {
            for id in &self.ids {
                pool.entries.remove(id);
            }
        }
    }
}

impl Pool {
    pub(in crate::storage) fn clear(&mut self) {
        self.entries.clear();
    }

    /// One expirer per store, holding only a weak pointer while waiting. No CLI activity is needed.
    fn schedule(&mut self, pool: Weak<Mutex<Pool>>, session: Uuid) -> Result<()> {
        if let Some(wake) = &self.wake
            && wake.send(()).is_ok()
        {
            return Ok(());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("credential-expiry".into())
            .spawn(move || {
                loop {
                    let delay = {
                        let Some(p) = pool.upgrade() else {
                            break;
                        };
                        let Ok(mut p) = p.lock() else {
                            break;
                        };
                        p.entries.retain(|_, e| e.live(session));
                        let Some(next) = p.entries.values().map(|e| e.until).min() else {
                            p.wake = None;
                            break;
                        };
                        next.saturating_duration_since(Instant::now())
                            .min(Duration::from_secs(1))
                    };
                    if matches!(
                        rx.recv_timeout(delay),
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
                    ) {
                        break;
                    }
                }
            })
            .map_err(|_| Fault::Unavailable)?;
        self.wake = Some(tx);
        Ok(())
    }

    pub(super) fn revoke(&mut self, project: Uuid, current: Option<&Records>) {
        self.entries.retain(|_, e| {
            e.owner.project != project
                || current.is_some_and(|rows| rows.recheck(&e.source).is_ok())
        });
    }
}

impl Store {
    /// Install a batch only under the project writer. The source may have been edited during I/O.
    pub(crate) fn pending_references(
        &self,
        owner: Owner,
        source: &Selection,
        mut batch: Batch,
    ) -> Result<Option<Lease>> {
        let project = owner.project;
        let session = self.credential_session;
        let pool = Arc::downgrade(&self.credential_references);
        self.credentials_at(project, None, |records| {
            let parent = records.current(source)?;
            if parent.scope.target(source.target.as_str()).as_ref() != Some(&source.target) {
                return Err(Fault::ScopeMismatch);
            }
            let origin = parent.parent.unwrap_or(source.link);
            // An automatic source can refresh itself, never derive a sibling or a grandchild.
            let derive = parent.parent.is_none();
            let mut cache = lock(&self.credential_references)?;
            cache.entries.retain(|_, e| e.live(session));
            // A deletion can affect only cookies issued to this same source and origin.
            for deleted in &batch.removals {
                cache.entries.retain(|_, e| {
                    !(e.owner.project == project
                        && e.origin == origin
                        && e.candidate.cookie.as_ref().is_some_and(|c| c.same(deleted)))
                });
                for row in &mut records.rows {
                    if row.parent == Some(origin)
                        && let Some(c) = &mut row.cookie
                        && c.same(deleted)
                        && !c.revoked
                    {
                        c.revoked = true;
                        row.revision = Uuid::new_v4();
                        records.revision = Uuid::new_v4();
                    }
                }
            }
            if batch.values.is_empty() {
                return Ok(None);
            }
            let Some((until, expires)) = batch.deadline else {
                return Ok(None);
            };
            if Instant::now() >= until
                || super::cookie::now() >= expires
                || cache.entries.len() + batch.values.len() > MAX_PENDING
                || batch.values.iter().any(|(_, candidate)| {
                    candidate
                        .cookie
                        .as_ref()
                        .is_some_and(|c| !c.active(session))
                })
            {
                return Ok(None);
            }
            if cache.schedule(pool.clone(), session).is_err() {
                return Ok(None);
            }
            let mut ids = Vec::new();
            for (id, mut candidate) in batch.values.drain(..) {
                if let Some(c) = &mut candidate.cookie
                    && c.expires.is_none()
                {
                    c.session = Some(session);
                }
                ids.push(id);
                cache.entries.insert(
                    id,
                    Entry {
                        owner: owner.clone(),
                        source: source.clone(),
                        origin,
                        derive,
                        candidate,
                        until,
                        expires,
                        ready: false,
                    },
                );
            }
            Ok(Some(Lease { pool, ids }))
        })
    }

    pub(crate) fn reference_current(&self, owner: &Owner, id: Uuid, fields: &Fields) -> bool {
        let Ok(cache) = lock(&self.credential_references) else {
            return false;
        };
        cache.entries.get(&id).is_some_and(|e| {
            e.ready
                && e.derive
                && e.owner == *owner
                && e.live(self.credential_session)
                && e.permits(fields, self.credential_session)
        })
    }

    #[cfg(test)]
    pub(crate) fn expire_reference(&self, id: Uuid) {
        let mut pool = self.credential_references.lock().unwrap();
        pool.entries.get_mut(&id).unwrap().until = Instant::now();
        pool.wake.as_ref().unwrap().send(()).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn has_reference(&self, id: Uuid) -> bool {
        self.credential_references
            .lock()
            .unwrap()
            .entries
            .contains_key(&id)
    }

    pub(crate) fn prepare_update(&self, owner: &Owner, patch: Patch) -> Result<Update> {
        self.credentials_at(owner.project, None, |rows| {
            let row = &rows.rows[rows.index(&patch.id)?];
            if row.parent.is_none() {
                return Err(Fault::UserOwned);
            }
            if row.fields.id != patch.id || row.revision != patch.revision {
                return Err(Fault::StaleRevision);
            }
            rows.usable(row)?;
            let mut fields = row.fields.clone();
            if let Some(name) = patch.name {
                fields.name = name;
            }
            if let Some(description) = patch.description {
                fields.description = description;
            }
            if let Some(prefix) = patch.url_prefix {
                fields.url_prefix = prefix;
            }
            if !row.scope.includes(&fields.validate()?) {
                return Err(Fault::ScopeMismatch);
            }
            let update = Update {
                owner: owner.clone(),
                link: row.link,
                revision: row.revision,
                fields,
                label: row.fields.name.clone(),
                reference: patch.reference,
            };
            self.check_update(rows, owner, &update)?;
            Ok(update)
        })
    }

    pub(crate) fn update_current(&self, owner: &Owner, update: &Update) -> Result<()> {
        self.credentials_at(owner.project, None, |rows| {
            self.check_update(rows, owner, update)
        })
    }

    fn check_update(&self, rows: &Records, owner: &Owner, update: &Update) -> Result<()> {
        let row = update.current(rows, owner)?;
        if let Some(handle) = update.reference {
            let cache = lock(&self.credential_references)?;
            let entry = cache
                .entries
                .get(&handle)
                .filter(|e| e.ready && e.owner == *owner)
                .ok_or(Fault::RequestExpired)?;
            self.check_candidate(rows, entry, &update.fields, Some(row))?;
        }
        Ok(())
    }

    /// Validate the exact request, original grant and destination snapshot, never just a public ID.
    fn check_candidate(
        &self,
        rows: &Records,
        entry: &Entry,
        fields: &Fields,
        destination: Option<&super::Record>,
    ) -> Result<()> {
        let source = rows.current(&entry.source)?;
        if !entry.live(self.credential_session) {
            return Err(Fault::RequestExpired);
        }
        let scope = super::Scope::prefix(&fields.url_prefix).ok_or(Fault::ScopeMismatch)?;
        if !source.scope.includes(&scope)
            || source.scope.target(entry.source.target.as_str()).as_ref()
                != Some(&entry.source.target)
        {
            return Err(Fault::ScopeMismatch);
        }
        if let Some(row) = destination {
            if row.parent != Some(entry.origin)
                || !entry.source.updates.contains(&(row.link, row.revision))
                || (source.link != row.link && Some(source.link) != row.parent)
            {
                return Err(Fault::StaleRevision);
            }
            match (&row.cookie, &entry.candidate.cookie) {
                (None, None) => {}
                (Some(old), Some(new)) if old.name == new.name && (!old.secure || new.secure) => {}
                _ => return Err(Fault::ScopeMismatch),
            }
        } else if !entry.derive || source.parent.is_some() {
            return Err(Fault::ScopeMismatch);
        }
        if !entry.permits(fields, self.credential_session) {
            return Err(Fault::InvalidHeader);
        }
        Ok(())
    }

    /// A removed entry is the exclusive reservation. Never put it back, even if publication or
    /// delivery fails. The stream mutex and the project writer serialize the final checks.
    #[cfg(test)]
    pub(crate) fn derive_reference(
        &self,
        owner: &Owner,
        reference: Uuid,
        fields: Fields,
        stamp: Option<&str>,
        full: bool,
    ) -> Result<Uuid> {
        self.derive_operation(owner, reference, fields, stamp, full, Uuid::new_v4())
    }

    pub(crate) fn derive_operation(
        &self,
        owner: &Owner,
        reference: Uuid,
        fields: Fields,
        stamp: Option<&str>,
        full: bool,
        operation: Uuid,
    ) -> Result<Uuid> {
        self.credentials_at(owner.project, stamp, |rows| {
            self.credential_policy(owner, full)?;
            let entry = self.reserve(owner, reference)?;
            self.check_candidate(rows, &entry, &fields, None)?;
            let Candidate { value, cookie } = entry.candidate;
            rows.derive_at(&entry.source, fields, Input::Text(value), operation)?;
            let row = rows.rows.last_mut().ok_or(Fault::Missing)?;
            row.cookie = cookie;
            Ok(row.revision)
        })
    }

    pub(crate) fn update_operation(
        &self,
        owner: &Owner,
        update: &Update,
        full: bool,
        operation: Uuid,
    ) -> Result<Uuid> {
        self.credentials_at(owner.project, None, |rows| {
            self.credential_policy(owner, full)?;
            if operation.is_nil() || rows.rows.iter().any(|r| r.revision == operation) {
                return Err(Fault::StaleRevision);
            }
            let row = update.current(rows, owner)?;
            let entry = update
                .reference
                .map(|id| self.reserve(owner, id))
                .transpose()?;
            if let Some(e) = &entry {
                self.check_candidate(rows, e, &update.fields, Some(row))?;
            }
            let index = rows.index(&update.fields.id)?;
            if let Some(Entry {
                source,
                candidate: Candidate { value, cookie },
                ..
            }) = entry
            {
                rows.update_automatic(
                    update.revision,
                    update.fields.clone(),
                    Some((&source, Input::Text(value))),
                )?;
                rows.rows[index].cookie = cookie;
            } else {
                rows.update_automatic(update.revision, update.fields.clone(), None)?;
            }
            rows.rows[index].revision = operation;
            Ok(operation)
        })
    }

    fn credential_policy(&self, owner: &Owner, full: bool) -> Result<()> {
        let project = self.project(owner.project)?;
        let policy = match owner.area {
            Area::Main => project.main,
            Area::Parallel => project.parallel,
        }
        .policy()?;
        if (policy.permission_mode == crate::storage::Permission::BypassPermissions) != full {
            return Err(Fault::StaleRevision);
        }
        Ok(())
    }

    /// Only a ready reference of this execution can be consumed. No failure restores it.
    fn reserve(&self, owner: &Owner, reference: Uuid) -> Result<Entry> {
        let mut cache = lock(&self.credential_references)?;
        cache.entries.retain(|_, e| e.live(self.credential_session));
        if !cache
            .entries
            .get(&reference)
            .is_some_and(|e| e.ready && e.owner == *owner)
        {
            return Err(Fault::RequestExpired);
        }
        cache
            .entries
            .remove(&reference)
            .ok_or(Fault::RequestExpired)
    }
}
