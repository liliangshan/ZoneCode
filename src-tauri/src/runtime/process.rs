//! Stream-json lifecycle. Each reader and writer holds only a weak reference to its original generation.
use super::{
    Failure, Instance, Key, Runtimes, Status,
    launch::{Launch, Launched, observed_cwd},
    locked,
};
use crate::providers::{BoundRequest, ModelRole};
use crate::storage::{Permission, Store};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use uuid::Uuid;

/// One shared budget for stopping the owned processes and both pipes on close.
pub(super) const REAP_LIMIT: Duration = Duration::from_secs(1);
/// A normal idle switch has its own transcript-flush budget before reap.
pub(super) const IDLE_GRACE: Duration = Duration::from_millis(1200);
/// Starts only on observed leader death. A live turn has no drain timer.
pub(super) const EXIT_DRAIN: Duration = Duration::from_millis(350);

/// Owned OS handle, private input pipe and stream-specific protocol state.
pub(super) struct Process {
    child: Launched,
    workers: Vec<JoinHandle<()>>,
    pub(super) input: SyncSender<(Value, Option<super::Execution>)>,
    pub(super) session: Uuid,
    pub(super) queue_id: Uuid,
    request: String,
    cwd: PathBuf,
    watchdog: Option<mpsc::Sender<()>>,
    results: HashSet<Uuid>,
    // Only a successful CLI control response may change the last confirmed mode.
    mode: Option<Permission>,
    switching: Option<ModeChange>,
}

impl Process {
    pub(super) fn changing_mode(&self) -> bool {
        self.switching.is_some()
    }
}

struct ModeChange {
    id: Uuid,
    mode: Permission,
    ack: mpsc::Sender<()>,
}

impl ModeChange {
    fn accepts(&self, response: &Value) -> bool {
        response["request_id"] == self.id.to_string()
            && response["subtype"] == "success"
            && response["response"]["mode"] == json!(self.mode)
    }
}

#[cfg(test)]
#[test]
fn mode_change_requires_the_exact_confirmation() {
    let change = ModeChange {
        id: Uuid::new_v4(),
        mode: Permission::AcceptEdits,
        ack: mpsc::channel().0,
    };
    let mut reply =
        json!({"request_id":change.id,"subtype":"success","response":{"mode":"acceptEdits"}});
    assert!(change.accepts(&reply));
    reply["request_id"] = json!(Uuid::new_v4());
    assert!(!change.accepts(&reply));
    reply["request_id"] = json!(change.id);
    reply["subtype"] = json!("error");
    assert!(!change.accepts(&reply));
    reply["subtype"] = json!("success");
    reply["response"]["mode"] = json!("bypassPermissions");
    assert!(!change.accepts(&reply));
    reply["response"] = json!({});
    assert!(!change.accepts(&reply));
}

/// The input worker is the only writer. Serialize a permission change directly
/// before the next turn and wait for its exact response without holding the slot.
fn switch_before_send(
    slot: &Mutex<Instance>,
    generation: u64,
    execution: &Value,
    stdin: &mut impl Write,
) -> Result<bool, Failure> {
    let (id, mode, rx) = {
        let mut area = locked(slot);
        if area.state.generation != generation
            || area.draining()
            || area.state.status != Status::Running
            || area.current.is_none_or(|id| execution != &id.to_string())
        {
            return Ok(false);
        }
        let mode = if area.stream.as_ref().ok_or(Failure::Protocol)?.full_access {
            Permission::BypassPermissions
        } else {
            Permission::AcceptEdits
        };
        let process = area.process.as_mut().ok_or(Failure::Exited)?;
        if process.mode.is_none() || process.mode == Some(mode) {
            return Ok(true);
        }
        let id = Uuid::new_v4();
        let (ack, rx) = mpsc::channel();
        process.switching = Some(ModeChange { id, mode, ack });
        (id, mode, rx)
    };
    let frame = json!({"type":"control_request","request_id":id,
        "request":{"subtype":"set_permission_mode","mode":mode}});
    writeln!(stdin, "{frame}")
        .and_then(|_| stdin.flush())
        .map_err(|_| Failure::Exited)?;
    #[cfg(test)]
    {
        locked(slot).flushed[1] += 1;
    }
    rx.recv_timeout(Duration::from_secs(4))
        .map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => Failure::Timeout,
            mpsc::RecvTimeoutError::Disconnected => Failure::Handshake,
        })?;
    let area = locked(slot);
    Ok(area.state.generation == generation
        && !area.draining()
        && area.state.status == Status::Running
        && area.current.is_some_and(|id| execution == &id.to_string())
        && area.process.as_ref().is_some_and(|p| p.mode == Some(mode)))
}

impl Drop for Process {
    /// Last-resort cleanup only. A failed slot retains the join handles for
    /// explicit retirement; Drop itself must never join a pipe worker.
    fn drop(&mut self) {
        self.watchdog.take();
        // Launched owns the last-resort OS cleanup, including before attach.
    }
}

