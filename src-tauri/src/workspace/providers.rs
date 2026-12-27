//! Authorized settings commands. A connection check cannot change configuration or send chat history.
use super::{Owner, Recovery, Reply, owner, storage_message};
use std::sync::Mutex;
use tauri::{State, Webview};
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;
use zonecode::{
    providers::{self, Failure, Turn, Usage},
    storage::{Area, AreaPolicy, Error, ModelChoices, PolicyChange, ProviderEdit, ProviderRow},
};

/// A list request and a connection test are mutually exclusive in the provider editor.
#[derive(Default)]
pub struct Checks(Mutex<Option<(Uuid, watch::Sender<bool>)>>);

/// Keep secrets, service URLs, raw HTTP responses and provider-specific diagnostics out of errors.
fn error(e: Error) -> &'static str {
    match e {
        Error::InvalidName => "供应商名称已存在，请换一个名称。",
        Error::InvalidData => "配置无效，请检查名称、服务地址和模型 ID。",
        Error::KeyStore => "密钥未保存。更换地址或协议需重新输入密钥，请检查系统安全存储。",
        Error::StaleRevision => "供应商配置已变化，请重新加载后重试。",
        Error::InvalidReference => "模型不可用，请重新选择。",
        _ => storage_message(e, "供应商保存失败。输入已保留，请检查模型配置和写入权限。"),
    }
}

/// Save a new provider locally. The optional write-only credential never enters the serializable edit.
#[tauri::command]
pub async fn add_provider(
    webview: Webview,
    state: State<'_, Owner>,
    provider: ProviderEdit,
    api_key: Option<String>,
) -> Reply<Vec<ProviderRow>> {
    let key = api_key.map(Zeroizing::new);
    owner(&webview, &state)?
        .write_provider(provider, true, key)
        .map_err(error)
}

/// Require the displayed catalog revision even for disable/enable. Never test or restart on save.
#[tauri::command]
pub async fn edit_provider(
    webview: Webview,
    state: State<'_, Owner>,
    provider: ProviderEdit,
    api_key: Option<String>,
) -> Reply<Vec<ProviderRow>> {
    let key = api_key.map(Zeroizing::new);
    owner(&webview, &state)?
        .write_provider(provider, false, key)
        .map_err(error)
}

/// Only the desktop settings view receives the project breakdown.
#[tauri::command]
pub async fn preview_context(
    webview: Webview,
    state: State<'_, Owner>,
    revision: Uuid,
    group: zonecode::storage::ContextGroup,
) -> Reply<zonecode::storage::ContextPreview> {
    owner(&webview, &state)?
        .preview_context(revision, group)
        .map_err(error)
}

#[tauri::command]
pub async fn preview_selection(
    webview: Webview,
    state: State<'_, Owner>,
    revision: Uuid,
    project_id: Uuid,
    chat_area: Area,
    choices: ModelChoices,
    prior: ModelChoices,
) -> Reply<zonecode::storage::SelectionPreview> {
    owner(&webview, &state)?
        .selection_context(project_id, chat_area, &choices, revision, &prior)
        .map_err(error)
}

/// Commit the selected group and any explicitly requested model changes in one revision.
#[tauri::command]
pub async fn set_default_context(
    webview: Webview,
    state: State<'_, Owner>,
    revision: Uuid,
    context_length: u32,
    sync_existing: bool,
    group: zonecode::storage::ContextGroup,
    preview: Option<String>,
) -> Reply<zonecode::storage::CatalogView> {
    owner(&webview, &state)?
        .save_context(
            revision,
            group,
            context_length,
            sync_existing,
            preview.as_deref(),
        )
        .map_err(error)
}

/// Model-level changes never rewrite sibling options or receive credential material.
#[tauri::command]
pub async fn change_catalog(
    webview: Webview,
    state: State<'_, Owner>,
    provider_id: Uuid,
    revision: Uuid,
    action: zonecode::storage::CatalogAction,
) -> Reply<Vec<ProviderRow>> {
    owner(&webview, &state)?
        .change_catalog(provider_id, revision, action)
        .map_err(error)
}

/// Merge only one area's model IDs; update that area's preflight snapshot without restarting it.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn select_models(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    project_id: Uuid,
    chat_area: Area,
    choices: ModelChoices,
    revision: Uuid,
    prior: ModelChoices,
    preview: Option<String>,
) -> Reply<(ModelChoices, zonecode::storage::CatalogView)> {
    let store = owner(&webview, &state)?;
    let mut cache = recovery.write().map_err(|_| error(Error::Io))?;
    let startup = cache.as_mut().map_err(|e| error(*e))?;
    let prepared = startup
        .areas
        .get_mut(&(project_id, chat_area))
        .and_then(|v| v.as_mut().ok())
        .ok_or(error(Error::InvalidReference))?;
    let (preferences, catalog) = store
        .confirm_selection(
            project_id,
            chat_area,
            &choices,
            revision,
            &prior,
            preview.as_deref(),
        )
        .map_err(error)?;
    prepared.preferences = preferences;
    Ok((choices, catalog))
}

