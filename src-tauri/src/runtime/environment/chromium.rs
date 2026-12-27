//! Playwright Core ships as a Tauri resource. Its full (headed) Chromium build is a
//! mandatory private setup download, not a fourth independently updateable CLI tool.
use super::{
    Inspection, Issue, Package, Region, Result, TransferProgress, check_root, npm, packages,
    private_root,
};
use crate::storage::Store;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;

const CORE: &str = "1.61.1";
const VERSION: &str = "149.0.7827.55";
const REVISION: &str = "1228";
const CORE_TREE: &str = "8bec8f1835f506c632c4b5f06fefb066ada6b24b181b09633ca2c8549efb04f3";

#[derive(Clone, Debug)]
struct Build {
    platform: &'static str,
    bytes: u64,
    sha256: &'static str,
    unpacked: u64,
    files: usize,
    tree: &'static str,
}

impl Build {
    fn target(os: &str, arch: &str) -> Result<Self> {
        // Chrome for Testing ships win64 for both Windows hosts, just like Playwright's registry.
        let (platform, bytes, sha256, unpacked, files, tree) = match (os, arch) {
            ("macos", "aarch64") => (
                "mac-arm64",
                179277110,
                "311211b54c429245e2cec0314ee1e314085e9c00350215b95e1a879350786630",
                359442012,
                336,
                "361783cbd0a4dba1cf879f2eba2d863a71677889d0acf83c64c7084e8ab9762a",
            ),
            ("macos", "x86_64") => (
                "mac-x64",
                189658978,
                "4fff3b1bff4ab5acab495438d501fd56ecd326fc2e18670858930386dca864e6",
                372048328,
                336,
                "8e5db47fc01264cec861ec6b8c3973f4379cc5c252809a79fc6f8d6a036aede8",
            ),
            ("windows", "x86_64" | "aarch64") => (
                "win64",
                192511857,
                "ebc0c2b75e2ea98151a7f18ff47037bfcbab44a8660e79b9ffa6520f9b7607ab",
                435574347,
                308,
                "26ef1f3b72b9a1d0b89274a8cf9bf8b2a9e3d96a5ac435f47d7babb6ce8ec9b6",
            ),
            _ => return Err(Issue::Unsupported),
        };
        Ok(Self {
            platform,
            bytes,
            sha256,
            unpacked,
            files,
            tree,
        })
    }
    fn current() -> Result<Self> {
        Self::target(std::env::consts::OS, std::env::consts::ARCH)
    }
    fn target_dir(&self, root: &Path) -> PathBuf {
        root.join(format!("chromium-{REVISION}"))
    }
    fn executable(&self, dir: &Path) -> PathBuf {
        dir.join(format!("chrome-{}", self.platform))
            .join(if self.platform == "win64" {
                "chrome.exe"
            } else {
                "Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"
            })
    }
    fn source(&self, region: Region) -> (&'static str, String) {
        let (host, base) = match region {
            Region::China => ("cdn.npmmirror.com", "binaries/chrome-for-testing"),
            Region::International => ("storage.googleapis.com", "chrome-for-testing-public"),
        };
        let platform = self.platform;
        (
            host,
            format!("https://{host}/{base}/{VERSION}/{platform}/chrome-{platform}.zip"),
        )
    }
}

fn check_core(core: &Path) -> Result<()> {
    let (bytes, count, tree) = npm::fingerprint(core).map_err(|_| Issue::Core)?;
    if bytes != 12701224 || count != 106 || tree != CORE_TREE {
        return Err(Issue::Core);
    }
    Ok(())
}

