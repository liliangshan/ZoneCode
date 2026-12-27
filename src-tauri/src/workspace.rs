//! Main-window storage commands. Project-relative file access never accepts a root from IPC or reads a vault entry.
use std::sync::{Mutex, RwLock};
use tauri::{Manager, State, Webview, async_runtime::JoinHandle, ipc::Channel};
use uuid::Uuid;
mod background;
pub mod browser;
pub mod cloud;
pub mod credentials;
pub mod execution;
pub mod files;
pub mod images;
pub mod mcp_services;
pub mod notifications;
pub mod onboarding;
pub mod preview;
#[cfg(feature = "lifecycle-probe")]
mod probe;
pub mod releases;
mod startup_window;
#[cfg(target_os = "macos")]
pub mod system_language;
mod wakeups;
pub use background::handle_event;
use zonecode::runtime::{ClosePlan, Runtimes, State as RuntimeState};
use zonecode::storage::{
    self, Area, Error, Project, ProjectAction, ProjectState, Store,
    recovery::{DisplayView, Startup},
    system::Preferences,
};
use zonecode::storage::{CloseDecision, CloseKind};

/// Cache eligibility independently of the project index. Reading a view never repeats cold recovery.
type Recovery = RwLock<storage::Result<Startup>>;

type Owner = storage::Result<Store>;
type Reply<T> = Result<T, &'static str>;

/// What the remote connection works with. The application keeps these until it ends.
struct Desktop {
    app: tauri::AppHandle,
    store: Store,
}
impl zonecode::remote::App for Desktop {
    fn office(&self) -> &zonecode::remote::Office {
        self.app.state::<zonecode::remote::Office>().inner()
    }
    fn store(&self) -> &Store {
        &self.store
    }
    fn runtimes(&self) -> &Runtimes {
        self.app.state::<Runtimes>().inner()
    }
}

/// The page that follows the remote connection. A reloaded page replaces its predecessor.
#[derive(Default)]
struct OfficePage(Mutex<Option<JoinHandle<()>>>);

/// A command that may open, close, archive or remove a directory, or call that off. However it ends, the remote connection
/// looks again at once: it gives up what is not open any more, and it offers again what is.
struct Recheck<'a>(State<'a, zonecode::remote::Office>);
impl Drop for Recheck<'_> {
    fn drop(&mut self) {
        self.0.recheck();
    }
}

/// Resolve the platform's per-user application directory once. Surface startup errors in the shell.
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "lifecycle-probe")]
    let owner = probe::store(app)?;
    #[cfg(not(feature = "lifecycle-probe"))]
    let owner = app
        .path()
        .home_dir()
        .map_err(|_| Error::Io)
        .and_then(|home| Store::open_profile(&home));
    let startup = owner
        .as_ref()
        .map_err(|error| *error)
        .and_then(Store::recover_open);
    app.manage(onboarding::Guide::new(
        &owner,
        app.path().resource_dir()?.join("playwright-core"),
    ));
    app.manage(zonecode::remote::Office::new(
        cfg!(feature = "lifecycle-probe") || owner.is_err(),
    ));
    app.manage(OfficePage::default());
    app.manage(credentials::Page::new(
        owner
            .as_ref()
            .ok()
            .and_then(|s| s.last_workspace().ok().flatten()),
    ));
    app.manage(zonecode::mcp::manage::Services::default());
    app.manage(providers::Checks::default());
    app.manage(releases::Pending::default());
    app.manage(execution::ChatScan::default());
    app.manage(Runtimes::default());
    browser::install(app, &app.state::<onboarding::Guide>(), &owner);
    app.manage(Recovery::new(startup));
    app.manage(owner);
    #[cfg(windows)]
    files::install(app);
    background::install(app)?;
    notifications::install(app);

    // Hashing the private tools and launching version probes must not hold the window's
    // event loop. All index reads share the same startup result, even on webview reload.
    let (ready, pending) = tokio::sync::watch::channel(false);
    app.manage(pending);
    startup_window::show(app)?;
    let handle = app.handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let owner = handle.state::<Owner>();
        if let Ok(store) = owner.inner() {
            store.unlock_vault(false);
        }
        let recovery = handle.state::<Recovery>();
        let runtimes = handle.state::<Runtimes>();
        if let Ok(store) = owner.inner()
            && let Ok(cache) = recovery.read()
            && let Ok(prepared) = cache.as_ref()
        {
            handle
                .state::<onboarding::Guide>()
                .initialize(store, &runtimes);
            runtimes.restore(store, prepared);
        }
        wakeups::install(&handle);
        let _ = ready.send(true);
        // The connection comes last. A second process never gets here with the data of the first one, and without a login
        // nothing is sent.
        let store = owner.inner().as_ref().ok().cloned();
        if let Some(store) = store {
            let app = handle.clone();
            let desktop = std::sync::Arc::new(Desktop { app, store });
            tauri::async_runtime::spawn(zonecode::remote::Office::run_hub(desktop));
        }
    });
    Ok(())
}

