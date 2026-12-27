//! Who manages one directory, and the user's answers about it. The controller decides; this side shows the facts it
//! returned and repeats the user's exact confirmation. No project, task or credential of another application is read.
use super::{
    Epoch, Grant, Issue, Machine, Office, Result, directory_key::describe_root, opaque,
    routing::Binding, uncertain, valid_name,
};
use crate::storage::Store;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use uuid::Uuid;
use zeroize::Zeroizing;

/// How the user can continue. A release that does not know an answer stops instead of guessing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Mode {
    Authorize,
    Owned,
    Pair,
    Transfer,
    UpgradeRequired,
    NeedsReview,
}

/// What the controller would accept from this application now. It decides again when the request arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Permit {
    Authorize,
    Transfer,
    /// Like a transfer, but leaving unfinished work behind. It needs the password and a separate decision.
    Force,
    /// Anything the page offers in another way, or a newer release would.
    #[serde(other)]
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Relation {
    Same,
    Different,
    Undecided,
}

/// Another computer record with what may be the same directory. Its product is a label, not proof.
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Holder {
    computer_id: String,
    computer: String,
    relation: Relation,
    online: bool,
    can_pair: bool,
    managed: bool,
    product: String,
    /// Empty when that computer uses exactly the text of the local directory.
    workspace_path: String,
}

/// A computer the user declared to be another machine. It may use the same path without a conflict. The answer can be
/// corrected once an application there proves itself.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Other {
    pub computer_id: String,
    computer: String,
    can_pair: bool,
}
impl Other {
    pub fn new(id: &str, name: &str, can_pair: bool) -> Result<Self> {
        if !opaque(id) || !valid_name(name) {
            return Err(Issue::Invalid);
        }
        Ok(Self {
            computer_id: id.into(),
            computer: name.into(),
            can_pair,
        })
    }
}

/// Unfinished work of another application, or an area it cannot report about. It has no task text.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    computer: String,
    chat_area: String,
    state: String,
}

impl Task {
    fn valid(list: &[Self]) -> bool {
        list.len() <= 256
            && list.iter().all(|t| {
                valid_name(&t.computer)
                    && matches!(t.chat_area.as_str(), "" | "main" | "parallel")
                    && t.state.len() <= 32
            })
    }
}

/// The device relation as it was shown.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Group {
    id: String,
    revision: u64,
}

/// The record of a managed directory as it was shown. A directory without one has neither field.
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record {
    binding_id: String,
    revision: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DirectoryView {
    mode: Mode,
    #[serde(default)]
    minimum_version: Option<String>,
    recovery_available: bool,
    holders: Vec<Holder>,
    #[serde(default)]
    actions: Vec<Permit>,
    #[serde(default)]
    outstanding: Vec<Task>,
    #[serde(default)]
    confirmation: String,
    #[serde(default)]
    group: Group,
    #[serde(default)]
    owner: Record,
}

/// A device answer waiting for the password, together with every directory it would affect.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Answer {
    computer_id: String,
    computer: String,
    same: bool,
    affected: Vec<Affected>,
    /// Directories both applications hold. One of them has to release each before the answer can be saved.
    shared: Vec<Affected>,
    #[serde(skip)]
    revision: u64,
    #[serde(skip)]
    other_revision: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Affected {
    computer: String,
    workspace_path: String,
}

#[derive(Deserialize)]
struct Revision {
    revision: u64,
}
#[derive(Deserialize)]
struct RelationPlan {
    code: String,
    group: Revision,
    other: Revision,
    affected: Vec<Affected>,
    /// Grants without a record, and directories with a record on both sides.
    #[serde(default)]
    legacy: Vec<Affected>,
    #[serde(default)]
    conflicts: Vec<(Affected, Affected)>,
}

/// `Unknown` means that a request was sent and its answer was lost. Only a lookup may follow, never a repetition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Stage {
    Unknown,
    Frozen,
    Expired,
    Cancelled,
    Committed,
}

