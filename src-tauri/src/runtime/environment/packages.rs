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
    /// Source: Claude Code 2.1.352 manifest.json and Node v22.22.0 SHASUMS256.txt, not a mutable latest URL.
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
                332306800,
                "366bea1a9845844a54b928f99fb746a1c1924c3eaceac684b9f601e7a65d5148",
            ),
            (Component::Cli, false, false) => (
                311676112,
                "172c1ec0299008064dc4247800cdfa93099a24d820832b159ca30295f8e4bdc0",
            ),
            (Component::Cli, true, true) => (
                341121184,
                "5ef1ffd5b1f2db85d5e26724dfc2e931635e8c28be4782b21c3279ffe89f5a14",
            ),
            (Component::Cli, true, false) => (
                321807008,
                "4302cbd6697cfa9e0d91c268092968c0b1b0b4e4a3865000d87e0d8c8381a7e7",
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
                    "2.1.352",
                    format!(
                        "https://storage.googleapis.com/claude-code-dist-86c565f3-f756-42ad-8dfa-d59b1c096819/claude-code-releases/2.1.352/{platform}-{cpu}/{name}"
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
                        157098622,
                        "99c8a19ae9d3586344030898302231c15bf10dca71df5b9c37fb5d2f8f2daa90",
                    ),
                    ("macos", "x86_64") => (
                        "darwin-x64",
                        156324202,
                        "da21aa37ad98e9868d788772cf1ebf15f3ac11b2359dbdafdf00df00becc8fec",
                    ),
                    ("windows", "aarch64") => (
                        "win32-arm64",
                        166135802,
                        "ebfed390c0f849ec421a8396886aa0a714bbe6a746183623767668213c2601dd",
                    ),
                    ("windows", "x86_64") => (
                        "win32-x64",
                        165221307,
                        "8d9d1c3f1445568bf4fd2ce7ed74da46d2bf257200ac7d7ce56f03c157351ffd",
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

    pub(super) fn verify_file(path: &Path, bytes: u64, digest: &str) -> Result<()> {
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

    /// Observe panel cancellation during transfer, reaping the downloader before staging is released.
    fn transfer(
        &self,
        out: &Path,
        cancelled: &dyn Fn() -> bool,
        report: &dyn Fn(TransferProgress),
    ) -> Result<()> {
        download_file(
            &self.url,
            self.source,
            self.bytes,
            out,
            cancelled,
            &|received| {
                report(TransferProgress {
                    component: self.component,
                    received,
                });
            },
        )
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

/// Shared HTTPS transport for the updateable tools and app-pinned Chromium.
pub(super) fn download_file(
    url: &str,
    source: &str,
    bytes: u64,
    out: &Path,
    cancelled: &dyn Fn() -> bool,
    report: &dyn Fn(u64),
) -> Result<()> {
    if cancelled() {
        return Err(Issue::Stale);
    }
    let parsed = url::Url::parse(url).map_err(|_| Issue::Integrity)?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some(source)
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
            "600",
            "--max-filesize",
        ])
        .arg(bytes.to_string())
        .arg("--output")
        .arg(out)
        .args(["--write-out", "%{http_code}", "--url", url])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| Issue::Download)?;
    let mut last = 0;
    let mut sample = std::time::Instant::now();
    loop {
        if sample.elapsed() >= std::time::Duration::from_millis(120) {
            report_size(out, bytes, &mut last, report);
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
    report_size(out, bytes, &mut last, report);
    Ok(())
}

fn report_size(out: &Path, bytes: u64, last: &mut u64, report: &dyn Fn(u64)) {
    if let Ok(meta) = out.symlink_metadata()
        && meta.is_file()
        && meta.len() > *last
        && meta.len() <= bytes
    {
        *last = meta.len();
        report(*last);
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

pub(super) fn prepare_root(root: &Path) -> Result<()> {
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
    prepare_root(root)?;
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

        let seen = std::cell::RefCell::new(Vec::new());
        let mut last = 0;
        for n in [0, 128, 128, 32, 256, 1024, 2048] {
            fs::write(&out, vec![0u8; n]).unwrap();
            report_size(&out, 1024, &mut last, &|received| {
                seen.borrow_mut().push(received);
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
    }

    /// A cancelled download leaves the installed file and no temporary ones.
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
