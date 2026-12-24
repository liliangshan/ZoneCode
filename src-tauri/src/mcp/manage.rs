//! Adding and managing the services of a workspace. A service is saved only after it has
//! started, listed its tools and stopped again; any failure leaves the saved one untouched.
use super::{
    Issue,
    catalog::{Catalog, Usage},
    client::{Client, Transport},
    definition::{Definition, Preset, Refusal, Rejected},
    http::Http,
    launch::{self, Host, Runner, Service},
    result::render,
    service::{self, Config, Entry, Fault, Revision},
    snapshot::Snapshot,
    stdio::Connection,
};
use crate::{
    runtime::environment::Program,
    storage::{Area, ProjectState, Store},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Condvar, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::watch;
use uuid::Uuid;

pub mod import;

/// The first npx run downloads the package.
const DOWNLOAD: Duration = Duration::from_secs(180);
const START: Duration = Duration::from_secs(15);
const PROBE: Duration = Duration::from_secs(25);
const PARALLEL: usize = 4;

/// Where a save stopped. Also reported as progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Check,
    Start,
    List,
    Test,
    Close,
    Save,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    /// Re-scan rather than testing a changed project file.
    SourceChanged,
    Placeholder,
    Disabled,
    Cancelled,
    /// Too many tests are running, or this one is running already.
    Busy,
    /// The download source has no such package or version.
    Package,
    /// The package could not be downloaded: no connection to the download source.
    Source,
    /// The service works, but its own connection test failed.
    Connection,
    /// The process could not be confirmed as ended.
    Running,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Code {
    Refusal(Refusal),
    Transport(Issue),
    Storage(Fault),
    Flow(Problem),
}

/// Everything the dialog needs to explain a failure. The detail is redacted.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub step: Step,
    pub code: Code,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<(usize, usize)>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl Failure {
    fn new(step: Step, code: Code) -> Self {
        Self {
            step,
            code,
            field: None,
            at: None,
            detail: String::new(),
        }
    }
    fn flow(step: Step, problem: Problem) -> Self {
        Self::new(step, Code::Flow(problem))
    }
}
impl From<Fault> for Failure {
    fn from(fault: Fault) -> Self {
        Self::new(Step::Save, Code::Storage(fault))
    }
}
impl From<Rejected> for Failure {
    fn from(rejected: Rejected) -> Self {
        Self {
            field: rejected.field,
            at: rejected.at,
            ..Self::new(Step::Check, rejected.code)
        }
    }
}
type Result<T> = std::result::Result<T, Failure>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Draft {
    pub label: String,
    pub content: String,
    pub preset: Option<Preset>,
    /// True when an existing service is edited. A new one never replaces another.
    pub replace: bool,
}

/// What the private environment provides. Looked up again for every start.
#[derive(Clone)]
pub struct Setting {
    pub program: Option<Program>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub label: String,
    pub kind: &'static str,
    pub preset: Option<String>,
    pub enabled: bool,
    /// False when the snapshot is missing or was edited: it needs a new test.
    pub ready: bool,
    pub tools: usize,
    pub read_at: Option<u64>,
    pub failure: Option<Failure>,
    /// Chat areas that do not get this service.
    pub off: Vec<Area>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct List {
    pub revision: Revision,
    pub rows: Vec<Row>,
    /// What the enabled tools add to every request.
    pub usage: Usage,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolView {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
    pub enabled: bool,
    pub common: bool,
    pub problem: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub protocol: String,
    pub server: String,
    pub tools: Vec<ToolView>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    No,
    Cancel,
    Exit,
}

#[derive(Default)]
struct Active {
    closed: bool,
    running: HashMap<Uuid, (Uuid, String, watch::Sender<Stop>)>,
    failures: HashMap<(Uuid, String), Failure>,
}

#[derive(Default)]
pub struct Services {
    active: Mutex<Active>,
    idle: Condvar,
}

/// Frees the slot however the test ends.
struct Slot<'a> {
    owner: &'a Services,
    id: Uuid,
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.owner.active().running.remove(&self.id);
        self.owner.idle.notify_all();
    }
}

pub(super) struct Job<'a> {
    pub store: &'a Store,
    pub project: Uuid,
    pub label: &'a str,
    pub definition: &'a Definition,
    pub preset: Option<Preset>,
    pub setting: &'a Setting,
    pub refresh: bool,
}

