//! Private setup is independent of project selection. Only reviewed tokens authorize downloads.
use super::{Owner, Recovery, Reply, RuntimeState, authorize, owner, storage_message};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{Manager, State, Webview};
use uuid::Uuid;
use zonecode::{
    runtime::{
        Runtimes,
        environment::{Inspection, Issue, Region, TransferProgress, UpdateProgress, update_tools},
    },
    storage::{
        ProjectState, Store, WorkspaceDefaults,
        system::{Setup, Usage},
    },
};

const SAVE: &str = "无法保存引导设置。请检查本机权限后重试。";
const STALE: &str = "设置已变化，请重新检测。";
const REQUIRED: &str = "请先完成 CLI、Node.js 和 npx 的下载与检测。";

pub struct Guide {
    choices: Mutex<Choices>,
}

struct Choices {
    saved: Setup,
    // A legacy completion flag alone is never enough. This is recomputed on every cold start.
    ready: bool,
    plan: Option<Inspection>,
    transfer: Option<Download>,
    updating: bool,
}

struct Download {
    attempt: Uuid,
    cancelled: Arc<AtomicBool>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    project_id: Option<Uuid>,
    mode: Option<Usage>,
    region: Option<Region>,
    finished: bool,
    repair: bool,
}

impl Choices {
    fn cancel(&self, attempt: Uuid) -> bool {
        let Some(active) = self.transfer.as_ref().filter(|t| t.attempt == attempt) else {
            return false;
        };
        active.cancelled.store(true, Ordering::Release);
        true
    }

    fn save(&mut self, store: &Store, next: Setup) -> Reply<()> {
        store
            .save_setup(&next)
            .map_err(|e| storage_message(e, SAVE))?;
        self.saved = next;
        Ok(())
    }

    fn reviewed(&self, token: Uuid) -> Reply<&Inspection> {
        if self.updating || self.transfer.is_some() {
            return Err(STALE);
        }
        self.plan.as_ref().filter(|p| p.token == token).ok_or(STALE)
    }

    fn can_start(&self, token: Uuid) -> Reply<()> {
        let plan = self.reviewed(token)?;
        if plan.program.is_none() || !plan.tools.iter().all(|t| t.ready) {
            return Err(REQUIRED);
        }
        Ok(())
    }
}

/// Store::open creates an empty catalog on first use. Preserve the region, but never probe
/// or launch an external CLI path saved by older installations.
fn startup_setup(owner: &Owner, saved: zonecode::storage::Result<Option<Setup>>) -> Setup {
    let finished = match saved {
        Ok(Some(progress)) => {
            return Setup {
                cli: None,
                ..progress
            };
        }
        Ok(None) => !owner.as_ref().is_ok_and(|store| {
            store.list_projects().is_ok_and(|rows| rows.is_empty())
                && store
                    .catalog()
                    .is_ok_and(|catalog| catalog.providers.is_empty())
        }),
        Err(_) => false, // Never trust or overwrite an unreadable setup record.
    };
    Setup {
        finished,
        ..Default::default()
    }
}

impl Guide {
    pub(super) fn new(owner: &Owner) -> Self {
        let saved = startup_setup(
            owner,
            owner.as_ref().map_err(|e| *e).and_then(Store::load_setup),
        );
        Self::from_setup(saved)
    }

    fn from_setup(saved: Setup) -> Self {
        Self {
            choices: Mutex::new(Choices {
                saved,
                ready: false,
                plan: None,
                transfer: None,
                updating: false,
            }),
        }
    }

    /// Incomplete profiles return to language and region before any manual installation.
    /// For an archived-only catalog don't spawn any processes, including version probes.
    pub(super) fn initialize(&self, store: &Store, runtimes: &Runtimes) {
        let Ok(mut choices) = self.choices.lock() else {
            return;
        };
        if !choices.saved.finished || !store.workspace_configured().unwrap_or(false) {
            return;
        }
        let (Ok(rows), Ok(roots)) = (store.list_projects(), store.workspace_roots()) else {
            return;
        };
        let root = store.runtime_root();
        if rows
            .iter()
            .any(|p| p.state == ProjectState::Open && p.closing.is_none())
        {
            if let Ok(plan) = Inspection::discover(&root, &roots) {
                choices.ready = plan.program.is_some();
                runtimes.configure(plan.program);
            }
        } else {
            choices.ready = Inspection::present(&root, &roots);
        }
    }

    pub(super) fn require_ready(&self) -> Reply<()> {
        let choices = self.choices.lock().map_err(|_| STALE)?;
        if !choices.saved.finished || !choices.ready || choices.transfer.is_some() {
            return Err(REQUIRED);
        }
        Ok(())
    }