/// Only a status value crosses IPC. A retry never replays a business request.
#[tauri::command]
pub async fn credential_vault(
    webview: Webview,
    state: State<'_, Owner>,
    retry: bool,
) -> Reply<&'static str> {
    let store = owner(&webview, &state)?.clone();
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let status = store.unlock_vault(retry);
        if retry && status == "ready" {
            // The tool settings of open projects have just become readable.
            for project in store.list_projects().unwrap_or_default() {
                app.state::<Runtimes>()
                    .refresh_tools(&store, project.project_id);
            }
        }
        status
    })
    .await
    .map_err(|_| "LOCKED")
}

/// Allow only the app's main document, including the configured Vite origin in development.
fn authorize<R: tauri::Runtime>(webview: &Webview<R>) -> Reply<()> {
    let url = webview.url().map_err(|_| "无法识别当前窗口。")?;
    let local = (url.port().is_none()
        && matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        ))
        || (cfg!(debug_assertions)
            && url.origin().ascii_serialization() == "http://127.0.0.1:1420");
    if !local
        || !url.username().is_empty()
        || url.password().is_some()
        || webview.label() != "main"
        || webview.window().label() != "main"
        || !matches!(url.path(), "/" | "/index.html")
    {
        return Err("无法识别当前窗口。");
    }
    Ok(())
}

/// Require the process lease for file access and preference writes. Never substitute another root.
fn owner<'a, R: tauri::Runtime>(webview: &Webview<R>, state: &'a Owner) -> Reply<&'a Store> {
    authorize(webview)?;
    state.as_ref().map_err(|error| match error {
        Error::InUse => "数据目录正在使用中。请切回已打开的 ZoneCode 窗口。",
        _ => "无法打开数据目录。请检查磁盘空间和目录权限。",
    })
}

/// Keep an uncertain post-rename outcome distinct from a rejected save. Never forward disk details.
fn storage_message(error: Error, fallback: &'static str) -> &'static str {
    match error {
        Error::UnsupportedVersion => "当前版本不支持此数据格式，原文件未改动。请用兼容版本打开。",
        Error::StorageFull => "磁盘空间不足，本次更改未保存。请释放空间后重试。",
        Error::DurabilityUncertain => {
            "磁盘同步失败，保存结果待核对。请重启后检查列表，避免重复添加。"
        }
        _ => fallback,
    }
}

/// Join the in-memory process snapshot to a project without touching its session files.
#[derive(serde::Serialize)]
pub struct ProjectRow {
    #[serde(flatten)]
    project: Project,
    runtimes: Vec<RuntimeState>,
    #[serde(
        rename = "pendingConfirmation",
        skip_serializing_if = "Option::is_none"
    )]
    pending_confirmation: Option<ClosePlan>,
    #[serde(rename = "pendingRelease", skip_serializing_if = "Option::is_none")]
    pending_release: Option<CloseDecision>,
    #[serde(
        rename = "detachedCredentials",
        skip_serializing_if = "std::ops::Not::not"
    )]
    detached_credentials: bool,
}

