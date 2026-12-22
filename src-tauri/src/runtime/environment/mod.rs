//! Private toolchain only. Inspection never downloads, reads PATH or trusts a saved executable path.
mod npm;
mod packages;
mod updates;
pub use updates::{UpdateProgress, update_tools};
#[cfg(test)]
mod tests;
use super::{Runtimes, Status, locked};
use crate::storage::{ProjectState, Store, recovery::Startup};
pub use packages::{Component, Package, Region, TransferProgress};
use semver::Version;
use serde::Serialize;
use std::{
    env,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    Unsupported,
    Download,
    Integrity,
    Storage,
    Incompatible,
    Stale,
}
type Result<T> = std::result::Result<T, Issue>;
impl From<io::Error> for Issue {
    fn from(_: io::Error) -> Self {
        Self::Storage
    }
}

fn private_root(path: &Path) -> bool {
    path.is_absolute()
        && path.symlink_metadata().is_ok_and(|m| m.is_dir())
        && path.canonicalize().is_ok_and(|p| p == path)
}

/// Return whether the one private runtime directory exists. Never enumerate host tools.
fn check_root(root: &Path, roots: &[PathBuf]) -> Result<bool> {
    if !root.is_absolute()
        || roots
            .iter()
            .any(|p| root.starts_with(p) || p.starts_with(root))
    {
        return Err(Issue::Storage);
    }
    match root.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Ok(_) if private_root(root) => Ok(true),
        _ => Err(Issue::Storage),
    }
}