    pub(super) fn opened(
        &self,
        store: &Store,
        runtimes: &Runtimes,
        startup: &zonecode::storage::recovery::Startup,
        project: &zonecode::storage::Project,
    ) -> Reply<()> {
        if project.state != ProjectState::Open || project.closing.is_some() {
            return Ok(());
        }
        self.require_ready()?;
        if !runtimes.configured() {
            let roots = store.workspace_roots().map_err(|_| STALE)?;
            let plan = Inspection::discover(&store.runtime_root(), &roots).map_err(message)?;
            if let Some(program) = plan.program {
                runtimes
                    .activate(store, startup, program)
                    .map_err(message)?;
            } else {
                self.choices.lock().map_err(|_| STALE)?.ready = false;
            }
        }
        Ok(())
    }

    pub(super) fn progress(&self) -> Progress {
        let state = self.choices.lock().unwrap_or_else(|e| e.into_inner());
        Progress {
            project_id: state.saved.project_id,
            mode: state.saved.mode,
            region: state.saved.region,
            finished: state.saved.finished && state.ready,
            repair: state.saved.finished && !state.ready,
        }
    }
}

fn message(error: Issue) -> &'static str {
    match error {
        Issue::Download => "下载失败。请检查网络后重试，已选配置已保留。",
        Issue::Integrity => "文件校验失败，未安装。请重新下载。",
        Issue::Incompatible => "组件检测失败，请重新检测或下载。",
        Issue::Unsupported => "当前平台不支持这些组件。",
        Issue::Storage => "无法安装。请检查应用目录权限和磁盘空间。",
        Issue::Stale => STALE,
    }
}

#[tauri::command]
pub fn cancel_setup_download(
    webview: Webview,
    guide: State<'_, Guide>,
    attempt: Uuid,
) -> Reply<bool> {
    authorize(&webview)?;
    Ok(guide.choices.lock().map_err(|_| STALE)?.cancel(attempt))
}

/// Only a verified tool preview and a usable provider can unlock the workspace step.
#[tauri::command]
pub async fn workspace_defaults(
    webview: Webview,
    state: State<'_, Owner>,
    guide: State<'_, Guide>,
    token: Uuid,
) -> Reply<WorkspaceDefaults> {
    let store = owner(&webview, &state)?;
    guide.choices.lock().map_err(|_| STALE)?.can_start(token)?;
    if !store
        .provider_rows()
        .map_err(|_| SAVE)?
        .iter()
        .any(|p| p.enabled && !p.models.is_empty())
    {
        return Err("请至少添加一个已启用且有模型的供应商。");
    }
    store
        .workspace_defaults()
        .map_err(|e| storage_message(e, SAVE))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeVersions {
    components: [Option<String>; 3],
    browser: Option<BrowserVersion>,
    updated: bool,
}
#[derive(Serialize)]
struct BrowserVersion {
    name: &'static str,
    version: String,
}

fn version_report(plan: &Inspection, updated: bool) -> RuntimeVersions {
    let browser = tauri::webview_version()
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|version| BrowserVersion {
            name: if cfg!(windows) {
                "WebView2"
            } else if cfg!(target_os = "macos") {
                "WebKit"
            } else {
                "WebKitGTK"
            },
            version,
        });
    RuntimeVersions {
        components: plan
            .tools
            .each_ref()
            .map(|tool| tool.ready.then(|| tool.package.version.clone())),
        browser,
        updated,
    }
}

/// Offline, read-only. Unlike onboarding inspection this cannot alter a setup token or region.
#[tauri::command]
pub async fn runtime_versions(webview: Webview, state: State<'_, Owner>) -> Reply<RuntimeVersions> {
    let store = owner(&webview, &state)?;
    let root = store.runtime_root();
    let roots = store.workspace_roots().map_err(|_| STALE)?;
    let plan = tauri::async_runtime::spawn_blocking(move || Inspection::discover(&root, &roots))
        .await
        .map_err(|_| STALE)?
        .map_err(message)?;
    authorize(&webview)?;
    Ok(version_report(&plan, false))
}