impl Build {
    // The macOS framework has five relative symlinks. Hash the link targets as text,
    // never follow them. Bind all browser resources, libraries and executable bits.
    fn verify(&self, dir: &Path) -> Result<()> {
        if !private_root(dir) {
            return Err(Issue::Integrity);
        }
        let mut pending = vec![dir.to_owned()];
        let mut entries = BTreeMap::new();
        let mut remaining = self.unpacked;
        let mut budget = 1500usize;
        let mut buffer = vec![0; 128 * 1024];
        while let Some(folder) = pending.pop() {
            for entry in fs::read_dir(folder)? {
                budget = budget.checked_sub(1).ok_or(Issue::Integrity)?;
                let path = entry?.path();
                let meta = path.symlink_metadata()?;
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if meta.file_attributes() & 0x400 != 0 {
                        return Err(Issue::Integrity);
                    }
                }
                if meta.is_dir() {
                    if !private_root(&path) {
                        return Err(Issue::Integrity);
                    }
                    pending.push(path);
                    continue;
                }
                let name = path
                    .strip_prefix(dir)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or(Issue::Integrity)?;
                #[cfg(windows)]
                let name = name.replace('\\', "/");
                let mut hash = Sha256::new();
                let mut kind = b'f';
                if meta.is_symlink() && cfg!(target_os = "macos") {
                    let target = fs::read_link(&path)?;
                    let bytes = target.to_str().ok_or(Issue::Integrity)?.as_bytes();
                    remaining = remaining
                        .checked_sub(bytes.len() as u64)
                        .ok_or(Issue::Integrity)?;
                    hash.update(bytes);
                    kind = b'l';
                } else if meta.is_file() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if meta.nlink() != 1 || meta.mode() & 0o7000 != 0 {
                            return Err(Issue::Integrity);
                        }
                        if meta.mode() & 0o100 != 0 {
                            kind = b'x';
                        }
                    }
                    remaining = remaining.checked_sub(meta.len()).ok_or(Issue::Integrity)?;
                    let mut file = fs::File::open(&path)?.take(meta.len() + 1);
                    let mut count = 0;
                    loop {
                        let n = file.read(&mut buffer)?;
                        if n == 0 {
                            break;
                        }
                        hash.update(&buffer[..n]);
                        count += n as u64;
                    }
                    if count != meta.len() {
                        return Err(Issue::Integrity);
                    }
                } else {
                    return Err(Issue::Integrity);
                }
                entries.insert(name.to_owned(), (kind, hash.finalize()));
            }
        }
        if remaining != 0 || entries.len() != self.files {
            return Err(Issue::Integrity);
        }
        let mut digest = Sha256::new();
        for (path, (kind, hash)) in entries {
            digest.update(path.as_bytes());
            digest.update([0, kind]);
            digest.update(hash);
        }
        let actual: String = digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if actual != self.tree || !self.executable(dir).is_file() {
            return Err(Issue::Integrity);
        }
        Ok(())
    }

    fn unpack(&self, archive: &Path, dir: &Path) -> Result<()> {
        Package::verify_file(archive, self.bytes, self.sha256)?;
        #[cfg(windows)]
        let mut tar = {
            use std::os::windows::process::CommandExt;
            let root = PathBuf::from(std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?);
            if !root.is_absolute() {
                return Err(Issue::Unsupported);
            }
            let mut cmd = Command::new(root.join("System32/tar.exe"));
            cmd.env_clear()
                .env("SystemRoot", root)
                .creation_flags(0x08000000);
            cmd
        };
        #[cfg(not(windows))]
        let mut tar = {
            let mut cmd = Command::new("/usr/bin/tar");
            cmd.env_clear();
            cmd
        };
        // Use bsdtar on both targets: preserve the framework's relative symlinks and modes.
        fs::create_dir(dir)?;
        let status = tar
            .arg("-xf")
            .arg(archive)
            .arg("-C")
            .arg(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(Issue::Integrity);
        }
        self.verify(dir)
    }

    fn publish(
        &self,
        root: &Path,
        stage: tempfile::TempDir,
        node: &Path,
        core: &Path,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let dir = stage.path().join("unpacked");
        self.unpack(&stage.path().join("browser.zip"), &dir)?;
        if cancelled() {
            return Err(Issue::Stale);
        }
        probe(node, core, &self.executable(&dir), false)?;
        if cancelled() {
            return Err(Issue::Stale);
        }
        npm::publish_dir(root, stage, &dir, &self.target_dir(root))
    }
}

