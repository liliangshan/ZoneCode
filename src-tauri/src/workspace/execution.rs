//! Main-window execution IPC. The native runtime owns every claim, subscription and interruption.
use super::{Owner, Reply, owner};
use tauri::{State, Webview, ipc::Channel};
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;
use zonecode::runtime::{
    AreaChange, ControlDecision, Execution, Output, Packet, QueueAction, QueueTarget, Runtimes,
    SubmissionReceipt, TextSubmission, TurnOutcome,
};

const STALE: &str = "STALE_EXECUTION";
const ATTACHMENT: &str = "附件不可用，原稿已保留。请重新选择附件。";

/// Fetch an image only from this revision of this queue, without exposing a path to the webview.
#[tauri::command]
pub async fn preview_attachment(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    target: QueueTarget,
    item_id: Uuid,
    revision: u64,
    resource_id: Uuid,
) -> Reply<String> {
    runtimes
        .preview_attachment(
            owner(&webview, &state)?,
            target,
            item_id,
            revision,
            resource_id,
        )
        .map_err(|_| ATTACHMENT)
}

use zonecode::storage::task_history::{self, Target};

#[tauri::command]
pub async fn list_task_history(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    query_id: Uuid,
    cursor: Option<Uuid>,
) -> Reply<task_history::Page> {
    let store = owner(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.list_task_history(project_id, query_id, cursor)
    })
    .await
    .map_err(|_| STALE)?
    .map_err(|_| STALE)
}
#[tauri::command]
pub fn cancel_task_history(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    query_id: Uuid,
) -> Reply<()> {
    owner(&webview, &state)?.cancel_task_history(project_id, query_id);
    Ok(())
}
#[tauri::command]
pub async fn read_task_detail(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    query_id: Uuid,
    target: Target,
) -> Reply<task_history::Reply> {
    let store = owner(&webview, &state)?.clone();
    let current = || match target {
        Target::History { .. } => true,
        Target::Batch {
            chat_area,
            generation,
            queue_id,
            ..
        } => runtimes.matches_history_view(QueueTarget {
            project_id,
            chat_area,
            generation,
            queue_id,
        }),
    };
    if !current() {
        return Err(STALE);
    }
    let reply = tauri::async_runtime::spawn_blocking(move || {
        store.read_task_detail(project_id, query_id, target)
    })
    .await
    .map_err(|_| STALE)?
    .map_err(|_| STALE)?;
    if !current() {
        return Err(STALE);
    }
    Ok(reply)
}

/// List summaries only; private CLI resume IDs and filesystem paths remain native.
#[tauri::command]
pub async fn list_conversations(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    selected_only: Option<bool>,
) -> Reply<Vec<zonecode::storage::conversations::Conversation>> {
    let store = owner(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.conversation_rows(project_id, selected_only == Some(true))
    })
    .await
    .map_err(|_| "无法加载会话列表。")?
    .map_err(|e| super::storage_message(e, "无法加载会话列表。"))
}

#[tauri::command]
pub async fn rename_conversation(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    target: QueueTarget,
    title: String,
) -> Reply<String> {
    runtimes
        .rename_conversation(owner(&webview, &state)?, target, &title)
        .map_err(|e| match e {
            zonecode::storage::Error::InvalidName => {
                "名称无效。请输入不超过 120 个字符的单行名称。"
            }
            _ => super::storage_message(e, "无法保存会话标题。请核对当前会话后重试。"),
        })
}

#[tauri::command]
pub async fn change_conversation(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, super::Recovery>,
    runtimes: State<'_, Runtimes>,
    target: QueueTarget,
    conversation_id: Option<Uuid>,
) -> Reply<zonecode::runtime::State> {
    use zonecode::storage::Error;
    let store = owner(&webview, &state)?;
    runtimes
        .change_area(
            store,
            recovery.inner(),
            target,
            AreaChange::Conversation(conversation_id),
        )
        .ok_or(STALE)?
        .map_err(|e| match e {
            Error::InUse => "会话已被占用，请选择其他会话。",
            Error::ProjectBusy => "当前工作区还有未结束的任务，请先处理队列。",
            _ => super::storage_message(e, "会话切换失败，请重新打开会话列表。"),
        })
}