/// Created only after all three private tools pass verification. Recheck paths before each spawn.
#[cfg_attr(test, derive(Default))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    cli: PathBuf,
    node: PathBuf,
    npx: PathBuf,
}
impl Program {
    #[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn use_345_fixture(&mut self, source: &std::ffi::OsStr) {
        let target = self.cli.with_file_name("claude-2.1.345-fixture");
        assert!(!target.exists());
        std::fs::copy(source, &target).unwrap();
        assert_eq!(
            crate::storage::digest(&std::fs::read(&target).unwrap()),
            "5aa4a299fe6fc9d03003c1e98684b2f27ccb9ebf0f29fd0467e98eacd5ab737c"
        );
        assert_eq!(
            probe_version(&target, None, Component::Cli)
                .unwrap()
                .to_string(),
            "2.1.345"
        );
        self.cli = target;
    }

    pub(super) fn command(&self, cwd: &Path) -> Option<Command> {
        let root = self.cli.parent()?;
        if !private_root(root) || root.starts_with(cwd) || cwd.starts_with(root) {
            return None;
        }
        for path in [&self.cli, &self.node, &self.npx] {
            if !path.starts_with(root)
                || !path.symlink_metadata().ok()?.is_file()
                || path.canonicalize().ok()? != *path
            {
                return None;
            }
        }
        Some(Command::new(&self.cli))
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Tool {
    #[serde(flatten)]
    pub package: Package,
    pub installed: bool,
    pub ready: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Inspection {
    pub token: Uuid,
    pub region: Region,
    pub tools: [Tool; 3],
    #[serde(skip)]
    pub program: Option<Program>,
}

/// No shell, user settings, global npm, project cwd or inherited credentials. npx receives
/// --version only and is always invoked by absolute private Node and JS entry paths.
fn probe(path: &Path, node: Option<&Path>, flag: &str) -> Result<String> {
    let home = tempfile::tempdir()?;
    let mut cmd = Command::new(node.unwrap_or(path));
    if node.is_some() {
        cmd.arg(path);
    }
    cmd.env_clear()
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("CLAUDE_CONFIG_DIR", home.path())
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_AUTOUPDATER", "1")
        // Use npm's uppercase environment spelling consistently with this private process.
        // Lowercase npm_* literals can be pooled with adjacent strings in a release binary.
        .env("NPM_CONFIG_OFFLINE", "true")
        .env("NPM_CONFIG_CACHE", home.path().join("cache"))
        .env("NPM_CONFIG_UPDATE_NOTIFIER", "false")
        .env("NPM_CONFIG_IGNORE_SCRIPTS", "true")
        .env("NPM_CONFIG_USERCONFIG", home.path().join("user.npmrc"))
        .env("NPM_CONFIG_GLOBALCONFIG", home.path().join("global.npmrc"));
    for name in ["SystemRoot", "WINDIR", "TEMP", "TMP", "TMPDIR"] {
        if let Some(v) = env::var_os(name) {
            cmd.env(name, v);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .arg(flag)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| Issue::Incompatible)?;
    let stdout = child.stdout.take().ok_or(Issue::Incompatible)?;
    let (send, receive) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let mut out = String::new();
        if stdout.take(131073).read_to_string(&mut out).is_ok() && out.len() <= 131072 {
            let _ = send.send(out);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => {
                return receive
                    .recv_timeout(Duration::from_millis(300))
                    .map_err(|_| Issue::Incompatible);
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Issue::Incompatible);
            }
        }
    }
}

fn probe_version(path: &Path, node: Option<&Path>, component: Component) -> Result<Version> {
    if (component == Component::Npx) != node.is_some() {
        return Err(Issue::Incompatible);
    }
    let output = probe(path, node, "--version")?;
    let text = match component {
        Component::Cli => output.trim().strip_suffix(" (Claude Code)"),
        Component::Node => output.trim().strip_prefix('v'),
        Component::Npx => Some(output.trim()),
    }
    .ok_or(Issue::Incompatible)?;
    let version = Version::parse(text).map_err(|_| Issue::Incompatible)?;
    if !version.pre.is_empty() || !version.build.is_empty() {
        return Err(Issue::Incompatible);
    }
    if component == Component::Cli {
        let help = probe(path, None, "--help")?;
        if ![
            "--bare",
            "--input-format",
            "--output-format",
            "stream-json",
            "--strict-mcp-config",
            "--setting-sources",
            "--session-id",
            "--tools",
            "--resume",
        ]
        .iter()
        .all(|s| help.contains(s))
        {
            return Err(Issue::Incompatible);
        }
    }
    Ok(version)
}

impl Tool {
    fn check(root: &Path, component: Component, node: Option<&Path>) -> Result<Self> {
        let package = Package::current(component)?;
        let path = package.installed(root);
        let waiting = component == Component::Npx && node.is_none();
        // A verified npx tree is retained while Node is missing. Never ask to download it twice.
        let installed = path.is_some_and(|path| {
            waiting
                || probe_version(&path, node, component)
                    .is_ok_and(|version| version.to_string() == package.version)
        });
        Ok(Self {
            package,
            installed,
            ready: installed && !waiting,
        })
    }
}

impl Inspection {
    /// Digest-only startup check for configured users without an open project. No process is launched.
    pub fn present(store: &Store, roots: &[PathBuf]) -> bool {
        let root = &store.runtime_root();
        if check_root(root, roots) != Ok(true) {
            return false;
        }
        match updates::active(store) {
            Ok(Some(_)) => true,
            Err(_) => false,
            Ok(None) => [Component::Cli, Component::Node, Component::Npx]
                .iter()
                .all(|&kind| Package::current(kind).is_ok_and(|p| p.installed(root).is_some())),
        }
    }

    pub fn discover(store: &Store, roots: &[PathBuf]) -> Result<Self> {
        Self::review(store, roots, Region::International)
    }

    /// No runtime directory means a clean install. Build the pinned manifest without
    /// looking for individual executables or launching any version probes.
    pub fn review(store: &Store, roots: &[PathBuf], region: Region) -> Result<Self> {
        let root = &store.runtime_root();
        if !check_root(root, roots)? {
            let missing = |component| -> Result<Tool> {
                Ok(Tool {
                    package: Package::for_region(component, region)?,
                    installed: false,
                    ready: false,
                })
            };
            return Ok(Self {
                token: Uuid::new_v4(),
                region,
                tools: [
                    missing(Component::Cli)?,
                    missing(Component::Node)?,
                    missing(Component::Npx)?,
                ],
                program: None,
            });
        }
        if let Some(active) = updates::active(store)? {
            return active.inspect(region);
        }
        let cli = Tool::check(root, Component::Cli, None)?;
        let node = Tool::check(root, Component::Node, None)?;
        let node_path = node.ready.then(|| node.package.path(root));
        let npx = Tool::check(root, Component::Npx, node_path.as_deref())?;
        let program = (cli.ready && node.ready && npx.ready).then(|| Program {
            cli: cli.package.path(root),
            node: node.package.path(root),
            npx: npx.package.path(root),
        });
        let mut tools = [cli, node, npx];
        for tool in &mut tools {
            tool.package = Package::for_region(tool.package.component, region)?;
        }
        Ok(Self {
            token: Uuid::new_v4(),
            region,
            tools,
            program,
        })
    }

    /// One authorization covers exactly the missing entries shown by this review.
    pub fn install_missing(
        &self,
        store: &Store,
        roots: &[PathBuf],
        token: Uuid,
        cancelled: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(TransferProgress) + Sync),
    ) -> Result<Self> {
        let root = &store.runtime_root();
        check_root(root, roots)?;
        if self.token != token || cancelled() || self.program.is_some() {
            return Err(Issue::Stale);
        }
        let missing = self
            .tools
            .iter()
            .filter(|tool| !tool.installed)
            .map(|t| &t.package)
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return Err(Issue::Stale);
        }
        // Recheck the vault before downloading. A missing directory must not
        // silently replace a currently selected, but unavailable, tool set.
        if store.runtime_seal().map_err(|_| Issue::Storage)?.is_some() {
            return Err(Issue::Integrity);
        }
        packages::install_batch(root, &missing, cancelled, progress)?;
        let next = Self::review(store, roots, self.region)?;
        if next.program.is_none() {
            return Err(Issue::Integrity);
        }
        Ok(next)
    }
}