/// Limit a single line before allocating it. A torn frame or closed pipe is not a successful result.
fn frame(reader: &mut impl BufRead) -> Result<Value, Failure> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let mut bytes = Vec::new();
    let size = Read::by_ref(reader)
        .take(LIMIT)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| Failure::Exited)?;
    if size == 0 {
        return Err(Failure::Exited);
    }
    if bytes.last() != Some(&b'\n') {
        return Err(Failure::Protocol);
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| Failure::Protocol)?;
    if !data["type"].is_string() {
        return Err(Failure::Protocol);
    }
    Ok(data)
}

impl Process {
    /// Start dedicated pipe workers and an initialization deadline before placing the single control request.
    pub(super) fn attach(
        child: Launched,
        plan: &Launch<'_>,
        owner: &Arc<Mutex<Instance>>,
        instance: &mut Instance,
        timeout: Duration,
        guard: &super::StartGuard<'_>,
    ) -> Result<(), Failure> {
        let generation = instance.state.generation;
        // Reserve space for an immediate interrupt behind the admitted user frame. Both writes must
        // reach the same pipe in FIFO order even if its writer has not yet been scheduled.
        let (input, messages) = mpsc::sync_channel::<(Value, Option<super::Execution>)>(16);
        let (cancel, deadline) = mpsc::channel();
        // Put even a just-created child under the private start guard before the
        // first fallible handoff. No pipe or initialize frame after invalidation.
        let external = instance.external.is_some();
        let process = instance.process.insert(Self {
            child,
            workers: Vec::with_capacity(3),
            input,
            session: plan.session,
            queue_id: instance.state.conversation_id.ok_or(Failure::Preparation)?,
            request: Uuid::new_v4().to_string(),
            cwd: plan.cwd.to_owned(),
            watchdog: Some(cancel),
            results: HashSet::new(),
            mode: plan.program.map(|_| plan.permission),
            switching: None,
        });
        guard.check_spawn()?;
        let (mut stdin, stdout) = process.child.pipes()?;
        let mut stdout = BufReader::new(stdout);
        let prefix = format!("{}-{generation}", plan.key.1.name());
        let weak = Arc::downgrade(owner);
        let writer = thread::Builder::new()
            .name(format!("{prefix}-input"))
            .spawn(move || {
                while let Ok((mut value, owner)) = messages.recv() {
                    // Never deliver a delayed answer or interrupt to a later turn on this reusable pipe.
                    if let Some(owner) = owner {
                        let Some(slot) = weak.upgrade() else { break };
                        #[cfg(test)]
                        if value["type"] == "control_request" {
                            let gate = locked(&slot).write_gate.take();
                            if let Some(gate) = gate {
                                let _ = gate.recv_timeout(Duration::from_secs(5));
                            }
                        }
                        if !locked(&slot).prepare_control_write(owner, &mut value) {
                            continue;
                        }
                    }
                    if owner.is_none() && value["type"] != "user" {
                        let Some(slot) = weak.upgrade() else { break };
                        let area = locked(&slot);
                        if area.draining() || !area.owns_pipe(generation) {
                            break;
                        }
                    }
                    if value["type"] == "user" {
                        let Some(slot) = weak.upgrade() else { break };
                        #[cfg(test)]
                        {
                            // Unlike write_gate, stop before any bytes of this user frame.
                            let gate = locked(&slot).before_user_write.take();
                            if let Some((entered, release)) = gate {
                                let _ = entered.send(());
                                if release.recv_timeout(Duration::from_secs(5)).is_err() {
                                    break;
                                }
                            }
                        }
                        // Wait for the CLI's mode acknowledgement outside the slot lock.
                        // No prompt, file or attachment is sent under a stale permission.
                        match switch_before_send(&slot, generation, &value["uuid"], &mut stdin) {
                            Ok(true) => (),
                            Ok(false) => continue,
                            Err(reason) => {
                                let mut area = locked(&slot);
                                if area.owns_pipe(generation) && !area.draining() {
                                    area.receive(generation, Err(reason));
                                }
                                break;
                            }
                        }
                    }
                    if serde_json::to_writer(&mut stdin, &value).is_err()
                        || stdin.write_all(b"\n").and_then(|_| stdin.flush()).is_err()
                    {
                        if let Some(slot) = weak.upgrade() {
                            let mut area = locked(&slot);
                            if area.owns_pipe(generation) && !area.draining() {
                                area.receive(generation, Err(Failure::Exited));
                            }
                        }
                        break;
                    }
                    #[cfg(test)]
                    if let Some(slot) = weak.upgrade() {
                        let mut area = locked(&slot);
                        match value["type"].as_str() {
                            Some("user") => area.flushed[0] += 1,
                            Some("control_request") => area.flushed[1] += 1,
                            Some("control_response") => {
                                area.flushed[2] += 1;
                                if let Some(tools) =
                                    value["response"]["response"]["mcp_response"]["result"]["tools"]
                                        .as_array()
                                {
                                    for tool in tools {
                                        area.sdk_lists_flushed[0] |=
                                            tool["name"] == crate::providers::images::GENERATE;
                                        area.sdk_lists_flushed[1] |=
                                            tool["name"] == super::task_mcp::CREATE;
                                    }
                                }
                            }
                            _ => (),
                        }
                    }
                    // A channel send is not a write. Publish written only after the original pipe has flushed.
                    if value["type"] == "control_response"
                        && let Some(owner) = owner
                        && let Some(slot) = weak.upgrade()
                    {
                        let mut area = locked(&slot);
                        if !area.owns_pipe(generation) {
                            break;
                        }
                        if area.control_written(owner, &value).is_err() {
                            area.fail(Failure::Preparation);
                            break;
                        }
                    }
                    if value["type"] == "user"
                        && let Some(slot) = weak.upgrade()
                    {
                        #[cfg(test)]
                        {
                            let gate = locked(&slot).write_gate.take();
                            if let Some(gate) = gate {
                                let _ = gate.recv_timeout(std::time::Duration::from_secs(5));
                            }
                        }
                        let mut area = locked(&slot);
                        if !area.owns_pipe(generation) {
                            break;
                        }
                        if area.written(&value["uuid"]).is_err() {
                            area.fail(Failure::Preparation);
                            break;
                        }
                    }
                }
            })
            .map_err(|_| Failure::Spawn)?;
        process.workers.push(writer);
        let weak = Arc::downgrade(owner);
        let reader = thread::Builder::new()
            .name(format!("{prefix}-output"))
            .spawn(move || {
                loop {
                    let event = frame(&mut stdout);
                    let Some(slot) = weak.upgrade() else { break };
                    let mut instance = locked(&slot);
                    #[cfg(all(test, target_os = "macos"))]
                    if let Ok(frame) = &event
                        && instance
                            .read_gate
                            .as_ref()
                            .is_some_and(|(kind, _)| frame["type"] == *kind)
                    {
                        let (_, gate) = instance.read_gate.take().unwrap();
                        drop(instance);
                        let _ = gate.recv_timeout(Duration::from_secs(5));
                        instance = locked(&slot);
                    }
                    if !instance.owns_pipe(generation) {
                        break;
                    }
                    instance.receive(generation, event);
                    if instance.process.is_none() {
                        break;
                    }
                }
            })
            .map_err(|_| Failure::Spawn)?;
        process.workers.push(reader);
        let weak = Arc::downgrade(owner);
        let watch = thread::Builder::new()
            .name(format!("{prefix}-watch"))
            .spawn(move || {
                let started = Instant::now();
                let mut initializing = true;
                // EOF alone cannot reveal death of a leader whose child inherited
                // stdout. Do not publish failure ahead of buffered results: close
                // the remaining writers, then let the reader consume through EOF.
                loop {
                    let poll = Duration::from_millis(100);
                    let wait = if initializing {
                        poll.min(timeout.saturating_sub(started.elapsed()))
                    } else {
                        poll
                    };
                    if deadline.recv_timeout(wait) != Err(mpsc::RecvTimeoutError::Timeout) {
                        break;
                    }
                    let Some(slot) = weak.upgrade() else { break };
                    let mut instance = locked(&slot);
                    if !instance.owns_pipe(generation) {
                        break;
                    }
                    initializing = instance.state.status == Status::Starting;
                    if initializing && started.elapsed() >= timeout {
                        instance.receive(generation, Err(Failure::Timeout));
                        break;
                    }
                    let Some(process) = instance.process.as_mut() else {
                        break;
                    };
                    match process.child.exited() {
                        Ok(false) => continue,
                        Ok(true) => {
                            // The slot is still the reader's, but never a new writer's.
                            // Only this confirmed exit starts the one-shot drain budget.
                            let seen = Instant::now();
                            let leader = process.child.id();
                            let _ = process.child.terminate();
                            process.close_input();
                            instance.exit_seen = Some(seen);
                            instance.state.execution_ready = false;
                            instance.state.pid = None;
                            // Keep the session binding for a buffered success. No
                            // relay call may acquire this turn after exit_seen.
                            instance.request.take();
                            drop(instance);
                            drop(slot);
                            if deadline.recv_timeout(EXIT_DRAIN.saturating_sub(seen.elapsed()))
                                != Err(mpsc::RecvTimeoutError::Timeout)
                            {
                                break;
                            }
                            let Some(slot) = weak.upgrade() else { break };
                            let mut area = locked(&slot);
                            if area.owns_pipe(generation)
                                && !area.retiring
                                && area.exit_seen == Some(seen)
                                && area
                                    .process
                                    .as_ref()
                                    .is_some_and(|p| p.child.id() == leader)
                            {
                                // fail only settles a still-active turn. A result drained
                                // by the original reader keeps its committed outcome.
                                area.fail(Failure::Exited);
                            }
                        }
                        Err(_) => instance.receive(generation, Err(Failure::Exited)),
                    }
                    break;
                }
            })
            .map_err(|_| Failure::Spawn)?;
        process.workers.push(watch);
        let mut init = json!({"subtype":"initialize"});
        if plan.program.is_some() {
            let mut servers = vec![
                "llsccaiImage",
                "llsccaiTask",
                crate::http_tool::SERVER,
                crate::browser_tool::SERVER,
                crate::wakeup_tool::SERVER,
            ];
            servers.extend(external.then_some(crate::mcp::SERVER));
            init["sdkMcpServers"] = json!(servers);
        }
        guard.check_spawn()?;
        process
            .input
            .try_send((
                json!({"type":"control_request","request_id":process.request,"request":init}),
                None,
            ))
            .map_err(|_| Failure::Handshake)?;
        Ok(())
    }