/// Reset one idle area only. The returned generation replaces any stale webview execution identity.
#[tauri::command]
pub async fn reset_context(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, super::Recovery>,
    runtimes: State<'_, Runtimes>,
    target: QueueTarget,
    version: u64,
) -> Reply<zonecode::runtime::State> {
    let store = owner(&webview, &state)?;
    runtimes
        .reset_area(store, recovery.inner(), target, version)
        .ok_or(STALE)?
        .map_err(reset_message)
}

fn reset_message(error: zonecode::runtime::ResetError) -> &'static str {
    use zonecode::runtime::ResetError;
    match error {
        ResetError::Busy => "当前区域仍有未结束的任务，上下文未重置。",
        ResetError::Rejected(_) => "上下文未重置，请刷新本区状态。",
        ResetError::Committed(_) => "上下文已重置，新实例尚未就绪。请重试启动。",
        ResetError::Uncertain => "上下文保存结果待核对，请重新读取本区记录。",
    }
}

#[test]
fn z72_reset_command_maps_the_stage_not_the_storage_code() {
    use zonecode::{runtime::ResetError::*, storage::Error};
    assert_eq!(
        reset_message(Busy),
        "当前区域仍有未结束的任务，上下文未重置。"
    );
    for e in [Error::DurabilityUncertain, Error::Io, Error::ProjectBusy] {
        assert_eq!(reset_message(Rejected(e)), "上下文未重置，请刷新本区状态。");
    }
    for e in [Error::Io, Error::ProjectBusy] {
        assert_eq!(
            reset_message(Committed(e)),
            "上下文已重置，新实例尚未就绪。请重试启动。"
        );
    }
    assert_eq!(
        reset_message(Uncertain),
        "上下文保存结果待核对，请重新读取本区记录。"
    );
}

