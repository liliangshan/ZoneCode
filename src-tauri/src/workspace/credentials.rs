//! User-only project credential management. No command returns a stored value.
use super::{Owner, owner};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::sync::{Arc, Mutex};
use tauri::{
    Manager, Runtime, State, Webview,
    async_runtime::JoinHandle,
    ipc::{Channel, InvokeBody, Request},
};
use uuid::Uuid;
use zonecode::runtime::{FillDecision, FillRequest, Runtimes};
use zonecode::storage::{
    Area, Store,
    credentials::{Changed, Fault, Fields, Input, List, Records, Recovery, Restore},
    system::WorkspaceLocation,
};

type Reply<T> = Result<T, Fault>;

#[cfg(test)]
mod tests;

/// The main document has one selected project, shared by its two areas. A new selection
/// invalidates old forms even when both projects have a never-written (nil) revision.
#[derive(Clone)]
pub struct Page {
    active: Arc<Mutex<Option<Scope>>>,
    selected: Arc<Mutex<Option<(WorkspaceLocation, Uuid)>>>,
    watch: Arc<Mutex<Option<JoinHandle<()>>>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    project_id: Uuid,
    view: Uuid,
}

impl Page {
    pub(super) fn new(project: Option<WorkspaceLocation>) -> Self {
        let page = Self {
            active: Arc::default(),
            selected: Arc::default(),
            watch: Arc::default(),
        };
        page.select(project);
        page
    }

    pub(super) fn select(&self, target: Option<WorkspaceLocation>) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let mut selected = self.selected.lock().unwrap_or_else(|e| e.into_inner());
        let project = target.map(|t| t.project_id);
        if selected.map(|s| s.0) != target {
            *selected = target.map(|t| (t, Uuid::new_v4()));
        }
        if active.map(|s| s.project_id) != project {
            *active = project.map(|project_id| Scope {
                project_id,
                view: Uuid::new_v4(),
            });
        }
    }

    pub(super) fn forget(&self, project: Uuid) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if active.is_some_and(|s| s.project_id == project) {
            *active = None;
            *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    fn follow(&self, store: &Store, events: Channel<Notice>) -> Reply<()> {
        let mut watch = self.watch.lock().map_err(|_| Fault::Unavailable)?;
        // One channel per document: reloading invalidates all pre-reload fill submissions,
        // without changing either the pending request or the project-wide manager scope.
        if let Some((_, view)) = self
            .selected
            .lock()
            .map_err(|_| Fault::Unavailable)?
            .as_mut()
        {
            *view = Uuid::new_v4();
        }
        let mut changes = store.credential_changes();
        let mut requests = store.credential_requests();
        let current = tauri::async_runtime::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let event = match tokio::select! {
                    changed = changes.recv() => changed.map(Notice::Changed),
                    request = requests.recv() => request.map(|request_id|Notice::Request{request_id}),
                } {
                    Ok(event) => event,
                    Err(RecvError::Lagged(_)) => Notice::Reload,
                    Err(RecvError::Closed) => break,
                };
                if events.send(event).is_err() {
                    break;
                }
            }
        });
        if let Some(old) = watch.replace(current) {
            old.abort();
        }
        Ok(())
    }
}