    /// Queue a control frame with its original identity. Only the writer can confirm a flush.
    pub(super) fn respond(&self, owner: super::Execution, frame: Value) -> Result<(), Failure> {
        self.input
            .try_send((frame, Some(owner)))
            .map_err(|_| Failure::Exited)
    }

    /// Interrupt only the execution bound by the caller under its instance lock. An ACK is not a result.
    pub(super) fn interrupt(&self, owner: super::Execution, request: Uuid) -> Result<(), Failure> {
        self.respond(owner, json!({"type":"control_request","request_id":request,"request":{"subtype":"interrupt"}}))
            .map_err(|_|Failure::Exited)
    }

    fn close_input(&mut self) {
        self.switching.take();
        self.input = mpsc::sync_channel(0).0;
    }

    fn disconnect(&mut self) {
        self.watchdog.take();
        self.close_input();
    }

    /// Simulate a lost fixture CLI without disconnecting its watchdog or its reader.
    #[cfg(test)]
    pub(super) fn terminate_fixture(&mut self) {
        self.child.terminate().unwrap();
    }

    /// A callback can signal its own group and collect an already dead leader,
    /// but cannot wait for another callback or join its own working thread.
    pub(super) fn abort(&mut self) {
        self.disconnect();
        let _ = self.child.reap(Instant::now());
    }

