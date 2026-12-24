//! One local service over newline-delimited JSON-RPC. Output is read for as long as the
//! process lives, so an idle service can log, ping or exit without blocking anything.
use super::Issue;
use crate::runtime::launch::{Launched, spawn_owned};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    process::Command,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU8, Ordering::SeqCst},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

pub(super) const FRAME: usize = 4 * 1024 * 1024;
/// Output that answers no request: logs, notifications and requests from the service.
const NOISE: usize = 16 * 1024 * 1024;
const WINDOW: Duration = Duration::from_secs(10);
const DIAGNOSTIC: usize = 32 * 1024;
const QUEUE: usize = 64;

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A JSON-RPC error is a reply. The service received and refused the request.
#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Result(Value),
    Error { code: i64, message: String },
}
type Waiter = oneshot::Sender<Result<Reply, Issue>>;

const QUEUED: u8 = 0;
const WRITING: u8 = 1;
const ABANDONED: u8 = 2;

struct Outgoing {
    line: Vec<u8>,
    /// Decides once whether a request was withdrawn or may have reached the service.
    phase: Option<Arc<AtomicU8>>,
}

#[derive(Default)]
struct State {
    next: u64,
    waiting: HashMap<u64, Waiter>,
    ended: Option<Issue>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    tools_changed: AtomicBool,
    /// The writer stops at its next item and closes the service's stdin.
    stopping: AtomicBool,
    log: Mutex<Tail>,
}

impl Shared {
    /// The first reason wins. Every waiter learns that no reply will come.
    fn end(&self, issue: Issue) {
        let waiting = {
            let mut state = locked(&self.state);
            state.ended.get_or_insert(issue);
            std::mem::take(&mut state.waiting)
        };
        for waiter in waiting.into_values() {
            let _ = waiter.send(Err(issue));
        }
    }
}

/// Raw recent output. It stays in memory; only redacted() may leave this module.
#[derive(Default)]
struct Tail {
    bytes: VecDeque<u8>,
    cut: bool,
}

impl Tail {
    fn push(&mut self, data: &[u8]) {
        self.bytes.extend(data);
        let extra = self.bytes.len().saturating_sub(2 * DIAGNOSTIC);
        if extra > 0 {
            self.bytes.drain(..extra);
            self.cut = true;
        }
    }

    fn redacted(&self, secrets: &[String]) -> String {
        let bytes: Vec<u8> = self.bytes.iter().copied().collect();
        let mut text = String::from_utf8_lossy(&bytes).into_owned();
        for secret in secrets {
            text = text.replace(secret, "[redacted]");
        }
        if self.cut {
            // The oldest bytes may hold the end of a value whose start is already gone.
            let longest = secrets.first().map_or(0, String::len);
            let from = (longest..=text.len())
                .find(|i| text.is_char_boundary(*i))
                .unwrap_or(text.len());
            text.drain(..from);
        }
        let mut plain = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                // Drop terminal colour sequences such as ESC [ 31 m.
                if chars.next_if_eq(&'[').is_some() {
                    while chars
                        .next_if(|c| !('\u{40}'..='\u{7e}').contains(c))
                        .is_some()
                    {}
                    chars.next();
                }
            } else if c == '\n' || c == '\t' || !c.is_control() {
                plain.push(c);
            }
        }
        let start = plain.len().saturating_sub(DIAGNOSTIC);
        let start = (start..=plain.len())
            .find(|i| plain.is_char_boundary(*i))
            .unwrap_or(plain.len());
        plain.split_off(start)
    }
}

/// Text from a service, ready for the tool details: no configured values or control codes.
pub(super) fn redact(text: &str, secrets: &[String]) -> String {
    let mut tail = Tail::default();
    tail.push(text.as_bytes());
    tail.redacted(secrets)
}

pub(crate) struct Connection {
    shared: Arc<Shared>,
    output: mpsc::SyncSender<Outgoing>,
    process: Mutex<Option<Launched>>,
    secrets: Vec<String>,
}

/// An issued request. Dropping it withdraws the request if it has not been written yet.
pub(crate) struct Pending {
    pub id: u64,
    phase: Arc<AtomicU8>,
    reply: oneshot::Receiver<Result<Reply, Issue>>,
    shared: Arc<Shared>,
}

impl Pending {
    pub(crate) async fn reply(&mut self) -> Result<Reply, Issue> {
        (&mut self.reply).await.unwrap_or(Err(Issue::Exited))
    }

