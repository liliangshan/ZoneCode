//! Start a service exactly as the user configured it: `npx` or `node` plus the saved
//! arguments. No shell, no rewritten command and no inherited ZoneCode environment.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Runner {
    Npx,
    Node,
}

pub(crate) struct Service<'a> {
    pub runner: Runner,
    pub args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    /// The workspace. Relative script paths and the service itself use it.
    pub cwd: &'a Path,
    /// Default for services that support MCP_LOG_DIR, so they do not write into the project.
    pub logs: &'a Path,
}

pub(crate) struct Host<'a> {
    pub program: &'a Program,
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
    let (node, npx) = host.program.node_tools(service.cwd).ok_or(Issue::Tools)?;
    let bin = node_dir(host.home, node).map_err(|_| Issue::Start)?;
    let mut cmd = Command::new(node);
    if service.runner == Runner::Npx {
        cmd.arg(npx);
    }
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
    cmd.env("MCP_LOG_DIR", service.logs)
        .env("NPM_CONFIG_CACHE", host.home.join("npm-cache"))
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
    for (name, value) in service.env {
        // npm reads its settings in any case, and lower case would otherwise win or lose
        // depending on the platform. The user's own setting has to replace the default.
        let upper = name.to_ascii_uppercase();
        if upper.starts_with("NPM_CONFIG_") && *name != upper {
            cmd.env_remove(&upper);
        }
        cmd.env(name, value);
    }
    let configured = service
        .env
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value);
    cmd.env("PATH", search_path(&bin, configured)?)
        // Building a native module runs Python scripts inside the private npm. Their cache
        // files would change that folder, and it would fail its check on the next start.
        .env("PYTHONDONTWRITEBYTECODE", "1");
    Ok(cmd)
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
