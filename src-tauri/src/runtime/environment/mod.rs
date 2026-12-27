//! Private toolchain only. Inspection never downloads, reads PATH or trusts a saved executable path.
mod chromium;
#[cfg(feature = "lifecycle-probe")]
pub use chromium::stage_browser_fixture;
pub use chromium::{Browser, SetupPlan, SetupProgress};
mod npm;
mod packages;
mod updates;
pub use updates::{UpdateProgress, available_updates, update_tools};
#[cfg(test)]
mod tests;
use super::{Runtimes, Status, locked};
use crate::storage::{ProjectState, Store, recovery::Startup};
pub use packages::{Component, Package, Region, TransferProgress};

/// The npm source chosen during setup, shared by tool updates and MCP packages.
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
    Core,
    Browser,
    Stale,
}
type Result<T> = std::result::Result<T, Issue>;

/// The first pinned CLI that passes tests/mcp-cli.test.mjs.
const MCP_CLI: Version = Version::new(2, 1, 352);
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
    /// Taken from the verified package or sealed receipt, never from the file name.
    cli_version: Option<Version>,
    cli: PathBuf,
    node: PathBuf,
    npx: PathBuf,
}
impl Program {
    /// A directory laid out like an installed set. The files are never the user's tools.
    #[cfg(any(test, feature = "lifecycle-probe"))]
    pub fn fixture(dir: &Path) -> Self {
        let [cli, node, npx] = ["claude", "node", "npm/bin/npx-cli.js"].map(|name| dir.join(name));
        for path in [&cli, &node, &npx] {
            if !path.exists() {
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, b"fixture").unwrap();
            }
        }
        Self {
            cli_version: None,
            cli,
            node,
            npx,
        }
    }

    fn with_cli(mut self, version: &str) -> Self {
        self.cli_version = Version::parse(version).ok();
        self
    }

    /// Only use a CLI transcript format verified against the installed private CLI.
    pub fn transcript_version(&self) -> Option<String> {
        self.cli_version.as_ref().map(ToString::to_string)
    }

    /// Older CLIs miss tool list changes and run tools that have been switched off.
    /// Ordinary chat still works with them, so only third-party tools are withheld.
    pub fn supports_mcp(&self) -> bool {
        self.cli_version.as_ref().is_some_and(|v| *v >= MCP_CLI)
    }

    pub(super) fn command(&self, cwd: &Path) -> Option<Command> {
        self.checked(cwd).map(|()| Command::new(&self.cli))
    }

    /// Private Node and the npx entry, checked again immediately before a service starts.
    pub(crate) fn node_tools(&self, cwd: &Path) -> Option<(&Path, &Path)> {
        self.checked(cwd)
            .map(|()| (self.node.as_path(), self.npx.as_path()))
    }

    fn checked(&self, cwd: &Path) -> Option<()> {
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
        Some(())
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
            Ok(None) | Err(Issue::Integrity) => [Component::Cli, Component::Node, Component::Npx]
                .iter()
                .all(|&kind| Package::current(kind).is_ok_and(|p| p.installed(root).is_some())),
            Err(_) => false,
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
        match updates::active(store) {
            Ok(Some(active)) => return active.inspect(region),
            // A damaged set is never launched. The files pinned in this build are verified on
            // their own, so offer those instead of a check that can only fail again.
            Ok(None) | Err(Issue::Integrity) => {}
            Err(issue) => return Err(issue),
        }
        let cli = Tool::check(root, Component::Cli, None)?;
        let node = Tool::check(root, Component::Node, None)?;
        let node_path = node.ready.then(|| node.package.path(root));
        let npx = Tool::check(root, Component::Npx, node_path.as_deref())?;
        let program = (cli.ready && node.ready && npx.ready).then(|| Program {
            cli_version: Version::parse(&cli.package.version).ok(),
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
        // A set that became usable again, or a locked vault, needs a new review first.
        match updates::active(store) {
            Ok(None) | Err(Issue::Integrity) => {}
            Ok(Some(_)) => return Err(Issue::Stale),
            Err(issue) => return Err(issue),
        }
        packages::install_batch(root, &missing, cancelled, progress)?;
        let next = Self::review(store, roots, self.region)?;
        if next.program.is_none() {
            return Err(Issue::Integrity);
        }
        Ok(next)
    }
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
    /// The verified private tools, for services that run beside the chat.
    pub fn program(&self) -> Option<Program> {
        locked(&self.registry).program.clone()
    }
    /// Select only for future launches. Running, waiting and initialized areas retain their original handles.
    pub fn configure(&self, program: Option<Program>) {
        self.browsers.use_program(program.clone());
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
