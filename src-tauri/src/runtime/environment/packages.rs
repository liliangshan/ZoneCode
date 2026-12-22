//! Pinned official packages. The renderer never supplies a URL, digest, filename or executable argument.
use super::{Issue, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// npx is shipped by the official npm distribution, not the deprecated standalone package.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Component {
    Cli,
    Node,
    Npx,
}

/// Only byte counts from the current transfer's staging file cross the desktop boundary.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct TransferProgress {
    pub component: Component,
    pub received: u64,
}

/// Only these two destinations may be selected. The UI cannot submit a host or URL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Region {
    China,
    International,
}

/// Version, byte count and SHA-256 are pinned to the same upstream release for this target.
#[derive(Clone, Debug, Serialize)]
pub struct Package {
    pub component: Component,
    pub version: String,
    pub bytes: u64,
    pub source: &'static str,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    hash: &'static str,
    #[serde(skip)]
    member: Option<String>,
}

impl Package {
    /// Source: Claude Code 2.1.141 manifest.json and Node v22.22.0 SHASUMS256.txt, not a mutable latest URL.
    pub fn current(component: Component) -> Result<Self> {
        Self::target(component, std::env::consts::OS, std::env::consts::ARCH)
    }

    /// Fail closed on unsupported architectures; never substitute another platform or a mirror.
    fn target(component: Component, os: &str, arch: &str) -> Result<Self> {
        let platform = match os {
            "macos" => "darwin",
            "windows" => "win32",
            _ => return Err(Issue::Unsupported),
        };
        let cpu = match arch {
            "aarch64" => "arm64",
            "x86_64" => "x64",
            _ => return Err(Issue::Unsupported),
        };
        let windows = os == "windows";
        let arm = cpu == "arm64";
        let (bytes, hash) = match (component, windows, arm) {
            (Component::Npx, _, _) => (
                2714849,
                "4bfba8a0c823024d1926ec9d97a37a00eb60fd2adf44b3d34a686fc32e8f51e4",
            ),
            (Component::Cli, false, true) => (
                207076896,
                "31ac95bb19a33b1d0cddd3f3ff594bf8bfd2be5051cd2af7867109641cab705e",
            ),
            (Component::Cli, false, false) => (
                209591056,
                "fa9000fdf4a522fcaf30ea283555aca2ba5d0e76cdb8842154b7735b558c7c25",
            ),
            (Component::Cli, true, true) => (
                224374432,
                "f622af48157bce7a24905fa6121191f5a472800ed9f77fa41c59bd5ecd161285",
            ),
            (Component::Cli, true, false) => (
                228410016,
                "3ab326c39d195dbe394c173f31126d880a80270f98ade74ef555429e2dadb19f",
            ),
            (Component::Node, false, true) => (
                49923798,
                "5ed4db0fcf1eaf84d91ad12462631d73bf4576c1377e192d222e48026a902640",
            ),
            (Component::Node, false, false) => (
                51092392,
                "5ea50c9d6dea3dfa3abb66b2656f7a4e1c8cef23432b558d45fb538c7b5dedce",
            ),
            (Component::Node, true, true) => (
                75934720,
                "fd44256121597d6a3707f4c7730b4e3733eacb5a95cc78a099f601d7e7f8290d",
            ),
            (Component::Node, true, false) => (
                85804032,
                "bae898add4643fcf890a83ad8ae56e20dce7e781cab161a53991ceba70c99ffb",
            ),
        };
        let (source, version, url, member) = match component {
            Component::Npx => (
                "registry.npmjs.org",
                "10.9.4",
                "https://registry.npmjs.org/npm/-/npm-10.9.4.tgz".into(),
                None,
            ),
            Component::Cli => {
                let name = if windows { "claude.exe" } else { "claude" };
                (
                    "storage.googleapis.com",
                    "2.1.141",
                    format!(
                        "https://storage.googleapis.com/claude-code-dist-86c565f3-f756-42ad-8dfa-d59b1c096819/claude-code-releases/2.1.141/{platform}-{cpu}/{name}"
                    ),
                    None,
                )
            }
            Component::Node => {
                let dir = format!("node-v22.22.0-darwin-{cpu}");
                let file = if windows {
                    format!("win-{cpu}/node.exe")
                } else {
                    format!("{dir}.tar.gz")
                };
                (
                    "nodejs.org",
                    "22.22.0",
                    format!("https://nodejs.org/dist/v22.22.0/{file}"),
                    (!windows).then(|| format!("{dir}/bin/node")),
                )
            }
        };
        Ok(Self {
            component,
            version: version.into(),
            source,
            bytes,
            hash,
            url,
            member,
        })
    }

