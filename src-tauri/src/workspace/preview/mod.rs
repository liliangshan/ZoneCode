//! A single native project surface in the main window. The page is not a Tauri command client.
#[cfg(feature = "lifecycle-probe")]
#[path = "../../../../tests/preview-probe/project.rs"]
pub(super) mod project;
mod snapshot;
use super::{Owner, owner};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{Mutex, mpsc},
    time::Duration,
};
use tauri::{
    AppHandle, Builder, LogicalPosition, LogicalSize, Manager, Rect, State, Webview,
    WebviewBuilder, WebviewUrl, Wry,
    http::{Request, Response},
    webview::{NewWindowResponse, PermissionResponse},
};
use url::Url;
use uuid::Uuid;
use zonecode::storage::Store;

const OBSERVE: &str = include_str!("observe.js");
const CSP: &str = "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; media-src 'none'; connect-src 'none'; frame-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
#[cfg(windows)]
const ORIGIN: &str = "http://zcsite.localhost/";
#[cfg(not(windows))]
const ORIGIN: &str = "zcsite://localhost/";

use zonecode::preview::{Issue, launch_entry};
type Result<T> = std::result::Result<T, Issue>;

/// A client mount token is scoped by the authorized project. The native WebView label is independent.
#[derive(Copy, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    project_id: Uuid,
    session_id: Uuid,
}

/// Geometry in logical host coordinates, measured from the actual right-hand surface.
#[derive(Copy, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bounds {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}
impl Bounds {
    /// A stale or zero-size DOM slot may not put a floating site over the title bar or outside the window.
    fn checked(self, window: &tauri::Window) -> Result<Rect> {
        let size = window
            .inner_size()?
            .to_logical::<u32>(window.scale_factor()?);
        if self.y < 48
            || self.width < 100
            || self.height < 64
            || self.width > 4096
            || self.height > 4096
            || self.x.saturating_add(self.width) > size.width + 1
            || self.y.saturating_add(self.height) > size.height + 1
        {
            return Err(Issue::Hidden);
        }
        Ok(Rect {
            position: LogicalPosition::new(self.x as f64, self.y as f64).into(),
            size: LogicalSize::new(self.width as f64, self.height as f64).into(),
        })
    }
}

/// No arbitrary JavaScript, protocol, selector, data directory or native handle is accepted from IPC.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Action {
    Open { path: String, bounds: Bounds },
    Layout { bounds: Bounds },
    Hide {},
    Close {},
    Navigate { path: String },
    Reload {},
    Back {},
    Forward {},
    Read {},
    Capture {},
    Click { page: String, target: String },
}

/// Keep the profile alive at least as long as the native controller. The URL handler only sees this binding.
struct Session {
    scope: Scope,
    label: String,
    visible: bool,
    _profile: tempfile::TempDir,
}
/// Filesystem callbacks never acquire the command lock: creating a child may load resources synchronously.
#[derive(Default)]
pub struct Preview {
    operations: Mutex<()>,
    session: Mutex<Option<Session>>,
}

/// Decode once, reject scheme changes and encoded separators, and map only directory indexes to HTML.
fn resource(path: &str) -> Result<String> {
    let path = path.strip_prefix('/').unwrap_or(path);
    if path.len() > 2048 || path.contains(['?', '#', ':', '\\']) || path.starts_with('/') {
        return Err(Issue::Address);
    }
    let mut segments = Vec::new();
    for name in path.trim_end_matches('/').split('/') {
        if name.is_empty() && path.is_empty() {
            break;
        }
        let name = percent_decode_str(name)
            .decode_utf8()
            .map_err(|_| Issue::Address)?;
        if name.is_empty()
            || name.starts_with('.')
            || name.contains(['/', '\\', ':', '%', '?', '#'])
            || name.chars().any(char::is_control)
        {
            return Err(Issue::Address);
        }
        segments.push(name.into_owned());
    }
    if path.is_empty() || path.ends_with('/') {
        segments.push("index.html".to_owned());
    }
    Ok(segments.join("/"))
}