    /// True means the request will never be sent. False means it may have been received.
    pub(crate) fn withdraw(&self) -> bool {
        self.phase
            .compare_exchange(QUEUED, ABANDONED, SeqCst, SeqCst)
            .is_ok()
            || self.phase.load(SeqCst) == ABANDONED
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.withdraw();
        locked(&self.shared.state).waiting.remove(&self.id);
    }
}

impl Connection {
    /// The command already carries its directory, environment and a piped stderr.
    pub(crate) fn start(cmd: Command, secrets: Vec<String>) -> Result<Self, Issue> {
        let mut process = spawn_owned(cmd).map_err(|_| Issue::Start)?;
        let (mut stdin, stdout) = process.pipes().map_err(|_| Issue::Start)?;
        let stderr = process.stderr().ok_or(Issue::Start)?;
        let shared = Arc::new(Shared::default());
        let (output, queue) = mpsc::sync_channel::<Outgoing>(QUEUE);
        let writer = shared.clone();
        spawn_worker("mcp-write", move || {
            for item in queue {
                if writer.stopping.load(SeqCst) {
                    break;
                }
                if item.phase.is_some_and(|phase| {
                    phase
                        .compare_exchange(QUEUED, WRITING, SeqCst, SeqCst)
                        .is_err()
                }) {
                    continue;
                }
                if stdin
                    .write_all(&item.line)
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    writer.end(Issue::Exited);
                    break;
                }
            }
        })?;
        let errors = shared.clone();
        spawn_worker("mcp-stderr", move || {
            let mut stderr = stderr;
            let mut buffer = [0; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut buffer) {
                locked(&errors.log).push(&buffer[..n]);
            }
        })?;
        let reader = shared.clone();
        let answers = output.clone();
        spawn_worker("mcp-read", move || {
            let issue = read(BufReader::new(stdout), &reader, &answers);
            reader.end(issue);
        })?;
        Ok(Self {
            shared,
            output,
            process: Mutex::new(Some(process)),
            secrets,
        })
    }

    /// Reserve an ID and queue one request. Nothing here waits for the service.
    pub(crate) fn request(&self, method: &str, params: Value) -> Result<Pending, Issue> {
        let (send, reply) = oneshot::channel();
        let phase = Arc::new(AtomicU8::new(QUEUED));
        let id = {
            let mut state = locked(&self.shared.state);
            if let Some(issue) = state.ended {
                return Err(issue);
            }
            state.next += 1;
            let id = state.next;
            state.waiting.insert(id, send);
            id
        };
        let pending = Pending {
            id,
            phase: phase.clone(),
            reply,
            shared: self.shared.clone(),
        };
        self.send(
            &json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            Some(phase),
        )?;
        Ok(pending)
    }

    pub(crate) fn notify(&self, method: &str, params: Value) -> Result<(), Issue> {
        if let Some(issue) = self.ended() {
            return Err(issue);
        }
        self.send(
            &json!({"jsonrpc":"2.0","method":method,"params":params}),
            None,
        )
    }

    fn send(&self, frame: &Value, phase: Option<Arc<AtomicU8>>) -> Result<(), Issue> {
        self.output
            .try_send(outgoing(frame, phase))
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => Issue::Busy,
                mpsc::TrySendError::Disconnected(_) => self.ended().unwrap_or(Issue::Exited),
            })
    }

    pub(crate) fn ended(&self) -> Option<Issue> {
        locked(&self.shared.state).ended
    }

    pub(crate) fn group(&self) -> Option<u32> {
        locked(&self.process).as_ref().map(Launched::id)
    }

    /// Read and clear the service's notice that its tool list is out of date.
    pub(crate) fn take_tools_changed(&self) -> bool {
        self.shared.tools_changed.swap(false, SeqCst)
    }

    /// The last 32 KiB of error output and stray stdout lines, without configured values.
    pub(crate) fn diagnostic(&self) -> String {
        locked(&self.shared.log).redacted(&self.secrets)
    }

    pub(super) fn secrets(&self) -> &[String] {
        &self.secrets
    }

    /// Close stdin, then SIGTERM, then end the whole group. Blocking: call it from a
    /// worker thread. After an error the handle is kept, so the close can be repeated.
    pub(crate) fn close(&self, grace: Duration) -> std::io::Result<()> {
        self.shared.end(Issue::Closed);
        self.shared.stopping.store(true, SeqCst);
        // Wake an idle writer. A full queue means it is awake already.
        let _ = self.output.try_send(outgoing(&Value::Null, None));
        let mut slot = locked(&self.process);
        let Some(process) = slot.as_mut() else {
            return Ok(());
        };
        if !settled(process, grace) {
            process.request_stop();
            if cfg!(target_os = "macos") {
                settled(process, grace);
            }
        }
        process.reap(Instant::now() + Duration::from_secs(2))?;
        *slot = None;
        Ok(())
    }
}

