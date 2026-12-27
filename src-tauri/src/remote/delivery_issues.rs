//! Why a finished result has not reached the phone yet, and what may become of it. Nothing here asks the controller or
//! changes a record. A result is compared with what is known anyway, and only a person ends a delivery.
use super::{Account, Grant, Issue, Office, Session, Snapshot, routing::Binding};
use crate::{
    runtime::Runtimes,
    storage::{
        Area, Error, ProjectState, Store,
        reports::{Provenance, Report},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};
use uuid::Uuid;

/// A window lists this many results of one kind. The number next to them counts all.
const LISTED: usize = 20;

/// What can be done about a result that waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    /// Nothing. The connection sends it.
    Sendable,
    /// Wait. It may still be sent, or it is not known yet that it cannot be.
    TemporarilyUnavailable,
    /// Only the user can tell whether it is still needed, or can clear the way for it.
    NeedsReview,
    /// The route that it was authorized for is gone. Another one never takes its place.
    Undeliverable,
}

/// Why it waits. This is also what the record says about itself after the user has ended its delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Cause {
    /// Its route is granted. It goes out as soon as there is a connection.
    Granted,
    /// The controller, the login or the directory could not be read just now. A lost network ends nothing.
    Unverified,
    /// The account knows this computer no more or not yet.
    Unregistered,
    SignedOut,
    OtherAccount,
    /// An earlier version saved only a digest of the route, and it is not the present one.
    Unproven,
    /// The records of the controller contradict each other.
    Unclear,
    /// Remote access to this directory was withdrawn. Once it is allowed again, the result goes out.
    Revoked,
    /// The controller has given the directory to another application or computer.
    Moved,
    /// The computer was registered again. The controller never accepts an earlier identity.
    Identity,
    /// The directory or its chat is not the one that the message was sent to.
    Target,
}
impl Cause {
    pub fn standing(self) -> Standing {
        match self {
            Self::Granted => Standing::Sendable,
            Self::Unverified | Self::Unregistered => Standing::TemporarilyUnavailable,
            Self::SignedOut
            | Self::OtherAccount
            | Self::Unproven
            | Self::Unclear
            | Self::Revoked => Standing::NeedsReview,
            Self::Moved | Self::Identity | Self::Target => Standing::Undeliverable,
        }
    }

    /// Whether the user may end the delivery. What is only late stays.
    fn may_end(self) -> bool {
        matches!(
            self.standing(),
            Standing::NeedsReview | Standing::Undeliverable
        )
    }

    /// Only the account that sent the message sees more of the result than that there is one.
    fn is_own(self) -> bool {
        !matches!(self, Self::SignedOut | Self::OtherAccount | Self::Unproven)
    }
}

/// What is known at one moment about one area of one directory.
struct Evidence {
    /// The credentials could not be read. That says nothing about whose they are.
    locked: bool,
    account: Option<String>,
    computer: Option<(String, u64)>,
    /// The controller has removed the record of this computer. A later one is a new record.
    replaced: bool,
    /// The complete list was read for this login and nothing has cast doubt on it since.
    checked: bool,
    grant: Grant,
    moved: bool,
    /// Where a message would be authorized now.
    route: Option<Provenance>,
}
impl Evidence {
    fn of(state: &Session, project: Uuid, area: Area, place: Option<&Place>) -> Self {
        let user = state.user.as_ref().filter(|user| !user.expired());
        let account = user.map(Account::machine_key);
        let machine = state.machine.as_ref();
        let computer = machine.map(|m| (m.id.clone(), m.identity_version));
        let route = match (&account, &computer, place) {
            (Some(account), Some((computer, version)), Some((path, parallel))) => {
                let mut binding = match area {
                    Area::Main => Binding::main(project),
                    Area::Parallel => Binding::parallel(project, *parallel),
                };
                binding.version = *state.slots.get(&(project, area)).unwrap_or(&1);
                Some(binding.provenance(account, computer, *version, path))
            }
            _ => None,
        };
        Self {
            locked: state.locked,
            account,
            computer,
            replaced: state.replaced,
            checked: state.checked,
            grant: state
                .grants
                .get(&project)
                .copied()
                .unwrap_or(Grant::Unknown),
            moved: state.moved.contains(&project),
            route,
        }
    }
}