/// Top-level navigation stays in the project's own static documents, never in the app origin.
fn local(url: &Url) -> bool {
    let origin = url.as_str().starts_with(ORIGIN);
    origin && url.query().is_none() && resource(url.path()).is_ok_and(|name| html(&name))
}
/// Distinguish navigable pages from assets even when the file is missing.
fn html(name: &str) -> bool {
    matches!(
        name.rsplit_once('.')
            .map(|p| p.1.to_ascii_lowercase())
            .as_deref(),
        Some("html" | "htm")
    )
}

/// Resolve only from the registered open project. A missing page cannot silently show another project's site.
fn address(store: &Store, id: Uuid, path: &str) -> Result<Url> {
    let file = resource(path)?;
    if !html(&file) {
        return Err(Issue::Address);
    }
    store
        .preview_asset(id, &file)
        .map_err(|_| Issue::Unavailable)?;
    let mut url = Url::parse(ORIGIN).map_err(|_| Issue::Address)?;
    url.set_path(&file);
    Ok(url)
}

/// Bind the protocol to its originating child and project. No file://, dev server or localhost listener.
fn serve(app: &AppHandle, label: &str, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
    let binding = app.state::<Preview>();
    let project = binding.session.lock().ok().and_then(|session| {
        session
            .as_ref()
            .filter(|v| v.label == label)
            .map(|v| v.scope.project_id)
    });
    let content = (|| {
        let uri = request.uri();
        if request.method() != "GET"
            || uri.host()? != "localhost"
            || uri.scheme_str()? != "zcsite"
            || uri.query().is_some()
        {
            return None;
        }
        let file = resource(uri.path()).ok()?;
        let owner = app.state::<Owner>();
        owner.as_ref().ok()?.preview_asset(project?, &file).ok()
    })();
    let (status, mime, body) = match content {
        Some((mime, bytes)) => (200, mime, bytes),
        None => (
            404,
            "text/plain; charset=utf-8",
            b"404 - Preview resource unavailable".to_vec(),
        ),
    };
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", CSP)
        .header("Cache-Control", "no-store")
        .header("Referrer-Policy", "no-referrer")
        .body(body)
        .expect("constant response headers")
}

/// Register just the read-only asset scheme; no dynamic HTTP port or bridge is exposed to the site.
pub fn configure(builder: Builder<Wry>) -> Builder<Wry> {
    #[cfg(feature = "lifecycle-probe")]
    let builder = builder.on_page_load(|view, event| {
        if view.label() == "main" && event.event() == tauri::webview::PageLoadEvent::Finished {
            project::MAIN_LOADED.store(true, std::sync::atomic::Ordering::Release);
        }
    });
    builder
        .manage(Preview::default())
        .register_asynchronous_uri_scheme_protocol("zcsite", |ctx, request, reply| {
            let app = ctx.app_handle().clone();
            let label = ctx.webview_label().to_owned();
            tauri::async_runtime::spawn_blocking(move || {
                reply.respond(serve(&app, &label, request))
            });
        })
}

