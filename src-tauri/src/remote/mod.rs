//! Account, consent and registration protocol. No production socket or dispatch until M5.2 is proven.
pub mod registration;
mod routing;
mod service;
#[cfg(test)]
mod tests;

use crate::storage::{Store, digest, system::OfficeVault};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use service::{Directory, Service};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

/// The login form selects an existing Workspace route, never a credential destination URL.
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    Cn,
    Global,
}
impl Route {
    /// Account and computer keys are both scoped to this immutable service prefix.
    fn base(self) -> &'static str {
        match self {
            Self::Cn => "https://work.hlwidc.com/workspace/api/v1",
            Self::Global => "https://www.zhineng.dev/workspace/api/v1",
        }
    }
}

/// No upstream body, raw network error or secret may become a frontend error message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Issue {
    Offline,
    Login,
    Expired,
    Rejected,
    Invalid,
    Conflict,
    Vault,
    Stale,
    Unconfirmed,
    LocalLogout,
    Disabled,
}
type Result<T> = std::result::Result<T, Issue>;

/// Login and directory consent are separate gestures. No IPC argument can supply a directory URI,
/// a replacement machine, region-specific target or token.
#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Action {
    Login {
        route: Route,
        email: String,
        password: String,
    },
    Authorize {
        project_id: Uuid,
        name: String,
    },
    Revoke {
        project_id: Uuid,
    },
    Refresh {},
    Logout {},
}

/// Credentials are serialized exclusively into the app's account vault, never into an IPC reply.
#[derive(Clone, Serialize, Deserialize)]
struct Account {
    route: Route,
    email: String,
    user_id: String,
    token: String,
    expires_at: u64,
}
impl Drop for Account {
    /// Clear the bearer secret when a session ends or a login is abandoned.
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

/// The local machine proof survives sign-out independently of the account session.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Machine {
    id: String,
    name: String,
    identity_version: u64,
    credential: String,
}
impl Drop for Machine {
    /// Do not leave a machine proof in a discarded state allocation.
    fn drop(&mut self) {
        self.credential.zeroize();
    }
}

/// Only opaque identifiers are interpolated into route segments and credential headers.
fn opaque(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// Validate the user-facing address, not the server's optional legacy username.
fn valid_email(email: &str) -> bool {
    email.len() <= 320
        && !email.chars().any(|c| c.is_control() || c.is_whitespace())
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
}

/// Reject blank, multiline and oversized machine names locally before sending a registration.
fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

impl Account {
    /// Restore only a structurally valid credential from the selected system service.
    fn valid(&self) -> bool {
        valid_email(&self.email) && opaque(&self.user_id) && opaque(&self.token)
    }
    /// A local expiry or an authenticated HTTP 401 ends a login. Network failure never does.
    fn expired(&self) -> bool {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(true, |d| d.as_millis() >= u128::from(self.expires_at))
    }
    /// Keep the same computer isolated across both accounts and service routes.
    fn machine_key(&self) -> String {
        format!(
            "office.machine.{}",
            digest(format!("{}:{}", self.route.base(), self.user_id).as_bytes())
        )
    }
}
impl Machine {
    /// Reject incomplete or invalid computer creation receipts before using them.
    fn valid(&self) -> bool {
        opaque(&self.id)
            && valid_name(&self.name)
            && self.identity_version > 0
            && opaque(&self.credential)
    }
}

/// Device presence is not authorization, CLI readiness, or permission to dispatch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Connection {
    #[default]
    Disconnected,
    Online,
    Offline,
    Unavailable,
}
/// A directory may already belong to an unproven host. Its account may still be valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Grant {
    Authorized,
    MainOnly,
    Unauthorized,
    Conflict,
    Unknown,
}

/// A single, secret-free projection shared by the sidebar, toolbar, composer and settings.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    revision: Uuid,
    email: Option<String>,
    expires_at: Option<u64>,
    computer: Option<String>,
    connection: Connection,
    grants: HashMap<Uuid, Grant>,
    registered_computers: HashMap<Uuid, String>,
    problem: Option<Issue>,
}