/// Decide from proof alone. A missing or doubtful one leaves the result waiting or asks the user, and never ends anything.
fn classify_report(report: &Report, now: &Evidence) -> Cause {
    let Some(account) = &now.account else {
        return if now.locked {
            Cause::Unverified
        } else {
            Cause::SignedOut
        };
    };
    let scope = |route: &Provenance| {
        route.scope(report.project_id, report.chat_area, report.queue_id) == report.shared_scope
    };
    // The digest covers the whole route, so an equal one needs no other proof, not even in a record of an earlier version.
    if now.route.as_ref().is_some_and(scope) {
        return match (now.grant, report.chat_area) {
            (Grant::Authorized, _) | (Grant::MainOnly, Area::Main) => Cause::Granted,
            _ if !now.checked => Cause::Unverified,
            (Grant::Unauthorized | Grant::MainOnly, _) => Cause::Revoked,
            (Grant::Conflict, _) if now.moved => Cause::Moved,
            (Grant::Conflict, _) => Cause::Unclear,
            (Grant::Unknown, _) => Cause::Unverified,
        };
    }
    let Some(from) = report.provenance() else {
        return Cause::Unproven;
    };
    if from.account != *account {
        return Cause::OtherAccount;
    }
    let Some((computer, version)) = &now.computer else {
        return if now.replaced && now.checked {
            Cause::Identity
        } else {
            Cause::Unregistered
        };
    };
    if !now.checked {
        return Cause::Unverified;
    }
    if from.computer != *computer || from.identity_version < *version {
        return Cause::Identity;
    }
    // Versions only grow. An older one here comes from a restored copy, and the controller has yet to refuse it.
    if from.identity_version > *version || now.route.is_none() {
        return Cause::Unverified;
    }
    Cause::Target
}

/// The address of an open directory and its parallel conversation.
type Place = (String, Uuid);

/// One result with the name of exactly this version of its record.
struct Held {
    id: String,
    report: Report,
}

/// The results of one project. Its place is missing if the directory cannot be reached or was never allowed.
struct Site {
    place: Option<Place>,
    held: Vec<Held>,
}

/// What waits in the open projects of this computer, as it was last read. Reading it needs no login and no connection.
#[derive(Default)]
pub(super) struct Outbox {
    /// One reading at a time, so an earlier one never replaces a later one.
    reading: Mutex<()>,
    projects: Mutex<HashMap<Uuid, Site>>,
}
impl Outbox {
    /// Read everything again. A project whose records cannot be read shows none here. Its own page tells why.
    pub fn read(&self, store: &Store) {
        let _reading = locked(&self.reading);
        let Ok(rows) = store.list_projects() else {
            return;
        };
        let mut projects = HashMap::new();
        for row in rows {
            if row.state != ProjectState::Open || row.removed {
                continue;
            }
            let id = row.project_id;
            let held: Vec<_> = [Area::Main, Area::Parallel]
                .into_iter()
                .filter_map(|area| store.pending_reports(id, area).ok())
                .flatten()
                .filter_map(|row| {
                    let id = Report::name(&row.envelope);
                    let mut report = Report::deserialize(&row.envelope).ok()?;
                    report.provenance = row.provenance;
                    Some(Held { id, report })
                })
                .collect();
            if !held.is_empty() {
                let place = store.office_chats(id).ok();
                projects.insert(id, Site { place, held });
            }
        }
        *locked(&self.projects) = projects;
    }