fn root(store: &Store, project: Uuid) -> Option<PathBuf> {
    store.list_projects().ok()?.into_iter().find_map(|p| {
        (p.project_id == project && p.state == ProjectState::Open && p.closing.is_none())
            .then_some(p.path)
    })
}

pub(super) fn open_transport(job: &Job<'_>) -> std::result::Result<Transport, Failure> {
    let failed = |issue| Failure::new(Step::Start, Code::Transport(issue));
    let (runner, args, env) = match job.definition {
        Definition::Remote { url, headers } => {
            return Http::new(url, headers)
                .map(|http| Transport::Remote(Box::new(http)))
                .map_err(failed);
        }
        Definition::Local { runner, args, env } => (*runner, args, env),
    };
    let unavailable = || Failure::new(Step::Start, Code::Storage(Fault::Unavailable));
    let cwd = root(job.store, job.project).ok_or_else(unavailable)?;
    // The ignore rule comes first: from here on the service may write logs into it.
    let logs = job
        .store
        .mcp_space(job.project, |space| {
            space.ignore().and_then(|()| space.logs(job.label))
        })
        .and_then(|logs| logs)
        .map_err(|_| unavailable())?;
    let home = job.store.mcp_home().map_err(|_| failed(Issue::Start))?;
    let program = job
        .setting
        .program
        .as_ref()
        .ok_or_else(|| failed(Issue::Tools))?;
    let command = launch::command(
        &Service {
            runner,
            args,
            env,
            cwd: &cwd,
            logs: &logs,
        },
        &Host {
            program,
            home: &home,
            refresh: job.refresh,
        },
    )
    .map_err(failed)?;
    Connection::start(command, launch::secrets(env.iter()))
        .map(Transport::Local)
        .map_err(failed)
}

/// The harmless test each template offers. Redis reports a failure inside a normal result.
async fn probe(client: &Client, snapshot: &Snapshot, preset: Preset) -> Option<String> {
    let (name, arguments) = match preset {
        Preset::Ssh => ("ssh_test_connection", json!({})),
        Preset::Redis => ("test_connection", json!({})),
        Preset::Mysql | Preset::Mssql => ("sql_query", json!({"sql":"SELECT 1"})),
    };
    // A user may have set TOOL_PREFIX, which the packages put in front.
    let Some(tool) = snapshot.tools.iter().find(|tool| {
        tool.name
            .strip_suffix(name)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('_'))
    }) else {
        return Some(format!("The service does not offer {name}."));
    };
    let params = json!({"name":tool.name,"arguments":arguments});
    let output = match client.request("tools/call", params, PROBE).await {
        Ok(reply) => match render(reply) {
            Ok(output) => output,
            Err(_) => return Some("The connection test returned no usable result.".into()),
        },
        Err(Issue::Timeout) => return Some("The connection test did not finish in time.".into()),
        Err(_) => return Some("The service ended during the connection test.".into()),
    };
    let refused = preset == Preset::Redis
        && serde_json::from_str::<Value>(&output.text).map_or(true, |v| v["connected"] != true);
    (output.failed || refused).then_some(output.text)
}