/// One native writer serializes refreshes, sign-outs and confirmed directory transitions.
#[derive(Default)]
struct Session {
    user: Option<Account>,
    machine: Option<Machine>,
    revision: Uuid,
    grants: HashMap<Uuid, Grant>,
    registered_computers: HashMap<Uuid, String>,
    connection: Connection,
    locked: bool,
    /// Dropping the last owner fences pending shared work across logout, revocation and conflicts.
    authority: Arc<()>,
    /// Admission only: one mutation may supersede an in-flight read, never another mutation.
    /// A dropped future releases its reservation even if it never reaches publication.
    changing: Weak<()>,
    refreshing: Weak<()>,
}

/// All authenticated requests use only a weak epoch, including each catalog page.
struct Epoch {
    authority: Weak<()>,
    revision: Uuid,
    login: Option<(String, String)>,
    device: Option<(String, u64)>,
}
impl Epoch {
    fn capture(state: &Session) -> Self {
        Self {
            authority: Arc::downgrade(&state.authority),
            revision: state.revision,
            login: state
                .user
                .as_ref()
                .map(|u| (u.machine_key(), digest(u.token.as_bytes()))),
            device: state
                .machine
                .as_ref()
                .map(|m| (m.id.clone(), m.identity_version)),
        }
    }
    fn live(&self) -> Result<()> {
        if self.authority.strong_count() == 0 {
            Err(Issue::Stale)
        } else {
            Ok(())
        }
    }
    fn check(&self, state: &Session) -> Result<()> {
        self.live()?;
        let current = Self::capture(state);
        if self.revision != current.revision
            || self.login != current.login
            || self.device != current.device
            || state.locked
        {
            return Err(Issue::Stale);
        }
        if state.user.as_ref().is_some_and(Account::expired) {
            return Err(Issue::Expired);
        }
        Ok(())
    }
}
impl Session {
    fn fence(&mut self) {
        self.authority = Arc::new(());
        self.revision = Uuid::new_v4();
    }
    /// Never let an expired account appear as a live remote connection.
    fn snapshot(&self, problem: Option<Issue>) -> Snapshot {
        Snapshot {
            revision: self.revision,
            email: self.user.as_ref().map(|u| u.email.clone()),
            expires_at: self.user.as_ref().map(|u| u.expires_at),
            computer: self.machine.as_ref().map(|m| m.name.clone()),
            connection: self.connection,
            grants: self.grants.clone(),
            registered_computers: self.registered_computers.clone(),
            problem: if self.locked {
                Some(Issue::Vault)
            } else {
                problem
            },
        }
    }
    /// Reset only remote state. There is deliberately no runtime, draft or queue handle here.
    fn clear(&mut self) {
        *self = Self {
            revision: Uuid::new_v4(),
            // A superseded transport may still be waiting for its response. Never open
            // a second read lane or mutation while the original future is outstanding.
            changing: self.changing.clone(),
            refreshing: self.refreshing.clone(),
            ..Self::default()
        };
    }
}

/// Native vault interface with an isolated in-memory implementation only for transport tests.
#[derive(Default)]
struct Vault {
    #[cfg(test)]
    memory: std::sync::Mutex<HashMap<String, Zeroizing<Vec<u8>>>>,
    #[cfg(test)]
    system: bool,
}
impl Vault {
    /// Decode exactly one secret; missing and inaccessible storage are different outcomes.
    fn read<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        #[cfg(test)]
        if !self.system {
            return self
                .memory
                .lock()
                .unwrap()
                .get(key)
                .map(|v| serde_json::from_slice(v).map_err(|_| Issue::Vault))
                .transpose();
        }
        OfficeVault::read(key)
            .map_err(|_| Issue::Vault)?
            .map(|v| serde_json::from_slice(&v).map_err(|_| Issue::Vault))
            .transpose()
    }
    /// Do not fall back to files on vault failure. Wipe temporary serialized bytes after use.
    fn write<T: Serialize>(&self, key: &str, value: Option<&T>) -> Result<()> {
        let bytes = value
            .map(|v| {
                serde_json::to_vec(v)
                    .map(Zeroizing::new)
                    .map_err(|_| Issue::Vault)
            })
            .transpose()?;
        #[cfg(test)]
        if !self.system {
            let mut memory = self.memory.lock().unwrap();
            if let Some(data) = bytes {
                memory.insert(key.into(), data);
            } else {
                memory.remove(key);
            }
            return Ok(());
        }
        OfficeVault::replace(key, bytes.as_ref().map(|v| v.as_slice())).map_err(|_| Issue::Vault)
    }
}