impl ProjectRow {
    /// Do not expose a previous active state on an archived or closed project.
    fn new(project: Project, states: &[RuntimeState]) -> Self {
        let runtimes = states
            .iter()
            .filter(|row| {
                project.state == ProjectState::Open && row.project_id == project.project_id
            })
            .cloned()
            .collect();
        Self {
            project,
            runtimes,
            pending_confirmation: None,
            pending_release: None,
            detached_credentials: false,
        }
    }

    fn with_confirmation(mut self, store: &Store, runtimes: &Runtimes) -> Self {
        if let Some(intent) = self.project.closing {
            let id = self.project.project_id;
            self.pending_release = store.pending_release(id, intent.token);
            self.pending_confirmation = runtimes.live_confirmation(id, intent);
        }
        self
    }
}

/// Include non-sensitive onboarding progress with the same project scan even on empty first launch.
#[derive(serde::Serialize)]
pub struct ProjectIndex {
    vault: &'static str,
    projects: Vec<ProjectRow>,
    setup: onboarding::Progress,
    office: zonecode::remote::Snapshot,
    #[serde(rename = "systemEvents")]
    system_events: bool,
    #[serde(rename = "conversationTitles")]
    conversation_titles: bool,
    #[serde(rename = "lastWorkspace")]
    last_workspace: Option<storage::system::WorkspaceLocation>,
}

/// List projects without touching model metadata, vault entries, session files or source folders.
#[tauri::command]
pub async fn list_projects(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
    guide: State<'_, onboarding::Guide>,
    office: State<'_, zonecode::remote::Office>,
) -> Reply<ProjectIndex> {
    let store = owner(&webview, &state)?;
    let mut ready = webview
        .state::<tokio::sync::watch::Receiver<bool>>()
        .inner()
        .clone();
    ready.wait_for(|done| *done).await.map_err(|_| "启动失败")?;
    let projects = store.list_projects().map_err(|error| {
        storage_message(
            error,
            "项目列表读取失败。请检查项目配置和版本，原文件未改动。",
        )
    })?;
    let states = runtimes.states();
    Ok(ProjectIndex {
        vault: store.unlock_vault(false),
        projects: projects
            .into_iter()
            .map(|p| ProjectRow::new(p, &states).with_confirmation(store, &runtimes))
            .collect(),
        setup: guide.progress(),
        office: office.snapshot().await,
        system_events: true,
        conversation_titles: true,
        // Navigation metadata is optional; an unreadable hint must not hide the project list.
        last_workspace: store.last_workspace().ok().flatten(),
    })
}

/// Record only the view chosen in the main window. This never opens or resumes a project.
#[tauri::command]
pub async fn remember_workspace<R: tauri::Runtime>(
    webview: Webview<R>,
    state: State<'_, Owner>,
    project_id: Uuid,
    chat_area: Area,
) -> Reply<()> {
    let store = owner(&webview, &state)?.clone();
    let page = webview.state::<credentials::Page>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        // The live selection belongs to the main document. A failed preference save must
        // not leave the previous project's management panel authorized.
        let target = storage::system::WorkspaceLocation {
            project_id,
            chat_area,
        };
        page.select(store.preview_ready(project_id).ok().map(|()| target));
        store.remember_workspace(target)
    })
    .await
    .map_err(|_| "无法保存上次打开的工作区。")?
    .map_err(|e| storage_message(e, "无法保存上次打开的工作区。"))
}

/// Require the main local document and its original data lease before any account operation.
/// Only the secret-free account projection returns to the renderer; local tasks are never affected.
#[tauri::command]
pub async fn office_action(
    webview: Webview,
    state: State<'_, Owner>,
    office: State<'_, zonecode::remote::Office>,
    runtimes: State<'_, Runtimes>,
    revision: Uuid,
    action: zonecode::remote::Action,
) -> Reply<zonecode::remote::Snapshot> {
    let store = owner(&webview, &state)?;
    Ok(match action {
        // The only action about a saved result. It needs the queue that holds it, and neither an account nor a connection.
        zonecode::remote::Action::Retire(shown) => {
            office
                .end_deliveries(store, &runtimes, revision, &shown)
                .await
        }
        action => office.act(store, revision, action).await,
    })
}