/// One change of hands. The identifier makes every step repeatable and answers a lost reply.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Takeover {
    stage: Stage,
    /// The controller would commit it now, once the listed tasks are accepted. Otherwise only cancelling is left.
    ready: bool,
    expires_at: u64,
    tasks: Vec<Task>,
    /// Names exactly the listed tasks. The renderer returns it when the user accepts their risk.
    revision: String,
    #[serde(skip)]
    id: Uuid,
    /// Started with the password, so the user decides about the listed tasks. The controller settles any other by itself.
    #[serde(skip)]
    forced: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OperationView {
    state: Stage,
    #[serde(default)]
    code: String,
    #[serde(default)]
    expires_at: u64,
    #[serde(default)]
    outstanding: Vec<Task>,
    #[serde(default)]
    outstanding_revision: String,
}

/// The facts about one conflicting directory, kept until the conflict is gone.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Review {
    pub project_id: Uuid,
    pub mode: Mode,
    minimum_version: Option<String>,
    recovery_available: bool,
    actions: Vec<Permit>,
    holders: Vec<Holder>,
    /// What still keeps another application from giving the directory up.
    tasks: Vec<Task>,
    takeover: Option<Takeover>,
    #[serde(skip)]
    confirmation: String,
    #[serde(skip)]
    group: Group,
    #[serde(skip)]
    record: Record,
}

/// Paths of other computers are shown as text. They are never opened and must not disturb the page.
fn valid_path(path: &str) -> bool {
    path.len() <= 8192 && !path.chars().any(char::is_control)
}

impl Review {
    fn new(project_id: Uuid, uri: &str, mut view: DirectoryView) -> Result<Self> {
        let version = |v: &String| {
            v.len() <= 32 && !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        };
        let holder = |h: &Holder| {
            opaque(&h.computer_id)
                && valid_name(&h.computer)
                && h.product.len() <= 32
                && valid_path(&h.workspace_path)
        };
        if view.holders.len() > 32
            || !view.holders.iter().all(holder)
            || !view.minimum_version.iter().all(version)
            || !Task::valid(&view.outstanding)
        {
            return Err(Issue::Invalid);
        }
        for h in &mut view.holders {
            if h.workspace_path == uri {
                h.workspace_path.clear();
            }
        }
        Ok(Self {
            project_id,
            mode: view.mode,
            minimum_version: view.minimum_version,
            recovery_available: view.recovery_available,
            actions: view.actions,
            holders: view.holders,
            tasks: view.outstanding,
            takeover: None,
            confirmation: view.confirmation,
            group: view.group,
            record: view.owner,
        })
    }
    fn allows(&self, action: Permit) -> bool {
        self.actions.contains(&action)
    }
    /// The project whose directory the controller refuses for now, whatever the catalog lists.
    pub fn refused(&self) -> Option<Uuid> {
        (!matches!(self.mode, Mode::Authorize | Mode::Owned)).then_some(self.project_id)
    }
    /// Nobody else holds the directory. Only an earlier registration of this computer is in the way of the project.
    pub fn replaceable(&self, project: Uuid) -> bool {
        self.project_id == project && self.allows(Permit::Authorize)
    }
    /// Repeat exactly the facts that were shown. The controller refuses them as soon as one has changed.
    fn confirmed(&self, mut body: Value) -> Value {
        body["confirmation"] = json!(self.confirmation);
        body["groupId"] = json!(self.group.id);
        body["groupRevision"] = json!(self.group.revision);
        body["bindingId"] = json!(self.record.binding_id);
        body["ownerRevision"] = json!(self.record.revision);
        body
    }
}

/// One operation about the directory of a project. A decision always covers both areas together.
fn operation(store: &Store, project: Uuid, id: Uuid) -> Result<Value> {
    let (root, uri) = store.office_root(project).map_err(|_| Issue::Stale)?;
    let conversation = store
        .office_conversation(project)
        .map_err(|_| Issue::Stale)?;
    let targets = [
        Binding::main(project),
        Binding::parallel(project, conversation),
    ]
    .map(|b| {
        json!({"chatArea": b.area, "conversationId": b.conversation, "target": b.target, "targetVersion": b.version})
    });
    Ok(json!({"operationId": id, "root": describe_root(&root, uri), "targets": targets}))
}

