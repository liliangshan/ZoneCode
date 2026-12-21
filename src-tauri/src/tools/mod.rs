//! User-initiated MCP connections. Neither opening a project nor sending a chat creates a session.
mod local;
mod remote;
#[cfg(test)]
pub(crate) mod tests;
mod wire;

use crate::runtime::environment::Package;
use crate::storage::{Area, ProjectState, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Mutex as AsyncMutex, watch};
use uuid::Uuid;
use wire::Client;

/// Only stable error categories cross the main-window boundary, never a server error, token or stderr.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Issue {
    Stale,
    Invalid,
    Dependency,
    Vault,
    Offline,
    Exited,
    Protocol,
    Timeout,
    NotReadOnly,
    Failed,
    Cancelled,
}
type Result<T> = std::result::Result<T, Issue>;

/// A panel owns one connection. Switching projects or opening another panel cannot reuse a grant.
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scope {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub session_id: Uuid,
}

impl Scope {
    /// Revalidate the owning project, directory and area on each action, not just on first selection.
    fn check(self, store: &Store) -> Result<()> {
        if self.session_id.is_nil() {
            return Err(Issue::Invalid);
        }
        let project = store
            .list_projects()
            .map_err(|_| Issue::Stale)?
            .into_iter()
            .find(|p| {
                p.project_id == self.project_id
                    && p.state == ProjectState::Open
                    && p.closing.is_none()
            })
            .ok_or(Issue::Stale)?;
        store
            .active_queue(self.project_id, self.chat_area, &project.path)
            .map_err(|_| Issue::Stale)?;
        Ok(())
    }
}

/// The picker returns display metadata, never a command that the renderer can replace.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Selection {
    pub name: String,
    pub javascript: bool,
    pub install: Option<Package>,
}

/// Local and remote connection forms are exclusive; a remote token never enters a process environment.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Connection {
    Local { install: bool },
    Http { url: String, token: String },
}

/// Only tools explicitly advertised as read-only are eligible for a one-time decision.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Return the exact name and normalized arguments that will be sent on approval.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub id: Uuid,
    pub name: String,
    pub arguments: Value,
}

/// A rejection is a local receipt, never a fabricated tool result.
#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Receipt {
    Denied,
    Result { text: String },
}

/// The transport and the sole outstanding approval are serialized independently for each panel.
#[derive(Default)]
struct State {
    selection: Option<local::Entry>,
    client: Option<Client>,
    tools: Vec<Tool>,
    pending: Option<Approval>,
}

/// Keep process cancellation independent of the transport lock, including while waiting for a reply.
struct Session {
    state: AsyncMutex<State>,
    stop: watch::Sender<bool>,
    child: Mutex<Option<local::ChildGuard>>,
}
impl Session {
    /// No I/O on construction, including Node detection.
    fn new() -> Self {
        Self {
            state: AsyncMutex::default(),
            stop: watch::channel(false).0,
            child: Mutex::new(None),
        }
    }