    /// Explain it to whoever is signed in now.
    pub fn show(&self, state: &Session) -> HashMap<Uuid, Deliveries> {
        let mut shown = HashMap::new();
        for (id, Site { place, held }) in &*locked(&self.projects) {
            let evidence = [Area::Main, Area::Parallel]
                .map(|area| (area, Evidence::of(state, *id, area, place.as_ref())));
            let deliveries: &mut Deliveries = shown.entry(*id).or_default();
            for row in held {
                let area = row.report.chat_area;
                let (_, now) = &evidence[usize::from(area == Area::Parallel)];
                deliveries.add(row, classify_report(&row.report, now));
            }
        }
        shown
    }
}

/// The results of one directory that wait.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Deliveries {
    /// Those which the connection sends by itself.
    waiting: usize,
    issues: Vec<DeliveryIssue>,
}
impl Deliveries {
    fn add(&mut self, row: &Held, cause: Cause) {
        if cause == Cause::Granted {
            self.waiting += 1;
            return;
        }
        let area = row.report.chat_area;
        let same = |issue: &DeliveryIssue| issue.chat_area == area && issue.cause == cause;
        let place = self.issues.iter().position(same).unwrap_or_else(|| {
            self.issues.push(DeliveryIssue {
                chat_area: area,
                cause,
                standing: cause.standing(),
                count: 0,
                records: vec![],
            });
            self.issues.len() - 1
        });
        let issue = &mut self.issues[place];
        issue.count += 1;
        if cause.may_end() && issue.records.len() < LISTED {
            issue.records.push(Listed {
                id: row.id.clone(),
                detail: cause.is_own().then(|| Detail {
                    execution_id: row.report.execution_id,
                    status: row.report.status.clone(),
                    occurred_at: row.report.occurred_at,
                }),
            });
        }
    }
}

/// Results of one area that wait for the same reason.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryIssue {
    chat_area: Area,
    cause: Cause,
    standing: Standing,
    count: usize,
    /// The oldest of those which the user may end.
    records: Vec<Listed>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Listed {
    id: String,
    #[serde(flatten)]
    detail: Option<Detail>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Detail {
    execution_id: Uuid,
    status: String,
    occurred_at: u64,
}

/// What the user has just confirmed: exactly these records, for exactly this reason.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decision {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub cause: Cause,
    pub records: Vec<String>,
}

impl Office {
    /// End the deliveries that the user has looked at. No message is sent, no result changes, and whatever has become
    /// different since then stays. A record that cannot be written keeps waiting, and so do all after it.
    pub async fn end_deliveries(
        &self,
        store: &Store,
        runtimes: &Runtimes,
        revision: Uuid,
        decision: &Decision,
    ) -> Snapshot {
        // The login cannot change between the last look and the removal.
        let state = self.session.read().await;
        let problem = if self.disabled {
            Some(Issue::Disabled)
        } else if revision != state.revision {
            Some(state.outdated())
        } else {
            Self::retire(store, runtimes, &state, decision).err()
        };
        drop(state);
        self.outbox.read(store);
        let state = self.session.write().await;
        let shown = self.view(&state, problem);
        drop(state);
        self.hub.news();
        shown
    }

    fn retire(
        store: &Store,
        runtimes: &Runtimes,
        state: &Session,
        decision: &Decision,
    ) -> Result<(), Issue> {
        let (project, area) = (decision.project_id, decision.chat_area);
        if decision.records.is_empty() || decision.records.len() > LISTED {
            return Err(Issue::Invalid);
        }
        let place = store.office_chats(project).ok();
        let now = Evidence::of(state, project, area, place.as_ref());
        for id in &decision.records {
            let judge = |report: &Report| {
                let cause = classify_report(report, &now);
                (cause == decision.cause && cause.may_end())
                    .then(|| json!(cause).as_str().unwrap_or_default().to_owned())
            };
            runtimes
                .review_undeliverable(store, (project, area), id, judge)
                .map_err(|err| match err {
                    Error::Io | Error::StorageFull | Error::DurabilityUncertain => Issue::Storage,
                    _ => Issue::Stale,
                })?;
        }
        Ok(())
    }
}

fn locked<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