/// Image selection is a local preference, not permission to send a generation request.
#[tauri::command]
pub async fn select_image_model(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    project_id: Uuid,
    chat_area: Area,
    model: zonecode::storage::ModelKey,
    revision: Uuid,
) -> Reply<zonecode::storage::ModelKey> {
    let store = owner(&webview, &state)?;
    let mut cache = recovery.write().map_err(|_| error(Error::Io))?;
    let prepared = cache
        .as_mut()
        .map_err(|e| error(*e))?
        .areas
        .get_mut(&(project_id, chat_area))
        .and_then(|v| v.as_mut().ok())
        .ok_or(error(Error::InvalidReference))?;
    prepared.preferences = store
        .choose_image(project_id, chat_area, &model, revision)
        .map_err(error)?;
    Ok(model)
}

/// Persist one validated control for this prepared area. Running instances retain their own snapshot.
#[tauri::command]
pub async fn select_area_policy(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    project_id: Uuid,
    chat_area: Area,
    change: PolicyChange,
) -> Reply<AreaPolicy> {
    const FAILED: &str = "区域设置保存失败，请重新加载后重试。";
    let store = owner(&webview, &state)?;
    let mut cache = recovery.write().map_err(|_| FAILED)?;
    let prepared = cache
        .as_mut()
        .map_err(|_| FAILED)?
        .areas
        .get_mut(&(project_id, chat_area))
        .and_then(|v| v.as_mut().ok())
        .ok_or(FAILED)?;
    prepared.preferences = store
        .change_policy(project_id, chat_area, change)
        .map_err(|e| storage_message(e, FAILED))?;
    prepared.preferences.policy().map_err(|_| FAILED)
}

impl Checks {
    fn begin(&self, request_id: Uuid) -> Reply<watch::Receiver<bool>> {
        let mut slot = self.0.lock().map_err(|_| error(Error::Io))?;
        if slot.is_some() {
            return Err("已有连接测试正在进行。");
        }
        let (tx, rx) = watch::channel(false);
        *slot = Some((request_id, tx));
        Ok(rx)
    }

    fn cancelled(&self, request_id: Uuid) -> Reply<bool> {
        let mut slot = self.0.lock().map_err(|_| error(Error::Io))?;
        Ok(slot
            .take_if(|(id, _)| *id == request_id)
            .is_none_or(|(_, tx)| *tx.borrow()))
    }
}

/// Fetch a list on explicit request, without saving the draft or starting a test generation.
#[tauri::command]
pub async fn fetch_provider_models(
    webview: Webview,
    state: State<'_, Owner>,
    checks: State<'_, Checks>,
    source: providers::ModelSource,
    api_key: Option<String>,
    request_id: Uuid,
) -> Reply<Vec<String>> {
    let key = api_key.map(Zeroizing::new);
    let store = owner(&webview, &state)?;
    let result = providers::fetch_models(store, source, key, checks.begin(request_id)?).await;
    if checks.cancelled(request_id)? {
        return Err("已取消拉取。");
    }
    result.map_err(|failure| match failure {
        Failure::Credential | Failure::Http(401 | 403) => "认证失败，请检查密钥和模型权限。",
        Failure::Configuration => "请检查服务地址、协议和已保存的供应商配置。",
        Failure::Cancelled => "已取消拉取。",
        _ => "无法拉取模型，请检查服务地址或手动添加。",
    })
}

/// One user-requested, small, potentially billable generation. Only verified usage leaves the native side.
#[tauri::command]
pub async fn test_provider(
    webview: Webview,
    state: State<'_, Owner>,
    checks: State<'_, Checks>,
    provider_id: Uuid,
    model: String,
    revision: Uuid,
    request_id: Uuid,
) -> Reply<Usage> {
    let store = owner(&webview, &state)?;
    let rx = checks.begin(request_id)?;
    let turn = Turn {
        prompt: "Reply with OK.",
        tools: &[],
        stream: false,
        limit: 32,
    };
    let outcome = providers::execute(store, provider_id, &model, revision, &turn, rx, |_| {}).await;
    if checks.cancelled(request_id)? || matches!(outcome, Err(Failure::Cancelled)) {
        return Err("已取消测试。");
    }
    let reply = outcome.map_err(|e| match e {
        Failure::Configuration => "请检查已保存的服务地址和模型。",
        Failure::Credential | Failure::Http(401 | 403) => "认证失败，请检查密钥和模型权限。",
        _ => "连接测试失败。请检查服务地址、协议和模型后重试。",
    })?;
    store
        .checked_provider(provider_id, &model, revision)
        .map_err(error)?;
    if reply.text.trim().is_empty() {
        return Err("连接测试失败。请检查服务地址、协议和模型后重试。");
    }
    Ok(reply.usage)
}

/// Reject stale cancellation requests rather than interrupting another test or a running task.
#[tauri::command]
pub async fn cancel_provider_test(
    webview: Webview,
    state: State<'_, Owner>,
    checks: State<'_, Checks>,
    request_id: Uuid,
) -> Reply<bool> {
    owner(&webview, &state)?;
    let slot = checks.0.lock().map_err(|_| error(Error::Io))?;
    Ok(slot
        .as_ref()
        .is_some_and(|(id, tx)| *id == request_id && tx.send(true).is_ok()))
}
