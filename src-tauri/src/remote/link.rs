//! One open connection, as the projects behind it see it. Its numbers last exactly as long as it does: a project may
//! close and open again on the same connection, but nothing it sends there ever repeats an earlier number.
use super::{
    Issue, Office, Result, Route, Session,
    protocol::{CAPABILITIES, MAX_SAFE, MountId, Negotiated, Renewal, RouteProof},
    registration::credentials,
    service::{proofs, secret},
};
use reqwest::header::{HeaderMap, HeaderValue};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError, Weak},
};
use zeroize::Zeroizing;

/// Whom a connection was opened for. Another login, computer or application identity needs a connection of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    pub login: String,
    pub computer: String,
    pub version: u64,
    pub host: String,
}
impl Identity {
    /// A connection is always opened by a registered application. The computer alone could be another product.
    pub fn read(state: &Session) -> Result<Self> {
        let (user, device) = credentials(state)?;
        Ok(Self {
            login: user.login(),
            computer: device.id.clone(),
            version: device.identity_version,
            host: device.host.as_ref().ok_or(Issue::Enroll)?.id.clone(),
        })
    }
}

/// One attempt to open a connection.
pub struct Dial {
    identity: Identity,
    pub(super) route: Route,
    /// Everything the attempt has to prove. None of it belongs in the address, which ends up in logs.
    pub headers: HeaderMap,
}

/// A connection after its greeting. What it was stays known after its end, because the next one has to prove where it comes
/// from.
pub struct Link {
    identity: Identity,
    greeting: Negotiated,
    pub(super) batches: super::sync::Batches,
    used: Mutex<Used>,
    /// Taken away with the connection. Whatever is allowed through it holds only a weak share of this.
    life: Mutex<Option<Arc<()>>>,
}

/// What was already given out on this connection.
struct Used {
    seq: u64,
    mounts: HashMap<String, u64>,
    resume: Zeroizing<String>,
}

/// Advance one counter. A connection that has used up its numbers has to be replaced.
fn next(counter: &mut u64) -> Result<u64> {
    *counter = counter
        .checked_add(1)
        .filter(|n| *n <= MAX_SAFE)
        .ok_or(Issue::Stale)?;
    Ok(*counter)
}

impl Link {
    pub(super) fn new(identity: Identity, mut greeting: Negotiated) -> Self {
        let resume = std::mem::take(&mut *greeting.resume_token).into();
        Self {
            identity,
            greeting,
            batches: Default::default(),
            used: Mutex::new(Used {
                seq: 0,
                mounts: HashMap::new(),
                resume,
            }),
            life: Mutex::new(Some(Arc::default())),
        }
    }

    /// The connection is over. Everything that was allowed through it ends now, in all directories, however busy they are.
    pub(super) fn end(&self) {
        *self.life.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.batches.clear();
    }

    /// Lasts as long as the connection. It has already ended if the connection has.
    pub(super) fn life(&self) -> Weak<()> {
        let life = self.life.lock().unwrap_or_else(PoisonError::into_inner);
        life.as_ref().map(Arc::downgrade).unwrap_or_default()
    }

    pub fn greeting(&self) -> &Negotiated {
        &self.greeting
    }

    /// The controller counts the frames of this login, whichever connection they come from.
    pub(super) fn login(&self) -> &str {
        &self.identity.login
    }

    pub(super) fn serves(&self, identity: &Identity) -> bool {
        self.identity == *identity
    }

    /// The number of the next status, whichever project sends it. Ask for it right before the status is written: a later
    /// one with a lower number would be refused. The controller allows a gap.
    pub(super) fn next_status(&self) -> Result<u64> {
        next(&mut self.used.lock().map_err(|_| Issue::Stale)?.seq)
    }

    /// A new opening of one directory. Its number is higher than every earlier one, also when the project object that
    /// used those is gone.
    pub(super) fn next_mount(&self, binding: &str, revision: u64) -> Result<RouteProof> {
        let mut used = self.used.lock().map_err(|_| Issue::Stale)?;
        let number = next(used.mounts.entry(binding.into()).or_default())?;
        let proof = RouteProof {
            epoch: self.greeting.epoch.clone(),
            binding_id: binding.into(),
            owner_revision: revision,
            mount_id: MountId::new(number).ok_or(Issue::Stale)?,
        };
        proof.valid().then_some(proof).ok_or(Issue::Invalid)
    }

    /// Keep the newest proof for continuing this connection. One that was meant for another connection is ignored.
    pub fn renew(&self, renewal: Renewal) -> Result<()> {
        if renewal.epoch != self.greeting.epoch
            || renewal.connection_id != self.greeting.connection_id
        {
            return Err(Issue::Stale);
        }
        self.used.lock().map_err(|_| Issue::Stale)?.resume = renewal.resume_token;
        Ok(())
    }
}

impl Office {
    /// Prepare a connection for the current login. `previous` is the connection of this process that it replaces. Only
    /// its latest token shows the controller that both belong together; the process number alone is no proof.
    pub async fn dial(&self, previous: Option<&Link>) -> Result<Dial> {
        if self.disabled {
            return Err(Issue::Disabled);
        }
        let state = self.session.read().await;
        let identity = Identity::read(&state)?;
        let (user, device) = credentials(&state)?;
        let mut headers = proofs(Some(user), Some(device))?;
        headers.insert("x-computer-id", secret(&identity.computer)?);
        headers.insert(
            "x-host-capabilities",
            HeaderValue::from_static(CAPABILITIES),
        );
        headers.insert("x-host-process", secret(&self.process.to_string())?);
        if let Some(link) = previous.filter(|link| link.serves(&identity)) {
            let used = link.used.lock().map_err(|_| Issue::Stale)?;
            headers.insert(
                "x-host-previous-connection",
                secret(&link.greeting.connection_id)?,
            );
            headers.insert("x-host-resume-token", secret(&used.resume)?);
        }
        Ok(Dial {
            identity,
            route: user.route,
            headers,
        })
    }

    /// Accept the greeting of a connection, if the login and the application are still those it was opened for.
    pub async fn greeted(&self, dial: &Dial, raw: &[u8]) -> Result<Arc<Link>> {
        let greeting = Negotiated::from_hello(raw)?;
        if Identity::read(&*self.session.read().await)? != dial.identity {
            return Err(Issue::Stale);
        }
        if greeting.identity_version != dial.identity.version
            || greeting.host_id.as_ref() != Some(&dial.identity.host)
        {
            return Err(Issue::Invalid);
        }
        Ok(Arc::new(Link::new(dial.identity.clone(), greeting)))
    }
}

#[cfg(test)]
mod tests;
