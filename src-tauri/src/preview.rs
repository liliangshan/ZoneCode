//! Shared result boundary for the desktop preview and its isolated failure-injection test.
use crate::storage::Store;
use serde::Serialize;
use uuid::Uuid;

/// IPC exposes fixed categories only, not native diagnostics, user paths or page-authored markup.
#[derive(Debug, Copy, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Issue {
    EditedUnverified,
    Unavailable,
    Address,
    Stale,
    Hidden,
    Capture,
    Loading,
}

impl From<tauri::Error> for Issue {
    /// An OS error cannot prove whether an earlier file edit succeeded.
    fn from(_: tauri::Error) -> Self {
        Self::Unavailable
    }
}

/// Run a single launch after resolving the authorized HTML entry. On launch failure, recheck
/// that exact entry on disk. This never retries an edit, replays a request or asserts page success.
pub fn launch_entry(
    store: &Store,
    project: Uuid,
    entry: &str,
    launch: impl FnOnce() -> Result<(), Issue>,
) -> Result<(), Issue> {
    launch().map_err(|error| {
        if matches!(error, Issue::Unavailable | Issue::Loading)
            && store.preview_entry_changed(project, entry)
        {
            Issue::EditedUnverified
        } else {
            error
        }
    })
}