/// Construct an isolated project child on the existing main window. No inherited browser profile.
fn open(main: &Webview, scope: Scope, url: Url, bounds: Bounds, preview: &Preview) -> Result<()> {
    let window = main.window();
    let rect = bounds.checked(&window)?;
    let label = format!("site-{}", Uuid::new_v4());
    let profile = tempfile::Builder::new()
        .prefix("zonecode-web-")
        .tempdir()
        .map_err(|_| Issue::Unavailable)?;
    let (loaded, ready) = mpsc::sync_channel(1);
    let builder = WebviewBuilder::new(&label, WebviewUrl::CustomProtocol(url))
        .on_page_load(move |_, event| {
            // Wry may discard callbacks for evaluations queued before the first real navigation.
            if event.event() == tauri::webview::PageLoadEvent::Finished && local(event.url()) {
                let _ = loaded.try_send(());
            }
        })
        .data_directory(profile.path().into())
        .incognito(true)
        .devtools(false)
        // Opening a file leaves the keyboard where it is.
        .focused(false)
        .on_navigation(local)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, _| false)
        .on_permission_request(|_, _| PermissionResponse::Deny)
        .initialization_script(OBSERVE);
    let prior = preview.session.lock().map_err(|_| Issue::Stale)?.take();
    if let Some(prior) = prior
        && let Some(site) = main.get_webview(&prior.label)
    {
        site.hide()?;
        site.close()?;
    }
    *preview.session.lock().map_err(|_| Issue::Stale)? = Some(Session {
        scope,
        label,
        visible: true,
        _profile: profile,
    });
    let site = match window.add_child(builder, rect.position, rect.size) {
        Ok(site) => site,
        Err(_) => {
            preview.session.lock().map_err(|_| Issue::Stale)?.take();
            return Err(Issue::Unavailable);
        }
    };
    // Wait off the UI thread. Do not leave a blank, unowned surface covering the shell on failure.
    if ready.recv_timeout(Duration::from_secs(8)).is_err() {
        let _ = site.hide();
        let _ = site.close();
        preview.session.lock().map_err(|_| Issue::Stale)?.take();
        return Err(Issue::Loading);
    }
    Ok(())
}

/// Read or click via the original visible document. Never retry a click after navigation or timeout.
fn inspect(site: &Webview, click: Option<(&str, &str)>) -> Result<Value> {
    if !local(&site.url()?) || !site.window().is_visible()? || site.window().is_minimized()? {
        return Err(Issue::Hidden);
    }
    let args = if let Some((page, target)) = click {
        if page.len() != 32
            || target.len() != 24
            || !page
                .bytes()
                .chain(target.bytes())
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(Issue::Stale);
        }
        json!({"page":page,"target":target})
    } else {
        Value::Null
    };
    let (tx, rx) = mpsc::channel();
    site.eval_with_callback(
        format!("window.__zonePreview?.({args}) ?? null"),
        move |reply| {
            let _ = tx.send(reply);
        },
    )?;
    let raw = rx
        .recv_timeout(Duration::from_secs(4))
        .map_err(|_| Issue::Loading)?;
    if raw.len() > 256 * 1024 {
        return Err(Issue::Unavailable);
    }
    let result: Value = serde_json::from_str(&raw).map_err(|_| Issue::Loading)?;
    if let Some((page, _)) = click {
        if result["clicked"] != true || result["page"] != page {
            return Err(Issue::Stale);
        }
    } else if !result["page"].is_string()
        || !result["text"].is_string()
        || !result["controls"].is_array()
        || !result["errors"].is_array()
    {
        return Err(Issue::Loading);
    }
    Ok(result)
}