async fn talk(
    client: &mut Client,
    job: &Job<'_>,
    step: &mut Step,
    progress: &(dyn Fn(Step) + Send + Sync),
) -> std::result::Result<Snapshot, (Code, String)> {
    let plain = |issue| (Code::Transport(issue), String::new());
    let npx = matches!(
        job.definition,
        Definition::Local {
            runner: Runner::Npx,
            ..
        }
    );
    client
        .connect(if npx { DOWNLOAD } else { START })
        .await
        .map_err(plain)?;
    *step = Step::List;
    progress(*step);
    let snapshot = Snapshot::capture(client, job.label, START)
        .await
        .map_err(|issue| match (issue, job.preset) {
            // This package answers nothing at all until its server can be reached.
            (Issue::Timeout, Some(Preset::Redis)) => {
                (Code::Flow(Problem::Connection), String::new())
            }
            _ => plain(issue),
        })?;
    if let Some(preset) = job.preset {
        *step = Step::Test;
        progress(*step);
        if let Some(reason) = probe(client, &snapshot, preset).await {
            return Err((Code::Flow(Problem::Connection), reason));
        }
    }
    Ok(snapshot)
}

/// Returns on a request to stop, and when the project is closed or moved meanwhile.
async fn halted(stop: &mut watch::Receiver<Stop>, store: &Store, project: Uuid) {
    loop {
        tokio::select! {
            changed = stop.wait_for(|stop| *stop != Stop::No) => {
                let _ = changed;
                return;
            }
            () = tokio::time::sleep(Duration::from_secs(1)) => {
                if root(store, project).is_none() {
                    return;
                }
            }
        }
    }
}

/// Start, list, test and close. The process is gone when this returns a snapshot.
async fn examine(
    job: &Job<'_>,
    stop: &mut watch::Receiver<Stop>,
    progress: &(dyn Fn(Step) + Send + Sync),
) -> Result<Snapshot> {
    let mut step = Step::Start;
    progress(step);
    let mut client = Client::new(open_transport(job)?);
    let outcome = tokio::select! {
        biased;
        () = halted(stop, job.store, job.project) => None,
        outcome = talk(&mut client, job, &mut step, progress) => Some(outcome),
    };
    if matches!(outcome, Some(Err((Code::Transport(Issue::Exited), _)))) {
        // The reason for an early exit may still be on its way through the pipe.
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let log = client.diagnostic();
    let reason = match &outcome {
        Some(Err((_, reason))) => client.redact(reason),
        _ => String::new(),
    };
    if *stop.borrow() == Stop::Exit {
        // Dropping ends the process group at once; the app is waiting to quit.
        drop(client);
        return Err(Failure::flow(step, Problem::Cancelled));
    }
    progress(Step::Close);
    let closed = client.close().await;
    let snapshot = match outcome {
        None => return Err(Failure::flow(step, Problem::Cancelled)),
        Some(Err((code, _))) => {
            let missing = matches!(code, Code::Transport(Issue::Exited))
                && ["npm error code E404", "npm error code ETARGET"]
                    .iter()
                    .any(|text| log.contains(text));
            // npm retries for a while, so a bad connection may only show as a slow start.
            let npx = matches!(
                job.definition,
                Definition::Local {
                    runner: Runner::Npx,
                    ..
                }
            );
            let slow = npx && step == Step::Start && code == Code::Transport(Issue::Timeout);
            let code = if missing {
                Code::Flow(Problem::Package)
            } else if slow || (npx && unreachable(&log)) {
                Code::Flow(Problem::Source)
            } else {
                code
            };
            let detail = [reason, log]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(Failure {
                detail,
                ..Failure::new(step, code)
            });
        }
        Some(Ok(snapshot)) => snapshot,
    };
    closed.map_err(|_| Failure::flow(Step::Close, Problem::Running))?;
    Ok(snapshot)
}

/// npm's own words for a download source that cannot be reached.
fn unreachable(log: &str) -> bool {
    let codes = [
        "ENOTFOUND",
        "EAI_AGAIN",
        "ETIMEDOUT",
        "ECONNREFUSED",
        "ECONNRESET",
        "ERR_SOCKET_TIMEOUT",
        "EIDLETIMEOUT",
    ];
    codes
        .iter()
        .any(|code| log.contains(&format!("npm error code {code}")))
}

fn preset_name(preset: Preset) -> Option<String> {
    serde_json::to_value(preset)
        .ok()?
        .as_str()
        .map(str::to_owned)
}

fn preset_of(name: Option<&str>) -> Option<Preset> {
    serde_json::from_value(name?.into()).ok()
}

fn find<'a>(config: &'a Config, label: &str) -> Result<&'a str> {
    Ok(config.servers.get(label).ok_or(Fault::Missing)?.get())
}