impl Takeover {
    /// A request is on its way. Whatever happens to its reply, only a lookup may follow.
    fn sent(id: Uuid, forced: bool) -> Self {
        Self {
            stage: Stage::Unknown,
            ready: false,
            expires_at: 0,
            tasks: Vec::new(),
            revision: String::new(),
            id,
            forced,
        }
    }
    fn read(id: Uuid, forced: bool, view: OperationView) -> Result<Self> {
        if !Task::valid(&view.outstanding) || view.outstanding_revision.len() > 128 {
            return Err(Issue::Invalid);
        }
        if view.state == Stage::Frozen && !forced {
            return Ok(Self::sent(id, forced)); // Still in the hands of the controller. There is nothing to decide here.
        }
        Ok(Self {
            stage: view.state,
            ready: matches!(view.code.as_str(), "" | "REVIEW_REQUIRED"),
            expires_at: view.expires_at,
            tasks: view.outstanding,
            revision: view.outstanding_revision,
            id,
            forced,
        })
    }
    fn open(&self) -> bool {
        matches!(self.stage, Stage::Frozen | Stage::Unknown)
    }
}

/// The separate steps of a takeover. Signing in again never implies the later acceptance.
#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Step {
    /// Take over from an application that has nothing left to do here.
    Switch {},
    /// Suspend new work of the other application in this directory and list what may be unfinished.
    Begin { password: String },
    /// Accept exactly the listed unfinished work and take the directory over.
    Confirm { accept: String },
    /// Let the other application continue.
    Cancel {},
    /// Look up the result after a lost reply.
    Check {},
}

impl Office {
    /// The renderer names a project only. It cannot introduce a computer, an operation or a directory.
    async fn review(&self, epoch: &Epoch, project: Uuid) -> Result<Review> {
        let state = self.current(epoch).await?;
        let review = state.review.clone();
        review
            .filter(|r| r.project_id == project)
            .ok_or(Issue::Stale)
    }

    async fn update(&self, epoch: &Epoch, change: impl FnOnce(&mut Review)) -> Result<()> {
        let mut state = self.current(epoch).await?;
        change(state.review.as_mut().ok_or(Issue::Stale)?);
        Ok(())
    }

    /// One management request with the current credentials. A refused proof is dropped and never sent again.
    async fn manage<T: DeserializeOwned>(
        &self,
        epoch: &Epoch,
        step: &str,
        body: Option<Value>,
    ) -> Result<T> {
        let (user, device) = {
            let state = self.current(epoch).await?;
            (
                state.user.clone().ok_or(Issue::Stale)?,
                state.machine.clone().ok_or(Issue::Stale)?,
            )
        };
        let result = self.service.manage(&user, &device, step, body).await;
        if matches!(result, Err(Issue::Enroll)) {
            self.drop_host(epoch, &user).await?;
        }
        result
    }

    async fn lookup(&self, epoch: &Epoch, id: Uuid) -> Result<OperationView> {
        self.manage(epoch, &format!("operations/{id}"), None).await
    }

    /// Send one confirmed change that commits at once. A lost reply is looked up under the same identifier, and the
    /// change itself is never sent again.
    async fn submit(&self, epoch: &Epoch, step: &str, id: Uuid, body: Value) -> Result<()> {
        let result = match self.manage::<OperationView>(epoch, step, Some(body)).await {
            Err(Issue::Offline | Issue::Invalid) => match self.lookup(epoch, id).await {
                Err(Issue::Unsupported) => Err(Issue::Unconfirmed), // It may still arrive.
                other => other.map_err(uncertain),
            },
            Err(Issue::Unsupported) => Err(Issue::Changed), // What it names no longer exists.
            other => other,
        };
        match result {
            Ok(view) if view.state == Stage::Committed => Ok(()),
            Ok(_) => Err(Issue::Invalid),
            Err(error) => Err(error),
        }
    }