    /// China uses the mirror's final HTTPS URLs, not a redirect or a user-provided registry.
    /// Platform npm archives contain the same executable as the direct official release.
    pub(super) fn for_region(component: Component, region: Region) -> Result<Self> {
        Self::regional(
            component,
            region,
            std::env::consts::OS,
            std::env::consts::ARCH,
        )
    }

    fn regional(component: Component, region: Region, os: &str, arch: &str) -> Result<Self> {
        let mut package = Self::target(component, os, arch)?;
        if region == Region::International {
            return Ok(package);
        }
        package.source = "cdn.npmmirror.com";
        let path = match component {
            Component::Node => format!(
                "binaries/node/{}",
                package
                    .url
                    .strip_prefix("https://nodejs.org/dist/")
                    .ok_or(Issue::Integrity)?
            ),
            Component::Npx => format!("packages/npm/{0}/npm-{0}.tgz", package.version),
            Component::Cli => {
                let (target, bytes, hash) = match (os, arch) {
                    ("macos", "aarch64") => (
                        "darwin-arm64",
                        61461972,
                        "bb1424f8ea0b9db945aef6e7c05674e0e71fb34dfae80c9b353663e941f643b3",
                    ),
                    ("macos", "x86_64") => (
                        "darwin-x64",
                        62945272,
                        "1d3fa1ed5d42aa9a730c46cd3482f69d6ee968b8bf3dfc1f500a1b03593c987e",
                    ),
                    ("windows", "aarch64") => (
                        "win32-arm64",
                        70809897,
                        "02c703f72c9f73b6e1291855d58a66c75cb240d8f8d4528f1adacd92e5dc697e",
                    ),
                    ("windows", "x86_64") => (
                        "win32-x64",
                        72142648,
                        "fad6be899af8506f293fde460993f1e235502f02f1ae835dd131cccc93081371",
                    ),
                    _ => return Err(Issue::Unsupported),
                };
                package.bytes = bytes;
                package.hash = hash;
                package.member = Some(
                    if os == "windows" {
                        "package/claude.exe"
                    } else {
                        "package/claude"
                    }
                    .into(),
                );
                format!(
                    "packages/%40anthropic-ai/claude-code-{target}/{0}/claude-code-{target}-{0}.tgz",
                    package.version
                )
            }
        };
        package.url = format!("https://{}/{path}", package.source);
        Ok(package)
    }

    /// Resolve only a versioned, app-owned binary. No PATH mutation, shell installer or npm hooks.
    pub(super) fn path(&self, root: &Path) -> PathBuf {
        let stem = match self.component {
            Component::Cli => "claude",
            Component::Node => "node",
            Component::Npx => return self.npm_dir(root).join("bin/npx-cli.js"),
        };
        root.join(format!(
            "{stem}-{}{}",
            self.version,
            std::env::consts::EXE_SUFFIX
        ))
    }

    /// Stream exactly the advertised bytes to an isolated private directory and verify the pinned digest.
    fn verify(&self, path: &Path) -> Result<()> {
        Self::verify_file(path, self.bytes, self.hash)
    }

