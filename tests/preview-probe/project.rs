//! Opt-in real workspace smoke test. Compiled only into the isolated lifecycle application.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{thread, time::Instant};

/// Only the isolated shell's completed navigation can release the verification driver.
pub(super) static MAIN_LOADED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Evaluate only test-owned expressions. There is no caller-supplied script IPC in the application.
fn evaluate(view: &Webview, expression: &str) -> Result<Value> {
    let (tx, rx) = mpsc::channel();
    view.eval_with_callback(expression, move |result| {
        let _ = tx.send(result);
    })?;
    let result = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| Issue::Loading)?;
    serde_json::from_str(&result).map_err(|_| Issue::Loading)
}

/// Wait for an observed state in the real child rather than assuming navigation or layout completed.
fn wait(view: &Webview, expression: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if evaluate(view, expression)? == true {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Issue::Loading);
        }
        thread::sleep(Duration::from_millis(60));
    }
}

/// Assert that no custom command was granted and the local project entry, not a shell error, loaded.
fn verify_child(site: &Webview) -> Result<()> {
    wait(
        site,
        "document.readyState === 'complete' && !!document.querySelector('#note') && typeof window.__zonePreview === 'function'",
    )?;
    evaluate(
        site,
        r#"(() => {
        window.probeAccess = 'pending';
        if (!window.__TAURI_INTERNALS__?.invoke) window.probeAccess = 'no-bridge';
        else window.__TAURI_INTERNALS__.invoke('list_projects').then(() => window.probeAccess='unexpected', () => window.probeAccess='denied');
        return true;
    })()"#,
    )?;
    wait(site, "['no-bridge','denied'].includes(window.probeAccess)")?;
    println!(
        "ZC_SITE {}",
        evaluate(
            site,
            "({title:document.title, origin:location.protocol, access:window.probeAccess, visibility:document.visibilityState, width:innerWidth})"
        )?
    );
    Ok(())
}

/// An isolated, temporary store supplies the entire site. Stop before interaction when not visible.
pub(in crate::workspace) fn verify(app: &AppHandle) -> Result<()> {
    if app.config().identifier != "dev.zonecode.lifecycleprobe" {
        return Err(Issue::Unavailable);
    }
    let main = app.get_webview("main").ok_or(Issue::Unavailable)?;
    // Do not submit eval callbacks during initial navigation; WKWebView can silently drop them.
    let deadline = Instant::now() + Duration::from_secs(12);
    while !MAIN_LOADED.load(std::sync::atomic::Ordering::Acquire) {
        if Instant::now() >= deadline {
            return Err(Issue::Loading);
        }
        thread::sleep(Duration::from_millis(40));
    }
    println!("ZC_SITE shell loaded");
    wait(
        &main,
        "document.readyState === 'complete' && !!document.querySelector('[data-area=main]')",
    )?;
    let storage = app.state::<Owner>();
    let store = storage.as_ref().map_err(|_| Issue::Unavailable)?;
    let rows = store.list_projects().map_err(|_| Issue::Unavailable)?;
    let project = rows
        .iter()
        .find(|p| p.display_name == "Alpha")
        .ok_or(Issue::Unavailable)?;
    let service = app.state::<Preview>();
    let scope = Scope {
        project_id: project.project_id,
        session_id: Uuid::new_v4(),
    };
    let act = |action| service.execute(&main, store, scope, action);
    let bounds = Bounds {
        x: 350,
        y: 150,
        width: 600,
        height: 450,
    };
    act(Action::Open {
        path: "index.html".into(),
        bounds,
    })?;
    let label = service
        .session
        .lock()
        .map_err(|_| Issue::Stale)?
        .as_ref()
        .ok_or(Issue::Stale)?
        .label
        .clone();
    let site = app.get_webview(&label).ok_or(Issue::Stale)?;
    if main.window().webviews().len() != 2 || super::super::authorize(&site).is_ok() {
        return Err(Issue::Stale);
    }
    println!("ZC_SITE child created; main-only authorization rejected child");
    verify_child(&site)?;
    if evaluate(&site, "document.visibilityState")? != "visible" {
        return Err(Issue::Hidden);
    }
    let marker = evaluate(
        &site,
        "(() => {const n=document.getElementById('note');n.value='test-'+crypto.getRandomValues(new Uint32Array(1))[0]; console.error('fixture console');return n.value;})()",
    )?;
    let first = act(Action::Read {})?;
    if !first["errors"]
        .as_array()
        .is_some_and(|e| e.contains(&json!("fixture console")))
    {
        return Err(Issue::Loading);
    }
    act(Action::Layout {
        bounds: Bounds {
            width: 360,
            ..bounds
        },
    })?;
    wait(
        &site,
        "innerWidth === 360 && document.querySelector('button').getClientRects().length>0",
    )?;
    let read = act(Action::Read {})?;
    let target = read["controls"]
        .as_array()
        .and_then(|rows| rows.iter().find(|v| v["name"] == "Menu"))
        .and_then(|v| v["target"].as_str())
        .ok_or(Issue::Loading)?;
    let page = read["page"].as_str().ok_or(Issue::Loading)?;
    if first["page"] != page {
        return Err(Issue::Stale);
    }
    act(Action::Click {
        page: page.into(),
        target: target.into(),
    })?;
    wait(
        &site,
        "document.querySelector('nav').getClientRects().length>0",
    )?;
    let capture = act(Action::Capture {})?;
    let bytes = STANDARD
        .decode(
            capture["image"]
                .as_str()
                .and_then(|v| v.strip_prefix("data:image/png;base64,"))
                .ok_or(Issue::Capture)?,
        )
        .map_err(|_| Issue::Capture)?;
    std::fs::write("project-open.png", bytes).map_err(|_| Issue::Capture)?;
    evaluate(&site, "document.querySelector('button').click();true")?;
    wait(
        &site,
        "!document.querySelector('nav').getClientRects().length",
    )?;
    act(Action::Hide {})?;
    if act(Action::Read {}) != Err(Issue::Hidden) {
        return Err(Issue::Stale);
    }
    act(Action::Layout { bounds })?;
    wait(
        &site,
        "innerWidth === 600 && document.visibilityState === 'visible'",
    )?;
    if act(Action::Read {})?["page"] != page
        || evaluate(&site, "document.querySelector('#note').value")? != marker
    {
        return Err(Issue::Stale);
    }
    println!(
        "ZC_SITE {}",
        json!({"page":page,"widths":[600,360,600],"markerRetained":true,"drawer":[true,false],"console":true,"capture":true})
    );
    act(Action::Navigate {
        path: "second.html".into(),
    })?;
    wait(&site, "document.title === 'Second'")?;
    act(Action::Back {})?;
    wait(&site, "document.title==='Field Notes'")?;
    act(Action::Forward {})?;
    wait(&site, "document.title==='Second'")?;
    let old = act(Action::Read {})?["page"].clone();
    act(Action::Reload {})?;
    wait(
        &site,
        &format!("document.readyState==='complete' && window.__zonePreview?.()?.page !== {old}"),
    )?;
    if act(Action::Read {})?["page"] == old {
        return Err(Issue::Stale);
    }
    act(Action::Close {})?;
    Ok(())
}