/// An explicit click authorizes a single check/install against the already selected region.
/// Never restart an existing area or grant the renderer a release URL, path or executable.
#[tauri::command]
pub async fn update_environment(
    webview: Webview,
    state: State<'_, Owner>,
    guide: State<'_, Guide>,
    runtimes: State<'_, Runtimes>,
    progress: tauri::ipc::Channel<UpdateProgress>,
) -> Reply<RuntimeVersions> {
    let store = owner(&webview, &state)?;
    let root = store.runtime_root();
    let roots = store.workspace_roots().map_err(|_| STALE)?;
    let region = {
        let mut choices = guide.choices.lock().map_err(|_| STALE)?;
        if choices.updating || choices.transfer.is_some() {
            return Err(STALE);
        }
        if !choices.saved.finished || !choices.ready {
            return Err(REQUIRED);
        }
        let region = choices
            .saved
            .region
            .ok_or("请先在「准备本地环境」中选择下载区域。")?;
        choices.plan = None;
        choices.updating = true;
        region
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        update_tools(&root, &roots, region, &|event| {
            let _ = progress.send(event);
        })
    })
    .await;
    let mut choices = guide.choices.lock().map_err(|_| STALE)?;
    choices.updating = false;
    let (plan, updated) = result.map_err(|_| STALE)?.map_err(|issue| match issue {
        Issue::Download => "组件更新失败，请检查网络后重试。",
        Issue::Stale => "下载源的版本较旧，未降级。",
        _ => message(issue),
    })?;
    let program = plan.program.clone().ok_or(REQUIRED)?;
    runtimes.configure(Some(program));
    drop(choices);
    authorize(&webview)?;
    Ok(version_report(&plan, updated))
}

/// The renderer has no path, picker or URL parameter. Inspection is offline.
#[tauri::command]
pub async fn inspect_environment(
    webview: Webview,
    state: State<'_, Owner>,
    guide: State<'_, Guide>,
    region: Region,
) -> Reply<Inspection> {
    let store = owner(&webview, &state)?;
    let roots = store.workspace_roots().map_err(|_| STALE)?;
    let root = store.runtime_root();
    let saved = {
        let mut choices = guide.choices.lock().map_err(|_| STALE)?;
        if choices.updating || choices.transfer.is_some() {
            return Err(STALE);
        }
        choices.plan = None;
        if choices.saved.region != Some(region) {
            let next = Setup {
                region: Some(region),
                ..choices.saved.clone()
            };
            choices.save(store, next)?;
        }
        choices.saved.clone()
    };
    let plan =
        tauri::async_runtime::spawn_blocking(move || Inspection::review(&root, &roots, region))
            .await
            .map_err(|_| STALE)?
            .map_err(message)?;
    authorize(&webview)?;
    let mut choices = guide.choices.lock().map_err(|_| STALE)?;
    if choices.saved != saved
        || choices.updating
        || choices.transfer.is_some()
        || choices.plan.is_some()
    {
        return Err(STALE);
    }
    if plan.program.is_none() {
        choices.ready = false;
    }
    choices.plan = Some(plan.clone());
    Ok(plan)
}

/// One click authorizes the reviewed missing set for the selected region only.
#[tauri::command]
pub async fn download_setup(
    webview: Webview,
    state: State<'_, Owner>,
    guide: State<'_, Guide>,
    token: Uuid,
    region: Region,
    attempt: Uuid,
    progress: tauri::ipc::Channel<TransferProgress>,
) -> Reply<Inspection> {
    let store = owner(&webview, &state)?;
    let root = store.runtime_root();
    let roots = store.workspace_roots().map_err(|_| STALE)?;
    let cancelled = Arc::new(AtomicBool::new(false));
    let plan = {
        let mut choices = guide.choices.lock().map_err(|_| STALE)?;
        let plan = choices.reviewed(token)?.clone();
        if plan.region != region || choices.saved.region != Some(region) || plan.program.is_some() {
            return Err(STALE);
        }
        choices.transfer = Some(Download {
            attempt,
            cancelled: cancelled.clone(),
        });
        plan
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        match plan.install_missing(
            &root,
            &roots,
            token,
            &|| cancelled.load(Ordering::Acquire),
            &|event| {
                let _ = progress.send(event);
            },
        ) {
            Err(Issue::Stale) if cancelled.load(Ordering::Acquire) => Err("SETUP_CANCELLED"),
            other => other.map_err(message),
        }
    })
    .await;
    let mut choices = guide.choices.lock().map_err(|_| STALE)?;
    if choices.transfer.take_if(|t| t.attempt == attempt).is_none() {
        return Err(STALE);
    }
    authorize(&webview)?;
    choices.reviewed(token)?;
    let next = result.map_err(|_| STALE)??;
    choices.plan = Some(next.clone());
    Ok(next)
}

/// Only Start is accepted, including from older webviews. A completed preview is not proof
/// the files are still present: verify them a second time immediately before saving.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Start,
}