    fn verify_file(path: &Path, bytes: u64, digest: &str) -> Result<()> {
        let mut file = fs::File::open(path)?;
        if file.metadata()?.len() != bytes {
            return Err(Issue::Integrity);
        }
        let mut sha = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            sha.update(&buffer[..read]);
        }
        let actual = sha
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        if actual != digest {
            return Err(Issue::Integrity);
        }
        Ok(())
    }

    /// Reject redirects, user curl configuration, non-HTTPS requests and expired transfers. Never inherit credentials.
    #[cfg(test)]
    fn download(&self, out: &Path) -> Result<()> {
        self.transfer(out, &|| false, &|_| {})
    }

    /// Report actual bytes written by curl, never time-based estimates or temporary paths.
    fn report_size(&self, out: &Path, last: &mut u64, report: &dyn Fn(TransferProgress)) {
        if let Ok(meta) = out.symlink_metadata()
            && meta.is_file()
            && meta.len() > *last
            && meta.len() <= self.bytes
        {
            *last = meta.len();
            report(TransferProgress {
                component: self.component,
                received: *last,
            });
        }
    }

    /// Observe panel cancellation during transfer, reaping the downloader before staging is released.
    fn transfer(
        &self,
        out: &Path,
        cancelled: &dyn Fn() -> bool,
        report: &dyn Fn(TransferProgress),
    ) -> Result<()> {
        if cancelled() {
            return Err(Issue::Stale);
        }
        let parsed = url::Url::parse(&self.url).map_err(|_| Issue::Integrity)?;
        if parsed.scheme() != "https"
            || parsed.host_str() != Some(self.source)
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.port().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(Issue::Integrity);
        }
        #[cfg(windows)]
        let curl = PathBuf::from(std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?)
            .join("System32/curl.exe");
        #[cfg(not(windows))]
        let curl = PathBuf::from("/usr/bin/curl");
        if !curl.is_absolute() {
            return Err(Issue::Unsupported);
        }
        let mut command = Command::new(curl);
        command.env_clear();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000).env(
                "SystemRoot",
                std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?,
            );
        }
        let mut child = command
            .args([
                "-q",
                "--proto",
                "=https",
                "--tlsv1.2",
                "--fail",
                "--silent",
                "--connect-timeout",
                "12",
                "--max-time",
                "300",
                "--max-filesize",
            ])
            .arg(self.bytes.to_string())
            .arg("--output")
            .arg(out)
            .args(["--write-out", "%{http_code}", "--url", &self.url])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| Issue::Download)?;
        let mut last = 0;
        let mut sample = std::time::Instant::now();
        loop {
            if sample.elapsed() >= std::time::Duration::from_millis(120) {
                self.report_size(out, &mut last, report);
                sample = std::time::Instant::now();
            }
            if cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Issue::Stale);
            }
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Issue::Download);
                }
            }
        }
        let result = child.wait_with_output().map_err(|_| Issue::Download)?;
        if !result.status.success() || result.stdout != b"200" {
            return Err(Issue::Download);
        }
        self.report_size(out, &mut last, report);
        Ok(())
    }

    /// A verified component can survive a restart between publication and saving the setup preferences.
    pub(super) fn installed(&self, root: &Path) -> Option<PathBuf> {
        let path = self.path(root);
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) || path.canonicalize().ok()? != path
        {
            return None;
        }
        if !super::private_root(root) {
            return None;
        }
        if self.component == Component::Npx {
            super::npm::verify(&self.npm_dir(root)).ok()?;
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if path.metadata().ok()?.permissions().mode() & 0o100 == 0 {
                    return None;
                }
            }
            self.verify_executable(&path).ok()?;
        }
        Some(path)
    }

    fn npm_dir(&self, root: &Path) -> PathBuf {
        root.join(format!("npm-{}", self.version))
    }

    // The two macOS downloads are archives. Pin their extracted executables as well, so a
    // second launch never has to trust the file name, execute unknown bytes or re-download.
    fn verify_executable(&self, path: &Path) -> Result<()> {
        match self.member.as_deref() {
            Some("package/claude" | "package/claude.exe") if self.component == Component::Cli => {
                Self::current(Component::Cli)?.verify(path)
            }
            None => self.verify(path),
            Some("node-v22.22.0-darwin-arm64/bin/node") => Self::verify_file(
                path,
                111673840,
                "913b144fdb40638b1acef7974ab3c33fbd527cc0974cb5da467ab1e6ac51b4d4",
            ),
            Some("node-v22.22.0-darwin-x64/bin/node") => Self::verify_file(
                path,
                114160768,
                "bf0e0ff20d4e5a16436d1ec372e47161e52be8e487db8070ae3f06b01efbba0c",
            ),
            _ => Err(Issue::Integrity),
        }
    }

    /// Share the verified installer with MCP without downloading after consent has been withdrawn.
    pub(super) fn install_cancellable(
        &self,
        root: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PathBuf> {
        self.stage_checked(
            root,
            |path| self.transfer(path, cancelled, &|_| {}),
            cancelled,
        )
    }

    /// Replay a pinned local distribution through exactly the same verification and publication steps.
    #[cfg(any(test, feature = "lifecycle-probe"))]
    pub(super) fn replay(&self, root: &Path, source: &Path) -> Result<PathBuf> {
        self.stage_checked(
            root,
            |target| {
                fs::copy(source, target)?;
                Ok(())
            },
            &|| false,
        )
    }

    /// Offline tests replay the same verification and publication path without network access.
    #[cfg(test)]
    fn stage(&self, root: &Path, receive: impl FnOnce(&Path) -> Result<()>) -> Result<PathBuf> {
        self.stage_checked(root, receive, &|| false)
    }

    /// Validate before extraction, extract only the binary to stdout, then probe before atomic publication.
    fn stage_checked(
        &self,
        root: &Path,
        receive: impl FnOnce(&Path) -> Result<()>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PathBuf> {
        if cancelled() {
            return Err(Issue::Stale);
        }
        if !root.is_absolute() {
            return Err(Issue::Storage);
        }
        if !root.exists() {
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(root)?;
        }
        if !root.symlink_metadata()?.is_dir() || root.canonicalize()? != root {
            return Err(Issue::Storage);
        }
        let staging = tempfile::tempdir_in(root)?;
        let package = staging.path().join("release");
        receive(&package)?;
        if cancelled() {
            return Err(Issue::Stale);
        }
        self.verify(&package)?;
        if self.component == Component::Npx {
            return super::npm::install(
                root,
                &package,
                &self.npm_dir(root),
                &self.version,
                cancelled,
            );
        }
        let target = self.path(root);
        let extracted = tempfile::tempdir_in(root)?;
        let binary = extracted
            .path()
            .join(target.file_name().ok_or(Issue::Storage)?);
        extract_binary(&package, &binary, self.member.as_deref())?;
        self.verify_executable(&binary)?;
        if super::probe_version(&binary, None, self.component)?.to_string() != self.version {
            return Err(Issue::Integrity);
        }
        if cancelled() {
            return Err(Issue::Stale);
        }
        fs::rename(&binary, &target)?;
        #[cfg(unix)]
        fs::File::open(root)?.sync_all()?;
        Ok(target)
    }
}

/// Never unpack a full CLI or Node distribution. Publish only the expected, verified file.
pub(super) fn extract_binary(package: &Path, binary: &Path, member: Option<&str>) -> Result<()> {
    if let Some(member) = member {
        let output = fs::File::create_new(binary)?;
        #[cfg(windows)]
        let mut tar = {
            use std::os::windows::process::CommandExt;
            let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?);
            if !system.is_absolute() {
                return Err(Issue::Unsupported);
            }
            let mut cmd = Command::new(system.join("System32/tar.exe"));
            cmd.env_clear()
                .env("SystemRoot", system)
                .creation_flags(0x08000000);
            cmd
        };
        #[cfg(not(windows))]
        let mut tar = {
            let mut cmd = Command::new("/usr/bin/tar");
            cmd.env_clear();
            cmd
        };
        let status = tar
            .arg("-xOzf")
            .arg(package)
            .arg(member)
            .stdin(Stdio::null())
            .stdout(output)
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(Issue::Integrity);
        }
    } else {
        fs::rename(package, binary)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(binary, fs::Permissions::from_mode(0o700))?;
    }
    fs::OpenOptions::new()
        .write(true)
        .open(binary)?
        .sync_all()?;
    Ok(())
}