const ACCOUNT: &str = "office.account.v1";
/// One owner per application. Probe builds cannot access a real remote identity.
pub struct Office {
    service: Service,
    vault: Vault,
    session: Arc<Mutex<Session>>,
    disabled: bool,
}

/// Use a collision-resistant per-project grant; it is not a CLI session or a remote receiver lease.
fn target(id: Uuid) -> String {
    format!("zonecode-{id}")
}

use routing::{Binding, classify, registered_name};

impl Office {
    /// Restore native state without network calls. Local-only first launch never opens the vault.
    pub fn new(disabled: bool) -> Self {
        let mut office = Self {
            service: Service::default(),
            vault: Vault::default(),
            session: Arc::default(),
            disabled,
        };
        let state = Arc::get_mut(&mut office.session)
            .expect("new session")
            .get_mut();
        state.clear();
        if !disabled && Self::load(&office.vault, state).is_err() {
            state.locked = true;
        }
        office
    }
    /// Never silently recreate a machine when an existing credential cannot be read.
    fn load(vault: &Vault, state: &mut Session) -> Result<()> {
        let Some(user) = vault.read::<Account>(ACCOUNT)? else {
            return Ok(());
        };
        if !user.valid() {
            return Err(Issue::Vault);
        }
        if user.expired() {
            return vault.write::<Account>(ACCOUNT, None);
        }
        let device = vault.read::<Machine>(&user.machine_key())?;
        if device.as_ref().is_some_and(|d| !d.valid()) {
            return Err(Issue::Vault);
        }
        state.user = Some(user);
        state.machine = device;
        state.connection = Connection::Unavailable;
        Ok(())
    }
    /// Return the same cached account on every window mount, without contacting a service.
    pub async fn snapshot(&self) -> Snapshot {
        let state = self.session.lock().await;
        state.snapshot(self.disabled.then_some(Issue::Disabled))
    }
    async fn current(&self, epoch: &Epoch) -> Result<tokio::sync::MutexGuard<'_, Session>> {
        let state = self.session.lock().await;
        epoch.check(&state)?;
        Ok(state)
    }

    /// Read without the session lock. A superseded catalog cannot update even the presence bit.
    async fn refresh(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        changing: Option<(Uuid, Grant)>,
    ) -> Result<()> {
        let (user, machine) = {
            let state = self.current(epoch).await?;
            let Some(user) = state.user.clone() else {
                return Ok(());
            };
            (user, state.machine.clone())
        };
        let rows = self.service.directories(&user, epoch).await?;
        let presence = if let Some(device) = &machine {
            drop(self.current(epoch).await?);
            Some(self.service.presence(&user, device, epoch).await?)
        } else {
            None
        };
        let mut state = self.current(epoch).await?;
        let connection = if let Some((name, online)) = presence {
            if !valid_name(&name) {
                return Err(Issue::Invalid);
            }
            state.machine.as_mut().ok_or(Issue::Stale)?.name = name;
            if online {
                Connection::Online
            } else {
                Connection::Offline
            }
        } else {
            Connection::Disconnected
        };
        let mut grants = HashMap::new();
        let mut registered = HashMap::new();
        for row in store.list_projects().map_err(|_| Issue::Stale)? {
            if let Ok(path) = store.office_directory(row.project_id) {
                // HTTP status cannot prove that an online receiver is this process. Never adopt its epoch.
                let grant = classify(
                    &rows,
                    state.machine.as_ref(),
                    row.project_id,
                    &path,
                    row.parallel_conversation_id,
                    None,
                );
                if grant == Grant::Conflict
                    && let Some(name) = registered_name(&rows, &path)
                {
                    registered.insert(row.project_id, name);
                }
                grants.insert(row.project_id, grant);
            }
        }
        let conflict = if let Some((id, expected)) = changing {
            if grants.get(&id) == Some(&expected) {
                // No provisional positive grant while a mutation or its confirming read is pending.
                grants.insert(id, Grant::Unknown);
                false
            } else {
                true
            }
        } else {
            false
        };
        if state.grants != grants || state.registered_computers != registered {
            state.fence();
            *epoch = Epoch::capture(&state);
        }
        state.registered_computers = registered;
        state.grants = grants;
        state.connection = connection;
        if conflict {
            Err(Issue::Conflict)
        } else {
            Ok(())
        }
    }
    /// Recheck the catalog before a confirmed mutation. A previous success, foreign owner or
    /// unconfirmed result never constitutes consent to replace, recover or retry a binding.
    async fn change(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        id: Uuid,
        name: Option<&str>,
    ) -> Result<()> {
        let allow = name.is_some();
        let expected = {
            let mut state = self.current(epoch).await?;
            let expected = state.grants.get(&id).copied().ok_or(Issue::Stale)?;
            if !matches!(
                (allow, expected),
                (true, Grant::Unauthorized | Grant::MainOnly)
                    | (false, Grant::Authorized | Grant::MainOnly)
            ) {
                return Err(Issue::Stale);
            }
            state.grants.insert(id, Grant::Unknown);
            expected
        };
        let path = store.office_directory(id).map_err(|_| Issue::Stale)?;
        let conversation = store.office_conversation(id).map_err(|_| Issue::Stale)?;
        let original = || {
            if store.office_directory(id).as_deref() != Ok(path.as_str())
                || store.office_conversation(id).ok() != Some(conversation)
            {
                return Err(Issue::Stale);
            }
            Ok(())
        };
        self.refresh(store, epoch, Some((id, expected))).await?;
        original()?;
        let (user, machine) = {
            let state = self.current(epoch).await?;
            (
                state.user.clone().ok_or(Issue::Stale)?,
                state.machine.clone(),
            )
        };
        let device = if let Some(device) = machine {
            device
        } else {
            let name = name.ok_or(Issue::Stale)?.trim();
            if !valid_name(name) {
                return Err(Issue::Invalid);
            }
            let request = digest(format!("{}:{name}", user.machine_key()).as_bytes());
            let machine = self
                .service
                .create(&user, name, &request)
                .await
                .map_err(uncertain)?;
            let mut state = self.current(epoch).await?;
            original()?;
            self.vault.write(&user.machine_key(), Some(&machine))?;
            state.machine = Some(machine.clone());
            *epoch = Epoch::capture(&state);
            state.connection = Connection::Offline;
            machine
        };
        // A single user decision confirms only main. Never recreate a main row when resuming
        // a partial binding, and never undo an uncertain result by deleting a whole directory.
        let mut bindings = Vec::new();
        if !allow || expected == Grant::Unauthorized {
            bindings.push(Binding::main(id));
        }
        if allow {
            bindings.push(Binding::parallel(id, conversation));
        }
        for binding in bindings {
            {
                let mut state = self.current(epoch).await?;
                original()?;
                state.grants.insert(id, Grant::Unknown);
            }
            self.service
                .grant(&user, &device, &path, &binding, allow)
                .await
                .map_err(uncertain)?;
            drop(self.current(epoch).await?);
            original()?;
            let rows = self
                .service
                .directories(&user, epoch)
                .await
                .map_err(uncertain)?;
            let mut state = self.current(epoch).await?;
            original()?;
            let observed = classify(&rows, Some(&device), id, &path, Some(conversation), None);
            if observed == Grant::Conflict {
                state.grants.insert(id, observed);
                if let Some(name) = registered_name(&rows, &path) {
                    state.registered_computers.insert(id, name);
                }
                return Err(Issue::Conflict);
            }
            let required = if !allow {
                Grant::Unauthorized
            } else if binding.area == crate::storage::Area::Main {
                Grant::MainOnly
            } else {
                Grant::Authorized
            };
            if observed != required {
                return Err(Issue::Unconfirmed);
            }
            state.grants.insert(id, observed);
        }
        Ok(())
    }
    /// Commit a login only after a verified server response and successful secure storage.
    async fn apply(&self, store: &Store, epoch: &mut Epoch, action: Action) -> Result<()> {
        match action {
            Action::Login {
                route,
                email,
                password,
            } => {
                let password = Zeroizing::new(password);
                if self.current(epoch).await?.user.is_some() {
                    return Err(Issue::Stale);
                }
                let account = self.service.login(route, email, password).await?;
                let mut state = self.current(epoch).await?;
                let device = self.vault.read::<Machine>(&account.machine_key())?;
                if device.as_ref().is_some_and(|d| !d.valid()) {
                    return Err(Issue::Vault);
                }
                self.vault.write(ACCOUNT, Some(&account))?;
                state.user = Some(account);
                state.machine = device;
                state.connection = Connection::Unavailable;
                *epoch = Epoch::capture(&state);
                Ok(())
            }
            Action::Logout {} => {
                let prior = {
                    let mut state = self.current(epoch).await?;
                    self.vault.write::<Account>(ACCOUNT, None)?;
                    let prior = state.user.take();
                    state.clear();
                    *epoch = Epoch::capture(&state);
                    prior
                };
                if let Some(user) = prior
                    && !matches!(
                        self.service.logout(&user).await,
                        Ok(()) | Err(Issue::Expired)
                    )
                {
                    return Err(Issue::LocalLogout);
                }
                Ok(())
            }
            Action::Refresh {} => self.refresh(store, epoch, None).await,
            Action::Authorize { project_id, name } => {
                self.change(store, epoch, project_id, Some(&name)).await
            }
            Action::Revoke { project_id } => self.change(store, epoch, project_id, None).await,
        }
    }
    /// Reject stale modal decisions. Only a confirmed expiry invalidates the account on a failed read.
    pub async fn act(&self, store: &Store, revision: Uuid, action: Action) -> Snapshot {
        let mut state = self.session.lock().await;
        if self.disabled {
            return state.snapshot(Some(Issue::Disabled));
        }
        if state.locked {
            if matches!(action, Action::Refresh {}) {
                state.clear();
                state.locked = Self::load(&self.vault, &mut state).is_err();
            }
            return state.snapshot(None);
        }
        let write = !matches!(action, Action::Refresh {});
        if revision != state.revision
            || state.changing.strong_count() != 0
            || (!write && state.refreshing.strong_count() != 0)
        {
            return state.snapshot(Some(Issue::Stale));
        }
        // Reserve, don't queue, a decision. Mutations invalidate reads before the first await.
        let reservation = Arc::new(());
        if write {
            state.fence();
            state.changing = Arc::downgrade(&reservation);
        } else {
            state.refreshing = Arc::downgrade(&reservation);
        }
        let mut epoch = Epoch::capture(&state);
        drop(state);
        let result = self.apply(store, &mut epoch, action).await;
        let mut state = self.session.lock().await;
        let outcome = match epoch.check(&state) {
            Err(Issue::Stale) => return state.snapshot(Some(Issue::Stale)),
            Err(err) => Err(err),
            Ok(()) => result,
        };
        drop(reservation);
        match outcome {
            Err(Issue::Expired) => {
                state.clear();
                state.locked = self.vault.write::<Account>(ACCOUNT, None).is_err();
            }
            Err(Issue::Offline | Issue::Unconfirmed | Issue::Invalid | Issue::Rejected)
                if state.user.is_some() =>
            {
                state.connection = Connection::Unavailable;
            }
            Err(Issue::Conflict) if state.user.is_some() => {
                state.connection = Connection::Unavailable;
                // Preserve only the conflicts just observed. Never offer a stale grant or revoke action.
                state.grants.retain(|_, grant| *grant == Grant::Conflict);
            }
            _ => {}
        }
        if outcome.is_err() || write {
            state.fence();
        }
        state.snapshot(outcome.err())
    }
}

/// Once a mutation has reached transport, a lost receipt requires lookup rather than automatic replay.
fn uncertain(error: Issue) -> Issue {
    match error {
        Issue::Offline | Issue::Invalid => Issue::Unconfirmed,
        _ => error,
    }
}
