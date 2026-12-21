//! Local MCP: one directly spawned, explicitly chosen entry and one bounded NDJSON worker per panel.
use super::{Issue, Result, Scope, Selection, Session, wire::LIMIT};
use crate::{
    runtime::environment::{self, Component, Package},
    storage::Store,
};
use semver::{Version, VersionReq};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
};
use tokio::sync::oneshot;

/// Native picker capability. A caller cannot replace the program or pass arbitrary shell arguments.
pub(super) struct Entry {
    path: PathBuf,
    hash: [u8; 32],
    node: Option<PathBuf>,
    engines: Vec<VersionReq>,
    pub info: Selection,
}

/// Verify a regular entry outside the user's projects and bind consent to its exact contents.
fn fingerprint(path: &Path, roots: &[PathBuf]) -> Result<[u8; 32]> {
    if !path.is_absolute()
        || roots.iter().any(|p| path.starts_with(p))
        || path.canonicalize().ok().as_deref() != Some(path)
    {
        return Err(Issue::Invalid);
    }
    let meta = path.symlink_metadata().map_err(|_| Issue::Invalid)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 512 * 1024 * 1024 {
        return Err(Issue::Invalid);
    }
    let mut file = fs::File::open(path).map_err(|_| Issue::Invalid)?;
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|_| Issue::Invalid)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().into())
}

/// Respect the closest package's declared Node range. Standalone scripts default to Node 18 or newer.
fn requirement(path: &Path) -> Result<Vec<VersionReq>> {
    for dir in path.ancestors().skip(1).take(2) {
        let manifest = dir.join("package.json");
        if !manifest.exists() {
            continue;
        }
        if !manifest
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() < 256 * 1024)
        {
            return Err(Issue::Dependency);
        }
        let data: Value =
            serde_json::from_slice(&fs::read(manifest).map_err(|_| Issue::Dependency)?)
                .map_err(|_| Issue::Dependency)?;
        if let Some(range) = data["engines"].get("node") {
            return range
                .as_str()
                .ok_or(Issue::Dependency)?
                .split("||")
                .map(|part| {
                    let range = part
                        .split_whitespace()
                        .map(|s| s.trim_end_matches(','))
                        .collect::<Vec<_>>()
                        .join(", ");
                    VersionReq::parse(&range).map_err(|_| Issue::Dependency)
                })
                .collect();
        }
        break;
    }
    Ok(vec![VersionReq::STAR])
}

impl Entry {
    /// Never probe an arbitrary selected executable. Only JavaScript selection may look for Node.
    pub(super) fn inspect(store: &Store, path: &Path) -> Result<Self> {
        Self::inspect_with(store, path, environment::tool_node)
    }