/// Fetch the entire reviewed set concurrently. Publish in dependency order so npx always
/// uses verified private Node. Keep independently successful items for retries.
pub(super) fn install_batch(
    root: &Path,
    missing: &[&Package],
    cancelled: &(dyn Fn() -> bool + Sync),
    progress: &(dyn Fn(TransferProgress) + Sync),
) -> Result<()> {
    install_batch_with(root, missing, cancelled, |package, path| {
        package.transfer(path, cancelled, progress)
    })
}

fn install_batch_with(
    root: &Path,
    missing: &[&Package],
    cancelled: &(dyn Fn() -> bool + Sync),
    transfer: impl Fn(&Package, &Path) -> Result<()> + Sync,
) -> Result<()> {
    let transfer = &transfer;
    if !root.exists() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(root)?;
    }
    if !super::private_root(root) {
        return Err(Issue::Storage);
    }
    let staging = tempfile::tempdir_in(root)?;
    std::thread::scope(|scope| {
        let jobs = missing
            .iter()
            .enumerate()
            .map(|(i, &package)| {
                let path = staging.path().join(i.to_string());
                (
                    package,
                    scope.spawn(move || {
                        transfer(package, &path)?;
                        Ok(path)
                    }),
                )
            })
            .collect::<Vec<_>>();
        let mut first = None;
        for (package, job) in jobs {
            let result = job.join().map_err(|_| Issue::Download)?.and_then(|path| {
                package.stage_checked(root, |dest| Ok(fs::rename(path, dest)?), cancelled)
            });
            if let Err(err) = result {
                first.get_or_insert(err);
            }
        }
        if cancelled() {
            return Err(Issue::Stale);
        }
        first.map_or(Ok(()), Err)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_only_reports_growing_staged_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("part");
        let mut pkg = Package::current(Component::Node).unwrap();
        pkg.bytes = 1024;
        let seen = std::cell::RefCell::new(Vec::new());
        let mut last = 0;
        for n in [0, 128, 128, 32, 256, 1024, 2048] {
            fs::write(&out, vec![0u8; n]).unwrap();
            pkg.report_size(&out, &mut last, &|event| {
                assert_eq!(event.component, Component::Node);
                seen.borrow_mut().push(event.received);
            });
        }
        assert_eq!(seen.into_inner(), [128, 256, 1024]);
    }

    #[test]
    fn region_matrix_and_private_review() {
        for os in ["macos", "windows"] {
            for cpu in ["aarch64", "x86_64"] {
                for component in [Component::Cli, Component::Node, Component::Npx] {
                    let cn = Package::regional(component, Region::China, os, cpu).unwrap();
                    let global =
                        Package::regional(component, Region::International, os, cpu).unwrap();
                    assert!(cn.url.starts_with("https://cdn.npmmirror.com/"));
                    assert_ne!(cn.source, global.source);
                    assert_eq!(cn.version, global.version);
                    assert_eq!(cn.hash.len(), 64);
                    if component == Component::Cli {
                        assert!(cn.member.is_some());
                        assert!(cn.bytes < global.bytes);
                    } else {
                        assert_eq!(cn.hash, global.hash);
                    }
                }
            }
        }
        assert!(serde_json::from_str::<Region>("\"other\"").is_err());
    }
    #[test]
    #[ignore = "requires pinned China mirror CLI archive in a temporary fixture directory"]
    fn mirror_unpacks_to_official_binary() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let cn = Package::for_region(Component::Cli, Region::China).unwrap();
        let src = PathBuf::from(std::env::var_os("ZONECODE_TEST_MIRROR_CLI").unwrap());
        cn.replay(&root, &src).unwrap();
        assert!(
            Package::current(Component::Cli)
                .unwrap()
                .installed(&root)
                .is_some()
        );
    }
    #[test]
    #[ignore = "requires pinned local China mirror CLI, Node and npm archives; no network"]
    fn batch_keeps_verified_siblings_and_retries_only_missing_files() {
        let temp = tempfile::tempdir().unwrap();
        let store = crate::storage::Store::open(temp.path()).unwrap();
        assert_eq!(store.unlock_vault(false), "ready");
        let root = store.runtime_root();
        let review = || super::super::Inspection::review(&store, &[], Region::China).unwrap();
        let plan = review();
        let all = plan.tools.each_ref().map(|tool| &tool.package);
        let copy = |package: &Package, path: &Path| -> Result<()> {
            let key = match package.component {
                Component::Cli => "ZONECODE_TEST_MIRROR_CLI",
                Component::Node => "ZONECODE_TEST_NODE_ARCHIVE",
                Component::Npx => "ZONECODE_TEST_NPM_ARCHIVE",
            };
            fs::copy(std::env::var_os(key).unwrap(), path)?;
            Ok(())
        };
        // All transfers must be launched before the first one finishes. A failed CLI must
        // not discard Node or cause an extra npm transfer during the user's next attempt.
        let started = std::sync::atomic::AtomicUsize::new(0);
        let result = install_batch_with(&root, &all, &|| false, |package, path| {
            use std::sync::atomic::Ordering::SeqCst;
            started.fetch_add(1, SeqCst);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while started.load(SeqCst) < 3 {
                assert!(std::time::Instant::now() < deadline, "serial transfer");
                std::thread::yield_now();
            }
            if package.component == Component::Cli {
                return Err(Issue::Download);
            }
            copy(package, path)
        });
        assert_eq!(result, Err(Issue::Download));
        let plan = review();
        assert_eq!(plan.tools.each_ref().map(|t| t.ready), [false, true, true]);
        let missing = plan
            .tools
            .iter()
            .filter(|t| !t.installed)
            .map(|t| &t.package)
            .collect::<Vec<_>>();
        assert_eq!(missing.len(), 1);
        install_batch_with(&root, &missing, &|| false, copy).unwrap();
        assert!(review().program.is_some());
    }

    /// Pin all four platform pairs, and reject unsupported targets and mismatched origins before I/O.
    #[test]
    fn release_matrix() {
        for os in ["macos", "windows"] {
            for cpu in ["x86_64", "aarch64"] {
                for kind in [Component::Cli, Component::Node, Component::Npx] {
                    let p = Package::target(kind, os, cpu).unwrap();
                    assert_eq!(p.hash.len(), 64);
                    assert!(p.url.starts_with(&format!("https://{}/", p.source)));
                    assert_eq!(p.member.is_some(), os == "macos" && kind == Component::Node);
                }
            }
        }
        assert!(Package::target(Component::Cli, "windows", "x86").is_err());
        let mut p = Package::target(Component::Cli, "macos", "aarch64").unwrap();
        p.url = "https://invalid.example/claude".into();
        assert_eq!(p.download(Path::new("unused")), Err(Issue::Integrity));
    }
    /// Cancel after the staged transfer and verify neither a replacement nor partial data is published.
    #[test]
    fn cancelled_node_transfer_keeps_installed_version() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let package = Package::target(Component::Node, "macos", "aarch64").unwrap();
        fs::write(package.path(&root), b"existing").unwrap();
        let cancelled = std::cell::Cell::new(false);
        let result = package.stage_checked(
            &root,
            |target| {
                fs::write(target, b"partial")?;
                cancelled.set(true);
                Ok(())
            },
            &|| cancelled.get(),
        );
        assert_eq!(result, Err(Issue::Stale));
        assert_eq!(fs::read(package.path(&root)).unwrap(), b"existing");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(
            package.install_cancellable(&root, &|| true),
            Err(Issue::Stale)
        );
    }

    /// Both the setup wizard and the MCP panel use the same staging and cancellation path.
    #[test]
    fn cancelled_cli_preserves_old_binary_and_cleans_temporary_files() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let package = Package::target(Component::Cli, "macos", "aarch64").unwrap();
        fs::write(package.path(&root), b"original").unwrap();
        assert!(package.installed(&root).is_none());
        let cancelled = std::cell::Cell::new(false);
        let result = package.stage_checked(
            &root,
            |target| {
                fs::write(target, b"partial")?;
                cancelled.set(true);
                Ok(())
            },
            &|| cancelled.get(),
        );
        assert_eq!(result, Err(Issue::Stale));
        assert_eq!(fs::read(package.path(&root)).unwrap(), b"original");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }

    /// A truncated, tampered or offline download must not disturb a prior installation or leave temporary files.
    #[test]
    fn offline_and_corrupt_preserve_installed_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("runtime");
        let mut p = Package::target(Component::Cli, "macos", "aarch64").unwrap();
        p.bytes = 4;
        fs::create_dir(&root).unwrap();
        fs::write(p.path(&root), b"old").unwrap();
        assert_eq!(
            p.stage(&root, |_| Err(Issue::Download)),
            Err(Issue::Download)
        );
        for content in ["bad", "fake"] {
            assert_eq!(
                p.stage(&root, |path| Ok(fs::write(path, content)?)),
                Err(Issue::Integrity)
            );
        }
        assert_eq!(fs::read(p.path(&root)).unwrap(), b"old");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
}