    /// Record this application as the owner of one directory, both areas at once. Any other answer of the controller is a
    /// question for the user. It is shown as a conflict, and nothing is granted.
    pub(super) async fn authorize(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        project: Uuid,
    ) -> Result<()> {
        let mut review = self.look(store, epoch, project, None).await?;
        if review.allows(Permit::Authorize) {
            let id = Uuid::new_v4();
            let body = review.confirmed(operation(store, project, id)?);
            match self.submit(epoch, "authorize", id, body).await {
                Err(Issue::Changed) => review = self.look(store, epoch, project, None).await?, // Somebody was faster.
                result => return result,
            }
        }
        // The list showed no conflict. Show the reason instead of a refusal that nobody can act on.
        let mut state = self.current(epoch).await?;
        state.set_grant(project, Grant::Conflict);
        drop(state);
        self.show(store, epoch, review).await?;
        match self.current(epoch).await?.grants.get(&project) {
            Some(Grant::Conflict) => Err(Issue::Conflict),
            _ => Err(Issue::Changed),
        }
    }

    /// Withdraw the record this application was shown. If it has changed since, nothing happens except another look.
    pub(super) async fn withdraw(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        binding: &str,
        revision: u64,
    ) -> Result<()> {
        let id = Uuid::new_v4();
        let body = json!({"operationId": id, "bindingId": binding, "ownerRevision": revision});
        match self.submit(epoch, "revoke", id, body).await {
            Err(Issue::Changed) => {
                self.refresh(store, epoch, None).await?;
                Err(Issue::Changed)
            }
            other => other,
        }
    }

    /// Ask who holds one conflicting directory, and read the list again. It changes no grant.
    pub(super) async fn inspect(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        project: Uuid,
        name: Option<&str>,
    ) -> Result<()> {
        if self.current(epoch).await?.grants.get(&project) != Some(&Grant::Conflict) {
            return Err(Issue::Stale);
        }
        let review = self.look(store, epoch, project, name).await?;
        self.show(store, epoch, review).await
    }

    /// Put fresh facts on the page, together with the list they explain.
    async fn show(&self, store: &Store, epoch: &mut Epoch, mut next: Review) -> Result<()> {
        let mut state = self.current(epoch).await?;
        // An undecided takeover survives another look at the directory.
        next.takeover = state
            .review
            .take()
            .filter(|r| r.project_id == next.project_id)
            .and_then(|r| r.takeover);
        state.review = Some(next);
        state.answer = None;
        drop(state);
        self.refresh(store, epoch, None).await
    }

    /// Read what the controller knows about one directory. This registers the computer and this application if necessary,
    /// and it sends this one directory.
    async fn look(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        project: Uuid,
        name: Option<&str>,
    ) -> Result<Review> {
        let (path, uri) = store.office_root(project).map_err(|_| Issue::Stale)?;
        let original = || match store.office_root(project) {
            Ok((_, now)) if now == uri => Ok(()),
            _ => Err(Issue::Stale),
        };
        self.enroll_device(epoch, name, &original).await?;
        let root = json!({"root": describe_root(&path, uri.clone())});
        let mut view = Err(Issue::Enroll);
        // A proof that was withdrawn since the last start is replaced once.
        for _ in 0..2 {
            if self.enroll_host(epoch, None).await?.host.is_none() {
                return Err(Issue::Unsupported);
            }
            original()?;
            view = self
                .manage::<DirectoryView>(epoch, "directory", Some(root.clone()))
                .await;
            if !matches!(view, Err(Issue::Enroll)) {
                break;
            }
        }
        let next = Review::new(project, &uri, view?)?;
        original()?;
        Ok(next)
    }