    /// Keep runtime discovery injectable for the no-Node fixture without modifying the machine's PATH.
    pub(super) fn inspect_with(
        store: &Store,
        path: &Path,
        find: impl FnOnce(&Path, &[PathBuf], &[VersionReq]) -> Option<PathBuf>,
    ) -> Result<Self> {
        let roots = store.workspace_roots().map_err(|_| Issue::Stale)?;
        if !path.is_absolute() || roots.iter().any(|root| path.starts_with(root)) {
            return Err(Issue::Invalid);
        }
        let path = path.canonicalize().map_err(|_| Issue::Invalid)?;
        let hash = fingerprint(&path, &roots)?;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let javascript = matches!(ext.as_str(), "js" | "mjs" | "cjs");
        let mut node = None;
        let mut engines = Vec::new();
        let mut install = None;
        if javascript {
            engines = requirement(&path)?;
            node = find(&store.runtime_root(), &roots, &engines);
            if node.is_none() {
                let package = Package::current(Component::Node).map_err(|_| Issue::Dependency)?;
                let version = Version::parse(&package.version).map_err(|_| Issue::Dependency)?;
                if !engines.iter().any(|r| r.matches(&version)) {
                    return Err(Issue::Dependency);
                }
                install = Some(package);
            }
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if !path
                    .metadata()
                    .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
                {
                    return Err(Issue::Invalid);
                }
            }
            #[cfg(windows)]
            if ext != "exe" {
                return Err(Issue::Invalid);
            }
        }
        let name = path
            .to_str()
            .filter(|p| !p.chars().any(char::is_control))
            .ok_or(Issue::Invalid)?
            .to_owned();
        Ok(Self {
            path,
            hash,
            node,
            engines,
            info: Selection {
                name,
                javascript,
                install,
            },
        })
    }

    /// Recheck consent, binary identity and project eligibility after the optional verified installation.
    pub(super) fn start(
        self,
        store: &Store,
        scope: Scope,
        session: &Session,
        install: bool,
    ) -> Result<Pipe> {
        // Keep the launch lease until all installer and probe subprocesses have been reaped.
        // Disconnect signals cancellation before taking this lock, so quit cannot orphan a download.
        let mut holder = session.child.lock().map_err(|_| Issue::Exited)?;
        session.live()?;
        if install != self.info.install.is_some() {
            return Err(Issue::Dependency);
        }
        let roots = store.workspace_roots().map_err(|_| Issue::Stale)?;
        let root = store.runtime_root();
        let node = if install {
            Some(
                environment::install_tool_node(&root, &roots, &|| session.live().is_err())
                    .map_err(|_| {
                        if session.live().is_err() {
                            Issue::Cancelled
                        } else {
                            Issue::Dependency
                        }
                    })?,
            )
        } else {
            self.node
        };
        session.live()?;
        scope.check(store)?;
        let roots = store.workspace_roots().map_err(|_| Issue::Stale)?;
        if fingerprint(&self.path, &roots)? != self.hash {
            return Err(Issue::Stale);
        }
        let mut cmd = if let Some(node) = node {
            if environment::tool_node(&root, &roots, &self.engines).as_ref() != Some(&node) {
                return Err(Issue::Dependency);
            }
            let mut cmd = Command::new(node);
            cmd.arg(&self.path);
            cmd
        } else {
            Command::new(&self.path)
        };
        let home = tempfile::tempdir().map_err(|_| Issue::Exited)?;
        cmd.env_clear()
            .current_dir(home.path())
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("TMPDIR", home.path())
            .env("TEMP", home.path())
            .env("TMP", home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0).env("PATH", "/usr/bin:/bin");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000).env(
                "SystemRoot",
                std::env::var_os("SystemRoot").ok_or(Issue::Exited)?,
            );
        }
        session.live()?;
        let mut guard = ChildGuard {
            child: cmd.spawn().map_err(|_| Issue::Exited)?,
            _home: home,
        };
        let mut stdin = guard.child.stdin.take().ok_or(Issue::Exited)?;
        let mut stdout = BufReader::new(guard.child.stdout.take().ok_or(Issue::Exited)?);
        let (tx, rx) = mpsc::sync_channel::<Request>(1);
        thread::Builder::new()
            .name("mcp-stdio".into())
            .spawn(move || {
                while let Ok((message, response)) = rx.recv() {
                    let result = exchange(&message, &mut stdin, &mut stdout);
                    let failed = result.is_err();
                    if response.send(result).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(|_| Issue::Exited)?;
        *holder = Some(guard);
        Ok(Pipe(tx))
    }
}

/// The sole owner of the OS child and its private home. Never accept an IPC PID.
pub(super) struct ChildGuard {
    pub(super) child: Child,
    _home: tempfile::TempDir,
}
impl Drop for ChildGuard {
    /// Terminate the private macOS process group before reaping the direct child, including on timeout.
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Ok(pid) = i32::try_from(self.child.id())
            && pid > 1
        {
            // SAFETY: spawn created a distinct group; its leader has not yet been reaped or reused.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

type Request = (Value, oneshot::Sender<Result<Value>>);
/// Serialize request/response pairs without blocking the async executor on a dead pipe.
pub(super) struct Pipe(mpsc::SyncSender<Request>);
impl Pipe {
    /// The channel is bounded and never retries an ambiguous tool invocation.
    pub(super) async fn send(&self, message: Value) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.0.try_send((message, tx)).map_err(|_| Issue::Exited)?;
        rx.await.map_err(|_| Issue::Exited)?
    }
}

/// Bound NDJSON frames and unsolicited notifications. Partial lines and EOF are never successful replies.
fn exchange(message: &Value, input: &mut impl Write, output: &mut impl BufRead) -> Result<Value> {
    serde_json::to_writer(&mut *input, message).map_err(|_| Issue::Exited)?;
    input
        .write_all(b"\n")
        .and_then(|_| input.flush())
        .map_err(|_| Issue::Exited)?;
    if message.get("id").is_none() {
        return Ok(Value::Null);
    }
    for _ in 0..32 {
        let mut line = Vec::new();
        let n = Read::by_ref(output)
            .take(LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| Issue::Exited)?;
        if n == 0 {
            return Err(Issue::Exited);
        }
        if n > LIMIT || line.last() != Some(&b'\n') {
            return Err(Issue::Protocol);
        }
        let frame: Value = serde_json::from_slice(&line).map_err(|_| Issue::Protocol)?;
        if !super::wire::notification(&frame) {
            return Ok(frame);
        }
    }
    Err(Issue::Protocol)
}