    /// Let an idle SDK flush its native transcript before --resume. Only
    /// revocation of this reservation can cut short the normal grace period.
    pub(super) fn finish_idle(&mut self, revoked: mpsc::Receiver<()>) {
        self.disconnect();
        #[cfg(test)]
        super::tests::reservations::step(super::tests::reservations::Step::Grace);
        let until = Instant::now() + IDLE_GRACE;
        while matches!(self.child.exited(), Ok(false)) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero()
                || revoked.recv_timeout(left.min(Duration::from_millis(10)))
                    != Err(mpsc::RecvTimeoutError::Timeout)
            {
                break;
            }
        }
    }

    /// Called after detaching from the slot. Readers and writers can finish
    /// their last callback without blocking on the thread that waits for them.
    pub(super) fn reap(&mut self, until: Instant) -> std::io::Result<()> {
        self.disconnect();
        self.child.reap(until)?;
        while self.workers.iter().any(|worker| !worker.is_finished()) {
            if Instant::now() >= until {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(2));
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        Ok(())
    }

    /// Match the request, process identity and observed directory. A stream open alone is not readiness.
    fn acknowledge(&mut self, response: &Value) -> Result<PathBuf, Failure> {
        if response["request_id"] != self.request || response["subtype"] != "success" {
            return Err(Failure::Handshake);
        }
        let pid = self.child.id();
        if response["response"]["pid"].as_u64() != Some(u64::from(pid)) {
            return Err(Failure::Handshake);
        }
        if self.child.exited().map_err(|_| Failure::Exited)? {
            return Err(Failure::Exited);
        }
        let cwd = observed_cwd(pid, &self.cwd).ok_or(Failure::Directory)?;
        if cwd != self.cwd {
            return Err(Failure::Directory);
        }
        Ok(cwd)
    }
}

impl Instance {
    /// A timed-out close retains a handle for reap retry, not a live pipe.
    fn owns_pipe(&self, generation: u64) -> bool {
        self.state.generation == generation
            && self.process.as_ref().is_some_and(|p| p.watchdog.is_some())
    }

