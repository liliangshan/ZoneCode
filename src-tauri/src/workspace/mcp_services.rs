//! Workspace MCP services. The main document sends text the user typed; the native side checks
//! it, runs it once and decides what is saved.
use super::{Owner, authorize, owner};
use tauri::{State, Webview, ipc::Channel};
use uuid::Uuid;
use zonecode::{
    mcp::manage::{Detail, Draft, Failure, List, Services, Setting, Step, import},
    mcp::pool::Instance,
    mcp::receipts::Lost,
    mcp::service::Fault,
    runtime::Runtimes,
    storage::{Area, Store},
};

type Reply<T> = Result<T, Failure>;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    instances: Vec<Instance>,
    lost: Vec<Lost>,
    receipts_unavailable: bool,
}

fn store<'a>(webview: &Webview, state: &'a Owner) -> Reply<&'a Store> {
    owner(webview, state).map_err(|_| Fault::Unavailable.into())
}

/// Both areas of the project learn about a committed change right away.
fn announce<T>(runtimes: &Runtimes, store: &Store, project: Uuid, result: Reply<T>) -> Reply<T> {
    if result.is_ok() {
        runtimes.refresh_tools(store, project);
    }
    result
}

fn setting(runtimes: &Runtimes) -> Setting {
    Setting {
        program: runtimes.program(),
    }
}

#[tauri::command]
pub async fn mcp_service_list(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    project_id: Uuid,
) -> Reply<List> {
    services.list(store(&webview, &state)?, project_id)
}

/// Only the three project configuration locations are considered. No service starts here.
#[tauri::command]
pub async fn mcp_service_scan(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
) -> Reply<import::Scan> {
    let store = store(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || import::scan(&store, project_id))
        .await
        .map_err(|_| Failure::from(Fault::Unavailable))?
}

/// Each selected row has its own cancellation ID and must match both reviewed revisions.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn mcp_service_import(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    attempt: Uuid,
    revision: String,
    selection: import::Selection,
    progress: Channel<Step>,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let draft = import::selected(store, project_id, selection)?;
    let setting = setting(&runtimes);
    let report = move |step| {
        let _ = progress.send(step);
    };
    let saved = services
        .save(
            store, &setting, project_id, attempt, &revision, draft, &report,
        )
        .await
        .map_err(|mut failure| {
            // A third-party process may echo arbitrary configuration in its own diagnostics.
            failure.detail.clear();
            failure
        });
    announce(&runtimes, store, project_id, saved)
}

#[tauri::command]
pub async fn mcp_service_detail(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    project_id: Uuid,
    label: String,
) -> Reply<Option<Detail>> {
    services.detail(store(&webview, &state)?, project_id, &label)
}

/// Contains passwords. The editor asks for it only when the user opens it.
#[tauri::command]
pub async fn mcp_service_content(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    project_id: Uuid,
    label: String,
) -> Reply<String> {
    services.content(store(&webview, &state)?, project_id, &label)
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn mcp_service_save(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    attempt: Uuid,
    revision: String,
    draft: Draft,
    progress: Channel<Step>,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let setting = setting(&runtimes);
    let report = move |step| {
        let _ = progress.send(step);
    };
    let saved = services
        .save(
            store, &setting, project_id, attempt, &revision, draft, &report,
        )
        .await;
    announce(&runtimes, store, project_id, saved)
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn mcp_service_retest(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    attempt: Uuid,
    revision: String,
    label: String,
    progress: Channel<Step>,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let setting = setting(&runtimes);
    let report = move |step| {
        let _ = progress.send(step);
    };
    let saved = services
        .retest(
            store, &setting, project_id, attempt, &revision, &label, &report,
        )
        .await;
    announce(&runtimes, store, project_id, saved)
}

/// Without a tool name this switches the whole service.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn mcp_service_switch(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    revision: String,
    label: String,
    enabled: bool,
    tool: Option<String>,
    common: Option<bool>,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let saved = services.switch(
        store,
        project_id,
        &revision,
        &label,
        enabled,
        tool.as_deref(),
        common.unwrap_or_default(),
    );
    announce(&runtimes, store, project_id, saved)
}

#[tauri::command]
pub async fn mcp_service_remove(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    revision: String,
    label: String,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let saved = services.remove(store, project_id, &revision, &label);
    announce(&runtimes, store, project_id, saved)
}

#[tauri::command]
pub async fn mcp_service_clear_logs(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    project_id: Uuid,
    label: String,
) -> Reply<()> {
    services.clear_logs(store(&webview, &state)?, project_id, &label)
}

/// Only offered after the configuration could not be read and the user confirmed.
#[tauri::command]
pub async fn mcp_service_reset(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
) -> Reply<()> {
    let store = store(&webview, &state)?;
    announce(
        &runtimes,
        store,
        project_id,
        services.reset(store, project_id),
    )
}

/// Asked again and again while the list is open. Reads state only.
#[tauri::command]
pub async fn mcp_service_status(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
) -> Reply<Status> {
    let store = store(&webview, &state)?;
    let (lost, receipts_unavailable) = runtimes.lost_calls(store, project_id);
    Ok(Status {
        instances: runtimes.tool_instances(project_id),
        lost,
        receipts_unavailable,
    })
}

/// The user looked at the actual state of a call whose result was lost.
#[tauri::command]
pub async fn mcp_call_check(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    id: String,
    applied: bool,
) -> Reply<()> {
    let store = store(&webview, &state)?;
    if runtimes.check_call(store, project_id, &id, applied) {
        Ok(())
    } else {
        Err(Fault::Storage.into())
    }
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn mcp_service_place(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    revision: String,
    label: String,
    chat_area: Area,
    enabled: bool,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let saved = services.place(store, project_id, &revision, &label, chat_area, enabled);
    announce(&runtimes, store, project_id, saved)
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn mcp_service_copy(
    webview: Webview,
    state: State<'_, Owner>,
    services: State<'_, Services>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    label: String,
    target_id: Uuid,
    attempt: Uuid,
    progress: Channel<Step>,
) -> Reply<String> {
    let store = store(&webview, &state)?;
    let setting = setting(&runtimes);
    let report = move |step| {
        let _ = progress.send(step);
    };
    let saved = services
        .copy(
            store, &setting, project_id, &label, target_id, attempt, &report,
        )
        .await;
    announce(&runtimes, store, target_id, saved)
}

/// False asks for a confirmation: a call is running and its result would be unknown.
#[tauri::command]
pub async fn mcp_service_close(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    label: String,
    chat_area: Area,
    force: bool,
) -> Reply<bool> {
    store(&webview, &state)?;
    Ok(runtimes
        .close_tool(project_id, chat_area, label, force)
        .await)
}

/// Remains available after the project was closed.
#[tauri::command]
pub async fn mcp_service_cancel(
    webview: Webview,
    services: State<'_, Services>,
    attempt: Uuid,
) -> Reply<()> {
    authorize(&webview).map_err(|_| Failure::from(Fault::Unavailable))?;
    services.cancel(attempt);
    Ok(())
}