/// One main-window Channel, not a broadcast to preview windows. The shell fans out to mounted panels.
#[derive(Serialize)]
#[serde(tag = "type")]
pub enum Notice {
    #[serde(rename = "credentials/changed")]
    Changed(Changed),
    #[serde(rename = "credentials/request")]
    Request {
        #[serde(rename = "requestId")]
        request_id: Uuid,
    },
    #[serde(rename = "credentials/reload")]
    Reload,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Watch {
    events: tauri::ipc::JavaScriptChannelId,
}

#[tauri::command]
pub fn watch_credentials<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<()> {
    let store = owner(&webview, &state).map_err(|_| Fault::Unavailable)?;
    let watch: Watch = decode(&request)?;
    webview
        .state::<Page>()
        .follow(store, watch.events.channel_on(webview.clone()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FillReply {
    project_id: Uuid,
    chat_area: Area,
    view: Uuid,
    request_id: Uuid,
    revision: Uuid,
    decision: FillDecision,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FillQuery {
    project_id: Uuid,
    chat_area: Area,
    queue_id: Uuid,
    generation: u64,
    context_generation: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingFill {
    view: Uuid,
    pending: Option<FillRequest>,
    other_pending: bool,
}

#[tauri::command]
pub fn credential_pending<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    request: Request<'_>,
) -> Reply<PendingFill> {
    owner(&webview, &state).map_err(|_| Fault::Unavailable)?;
    let query: FillQuery = decode(&request)?;
    let target = WorkspaceLocation {
        project_id: query.project_id,
        chat_area: query.chat_area,
    };
    let page = webview.state::<Page>();
    let selected = page.selected.lock().map_err(|_| Fault::Unavailable)?;
    let (current, view) = selected.ok_or(Fault::Unavailable)?;
    if current != target {
        return Err(Fault::ScopeMismatch);
    }
    let other = if target.chat_area == Area::Main {
        Area::Parallel
    } else {
        Area::Main
    };
    let pending = runtimes.credential_pending(target.project_id, target.chat_area);
    if pending.as_ref().is_some_and(|p| {
        p.owner.generation != query.generation
            || p.queue_id != query.queue_id
            || p.context_generation != query.context_generation
    }) {
        return Err(Fault::ScopeMismatch);
    }
    Ok(PendingFill {
        view,
        pending,
        other_pending: runtimes.has_credential_request(target.project_id, other),
    })
}

#[tauri::command]
pub async fn credential_resolve<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<()> {
    owner(&webview, &state).map_err(|_| Fault::Unavailable)?;
    let answer: FillReply = decode(&request)?;
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let page = app.state::<Page>();
        let active = page.selected.lock().map_err(|_| Fault::Unavailable)?;
        let target = WorkspaceLocation {
            project_id: answer.project_id,
            chat_area: answer.chat_area,
        };
        if *active != Some((target, answer.view)) {
            return Err(Fault::ScopeMismatch);
        }
        app.state::<Runtimes>().credential_resolve(
            target.project_id,
            target.chat_area,
            answer.request_id,
            answer.revision,
            answer.decision,
        )
    })
    .await
    .map_err(|_| Fault::DurabilityUncertain)?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Query {
    project_id: Uuid,
}

/// No value on a keep, and no implicit upsert. Only a replacement can transfer ownership.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Save {
    Create {
        fields: Fields,
        value: Input,
    },
    Keep {
        id: String,
        fields: Fields,
    },
    Replace {
        id: String,
        fields: Fields,
        value: Input,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit<T> {
    scope: Scope,
    revision: Uuid,
    action: T,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch {
    id: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Remove {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Clear {
    confirmed_count: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Resolve {
    scope: Scope,
    revision: String,
    action: Restore,
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum View {
    Ready {
        scope: Scope,
        #[serde(flatten)]
        list: List,
        affected: usize,
    },
    Recovery {
        scope: Scope,
        #[serde(flatten)]
        recovery: Recovery,
    },
}

/// Decode the entire envelope after verifying the caller. Tauri's normal argument errors
/// can quote input; a bad field here always produces a closed, value-free error code.
fn decode<T: DeserializeOwned>(request: &Request<'_>) -> Reply<T> {
    let InvokeBody::Json(body) = request.body() else {
        return Err(Fault::InvalidRequest);
    };
    T::deserialize(body).map_err(|_| Fault::InvalidRequest)
}

async fn run<R: Runtime, T: DeserializeOwned + Send + 'static>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
    op: impl FnOnce(&Store, Scope, T) -> Reply<View> + Send + 'static,
) -> Reply<View> {
    let store = owner(&webview, &state)
        .map_err(|_| Fault::Unavailable)?
        .clone();
    let input = decode(&request)?;
    let page = webview.state::<Page>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Selection and commit are ordered. The store separately checks the project lifecycle
        // and expected revision while holding its writer. No renderer-supplied file paths.
        let active = page.active.lock().map_err(|_| Fault::Unavailable)?;
        let current = active.ok_or(Fault::Unavailable)?;
        op(&store, current, input)
    })
    .await
    .map_err(|_| Fault::Storage)?
}

fn ready(scope: Scope, list: List) -> View {
    View::Ready {
        scope,
        list,
        affected: 0,
    }
}

fn list(store: &Store, scope: Scope, query: Query) -> Reply<View> {
    if query.project_id != scope.project_id {
        return Err(Fault::ScopeMismatch);
    }
    match store.credential_list(scope.project_id) {
        Ok(rows) => Ok(ready(scope, rows)),
        Err(Fault::RestoreRequired | Fault::Foreign | Fault::Damaged | Fault::Newer) => {
            let recovery = store
                .credential_recovery(scope.project_id)?
                .ok_or(Fault::StaleRevision)?;
            Ok(View::Recovery { scope, recovery })
        }
        Err(other) => Err(other),
    }
}

#[tauri::command]
pub async fn credential_list<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<View> {
    run(webview, state, request, list).await
}

/// Count newly revoked children inside the same transaction as the edit.
fn edit<T>(
    store: &Store,
    current: Scope,
    edit: Edit<T>,
    apply: impl FnOnce(&mut Records, Uuid, T) -> Reply<()>,
) -> Reply<View> {
    if edit.scope != current {
        return Err(Fault::ScopeMismatch);
    }
    let mut affected = 0;
    let list = store.edit_credentials(current.project_id, edit.revision, |rows| {
        let before = rows.revoked_count();
        apply(rows, edit.revision, edit.action)?;
        affected = rows.revoked_count().saturating_sub(before);
        Ok(())
    })?;
    Ok(View::Ready {
        scope: current,
        list,
        affected,
    })
}

#[tauri::command]
pub async fn credential_save<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<View> {
    run(webview, state, request, |store, active, input| {
        edit(store, active, input, |rows, revision, save| match save {
            Save::Create { fields, value } => rows.create(revision, fields, value),
            Save::Keep { id, fields } => rows.edit(revision, &id, fields, None),
            Save::Replace { id, fields, value } => rows.edit(revision, &id, fields, Some(value)),
        })
    })
    .await
}

#[tauri::command]
pub async fn credential_switch<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<View> {
    run(webview, state, request, |store, active, input| {
        edit(store, active, input, |rows, revision, switch: Switch| {
            rows.set_enabled(revision, &switch.id, switch.enabled)
        })
    })
    .await
}

#[tauri::command]
pub async fn credential_remove<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<View> {
    run(webview, state, request, |store, active, input| {
        edit(store, active, input, |rows, revision, remove: Remove| {
            rows.remove(revision, &remove.id)
        })
    })
    .await
}

#[tauri::command]
pub async fn credential_clear<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<View> {
    run(webview, state, request, |store, active, input| {
        edit(store, active, input, |rows, revision, clear: Clear| {
            if clear.confirmed_count == 0 || clear.confirmed_count != rows.count() {
                return Err(Fault::StaleRevision);
            }
            rows.clear(revision)
        })
    })
    .await
}

#[tauri::command]
pub async fn credential_restore<R: Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    request: Request<'_>,
) -> Reply<View> {
    run(webview, state, request, |store, active, input: Resolve| {
        if input.scope != active {
            return Err(Fault::ScopeMismatch);
        }
        let list = store.restore_credentials(active.project_id, &input.revision, input.action)?;
        Ok(ready(active, list))
    })
    .await
}
