//! Runs tool calls outside every chat lock. It has a runtime of its own: the relay's runtimes
//! end with their CLI, and a call that has been sent must not disappear with them.
use super::{
    Issue,
    catalog::Target,
    client::Client,
    definition::Definition,
    manage::{self, Code, Job, Problem, Setting},
    pool::{Instance, Key, Lease, Plan, Pool, content_digest, locked},
    receipts,
    result::{NOTICE, Output, render},
    service::{self, Fault},
    snapshot::{Check, Snapshot},
};
use crate::storage::{Area, Store};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::watch};
use uuid::Uuid;

const DOWNLOAD: Duration = Duration::from_secs(180);
const START: Duration = Duration::from_secs(15);
const REMOTE: Duration = Duration::from_secs(60);
const LOCAL: Duration = Duration::from_secs(120);
/// How often idle instances are looked at. One may live this much longer than 30 minutes.
const SWEEP: Duration = Duration::from_secs(5);
/// Closing takes up to four seconds for a service that ignores every request to end.
const SETTLE: Duration = Duration::from_secs(5);

const WAITING: u8 = 0;
const SENT: u8 = 1;
const CANCELLED: u8 = 2;

/// Decides once whether a call was sent before it was cancelled. Shared by the area that
/// stops a call and the manager that sends it, so both always give the same answer.
pub(crate) struct Flight {
    stage: AtomicU8,
    stop: watch::Sender<bool>,
}

impl Default for Flight {
    fn default() -> Self {
        Self {
            stage: AtomicU8::new(WAITING),
            stop: watch::channel(false).0,
        }
    }
}

impl Flight {
    /// True if the request has been sent. Otherwise it never will be.
    pub(crate) fn cancel(&self) -> bool {
        let stage = self
            .stage
            .compare_exchange(WAITING, CANCELLED, SeqCst, SeqCst);
        self.stop.send_replace(true);
        stage == Err(SENT)
    }

    fn send(&self) -> bool {
        self.stage
            .compare_exchange(WAITING, SENT, SeqCst, SeqCst)
            .is_ok()
    }
}

pub(crate) struct Call {
    /// The model's ID of this call, also in the conversation's history.
    pub id: String,
    pub flight: Arc<Flight>,
    pub conversation: receipts::Conversation,
    pub store: Store,
    pub project: Uuid,
    pub area: Area,
    pub target: Target,
    /// Converted and checked. Exactly this is sent.
    pub arguments: Value,
    pub setting: Setting,
    /// Asked again right before sending: the same turn is still running and not stopped.
    pub live: Box<dyn Fn() -> bool + Send + Sync>,
    /// Told while the call waits for a free place, and when that is over.
    pub waiting: Box<dyn Fn(bool) + Send + Sync>,
}

/// The difference between the last two decides whether repeating a call is safe.
#[derive(Debug, PartialEq)]
pub(crate) enum Outcome {
    /// The service answered, possibly with an error of its own.
    Done(Output),
    /// Nothing was sent to the service.
    NotRun(String),
    /// The request was sent, but there is no answer.
    Unknown,
}

impl Outcome {
    pub(crate) fn output(self) -> Output {
        match self {
            // Rows and pages can contain text that is written to steer the model.
            Self::Done(mut output) => {
                output.text.insert_str(0, NOTICE);
                output
            }
            Self::NotRun(reason) => Output::text(format!("Not run. {reason}"), true),
            Self::Unknown => Output::text(receipts::UNKNOWN.into(), true),
        }
    }
}

#[derive(Default)]
pub(crate) struct Manager {
    host: Mutex<Option<Handle>>,
    pool: Arc<Pool>,
}

