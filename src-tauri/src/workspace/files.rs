//! Main-window only. No IPC command accepts an absolute root, arbitrary file writes, or snapshots supplied by JS.
use super::{Owner, owner};
use tauri::{State, Webview};
use uuid::Uuid;
use zonecode::storage::{
    Store,
    files::{Detail, Entry, Issue, Result, Summary},
};

/// Reject foreign webviews before switching to a blocking thread, including when a preview is open.
async fn access<T: Send + 'static>(
    webview: Webview,
    state: State<'_, Owner>,
    read: impl FnOnce(Store) -> Result<T> + Send + 'static,
) -> Result<T> {
    let store = owner(&webview, &state)
        .map_err(|_| Issue::Unavailable)?
        .clone();
    tauri::async_runtime::spawn_blocking(move || read(store))
        .await
        .map_err(|_| Issue::Unavailable)?
}

/// Ask for a single directory only when the user expands it.
#[tauri::command]
pub async fn list_files(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    path: String,
) -> Result<Vec<Entry>> {
    access(webview, state, move |store| {
        store.list_files(project_id, &path)
    })
    .await
}

/// Read an ordinary text file under the registered root without evaluating its contents.
#[tauri::command]
pub async fn read_file(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    path: String,
) -> Result<String> {
    access(webview, state, move |store| {
        store.read_file(project_id, &path)
    })
    .await
}

/// List only retained records belonging to this open project.
#[tauri::command]
pub async fn file_changes(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
) -> Result<Vec<Summary>> {
    access(webview, state, move |store| store.file_changes(project_id)).await
}

/// Fetch the two captured versions and current eligibility; the renderer receives no write token.
#[tauri::command]
pub async fn file_change(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    change_id: Uuid,
) -> Result<Detail> {
    access(webview, state, move |store| {
        store.file_change(project_id, change_id)
    })
    .await
}

/// A single explicit reversal, guarded by the live record and a fresh file comparison.
#[tauri::command]
pub async fn undo_change(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    change_id: Uuid,
) -> Result<()> {
    access(webview, state, move |store| {
        store.undo_change(project_id, change_id)
    })
    .await
}
