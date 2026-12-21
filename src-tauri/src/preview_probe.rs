//! M0.5 only: two native sibling WebViews. No arbitrary URLs, scripts or filesystem commands.
use serde_json::Value;
use std::{sync::mpsc, time::Duration};
use tauri::{
    AppHandle, Builder, LogicalPosition, LogicalSize, Manager, Rect, Webview, WebviewBuilder,
    WebviewUrl, WindowBuilder, Wry, webview::NewWindowResponse,
};

const WIDTH: u32 = 1100;
const HEIGHT: u32 = 640;
const WIDE: u32 = 760;
const NARROW: u32 = 360;
const OBSERVER: &str = include_str!("../../tests/preview-probe/observe.js");
const READ: &str = include_str!("../../tests/preview-probe/read.js");

/// Only the two packaged fixture documents may be navigated to by their respective views.
fn fixture(label: &str, page: &'static str) -> WebviewBuilder<Wry> {
    WebviewBuilder::new(label, WebviewUrl::App(page.into()))
        .on_navigation(move |url| {
            matches!(
                (url.scheme(), url.host_str()),
                ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
            ) && (url.path() == format!("/{page}") || (page == "index.html" && url.path() == "/"))
        })
        .on_new_window(|_, _| NewWindowResponse::Deny)
}

/// Create the two visible child views in the same native window.
fn create_probe(app: &AppHandle) -> tauri::Result<()> {
    let window = WindowBuilder::new(app, "preview-window")
        .title("ZoneCode · Same-page preview")
        .inner_size(WIDTH.into(), HEIGHT.into())
        .resizable(false)
        .center()
        .build()?;
    // Wry queues early scripts without their callbacks. Wait for both native page loads.
    let (loaded, ready) = mpsc::channel();
    let site_loaded = loaded.clone();
    window.add_child(
        fixture("site", "preview.html")
            .on_page_load(move |_, event| {
                if event.event() == tauri::webview::PageLoadEvent::Finished {
                    let _ = site_loaded.send("site");
                }
            })
            .incognito(true)
            .initialization_script(OBSERVER),
        LogicalPosition::new(WIDTH - WIDE, 0),
        LogicalSize::new(WIDE, HEIGHT),
    )?;
    window.add_child(
        fixture("panel", "index.html").on_page_load(move |_, event| {
            if event.event() == tauri::webview::PageLoadEvent::Finished {
                let _ = loaded.send("panel");
            }
        }),
        LogicalPosition::new(0, 0),
        LogicalSize::new(WIDTH - WIDE, HEIGHT),
    )?;
    window.show()?;
    window.set_focus()?;
    if std::env::args().any(|arg| arg == "--verify-page") {
        let handle = app.clone();
        std::thread::spawn(move || {
            let code = match driver::verify(&handle, ready) {
                Ok(()) => 0,
                Err(reason) => {
                    eprintln!("Preview verification failed: {reason}");
                    1
                }
            };
            handle.exit(code);
        });
    }
    Ok(())
}

#[path = "../../tests/preview-probe/driver.rs"]
mod driver;

/// Resize the live children without reloading, replacing or hiding the preview.
fn resize(panel: &Webview, site: &Webview, width: u32) -> tauri::Result<()> {
    for (view, x, w) in [(site, WIDTH - width, width), (panel, 0, WIDTH - width)] {
        view.set_bounds(Rect {
            position: LogicalPosition::new(x, 0).into(),
            size: LogicalSize::new(w, HEIGHT).into(),
        })?;
    }
    Ok(())
}

/// Read the visible site's DOM and captured console messages, optionally clicking its menu first.
/// Waiting runs on a worker, never on the native event loop that services the callback.
fn inspect(site: Webview, open: bool) -> Result<Value, String> {
    let script = if open {
        format!("({READ})(true)")
    } else {
        format!("({READ})(false)")
    };
    let (tx, rx) = mpsc::channel();
    site.eval_with_callback(script, move |reply| {
        let _ = tx.send(reply);
    })
    .map_err(|e| e.to_string())?;
    let reply = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| format!("Preview did not respond: {e}"))?;
    let state: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    if state["page"].as_str().is_none() || state["visible"] != true {
        return Err("The visible preview is not ready".into());
    }
    Ok(state)
}

/// Accept a fixed set of operations only from the fixture's control panel, not the site.
#[tauri::command]
async fn preview_step(webview: Webview, action: String) -> Result<Value, String> {
    if webview.label() != "panel" || webview.window().label() != "preview-window" {
        return Err("Not the preview control panel".into());
    }
    let site = webview.get_webview("site").ok_or("Preview is missing")?;
    match action.as_str() {
        "desktop" | "mobile" => {
            let width = if action == "desktop" { WIDE } else { NARROW };
            resize(&webview, &site, width).map_err(|e| e.to_string())?;
            Ok(Value::from(width))
        }
        "read" | "open" => {
            tauri::async_runtime::spawn_blocking(move || inspect(site, action == "open"))
                .await
                .map_err(|e| e.to_string())?
        }
        _ => Err("Unknown preview operation".into()),
    }
}

/// Configure only the opt-in test build. A mismatched bundle must not open another window.
pub fn configure(builder: Builder<Wry>) -> Builder<Wry> {
    builder
        .invoke_handler(tauri::generate_handler![preview_step])
        .setup(|app| {
            if app.config().identifier != "dev.zonecode.previewprobe" {
                return Err("Use the dedicated preview probe configuration".into());
            }
            // AppKit must see the first visible window while application setup is on the main thread.
            #[cfg(target_os = "macos")]
            create_probe(app.handle())?;
            // WebView2 must not block its own event loop while creating child views.
            #[cfg(not(target_os = "macos"))]
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    if let Err(error) = create_probe(&handle) {
                        eprintln!("Could not create visible preview: {error}");
                        handle.exit(1);
                    }
                });
            }
            Ok(())
        })
}