/// Send the account projection now and after every change of the connection, of an open directory or of a result that
/// waits. The page only observes: subscribing neither opens a connection nor asks the controller for anything.
#[tauri::command]
pub async fn watch_office(
    webview: Webview,
    state: State<'_, Owner>,
    events: Channel<zonecode::remote::Snapshot>,
) -> Reply<()> {
    let store = owner(&webview, &state)?.clone();
    let app = webview.app_handle().clone();
    let page = tauri::async_runtime::spawn(async move {
        let office = app.state::<zonecode::remote::Office>();
        office
            .follow(&store, |view| events.send(view).is_ok())
            .await;
    });
    let current = webview.state::<OfficePage>();
    let earlier = current.0.lock().map_err(|_| "watch")?.replace(page);
    if let Some(earlier) = earlier {
        earlier.abort();
    }
    Ok(())
}

/// Read process facts independently of chat selection, without creating or restarting any slots.
#[tauri::command]
pub async fn runtime_states(
    webview: Webview,
    state: State<'_, Owner>,
    runtimes: State<'_, Runtimes>,
) -> Reply<Vec<RuntimeState>> {
    owner(&webview, &state)?;
    Ok(runtimes.states())
}

/// Revalidate only the requested failed slot. No client path, CLI arguments or process ID is accepted.
#[tauri::command]
pub async fn retry_runtime(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    chat_area: Area,
    generation: u64,
) -> Reply<RuntimeState> {
    let store = owner(&webview, &state)?.clone();
    let unavailable = "无法读取进程状态，请重试。";
    let app = webview.app_handle().clone();
    // One eligible area only. Never pin the window's entire recovery cache
    // across queue reconciliation, profile I/O, or child initialization.
    tauri::async_runtime::spawn_blocking(move || {
        let mut snapshot = Startup::default();
        let key = (project_id, chat_area);
        {
            let recovery = app.state::<Recovery>();
            let mut cache = recovery.write().map_err(|_| unavailable)?;
            let startup = cache.as_mut().map_err(|_| unavailable)?;
            startup
                .retry_failed(&store, project_id, chat_area)
                .map_err(|_| "区域准备失败，请检查项目目录和配置。")?;
            snapshot
                .areas
                .insert(key, startup.areas.get(&key).ok_or(unavailable)?.clone());
        }
        app.state::<Runtimes>()
            .retry(&store, &snapshot, project_id, chat_area, generation)
            .ok_or(unavailable)
    })
    .await
    .map_err(|_| unavailable)?
}

/// Restart one idle CLI generation in place without changing conversation, context or queue.
#[tauri::command]
pub async fn restart_runtime(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    chat_area: Area,
    generation: u64,
) -> Reply<RuntimeState> {
    let store = owner(&webview, &state)?.clone();
    let app = webview.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let recovery = app.state::<Recovery>();
        app.state::<Runtimes>()
            .restart_area(&store, recovery.inner(), project_id, chat_area, generation)
            .ok_or("无法重启 CLI，请重试。")?
            .map_err(|e| match e {
                zonecode::storage::Error::ProjectBusy => {
                    "当前工作区还有未结束的任务，请先处理队列。"
                }
                _ => "无法重启 CLI，请重试。",
            })
    })
    .await
    .map_err(|_| "无法重启 CLI，请重试。")?
}

/// What one displayed tool call was asked and what it returned. Read when the user opens the row.
#[tauri::command]
pub async fn tool_detail(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    chat_area: Area,
    call: String,
) -> Reply<Option<storage::ToolCall>> {
    let store = owner(&webview, &state)?.clone();
    tauri::async_runtime::spawn_blocking(move || {
        store.session(project_id, chat_area)?.tool_call(&call)
    })
    .await
    .map_err(|_| "无法读取工具详情。")?
    .map_err(|_| "无法读取工具详情。")
}

