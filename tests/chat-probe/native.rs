//! Offline Rust host for the dedicated chat probe. Never built into the normal application.
use serde_json::{Value, json};
use std::{cell::Cell, collections::HashMap, sync::Mutex};
use tauri::{AppHandle, Builder, State, Webview, Wry, ipc::Channel};
use zonecode::protocol::{Direction, Targets, check_route, decode};

type Reply = Result<(), String>;

/// One bound Channel per mounted renderer. Unsubscribe drops the Rust end of the channel.
struct Binding {
    view: String,
    route: Value,
    seq: Cell<u64>,
    initial: Cell<Option<u32>>,
    events: Channel<Value>,
}

/// Minimal synthetic history, independent of the active Webview and free of real CLI state.
#[derive(Default)]
struct Area {
    history: Vec<Value>,
    submissions: u32,
    running: bool,
    patches: usize,
    version: u32,
}

/// Only this fixture tracks counts for the native driver; nothing is persisted.
#[derive(Default)]
struct Probe {
    areas: HashMap<String, Area>,
    current: Option<Binding>,
    mounts: u32,
    stops: u32,
}

/// Restrict the test IPC to the designated native window and its bundled document.
fn check(webview: &Webview) -> Reply {
    let url = webview.url().map_err(|e| e.to_string())?;
    if webview.label() != "probe"
        || webview.window().label() != "probe"
        || !matches!(
            (url.scheme(), url.host_str()),
            ("tauri", Some("localhost")) | ("http" | "https", Some("tauri.localhost"))
        )
        || !matches!(url.path(), "/" | "/index.html")
    {
        return Err("Not the chat probe".into());
    }
    Ok(())
}

impl Binding {
    /// Wrap each payload with the subscription and its monotonically increasing delivery index.
    fn send(&self, payload: Value) -> Reply {
        self.emit(payload, None)
    }

    /// Carry runtime identity only on the transport envelope, never inside renderer messages.
    fn emit(&self, payload: Value, execution: Option<String>) -> Reply {
        let seq = self.seq.get() + 1;
        let mut frame = json!({"route": self.route, "seq": seq, "message": payload});
        if let Some(revision) = self.initial.get() {
            frame["initial"] = json!(revision);
        }
        if let Some(execution) = execution {
            frame["executionId"] = json!(execution);
        }
        decode(&frame, Direction::Event, &self.route)?;
        self.events.send(frame).map_err(|e| e.to_string())?;
        self.seq.set(seq);
        Ok(())
    }
}

impl Area {
    /// Supply the same synthetic queue and running state as the browser host.
    fn queue(&self, binding: &Binding) -> Value {
        let items = if self.running {
            vec![
                json!({"itemId":format!("item-{}", self.submissions), "state":"running", "revision":1,
                "text":self.history[self.history.len()-2]["text"], "sequence":self.submissions}),
            ]
        } else {
            vec![]
        };
        json!({"queueId":format!("probe-{}", binding.view), "items":items, "version":self.version+1, "paused":null})
    }

    /// Derive the active fixture execution from the area, not the currently selected view.
    fn execution(&self) -> Option<String> {
        self.running.then(|| format!("run-{}", self.submissions))
    }

    /// Publish queue and execution identity while holding the same fixture lock.
    fn snapshot(&self, binding: &Binding) -> Reply {
        binding.send(json!({"type":"queue/snapshot", "snapshot":self.queue(binding)}))?;
        binding.emit(
            json!({"type":"chat/running","running":self.running}),
            self.execution(),
        )
    }