    /// Show every directory an answer would affect, before asking for the password. Only a computer on the page can be
    /// answered about: one that conflicts, or one that was declared different earlier.
    pub(super) async fn plan_answer(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        computer: &str,
        same: bool,
    ) -> Result<()> {
        let name = {
            let state = self.current(epoch).await?;
            let holder = state.review.iter().flat_map(|r| &r.holders);
            let holder = holder
                .filter(|h| h.computer_id == computer)
                .map(|h| (h.computer.clone(), !same || h.can_pair));
            let other = state.machine.iter().flat_map(|m: &Machine| &m.different);
            let other = other
                .filter(|o| o.computer_id == computer)
                .map(|o| (o.computer.clone(), same && o.can_pair));
            match holder.chain(other).next() {
                Some((name, true)) => name,
                _ => return Err(Issue::Stale),
            }
        };
        let body = json!({"otherId": computer, "same": same});
        let plan = self
            .manage::<RelationPlan>(epoch, "devices/preview", Some(body))
            .await;
        let mut shared = Vec::new();
        let plan = match plan {
            Ok(plan) if plan.code.is_empty() => plan,
            // Only the user can say which application releases a directory, so nothing can be saved yet.
            Ok(mut plan)
                if matches!(
                    plan.code.as_str(),
                    "DIRECTORY_OWNED" | "OWNER_CHOICE_REQUIRED"
                ) =>
            {
                shared.append(&mut plan.legacy);
                let conflicts = std::mem::take(&mut plan.conflicts);
                shared.extend(
                    conflicts
                        .into_iter()
                        .map(|(a, b)| if a.computer == name { a } else { b }),
                );
                plan
            }
            // That computer was removed, or its application lost its proof, after the page was shown.
            Err(Issue::Changed | Issue::Unsupported) => return self.outdated(store, epoch).await,
            Ok(plan) if plan.code == "EXTENSION_UPGRADE_REQUIRED" => {
                return self.outdated(store, epoch).await;
            }
            // Similar names or unfinished work on one side come first.
            Ok(_) => return Err(Issue::Conflict),
            Err(error) => return Err(error),
        };
        let valid = |list: &[Affected]| {
            list.len() <= 256
                && list
                    .iter()
                    .all(|d| valid_name(&d.computer) && valid_path(&d.workspace_path))
        };
        if !valid(&plan.affected) || !valid(&shared) {
            return Err(Issue::Invalid);
        }
        self.current(epoch).await?.answer = Some(Answer {
            computer_id: computer.into(),
            computer: name,
            same,
            affected: plan.affected,
            shared,
            revision: plan.group.revision,
            other_revision: plan.other.revision,
        });
        Ok(())
    }

    /// Read the facts on screen again: the reviewed directory, or only the list if no directory conflicts.
    async fn reread(&self, store: &Store, epoch: &mut Epoch) -> Result<()> {
        let review = self.current(epoch).await?.review.clone();
        match review {
            Some(r) => self.inspect(store, epoch, r.project_id, None).await,
            None => self.refresh(store, epoch, None).await,
        }
    }

    /// Nothing was changed, because the page showed outdated facts. The user decides anew on the current ones.
    async fn outdated(&self, store: &Store, epoch: &mut Epoch) -> Result<()> {
        self.reread(store, epoch).await?;
        Err(Issue::Changed)
    }

    /// Save the answer that is on screen. A lost reply is looked up under the same identifier.
    pub(super) async fn relate(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        password: String,
    ) -> Result<()> {
        let password = Zeroizing::new(password);
        let answer = self.current(epoch).await?.answer.clone();
        let answer = answer.filter(|a| a.shared.is_empty()).ok_or(Issue::Stale)?;
        let id = Uuid::new_v4();
        let step = if answer.same {
            "devices/link"
        } else {
            "devices/correct"
        };
        let body = json!({"operationId": id, "otherId": answer.computer_id, "same": answer.same,
            "revision": answer.revision, "otherRevision": answer.other_revision, "password": password.as_str()});
        let result = self.submit(epoch, step, id, body).await;
        if matches!(result, Err(Issue::Verify)) {
            return Err(Issue::Verify); // The same answer stays on screen for another attempt.
        }
        self.current(epoch).await?.answer = None;
        match result {
            Ok(()) => self.reread(store, epoch).await,
            Err(Issue::Changed) => self.outdated(store, epoch).await,
            Err(error) => Err(error),
        }
    }

