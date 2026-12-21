//! Only the main document may open MCP sessions. Local executable paths come solely from the native picker.
use super::{Owner, authorize, owner};
use serde_json::Value;
use tauri::{State, Webview};
use uuid::Uuid;
use zonecode::{
    storage::Store,
    tools::{Approval, Connection, Issue, Mcp, Receipt, Scope, Selection, Tool},
};

/// Check the native app lease before resolving any scoped service operation.
fn store<'a>(webview: &Webview, state: &'a Owner) -> Result<&'a Store, Issue> {
    owner(webview, state).map_err(|_| Issue::Stale)
}

/// Reserve before opening the picker. The picker and fingerprint check do not run the server.
#[tauri::command]
pub async fn mcp_select(
    webview: Webview,
    state: State<'_, Owner>,
    tools: State<'_, Mcp>,
    scope: Scope,
) -> Result<Option<Selection>, Issue> {
    let store = store(&webview, &state)?;
    tools.reserve(store, scope)?;
    #[cfg(any(target_os = "macos", windows))]
    {
        let picked = rfd::AsyncFileDialog::new()
            .set_parent(&webview.window())
            .set_title("MCP · stdio")
            .pick_file()
            .await;
        let Some(file) = picked else {
            tools.disconnect(scope);
            return Ok(None);
        };
        let result = authorize(&webview)
            .map_err(|_| Issue::Stale)
            .and_then(|_| tools.select(store, scope, file.path()));
        if result.is_err() {
            tools.disconnect(scope);
        }
        result.map(Some)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        tools.disconnect(scope);
        Err(Issue::Invalid)
    }
}

/// An explicit connection lists tools only. No invocation is implicit in a successful handshake.
#[tauri::command]
pub async fn mcp_connect(
    webview: Webview,
    state: State<'_, Owner>,
    tools: State<'_, Mcp>,
    scope: Scope,
    connection: Connection,
) -> Result<Vec<Tool>, Issue> {
    let store = store(&webview, &state)?;
    if matches!(connection, Connection::Http { .. }) {
        tools.reserve(store, scope)?;
    }
    let result = tools.connect(store, scope, connection).await;
    if result.is_err() {
        tools.disconnect(scope);
    }
    result
}

/// Freeze the chosen service method and its complete arguments before rendering the approval step.
#[tauri::command]
pub async fn mcp_prepare(
    webview: Webview,
    state: State<'_, Owner>,
    tools: State<'_, Mcp>,
    scope: Scope,
    name: String,
    arguments: Value,
) -> Result<Approval, Issue> {
    tools.prepare(store(&webview, &state)?, scope, name, arguments)
}

/// Only the single pending approval ID can authorize the captured call. No URL or arguments here.
#[tauri::command]
pub async fn mcp_decide(
    webview: Webview,
    state: State<'_, Owner>,
    tools: State<'_, Mcp>,
    scope: Scope,
    id: Uuid,
    allow: bool,
) -> Result<Receipt, Issue> {
    tools
        .decide(store(&webview, &state)?, scope, id, allow)
        .await
}

/// Cleanup remains available after a project has been closed or archived.
#[tauri::command]
pub async fn mcp_disconnect(
    webview: Webview,
    tools: State<'_, Mcp>,
    scope: Scope,
) -> Result<(), Issue> {
    authorize(&webview).map_err(|_| Issue::Stale)?;
    tools.disconnect(scope);
    Ok(())
}
