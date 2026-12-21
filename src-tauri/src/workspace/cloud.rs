//! Main-window commands only. Never send credentials, provider response bodies or URLs to the UI.
use super::{Owner, Reply, owner};
use tauri::{State, Webview};
use zonecode::storage::cloud::{Command, View};
#[tauri::command]
pub async fn cloud_settings(
    webview: Webview,
    state: State<'_, Owner>,
    request: Command,
) -> Reply<View> {
    let store = owner(&webview, &state)?.clone();
    store.cloud_settings(request).await
}
