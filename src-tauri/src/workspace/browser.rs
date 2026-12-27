//! The panel of the built-in browser. The pages run in their own process and never reach a command.
use super::{Owner, Reply, authorize, onboarding::Guide, owner};
use serde::Serialize;
use serde_json::Value;
use std::{path::Path, sync::Mutex};
use tauri::{Manager, State, Webview, ipc::Channel};
use uuid::Uuid;
use zonecode::{
    browser_tool::Action,
    runtime::Runtimes,
    storage::{Area, ProjectState},
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    project_id: Uuid,
    chat_area: Area,
}

/// The page that follows. A reloaded page replaces its predecessor.
type Page = Mutex<Option<Channel<Opened>>>;

pub(super) fn install(app: &tauri::App, guide: &Guide, owner: &Owner) {
    app.manage(Page::default());
    let browsers = app.state::<Runtimes>().browsers();
    if let Ok(store) = owner {
        // Without a folder of the system, starting the browser still works and only saving fails.
        let folder = app.path().download_dir().unwrap_or_default();
        browsers.connect(store.clone(), guide.core(), folder);
    }
    let handle = app.handle().clone();
    browsers.on_open(move |project_id, chat_area| {
        let page = handle.state::<Page>();
        let page = page.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(channel) = page.as_ref() {
            let _ = channel.send(Opened {
                project_id,
                chat_area,
            });
        }
    });
}

/// Tells the main page when the model opens a page in the browser.
#[tauri::command]
pub fn watch_browser(
    webview: Webview,
    page: State<'_, Page>,
    channel: Channel<Opened>,
) -> Reply<()> {
    authorize(&webview)?;
    *page.lock().unwrap_or_else(|e| e.into_inner()) = Some(channel);
    Ok(())
}

#[tauri::command]
pub async fn browser_action(
    webview: Webview,
    state: State<'_, Owner>,
    guide: State<'_, Guide>,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    chat_area: Area,
    action: Action,
) -> Result<Value, String> {
    let store = owner(&webview, &state)?.clone();
    if matches!(action, Action::Open { .. }) {
        guide.require_ready().map_err(|_| "environment")?;
        let projects = store.list_projects().map_err(|_| "closed")?;
        if !projects.iter().any(|p| {
            p.project_id == project_id && p.state == ProjectState::Open && p.closing.is_none()
        }) {
            return Err("closed".into());
        }
    }
    let browsers = runtimes.browsers();
    // The first start checks files, which must not hold up the other commands.
    tauri::async_runtime::spawn(async move { browsers.act(project_id, chat_area, action).await })
        .await
        .map_err(|_| "stopped")?
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Wanted {
    File,
    Files,
    Folder,
}

/// The user picks what the page gets. The main page never names a path.
#[tauri::command]
pub async fn browser_choose_files(
    webview: Webview,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    chat_area: Area,
    chooser: String,
    kind: Wanted,
) -> Result<bool, String> {
    authorize(&webview)?;
    let browsers = runtimes.browsers();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let picked = {
        let dialog = rfd::AsyncFileDialog::new().set_parent(&webview.window());
        match kind {
            Wanted::File => dialog.pick_file().await.map(|file| vec![file]),
            Wanted::Files => dialog.pick_files().await,
            Wanted::Folder => dialog.pick_folder().await.map(|file| vec![file]),
        }
        .map(|files| files.iter().map(|file| file.path().to_owned()).collect())
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let picked = {
        let _ = kind;
        None::<Vec<std::path::PathBuf>>
    };
    let paths: Vec<_> = picked.unwrap_or_default();
    if paths.is_empty() {
        let dismiss = Action::Dismiss { chooser };
        browsers.act(project_id, chat_area, dismiss).await?;
        return Ok(false);
    }
    browsers
        .attach(project_id, chat_area, &chooser, &paths)
        .await?;
    Ok(true)
}

/// Shows a download in the file manager. It is not opened.
#[tauri::command]
pub async fn browser_show_download(
    webview: Webview,
    runtimes: State<'_, Runtimes>,
    project_id: Uuid,
    chat_area: Area,
    download: String,
) -> Result<(), String> {
    authorize(&webview)?;
    let browsers = runtimes.browsers();
    let path = browsers.saved(project_id, chat_area, &download).await?;
    if select(&path) {
        Ok(())
    } else {
        Err("folder".into())
    }
}

#[cfg(target_os = "macos")]
pub(super) fn select(path: &Path) -> bool {
    std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()
        .is_ok_and(|v| v.success())
}

/// Explorer reads its own command line and reports failure even when it has succeeded. A name of a file on Windows
/// contains no quotation mark.
#[cfg(windows)]
pub(super) fn select(path: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    let Some(root) = std::env::var_os("SystemRoot") else {
        return false;
    };
    // Explorer does not understand the long form that a canonical path has.
    let path = path.display().to_string();
    let path = match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned(),
    };
    std::process::Command::new(Path::new(&root).join("explorer.exe"))
        .raw_arg(format!("/select,\"{path}\""))
        .spawn()
        .is_ok()
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(super) fn select(_: &Path) -> bool {
    false
}