    /// Bind events to this stream's session and turn. Neither unrequested output nor an ACK creates work.
    pub(super) fn apply(&mut self, event: &Value) -> Result<(), Failure> {
        // Output can retire a submitted turn, not open more work or revive
        // initialization. Ignore requests rather than responding on a dead pipe.
        if self.draining() && (self.current.is_none() || event["type"] == "control_request") {
            return Ok(());
        }
        // Reject a foreign envelope as a whole. Within a valid user frame,
        // each result is independently scoped before touching the result set.
        let scope = if self.current.is_some()
            && matches!(event["type"].as_str(), Some("user" | "tool_result"))
        {
            let Some(scope) = self
                .output_scope()
                .filter(|scope| scope.accepts_envelope(event))
            else {
                return Ok(());
            };
            Some(scope)
        } else {
            None
        };
        let process = self.process.as_mut().ok_or(Failure::Exited)?;
        if event
            .get("session_id")
            .is_some_and(|id| id != &process.session.to_string())
        {
            return Err(Failure::Protocol);
        }
        if event["type"] == "control_response"
            && let Some(pending) = process.switching.as_ref()
            && event["response"]["request_id"] == pending.id.to_string()
        {
            if !pending.accepts(&event["response"]) {
                return Err(Failure::Handshake);
            }
            let change = process.switching.take().ok_or(Failure::Protocol)?;
            process.mode = Some(change.mode);
            change.ack.send(()).map_err(|_| Failure::Timeout)?;
            return Ok(());
        }
        if event["type"] == "control_request" && event["request"]["subtype"] == "mcp_message" {
            return self.sdk_mcp(event);
        }
        if let Some(execution) = self.current {
            if event
                .get("executionId")
                .is_some_and(|v| v != &execution.to_string())
                || !event["parent_tool_use_id"].is_null() && event["type"] == "result"
            {
                return Ok(());
            }
            if event["type"] == "result" {
                let event_id = event["uuid"]
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .ok_or(Failure::Protocol)?;
                if event["session_id"] != process.session.to_string() {
                    return Err(Failure::Protocol);
                }
                if process.results.contains(&event_id) {
                    return Ok(());
                }
                // A fast stdout result may arrive before the writer acquires the lock after flush.
                // Ignore old result UUIDs before parking anything for this particular write.
                if self.writing.is_some()
                    || (self.interrupt.is_none()
                        && self
                            .stream
                            .as_ref()
                            .is_some_and(|s| s.has_reply_in_flight()))
                {
                    self.early_result.get_or_insert_with(|| event.clone());
                    return Ok(());
                }
                process.results.insert(event_id);
            }
            // Child SDK events use separate message and block indices. Only their parent
            // tool result belongs in our transcript, token budget and settlement.
            if !event["parent_tool_use_id"].is_null()
                && matches!(
                    event["type"].as_str(),
                    Some("assistant" | "user" | "stream_event" | "system")
                )
            {
                return Ok(());
            }
            let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
            // CLI 2.1.141 can wrap a failed manual /compact in a non-error result. Only the
            // original direct compaction may interpret its native diagnostic as a rejection.
            if event["type"] == "assistant"
                && self
                    .queue
                    .as_ref()
                    .and_then(|q| q.items.first())
                    .is_some_and(|head| {
                        (head["directOnly"] == true || head["autoCompacting"] == true)
                            && head["modelRole"] == "compaction"
                            && head["executionId"] == execution.to_string()
                    })
                && event["message"]["content"]
                    .as_array()
                    .and_then(|parts| parts.first())
                    .is_some_and(|part| {
                        part["type"] == "text"
                            && part["text"]
                                .as_str()
                                .is_some_and(|s| s.starts_with("Error: Error during compaction:"))
                    })
            {
                stream.rejected = true;
                stream
                    .relay_issue
                    .get_or_insert_with(|| "ZC_UPSTREAM".into());
                if let Some(attempt) = &mut stream.summary {
                    attempt
                        .failure
                        .get_or_insert(crate::providers::Failure::Upstream);
                }
            }
            let start = stream.events.len();
            stream.ingest_scoped(event, self.interrupt.is_some(), |part, origin| {
                scope
                    .as_ref()
                    .is_some_and(|owner| owner.accepts_result(event, part, origin))
            })?;
            if let Some(store) = &self.driver
                && event["parent_tool_use_id"].is_null()
            {
                if event["type"] == "user" {
                    stream.observe_files(start, store);
                }
                if self.interrupt.is_none() {
                    stream.observe_todos(start, store);
                }
            }
            if event["type"] == "control_cancel_request"
                || (event["type"] == "control_request"
                    && event["request"]["subtype"] == "can_use_tool")
            {
                return self.receive_control(event);
            }
            self.wait = stream.wait_kind();
        }
        match event["type"].as_str() {
            Some("control_response") if self.state.status == Status::Starting => {
                self.state.cwd = Some(process.acknowledge(&event["response"])?);
                self.state.execution_ready = self.relay.is_some();
                self.state.status = Status::Idle;
                self.log_cli(crate::storage::activity::Kind::Ready);
            }
            Some("control_response") => {
                if let Some((request, ack)) = &mut self.interrupt
                    && event["response"]["request_id"] == request.to_string()
                    && event["response"]["subtype"] == "success"
                {
                    *ack = true;
                }
            }
            Some("system") if event["subtype"] == "init" => {
                if event["session_id"] != process.session.to_string()
                    || event["cwd"]
                        .as_str()
                        .and_then(|path| Path::new(path).canonicalize().ok())
                        .as_ref()
                        != Some(&process.cwd)
                {
                    return Err(Failure::Directory);
                }
            }
            Some("result") => {
                let Some(execution) = self.current else {
                    return Ok(());
                };
                use super::TurnOutcome;
                let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
                let acknowledged = self.interrupt.is_some_and(|(_, ack)| ack);
                let terminal = (event["is_error"].as_bool(), event["subtype"].as_str());
                let error_result = matches!(
                    terminal,
                    (Some(true), Some(kind)) if kind.starts_with("error") || kind == "success"
                );
                // The CLI can acknowledge a stop with a synthetic marker and a generic error.
                let cancelled = matches!(terminal, (Some(true), Some("cancelled" | "interrupted")))
                    || (terminal == (Some(true), Some("error_during_execution"))
                        && acknowledged
                        && stream.interrupted);
                // A local disconnect is benign only after the original CLI confirms cancellation.
                // An unconfirmed stop, genuine transport loss or earlier rejection stays guarded.
                if stream.interrupted_relay && !cancelled {
                    stream.transport_lost = true;
                    stream
                        .relay_issue
                        .get_or_insert_with(|| "ZC_NETWORK".into());
                }
                let outcome = match terminal {
                    _ if cancelled => TurnOutcome::Cancelled,
                    // A lost model connection is not a CLI protocol fault when the CLI reports an error turn.
                    // Keep the healthy child idle so the user can Force Continue on the existing session.
                    _ if stream.transport_lost && error_result => TurnOutcome::Unknown,
                    _ if stream.transport_lost => return Err(Failure::Protocol),
                    _ if stream.rejected => TurnOutcome::Failed,
                    (Some(false), Some("success"))
                        if self.wait.is_none() && !stream.interrupted =>
                    {
                        TurnOutcome::Succeeded
                    }
                    _ if error_result => TurnOutcome::Failed,
                    _ => return Err(Failure::Protocol),
                };
                // A compaction boundary, not the summary request's token bill, describes the new context.
                let auto = self
                    .queue
                    .as_ref()
                    .and_then(|q| q.items.first())
                    .is_some_and(|v| v["autoCompacting"] == true);
                let boundary = stream
                    .events
                    .iter()
                    .rev()
                    .find_map(|packet| match packet.event {
                        super::Output::Compacted { after, .. } => Some(after),
                        _ => None,
                    });
                let flow = self
                    .queue
                    .as_ref()
                    .and_then(|q| q.items.first())
                    .filter(|i| i["taskFlow"] == true && !auto);
                let incomplete = self
                    .queue
                    .as_ref()
                    .and_then(|q| q.items.first())
                    .is_some_and(|item| {
                        item["modelRole"] == "compaction"
                            && (boundary.is_none()
                                || stream.summary.as_ref().is_some_and(|s| !s.verified()))
                    });
                // A physical stop is not proof that a prior external effect
                // was rolled back. Keep its physical outcome for review only.
                stream.flow_review |=
                    (stream.transport_lost || stream.rejected) && stream.has_effect();
                if let Some(item) = flow {
                    // A CC disposition cannot relax an existing review barrier.
                    stream.flow_review |= self.interrupt.is_some()
                        && outcome == TurnOutcome::Succeeded
                        || super::task_mcp::needs_review(item, stream);
                }
                let outcome = if incomplete && outcome == TurnOutcome::Succeeded {
                    if let Some(attempt) = &mut stream.summary {
                        attempt
                            .failure
                            .get_or_insert(crate::providers::Failure::Invalid);
                    }
                    stream
                        .relay_issue
                        .get_or_insert_with(|| "ZC_INVALID_RESPONSE".into());
                    TurnOutcome::Failed
                } else {
                    outcome
                };
                if outcome == TurnOutcome::Succeeded {
                    self.state.context_lost = false;
                    self.state.context_tokens = boundary.unwrap_or(stream.context_tokens);
                    if auto
                        && self
                            .state
                            .context_tokens
                            .is_some_and(|n| n >= self.state.compact_at)
                    {
                        // A non-shrinking boundary must not trigger a billable loop.
                        self.state.context_tokens = None;
                    }
                }
                self.state.outcome = Some(outcome);
                self.last_result = Some((execution, outcome.name()));
                self.wait = None;
                self.interrupt = None;
                self.current = None;
                self.request = None;
                self.image_binding = None;
                self.agents = Default::default();
                self.state.status = Status::Idle;
                self.settle_driver(outcome);
            }
            _ => {}
        }
        Ok(())
    }
}