/// Return an area-bound, display-only projection. There is no submission, CLI or report handle in IPC.
#[tauri::command]
pub async fn load_area(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    project_id: Uuid,
    chat_area: Area,
    retry: Option<bool>,
    editor_id: Option<Uuid>,
) -> Reply<DisplayView> {
    let store = owner(&webview, &state)?;
    let read = || -> storage::Result<DisplayView> {
        if retry == Some(true) {
            let mut cache = recovery.write().map_err(|_| Error::Io)?;
            cache
                .as_mut()
                .map_err(|error| *error)?
                .retry_failed(store, project_id, chat_area)?;
        }
        let cache = recovery.read().map_err(|_| Error::Io)?;
        cache
            .as_ref()
            .map_err(|error| *error)?
            .display(store, project_id, chat_area)
    };
    let mut view = read().map_err(|error| match error {
        Error::InvalidDirectory => "无法访问所选目录，请检查文件夹是否存在和访问权限。",
        _ => storage_message(
            error,
            "无法读取区域记录。未发送任务，请检查项目配置和数据文件。",
        ),
    })?;
    // Acquire the runtime lock only after the storage snapshot is released.
    if let DisplayView::Open(open) = &mut view {
        let runtimes = webview.state::<Runtimes>();
        open.bind_editor(editor_id);
        let (lost, unavailable) = runtimes.lost_calls(store, project_id);
        open.lost_calls = lost.len();
        open.receipts_unavailable = unavailable;
        open.queue.activity = runtimes.queue_activity(project_id, chat_area, &open.queue);
        runtimes.overlay_flow_delay(project_id, chat_area, &mut open.queue);
    }
    Ok(view)
}

/// Only the leased profile supplies UI preferences, including for the disposable probe.
#[tauri::command]
pub async fn load_preferences(
    webview: Webview,
    state: State<'_, Owner>,
    system_language: Option<String>,
) -> Reply<Option<Preferences>> {
    authorize(&webview)?;
    // list_projects reports an unavailable profile. Don't show a second error for the same failure.
    let saved = match state.inner() {
        Ok(store) => store
            .load_preferences()
            .map_err(|_| "无法读取系统偏好，原设置未改动。本次更改仅在当前窗口生效。")?,
        Err(_) => None,
    };
    let language = saved
        .as_ref()
        .and_then(|p| p.language.as_deref())
        .or(system_language.as_deref())
        .unwrap_or("en");
    notifications::configure(webview.app_handle(), saved.as_ref(), Some(language));
    background::set_language(webview.app_handle(), language).map_err(|_| "无法更新系统菜单。")?;
    Ok(saved)
}

/// Save only the validated, non-sensitive preference object, not a generic key/value pair.
#[tauri::command]
pub async fn save_preferences(
    webview: Webview,
    state: State<'_, Owner>,
    preferences: Preferences,
    system_language: Option<String>,
) -> Reply<()> {
    let store = owner(&webview, &state)?;
    let language = preferences
        .language
        .as_deref()
        .or(system_language.as_deref())
        .unwrap_or("en");
    notifications::configure(webview.app_handle(), Some(&preferences), Some(language));
    background::set_language(webview.app_handle(), language).map_err(|_| "无法更新系统菜单。")?;
    store
        .save_preferences(&preferences)
        .map_err(|_| "系统偏好保存失败。更改已在当前窗口生效，请检查写入权限后重新选择。")
}

/// Return management metadata, including disabled rows but no secrets or credential references.
#[tauri::command]
pub async fn list_providers(
    webview: Webview,
    state: State<'_, Owner>,
) -> Reply<storage::CatalogView> {
    owner(&webview, &state)?.catalog_view().map_err(|error| {
        storage_message(
            error,
            "模型配置读取失败。请检查供应商和模型文件，原文件未改动。",
        )
    })
}

pub mod providers;