    /// Run one step of a takeover. Its identifier is saved before the first request leaves, so whatever happens to the
    /// reply, the next step is a lookup and not a second attempt.
    pub(super) async fn take_over(
        &self,
        store: &Store,
        epoch: &mut Epoch,
        project: Uuid,
        step: Step,
    ) -> Result<()> {
        let review = self.review(epoch, project).await?;
        let known = review.takeover.clone();
        let (id, forced, path, body) = match (step, &known) {
            (Step::Switch {}, None) if review.allows(Permit::Transfer) => {
                let id = Uuid::new_v4();
                let body = review.confirmed(operation(store, project, id)?);
                (id, false, "transfer".to_owned(), Some(body))
            }
            (Step::Begin { password }, None) => {
                let password = Zeroizing::new(password);
                let id = Uuid::new_v4();
                let mut body = operation(store, project, id)?;
                let path = if review.allows(Permit::Force) {
                    body = review.confirmed(body);
                    "transfer/force"
                } else {
                    // An older application cannot prove itself, so the user recognizes its computer instead.
                    let computers: Vec<_> = review
                        .holders
                        .iter()
                        .filter(|h| !h.can_pair && !h.managed && h.relation != Relation::Different)
                        .map(|h| h.computer_id.as_str())
                        .collect();
                    if !review.recovery_available || computers.is_empty() {
                        return Err(Issue::Stale);
                    }
                    body["computers"] = json!(computers);
                    "recovery/begin"
                };
                body["password"] = password.as_str().into();
                (id, true, path.to_owned(), Some(body))
            }
            // The accepted list has to be the one this process received last.
            (Step::Confirm { accept }, Some(r))
                if r.stage == Stage::Frozen
                    && r.ready
                    && !accept.is_empty()
                    && r.revision == accept =>
            {
                let body = json!({"operationId": r.id, "accept": accept});
                (r.id, true, "recovery/confirm".into(), Some(body))
            }
            (Step::Cancel {}, Some(r)) if r.stage == Stage::Frozen => {
                let body = json!({"operationId": r.id});
                (r.id, true, "recovery/cancel".into(), Some(body))
            }
            (Step::Check {}, Some(r)) => (r.id, r.forced, format!("operations/{}", r.id), None),
            _ => return Err(Issue::Stale),
        };
        let lookup = body.is_none();
        self.update(epoch, |r| r.takeover = Some(Takeover::sent(id, forced)))
            .await?;
        let result = self
            .manage::<OperationView>(epoch, &path, body)
            .await
            .and_then(|view| Takeover::read(id, forced, view));
        let next = match result {
            Ok(next) => next,
            Err(Issue::Offline | Issue::Invalid) => return Err(Issue::Unconfirmed),
            // The controller never received this operation, so nothing is suspended.
            Err(Issue::Unsupported) if lookup => {
                return self.update(epoch, |r| r.takeover = None).await;
            }
            Err(Issue::Changed) if known.is_some() => {
                // The list or the other application changed. Show both again; the decision is still open.
                let next = Takeover::read(id, forced, self.lookup(epoch, id).await?)?;
                let next = Some(next).filter(Takeover::open);
                self.update(epoch, |r| r.takeover = next).await?;
                return self.outdated(store, epoch).await;
            }
            Err(error) => {
                self.update(epoch, |r| r.takeover = known).await?; // A refusal changed nothing.
                if error == Issue::Changed {
                    return self.outdated(store, epoch).await;
                }
                return Err(error);
            }
        };
        let stage = next.stage;
        self.update(epoch, |r| {
            r.takeover = Some(next).filter(Takeover::open);
        })
        .await?;
        match stage {
            Stage::Committed => {
                self.current(epoch).await?.review = None;
                // Read the grant that the commit created, instead of assuming it.
                self.refresh(store, epoch, None).await.map_err(uncertain)
            }
            // It lapsed while its answer was lost, and the other application continues.
            Stage::Expired => self.outdated(store, epoch).await,
            // The controller found something unfinished and refused the switch. The page shows what.
            Stage::Cancelled if lookup => self.reread(store, epoch).await,
            Stage::Unknown => Err(Issue::Unconfirmed),
            _ => Ok(()),
        }
    }
}