/// What a status of one area would be about, as far as the memory knows it. Another value means that another status is due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Outline {
    pub target: super::QueueTarget,
    status: Status,
    ready: bool,
    version: u64,
    execution: Option<super::Execution>,
    waiting: Option<super::WaitKind>,
    tools: u8,
}
impl Outline {
    fn of(area: &Instance) -> Option<Self> {
        if area.retiring || area.interrupt.is_some() {
            return None;
        }
        let state = &area.state;
        Some(Self {
            target: super::QueueTarget {
                project_id: state.project_id,
                chat_area: state.chat_area,
                generation: state.generation,
                queue_id: area.queue.as_ref()?.queue_id,
            },
            status: state.status,
            ready: state.execution_ready && state.failure.is_none() && !state.recovery_pending,
            version: state.queue_version,
            execution: state.execution,
            waiting: area.wait,
            // A private call must not even trigger a remote heartbeat. Authority is
            // rechecked against the persisted head when the status is prepared.
            tools: area
                .stream
                .as_ref()
                .filter(|s| s.shared_written)
                .map_or(0, |s| s.progress_mask()),
        })
    }
}

impl Runtimes {
    /// Look at one area without the disk and without any other project. There is nothing to say while it is starting,
    /// stopping a task or closing. That passes, and whatever was said before still holds until then.
    pub(crate) fn outline(&self, project: Uuid, area: super::Area) -> Option<Outline> {
        let slot = self.outlined(project, area)?;
        Outline::of(&*slot.lock().ok()?)
    }

