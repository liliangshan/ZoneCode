//! Area identities are independent of the CLI process, queue and transport. Catalog evidence
//! can disqualify a receiver; it cannot by itself establish product ownership or enable dispatch.
use super::{Directory, Grant, Machine, opaque, target};
use crate::storage::Area;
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

    /// Validate the complete channel against the independently pinned machine, path and live epoch.
    /// An offline catalog may retain a historical statusEpoch; it grants no live connection rights.
    fn matches(
        &self,
        row: &Directory,
        computer: &str,
        path: &str,
        live_epoch: Option<&str>,
    ) -> bool {
        row.directory_binding
            && row.computer_id == computer
            && row.workspace_path == path
            && row.chat_area == self.area.name()
            && row.conversation_id == self.conversation
            && row.target == self.target
            && row.target_version == self.version
            && match live_epoch {
                Some(epoch) => opaque(epoch) && row.online && row.status_epoch == epoch,
                None => !row.online,
            }
    }
}

/// Detect alternate spellings as conflicts only. Never adopt a different wire path as our own.
fn same_directory(left: &str, right: &str) -> bool {
    if left == right {
        return true;
    }
    let file = |uri: &str| url::Url::parse(uri).ok()?.to_file_path().ok();
    let (Some(a), Some(b)) = (file(left), file(right)) else {
        return false;
    };
    if a == b {
        return true;
    }
    // Do not stat any path supplied by the service. Case differences are ambiguous on both desktops.
    cfg!(any(windows, target_os = "macos"))
        && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Evaluate both siblings as one grant. A foreign or duplicate row in either channel quarantines
/// the directory. The caller never obtains an epoch from the catalog to use as its own proof.
pub(super) fn classify(
    rows: &[Directory],
    device: Option<&Machine>,
    id: Uuid,
    path: &str,
    parallel: Option<Uuid>,
    live_epoch: Option<&str>,
) -> Grant {
    let mut main = false;
    let mut sibling = false;
    for row in rows
        .iter()
        .filter(|row| same_directory(&row.workspace_path, path))
    {
        let Some(device) = device else {
            return Grant::Conflict;
        };
        let route = match row.chat_area.as_str() {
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
        if !route.matches(row, &device.id, path, live_epoch) {
            return Grant::Conflict;
        }
    }
    match (main, sibling) {
        (true, true) => Grant::Authorized,
        (true, false) if live_epoch.is_none() => Grant::MainOnly,
        (false, false) => Grant::Unauthorized,
        _ => Grant::Conflict,
    }
}

/// Report only an unambiguous registered computer label, never a guessed product or any target ID.
pub(super) fn registered_name(rows: &[Directory], path: &str) -> Option<String> {
    let mut matches = rows
        .iter()
        .filter(|r| same_directory(&r.workspace_path, path));
    let first = matches.next()?;
    if !super::valid_name(&first.computer_name)
        || matches
            .any(|r| r.computer_id != first.computer_id || r.computer_name != first.computer_name)
    {
        return None;
    }
    Some(first.computer_name.clone())
}