impl Services {
    fn active(&self) -> MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One test per service, and only a few at a time.
    fn begin(
        &self,
        id: Uuid,
        project: Uuid,
        label: &str,
    ) -> Result<(Slot<'_>, watch::Receiver<Stop>)> {
        let mut active = self.active();
        let taken = active
            .running
            .values()
            .any(|(p, l, _)| *p == project && l.eq_ignore_ascii_case(label));
        if active.closed
            || id.is_nil()
            || taken
            || active.running.len() >= PARALLEL
            || active.running.contains_key(&id)
        {
            return Err(Failure::flow(Step::Check, Problem::Busy));
        }
        let (send, stop) = watch::channel(Stop::No);
        active.running.insert(id, (project, label.to_owned(), send));
        Ok((Slot { owner: self, id }, stop))
    }

    /// Reads files only. No service is started by opening the dialog.
    pub fn list(&self, store: &Store, project: Uuid) -> Result<List> {
        let (config, revision) = service::load(store, project)?;
        let mut rows = Vec::new();
        for (label, state) in &config.state {
            let snapshot = service::snapshot(store, project, &config, label)?;
            let kind = match Definition::parse(find(&config, label)?, None) {
                Ok(Definition::Local {
                    runner: Runner::Npx,
                    ..
                }) => "npx",
                Ok(Definition::Local { .. }) => "node",
                Ok(Definition::Remote { .. }) => "http",
                Err(_) => "unknown",
            };
            let failure = self
                .active()
                .failures
                .get(&(project, label.clone()))
                .cloned();
            rows.push(Row {
                label: label.clone(),
                kind,
                preset: state.preset.clone(),
                enabled: state.enabled,
                ready: snapshot.is_some(),
                tools: snapshot.as_ref().map_or(0, |s| s.tools.len()),
                read_at: snapshot.map(|s| s.read_at),
                failure,
                off: state.off.clone(),
            });
        }
        let budget = service::budget(store, project)?;
        let usage = Catalog::load(store, project, None, None).usage(budget);
        Ok(List {
            revision,
            rows,
            usage,
        })
    }

    pub fn detail(&self, store: &Store, project: Uuid, label: &str) -> Result<Option<Detail>> {
        let (config, _) = service::load(store, project)?;
        let state = config.state.get(label).ok_or(Fault::Missing)?;
        let snapshot = service::snapshot(store, project, &config, label)?;
        Ok(snapshot.map(|snapshot| Detail {
            protocol: snapshot.protocol,
            server: snapshot.server,
            tools: snapshot
                .tools
                .into_iter()
                .map(|tool| ToolView {
                    enabled: !state.disabled.contains(&tool.name),
                    common: state.common.contains(&tool.name),
                    name: tool.name,
                    description: tool.description,
                    input_schema: tool.input_schema,
                    read_only: tool.read_only,
                    problem: tool.problem,
                })
                .collect(),
        }))
    }

