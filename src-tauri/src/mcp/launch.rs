//! Start one local MCP service directly, never by evaluating a shell command line.
use super::Issue;
use crate::runtime::environment::Program;
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Runner {
    Npx,
    Node,
    External(String),
}

impl Runner {
    pub(super) fn parse(name: &str) -> Option<Self> {
        match name {
            "npx" => Some(Self::Npx),
            "node" => Some(Self::Node),
            _ if valid_program(name) => Some(Self::External(name.to_owned())),
            _ => None,
        }
    }

    /// Never disclose a saved path or the command line in a list or import preview.
    pub(super) fn kind(&self) -> &'static str {
        match self {
            Self::Npx => "npx",
            Self::Node => "node",
            Self::External(_) => "stdio",
        }
    }

    pub(super) fn may_download(&self) -> bool {
        !matches!(self, Self::Node)
    }
}

fn valid_program(name: &str) -> bool {
    if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
        return false;
    }
    let path = Path::new(name);
    let Some(file) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !path.is_absolute()
        && (name.starts_with('-')
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "._+-".contains(c)))
    {
        return false;
    }
    #[cfg(windows)]
    if path.is_absolute()
        && !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return false;
    }
    let lower = file.to_ascii_lowercase();
    !lower.ends_with(".cmd")
        && !lower.ends_with(".bat")
        && !matches!(
            lower.strip_suffix(".exe").unwrap_or(&lower),
            "sh" | "bash" | "zsh" | "dash" | "fish" | "cmd" | "powershell" | "pwsh"
        )
}

/// Resolve before setting the child's cwd. Preserve the selected filename (e.g. a
/// venv Python or uvx symlink) instead of invoking its real target under another name.
fn external(
    name: &str,
    cwd: &Path,
    configured: Option<&String>,
) -> Result<(Command, OsString), Issue> {
    let inherited = configured
        .map(OsString::from)
        .or_else(|| env::var_os("PATH"))
        .unwrap_or_default();
    let project = cwd.canonicalize().map_err(|_| Issue::Start)?;
    let dirs = crate::runtime::launch::tool_dirs(
        &inherited,
        env::home_dir().as_deref(),
        &[&project],
        configured.is_none(),
    );
    let path = env::join_paths(&dirs).map_err(|_| Issue::Start)?;
    let explicit = Path::new(name).is_absolute();
    let usable = |file: &Path| {
        let Ok(meta) = file.metadata() else {
            return false;
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return false;
            }
        }
        meta.is_file()
            && (explicit
                || file
                    .canonicalize()
                    .is_ok_and(|real| !real.starts_with(&project)))
    };
    // Do not let Windows search the working directory or implicitly invoke cmd.exe.
    #[cfg(windows)]
    let name = if name.to_ascii_lowercase().ends_with(".exe") {
        name.to_owned()
    } else {
        format!("{name}.exe")
    };
    let name = Path::new(&name);
    let program = if explicit {
        Some(name.to_owned()).filter(|file| usable(file))
    } else {
        dirs.iter()
            .map(|dir| dir.join(name))
            .find(|file| usable(file))
    }
    .ok_or(Issue::Executable)?;
    Ok((Command::new(program), path))
}

pub(crate) struct Service<'a> {
    pub runner: &'a Runner,
    pub args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    /// The workspace. Relative script paths and the service itself use it.
    pub cwd: &'a Path,
    /// Default for services that support MCP_LOG_DIR, so they do not write into the project.
    pub logs: &'a Path,
}

pub(crate) struct Host<'a> {
    pub program: Option<&'a Program>,
    /// App-owned: the shared npm cache and the directory placed first in PATH.
    pub home: &'a Path,
    /// Only an explicit retest looks for a newer package version.
    pub refresh: bool,
}