// Use the same full browser for both modes, not playwright's default headless-shell.
// This script accepts no caller-provided JavaScript, URL, profile or launch options.
const SMOKE: &str = r#"
const [core, executablePath, version, mode] = process.argv.slice(1);
const { chromium } = require(core);
(async () => {
  const browser = await chromium.launch({executablePath, headless: mode !== 'visible',
    timeout: 15000, chromiumSandbox: true, args: ['--disable-background-networking','--disable-component-update']});
  try {
    if (browser.version() !== version) throw Error('version');
    const page = await browser.newPage();
    page.setDefaultTimeout(5000);
    await page.setContent(`<title>Browser check</title><style>
      :root{color-scheme:light dark;font:16px system-ui}body{margin:0;display:grid;place-items:center;height:100vh}
      main{display:grid;gap:.5rem;text-align:center}strong{font-size:1.5rem}span{opacity:.7;font-variant-numeric:tabular-nums}
    </style><main><strong>Chromium ${version}</strong><span>Playwright Core · ✓</span></main>`);
    if (await page.title() !== 'Browser check') throw Error('page');
    if (mode === 'visible') {
      const cdp = await page.context().newCDPSession(page);
      const {bounds} = await cdp.send('Browser.getWindowForTarget');
      if (!bounds.width || !bounds.height || bounds.windowState === 'minimized') throw Error('window');
      await page.bringToFront();
      await new Promise(resolve => {
        const timer = setTimeout(resolve, 5000);
        page.once('close', () => { clearTimeout(timer); resolve(); });
      });
    }
  } finally { await browser.close(); }
})().catch(() => { process.exitCode = 1; });
"#;

fn probe(node: &Path, core: &Path, executable: &Path, visible: bool) -> Result<()> {
    check_core(core)?;
    let home = tempfile::tempdir()?;
    let mut cmd = Command::new(node);
    cmd.env_clear().current_dir(home.path());
    for key in [
        "HOME",
        "USERPROFILE",
        "TMPDIR",
        "TMP",
        "TEMP",
        "LOCALAPPDATA",
        "APPDATA",
    ] {
        cmd.env(key, home.path());
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").ok_or(Issue::Unsupported)?;
        cmd.env("SystemRoot", &root)
            .env("WINDIR", &root)
            .creation_flags(0x08000000);
    }
    let mut child = cmd
        .args(["--no-global-search-paths", "-e", SMOKE])
        .arg(core.join("index.js"))
        .arg(executable)
        .arg(VERSION)
        .arg(if visible { "visible" } else { "background" })
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Issue::Browser)?;
    let until = Instant::now() + Duration::from_secs(35);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) => return Err(Issue::Browser),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Issue::Browser);
            }
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Browser {
    pub component: &'static str,
    pub version: &'static str,
    pub bytes: u64,
    pub source: &'static str,
    pub installed: bool,
    pub ready: bool,
}

impl Browser {
    pub const CORE_VERSION: &'static str = CORE;

    /// Explicit settings check only. Neither a URL nor a user profile can be supplied by the caller.
    pub fn test_window(store: &Store, core: &Path) -> Result<()> {
        let roots = store.workspace_roots().map_err(|_| Issue::Storage)?;
        let plan = SetupPlan::review(store, &roots, Region::International, core)?;
        if !plan.ready() {
            return Err(Issue::Incompatible);
        }
        let node = &plan.runtime.program.ok_or(Issue::Incompatible)?.node;
        let build = Build::current()?;
        let browser = build.target_dir(&store.runtime_root());
        probe(node, core, &build.executable(&browser), true)
    }

    /// The checked files for the built-in browser. There is no fallback to an installed browser.
    pub(crate) fn executable(store: &Store, core: &Path) -> Result<PathBuf> {
        let roots = store.workspace_roots().map_err(|_| Issue::Storage)?;
        check_core(core)?;
        let build = Build::current()?;
        let root = store.runtime_root();
        if !check_root(&root, &roots)? {
            return Err(Issue::Integrity);
        }
        let dir = build.target_dir(&root);
        build.verify(&dir)?;
        Ok(build.executable(&dir))
    }

    pub fn inspect(store: &Store, roots: &[PathBuf], region: Region, core: &Path) -> Result<Self> {
        check_core(core)?;
        let build = Build::current()?;
        let root = store.runtime_root();
        let installed = check_root(&root, roots)? && build.verify(&build.target_dir(&root)).is_ok();
        Ok(Self {
            component: "chromium",
            version: VERSION,
            bytes: build.bytes,
            source: build.source(region).0,
            installed,
            ready: installed,
        })
    }
}

