//! Third-party tools in one chat area. The CLI knows a single in-process server; which tools
//! it offers comes from the saved lists of the workspace.
use super::{
    Execution, Instance, Runtimes, Status,
    environment::Program,
    stream::{CallState, ExternalFlight, Taken},
};
use crate::{
    mcp::{
        SERVER,
        catalog::{Budget, Catalog},
        manage::Setting,
        manager::{Call, Flight, Manager, Outcome},
        receipts,
        result::Output,
        search::{Found, Offer},
    },
    storage::{Area, Store, recovery::RuntimeInputs},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak, mpsc::TrySendError},
    time::Duration,
};
use uuid::Uuid;

pub(super) struct External {
    /// Newest known state. A running turn keeps the one it started with.
    catalog: Arc<Catalog>,
    /// What the CLI has listed or has been told to list again.
    known: Option<String>,
    manager: Arc<Manager>,
    program: Program,
    /// Definitions shown in this conversation. A new process starts without any.
    pub(super) found: Found,
}

impl External {
    pub(super) fn new(catalog: Arc<Catalog>, manager: Arc<Manager>, program: Program) -> Self {
        Self {
            catalog,
            known: None,
            manager,
            program,
            found: Found::default(),
        }
    }

    /// The definitions are no longer in the conversation. A turn in progress is not affected.
    pub(super) fn forget(&mut self) {
        self.found = Found::default();
    }
}

pub(super) fn content(text: &str, failed: bool) -> Value {
    Output::text(text.to_owned(), failed).content(&mut 0)
}

/// Images take their place in the conversation before the answer is sent.
pub(super) fn placed(slot: &Weak<Mutex<Instance>>, owner: Execution, output: Output) -> Value {
    let slot = slot.upgrade();
    let mut area = slot.as_ref().map(|slot| super::locked(slot));
    let stream = area
        .as_mut()
        .filter(|area| area.matches(owner))
        .and_then(|area| area.stream.as_mut());
    match stream {
        Some(stream) => output.content(&mut stream.image_room),
        None => output.content(&mut 0),
    }
}

