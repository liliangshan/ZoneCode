//! The image service is separate from the chat transport. Only an approved tool or an
//! explicit desktop submission may enqueue a paid operation. No automatic retries.
use super::{Target, Value, json};
use crate::storage::{
    Area, Store, digest,
    files::images::Output,
    images::{Config, Connection, Source, View},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::watch;
use uuid::Uuid;
mod completion;
pub use completion::{Completion, ImageResult};
mod media;
mod tools;
pub(crate) use tools::{EDIT, GENERATE, PREFIX, call, definitions, is_query, refresh};
#[cfg(test)]
mod tests;

const MAX: usize = 20 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "IMAGE_ARGUMENT_INVALID";
const STORAGE: &str = "IMAGE_STORAGE_FAILED";
const STALE: &str = "IMAGE_CONFIG_CONFLICT";
const BAD_IMAGE: &str = "IMAGE_FORMAT_UNSUPPORTED";
const UNKNOWN: &str = "IMAGE_RESULT_UNKNOWN";

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub queue_id: Uuid,
    pub context_generation: u64,
}
impl Scope {
    pub fn current(store: &Store, project_id: Uuid, chat_area: Area) -> Result<Self> {
        let area = store.session(project_id, chat_area).map_err(|_| STALE)?;
        Ok(Self {
            project_id,
            chat_area,
            queue_id: area.queue().map_err(|_| STALE)?.queue_id,
            context_generation: area.context().map_err(|_| STALE)?.generation,
        })
    }
    fn output(self, store: &Store, init: bool) -> Result<Option<Output>> {
        if Self::current(store, self.project_id, self.chat_area)? != self {
            return Err(STALE);
        }
        let scope = format!(
            "{}-{}-{}",
            self.chat_area.name(),
            self.queue_id,
            self.context_generation
        );
        store
            .image_output(self.project_id, &scope, init)
            .map_err(|_| STORAGE)
    }
}
#[derive(Clone)]
pub(crate) struct Binding {
    pub view: View,
    pub catalog: Option<Uuid>,
    pub scope: Scope,
}
impl Binding {
    pub(crate) fn current(store: &Store, project: Uuid, area: Area) -> Option<Self> {
        let view = store.image_config().ok()?;
        if !view.config.enabled {
            return None;
        }
        let catalog = if view.config.source == Source::Provider {
            let row = store.provider_rows().ok()?.into_iter().find(|p| {
                Some(p.id) == view.config.provider_id
                    && p.enabled
                    && p.base_url.is_some()
                    && p.models.contains(&view.config.model_id)
            })?;
            Some(row.revision)
        } else {
            None
        };
        Some(Self {
            view,
            catalog,
            scope: Scope::current(store, project, area).ok()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    prompt: String,
    size: String,
    image: Option<Value>,
    output_format: Option<String>,
    frame_count: Option<u32>,
    frame_duration_ms: Option<u32>,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct File {
    id: Uuid,
    relative_path: String,
    bytes: usize,
    format: String,
    sha256: String,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Task {
    pub task_id: Uuid,
    scope: Scope,
    created_at: u64,
    operation: String,
    model: String,
    prompt: String,
    size: String,
    output_format: Option<String>,
    frame_count: Option<u32>,
    frame_duration_ms: Option<u32>,
    pub status: String,
    error: Option<String>,
    pub images: Vec<File>,
}
impl Task {
    fn save(&self, output: &Output, done: bool) -> Result<()> {
        let data = serde_json::to_vec(self).map_err(|_| STORAGE)?;
        if data.len() > 65536 {
            return Err(INVALID);
        }
        output
            .record(self.task_id, done, &data)
            .map_err(|_| STORAGE)
    }
    fn checked(&self) -> bool {
        self.images.len() <= 16
            && self.images.iter().all(|f| {
                matches!(f.format.as_str(), "png" | "jpg" | "gif" | "svg" | "webp")
                    && f.bytes <= MAX
                    && f.relative_path == relative(f.id, &f.format)
            })
    }
}
fn relative(id: Uuid, fmt: &str) -> String {
    format!(".LLSOAI/openapi-image-generation/images/{id}.{fmt}")
}
#[derive(Default)]
struct Registry {
    closed: bool,
    // None reserves a slot during the durable start write, before a worker exists.
    workers: HashMap<Uuid, Option<JoinHandle<()>>>,
    failures: HashMap<Uuid, Task>,
    events: Option<std::sync::mpsc::Sender<Completion>>,
}

pub(crate) struct Tasks {
    registry: Mutex<Registry>,
    stop: watch::Sender<()>,
}

impl Default for Tasks {
    fn default() -> Self {
        Self {
            registry: Mutex::default(),
            stop: watch::channel(()).0,
        }
    }
}

impl Registry {
    fn reap(&mut self) {
        let finished = self
            .workers
            .extract_if(|_, worker| worker.as_ref().is_some_and(JoinHandle::is_finished));
        for (_, thread) in finished {
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
    }
}

/// Confirmed application exit only. Wake all workers before waiting for any of them.
/// A missing terminal record remains interrupted; nothing here cancels a provider operation.
pub fn shutdown(store: &Store) {
    let jobs = &store.image_tasks;
    let until = Instant::now() + Duration::from_secs(1);
    let mut registry = jobs.registry.lock().unwrap_or_else(|e| e.into_inner());
    registry.closed = true;
    registry.events.take();
    registry.workers.retain(|_, worker| worker.is_some());
    jobs.stop.send_replace(());
    loop {
        registry.reap();
        if registry.workers.is_empty() || Instant::now() >= until {
            return;
        }
        drop(registry);
        thread::sleep(Duration::from_millis(2));
        registry = jobs.registry.lock().unwrap_or_else(|e| e.into_inner());
    }
}

/// The native dispatcher receives only fresh, worker-issued completions. Loading
/// task files, viewing history and opening a window never publish to this channel.
pub fn subscribe(store: &Store) -> std::sync::mpsc::Receiver<Completion> {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Ok(mut registry) = store.image_tasks.registry.lock()
        && !registry.closed
    {
        registry.events = Some(tx);
    }
    rx
}

/// Only validated task IDs from this queue and context are ever used to resolve output paths.
pub fn list(store: &Store, scope: Scope) -> Result<Vec<Task>> {
    let Some(output) = scope.output(store, false)? else {
        return Ok(vec![]);
    };
    let mut rows: HashMap<Uuid, Task> = HashMap::new();
    let mut total = 0;
    for name in output.list().map_err(|_| STORAGE)? {
        let Some((raw, kind)) = name.split_once('.') else {
            continue;
        };
        let Ok(id) = Uuid::parse_str(raw) else {
            continue;
        };
        if !matches!(kind, "start.json" | "result.json")
            || (kind == "start.json" && rows.contains_key(&id))
        {
            continue;
        }
        let data = output.task(&name).map_err(|_| STORAGE)?;
        total += data.len();
        if total > 16 * 1024 * 1024 {
            return Err(STORAGE);
        }
        let Ok(mut task) = serde_json::from_slice::<Task>(&data) else {
            continue;
        };
        if task.task_id != id || task.scope != scope || !task.checked() {
            continue;
        }
        if kind == "start.json" {
            task.images.clear();
            let registry = store.image_tasks.registry.lock().map_err(|_| STORAGE)?;
            if let Some(failed) = registry.failures.get(&id).filter(|t| t.scope == scope) {
                task = failed.clone();
            } else if registry
                .workers
                .get(&id)
                .is_none_or(|worker| worker.as_ref().is_some_and(JoinHandle::is_finished))
            {
                task.status = "interrupted".into();
            }
        }
        rows.insert(id, task);
    }
    let mut items: Vec<_> = rows.into_values().collect();
    items.sort_by_key(|t| std::cmp::Reverse((t.created_at, t.task_id)));
    Ok(items)
}
fn original(store: &Store, scope: Scope, id: Uuid, file: Uuid) -> Result<(String, Vec<u8>)> {
    // A transcript may contain many previews. Resolve just this task by its
    // native UUID; unrelated or malformed task files cannot break the gallery.
    let output = scope.output(store, false)?.ok_or(STORAGE)?;
    let failed = store
        .image_tasks
        .registry
        .lock()
        .map_err(|_| STORAGE)?
        .failures
        .get(&id)
        .cloned();
    let task = if let Some(failed) = failed {
        failed
    } else {
        let data = output
            .task(&format!("{id}.result.json"))
            .map_err(|_| STORAGE)?;
        serde_json::from_slice::<Task>(&data).map_err(|_| STORAGE)?
    };
    if task.task_id != id || task.scope != scope || !task.checked() {
        return Err(STORAGE);
    }
    let item = task
        .images
        .into_iter()
        .find(|f| f.id == file)
        .ok_or(STORAGE)?;
    let data = output.read_image(file, &item.format).map_err(|_| STORAGE)?;
    if data.len() != item.bytes
        || digest(&data) != item.sha256
        || media::verify(&data)? != item.format
    {
        return Err(BAD_IMAGE);
    }
    Ok((item.format, data))
}
pub fn preview(store: &Store, scope: Scope, id: Uuid, file: Uuid) -> Result<Value> {
    let (format, data) = original(store, scope, id, file)?;
    if format == "svg" {
        return Ok(json!({"source":std::str::from_utf8(&data).map_err(|_|BAD_IMAGE)?}));
    }
    Ok(json!({"url":media::inline(&format,&data)}))
}

fn edit_paths(value: &Value) -> Result<Vec<&str>> {
    let paths = if let Some(one) = value.as_str() {
        vec![one]
    } else {
        let items = value
            .as_array()
            .filter(|a| (1..=16).contains(&a.len()))
            .ok_or(INVALID)?;
        items
            .iter()
            .map(|v| v.as_str().ok_or(INVALID))
            .collect::<Result<Vec<_>>>()?
    };
    if paths.iter().any(|s| {
        s.trim().is_empty() || s.len() > 4096 || s.contains("://") || s.starts_with("data:")
    }) {
        return Err(INVALID);
    }
    Ok(paths)
}
fn payload(store: &Store, scope: Scope, config: &Config, input: &mut Input) -> Result<Value> {
    let Some((w, h)) = input.size.split_once('x') else {
        return Err(INVALID);
    };
    let dim = |n: &str| {
        n.parse::<u32>()
            .ok()
            .filter(|v| *v > 0 && *v <= 999999 && v.to_string() == n)
            .ok_or(INVALID)
    };
    let (w, h) = (dim(w)?, dim(h)?);
    if input.prompt.trim().is_empty()
        || input.prompt.chars().count() > 10000
        || input.prompt.contains('\0')
    {
        return Err(INVALID);
    }
    let mut body = json!({"model":config.model_id,"size":input.size,"prompt":input.prompt});
    let format = input.output_format.as_deref();
    if let Some(fmt) = format {
        if !config.formats().contains(&fmt) {
            return Err("IMAGE_FORMAT_DISABLED");
        }
        body["output_format"] = json!(if fmt == "jpg" { "jpeg" } else { fmt });
    }
    if format == Some("gif") {
        let frames = *input.frame_count.get_or_insert(9);
        let ms = *input.frame_duration_ms.get_or_insert(200);
        if w % 16 != 0 || h % 16 != 0 || !(2..=64).contains(&frames) || !(20..=2000).contains(&ms) {
            return Err(INVALID);
        }
        body["frame_count"] = frames.into();
        body["frame_duration_ms"] = ms.into();
    } else if input.frame_count.is_some() || input.frame_duration_ms.is_some() {
        return Err(INVALID);
    }
    if let Some(paths) = &input.image {
        let mut images = vec![];
        let mut total = 0;
        for path in edit_paths(paths)? {
            let (fmt, data) = if path.starts_with(".LLSOAI/openapi-image-generation/images/") {
                let (task, file) = list(store, scope)?
                    .into_iter()
                    .find_map(|t| {
                        t.images
                            .iter()
                            .find(|f| f.relative_path == path)
                            .map(|f| (t.task_id, f.id))
                    })
                    .ok_or("IMAGE_SOURCE_NOT_FOUND")?;
                original(store, scope, task, file)?
            } else {
                let data = store
                    .image_source(scope.project_id, path)
                    .map_err(|_| "IMAGE_SOURCE_NOT_FOUND")?;
                (media::verify(&data)?.to_owned(), data)
            };
            total += data.len();
            if total > 100 * 1024 * 1024 || fmt == "svg" {
                return Err(INVALID);
            }
            images.push(json!({"image_url":media::inline(&fmt,&data)}));
        }
        body["images"] = images.into();
        body["n"] = 1.into();
    }
    Ok(body)
}

/// Persist admission before the single HTTP attempt. The worker owns pinned output handles,
/// a frozen connection and an independent runtime, never the current chat window or CLI slot.
pub(crate) fn submit(store: &Store, binding: &Binding, id: Uuid, mut input: Input) -> Result<Task> {
    if id.is_nil() {
        return Err(INVALID);
    }
    let jobs = &store.image_tasks;
    if jobs.registry.lock().map_err(|_| STORAGE)?.closed {
        return Err("IMAGE_BUSY");
    }
    let scope = binding.scope;
    let connection = store
        .image_connection(binding.view.revision, binding.catalog)
        .map_err(|_| STALE)?;
    let body = payload(store, scope, &connection.config, &mut input)?;
    let output = scope.output(store, true)?.ok_or(STORAGE)?;
    let job = Task {
        task_id: id,
        scope,
        operation: if input.image.is_some() {
            "edit"
        } else {
            "generate"
        }
        .into(),
        model: connection.config.model_id.clone(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        prompt: input.prompt,
        size: input.size,
        output_format: input.output_format,
        frame_count: input.frame_count,
        frame_duration_ms: input.frame_duration_ms,
        status: "running".into(),
        error: None,
        images: vec![],
    };
    {
        let mut registry = jobs.registry.lock().map_err(|_| STORAGE)?;
        registry.reap();
        if registry.closed || registry.workers.len() >= 8 || registry.workers.contains_key(&id) {
            return Err("IMAGE_BUSY");
        }
        registry.workers.insert(id, None);
    }
    // Never hold the registry across file I/O. Exit can revoke this reservation.
    let saved = job.save(&output, false);
    let mut registry = jobs.registry.lock().map_err(|_| STORAGE)?;
    registry.workers.remove(&id);
    saved?;
    if registry.closed {
        return Err("IMAGE_BUSY");
    }
    let copy = job.clone();
    let stopped = jobs.stop.subscribe();
    let owner = Arc::downgrade(jobs);
    let thread = thread::Builder::new()
        .name("image-task".into())
        .spawn(move || run(owner, stopped, copy, output, connection, body))
        .map_err(|_| STORAGE)?;
    registry.workers.insert(id, Some(thread));
    Ok(job)
}
fn run(
    owner: Weak<Tasks>,
    mut stopped: watch::Receiver<()>,
    mut task: Task,
    output: Output,
    connection: Connection,
    body: Value,
) {
    let result = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => {
            // Drop the entire operation (POST, body read, downstream GET) on local shutdown.
            let outcome = rt.block_on(async {
                tokio::select! { biased;
                    _ = stopped.changed() => None,
                    result = media::request(connection, body, &output, &mut task) => Some(result),
                }
            });
            // A blocking DNS resolver must not pin the image thread during runtime drop.
            rt.shutdown_background();
            let Some(result) = outcome else { return };
            result
        }
        Err(_) => Err(UNKNOWN),
    };
    if stopped.has_changed().unwrap_or(true) {
        return;
    }
    if let Err(e) = result {
        task.error = Some(e.into());
    }
    task.status = match (task.images.is_empty(), task.error.is_some()) {
        (true, _) => "failed",
        (false, true) => "partially_failed",
        _ => "succeeded",
    }
    .into();
    let failed = task.save(&output, true).is_err();
    let Some(owner) = owner.upgrade() else { return };
    let Ok(mut registry) = owner.registry.lock() else {
        return;
    };
    if registry.closed {
        return;
    }
    if failed {
        task.status = "interrupted".into();
        task.error = Some(STORAGE.into());
        registry.failures.insert(task.task_id, task.clone());
    }
    if let Some(tx) = &registry.events {
        let _ = tx.send(Completion::finished(task));
    }
}

/// A separate user gesture for manual generation. Never accepts arbitrary edit paths from IPC.
pub fn generate(
    store: &Store,
    scope: Scope,
    revision: Uuid,
    catalog: Option<Uuid>,
    id: Uuid,
    input: Input,
) -> Result<Task> {
    if input.image.is_some() {
        return Err(INVALID);
    }
    let view = store.image_config().map_err(|_| STALE)?;
    if view.revision != revision {
        return Err(STALE);
    }
    submit(
        store,
        &Binding {
            view,
            catalog,
            scope,
        },
        id,
        input,
    )
}