impl Drop for Connection {
    /// Launched ends the group immediately if nobody closed the service in order.
    fn drop(&mut self) {
        self.shared.end(Issue::Closed);
        self.shared.stopping.store(true, SeqCst);
        let _ = self.output.try_send(outgoing(&Value::Null, None));
    }
}

fn settled(process: &mut Launched, limit: Duration) -> bool {
    let until = Instant::now() + limit;
    loop {
        if process.finished() {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

fn outgoing(frame: &Value, phase: Option<Arc<AtomicU8>>) -> Outgoing {
    let mut line = frame.to_string().into_bytes();
    line.push(b'\n');
    Outgoing { line, phase }
}

fn spawn_worker(name: &str, run: impl FnOnce() + Send + 'static) -> Result<(), Issue> {
    thread::Builder::new()
        .name(name.into())
        .spawn(run)
        .map(|_| ())
        .map_err(|_| Issue::Start)
}

/// Returns only when the connection can no longer be used.
fn read(mut output: impl BufRead, shared: &Shared, answers: &mpsc::SyncSender<Outgoing>) -> Issue {
    let mut line = Vec::new();
    let mut noise = 0;
    let mut since = Instant::now();
    loop {
        line.clear();
        match output
            .by_ref()
            .take(FRAME as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => return Issue::Exited,
            Ok(_) if line.len() > FRAME => return Issue::Protocol,
            Ok(_) => {}
        }
        let answered = match serde_json::from_slice::<Value>(&line) {
            // 2025-03-26 services may group several messages in one array.
            Ok(Value::Array(frames)) => {
                let mut any = false;
                for frame in frames {
                    any |= receive(frame, shared, answers);
                }
                any
            }
            Ok(frame @ Value::Object(_)) => receive(frame, shared, answers),
            _ => {
                locked(&shared.log).push(&line);
                false
            }
        };
        if !answered {
            if since.elapsed() > WINDOW {
                since = Instant::now();
                noise = 0;
            }
            noise += line.len();
            if noise > NOISE {
                return Issue::Protocol;
            }
        }
    }
}

/// Exactly one of result and error, for a frame whose ID has already been matched.
pub(super) fn outcome(mut frame: Value) -> Result<Reply, Issue> {
    let error = frame["error"].take();
    let result = frame["result"].take();
    if frame["jsonrpc"] != "2.0" || error.is_null() == result.is_null() {
        Err(Issue::Protocol)
    } else if error.is_null() {
        Ok(Reply::Result(result))
    } else {
        Ok(Reply::Error {
            code: error["code"].as_i64().unwrap_or_default(),
            message: error["message"].as_str().unwrap_or_default().to_owned(),
        })
    }
}

/// Files, sampling and user input are never offered to a service.
pub(super) fn answer(method: &str, id: &Value) -> Value {
    if method == "ping" {
        json!({"jsonrpc":"2.0","id":id,"result":{}})
    } else {
        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not supported"}})
    }
}

/// True when the frame completed one of our requests.
fn receive(frame: Value, shared: &Shared, answers: &mpsc::SyncSender<Outgoing>) -> bool {
    if let Some(method) = frame["method"].as_str() {
        if let Some(id) = frame.get("id").filter(|id| !id.is_null()) {
            let reply = answer(method, id);
            let _ = answers.try_send(outgoing(&reply, None));
        } else if method == "notifications/tools/list_changed" {
            shared.tools_changed.store(true, SeqCst);
        }
        return false;
    }
    let Some(waiter) = frame["id"]
        .as_u64()
        .and_then(|id| locked(&shared.state).waiting.remove(&id))
    else {
        return false; // a late reply to a withdrawn request, or an ID we never issued
    };
    let _ = waiter.send(outcome(frame));
    true
}

#[cfg(test)]
pub(super) mod tests;