    /// Accept one synthetic user message and confirm the exact original draft revision.
    fn submit(&mut self, binding: &Binding, message: &Value) -> Reply {
        if self.running
            || message["queueId"] != format!("probe-{}", binding.view)
            || message["text"].as_str().is_none_or(str::is_empty)
            || !message["submissionId"].is_string()
            || !message["draftRevision"].is_u64()
        {
            return Err("Unexpected chat submission".into());
        }
        self.submissions += 1;
        self.patches = 0;
        self.running = true;
        self.version += 1;
        let n = self.submissions;
        for row in [
            json!({"id":format!("user-{n}"),"role":"user","createdAt":2,"text":message["text"],"segments":[]}),
            json!({"id":format!("reply-{n}"),"role":"assistant","createdAt":3,"pending":true,"segments":[]}),
        ] {
            binding.send(json!({"type":"message/append", "message":row}))?;
            self.history.push(row);
        }
        self.snapshot(binding)?;
        binding.send(json!({"type":"queue/receipt","queueId":message["queueId"],"submissionId":message["submissionId"],
            "draftRevision":message["draftRevision"],"accepted":true,"kind":"saved"}))
    }
}

/// Create a channel before the first ready event. Only two synthetic test views exist.
#[tauri::command]
fn chat_subscribe(
    webview: Webview,
    state: State<'_, Mutex<Probe>>,
    route: Value,
    events: Channel<Value>,
) -> Reply {
    check(&webview)?;
    let mut probe = state.lock().map_err(|_| "Probe unavailable")?;
    check_route(&route)?;
    let view = route["chatArea"]
        .as_str()
        .ok_or("INVALID_ROUTE")?
        .to_owned();
    if route["projectId"] != "probe" || probe.current.is_some() {
        return Err("Invalid probe subscription".into());
    }
    let area = probe.areas.entry(view.clone()).or_default();
    if area.history.is_empty() {
        let text = if view == "main" {
            "Offline chat fixture. Send a message, then step through the two patches."
        } else {
            "Parallel chat fixture."
        };
        area.history.push(json!({"id":"initial","role":"assistant","createdAt":1,"segments":[{"id":"intro","kind":"text","text":text}]}));
    }
    probe.current = Some(Binding {
        view,
        route,
        seq: Cell::new(0),
        initial: Cell::new(None),
        events,
    });
    probe.mounts += 1;
    Ok(())
}

/// Release exactly the requested subscription while preserving the area's test transcript.
#[tauri::command]
fn chat_unsubscribe(webview: Webview, state: State<'_, Mutex<Probe>>, route: Value) -> Reply {
    check(&webview)?;
    let mut probe = state.lock().map_err(|_| "Probe unavailable")?;
    check_route(&route)?;
    if probe.current.as_ref().is_none_or(|b| b.route != route) {
        return Err("Stale probe unsubscribe".into());
    }
    probe.current = None;
    Ok(())
}

/// Handle only the fixed test protocol. There is no filesystem, shell, or model command here.
#[tauri::command]
fn chat_post(webview: Webview, state: State<'_, Mutex<Probe>>, frame: Value) -> Reply {
    check(&webview)?;
    let mut probe = state.lock().map_err(|_| "Probe unavailable")?;
    let Probe {
        areas,
        current,
        stops,
        ..
    } = &mut *probe;
    let binding = current.as_ref().ok_or("STALE_VIEW")?;
    let view = &binding.view;
    let area = areas.get_mut(view).ok_or("No probe area")?;
    let message = Targets {
        queue: &area.queue(binding),
        execution: area.execution().as_deref(),
        question: None,
    }
    .authorize(&frame, &binding.route)?;
    match message["type"].as_str() {
        Some("webview/ready") => {
            binding.initial.set(Some(area.version + 1));
            let result = (|| -> Reply {
                binding.send(json!({"type":"i18n/update","language":"en"}))?;
                binding.send(json!({"type":"session/init","replace":true,"messages":area.history,"cliPath":"offline-fixture"}))?;
                binding.send(json!({"type":"models/snapshot","normalModels":[],"taskFlowModels":[],"compactionModels":[],"currentNormal":null,
                    "currentTaskFlow":{"enabled":false,"modelId":""},"currentCompaction":{"enabled":false,"modelId":""}}))?;
                area.snapshot(binding)
            })();
            binding.initial.set(None);
            result
        }
        // The original image picker queries these on mount and on each history change.
        Some("imageGeneration/configGet") => binding.send(json!({
            "type":"imageGeneration/state", "requestId":message["requestId"],
            "state":{"providers":[],"config":{"enabled":false,"revision":0,"modelId":"","source":"provider"}}
        })),
        Some("imageGeneration/tasksList") => binding.send(json!({
            "type":"imageGeneration/taskUpdate", "scopeId":view, "requestId":message["requestId"], "tasks":[]
        })),
        Some("queue/read") => area.snapshot(binding),
        Some("queue/submit") => area.submit(binding, message),
        Some("user/cancel")
            if area.running && message["queueItemId"] == format!("item-{}", area.submissions) =>
        {
            *stops += 1;
            area.running = false;
            area.version += 1;
            area.history.last_mut().ok_or("Missing reply")?["pending"] = json!(false);
            area.snapshot(binding)?;
            binding.send(json!({"type":"session/init","replace":true,"historyOnly":true,"messages":area.history}))
        }
        Some("log") => Ok(()),
        _ => Err("Unsupported probe action".into()),
    }
}

