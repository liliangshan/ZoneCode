//! npx is npm's JavaScript entry point. Never run a global package manager or installer hooks.
use super::{Component, Issue, Package, Result, probe_version};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

// npm 10.9.4, sorted UTF-8 paths relative to package/, NUL, then the raw SHA-256 of each file.
// This is independent of the downloaded archive checksum: check the whole dependency tree on reuse.
const FILES: usize = 2274;
const TREE: &str = "a52782838c8955ab1ccbae1a931f00e9b910cc5339898c87607c7d0f25eb2689";

pub(super) fn verify(dir: &Path) -> Result<()> {
    let (bytes, files, tree) = fingerprint(dir)?;
    if bytes != 11580377 || files != FILES || tree != TREE {
        return Err(Issue::Integrity);
    }
    Ok(())
}

/// Hash the complete dependency tree, not just the npx entry script.
pub(super) fn fingerprint(dir: &Path) -> Result<(u64, usize, String)> {
    if !super::private_root(dir) {
        return Err(Issue::Integrity);
    }
    let mut pending = vec![dir.to_owned()];
    let mut files = BTreeMap::new();
    const LIMIT: u64 = 48 * 1024 * 1024;
    let mut budget = LIMIT;
    let mut entries = 0;
    while let Some(folder) = pending.pop() {
        for item in fs::read_dir(folder)? {
            entries += 1;
            if entries > 12000 {
                return Err(Issue::Integrity);
            }
            let item = item?;
            let path = item.path();
            let kind = item.file_type()?;
            if kind.is_dir() && super::private_root(&path) {
                pending.push(path);
            } else if kind.is_file() && files.len() < 8000 {
                let name = path
                    .strip_prefix(dir)
                    .map_err(|_| Issue::Integrity)?
                    .to_str()
                    .ok_or(Issue::Integrity)?
                    .replace('\\', "/");
                budget = budget
                    .checked_sub(item.metadata()?.len())
                    .ok_or(Issue::Integrity)?;
                files.insert(name, Sha256::digest(fs::read(path)?));
            } else {
                return Err(Issue::Integrity);
            }
        }
    }
    let count = files.len();
    let mut hash = Sha256::new();
    for (name, digest) in files {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(digest);
    }
    let actual: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok((LIMIT - budget, count, actual))
}

/// Called only after verifying the exact pinned registry tarball. Extract into a fresh, private
/// directory. Never overlay a running installation, follow links or fetch dependencies via npm.
pub(super) fn install(
    root: &Path,
    archive: &Path,
    target: &Path,
    version: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {
    let node = Package::current(Component::Node)?
        .installed(root)
        .ok_or(Issue::Stale)?;
    let staging = tempfile::tempdir_in(root)?;
    let unpacked = unpack(archive, staging.path())?;
    verify(&unpacked)?;
    if cancelled() {
        return Err(Issue::Stale);
    }
    if probe_version(
        &unpacked.join("bin/npx-cli.js"),
        Some(&node),
        Component::Npx,
    )?
    .to_string()
        != version
    {
        return Err(Issue::Integrity);
    }
    if cancelled() {
        return Err(Issue::Stale);
    }
    publish_dir(root, staging, &unpacked, target)?;
    Ok(target.join("bin/npx-cli.js"))
}

pub(super) fn publish_dir(
    root: &Path,
    staging: tempfile::TempDir,
    unpacked: &Path,
    target: &Path,
) -> Result<()> {
    // Keep the last tree recoverable until the verified replacement has been published.
    let old = staging.path().join("previous");
    let replacing = target.try_exists()?;
    if replacing {
        if !super::private_root(target) {
            return Err(Issue::Storage);
        }
        fs::rename(target, &old)?;
    }
    if let Err(err) = fs::rename(unpacked, target) {
        if replacing && fs::rename(&old, target).is_err() {
            let _ = staging.keep();
        }
        return Err(err.into());
    }
    #[cfg(unix)]
    fs::File::open(root)?.sync_all()?;
    Ok(())
}

/// Extract an authenticated npm distribution under a newly allocated directory.
pub(super) fn unpack(archive: &Path, staging: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    let tar = PathBuf::from(std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?)
        .join("System32/tar.exe");
    #[cfg(not(windows))]
    let tar = PathBuf::from("/usr/bin/tar");
    if !tar.is_absolute() {
        return Err(Issue::Unsupported);
    }
    let mut cmd = Command::new(tar);
    cmd.env_clear();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000).env(
            "SystemRoot",
            std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?,
        );
    }
    let status = cmd
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(staging)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !status.success() {
        return Err(Issue::Integrity);
    }
    let unpacked = staging.join("package");
    Ok(unpacked)
}
