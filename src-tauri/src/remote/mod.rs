//! Account, consent, connection and registration protocol.
mod delivery_issues;
pub(crate) mod directory_key;
mod hub;
pub mod link;
mod ownership;
pub mod protocol;
pub mod registration;
mod renewal;
mod routing;
mod scheduler;
mod service;
mod sync;
#[cfg(test)]
mod tests;
mod transport;

use crate::{
    runtime::Runtimes,
    storage::{Store, digest, system::OfficeVault},
};
pub use delivery_issues::Decision;
use delivery_issues::{Deliveries, Outbox};
pub use hub::Remote;
use hub::{Presence, RemoteHub};
use icu_normalizer::ComposingNormalizerBorrowed;
use ownership::{Answer, Other, Review, Step};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use service::{Directory, Service};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, RwLock, RwLockWriteGuard};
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
    /// The account password was wrong. Nothing was changed.
    Verify,
    /// The controller refused outdated facts. The current ones were read again for a new decision.
    Changed,
    /// This application's own registration is missing or withdrawn. Only a new sign-in may replace it.
    Enroll,
    /// The controller does not manage installed applications yet.
    Unsupported,
    /// Another computer of this account has the chosen name. Nothing was created.
    Name,
    /// The choice could not be saved on this computer, so it was not made.
    Storage,
}
type Result<T> = std::result::Result<T, Issue>;

/// The parts of the running application that the connection works with. It keeps them for as long as it runs.
pub trait App: Send + Sync + 'static {
    fn office(&self) -> &Office;
    fn store(&self) -> &Store;
    fn runtimes(&self) -> &Runtimes;
}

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
    /// Explain who holds a conflicting directory. It registers this computer, but changes no grant.
    Inspect {
        project_id: Uuid,
        name: String,
    },
    /// Prepare an answer about another computer and list every directory it would affect.
    Answer {
        computer_id: String,
        same: bool,
    },
    /// Save the prepared answer with the account password.
    Relate {
        password: String,
    },
    /// Take one directory over from another application, step by step.
    Takeover {
        project_id: Uuid,
        step: Step,
    },
    Refresh {},
    Logout {},
    /// Resume the connection of this computer, or try again now.
    Connect {},
    /// End the connection of this computer until the user resumes it. The login and every grant stay.
    Disconnect {},
    /// The network may be back. This changes nothing by itself.
    Wake {},
    /// Stop waiting for the delivery of exactly the results that the window has shown.
    Retire(Decision),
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
    /// The proof of this application. It has its own vault entry and is never written with the machine.
    #[serde(skip)]
    host: Option<HostProof>,
    /// Computers the user declared to be other machines, as last reported by the controller.
    #[serde(skip)]
    different: Vec<Other>,
}
impl Drop for Machine {
    /// Do not leave a machine proof in a discarded state allocation.
    fn drop(&mut self) {
        self.credential.zeroize();
    }
}