    /// The exact saved text, passwords included. Only for the editor the user just opened.
    pub fn content(&self, store: &Store, project: Uuid, label: &str) -> Result<String> {
        let (config, _) = service::load(store, project)?;
        find(&config, label).map(str::to_owned)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn save(
        &self,
        store: &Store,
        setting: &Setting,
        project: Uuid,
        attempt: Uuid,
        revision: &str,
        draft: Draft,
        progress: &(dyn Fn(Step) + Send + Sync),
    ) -> Result<Revision> {
        progress(Step::Check);
        // Everything that can be refused is refused before a program runs.
        let definition = Definition::parse(&draft.content, draft.preset)?;
        if !service::valid_label(&draft.label) {
            return Err(Failure::new(Step::Check, Code::Storage(Fault::Label)));
        }
        let (config, current) = service::load(store, project)?;
        let early = |fault| Failure::new(Step::Check, Code::Storage(fault));
        if current != revision {
            return Err(early(Fault::Conflict));
        }
        let same = |used: &String| used.eq_ignore_ascii_case(&draft.label);
        match (draft.replace, config.servers.contains_key(&draft.label)) {
            (false, _) if config.servers.keys().any(same) => return Err(early(Fault::Duplicate)),
            (true, false) => return Err(early(Fault::Missing)),
            _ => {}
        }
        drop(config);
        let content = RawValue::from_string(draft.content)
            .map_err(|_| Failure::new(Step::Check, Code::Refusal(Refusal::Json)))?;
        let (_slot, mut stop) = self.begin(attempt, project, &draft.label)?;
        let job = Job {
            store,
            project,
            label: &draft.label,
            definition: &definition,
            preset: draft.preset,
            setting,
            refresh: false,
        };
        let saved = match examine(&job, &mut stop, progress).await {
            Ok(_) if *stop.borrow() != Stop::No => {
                Err(Failure::flow(Step::Close, Problem::Cancelled))
            }
            Ok(snapshot) => {
                progress(Step::Save);
                let entry = Entry {
                    label: &draft.label,
                    content,
                    preset: draft.preset.and_then(preset_name),
                    snapshot: &snapshot,
                };
                service::put(store, project, revision, entry, draft.replace).map_err(Failure::from)
            }
            Err(failure) => Err(failure),
        };
        if saved.is_ok() {
            self.active()
                .failures
                .remove(&(project, draft.label.clone()));
        } else if !draft.replace {
            // Logs of a service that was never added belong to nobody.
            let _ = store.mcp_space(project, |space| space.clear_logs(&draft.label));
        }
        saved
    }

    /// Start the saved configuration again, looking for a newer package version.
    #[allow(clippy::too_many_arguments)]
    pub async fn retest(
        &self,
        store: &Store,
        setting: &Setting,
        project: Uuid,
        attempt: Uuid,
        revision: &str,
        label: &str,
        progress: &(dyn Fn(Step) + Send + Sync),
    ) -> Result<Revision> {
        progress(Step::Check);
        let (config, current) = service::load(store, project)?;
        if current != revision {
            return Err(Failure::new(Step::Check, Code::Storage(Fault::Conflict)));
        }
        let content = config.servers.get(label).ok_or(Fault::Missing)?.clone();
        let name = config.state.get(label).and_then(|s| s.preset.clone());
        drop(config);
        let preset = preset_of(name.as_deref());
        let definition = Definition::parse(content.get(), preset)?;
        let (_slot, mut stop) = self.begin(attempt, project, label)?;
        let job = Job {
            store,
            project,
            label,
            definition: &definition,
            preset,
            setting,
            refresh: true,
        };
        let result = match examine(&job, &mut stop, progress).await {
            Ok(_) if *stop.borrow() != Stop::No => {
                Err(Failure::flow(Step::Close, Problem::Cancelled))
            }
            Ok(snapshot) => {
                progress(Step::Save);
                let entry = Entry {
                    label,
                    content,
                    preset: name,
                    snapshot: &snapshot,
                };
                service::put(store, project, revision, entry, true).map_err(Failure::from)
            }
            Err(failure) => Err(failure),
        };
        let key = (project, label.to_owned());
        match &result {
            Ok(_) => {
                self.active().failures.remove(&key);
            }
            Err(failure) if failure.code != Code::Flow(Problem::Cancelled) => {
                self.active().failures.insert(key, failure.clone());
            }
            Err(_) => {}
        }
        result
    }

    /// The service itself, or single tools by the service's own names. Nothing is started.
    /// With `common`, the switch is the mark of a tool that should always be offered.
    #[allow(clippy::too_many_arguments)]
    pub fn switch(
        &self,
        store: &Store,
        project: Uuid,
        revision: &str,
        label: &str,
        enabled: bool,
        tool: Option<&str>,
        common: bool,
    ) -> Result<Revision> {
        let (config, _) = service::load(store, project)?;
        let state = config.state.get(label).ok_or(Fault::Missing)?;
        let mut marked = state.common.clone();
        let mut disabled = state.disabled.clone();
        let mut service_on = state.enabled;
        if let Some(tool) = tool {
            let known = service::snapshot(store, project, &config, label)?
                .is_some_and(|s| s.tools.iter().any(|t| t.name == tool));
            if !known {
                return Err(Fault::Missing.into());
            }
            let list = if common { &mut marked } else { &mut disabled };
            list.retain(|name| name != tool);
            if enabled == common {
                list.push(tool.to_owned());
            }
        } else {
            service_on = enabled;
        }
        Ok(service::set_state(
            store, project, revision, label, service_on, disabled, marked,
        )?)
    }

    /// Whether one chat area gets this service.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        &self,
        store: &Store,
        project: Uuid,
        revision: &str,
        label: &str,
        area: Area,
        enabled: bool,
    ) -> Result<Revision> {
        Ok(service::set_area(
            store, project, revision, label, area, enabled,
        )?)
    }