impl Manager {
    /// No thread and no process until the first call.
    fn host(&self) -> Option<Handle> {
        let mut host = locked(&self.host);
        if *self.pool.stop.borrow() {
            return None;
        }
        if let Some(handle) = &*host {
            return Some(handle.clone());
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        let handle = runtime.handle().clone();
        let pool = self.pool.clone();
        std::thread::Builder::new()
            .name("mcp-manager".into())
            .spawn(move || {
                runtime.block_on(async {
                    let mut stop = pool.stop.subscribe();
                    loop {
                        tokio::select! {
                            _ = stop.wait_for(|stop| *stop) => break,
                            () = tokio::time::sleep(SWEEP) => pool.sweep(),
                        }
                    }
                    let until = Instant::now() + SETTLE;
                    while pool.busy() > 0 && Instant::now() < until {
                        // Again each time: a call may just have given its instance back.
                        pool.retire(|_| true);
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                });
                runtime.shutdown_background();
            })
            .ok()?;
        *host = Some(handle.clone());
        Some(handle)
    }

    /// Returns at once. `cancel` ends with the turn, the call's flight with this call. `done`
    /// receives the outcome after the instance is free for the next call. False means that the
    /// app is quitting and nothing will run.
    pub(crate) fn submit<F>(
        &self,
        call: Call,
        cancel: watch::Receiver<bool>,
        done: impl FnOnce(Outcome) -> F + Send + 'static,
    ) -> bool
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let Some(host) = self.host() else {
            return false;
        };
        let (pool, ticket) = (self.pool.clone(), self.pool.ticket());
        host.spawn(async move {
            let mut lease = None;
            let outcome = attend(&pool, &call, cancel, &mut lease).await;
            if let Some(mut lease) = lease {
                // Whatever an unanswered call is still doing ends with its process.
                lease.broken |= outcome == Outcome::Unknown;
                pool.release(lease);
            }
            done(outcome).await;
            drop(ticket);
        });
        true
    }

    /// Close matching instances without waiting for them.
    fn retire(&self, matches: impl Fn(&Key) -> bool + Send + 'static) {
        // Without a host nothing was ever started.
        if let Some(host) = locked(&self.host).clone() {
            let pool = self.pool.clone();
            host.spawn(async move { pool.retire(matches) });
        }
    }

    pub(crate) fn instances(&self, project: Uuid) -> Vec<Instance> {
        self.pool.instances(project)
    }

    /// False if a call is running and the user has not confirmed that its result is lost.
    pub(crate) async fn close(
        &self,
        project: Uuid,
        area: Area,
        label: String,
        force: bool,
    ) -> bool {
        let Some(host) = locked(&self.host).clone() else {
            return true;
        };
        let pool = self.pool.clone();
        host.spawn(async move { pool.close(project, area, &label, force) })
            .await
            .unwrap_or(true)
    }

    /// The app is quitting. Nothing that ends now may start another model request.
    pub(crate) fn stopping(&self) -> bool {
        *self.pool.stop.borrow()
    }

    pub(crate) fn close_project(&self, project: Uuid) {
        self.retire(move |key| key.project == project);
    }

    /// After a reset or a switch, instances of the previous conversation are of no use.
    pub(crate) fn keep_conversation(
        &self,
        project: Uuid,
        area: Area,
        conversation: receipts::Conversation,
    ) {
        self.retire(move |key| {
            (key.project, key.area) == (project, area) && key.conversation != conversation
        });
    }

    /// After a change in the settings: close services that are gone, switched off or edited.
    pub(crate) fn reload(&self, store: &Store, project: Uuid) {
        let current: HashMap<String, ([u8; 32], Vec<Area>)> = match service::load(store, project) {
            Ok((config, _)) => config
                .servers
                .iter()
                .filter(|(label, _)| config.state.get(*label).is_some_and(|s| s.enabled))
                .map(|(label, content)| {
                    let off = config.state[label].off.clone();
                    (label.clone(), (content_digest(content.get()), off))
                })
                .collect(),
            // Says nothing about the settings. Calls are refused until it is unlocked.
            Err(Fault::Locked) => return,
            Err(_) => HashMap::new(),
        };
        self.retire(move |key| {
            key.project == project
                && current
                    .get(&key.label)
                    .is_none_or(|(content, off)| *content != key.content || off.contains(&key.area))
        });
    }

    /// Final: ends every running service and refuses new calls. The time for this is separate
    /// from what the CLI processes get.
    pub(crate) fn shutdown(&self) {
        {
            let _host = locked(&self.host);
            self.pool.stop.send_replace(true);
        }
        self.pool.wait_quiet(SETTLE);
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        self.pool.stop.send_replace(true);
    }
}

async fn attend(
    pool: &Arc<Pool>,
    call: &Call,
    mut cancel: watch::Receiver<bool>,
    lease: &mut Option<Lease>,
) -> Outcome {
    let mut stopped = call.flight.stop.subscribe();
    let mut stop = pool.stop.subscribe();
    let work = async {
        perform(pool, call, lease)
            .await
            .unwrap_or_else(Outcome::NotRun)
    };
    tokio::select! {
        biased;
        _ = cancel.wait_for(|cancel| *cancel) => {}
        _ = stopped.wait_for(|stop| *stop) => {}
        _ = stop.wait_for(|stop| *stop) => {}
        outcome = work => return outcome,
    }
    if call.flight.cancel() {
        Outcome::Unknown
    } else {
        Outcome::NotRun("The call was cancelled.".into())
    }
}

/// The saved configuration, if this exact tool may still be used.
fn permitted(call: &Call) -> Result<(String, Snapshot), String> {
    let gone = || "The tool has been switched off or changed. Use only the tools listed now.";
    let target = &call.target;
    let (config, _) = service::load(&call.store, call.project).map_err(|fault| match fault {
        Fault::Locked => "The credential vault is locked. The user has to unlock it.",
        _ => "The tool configuration cannot be read.",
    })?;
    let state = config.state.get(&target.label).ok_or_else(gone)?;
    if !state.enabled
        || state.tools != target.saved
        || state.disabled.contains(&target.tool)
        || state.off.contains(&call.area)
    {
        return Err(gone().into());
    }
    let snapshot = service::snapshot(&call.store, call.project, &config, &target.label)
        .ok()
        .flatten()
        .ok_or_else(gone)?;
    let content = config.servers.get(&target.label).ok_or_else(gone)?;
    Ok((content.get().to_owned(), snapshot))
}

fn explain(code: Code) -> &'static str {
    match code {
        Code::Transport(issue) => match issue {
            Issue::Tools => "The private Node.js tools are missing.",
            Issue::Executable => "The configured MCP program was not found or is not executable.",
            Issue::Offline => "The service address cannot be reached.",
            Issue::Timeout => "The service did not start in time.",
            Issue::Denied => "The service rejected the access token.",
            Issue::Exited => "The service ended while starting.",
            Issue::Version => "The service uses an unsupported protocol version.",
            Issue::Busy => "The service is not accepting requests.",
            Issue::SessionExpired => "The session with the service has expired.",
            _ => "The service could not be started.",
        },
        Code::Flow(Problem::Package) => "The download source does not offer this package.",
        _ => "The service could not be started.",
    }
}