/// Advance the in-memory response once per test control click.
#[tauri::command]
fn probe_patch(webview: Webview, state: State<'_, Mutex<Probe>>) -> Reply {
    check(&webview)?;
    let mut probe = state.lock().map_err(|_| "Probe unavailable")?;
    let Probe { current, areas, .. } = &mut *probe;
    let binding = current.as_ref().ok_or("No active view")?;
    let area = areas.get_mut(&binding.view).ok_or("Missing area")?;
    let fragments = ["First fragment.", "First fragment. Second fragment."];
    if !area.running || area.patches >= fragments.len() {
        return Err("No further patches".into());
    }
    let segments = json!([{"kind":"text","id":"body","text":fragments[area.patches]}]);
    area.patches += 1;
    let reply = area.history.last_mut().ok_or("Missing reply")?;
    reply["segments"] = segments;
    binding.send(json!({"type":"message/patch","id":reply["id"],"segments":reply["segments"],"pending":true}))
}

/// Enable the DOM-driven run only when explicitly requested by the test runner.
#[tauri::command]
fn probe_verify(webview: Webview) -> Result<bool, String> {
    check(&webview)?;
    Ok(std::env::args().any(|arg| arg == "--verify-chat"))
}

/// Require the DOM checkpoints and the native counters to agree before reporting success.
#[tauri::command]
fn probe_finish(
    webview: Webview,
    app: AppHandle,
    state: State<'_, Mutex<Probe>>,
    result: String,
) -> Reply {
    if !probe_verify(webview)? {
        return Err("Not in verification mode".into());
    }
    let probe = state.lock().map_err(|_| "Probe unavailable")?;
    let success = result == "ok"
        && probe.mounts == 3
        && probe.stops == 1
        && probe.current.is_none()
        && probe
            .areas
            .get("main")
            .is_some_and(|area| area.submissions == 1 && area.patches == 2 && !area.running)
        && probe
            .areas
            .get("parallel")
            .is_some_and(|area| area.submissions == 0);
    println!(
        "ZC_CHAT {}",
        json!({"passed":success,"dom":result,"mounts":probe.mounts,"stops":probe.stops,"unmounted":probe.current.is_none()})
    );
    app.exit(if success { 0 } else { 1 });
    Ok(())
}

/// Register only for the separately built, locally bundled chat probe.
pub fn configure(builder: Builder<Wry>) -> Builder<Wry> {
    builder
        .manage(Mutex::new(Probe::default()))
        .invoke_handler(tauri::generate_handler![
            chat_subscribe,
            chat_unsubscribe,
            chat_post,
            probe_patch,
            probe_verify,
            probe_finish
        ])
        .setup(|app| {
            if app.config().identifier != "dev.zonecode.chatprobe" {
                return Err("Use the dedicated chat probe configuration".into());
            }
            Ok(())
        })
}