/// Localize only the native dialog caption; path and ownership checks remain independent of language.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn picker_title(language: &str, creating: bool) -> &'static str {
    if creating {
        return match language {
            "zh-cn" => "选择父目录",
            "zh-tw" => "選擇上層資料夾",
            "ja" => "親フォルダーを選択",
            "ko" => "상위 폴더 선택",
            "fr" => "Choisir le dossier parent",
            "de" => "Übergeordneten Ordner wählen",
            _ => "Select parent folder",
        };
    }
    match language {
        "zh-cn" => "打开项目",
        "zh-tw" => "開啟專案",
        "ja" => "プロジェクトを開く",
        "ko" => "프로젝트 열기",
        "fr" => "Ouvrir un projet",
        "de" => "Projekt öffnen",
        _ => "Open project",
    }
}

/// Keep lifecycle errors local to the chosen row, without exposing filesystem or process details.
fn project_error(error: Error) -> &'static str {
    match error {
        Error::InvalidDirectory => "无法访问所选目录，请检查文件夹是否存在和访问权限。",
        Error::InvalidName => "名称无效。请输入不超过 120 个字符的单行名称。",
        Error::FolderExists => "同名文件或文件夹已存在，请换一个名称。",
        Error::ProjectBusy => "项目仍有任务运行，请先结束任务再试。",
        Error::StaleRevision | Error::UnknownProject => "项目状态已变化，请重新打开项目列表。",
        _ => storage_message(
            error,
            "项目保存失败。请检查数据目录和项目配置，源文件未改动。",
        ),
    }
}

/// A project change returns either the actual committed row or a single native close decision.
#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum ProjectReply {
    Row(Box<ProjectRow>),
    Confirm {
        confirmation: ClosePlan,
        /// The first gate was moved but has not passed its directory barrier.
        /// Unlike a failed final stop, the user may still cancel this decision.
        #[serde(rename = "pendingGate")]
        pending_gate: bool,
        #[serde(rename = "pendingRelease", skip_serializing_if = "Option::is_none")]
        pending_release: Option<CloseDecision>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<&'static str>,
    },
}

/// Resolve the original operation, including an explicit recovery check after a crash.
#[tauri::command]
pub async fn resolve_close(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    token: Uuid,
    decision: CloseDecision,
) -> Reply<ProjectRow> {
    let store = owner(&webview, &state)?;
    let _open = Recheck(webview.state());
    let mut cache = recovery.write().map_err(|_| project_error(Error::Io))?;
    let startup = cache.as_mut().map_err(|e| project_error(*e))?;
    let project = match decision {
        CloseDecision::Cancel => runtimes.cancel_close(store, project_id, token),
        CloseDecision::Stop => runtimes.finish_close(store, startup, project_id, token),
        CloseDecision::Review => runtimes.review_close(store, startup, project_id, token),
    };
    match project {
        Ok(row) => {
            if decision != CloseDecision::Cancel {
                webview.state::<credentials::Page>().forget(project_id);
            }
            Ok(ProjectRow::new(row, &runtimes.states()))
        }
        Err(Error::DurabilityUncertain)
            if store.pending_release(project_id, token) == Some(decision) =>
        {
            let row = store
                .list_projects()
                .map_err(project_error)?
                .into_iter()
                .find(|p| p.project_id == project_id && p.closing.is_some_and(|i| i.token == token))
                .ok_or_else(|| project_error(Error::StaleRevision))?;
            Ok(ProjectRow::new(row, &[]).with_confirmation(store, &runtimes))
        }
        Err(error) => Err(storage_message(
            error,
            "操作尚未完成。记录已保留，请核对任务结果。",
        )),
    }
}