    /// Do not miss a cancellation that raced a new subscription.
    fn live(&self) -> Result<()> {
        if *self.stop.borrow() {
            Err(Issue::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Terminate the exact child even when the stdio worker is blocked reading a partial frame.
    fn close(&self) {
        self.stop.send_replace(true);
        self.child.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// Race in-flight transport work against panel dismissal and the per-operation deadline. No retries.
    async fn run<T>(&self, operation: impl Future<Output = Result<T>>) -> Result<T> {
        let mut stop = self.stop.subscribe();
        self.live()?;
        tokio::select! {biased;
            _=stop.changed()=>Err(Issue::Cancelled),
            result=tokio::time::timeout(Duration::from_secs(20),operation)=>result.map_err(|_|Issue::Timeout)?,
        }
    }
}

/// Shutdown is final. The registry lock is never held across a network request or child I/O.
#[derive(Default)]
struct Registry {
    closed: bool,
    sessions: HashMap<Scope, Arc<Session>>,
}

/// App-owned transport registry. Neither server metadata nor answers enter the model or queue automatically.
#[derive(Default)]
pub struct Mcp(Mutex<Registry>);
impl Mcp {
    /// Allocate a fresh scope before opening a picker or connecting, so dismissal can cancel pending work.
    fn begin(&self, store: &Store, scope: Scope) -> Result<Arc<Session>> {
        scope.check(store)?;
        let mut registry = self.0.lock().map_err(|_| Issue::Stale)?;
        if registry.closed || registry.sessions.len() >= 8 || registry.sessions.contains_key(&scope)
        {
            return Err(Issue::Stale);
        }
        let session = Arc::new(Session::new());
        registry.sessions.insert(scope, session.clone());
        Ok(session)
    }

    /// Reuse only the originating scope; no lookup by area name, current focus or service address.
    fn session(&self, store: &Store, scope: Scope) -> Result<Arc<Session>> {
        scope.check(store)?;
        let session = self
            .0
            .lock()
            .map_err(|_| Issue::Stale)?
            .sessions
            .get(&scope)
            .cloned()
            .ok_or(Issue::Stale)?;
        session.live()?;
        Ok(session)
    }

    /// Reserve an empty session before awaiting the OS picker. Cancellation cannot start a late selection.
    pub fn reserve(&self, store: &Store, scope: Scope) -> Result<()> {
        self.begin(store, scope).map(|_| ())
    }

    /// Inspect only a path returned by the native picker. This operation never starts the selected server.
    pub fn select(&self, store: &Store, scope: Scope, path: &Path) -> Result<Selection> {
        let session = self.session(store, scope)?;
        let mut state = session.state.try_lock().map_err(|_| Issue::Stale)?;
        if state.selection.is_some() || state.client.is_some() {
            return Err(Issue::Stale);
        }
        let entry = local::Entry::inspect(store, path)?;
        session.live()?;
        let info = entry.info.clone();
        state.selection = Some(entry);
        Ok(info)
    }

    /// Handshake and discovery require explicit consent but never authorize a tool call.
    pub async fn connect(
        &self,
        store: &Store,
        scope: Scope,
        connection: Connection,
    ) -> Result<Vec<Tool>> {
        let session = self.session(store, scope)?;
        let mut state = session.state.try_lock().map_err(|_| Issue::Stale)?;
        if state.client.is_some() {
            return Err(Issue::Stale);
        }
        let transport = match connection {
            Connection::Local { install } => {
                let entry = state.selection.take().ok_or(Issue::Stale)?;
                let owner = session.clone();
                let store = store.clone();
                let pipe = tokio::task::spawn_blocking(move || {
                    entry.start(&store, scope, &owner, install)
                })
                .await
                .map_err(|_| Issue::Exited)??;
                wire::Transport::Local(pipe)
            }
            Connection::Http { url, token } if state.selection.is_none() => {
                wire::Transport::Http(remote::Http::new(&url, token)?)
            }
            _ => return Err(Issue::Invalid),
        };
        let mut client = Client::new(transport);
        let tools = match session.run(client.discover()).await {
            Ok(tools) => tools,
            Err(error) => {
                session.close();
                return Err(error);
            }
        };
        scope.check(store)?;
        session.live()?;
        state.tools = tools.clone();
        state.client = Some(client);
        Ok(tools)
    }

    /// Freeze a single, user-visible request. The decision IPC cannot supply different arguments.
    pub fn prepare(
        &self,
        store: &Store,
        scope: Scope,
        name: String,
        arguments: Value,
    ) -> Result<Approval> {
        let session = self.session(store, scope)?;
        let mut state = session.state.try_lock().map_err(|_| Issue::Stale)?;
        if state.pending.is_some() || state.client.is_none() {
            return Err(Issue::Stale);
        }
        let tool = state
            .tools
            .iter()
            .find(|t| t.name == name)
            .ok_or(Issue::NotReadOnly)?;
        wire::arguments(&tool.input_schema, &arguments)?;
        let plan = Approval {
            id: Uuid::new_v4(),
            name,
            arguments,
        };
        state.pending = Some(plan.clone());
        Ok(plan)
    }

    /// Consume consent exactly once before transport I/O. A dropped reply never permits an automatic retry.
    pub async fn decide(
        &self,
        store: &Store,
        scope: Scope,
        id: Uuid,
        allow: bool,
    ) -> Result<Receipt> {
        let session = self.session(store, scope)?;
        let mut state = session.state.try_lock().map_err(|_| Issue::Stale)?;
        if !state.pending.as_ref().is_some_and(|p| p.id == id) {
            return Err(Issue::Stale);
        }
        let plan = state.pending.take().ok_or(Issue::Stale)?;
        if !allow {
            return Ok(Receipt::Denied);
        }
        let client = state.client.as_mut().ok_or(Issue::Stale)?;
        let result = session
            .run(client.call(json!({"name":plan.name,"arguments":plan.arguments})))
            .await;
        match result {
            Ok(text) => {
                scope.check(store)?;
                session.live()?;
                Ok(Receipt::Result { text })
            }
            Err(error) => {
                state.client.take();
                session.close();
                Err(error)
            }
        }
    }

    /// Remove only this panel's authority and reap its child. Repeated cleanup is harmless.
    pub fn disconnect(&self, scope: Scope) {
        let session = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .remove(&scope);
        if let Some(session) = session {
            session.close();
        }
    }

    /// Called on confirmed quit and final native exit, not on minimize-to-tray or a cancelled quit.
    pub fn shutdown(&self) {
        let sessions = {
            let mut registry = self.0.lock().unwrap_or_else(|e| e.into_inner());
            registry.closed = true;
            std::mem::take(&mut registry.sessions)
        };
        for session in sessions.into_values() {
            session.close();
        }
    }
}
impl Drop for Mcp {
    /// Also reap children when setup or the native event loop fails before a normal quit.
    fn drop(&mut self) {
        self.shutdown();
    }
}