/// npx and many packages run `node` again by name. Expose the verified private binary
/// under that name in a directory containing nothing else.
fn node_dir(home: &Path, node: &Path) -> io::Result<PathBuf> {
    let key = {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(node.as_os_str().as_encoded_bytes());
        digest[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let dir = home.join("bin").join(key);
    let link = dir.join(format!("node{}", env::consts::EXE_SUFFIX));
    if !same_file::is_same_file(&link, node).unwrap_or(false) {
        fs::create_dir_all(&dir)?;
        // Build beside the target and rename, so a concurrent start never sees a gap.
        let staged = tempfile::tempdir_in(&dir)?;
        let next = staged.path().join("node");
        #[cfg(unix)]
        std::os::unix::fs::symlink(node, &next)?;
        #[cfg(windows)]
        fs::hard_link(node, &next).or_else(|_| fs::copy(node, &next).map(|_| ()))?;
        fs::rename(&next, &link)?;
    }
    Ok(dir)
}

fn search_path(node: &Path, configured: Option<&String>) -> Result<OsString, Issue> {
    let mut dirs = vec![node.to_owned()];
    if let Some(path) = configured {
        dirs.extend(env::split_paths(path));
    } else {
        #[cfg(unix)]
        dirs.extend(
            [
                "/usr/local/bin",
                "/opt/homebrew/bin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin",
            ]
            .map(PathBuf::from),
        );
        #[cfg(windows)]
        if let Some(root) = env::var_os("SystemRoot").map(PathBuf::from) {
            dirs.extend([root.join("System32"), root]);
        }
    }
    env::join_paths(dirs).map_err(|_| Issue::Start)
}

pub(crate) fn command(service: &Service<'_>, host: &Host<'_>) -> Result<Command, Issue> {
    let configured = service
        .env
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value);
    let (mut cmd, path) = match service.runner {
        Runner::External(name) => external(name, service.cwd, configured)?,
        Runner::Node | Runner::Npx => {
            let (node, npx) = host
                .program
                .and_then(|program| program.node_tools(service.cwd))
                .ok_or(Issue::Tools)?;
            let bin = node_dir(host.home, node).map_err(|_| Issue::Start)?;
            let mut cmd = Command::new(node);
            if matches!(service.runner, Runner::Npx) {
                cmd.arg(npx);
            }
            (cmd, search_path(&bin, configured)?)
        }
    };
    cmd.args(service.args)
        .current_dir(service.cwd)
        .stderr(Stdio::piped())
        .env_clear();
    // Enough to locate the user's own files and temporary space. Provider keys, proxies,
    // NODE_OPTIONS and every other ZoneCode variable stay behind.
    #[cfg(unix)]
    let system = ["USER", "LOGNAME", "LANG", "LC_ALL", "TMPDIR"];
    #[cfg(windows)]
    let system = [
        "SystemRoot",
        "WINDIR",
        "ComSpec",
        "PATHEXT",
        "TEMP",
        "TMP",
        "USERNAME",
        "APPDATA",
        "LOCALAPPDATA",
        "ProgramData",
        "ProgramFiles",
    ];
    for name in system {
        if let Some(value) = env::var_os(name) {
            cmd.env(name, value);
        }
    }
    if let Some(home) = env::home_dir() {
        cmd.env("HOME", &home).env("USERPROFILE", home);
    }
    cmd.env("MCP_LOG_DIR", service.logs);
    if !matches!(service.runner, Runner::External(_)) {
        cmd.env("NPM_CONFIG_CACHE", host.home.join("npm-cache"))
            .env(
                "NPM_CONFIG_REGISTRY",
                // The place where packages are published. Mirrors lag behind and lack some of them.
                // Another one can be chosen in the configuration of the service.
                "https://registry.npmjs.org/",
            )
            // A bare package name otherwise moves to the newest version on any start.
            .env(
                if host.refresh {
                    "NPM_CONFIG_PREFER_ONLINE"
                } else {
                    "NPM_CONFIG_PREFER_OFFLINE"
                },
                "true",
            )
            .env("NPM_CONFIG_UPDATE_NOTIFIER", "false")
            .env("NPM_CONFIG_AUDIT", "false")
            .env("NPM_CONFIG_FUND", "false");
    }
    for (name, value) in service.env {
        // npm reads its settings in any case, and lower case would otherwise win or lose
        // depending on the platform. The user's own setting has to replace the default.
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("NPM_CONFIG_") && *name != upper {
            cmd.env_remove(&upper);
        }
        cmd.env(name, value);
    }
    cmd.env("PATH", path);
    if !matches!(service.runner, Runner::External(_)) {
        // Python bytecode in the private npm tree would break its integrity check.
        cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    }
    Ok(cmd)
}

/// Some CLIs echo arguments to stderr. Protect both `--option=value` and standalone
/// values, but leave flags and the program's own short words readable.
pub(super) fn local_secrets(
    runner: &Runner,
    args: &[String],
    env: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut out = secrets(env.iter());
    if let Runner::External(name) = runner {
        for arg in args.iter().chain([name]) {
            let value = arg.split_once('=').map_or(arg.as_str(), |(_, value)| value);
            if !value.trim().is_empty() && (value.len() >= 4 || value != arg) {
                out.push(value.to_owned());
                let quoted = serde_json::Value::from(value).to_string();
                out.push(quoted[1..quoted.len() - 1].to_owned());
            }
        }
        out.sort_by_key(|s| std::cmp::Reverse(s.len()));
        out.dedup();
    }
    out
}

/// Values that must not appear in a diagnostic: everything under a sensitive name, and any
/// other value long enough to be recognisable. `true` or a port number stays readable.
pub(crate) fn secrets<'a>(
    fields: impl IntoIterator<Item = (&'a String, &'a String)>,
) -> Vec<String> {
    let mut out = Vec::new();
    for (name, value) in fields {
        let upper = name.to_ascii_uppercase();
        let sensitive = [
            "PASS",
            "TOKEN",
            "SECRET",
            "KEY",
            "AUTH",
            "CREDENTIAL",
            "COOKIE",
        ]
        .iter()
        .any(|part| upper.contains(part));
        if value.trim().is_empty() || !(sensitive || value.len() >= 8) {
            continue;
        }
        out.push(value.clone());
        let escaped = serde_json::Value::from(value.as_str()).to_string();
        out.push(escaped[1..escaped.len() - 1].to_owned());
        // A pasted private key is usually printed line by line.
        out.extend(
            value
                .lines()
                .map(str::trim)
                .filter(|line| line.len() >= 16)
                .map(str::to_owned),
        );
        if let Some((_, token)) = value.split_once(' ').filter(|_| sensitive) {
            out.push(token.trim().to_owned());
        }
    }
    out.retain(|s| !s.is_empty());
    // Longest first, so a shorter value never leaves part of a longer one behind.
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out.dedup();
    out
}

#[cfg(test)]
pub(crate) mod tests;