    /// Whether the area still looks like this, without waiting for it. One that is busy right now may be changing.
    pub(crate) fn matches_outline(&self, seen: &Outline) -> bool {
        let slot = self.outlined(seen.target.project_id, seen.target.chat_area);
        slot.is_some_and(|slot| {
            let area = slot.try_lock();
            area.is_ok_and(|area| Outline::of(&area).as_ref() == Some(seen))
        })
    }

    /// The area as it is running or failed. None while it is starting, and once its project is closing.
    pub(super) fn outlined(
        &self,
        project: Uuid,
        area: super::Area,
    ) -> Option<Arc<Mutex<Instance>>> {
        let registry = locked(&self.registry);
        if registry.exiting || registry.closing.contains_key(&project) {
            return None;
        }
        registry.observed_slot((project, area)).cloned()
    }

    /// Read process, queue and initialized CLI identity under one area lock. No task bodies, prompts,
    /// model settings or answers are copied to the registration layer. Never start or advance the queue.
    pub(crate) fn registration_state(
        &self,
        store: &Store,
        target: super::QueueTarget,
    ) -> crate::storage::Result<(super::State, Option<Uuid>)> {
        self.with_queue(store, target, |area, queue| {
            let mut state = area.state.clone();
            state.queue_version = queue.version;
            let initialized = matches!(state.status, Status::Idle | Status::Running);
            let session = area
                .process
                .as_ref()
                .filter(|_| initialized && !area.draining())
                .map(|process| process.session);
            state.execution_ready &= session.is_some() && area.interrupt.is_none();
            if state.status == Status::Running {
                if state.execution.is_none_or(|owner| {
                    Some(owner.execution_id) != area.current
                        || owner.project_id != target.project_id
                        || owner.chat_area != target.chat_area
                        || owner.generation != target.generation
                }) || state.outcome.is_some()
                    || session.is_none()
                {
                    return Err(crate::storage::Error::StaleRevision);
                }
                state.waiting_for = area.wait;
            } else {
                state.execution = None;
                state.waiting_for = None;
            }
            Ok((state, session))
        })
    }

    /// Take the original route once for the native transport. Never dispatch from a stale or cancelled slot.
    pub fn take_request(&self, key: Key, generation: u64, execution: Uuid) -> Option<BoundRequest> {
        let registry = locked(&self.registry);
        if registry.closed || registry.exiting || registry.closing.contains_key(&key.0) {
            return None;
        }
        let mut instance = locked(registry.slots.get(&key)?);
        if instance.state.generation != generation
            || instance.current != Some(execution)
            || instance.state.status != Status::Running
            || instance.interrupt.is_some()
        {
            return None;
        }
        std::sync::Arc::try_unwrap(instance.request.take()?).ok()
    }

    /// Native-only handoff for a newly committed, text-only claim. Never invoked by startup or view IPC.
    /// A return of true means accepted by this input channel, not written, executed or durably settled.
    pub fn accept_claim(&self, store: &Store, key: Key, generation: u64, execution: Uuid) -> bool {
        let slot = {
            let registry = locked(&self.registry);
            if registry.closed || registry.exiting || registry.closing.contains_key(&key.0) {
                return false;
            }
            let Some(slot) = registry.slots.get(&key).cloned() else {
                return false;
            };
            slot
        };
        let mut instance = locked(&slot);
        instance.admit(store, key, generation, execution, None)
    }
}

