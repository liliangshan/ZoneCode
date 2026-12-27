//! Area identities are independent of the CLI process, queue and transport. Catalog evidence
//! can disqualify a receiver; it cannot by itself establish product ownership or enable dispatch.
use super::{Directory, Grant, Machine, directory_key::may_match, service::Owner, target};
use crate::storage::{Area, reports::Provenance};
use serde::Serialize;
use uuid::Uuid;

/// Immutable identity for one area under a single directory grant. The fixed initial version
/// is never inferred from a remote row: an unknown rollover requires a separate handoff.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Binding {
    pub area: Area,
    pub conversation: String,
    pub target: String,
    pub version: u64,
}

impl Binding {
    /// Preserve the original main target so a previous consent does not need a second confirmation.
    pub fn main(project: Uuid) -> Self {
        Self {
            area: Area::Main,
            conversation: "main".into(),
            target: target(project),
            version: 1,
        }
    }

    /// Derive the parallel target from the project and durable internal ID, never from a CLI session.
    pub fn parallel(project: Uuid, conversation: Uuid) -> Self {
        Self {
            area: Area::Parallel,
            conversation: conversation.to_string(),
            target: format!("zonecode-{project}-parallel-{conversation}"),
            version: 1,
        }
    }

    /// The full origin of a message that is authorized for this area.
    pub fn provenance(self, account: &str, computer: &str, version: u64, path: &str) -> Provenance {
        Provenance {
            format: Provenance::FORMAT,
            account: account.into(),
            computer: computer.into(),
            identity_version: version,
            path: path.into(),
            conversation: self.conversation,
            target: self.target,
            target_version: self.version,
        }
    }

    /// Validate the complete channel against the independently pinned machine and path. This tells whose it is and nothing
    /// about a connection: the list may be older than the present one, and only the answers on it prove anything.
    fn matches(&self, row: &Directory, device: &Machine, path: &str) -> bool {
        let ours = match &row.owner {
            // A managed directory belongs to one installed application, not to every one with this computer's proof. The
            // controller lets no other one open it, so it may well be online because it is open here.
            Some(owner) => {
                let host = device.host.as_ref();
                host.is_some_and(|host| host.id == owner.host_id)
            }
            // This application never opens a directory without a record. If one is online, somebody else uses it.
            None => !row.online,
        };
        ours && row.directory_binding
            && row.computer_id == device.id
            && row.workspace_path == path
            && row.chat_area == self.area.name()
            && row.conversation_id == self.conversation
            && row.target == self.target
            && row.target_version == self.version
    }
}

/// Rows which could name this directory. A computer the user declared to be another machine may use the same path.
fn related<'a>(
    rows: &'a [Directory],
    device: Option<&'a Machine>,
    path: &'a str,
) -> impl Iterator<Item = &'a Directory> {
    rows.iter().filter(move |row| {
        may_match(&row.workspace_path, path)
            && !device.is_some_and(|d| d.different.iter().any(|o| o.computer_id == row.computer_id))
    })
}

/// Evaluate both siblings as one grant. A foreign or duplicate row in either channel quarantines
/// the directory.
#[cfg(test)]
pub(super) fn classify(
    rows: &[Directory],
    device: Option<&Machine>,
    id: Uuid,
    path: &str,
    parallel: Option<Uuid>,
) -> Grant {
    classify_slots(rows, device, id, path, parallel, None)
}

pub(super) fn classify_slots(
    rows: &[Directory],
    device: Option<&Machine>,
    id: Uuid,
    path: &str,
    parallel: Option<Uuid>,
    store: Option<&crate::storage::Store>,
) -> Grant {
    let mut main = false;
    let mut sibling = false;
    for row in related(rows, device, path) {
        let Some(device) = device else {
            return Grant::Conflict;
        };
        let mut route = match row.chat_area.as_str() {
            "main" if !main => {
                main = true;
                Binding::main(id)
            }
            "parallel" if !sibling => {
                let Some(conversation) = parallel.filter(|p| !p.is_nil() && *p != id) else {
                    return Grant::Conflict;
                };
                sibling = true;
                Binding::parallel(id, conversation)
            }
            _ => return Grant::Conflict,
        };
        // A saved selection can be ahead after an offline switch. Mount the
        // last proven generation, but do not register it as the new selection.
        if row.owner.is_some()
            && let Some(store) = store
        {
            let Ok((local, change)) = store.office_slot(id, route.area) else {
                return Grant::Conflict;
            };
            if row.target_version == 0
                || row.target_version > local
                || (row.target_version == local
                    && row
                        .change_id
                        .as_ref()
                        .is_some_and(|remote| *remote != change))
            {
                return Grant::Conflict;
            }
            route.version = row.target_version;
        }
        if !route.matches(row, device, path) {
            return Grant::Conflict;
        }
    }
    match (main, sibling) {
        (true, true) => Grant::Authorized,
        (true, false) => Grant::MainOnly,
        (false, false) => Grant::Unauthorized,
        _ => Grant::Conflict,
    }
}

/// Whether the controller has given the directory to another computer or application and keeps nothing here for this one.
/// Two claims at the same time are a question for the user, and a record that is only unexpected proves nothing.
pub(super) fn moved(rows: &[Directory], device: &Machine, path: &str) -> bool {
    let mut rows = related(rows, Some(device), path).peekable();
    let other = |owner: &Owner| {
        let host = device.host.as_ref();
        host.is_some_and(|host| host.id != owner.host_id)
    };
    rows.peek().is_some()
        && rows.all(|row| {
            row.directory_binding
                && (row.computer_id != device.id || row.owner.as_ref().is_some_and(other))
        })
}

/// The controller's record behind a grant that `classify` has already found to be ours. An earlier grant has none.
pub(super) fn recorded<'a>(
    rows: &'a [Directory],
    device: &Machine,
    path: &str,
) -> Option<&'a Owner> {
    rows.iter()
        .filter(|row| row.computer_id == device.id && row.workspace_path == path)
        .find_map(|row| row.owner.as_ref())
}

/// Another application that holds a directory. The controller has recorded both, so this is more than a name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Holding {
    computer: String,
    product: String,
}

/// Name the other application only if the controller has recorded the same one for everything that it lists about the
/// directory. A row without a record may be anybody's. Without a proof of its own, this application cannot tell another
/// registration of ZoneCode from its own lost one.
pub(super) fn held(rows: &[Directory], device: Option<&Machine>, path: &str) -> Option<Holding> {
    let host = device.and_then(|device| device.host.as_ref());
    let other = |owner: &&Owner| match host {
        Some(host) => host.id != owner.host_id,
        None => owner.product != "zonecode",
    };
    let mut recorded = related(rows, device, path).map(|row| {
        let owner = row.owner.as_ref().filter(other)?;
        let named = !owner.product.is_empty()
            && owner.product.len() <= 32
            && super::valid_name(&row.computer_name);
        named.then(|| {
            let holding = Holding {
                computer: row.computer_name.clone(),
                product: owner.product.clone(),
            };
            (&row.computer_id, holding)
        })
    });
    let first = recorded.next()?;
    recorded.all(|next| next == first).then_some(first?.1)
}

/// Report only an unambiguous registered computer label, never a guessed product or any target ID.
pub(super) fn registered_name(
    rows: &[Directory],
    device: Option<&Machine>,
    path: &str,
) -> Option<String> {
    let mut matches = related(rows, device, path);
    let first = matches.next()?;
    if !super::valid_name(&first.computer_name)
        || matches
            .any(|r| r.computer_id != first.computer_id || r.computer_name != first.computer_name)
    {
        return None;
    }
    Some(first.computer_name.clone())
}
