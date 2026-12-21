//! Capture only the existing child, never the desktop, another browser or a reconstructed document.
use super::{Issue, Result};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{sync::mpsc, time::Duration};
use tauri::Webview;

/// Consume a bounded PNG on a worker. Keep UI callbacks non-blocking and report timeout as failure.
pub(super) fn capture(site: &Webview) -> Result<String> {
    let (tx, rx) = mpsc::channel();
    site.with_webview(move |native| request(native, tx))
        .map_err(|_| Issue::Capture)?;
    let bytes = rx
        .recv_timeout(Duration::from_secs(8))
        .ok()
        .flatten()
        .ok_or(Issue::Capture)?;
    if bytes.len() > 12 * 1024 * 1024 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(Issue::Capture);
    }
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}

/// Use WKWebView's viewport snapshot on AppKit's thread. The block copies the PNG before returning.
#[cfg(target_os = "macos")]
fn request(native: tauri::webview::PlatformWebview, tx: mpsc::Sender<Option<Vec<u8>>>) {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError};
    use objc2_web_kit::WKWebView;
    let completed = block2::RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        // SAFETY: WebKit owns the optional image until this completion block returns. No pointer escapes.
        let png = unsafe { image.as_ref() }
            .filter(|_| error.is_null())
            .and_then(|image| {
                let tiff = image.TIFFRepresentation()?;
                let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
                // SAFETY: the empty property dictionary has no entries of an incompatible type.
                let data = unsafe {
                    bitmap.representationUsingType_properties(
                        NSBitmapImageFileType::PNG,
                        &NSDictionary::new(),
                    )
                }?;
                Some(data.to_vec())
            });
        let _ = tx.send(png);
    });
    // SAFETY: with_webview provides the live WKWebView on its UI thread and WebKit retains the block.
    unsafe {
        if let Some(site) = native.inner().cast::<WKWebView>().as_ref() {
            site.takeSnapshotWithConfiguration_completionHandler(None, &completed);
        }
    }
}

/// Request one fixed viewport operation on this controller. No debugger port or user-selected method.
#[cfg(windows)]
fn request(native: tauri::webview::PlatformWebview, tx: mpsc::Sender<Option<Vec<u8>>>) {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows::core::w;
    let failure = tx.clone();
    let handler =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, reply| {
            let png = status.ok().and_then(|_| {
                if reply.len() > 17 * 1024 * 1024 {
                    return None;
                }
                let response: serde_json::Value = serde_json::from_str(&reply).ok()?;
                STANDARD.decode(response["data"].as_str()?).ok()
            });
            let _ = tx.send(png);
            Ok(())
        }));
    // SAFETY: COM access is confined to the controller's original UI thread, with constant PCWSTRs.
    let submitted = unsafe {
        native.controller().CoreWebView2().and_then(|site| {
            site.CallDevToolsProtocolMethod(
                w!("Page.captureScreenshot"),
                w!(r#"{"format":"png","captureBeyondViewport":false}"#),
                &handler,
            )
        })
    };
    if submitted.is_err() {
        let _ = failure.send(None);
    }
}
