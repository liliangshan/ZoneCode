//! Only the main window may change the global connection or open an owned task result.
use super::{Owner, Reply, owner};
use tauri::{State, Webview};
use uuid::Uuid;
use zeroize::Zeroizing;
use zonecode::{
    providers::images::{self, Input, Scope, Task},
    storage::{
        Error,
        images::{Edit, View},
    },
};

fn issue(e: Error) -> &'static str {
    match e {
        Error::StaleRevision => "IMAGE_CONFIG_CONFLICT",
        Error::KeyStore => "IMAGE_KEY_REQUIRED",
        Error::InvalidReference => "IMAGE_MODEL_INVALID",
        Error::InvalidData => "IMAGE_CONFIG_INVALID",
        _ => "IMAGE_STORAGE_FAILED",
    }
}
#[tauri::command]
pub fn image_config(webview: Webview, state: State<'_, Owner>) -> Reply<View> {
    owner(&webview, &state)?.image_config().map_err(issue)
}
#[tauri::command]
pub async fn image_configure(
    webview: Webview,
    state: State<'_, Owner>,
    edit: Edit,
    check: bool,
    api_key: Option<String>,
) -> Reply<View> {
    let store = owner(&webview, &state)?.clone();
    let secret = api_key.map(Zeroizing::new);
    if check && secret.is_some() {
        return Err("IMAGE_CONFIG_INVALID");
    }
    tauri::async_runtime::spawn_blocking(move || {
        store
            .edit_images(edit, (!check).then_some(secret))
            .map_err(issue)
    })
    .await
    .map_err(|_| "IMAGE_STORAGE_FAILED")?
}
#[tauri::command]
pub async fn image_tasks(
    webview: Webview,
    state: State<'_, Owner>,
    scope: Scope,
) -> Reply<Vec<Task>> {
    let store = owner(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || images::list(&store, scope))
        .await
        .map_err(|_| "IMAGE_STORAGE_FAILED")?
}
#[tauri::command]
pub async fn image_open(
    webview: Webview,
    state: State<'_, Owner>,
    scope: Scope,
    task_id: Uuid,
    image_id: Uuid,
) -> Reply<serde_json::Value> {
    let store = owner(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || images::preview(&store, scope, task_id, image_id))
        .await
        .map_err(|_| "IMAGE_STORAGE_FAILED")?
}
#[tauri::command]
pub async fn image_generate(
    webview: Webview,
    state: State<'_, Owner>,
    scope: Scope,
    revision: Uuid,
    catalog: Option<Uuid>,
    request_id: Uuid,
    input: Input,
) -> Reply<Task> {
    let store = owner(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        images::generate(&store, scope, revision, catalog, request_id, input)
    })
    .await
    .map_err(|_| "IMAGE_RESULT_UNKNOWN")?
}