    /// Add the same configuration to another open workspace. It is tested there like a new
    /// one: relative paths and access can differ.
    #[allow(clippy::too_many_arguments)]
    pub async fn copy(
        &self,
        store: &Store,
        setting: &Setting,
        project: Uuid,
        label: &str,
        target: Uuid,
        attempt: Uuid,
        progress: &(dyn Fn(Step) + Send + Sync),
    ) -> Result<Revision> {
        let (config, _) = service::load(store, project)?;
        let draft = Draft {
            label: label.to_owned(),
            content: find(&config, label)?.to_owned(),
            preset: preset_of(config.state.get(label).and_then(|s| s.preset.as_deref())),
            replace: false,
        };
        drop(config);
        let (_, revision) = service::load(store, target)?;
        self.save(store, setting, target, attempt, &revision, draft, progress)
            .await
    }

    /// Configuration first, then snapshot and logs.
    pub fn remove(
        &self,
        store: &Store,
        project: Uuid,
        revision: &str,
        label: &str,
    ) -> Result<Revision> {
        self.not_testing(project, label)?;
        let saved = service::remove(store, project, revision, label)?;
        let _ = store.mcp_space(project, |space| space.clear_logs(label));
        self.active().failures.remove(&(project, label.to_owned()));
        Ok(saved)
    }

    pub fn clear_logs(&self, store: &Store, project: Uuid, label: &str) -> Result<()> {
        let (config, _) = service::load(store, project)?;
        find(&config, label)?;
        self.not_testing(project, label)?;
        store
            .mcp_space(project, |space| space.clear_logs(label))
            .and_then(|cleared| cleared)
            .map_err(|_| Fault::Storage)?;
        Ok(())
    }

    fn not_testing(&self, project: Uuid, label: &str) -> Result<()> {
        let active = self.active();
        let busy = active
            .running
            .values()
            .any(|(p, l, _)| *p == project && l == label);
        if busy {
            return Err(Failure::flow(Step::Check, Problem::Busy));
        }
        Ok(())
    }

    /// After the user confirmed it. Refused while the configuration is still usable.
    pub fn reset(&self, store: &Store, project: Uuid) -> Result<()> {
        Ok(service::reset(store, project)?)
    }

    /// Takes effect until saving begins. The save then reports the cancellation itself.
    pub fn cancel(&self, attempt: Uuid) {
        if let Some((_, _, stop)) = self.active().running.get(&attempt) {
            stop.send_replace(Stop::Cancel);
        }
    }

    /// Called on the final exit. Waits briefly so that no service outlives the app.
    pub fn shutdown(&self) {
        let mut active = self.active();
        active.closed = true;
        for (_, _, stop) in active.running.values() {
            stop.send_replace(Stop::Exit);
        }
        let _ = self
            .idle
            .wait_timeout_while(active, Duration::from_secs(5), |a| !a.running.is_empty());
    }
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