#[tauri::command]
pub async fn finish_setup(
    webview: Webview,
    state: State<'_, Owner>,
    recovery: State<'_, Recovery>,
    runtimes: State<'_, Runtimes>,
    decision: Decision,
    token: Uuid,
    defaults: WorkspaceDefaults,
) -> Reply<Vec<RuntimeState>> {
    let Decision::Start = decision;
    let store = owner(&webview, &state)?;
    let guide = webview.state::<Guide>();
    guide.choices.lock().map_err(|_| STALE)?.can_start(token)?;
    let roots = store.workspace_roots().map_err(|_| STALE)?;
    let root = store.runtime_root();
    let checked = tauri::async_runtime::spawn_blocking(move || Inspection::discover(&root, &roots))
        .await
        .map_err(|_| STALE)?
        .map_err(message)?;
    authorize(&webview)?;
    let mut cache = recovery.write().map_err(|_| STALE)?;
    let startup = cache.as_mut().map_err(|_| STALE)?;
    let mut choices = guide.choices.lock().map_err(|_| STALE)?;
    choices.can_start(token)?;
    let Some(program) = checked.program else {
        choices.plan = None;
        choices.ready = false;
        return Err(STALE);
    };
    store
        .save_workspace_defaults(&defaults)
        .map_err(|e| match e {
            zonecode::storage::Error::InvalidReference => "模型不可用，请重新选择。",
            zonecode::storage::Error::StaleRevision => "供应商配置已变化，请重新加载后重试。",
            _ => storage_message(e, SAVE),
        })?;
    startup
        .inherit_defaults(store)
        .map_err(|e| storage_message(e, SAVE))?;
    let next = Setup {
        finished: true,
        cli: None,
        ..choices.saved.clone()
    };
    choices.save(store, next)?;
    let states = runtimes
        .activate(store, startup, program)
        .map_err(message)?;
    choices.ready = true;
    choices.plan = None;
    Ok(states)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zonecode::storage::{Error, Protocol, ProviderInput};
    #[test]
    fn first_launch_and_legacy_skip_require_private_tools() {
        let dir = tempfile::tempdir().unwrap();
        let owner = Store::open(&dir.path().join("data"));
        let store = owner.as_ref().unwrap();
        let fresh = Guide::from_setup(startup_setup(&owner, Ok(None)));
        fresh.initialize(store, &Runtimes::default());
        assert!(!fresh.progress().finished && !fresh.progress().repair);
        let old = Setup {
            finished: true,
            cli: Some(dir.path().join("external")),
            ..Default::default()
        };
        let saved = startup_setup(&owner, Ok(Some(old)));
        assert!(saved.cli.is_none());
        let guide = Guide::from_setup(saved);
        let runtimes = Runtimes::default();
        guide.initialize(store, &runtimes);
        assert!(!guide.progress().finished && guide.progress().repair);
        assert_eq!(guide.require_ready(), Err(REQUIRED));
        assert!(!runtimes.configured() && !store.runtime_root().exists());
        assert!(serde_json::from_str::<Decision>("\"skip\"").is_err());
        assert!(serde_json::from_str::<Decision>("\"install\"").is_err());
        let plan = Inspection::discover(&store.runtime_root(), &[]).unwrap();
        let token = plan.token;
        let mut choices = guide.choices.lock().unwrap();
        choices.plan = Some(plan);
        assert_eq!(choices.can_start(token), Err(REQUIRED));
        assert_eq!(choices.can_start(Uuid::new_v4()), Err(STALE));
        let attempt = Uuid::new_v4();
        choices.transfer = Some(Download {
            attempt,
            cancelled: Arc::new(AtomicBool::new(false)),
        });
        assert!(!choices.cancel(Uuid::new_v4()));
        assert!(choices.cancel(attempt));
        assert_eq!(choices.can_start(token), Err(STALE));
    }

    #[test]
    fn existing_data_routes_to_repair_without_replacing_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data");
        let owner = Store::open(&path);
        let store = owner.as_ref().unwrap();
        assert!(!startup_setup(&owner, Err(Error::Preferences)).finished);
        let file = path.join("models/providers.json");
        let original = std::fs::read(&file).unwrap();
        std::fs::write(&file, b"invalid").unwrap();
        assert!(startup_setup(&owner, Ok(None)).finished);
        assert_eq!(std::fs::read(&file).unwrap(), b"invalid");
        std::fs::write(&file, original).unwrap();
        store
            .add_provider(ProviderInput {
                id: Uuid::new_v4(),
                name: "Example".into(),
                protocol: Protocol::Anthropic,
                models: vec!["sample".into()],
            })
            .unwrap();
        let guide = Guide::from_setup(startup_setup(&owner, Ok(None)));
        guide.initialize(store, &Runtimes::default());
        assert!(guide.progress().repair);
        let project = dir.path().join("site");
        std::fs::create_dir(&project).unwrap();
        let row = store.register(&project).unwrap();
        let resumed = Setup {
            project_id: Some(row.project_id),
            mode: Some(Usage::Import),
            ..Default::default()
        };
        assert_eq!(startup_setup(&owner, Ok(Some(resumed.clone()))), resumed);
        let guide = Guide::from_setup(startup_setup(&owner, Ok(None)));
        let runtimes = Runtimes::default();
        guide.initialize(store, &runtimes);
        assert!(guide.progress().repair && !runtimes.configured());
    }
}