fn limit(definition: &Definition) -> Duration {
    match definition {
        Definition::Remote { .. } => REMOTE,
        // The SSH package allows commands of up to an hour and reports its own timeout.
        Definition::Local { env, .. } => env
            .get("SSH_COMMAND_TIMEOUT_MS")
            .and_then(|text| text.trim().parse().ok())
            .map(|ms: u64| Duration::from_millis(ms.min(3_600_000)) + Duration::from_secs(10))
            .map_or(LOCAL, |limit| limit.max(LOCAL)),
    }
}

/// Handshake and tool list of a new instance.
pub(super) async fn open(
    client: &mut Client,
    label: &str,
    download: bool,
) -> Result<Snapshot, String> {
    let started = client
        .connect(if download { DOWNLOAD } else { START })
        .await;
    let offers = match started {
        Ok(()) => Snapshot::capture(client, label, START).await,
        Err(issue) => Err(issue),
    };
    match offers {
        Ok(offers) => Ok(offers),
        Err(issue) => {
            if issue == Issue::Exited {
                // The reason may still be on its way through the pipe.
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            let log: String = client.diagnostic().chars().take(1000).collect();
            let reason = explain(Code::Transport(issue));
            Err(if log.is_empty() {
                reason.into()
            } else {
                format!("{reason}\n{log}")
            })
        }
    }
}

/// The start outlives a cancelled call if others wait for it, so it owns all it needs.
fn plan(call: &Call, definition: &Definition, content: String) -> Plan {
    let (store, project) = (call.store.clone(), call.project);
    let (label, setting) = (call.target.label.clone(), call.setting.clone());
    Plan {
        local: match definition {
            Definition::Local { runner, .. } => Some(runner.clone()),
            Definition::Remote { .. } => None,
        },
        label: label.clone(),
        start: Box::new(move || {
            let definition = Definition::parse(&content, None)
                .map_err(|_| "The tool configuration is not usable.")?;
            let job = Job {
                store: &store,
                project,
                label: &label,
                definition: &definition,
                preset: None,
                setting: &setting,
                refresh: false,
            };
            manage::open_transport(&job)
                .map(Client::new)
                .map_err(|failure| explain(failure.code).into())
        }),
    }
}

/// Waiting for a place can take as long as the calls of others. Say so on the card.
async fn leased(pool: &Arc<Pool>, call: &Call, key: Key, plan: Plan) -> Result<Lease, String> {
    let mut lease = std::pin::pin!(pool.lease(key.clone(), plan));
    let mut told = false;
    let result = loop {
        tokio::select! {
            result = &mut lease => break result,
            () = tokio::time::sleep(Duration::from_millis(300)) => {
                let now = pool.waiting(&key);
                if now != told {
                    told = now;
                    (call.waiting)(now);
                }
            }
        }
    };
    if told {
        (call.waiting)(false);
    }
    result
}

/// An error means that nothing was sent.
async fn perform(
    pool: &Arc<Pool>,
    call: &Call,
    slot: &mut Option<Lease>,
) -> Result<Outcome, String> {
    let target = &call.target;
    let (content, saved) = permitted(call)?;
    let definition =
        Definition::parse(&content, None).map_err(|_| "The tool configuration is not usable.")?;
    let key = Key {
        project: call.project,
        area: call.area,
        conversation: call.conversation,
        label: target.label.clone(),
        content: content_digest(&content),
    };
    let plan = plan(call, &definition, content);
    let lease = slot.insert(leased(pool, call, key, plan).await?);
    let Some(running) = &lease.content.running else {
        return Err("The service could not be started.".into());
    };
    let fresh = &running.offers;
    if saved.check(fresh, &target.tool) != Check::Same {
        // The next message offers the current definition.
        let _ = service::renew(
            &call.store,
            call.project,
            &target.label,
            &target.saved,
            fresh,
        );
        return Err(
            "The service has changed this tool since it was listed. Its new definition is available with the next message."
                .into(),
        );
    }
    // Starting may have taken minutes. Everything is checked again before anything is sent.
    permitted(call)?;
    if !(call.live)() {
        return Err("The call was cancelled.".into());
    }
    // Saved first: after a crash at any later point the call counts as possibly done.
    if !receipts::begin(
        &call.store,
        call.project,
        &call.id,
        target,
        call.conversation,
    ) {
        return Err("The call could not be recorded, so it was not sent.".into());
    }
    let forget = || receipts::settle(&call.store, call.project, &[call.id.clone()].into());
    if !call.flight.send() {
        forget();
        return Err("The call was cancelled.".into());
    }
    let params = json!({"name":target.tool,"arguments":call.arguments});
    let mut ended = lease.slot.ended.subscribe();
    let reply = tokio::select! {
        _ = ended.wait_for(|ended| *ended) => return Ok(Outcome::Unknown),
        reply = running.client.request("tools/call", params, limit(&definition)) => reply,
    };
    // After a transport error the next call starts over.
    lease.broken = reply.is_err();
    Ok(match reply {
        // Images are decoded to check them, which must not hold up other calls.
        Ok(reply) => tokio::task::spawn_blocking(move || render(reply))
            .await
            .ok()
            .and_then(Result::ok)
            .map_or(Outcome::Unknown, Outcome::Done),
        // These say for certain that the service did not take the request.
        Err(
            issue @ (Issue::Busy
            | Issue::Offline
            | Issue::Denied
            | Issue::SessionExpired
            | Issue::Closed),
        ) => {
            forget();
            Outcome::NotRun(explain(Code::Transport(issue)).into())
        }
        Err(_) => Outcome::Unknown,
    })
}

#[cfg(all(test, unix))]
mod tests;