/// Deliver a result to the CLI process and turn that asked for it, or to nobody. A full input
/// queue is not a fault of the CLI, so wait without holding the area.
pub(super) async fn deliver(
    slot: Weak<Mutex<Instance>>,
    owner: Execution,
    frame: Value,
    id: String,
    state: CallState,
) {
    loop {
        {
            let Some(slot) = slot.upgrade() else { return };
            let mut area = super::locked(&slot);
            // With an answer the CLI would go on with its turn while the app is quitting. The
            // record of the call stays, so the next start knows that its result is missing.
            if area.external.as_ref().is_some_and(|e| e.manager.stopping()) {
                return;
            }
            let Some(process) = area.process.as_ref().filter(|_| area.accepts_result(owner)) else {
                return;
            };
            match process.input.try_send((frame.clone(), None)) {
                Err(TrySendError::Full(_)) => {}
                // Any other end leaves the call to whoever stops this turn.
                Err(TrySendError::Disconnected(_)) => return,
                Ok(()) => {
                    if let Some(stream) = area.stream.as_mut() {
                        stream.end_external(&id, state);
                    }
                    return;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Fixed names only. None of these servers is a program, an address or a user setting.
pub(super) fn servers(external: bool) -> String {
    let mut servers = json!({"mcpServers":{
        "llsccaiTask":{"type":"sdk","name":"llsccaiTask"},
        "llsccaiHttp":{"type":"sdk","name":"llsccaiHttp"},
        "llsccaiBrowser":{"type":"sdk","name":"llsccaiBrowser"},
        "llsccaiImage":{"type":"sdk","name":"llsccaiImage"},
        "llsccaiWakeup":{"type":"sdk","name":"llsccaiWakeup"}
    }});
    if external {
        servers["mcpServers"][SERVER] = json!({"type":"sdk","name":SERVER});
    }
    servers.to_string()
}

/// The CLI keeps a file of every image a tool returned. The conversation itself contains the
/// image, so files of sessions that can no longer be continued are of no use.
pub(super) fn discard_images(profile: &Path, session: Uuid) {
    let folders = |path: &Path| -> Vec<PathBuf> {
        let rows = std::fs::read_dir(path).into_iter().flatten().flatten();
        // A link is not followed: file_type describes the entry itself.
        rows.filter(|row| row.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|row| row.path())
            .collect()
    };
    let current = session.to_string();
    for old in folders(&profile.join("projects"))
        .iter()
        .flat_map(|project| folders(project))
        .filter(|path| path.file_name().is_some_and(|name| *name != *current))
        .flat_map(|session| folders(&session))
        .filter(|path| path.file_name().is_some_and(|name| name == "tool-results"))
    {
        for file in std::fs::read_dir(old).into_iter().flatten().flatten() {
            let name = file.file_name();
            let ours = name.to_string_lossy().starts_with("mcp-zonecodeMcp-blob-");
            if ours && file.file_type().is_ok_and(|kind| kind.is_file()) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }
}

impl Instance {
    pub(super) fn conversation(&self) -> Option<crate::mcp::receipts::Conversation> {
        Some((self.state.conversation_id?, self.state.context_generation))
    }

    fn accepts_result(&self, owner: Execution) -> bool {
        self.matches(owner)
            && !self.draining()
            && self.state.status == Status::Running
            && self.interrupt.is_none()
    }

    /// Check one callback and hand it to the manager. An immediate answer is a search result
    /// or a refusal; None means that the answer follows. Nothing here waits.
    pub(super) fn invoke_external(&mut self, event: &Value) -> Option<Result<String, String>> {
        let refuse = |text: &str| Some(Err(text.to_owned()));
        let unavailable = || refuse(crate::mcp::UNAVAILABLE);
        let request = &event["request"]["message"];
        let params = &request["params"];
        if self.flow_closing || self.interrupt.is_some() || !self.owns_callback(event) {
            return unavailable();
        }
        let conversation = self.conversation();
        let (Some(external), Some(store), Some(stream)) =
            (&self.external, &self.driver, self.stream.as_mut())
        else {
            return unavailable();
        };
        let Some(conversation) = conversation else {
            return unavailable();
        };
        let (Ok(Some(id)), Some(name)) = (
            super::image_mcp::tool_use_id(params),
            params["name"].as_str(),
        ) else {
            return unavailable();
        };
        if stream.spent_external(id) {
            return refuse("This call has already been handled. It was not run again.");
        }
        let arguments = params
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let name = format!("{}{name}", crate::mcp::PREFIX);
        let (target, arguments) = match stream.take_external(id, &name, &arguments) {
            Some(Taken::Run(target, arguments)) => (target, arguments),
            Some(Taken::Answer(answer)) => {
                if answer.is_err() {
                    stream.mark_external(id, CallState::NotRun);
                }
                return Some(answer);
            }
            None => {
                stream.mark_external(id, CallState::NotRun);
                return unavailable();
            }
        };
        let owner = stream.owner;
        let slot = self.slot.clone();
        let live = {
            let slot = slot.clone();
            move || {
                slot.upgrade()
                    .is_some_and(|slot| super::locked(&slot).accepts_result(owner))
            }
        };
        let waiting = {
            let (slot, id) = (slot.clone(), id.to_owned());
            move |waiting| {
                if let Some(slot) = slot.upgrade() {
                    let mut area = super::locked(&slot);
                    if area.matches(owner)
                        && let Some(stream) = area.stream.as_mut()
                    {
                        stream.wait_external(&id, waiting);
                    }
                }
            }
        };
        let flight = Arc::new(Flight::default());
        let call = Call {
            id: id.to_owned(),
            flight: flight.clone(),
            conversation,
            store: store.clone(),
            project: owner.project_id,
            area: owner.chat_area,
            target,
            arguments,
            setting: Setting {
                program: Some(external.program.clone()),
            },
            live: Box::new(live),
            waiting: Box::new(waiting),
        };
        let (request_id, rpc) = (event["request_id"].clone(), request["id"].clone());
        let watched = ExternalFlight {
            flight,
            request: request_id.clone(),
            rpc: rpc.clone(),
        };
        let answer = id.to_owned();
        let accepted = external
            .manager
            .submit(call, stream.cancel.subscribe(), move |outcome| {
                let state = match outcome {
                    Outcome::Done(_) => CallState::Open,
                    Outcome::NotRun(_) => CallState::NotRun,
                    Outcome::Unknown => CallState::Unknown,
                };
                let result = placed(&slot, owner, outcome.output());
                let frame = json!({"type":"control_response","response":{"subtype":"success",
                    "request_id":request_id,"response":{"mcp_response":{"jsonrpc":"2.0",
                    "id":rpc,"result":result}}}});
                deliver(slot, owner, frame, answer, state)
            });
        if !accepted {
            stream.mark_external(id, CallState::NotRun);
            return refuse("Not run. The app is closing.");
        }
        // The callback needs this area's lock, so it cannot be earlier.
        stream.begin_external(id, watched);
        None
    }

    pub(super) fn listed_tools(&mut self) -> Value {
        let Some(external) = &mut self.external else {
            return json!([]);
        };
        external.known = Some(external.catalog.digest().to_owned());
        external.catalog.definitions()
    }

    /// The files decide, not a remembered event: they may have changed in any way since.
    pub(super) fn reload_tools(&mut self, store: &Store) {
        if let Some(external) = &self.external {
            let next = Catalog::load(
                store,
                self.state.project_id,
                Some(self.state.chat_area),
                Some(&external.catalog),
            );
            self.update_tools(next);
        }
    }

    /// Tell the CLI once per change. New tools reach the model with the next message;
    /// removed ones are left out by the relay whatever the CLI still offers.
    fn update_tools(&mut self, catalog: Arc<Catalog>) {
        let Some(external) = &mut self.external else {
            return;
        };
        external.catalog = catalog;
        let digest = external.catalog.digest();
        if external
            .known
            .as_deref()
            .is_none_or(|known| known == digest)
            || !matches!(self.state.status, Status::Idle | Status::Running)
        {
            return;
        }
        let Some(process) = &self.process else {
            return;
        };
        let frame = json!({"type":"control_request","request_id":Uuid::new_v4(),"request":{
            "subtype":"mcp_message","server_name":SERVER,
            "message":{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}
        }});
        // A full queue is no failure of the CLI. The next message tries again.
        if process.input.try_send((frame, None)).is_ok() {
            external.known = Some(digest.to_owned());
        }
    }

    pub(super) fn has_tools(&self) -> bool {
        self.external
            .as_ref()
            .is_some_and(|e| !e.catalog.is_empty())
    }

    /// All enabled tools, or a search if they do not fit this turn's model.
    pub(super) fn tools_for(&self, context: u32) -> Option<Offer> {
        let external = self.external.as_ref()?;
        Offer::new(
            external.catalog.clone(),
            Budget::of(context),
            external.found.clone(),
        )
    }
}

impl Runtimes {
    pub fn tool_instances(&self, project: Uuid) -> Vec<crate::mcp::pool::Instance> {
        self.manager.instances(project)
    }

    /// Keep third-party calls visible even if project HTTP evidence cannot be read.
    pub fn lost_calls(&self, store: &Store, project: Uuid) -> (Vec<receipts::Lost>, bool) {
        let mut active = HashSet::new();
        let mut live = HashSet::new();
        for area in [Area::Main, Area::Parallel] {
            let slot = super::locked(&self.registry)
                .slots
                .get(&(project, area))
                .cloned();
            if let Some(slot) = slot
                && let Some(stream) = &super::locked(&slot).stream
            {
                active.extend(stream.active_external());
                if stream.outcome.is_none() && !stream.http.fetches.is_empty() {
                    live.insert(stream.owner.execution_id);
                }
            }
        }
        let mut lost = receipts::lost(store, project, &active);
        match super::credentials::recovery::lost(store, project, &live) {
            Ok(rows) => {
                lost.extend(rows);
                (lost, false)
            }
            Err(_) => (lost, true),
        }
    }

    pub fn check_call(&self, store: &Store, project: Uuid, id: &str, applied: bool) -> bool {
        if let Some(key) = id.strip_prefix(super::credentials::recovery::PREFIX) {
            use crate::storage::credentials::receipt::Receipt;
            let Ok(rows) = Receipt::read(store, project) else {
                return false;
            };
            let Some(row) = rows
                .iter()
                .find(|r| r.stage.pending() && r.witness() == key)
            else {
                return false;
            };
            let slot = super::locked(&self.registry)
                .slots
                .get(&(project, row.area))
                .cloned();
            let area = slot.as_ref().map(|slot| super::locked(slot));
            if area
                .as_ref()
                .and_then(|s| s.stream.as_ref())
                .is_some_and(|s| {
                    s.owner.execution_id == row.execution
                        && s.outcome.is_none()
                        && s.http.fetches.contains_key(&row.call)
                })
            {
                return false;
            }
            return row.review(store, applied).is_ok();
        }
        receipts::check(store, project, id, applied)
    }

    pub async fn close_tool(&self, project: Uuid, area: Area, label: String, force: bool) -> bool {
        self.manager.close(project, area, label, force).await
    }

    pub(super) fn with_tools(
        &self,
        store: &Store,
        key: super::Key,
        mut inputs: RuntimeInputs,
    ) -> RuntimeInputs {
        inputs.tools = self
            .external
            .then(|| Catalog::load(store, key.0, Some(key.1), None));
        inputs
    }

    /// After a change in the tool settings, or once the credential vault has been unlocked.
    pub fn refresh_tools(&self, store: &Store, project: Uuid) {
        if !self.external {
            return;
        }
        self.manager.reload(store, project);
        for area in [Area::Main, Area::Parallel] {
            let slot = super::locked(&self.registry)
                .slots
                .get(&(project, area))
                .cloned();
            let Some(slot) = slot else { continue };
            let previous = super::locked(&slot)
                .external
                .as_ref()
                .map(|e| e.catalog.clone());
            let Some(previous) = previous else { continue };
            let next = Catalog::load(store, project, Some(area), Some(&previous));
            super::locked(&slot).update_tools(next);
        }
    }
}