impl Preview {
    /// Serialize lifecycle and action ownership off the UI thread. Cleanup remains possible after retirement.
    fn execute(
        &self,
        main: &Webview,
        store: &Store,
        scope: Scope,
        action: Action,
    ) -> Result<Value> {
        let _guard = self.operations.lock().map_err(|_| Issue::Stale)?;
        if let Action::Open { path, bounds } = action {
            let url = address(store, scope.project_id, &path)?;
            launch_entry(store, scope.project_id, &resource(&path)?, || {
                open(main, scope, url, bounds, self)
            })?;
            return Ok(Value::Null);
        }
        let (label, visible) = {
            let current = self.session.lock().map_err(|_| Issue::Stale)?;
            let entry = current
                .as_ref()
                .filter(|e| e.scope == scope)
                .ok_or(Issue::Stale)?;
            (entry.label.clone(), entry.visible)
        };
        let site = main.get_webview(&label).ok_or(Issue::Stale)?;
        if site.window().label() != "main" {
            return Err(Issue::Stale);
        }
        if matches!(action, Action::Close {} | Action::Hide {}) {
            site.hide()?;
            if matches!(action, Action::Close {}) {
                site.close()?;
                self.session.lock().map_err(|_| Issue::Stale)?.take();
            } else if let Some(session) = self.session.lock().map_err(|_| Issue::Stale)?.as_mut() {
                session.visible = false;
            }
            return Ok(Value::Null);
        }
        store
            .preview_ready(scope.project_id)
            .map_err(|_| Issue::Unavailable)?;
        if let Action::Layout { bounds } = action {
            site.set_bounds(bounds.checked(&site.window())?)?;
            if !visible {
                site.show()?;
            }
            if let Some(session) = self.session.lock().map_err(|_| Issue::Stale)?.as_mut() {
                session.visible = true;
            }
            return Ok(Value::Null);
        }
        if !visible {
            return Err(Issue::Hidden);
        }
        match action {
            Action::Navigate { path } => site.navigate(address(store, scope.project_id, &path)?)?,
            Action::Back {} => site.eval("history.back()")?,
            Action::Forward {} => site.eval("history.forward()")?,
            Action::Reload {} => site.reload()?,
            Action::Read {} => return inspect(&site, None),
            Action::Click { page, target } => return inspect(&site, Some((&page, &target))),
            Action::Capture {} => {
                let before = inspect(&site, None)?;
                let image = snapshot::capture(&site)?;
                let after = inspect(&site, None)?;
                if before["page"] != after["page"] || before["width"] != after["width"] {
                    return Err(Issue::Stale);
                }
                return Ok(json!({"page":after["page"],"image":image}));
            }
            _ => return Err(Issue::Stale),
        }
        Ok(Value::Null)
    }
}

/// Only the local main document may operate the project preview. Never wait on the GUI event loop.
#[tauri::command]
pub async fn preview_action(
    webview: Webview,
    state: State<'_, Owner>,
    scope: Scope,
    action: Action,
) -> Result<Value> {
    let store = owner(&webview, &state)
        .map_err(|_| Issue::Unavailable)?
        .clone();
    tauri::async_runtime::spawn_blocking(move || {
        webview
            .state::<Preview>()
            .execute(&webview, &store, scope, action)
    })
    .await
    .map_err(|_| Issue::Unavailable)?
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Native routing cannot escape the registered project, invoke the app protocol, or read config files.
    #[test]
    fn static_origin_and_scope() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("data")).unwrap();
        let dir = root.path().join("site");
        std::fs::create_dir(&dir).unwrap();
        let id = store.register(&dir).unwrap().project_id;
        std::fs::write(dir.join("index.html"), "<p>safe</p>").unwrap();
        std::fs::write(dir.join("样例 1.html"), "other").unwrap();
        std::fs::write(dir.join("private.json"), "{}").unwrap();
        for path in ["/", "index.html", "样例 1.html"] {
            let url = address(&store, id, path).unwrap();
            assert!(local(&url));
            assert!(
                store
                    .preview_asset(id, &resource(url.path()).unwrap())
                    .is_ok()
            );
        }
        for path in [
            "../index.html",
            "//site",
            "/%2e%2e/private.html",
            "%2Fetc",
            "a%5cb",
            ".git/config",
            "file:///index.html",
            "private.json",
            "missing.html",
            "https://example.org/",
        ] {
            assert!(address(&store, id, path).is_err());
        }
        for url in [
            "tauri://localhost/",
            "http://tauri.localhost/",
            "https://example.org/",
            "javascript:void(0)",
            "file:///tmp/index.html",
            "zcsite://localhost.invalid/",
        ] {
            assert!(!local(&Url::parse(url).unwrap()));
        }
        assert!(store.preview_asset(id, "private.json").is_err());
        assert!(address(&store, Uuid::new_v4(), "index.html").is_err());
        assert!(
            serde_json::from_value::<Action>(json!({"kind":"read","script":"not allowed"}))
                .is_err()
        );
    }
}
