//! Test-only driver. Each checkpoint waits for a screenshot of the actual foreground window.
use super::{HEIGHT, NARROW, WIDE, inspect};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, Webview};

/// Evaluate only the compiled fixture actions in the indicated visible child.
fn evaluate(view: &Webview, script: &str) -> Result<Value, String> {
    let (tx, rx) = mpsc::channel();
    view.eval_with_callback(script, move |value| {
        let _ = tx.send(value);
    })
    .map_err(|e| e.to_string())?;
    let reply = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&reply).map_err(|e| format!("{} returned invalid JSON: {e}", view.label()))
}

/// Wait for an actual DOM observation, never infer success from an IPC send.
fn until(view: &Webview, script: &str, expected: &Value) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let value = evaluate(view, script)?;
        if value == *expected {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "{}: expected {expected}, observed {value}",
                view.label()
            ));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Print an observation and hold the exact page state until the external driver saves it.
fn checkpoint(
    name: &str,
    state: &Value,
    acknowledgements: &mpsc::Receiver<String>,
) -> Result<(), String> {
    println!("ZC_PREVIEW {}", json!({"step": name, "state": state}));
    io::stdout().flush().map_err(|e| e.to_string())?;
    if acknowledgements
        .recv_timeout(Duration::from_secs(20))
        .as_deref()
        != Ok(name)
    {
        return Err(format!("No window capture confirmation for {name}"));
    }
    Ok(())
}

/// Run the full handoff on a single site WebView, in a visible two-child window.
pub(super) fn verify(app: &AppHandle, ready: mpsc::Receiver<&'static str>) -> Result<(), String> {
    // WKWebView can queue scripts before navigation completes without retaining their callbacks.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut missing = vec!["panel", "site"];
    while !missing.is_empty() {
        let loaded = ready
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|e| format!("Waiting for native page load {missing:?}: {e}"))?;
        missing.retain(|label| *label != loaded);
    }
    let site = app.get_webview("site").ok_or("Missing site")?;
    let panel = app.get_webview("panel").ok_or("Missing panel")?;
    let window = site.window();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    until(
        &panel,
        "document.readyState==='complete' && typeof run==='function'",
        &json!(true),
    )?;
    until(
        &site,
        "[document.readyState, !!document.getElementById('note'), document.visibilityState, innerWidth, location.pathname]",
        &json!(["complete", true, "visible", WIDE, "/preview.html"]),
    )?;
    // The simulated user's actions are on the site; the assistant operates only through the panel.
    let marker = evaluate(
        &site,
        r#"(() => {
      const note = document.getElementById('note');
      const text = 'zc-' + crypto.getRandomValues(new Uint32Array(2)).join('-');
      note.focus(); note.value = text;
      note.dispatchEvent(new Event('input', {bubbles:true}));
      return text;
    })()"#,
    )?;
    let original = inspect(site.clone(), false)?;
    let id = original["page"]
        .as_str()
        .ok_or("Missing document identifier")?;
    if id.len() != 24 || !marker.as_str().is_some_and(|s| s.starts_with("zc-")) {
        return Err("Missing random marker or document identity".into());
    }
    for (step, action, width, drawer, click_count) in [
        ("desktop", "read", WIDE, false, 0),
        ("before", "mobile", NARROW, false, 0),
        ("open", "open", NARROW, true, 1),
        ("closed", "read", NARROW, false, 2),
        ("restored", "desktop", WIDE, false, 2),
    ] {
        if step == "closed" {
            let clicked = evaluate(
                &site,
                r#"(() => {
              const close = document.querySelector('#dismiss');
              if (!close?.getClientRects().length) return false;
              close.click(); return true;
            })()"#,
            )?;
            if clicked != true {
                return Err("No visible close control in original site".into());
            }
        }
        let command = format!("document.querySelector('[data-action={action}]').click(); true");
        evaluate(&panel, &command)?;
        let mode = if drawer {
            "drawer open"
        } else if width == WIDE {
            "desktop"
        } else {
            "drawer closed"
        };
        until(
            &panel,
            "document.querySelector('output').textContent",
            &json!(format!("{width} px · {mode}")),
        )?;
        let state = inspect(site.clone(), false)?;
        let display = evaluate(
            &panel,
            "['page','note','errors'].map(id=>document.getElementById(id).textContent)",
        )?;
        let console = format!("preview-check:{id}");
        let native_size = site
            .size()
            .map_err(|e| e.to_string())?
            .to_logical::<u32>(window.scale_factor().map_err(|e| e.to_string())?);
        if !window.is_visible().map_err(|e| e.to_string())?
            || window.webviews().len() != 2
            || native_size.width != width
            || native_size.height != HEIGHT
            || state["page"] != id
            || state["note"] != marker
            || state["width"] != width
            || state["heading"] != "Weekend walks"
            || state["drawer"] != drawer
            || state["navigation"] != (width == WIDE || drawer)
            || state["errors"] != json!([console])
            || display != json!([id, marker, console])
            || state["clicks"].as_array().map(Vec::len) != Some(click_count)
            || (click_count > 0 && state["clicks"][0]["name"] != "Menu")
            || (click_count > 1 && state["clicks"][1]["name"] != "Close drawer")
        {
            return Err(format!(
                "{step}: unexpected live state: {state}; panel: {display}; size: {native_size:?}"
            ));
        }
        checkpoint(step, &state, &rx)?;
    }
    Ok(())
}