/// Populate an isolated lifecycle fixture with the exact production browser, never a system fallback.
#[cfg(feature = "lifecycle-probe")]
pub fn stage_browser_fixture(store: &Store, core: &Path) -> Result<()> {
    let roots = store.workspace_roots().map_err(|_| Issue::Storage)?;
    let plan = SetupPlan::review(store, &roots, Region::International, core)?;
    if plan.runtime.program.is_none() {
        return Err(Issue::Incompatible);
    }
    let file = PathBuf::from(std::env::var_os("ZONECODE_TEST_CHROMIUM").ok_or(Issue::Storage)?);
    if !file.is_absolute() {
        return Err(Issue::Storage);
    }
    plan.install_with(
        store,
        &roots,
        core,
        plan.runtime.token,
        &|| false,
        &|_| {},
        |path| {
            fs::copy(file, path)?;
            Ok(())
        },
    )?;
    Ok(())
}

/// A setup receipt binds both the mutable CLI tool set and the pinned browser.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetupPlan {
    #[serde(flatten)]
    pub runtime: Inspection,
    pub chromium: Browser,
    pub core_version: &'static str,
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
pub enum SetupProgress {
    Runtime(TransferProgress),
    Chromium {
        component: &'static str,
        received: u64,
    },
}

impl SetupPlan {
    pub fn review(store: &Store, roots: &[PathBuf], region: Region, core: &Path) -> Result<Self> {
        let chromium = Browser::inspect(store, roots, region, core)?;
        Ok(Self {
            runtime: Inspection::review(store, roots, region)?,
            chromium,
            core_version: CORE,
        })
    }

    pub fn ready(&self) -> bool {
        self.chromium.installed
            && self.chromium.ready
            && self.runtime.program.is_some()
            && self.runtime.tools.iter().all(|tool| tool.ready)
    }