/// MCP uses the same pinned private Node, never the system executable.
pub(crate) fn tool_node(
    store: &Store,
    roots: &[PathBuf],
    engines: &[semver::VersionReq],
) -> Option<PathBuf> {
    let root = &store.runtime_root();
    check_root(root, roots).ok()?;
    if let Some(active) = updates::active(store).ok()? {
        let path = active.program.node;
        let version = probe_version(&path, None, Component::Node).ok()?;
        return (version.to_string() == active.versions[1]
            && engines.iter().any(|r| r.matches(&version)))
        .then_some(path);
    }
    let package = Package::current(Component::Node).ok()?;
    let node = package.installed(root)?;
    let version = probe_version(&node, None, Component::Node).ok()?;
    (version.to_string() == package.version && engines.iter().any(|r| r.matches(&version)))
        .then_some(node)
}

pub(crate) fn install_tool_node(
    store: &Store,
    roots: &[PathBuf],
    cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {
    let root = &store.runtime_root();
    check_root(root, roots)?;
    if updates::active(store)?.is_some() {
        return Err(Issue::Incompatible);
    }
    Package::current(Component::Node)?.install_cancellable(root, cancelled)
}

/// Explicit, opt-in fixture inputs only. No fixture path is available to the shipping app.
#[cfg(any(test, feature = "lifecycle-probe"))]
pub fn stage_fixture(store: &Store) -> Result<Inspection> {
    let root = store.runtime_root();
    let roots = store.workspace_roots().map_err(|_| Issue::Storage)?;
    check_root(&root, &roots)?;
    for (kind, key) in [
        (Component::Cli, "ZONECODE_TEST_CLI"),
        (Component::Node, "ZONECODE_TEST_NODE_ARCHIVE"),
        (Component::Npx, "ZONECODE_TEST_NPM_ARCHIVE"),
    ] {
        let file = PathBuf::from(env::var_os(key).ok_or(Issue::Storage)?);
        if !file.is_absolute() {
            return Err(Issue::Storage);
        }
        Package::current(kind)?.replay(&root, &file)?;
    }
    if store.unlock_vault(false) != "ready" {
        return Err(Issue::Storage);
    }
    let plan = Inspection::discover(store, &roots)?;
    plan.program.as_ref().ok_or(Issue::Incompatible)?;
    Ok(plan)
}

impl Runtimes {
    pub fn configured(&self) -> bool {
        locked(&self.registry).program.is_some()
    }
    /// Select only for future launches. Running, waiting and initialized areas retain their original handles.
    pub fn configure(&self, program: Option<Program>) {
        locked(&self.registry).program = program;
    }
    /// Retry only dormant slots in still-open projects.
    pub fn activate(
        &self,
        store: &Store,
        startup: &Startup,
        program: Program,
    ) -> Result<Vec<super::State>> {
        let rows = store.list_projects().map_err(|_| Issue::Storage)?;
        self.configure(Some(program));
        let prior = self.states();
        for row in rows
            .into_iter()
            .filter(|p| p.state == ProjectState::Open && p.closing.is_none())
        {
            for state in prior.iter().filter(|s| {
                s.project_id == row.project_id
                    && matches!(s.status, Status::Missing | Status::Failed)
            }) {
                self.retry(
                    store,
                    startup,
                    row.project_id,
                    state.chat_area,
                    state.generation,
                );
            }
            self.open(store, startup, row.project_id);
        }
        Ok(self.states())
    }
}