/// Two installed applications on one computer hold different proofs. It is valid only with the computer identity it was
/// issued for, so recovering the computer ends it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostProof {
    id: String,
    computer_id: String,
    identity_version: u64,
    version: u64,
    credential: String,
}
impl Drop for HostProof {
    /// Do not leave an application proof in a discarded state allocation.
    fn drop(&mut self) {
        self.credential.zeroize();
    }
}
impl HostProof {
    fn valid(&self, device: &Machine) -> bool {
        opaque(&self.id)
            && opaque(&self.credential)
            && self.version > 0
            && self.computer_id == device.id
            && self.identity_version == device.identity_version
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

/// Reject blank, multiline and oversized machine names locally before sending a registration. The length counts composed
/// characters as the controller does, so a name it accepted from another computer never makes a whole list unreadable.
fn valid_name(name: &str) -> bool {
    let composed = ComposingNormalizerBorrowed::new_nfkc().normalize(name);
    !name.trim().is_empty()
        && composed.trim().chars().count() <= 64
        && !name.chars().any(char::is_control)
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
    /// Which login this is, without its secret.
    fn login(&self) -> String {
        digest(self.token.as_bytes())
    }
    /// Keep the same computer isolated across both accounts and service routes.
    fn machine_key(&self) -> String {
        format!("office.machine.{}", self.scope())
    }
    /// The application proof is stored apart from the machine proof under the same isolation.
    fn host_key(&self) -> String {
        format!("office.host.{}", self.scope())
    }
    fn scope(&self) -> String {
        digest(format!("{}:{}", self.route.base(), self.user_id).as_bytes())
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
    /// The order in which projections were made. Replies and notices overtake each other on their way to the window,
    /// which keeps the newest one.
    turn: u64,
    revision: Uuid,
    email: Option<String>,
    route: Option<Route>,
    expires_at: Option<u64>,
    computer: Option<String>,
    replaced: bool,
    /// The grants were read completely and nothing has failed since.
    checked: bool,
    /// This application's own connection, never what the controller's lists say about the computer.
    remote: Remote,
    grants: HashMap<Uuid, Grant>,
    registered_computers: HashMap<Uuid, String>,
    /// The conflicting directories which another application holds by the controller's own record.
    held: HashMap<Uuid, Holding>,
    different_computers: Vec<Other>,
    /// The granted directories which are open on the connection, and what the controller has confirmed there.
    presence: HashMap<Uuid, Presence>,
    /// The results of open projects that have not reached the phone.
    deliveries: HashMap<Uuid, Deliveries>,
    review: Option<Review>,
    answer: Option<Answer>,
    problem: Option<Issue>,
}

/// A directory that is granted now. Dropping its rights ends what was allowed there and nothing else.
struct Allowed {
    /// The record behind the grant. Another decision about the directory changes it and starts with new rights.
    record: Option<(String, u64)>,
    rights: Arc<()>,
}

/// One native writer serializes refreshes, sign-outs and confirmed directory transitions.
#[derive(Default)]
struct Session {
    user: Option<Account>,
    machine: Option<Machine>,
    /// The saved computer credential is no longer valid: another application recovered that record, or it was removed.
    replaced: bool,
    /// The controller ended the login while nobody asked. The next look says so, until somebody signs in.
    lapsed: bool,
    /// What the window has seen. A decision names it, so one about an outdated view is refused.
    revision: Uuid,
    /// The same view for work that is still on its way. Dropping it ends reads and decisions that began with it.
    view: Arc<()>,
    grants: HashMap<Uuid, Grant>,
    /// Record and revision behind each managed grant. Withdrawing it has to name exactly these.
    managed: HashMap<Uuid, (String, u64)>,
    // Last observed target revisions, distinct from the directory grant.
    slots: HashMap<(Uuid, crate::storage::Area), u64>,
    registered_computers: HashMap<Uuid, String>,
    held: HashMap<Uuid, Holding>,
    /// Conflicting directories which the controller has given to somebody else, by its own record.
    moved: HashSet<Uuid>,
    /// Facts and unfinished decisions about one conflicting directory. Never restored after a restart.
    review: Option<Review>,
    /// One answer about another computer which still needs the password.
    answer: Option<Answer>,
    checked: bool,
    locked: bool,
    /// Whatever this login, computer and application may do. Dropping the last owner ends all of it.
    authority: Arc<()>,
    allowed: HashMap<Uuid, Allowed>,
    /// Admission only: one mutation may supersede an in-flight read, never another mutation.
    /// A dropped future releases its reservation even if it never reaches publication.
    changing: Weak<()>,
    refreshing: Weak<()>,
}

/// All authenticated requests use only a weak epoch, including each catalog page.
struct Epoch {
    authority: Weak<()>,
    /// Set for a decision or a read, which a later decision overtakes.
    view: Option<Weak<()>>,
    login: Option<(String, String)>,
    device: Option<(String, u64)>,
}
impl Epoch {
    fn capture(state: &Session) -> Self {
        Self {
            view: Some(Arc::downgrade(&state.view)),
            ..Self::lasting(state)
        }
    }
    /// For work of the connection itself. Only another login, computer or application ends it.
    fn lasting(state: &Session) -> Self {
        Self {
            authority: Arc::downgrade(&state.authority),
            view: None,
            login: state.user.as_ref().map(|u| (u.machine_key(), u.login())),
            device: state
                .machine
                .as_ref()
                .map(|m| (m.id.clone(), m.identity_version)),
        }
    }
    /// For one granted directory. Decisions about other directories do not end it.
    fn project(state: &Session, id: Uuid) -> Result<Self> {
        let allowed = state.allowed.get(&id).ok_or(Issue::Conflict)?;
        Ok(Self {
            authority: Arc::downgrade(&allowed.rights),
            ..Self::lasting(state)
        })
    }
    fn live(&self) -> Result<()> {
        let ended = |owner: &Weak<()>| owner.strong_count() == 0;
        if ended(&self.authority) || self.view.as_ref().is_some_and(ended) {
            Err(Issue::Stale)
        } else {
            Ok(())
        }
    }
    fn check(&self, state: &Session) -> Result<()> {
        self.live()?;
        let current = Self::lasting(state);
        if self.login != current.login || self.device != current.device || state.locked {
            return Err(Issue::Stale);
        }
        if state.user.as_ref().is_some_and(Account::expired) {
            return Err(Issue::Expired);
        }
        Ok(())
    }
}
impl Session {
    /// A delayed list must not roll back a live slot. A new grant, however,
    /// starts with the version recorded for that grant, not its predecessor.
    fn remember_slots(&mut self, id: Uuid, path: &str, rows: &[Directory]) {
        let Some(machine) = &self.machine else { return };
        let same = recorded(rows, machine, path).is_some_and(|owner| {
            self.managed.get(&id).is_some_and(|(binding, revision)| {
                *binding == owner.binding_id && *revision == owner.revision
            })
        });
        for area in [crate::storage::Area::Main, crate::storage::Area::Parallel] {
            let key = (id, area);
            let row = rows.iter().find(|w| {
                w.computer_id == machine.id
                    && w.workspace_path == path
                    && w.chat_area == area.name()
            });
            if let Some(w) = row {
                let previous = self.slots.get(&key).copied().filter(|_| same).unwrap_or(0);
                self.slots.insert(key, previous.max(w.target_version));
            } else {
                self.slots.remove(&key);
            }
        }
    }
    fn fence(&mut self) {
        self.slots.clear();
        self.authority = Arc::new(());
        self.allowed.clear();
        self.revise();
    }
    /// The view changed. This refuses decisions about the earlier one and overtakes reads that are still on their way.
    /// Nothing that was allowed ends with it.
    fn revise(&mut self) {
        (self.revision, self.view) = (Uuid::new_v4(), Arc::default());
    }
    /// End what was allowed in one directory. The connection and all other directories go on.
    fn invalidate_project(&mut self, id: Uuid) {
        self.allowed.remove(&id);
    }
    /// Take over what was just read or decided about one directory.
    fn set_grant(&mut self, id: Uuid, grant: Grant) {
        self.grants.insert(id, grant);
        self.align(id);
    }
    /// The same grant keeps its rights. A withdrawn, uncertain or different one loses them.
    fn align(&mut self, id: Uuid) {
        let granted = self.grants.get(&id) == Some(&Grant::Authorized);
        let record = self.managed.get(&id);
        let same = |a: &Allowed| granted && a.record.as_ref() == record;
        if !self.allowed.get(&id).is_some_and(same) {
            self.invalidate_project(id);
        }
        if granted {
            let record = self.managed.get(&id).cloned();
            self.allowed.entry(id).or_insert_with(|| Allowed {
                record,
                rights: Arc::default(),
            });
        }
    }
    /// Under which name this computer remembers the user's choice about its connection. The account cannot be read from it.
    fn connection_key(&self) -> Option<String> {
        let (user, device) = (self.user.as_ref()?, self.machine.as_ref()?);
        let owner = format!("connection:{}:{}", user.machine_key(), device.id);
        Some(digest(owner.as_bytes()))
    }
    /// Why a decision about an earlier view is refused. That the login ended meanwhile explains more than anything else.
    fn outdated(&self) -> Issue {
        if self.lapsed {
            Issue::Expired
        } else {
            Issue::Stale
        }
    }
    /// Never let an ended login appear with a live connection. Its last goodbye may still be on the way.
    fn snapshot(&self, turn: u64, remote: Remote, problem: Option<Issue>) -> Snapshot {
        let live = self.user.as_ref().is_some_and(|u| !u.expired());
        Snapshot {
            turn,
            revision: self.revision,
            email: self.user.as_ref().map(|u| u.email.clone()),
            route: self.user.as_ref().map(|u| u.route),
            expires_at: self.user.as_ref().map(|u| u.expires_at),
            computer: self.machine.as_ref().map(|m| m.name.clone()),
            replaced: self.replaced,
            checked: self.checked,
            remote: if live || remote == Remote::Unavailable {
                remote
            } else {
                Remote::Disconnected
            },
            grants: self.grants.clone(),
            registered_computers: self.registered_computers.clone(),
            held: self.held.clone(),
            different_computers: self
                .machine
                .as_ref()
                .map_or_else(Vec::new, |m| m.different.clone()),
            presence: HashMap::new(),
            deliveries: HashMap::new(),
            review: self.review.clone(),
            answer: self.answer.clone(),
            problem: if self.locked {
                Some(Issue::Vault)
            } else {
                problem.or(self.lapsed.then_some(Issue::Expired))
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
    /// Only a change of the account needs it alone. Everything else looks at it side by side, so the requests of one
    /// directory never stand in the way of another one, and a stop is only refused if the account is just changing.
    session: Arc<RwLock<Session>>,
    /// Random for each start of the application. It tells the controller which connections may belong together, but
    /// proves nothing.
    process: Uuid,
    /// One registration of this application at a time. The controller shows each new proof only once.
    enrolling: Mutex<()>,
    hub: RemoteHub,
    outbox: Outbox,
    turn: AtomicU64,
    disabled: bool,
}

/// Use a collision-resistant per-project grant; it is not a CLI session or a remote receiver lease.
fn target(id: Uuid) -> String {
    format!("zonecode-{id}")
}

#[cfg(test)]
use routing::classify;
use routing::{Binding, Holding, classify_slots, held, moved, recorded, registered_name};

impl Office {
    /// Restore native state without network calls. Local-only first launch never opens the vault.
    pub fn new(disabled: bool) -> Self {
        let mut office = Self {
            service: Service::default(),
            vault: Vault::default(),
            session: Arc::default(),
            process: Uuid::new_v4(),
            enrolling: Mutex::default(),
            hub: RemoteHub::new(disabled),
            outbox: Outbox::default(),
            turn: AtomicU64::default(),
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
        let device = Self::stored_machine(vault, &user)?;
        state.user = Some(user);
        state.machine = device;
        Ok(())
    }
    /// Read both proofs of this computer. An application proof for an earlier identity is ignored, not repaired.
    fn stored_machine(vault: &Vault, user: &Account) -> Result<Option<Machine>> {
        let Some(mut device) = vault.read::<Machine>(&user.machine_key())? else {
            return Ok(None);
        };
        if !device.valid() {
            return Err(Issue::Vault);
        }
        device.host = vault
            .read::<HostProof>(&user.host_key())?
            .filter(|h| h.valid(&device));
        Ok(Some(device))
    }
    /// Return the same cached account on every window mount, without contacting a service.
    pub async fn snapshot(&self) -> Snapshot {
        let state = self.session.write().await;
        self.view(&state, self.disabled.then_some(Issue::Disabled))
    }
    /// The session, held alone, keeps the order: whatever a later projection contains is at least as new.
    fn view(&self, state: &Session, problem: Option<Issue>) -> Snapshot {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let mut shown = state.snapshot(turn, self.hub.now(), problem);
        shown.presence = self.hub.presence();
        shown.deliveries = self.outbox.show(state);
        shown
    }
    async fn current(&self, epoch: &Epoch) -> Result<RwLockWriteGuard<'_, Session>> {
        let state = self.session.write().await;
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
        // Credential versions only grow, so a computer missing from the complete list never comes back. Its rows belong
        // to somebody else now. The next confirmed action registers this computer again, under a name the user types.
        let replaced = matches!(presence, Some(None));
        if replaced {
            state.replaced = true;
            (state.machine, state.review, state.answer) = (None, None, None);
        }
        if let Some(seen) = presence.flatten() {
            if !valid_name(&seen.name) {
                return Err(Issue::Invalid);
            }
            let machine = state.machine.as_mut().ok_or(Issue::Stale)?;
            (machine.name, machine.different) = (seen.name, seen.different);
        }
        let mut grants = HashMap::new();
        let mut managed = HashMap::new();
        let mut registered = HashMap::new();
        let mut holding = HashMap::new();
        let mut elsewhere = HashSet::new();
        // The controller checks more than this list shows. Its answer about a directory stands until it is asked again.
        let refused = state.review.as_ref().and_then(Review::refused);
        for row in store.list_projects().map_err(|_| Issue::Stale)? {
            if let Ok(path) = store.office_directory(row.project_id) {
                let mut grant = classify_slots(
                    &rows,
                    state.machine.as_ref(),
                    row.project_id,
                    &path,
                    row.parallel_conversation_id,
                    Some(store),
                );
                if grant == Grant::Authorized {
                    state.remember_slots(row.project_id, &path, &rows);
                }
                if grant == Grant::Conflict
                    && let Some(name) = registered_name(&rows, state.machine.as_ref(), &path)
                {
                    registered.insert(row.project_id, name);
                }
                if grant == Grant::Conflict
                    && let Some(other) = held(&rows, state.machine.as_ref(), &path)
                {
                    holding.insert(row.project_id, other);
                }
                if grant == Grant::Conflict
                    && let Some(device) = &state.machine
                    && moved(&rows, device, &path)
                {
                    elsewhere.insert(row.project_id);
                }
                if grant == Grant::Unauthorized && refused == Some(row.project_id) {
                    grant = Grant::Conflict;
                }
                if matches!(grant, Grant::Authorized | Grant::MainOnly)
                    && let Some(device) = &state.machine
                    && let Some(owner) = recorded(&rows, device, &path)
                {
                    managed.insert(row.project_id, (owner.binding_id.clone(), owner.revision));
                }
                grants.insert(row.project_id, grant);
            }
        }
        let conflict = if let Some((id, expected)) = changing.filter(|_| !replaced) {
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
        if replaced {
            state.fence();
            *epoch = Epoch::capture(&state);
        } else if state.grants != grants
            || state.registered_computers != registered
            || state.held != holding
            || state.moved != elsewhere
        {
            state.revise();
            *epoch = Epoch::capture(&state);
        }
        (state.registered_computers, state.held) = (registered, holding);
        state.moved = elsewhere;
        state.managed = managed;
        // A review explains a conflict. Once the directory is granted or free, the ordinary view takes over.
        let open = |r: &Review| grants.get(&r.project_id) == Some(&Grant::Conflict);
        if !state.review.as_ref().is_some_and(open) {
            state.review = None;
        }
        let known: Vec<_> = state.allowed.keys().chain(grants.keys()).copied().collect();
        state.grants = grants;
        for id in known {
            state.align(id);
        }
        state.checked = true;
        if replaced {
            Err(Issue::Changed)
        } else if conflict {
            Err(Issue::Conflict)
        } else {
            Ok(())
        }
    }
    /// Register this computer only after the user confirmed an action that names it. It grants no directory.
    async fn enroll_device(
        &self,
        epoch: &mut Epoch,
        name: Option<&str>,
        original: &impl Fn() -> Result<()>,
    ) -> Result<Machine> {
        let (user, machine) = {
            let state = self.current(epoch).await?;
            (
                state.user.clone().ok_or(Issue::Stale)?,
                state.machine.clone(),
            )
        };
        if let Some(device) = machine {
            return Ok(device);
        }
        let name = name.ok_or(Issue::Stale)?.trim();
        if !valid_name(name) {
            return Err(Issue::Invalid);
        }
        // An invalid credential stays in the vault until its successor exists. It makes this a new registration, not a
        // repetition of the first one, even under the same name.
        let earlier = self.vault.read::<Machine>(&user.machine_key())?;
        let earlier = earlier.map_or(String::new(), |m| {
            format!(":{}:{}", m.id, m.identity_version)
        });
        let request = digest(format!("{}:{name}{earlier}", user.machine_key()).as_bytes());
        let machine = self
            .service
            .create(&user, name, &request)
            .await
            .map_err(uncertain)?;
        let mut state = self.current(epoch).await?;
        original()?;
        self.vault.write(&user.machine_key(), Some(&machine))?;
        state.machine = Some(machine.clone());
        state.replaced = false;
        *epoch = Epoch::capture(&state);
        Ok(machine)
    }
    /// Give this application its own identity on the registered computer, once. A controller without this route
    /// returns the machine unchanged, and every earlier flow continues. Only a password the user has just typed may
    /// replace a proof that was lost.
    async fn enroll_host(&self, epoch: &Epoch, password: Option<&str>) -> Result<Machine> {
        let _only = self.enrolling.lock().await;
        let (user, device) = {
            let state = self.current(epoch).await?;
            (
                state.user.clone().ok_or(Issue::Stale)?,
                state.machine.clone().ok_or(Issue::Stale)?,
            )
        };
        if device.host.is_some() {
            return Ok(device);
        }
        let host = match self.service.enroll(&user, &device, password).await {
            Err(Issue::Unsupported) => return Ok(device),
            other => other?,
        };
        let mut state = self.current(epoch).await?;
        self.vault.write(&user.host_key(), Some(&host))?;
        let machine = state.machine.as_mut().ok_or(Issue::Stale)?;
        machine.host = Some(host);
        Ok(machine.clone())
    }
    /// Forget a proof that the controller no longer accepts. It is never presented again.
    async fn drop_host(&self, epoch: &Epoch, user: &Account) -> Result<()> {
        let mut state = self.current(epoch).await?;
        self.vault.write::<HostProof>(&user.host_key(), None)?;
        if let Some(machine) = state.machine.as_mut() {
            machine.host = None;
        }
        // Nothing may go on in the name of an application that the controller does not know.
        state.allowed.clear();
        Ok(())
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
            // The controller may offer to replace an outdated registration of this same computer.
            let outdated = || state.review.as_ref().is_some_and(|r| r.replaceable(id));
            if !match (allow, expected) {
                (true, Grant::Unauthorized | Grant::MainOnly)
                | (false, Grant::Authorized | Grant::MainOnly) => true,
                (true, Grant::Conflict) => outdated(),
                _ => false,
            } {
                return Err(Issue::Stale);
            }
            state.set_grant(id, Grant::Unknown);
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
            Ok((path.clone(), conversation))
        };
        self.refresh(store, epoch, Some((id, expected))).await?;
        original()?;
        let mut device = match self
            .enroll_device(epoch, name, &|| original().map(drop))
            .await
        {
            Err(Issue::Name) => {
                // Nothing was sent about this directory. The same question stays open for another name.
                self.current(epoch).await?.set_grant(id, expected);
                return Err(Issue::Name);
            }
            other => other?,
        };
        if allow {
            // Without a proof of its own, the application can still use a directory nobody manages.
            match self.enroll_host(epoch, None).await {
                Err(Issue::Enroll) => {}
                other => device = other?,
            }
        }
        let (user, record) = {
            let state = self.current(epoch).await?;
            let user = state.user.clone().ok_or(Issue::Stale)?;
            (user, state.managed.get(&id).cloned())
        };
        // One decision covers both areas. The controller records or withdraws them together.
        if allow && device.host.is_some() {
            self.authorize(store, epoch, id).await?;
            return self
                .observe(store, epoch, id, &original, Grant::Authorized)
                .await;
        }
        if let Some((binding, revision)) = record.filter(|_| !allow && device.host.is_some()) {
            self.withdraw(store, epoch, &binding, revision).await?;
            return self
                .observe(store, epoch, id, &original, Grant::Unauthorized)
                .await;
        }
        // An earlier controller, or a grant without a record. A single user decision confirms only main. Never recreate a main row when resuming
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
                state.set_grant(id, Grant::Unknown);
            }
            self.service
                .grant(&user, &device, &path, &binding, allow)
                .await
                .map_err(uncertain)?;
            let required = if !allow {
                Grant::Unauthorized
            } else if binding.area == crate::storage::Area::Main {
                Grant::MainOnly
            } else {
                Grant::Authorized
            };
            self.observe(store, epoch, id, &original, required).await?;
        }
        Ok(())
    }
    /// Read the list again and require exactly the expected grant. A receipt alone does not show what is registered now.
    async fn observe(
        &self,
        store: &Store,
        epoch: &Epoch,
        id: Uuid,
        original: &impl Fn() -> Result<(String, Uuid)>,
        required: Grant,
    ) -> Result<()> {
        let (user, device) = {
            let state = self.current(epoch).await?;
            (
                state.user.clone().ok_or(Issue::Stale)?,
                state.machine.clone().ok_or(Issue::Stale)?,
            )
        };
        original()?;
        let rows = self
            .service
            .directories(&user, epoch)
            .await
            .map_err(uncertain)?;
        let mut state = self.current(epoch).await?;
        let (path, conversation) = original()?;
        let observed = classify_slots(
            &rows,
            Some(&device),
            id,
            &path,
            Some(conversation),
            Some(store),
        );
        if observed == Grant::Authorized {
            state.remember_slots(id, &path, &rows);
        }
        if observed == Grant::Conflict {
            state.set_grant(id, observed);
            if let Some(name) = registered_name(&rows, Some(&device), &path) {
                state.registered_computers.insert(id, name);
            }
            if let Some(other) = held(&rows, Some(&device), &path) {
                state.held.insert(id, other);
            }
            return Err(Issue::Conflict);
        }
        if observed != required {
            return Err(Issue::Unconfirmed);
        }
        let record = recorded(&rows, &device, &path).filter(|_| observed != Grant::Unauthorized);
        match record.map(|o| (o.binding_id.clone(), o.revision)) {
            Some(record) => state.managed.insert(id, record),
            None => state.managed.remove(&id),
        };
        state.set_grant(id, observed);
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
                let account = self.service.login(route, email, &password).await?;
                let mut state = self.current(epoch).await?;
                let device = Self::stored_machine(&self.vault, &account)?;
                self.vault.write(ACCOUNT, Some(&account))?;
                let enrolling = device.as_ref().is_some_and(|d| d.host.is_none());
                state.user = Some(account);
                state.machine = device;
                (state.checked, state.lapsed) = (false, false);
                state.fence();
                *epoch = Epoch::capture(&state);
                drop(state);
                if enrolling {
                    // The typed password may replace a lost proof here. The login itself has already succeeded.
                    let _ = self.enroll_host(epoch, Some(&password)).await;
                }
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
                // The connection ends now, not only after the controller has answered.
                self.hub.changed();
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
            Action::Inspect { project_id, name } => {
                self.inspect(store, epoch, project_id, Some(&name)).await
            }
            Action::Answer { computer_id, same } => {
                self.plan_answer(store, epoch, &computer_id, same).await
            }
            Action::Relate { password } => self.relate(store, epoch, password).await,
            Action::Takeover { project_id, step } => {
                self.take_over(store, epoch, project_id, step).await
            }
            // Decided on this computer alone, before anything is reserved.
            Action::Connect {} | Action::Disconnect {} | Action::Wake {} | Action::Retire(_) => {
                Err(Issue::Stale)
            }
        }
    }
    /// Carry out one decision of the window and return what it should show now.
    pub async fn act(&self, store: &Store, revision: Uuid, action: Action) -> Snapshot {
        match action {
            Action::Connect {} => self.hold(store, revision, false).await,
            Action::Disconnect {} => self.hold(store, revision, true).await,
            Action::Wake {} => {
                self.wake();
                self.snapshot().await
            }
            // The page looks by itself from time to time. A second read of the same lists would only refuse one of them.
            Action::Refresh {} if self.hub.surveying() => self.snapshot().await,
            action => {
                let snapshot = self.decide(store, revision, action).await;
                self.hub.changed();
                snapshot
            }
        }
    }
    /// The controller no longer accepts this login, or it has run out. Another start must not use it either.
    fn lapse(&self, state: &mut Session) {
        state.clear();
        state.lapsed = true;
        state.locked = self.vault.write::<Account>(ACCOUNT, None).is_err();
    }
    /// Reject stale modal decisions. Only a confirmed expiry invalidates the account on a failed read.
    async fn decide(&self, store: &Store, revision: Uuid, action: Action) -> Snapshot {
        let mut state = self.session.write().await;
        if self.disabled {
            return self.view(&state, Some(Issue::Disabled));
        }
        if state.locked {
            if matches!(action, Action::Refresh {}) {
                state.clear();
                state.locked = Self::load(&self.vault, &mut state).is_err();
            }
            return self.view(&state, None);
        }
        let write = !matches!(action, Action::Refresh {});
        if revision != state.revision
            || state.changing.strong_count() != 0
            || (!write && state.refreshing.strong_count() != 0)
        {
            return self.view(&state, Some(state.outdated()));
        }
        // Reserve, don't queue, a decision. Mutations invalidate reads before the first await.
        let reservation = Arc::new(());
        if write {
            state.revise();
            state.changing = Arc::downgrade(&reservation);
        } else {
            state.refreshing = Arc::downgrade(&reservation);
        }
        let mut epoch = Epoch::capture(&state);
        drop(state);
        let result = self.apply(store, &mut epoch, action).await;
        let mut state = self.session.write().await;
        let outcome = match epoch.check(&state) {
            Err(Issue::Stale) => return self.view(&state, Some(Issue::Stale)),
            Err(err) => Err(err),
            Ok(()) => result,
        };
        drop(reservation);
        match outcome {
            Err(Issue::Expired) => self.lapse(&mut state),
            Err(Issue::Offline | Issue::Unconfirmed | Issue::Invalid | Issue::Rejected) => {
                state.checked = false;
            }
            Err(Issue::Conflict) => {
                state.checked = false;
                // Preserve only the conflicts just observed. Never offer a stale grant or revoke action. What other
                // directories were allowed to do does not depend on this view.
                state.grants.retain(|_, grant| *grant == Grant::Conflict);
            }
            _ => {}
        }
        if outcome.is_err() || write {
            state.revise();
        }
        self.view(&state, outcome.err())
    }
}

/// Once a mutation has reached transport, a lost receipt requires lookup rather than automatic replay.
fn uncertain(error: Issue) -> Issue {
    match error {
        Issue::Offline | Issue::Invalid => Issue::Unconfirmed,
        _ => error,
    }
}
