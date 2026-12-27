//! Main-window only. No IPC command accepts an absolute root, arbitrary file writes, or snapshots supplied by JS.
use super::{Owner, owner};
use tauri::{Builder, Manager, State, Webview, Wry, http::Response};
use uuid::Uuid;
use zonecode::{
    media,
    storage::{
        Store,
        files::{Detail, Dropped, Entry, Issue, Result, Summary},
    },
};

/// Reject foreign webviews before switching to a blocking thread, including when a preview is open.
async fn access<T: Send + 'static>(
    webview: Webview,
    state: State<'_, Owner>,
    read: impl FnOnce(Store) -> Result<T> + Send + 'static,
) -> Result<T> {
    let store = owner(&webview, &state)
        .map_err(|_| Issue::Unavailable)?
        .clone();
    tauri::async_runtime::spawn_blocking(move || read(store))
        .await
        .map_err(|_| Issue::Unavailable)?
}

/// Ask for a single directory only when the user expands it.
#[tauri::command]
pub async fn list_files(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    path: String,
) -> Result<Vec<Entry>> {
    access(webview, state, move |store| {
        store.list_files(project_id, &path)
    })
    .await
}

/// Read an ordinary text file under the registered root without evaluating its contents.
#[tauri::command]
pub async fn read_file(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    path: String,
) -> Result<String> {
    access(webview, state, move |store| {
        store.read_file(project_id, &path)
    })
    .await
}

/// Serve pictures, videos and PDF files to the main view only. A page preview never gets them this way.
pub fn configure(builder: Builder<Wry>) -> Builder<Wry> {
    builder.register_asynchronous_uri_scheme_protocol(media::SCHEME, |ctx, request, reply| {
        let app = ctx.app_handle().clone();
        let main = ctx.webview_label() == "main";
        tauri::async_runtime::spawn_blocking(move || {
            let owner = app.state::<Owner>();
            let response = match owner.as_ref() {
                Ok(store) if main => media::respond(store, &request),
                _ => Response::builder()
                    .status(404)
                    .body(Vec::new())
                    .expect("constant response"),
            };
            reply.respond(response);
        });
    })
}

/// Identifies the current content of a picture, video or PDF file, which the page then loads by address.
#[tauri::command]
pub async fn media_version(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    path: String,
) -> Result<String> {
    access(webview, state, move |store| {
        store.media_version(project_id, &path)
    })
    .await
}

/// Select a listed file or folder in Finder or Explorer. It is not opened.
#[tauri::command]
pub async fn reveal_file(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    path: String,
) -> Result<()> {
    access(webview, state, move |store| {
        let path = store.locate(project_id, &path)?;
        if super::browser::select(&path) {
            Ok(())
        } else {
            Err(Issue::Unavailable)
        }
    })
    .await
}

/// Whether `.gitignore` covers `.LLSOAI`. It is only written after the user chose to add the rule.
#[tauri::command]
pub async fn ignore_private(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    add: bool,
) -> Result<bool> {
    access(webview, state, move |store| {
        store.ignore_private(project_id, add)
    })
    .await
}

/// The latest drop that the page announced. WebView2 reports paths by event, not on request.
#[cfg(windows)]
#[derive(Default)]
struct Drops(std::sync::Mutex<Option<(String, Vec<std::path::PathBuf>)>>);

/// Without this the chat attaches dropped files as before, so a failure does not stop the start.
#[cfg(windows)]
pub fn install(app: &tauri::App) {
    app.manage(Drops::default());
    let handle = app.handle().clone();
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.with_webview(move |native| {
            // SAFETY: with_webview runs on the thread that owns the controller.
            if let Ok(site) = unsafe { native.controller().CoreWebView2() } {
                let _ = zonecode::drops::listen(&site, move |id, paths| {
                    if let Ok(mut latest) = handle.state::<Drops>().0.lock() {
                        *latest = Some((id, paths));
                    }
                });
            }
        });
    }
}

/// Ask the system for the files of the drop that has just happened.
#[cfg(target_os = "macos")]
fn latest(webview: &Webview, _: Uuid) -> Option<Vec<std::path::PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    webview
        .run_on_main_thread(move || {
            let _ = tx.send(zonecode::drops::read());
        })
        .ok()?;
    rx.recv_timeout(std::time::Duration::from_secs(2)).ok()
}

/// The event and this command arrive separately; allow the event a moment.
#[cfg(windows)]
fn latest(webview: &Webview, id: Uuid) -> Option<Vec<std::path::PathBuf>> {
    let id = id.to_string();
    for _ in 0..40 {
        if let Some((_, paths)) = webview
            .state::<Drops>()
            .0
            .lock()
            .ok()?
            .take_if(|(found, _)| *found == id)
        {
            return Some(paths);
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
fn latest(_: &Webview, _: Uuid) -> Option<Vec<std::path::PathBuf>> {
    None
}

/// Paths of the files dropped into the chat from Finder or Explorer. Their content is not read.
#[tauri::command]
pub async fn dropped_files(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    drop_id: Uuid,
) -> Result<Vec<Dropped>> {
    let source = webview.clone();
    access(webview, state, move |store| {
        let files = latest(&source, drop_id).ok_or(Issue::Unavailable)?;
        store.dropped(project_id, files)
    })
    .await
}

/// List only retained records belonging to this open project.
#[tauri::command]
pub async fn file_changes(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
) -> Result<Vec<Summary>> {
    access(webview, state, move |store| store.file_changes(project_id)).await
}

/// Fetch the two captured versions and current eligibility; the renderer receives no write token.
#[tauri::command]
pub async fn file_change(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    change_id: Uuid,
) -> Result<Detail> {
    access(webview, state, move |store| {
        store.file_change(project_id, change_id)
    })
    .await
}

/// A single explicit reversal, guarded by the live record and a fresh file comparison.
#[tauri::command]
pub async fn undo_change(
    webview: Webview,
    state: State<'_, Owner>,
    project_id: Uuid,
    change_id: Uuid,
) -> Result<()> {
    access(webview, state, move |store| {
        store.undo_change(project_id, change_id)
    })
    .await
}