    pub fn install_missing(
        &self,
        store: &Store,
        roots: &[PathBuf],
        core: &Path,
        token: Uuid,
        cancelled: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(SetupProgress) + Sync),
    ) -> Result<Self> {
        let build = Build::current()?;
        let (source, url) = build.source(self.runtime.region);
        self.install_with(store, roots, core, token, cancelled, progress, |out| {
            packages::download_file(&url, source, build.bytes, out, cancelled, &|received| {
                progress(SetupProgress::Chromium {
                    component: "chromium",
                    received,
                });
            })
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn install_with(
        &self,
        store: &Store,
        roots: &[PathBuf],
        core: &Path,
        token: Uuid,
        cancelled: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(SetupProgress) + Sync),
        receive: impl FnOnce(&Path) -> Result<()> + Send,
    ) -> Result<Self> {
        if token != self.runtime.token || self.ready() || cancelled() {
            return Err(Issue::Stale);
        }
        let region = self.runtime.region;
        let root = store.runtime_root();
        check_core(core)?;
        check_root(&root, roots)?;
        packages::prepare_root(&root)?;
        let stage = tempfile::tempdir_in(&root)?;
        let runtime = std::thread::scope(|scope| {
            let transfer = (!self.chromium.installed).then(|| {
                let path = stage.path().join("browser.zip");
                scope.spawn(move || receive(&path))
            });
            let result = if self.runtime.program.is_some() {
                Inspection::review(store, roots, region)
            } else {
                self.runtime
                    .install_missing(store, roots, token, cancelled, &|event| {
                        progress(SetupProgress::Runtime(event));
                    })
            };
            if let Some(job) = transfer {
                job.join().map_err(|_| Issue::Download)??;
            }
            result
        })?;
        if cancelled() {
            return Err(Issue::Stale);
        }
        let node = &runtime.program.as_ref().ok_or(Issue::Stale)?.node;
        if !self.chromium.installed {
            Build::current()?.publish(&root, stage, node, core, cancelled)?;
        }
        let chromium = Browser::inspect(store, roots, region, core)?;
        if !chromium.ready || cancelled() {
            return Err(Issue::Stale);
        }
        Ok(Self {
            runtime,
            chromium,
            core_version: CORE,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../node_modules/playwright-core")
            .canonicalize()
            .unwrap()
    }

    #[test]
    fn only_the_full_browser_in_the_reviewed_core_manifest_is_downloaded() {
        let core = core();
        check_core(&core).unwrap();
        let doc: serde_json::Value =
            serde_json::from_slice(&fs::read(core.join("browsers.json")).unwrap()).unwrap();
        let browser = doc["browsers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"] == "chromium")
            .unwrap();
        assert_eq!(browser["revision"], REVISION);
        assert_eq!(browser["browserVersion"], VERSION);
        for os in ["macos", "windows"] {
            for cpu in ["x86_64", "aarch64"] {
                let build = Build::target(os, cpu).unwrap();
                let (host, url) = build.source(Region::International);
                let (mirror, china) = build.source(Region::China);
                let suffix = format!("/{VERSION}/{0}/chrome-{0}.zip", build.platform);
                assert_eq!(
                    url,
                    format!("https://{host}/chrome-for-testing-public{suffix}")
                );
                assert_eq!(
                    china,
                    format!("https://{mirror}/binaries/chrome-for-testing{suffix}")
                );
                assert!(!url.contains("headless"));
                assert!(
                    build.bytes > 170_000_000 && build.sha256.len() == 64 && build.tree.len() == 64
                );
            }
        }
        assert!(Build::target("windows", "x86").is_err());
    }

    #[test]
    fn review_is_offline_and_rejects_incomplete_core_stale_or_cancelled_setup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let root = store.runtime_root();
        let core = core();
        let plan = SetupPlan::review(&store, &[], Region::China, &core).unwrap();
        assert!(!plan.ready() && !plan.chromium.ready && !root.exists());
        let wire = serde_json::to_value(&plan).unwrap();
        assert_eq!(wire["tools"].as_array().unwrap().len(), 3);
        assert_eq!(wire["chromium"]["component"], "chromium");
        assert_eq!(wire["coreVersion"], CORE);
        assert_eq!(wire["chromium"]["source"], "cdn.npmmirror.com");
        assert!(wire["chromium"].get("url").is_none());
        assert_eq!(
            plan.install_missing(&store, &[], &core, Uuid::new_v4(), &|| false, &|_| panic!())
                .unwrap_err(),
            Issue::Stale
        );
        assert_eq!(
            plan.install_missing(
                &store,
                &[],
                &core,
                plan.runtime.token,
                &|| true,
                &|_| panic!()
            )
            .unwrap_err(),
            Issue::Stale
        );
        assert_eq!(
            SetupPlan::review(&store, &[], Region::China, dir.path()).unwrap_err(),
            Issue::Core
        );
        assert!(!root.exists());
    }

    #[test]
    #[ignore = "isolated private CLI, Node, npm and matching full browser ZIP, visible desktop"]
    fn full_chromium_setup_and_visible_launch() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("data")).unwrap();
        super::super::stage_fixture(&store).unwrap();
        let core = std::env::var_os("ZONECODE_TEST_CORE")
            .map(PathBuf::from)
            .unwrap_or_else(core)
            .canonicalize()
            .unwrap();
        let review = || SetupPlan::review(&store, &[], Region::China, &core).unwrap();
        let plan = review();
        assert!(plan.runtime.program.is_some() && !plan.ready());
        let install = |receive: fn(&Path) -> Result<()>| {
            plan.install_with(
                &store,
                &[],
                &core,
                plan.runtime.token,
                &|| false,
                &|_| panic!("re-downloaded private tools"),
                receive,
            )
        };
        assert_eq!(
            install(|out| Ok(fs::write(out, b"truncated")?)).unwrap_err(),
            Issue::Integrity
        );
        assert!(!review().ready());
        let ready = install(|out| {
            fs::copy(std::env::var_os("ZONECODE_TEST_CHROMIUM").unwrap(), out)?;
            Ok(())
        })
        .unwrap();
        assert!(ready.ready() && review().ready());
        assert_ne!(ready.runtime.token, plan.runtime.token);
        let build = Build::current().unwrap();
        let browser = build.target_dir(&store.runtime_root());
        Browser::test_window(&store, &core).unwrap();
        assert!(review().ready());
        let extra = browser.join("unexpected");
        fs::write(&extra, b"not in the release").unwrap();
        assert!(!review().ready());
        fs::remove_file(extra).unwrap();
        fs::write(build.executable(&browser), b"invalid").unwrap();
        assert!(!review().ready());
    }
}