/// Save the latest authorized history using a native destination picker. Never accept an IPC path or body.
#[tauri::command]
pub async fn export_history(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, super::Recovery>,
    project_id: Uuid,
    chat_area: zonecode::storage::Area,
    labels: [String; 6],
) -> Reply<bool> {
    let store = owner(&webview, &state)?;
    let markdown = {
        let cache = recovery.read().map_err(|_| STALE)?;
        let startup = cache.as_ref().map_err(|_| STALE)?;
        zonecode::runtime::history_markdown(store, startup, project_id, chat_area, &labels)
            .map_err(|_| STALE)?
    };
    if markdown.is_empty() {
        return Err("当前区域还没有消息可导出。");
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let Some(destination) = rfd::AsyncFileDialog::new()
            .set_parent(&webview.window())
            .set_file_name(format!("ZoneCode-{}.md", chat_area.name()))
            .add_filter("Markdown", &["md"])
            .save_file()
            .await
        else {
            return Ok(false);
        };
        zonecode::runtime::save_markdown(destination.path(), &markdown).map_err(|_| STALE)?;
        Ok(true)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Err(STALE)
}

/// Save a submission to its original area. The native pipe owner settles it even after navigation.
#[tauri::command]
pub async fn submit_execution(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    input: TextSubmission,
) -> Reply<SubmissionReceipt> {
    let store = owner(&webview, &state)?;
    runtimes
        .submit_confirmed(store, input)
        .await
        .map_err(|failure| match failure {
            zonecode::storage::Error::Attachment => ATTACHMENT,
            zonecode::storage::Error::ProjectBusy => "本区有未结束的任务，输入已保留。",
            zonecode::storage::Error::InvalidReference => "模型不可用，请重新选择。",
            zonecode::storage::Error::StaleRevision => "供应商配置已变化，请重新加载后重试。",
            zonecode::storage::Error::DurabilityUncertain => "DURABILITY_UNCERTAIN",
            _ => "操作尚未完成。记录已保留，请核对任务结果。",
        })
}

/// Resolve an ambiguous delivery by reading the original area's submission index, without dispatch.
#[tauri::command]
pub async fn lookup_submission(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    target: QueueTarget,
    submission_id: Uuid,
) -> Reply<Option<zonecode::runtime::SubmissionStatus>> {
    runtimes
        .submission_status(owner(&webview, &state)?, target, submission_id)
        .map_err(|_| STALE)
}

/// Restrict queue mutation to typed operations on the main window's original generation.
#[tauri::command]
pub async fn change_queue(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    target: QueueTarget,
    change: QueueAction,
) -> Reply<()> {
    runtimes
        .change_queue(owner(&webview, &state)?, target, change)
        .map_err(|e| match e {
            zonecode::storage::Error::Attachment => ATTACHMENT,
            zonecode::storage::Error::StaleRevision => STALE,
            _ => super::storage_message(e, "操作尚未完成。记录已保留，请核对任务结果。"),
        })
}

/// Follow exactly one execution until its terminal frame. A lagged consumer may read the journal, never resubmit.
#[tauri::command]
pub async fn watch_execution(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    execution: Execution,
    events: Channel<Packet>,
    mut attached: Option<tauri::ipc::JavaScriptChannelId>,
) -> Reply<()> {
    owner(&webview, &state)?;
    let mut lease = runtimes.attach_view(execution).ok_or(STALE)?;
    let mut delivered = 0;
    loop {
        let (backlog, mut receiver) = runtimes.observe_view(execution).ok_or(STALE)?;
        if !receiver.available() || lease.has_changed().unwrap_or(false) {
            return Err(STALE);
        }
        if let Some(ack) = attached.take() {
            ack.channel_on(webview.clone())
                .send(execution)
                .map_err(|_| STALE)?;
        }
        for packet in backlog.into_iter().skip(delivered) {
            if !receiver.available() || lease.has_changed().unwrap_or(false) {
                return Err(STALE);
            }
            events.send((*packet).clone()).map_err(|_| STALE)?;
            delivered += 1;
            if matches!(packet.event, Output::Terminal { .. }) {
                return Ok(());
            }
        }
        loop {
            // Replacement ends only this observer. When the stream itself is
            // dropped, drain its buffered terminal before reporting a loss.
            let next = tokio::select! {
                biased;
                Ok(()) = lease.changed() => return Err(STALE),
                packet = receiver.recv() => packet,
            };
            match next {
                Ok(packet) => {
                    if !receiver.available() || lease.has_changed().unwrap_or(false) {
                        return Err(STALE);
                    }
                    events.send((*packet).clone()).map_err(|_| STALE)?;
                    delivered += 1;
                    if matches!(packet.event, Output::Terminal { .. }) {
                        return Ok(());
                    }
                }
                Err(RecvError::Lagged(_)) => break,
                Err(RecvError::Closed) => return Err(STALE),
            }
        }
    }
}

/// The submission owner persists the result once, even if the view was removed during cancellation.
#[tauri::command]
pub async fn stop_execution(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    execution: Execution,
    request_id: Option<String>,
) -> Reply<TurnOutcome> {
    owner(&webview, &state)?;
    runtimes
        .stop_bound(execution, request_id.as_deref())
        .await
        .ok_or(STALE)
}

/// A decision refers to an existing native request ID. It cannot initiate a process or supply tool inputs.
#[tauri::command]
pub async fn answer_execution(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    execution: Execution,
    request_id: String,
    decision: ControlDecision,
) -> Reply<zonecode::runtime::ControlReceipt> {
    owner(&webview, &state)?;
    runtimes
        .answer_confirmed(execution, &request_id, decision)
        .await
        .ok_or(STALE)
}