impl Instance {
    /// Reopen the authoritative claim under the same area lock immediately before handing off the frame.
    pub(super) fn admit(
        &mut self,
        store: &Store,
        key: Key,
        generation: u64,
        execution: Uuid,
        prepared: Option<(BoundRequest, Value, Option<&super::queue::PendingClaim>)>,
    ) -> bool {
        let instance = self;
        if instance.state.generation != generation
            || instance.draining()
            || instance.state.status != Status::Idle
            || instance.current.is_some()
        {
            return false;
        }
        let Some(process) = instance.process.as_ref() else {
            return false;
        };
        let Some(previous) = instance.queue.as_ref() else {
            return false;
        };
        let Ok(queue) = store.active_queue(key.0, key.1, &process.cwd) else {
            return false;
        };
        if queue.queue_id != previous.queue_id
            || queue.version <= previous.version
            || queue.paused.is_some()
            || queue
                .results
                .iter()
                .any(|r| r["executionId"] == execution.to_string())
            || previous
                .items
                .iter()
                .any(|r| r["executionId"] == execution.to_string())
        {
            return false;
        }
        let (Some(head), Some(item)) = (queue.head, queue.items.first()) else {
            return false;
        };
        if prepared.is_some()
            && (item["claimedRevision"] != item["revision"]
                || queue.version != instance.state.queue_version
                || !instance.state.execution_ready)
        {
            return false;
        }
        if item["itemId"] != head.to_string()
            || item["executionId"] != execution.to_string()
            || item["phase"] != "claimed"
            || item["state"] != "dispatching"
            || item.get("attachments").is_some_and(|a| !a.is_array())
            || item
                .get("projectId")
                .is_some_and(|v| v != &key.0.to_string())
            || item.get("chatArea").is_some_and(|v| v != key.1.name())
            || item
                .get("queueId")
                .is_some_and(|v| v != &queue.queue_id.to_string())
        {
            return false;
        }
        if item.get("imageTaskId").is_some() && prepared.is_none() {
            return false;
        }
        let auto = item["autoCompacting"] == true;
        if auto
            && (prepared.is_none()
                || item["modelRole"] != "compaction"
                || item["directOnly"] == true)
        {
            return false;
        }
        let Ok(text) = super::workflow::frame(item) else {
            return false;
        };
        let attached = !auto
            && item["attachments"]
                .as_array()
                .is_some_and(|v| !v.is_empty());
        if attached && prepared.is_none() {
            return false;
        }
        let command = super::submission::command(text);
        if command.is_some() != (item["directOnly"] == true || auto)
            || (command.is_some() && prepared.is_none())
        {
            return false;
        }
        // Missing role denotes an ordinary legacy claim. Unknown roles must not change the billing route.
        let role = match item.get("modelRole") {
            None => ModelRole::Normal,
            Some(value) => match serde_json::from_value(value.clone()) {
                Ok(role) => role,
                Err(_) => return false,
            },
        };
        let mut request = match prepared {
            Some((request, manifest, claim))
                if claim.is_none_or(|p| p.check(&queue).is_ok())
                    && manifest == item["attachments"]
                    && request.matches_claim(key, role, text) =>
            {
                request
            }
            Some(_) => return false,
            None => match BoundRequest::prepare(store, key, role, text) {
                Ok(request) => request,
                Err(_) => return false,
            },
        };
        request.bind_session(process.session);
        // Freeze at admission, not at queue creation. A disabled or broken image connection
        // must not prevent ordinary chat or disclose any schema to the provider.
        instance.image_binding = if role == ModelRole::Compaction || instance.relay.is_none() {
            None
        } else {
            crate::providers::images::Binding::current(store, key.0, key.1)
        };
        // The notice about changed tools goes out before the message it no longer affects.
        instance.reload_tools(store);
        if role != ModelRole::Compaction {
            instance.state.context_limit = request.context_limit();
            instance.state.compact_at = request.compact_at();
        }
        let Some(content) = request.cli_content(attached) else {
            return false;
        };
        let input =
            json!({"type":"user","uuid":execution,"message":{"role":"user","content":content}});
        let Some(process) = instance.process.as_ref() else {
            return false;
        };
        if process.input.try_send((input, None)).is_err() {
            return false;
        }
        let mut stream = super::stream::Stream::new(key, generation, execution);
        // A CLI boundary arriving before the relay even consumes its grant cannot
        // be evidence for the upcoming summary. Pipe-only fixtures have no relay.
        if role == ModelRole::Compaction && instance.relay.is_some() {
            stream.summary = Some(super::relay::SummaryAttempt::new(request.protocol()));
        }
        if role == ModelRole::Compaction
            && let Some(external) = &mut instance.external
        {
            external.forget();
        }
        // Compaction and direct commands never see third-party tools.
        if role != ModelRole::Compaction && item["directOnly"] != true {
            stream.external = instance.tools_for(request.context_limit());
            if stream.external.is_none() && instance.has_tools() {
                stream.push(super::stream::Output::ToolsOmitted);
            }
        }
        if let Some(previous) = instance.stream.as_mut() {
            stream.image_history = std::mem::take(&mut previous.image_history);
            stream.http.credential_ids = std::mem::take(&mut previous.http.credential_ids);
        }
        if item["autoCompacting"] != true
            && item["modelRole"] != "compaction"
            && item["directOnly"] != true
        {
            stream
                .todos
                .bind(queue.queue_id, instance.state.context_generation);
        }
        stream.clock = Some(super::timing::TaskClock::new(
            stream.owner,
            queue.queue_id,
            head,
            item,
        ));
        // The relay can temporarily take the request. Freeze this permission on the execution,
        // never on the reusable CLI process, sidebar selection or a later policy change.
        stream.full_access = request.policy().permission_mode == Permission::BypassPermissions;
        instance.state.retired = None;
        instance.state.execution = Some(stream.owner);
        instance.state.outcome = None;
        instance.continuation = None;
        instance.agents = Default::default();
        instance.stream = Some(stream);
        instance.last_result = None;
        instance.request = Some(std::sync::Arc::new(request));
        instance.current = Some(execution);
        instance.state.status = Status::Running;
        instance.queue = Some(queue);
        true
    }
}