/// Serialize state changes with the picker, recovery and retry. IPC never accepts a workspace path.
#[tauri::command]
pub async fn project_action(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    expected: ProjectState,
    action: ProjectAction,
) -> Reply<ProjectReply> {
    let store = owner(&webview, &state)?;
    let _open = Recheck(webview.state());
    webview.state::<onboarding::Guide>().require_ready()?;
    let mut cache = recovery.write().map_err(|_| project_error(Error::Io))?;
    let startup = cache.as_mut().map_err(|e| project_error(*e))?;
    let kind = match action {
        ProjectAction::Close => Some(CloseKind::Close),
        ProjectAction::Archive => Some(CloseKind::Archive),
        ProjectAction::Remove => Some(CloseKind::Remove),
        _ => None,
    };
    let project = if let Some(kind) = kind
        && expected == ProjectState::Open
    {
        // Even an empty inventory must not turn a retry of an uncertain
        // initial gate into consent to close, archive, or remove the project.
        let resuming = runtimes.pending_close(project_id, kind).is_some();
        let confirmation = match runtimes.begin_close(store, project_id, kind) {
            Ok(plan) => plan,
            Err(Error::DurabilityUncertain) => {
                let confirmation = runtimes
                    .pending_close(project_id, kind)
                    .ok_or_else(|| project_error(Error::DurabilityUncertain))?;
                return Ok(ProjectReply::Confirm {
                    confirmation,
                    pending_gate: true,
                    pending_release: None,
                    error: Some("操作尚未完成。记录已保留，请核对任务结果。"),
                });
            }
            Err(error) => return Err(project_error(error)),
        };
        if resuming || !confirmation.affected.is_empty() {
            return Ok(ProjectReply::Confirm {
                confirmation,
                pending_gate: false,
                pending_release: None,
                error: None,
            });
        }
        match runtimes.finish_close(store, startup, project_id, confirmation.intent.token) {
            Ok(row) => row,
            // The native gate may already have reaped both children. Keep its token for a safe retry.
            Err(error) => {
                return Ok(ProjectReply::Confirm {
                    pending_release: store.pending_release(project_id, confirmation.intent.token),
                    confirmation,
                    pending_gate: false,
                    error: Some(storage_message(
                        error,
                        "操作尚未完成。记录已保留，请核对任务结果。",
                    )),
                });
            }
        }
    } else {
        runtimes
            .project_action(store, startup, project_id, expected, action)
            .map_err(project_error)?
    };
    if project.removed || project.state != ProjectState::Open {
        webview.state::<credentials::Page>().forget(project_id);
    }
    let opened = matches!(expected, ProjectState::Closed | ProjectState::Archived)
        && project.state == ProjectState::Open;
    if opened {
        webview
            .state::<onboarding::Guide>()
            .opened(store, &runtimes, startup, &project)?;
    }
    let mut row = ProjectRow::new(project, &runtimes.states());
    row.detached_credentials = opened && store.has_detached_credentials(project_id);
    Ok(ProjectReply::Row(Box::new(row)))
}

/// Register only the folder selected by the system dialog and return the native stable identity.
#[tauri::command]
pub async fn choose_workspace(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    runtimes: State<'_, Runtimes>,
    language: Option<String>,
    child: Option<String>,
) -> Reply<Option<ProjectRow>> {
    let store = owner(&webview, &state)?;
    let _open = Recheck(webview.state());
    webview.state::<onboarding::Guide>().require_ready()?;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let selected = rfd::AsyncFileDialog::new()
            .set_parent(&webview.window())
            .set_title(picker_title(
                language.as_deref().unwrap_or("en"),
                child.is_some(),
            ))
            .set_can_create_directories(true)
            .pick_folder()
            .await;
        let Some(file) = selected else {
            return Ok(None);
        };
        authorize(&webview)?;
        let mut cache = recovery.write().map_err(|_| project_error(Error::Io))?;
        let startup = cache.as_mut().map_err(|error| project_error(*error))?;
        let project = runtimes
            .select_folder(store, startup, file.path(), child.as_deref())
            .map_err(project_error)?;
        webview
            .state::<onboarding::Guide>()
            .opened(store, &runtimes, startup, &project)?;
        let mut row =
            ProjectRow::new(project, &runtimes.states()).with_confirmation(store, &runtimes);
        row.detached_credentials = store.has_detached_credentials(row.project.project_id);
        Ok(Some(row))
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    Err("当前系统暂不支持选择工作目录。")
}
