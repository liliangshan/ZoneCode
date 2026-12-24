//! Private tool updates. Only this native module chooses versions, URLs and filenames.
//! The vault selects one verified generation atomically; live processes keep their paths.
use super::{
    Component, Inspection, Issue, Package, Program, Region, Result, Tool, check_root, npm,
    packages, private_root, probe_version,
};
use crate::storage::Store;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const COMPONENTS: [Component; 3] = [Component::Cli, Component::Node, Component::Npx];
const RECEIPT: &str = "receipt.json";
const MB: u64 = 1024 * 1024;
// Public npm registry package-signing key, not a key fetched alongside an update.
const KEY_ID: &str = "SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U";
const PUBLIC_KEY: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEY6Ya7W++7aUPzvMTrezH6Ycx3c+HOKYCcNGybJZSCJq/fd7Qa8uuAKtdIkUQtQiEKERhAmE5lMMJhP8OkDOa2g==";

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase", tag = "phase")]
pub enum UpdateProgress {
    Checking,
    Downloading { component: Component, received: u64 },
    Verifying,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    version: String,
    digest: String,
    bytes: u64,
    files: usize,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    schema: u8,
    id: Uuid,
    entries: [Entry; 3],
}

pub(super) struct Active {
    pub(super) program: Program,
    pub(super) versions: [String; 3],
    sizes: [u64; 3],
}

fn stable(s: &str) -> Result<Version> {
    let v = Version::parse(s).map_err(|_| Issue::Integrity)?;
    if !v.pre.is_empty() || !v.build.is_empty() || s.len() > 32 {
        return Err(Issue::Integrity);
    }
    Ok(v)
}

fn binary(path: &Path) -> Result<(u64, usize, String)> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > 768 * MB || path.canonicalize()? != path {
        return Err(Issue::Integrity);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o100 == 0 {
            return Err(Issue::Integrity);
        }
    }
    let mut hash = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok((meta.len(), 1, STANDARD.encode(hash.finalize())))
}

fn paths(dir: &Path) -> Program {
    Program {
        cli_version: None,
        cli: dir.join(format!("claude{}", std::env::consts::EXE_SUFFIX)),
        node: dir.join(format!("node{}", std::env::consts::EXE_SUFFIX)),
        npx: dir.join("npm/bin/npx-cli.js"),
    }
}

fn fingerprints(dir: &Path) -> Result<[(u64, usize, String); 3]> {
    if !private_root(dir) {
        return Err(Issue::Integrity);
    }
    let p = paths(dir);
    Ok([
        binary(&p.cli)?,
        binary(&p.node)?,
        npm::fingerprint(&dir.join("npm"))?,
    ])
}

/// Only the authenticated vault selects the set. A receipt cannot authorize itself.
fn receipt(dir: &Path, id: Uuid, digest: &[u8; 32]) -> Result<Receipt> {
    if !private_root(dir) {
        return Err(Issue::Integrity);
    }
    let path = dir.join(RECEIPT);
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 4096)
        || path.canonicalize()? != path
    {
        return Err(Issue::Integrity);
    }
    let mut data = Vec::new();
    fs::File::open(path)?.take(4097).read_to_end(&mut data)?;
    if data.len() > 4096 || Sha256::digest(&data).as_slice() != digest {
        return Err(Issue::Integrity);
    }
    let saved: Receipt = serde_json::from_slice(&data).map_err(|_| Issue::Integrity)?;
    if saved.schema != 1 || saved.id != id {
        return Err(Issue::Integrity);
    }
    Ok(saved)
}

fn verify_files(dir: &Path, saved: &Receipt) -> Result<()> {
    for (entry, (size, count, digest)) in saved.entries.iter().zip(fingerprints(dir)?) {
        if entry.bytes != size || entry.files != count || entry.digest != digest {
            return Err(Issue::Integrity);
        }
    }
    Ok(())
}

/// An edited receipt, binary or single npm dependency cannot authorize a probe.
pub(super) fn active(store: &Store) -> Result<Option<Active>> {
    let Some((id, digest)) = store.runtime_seal().map_err(|_| Issue::Storage)? else {
        return Ok(None);
    };
    let dir = store.runtime_root().join(format!("set-{id}"));
    let saved = receipt(&dir, id, &digest)?;
    verify_files(&dir, &saved)?;
    Ok(Some(Active {
        program: paths(&dir).with_cli(&saved.entries[0].version),
        versions: saved.entries.each_ref().map(|e| e.version.clone()),
        sizes: saved.entries.map(|e| e.bytes),
    }))
}
impl Active {
    pub(super) fn inspect(self, region: Region) -> Result<Inspection> {
        let p = &self.program;
        let mut tools = Vec::new();
        for (i, path) in [&p.cli, &p.node, &p.npx].into_iter().enumerate() {
            let kind = COMPONENTS[i];
            let version = probe_version(
                path,
                (kind == Component::Npx).then_some(p.node.as_path()),
                kind,
            )?;
            if version.to_string() != self.versions[i] {
                return Err(Issue::Incompatible);
            }
            let mut package = Package::for_region(kind, region)?;
            package.version = version.to_string();
            package.bytes = self.sizes[i];
            tools.push(Tool {
                package,
                installed: true,
                ready: true,
            });
        }
        Ok(Inspection {
            token: Uuid::new_v4(),
            region,
            tools: tools.try_into().map_err(|_| Issue::Integrity)?,
            program: Some(self.program),
        })
    }
}

pub(super) fn registry(region: Region) -> &'static str {
    match region {
        Region::China => "registry.npmmirror.com",
        Region::International => "registry.npmjs.org",
    }
}
fn distribution(region: Region) -> &'static str {
    match region {
        Region::China => "cdn.npmmirror.com/binaries/node",
        Region::International => "nodejs.org/dist",
    }
}
fn platform() -> Result<(&'static str, &'static str)> {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        _ => return Err(Issue::Unsupported),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Err(Issue::Unsupported),
    };
    Ok((os, arch))
}
fn npm_digest(doc: &Value, name: &str, version: &str) -> Result<Vec<u8>> {
    if doc["name"] != name || doc["version"] != version {
        return Err(Issue::Integrity);
    }
    let integrity = doc["dist"]["integrity"].as_str().ok_or(Issue::Integrity)?;
    let hash = STANDARD
        .decode(integrity.strip_prefix("sha512-").ok_or(Issue::Integrity)?)
        .map_err(|_| Issue::Integrity)?;
    let der = STANDARD.decode(PUBLIC_KEY).map_err(|_| Issue::Integrity)?;
    let key = UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &der[der.len() - 65..]);
    let body = format!("{name}@{version}:{integrity}");
    if hash.len() != 64
        || !doc["dist"]["signatures"].as_array().is_some_and(|sigs| {
            sigs.iter().any(|s| {
                s["keyid"] == KEY_ID
                    && s["sig"]
                        .as_str()
                        .and_then(|s| STANDARD.decode(s).ok())
                        .is_some_and(|sig| key.verify(body.as_bytes(), &sig).is_ok())
            })
        })
    {
        return Err(Issue::Integrity);
    }
    Ok(hash)
}

fn node_release(index: &Value) -> Result<(Version, Version)> {
    // Stay on the tested Node LTS major and use the npm release it actually ships.
    let (node, npx) = index
        .as_array()
        .ok_or(Issue::Integrity)?
        .iter()
        .filter_map(|row| {
            if !row["lts"].is_string() {
                return None;
            }
            let v = stable(row["version"].as_str()?.strip_prefix('v')?).ok()?;
            (v.major == 22).then_some((v, &row["npm"]))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .ok_or(Issue::Incompatible)?;
    Ok((node, stable(npx.as_str().ok_or(Issue::Integrity)?)?))
}

struct Artifact {
    url: String,
    digest: Vec<u8>,
    member: Option<String>,
}
struct Feed<'a> {
    region: Region,
    client: reqwest::Client,
    progress: &'a (dyn Fn(UpdateProgress) + Sync),
}
impl Feed<'_> {
    async fn get(&self, url: &str) -> Result<reqwest::Response> {
        let res = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|_| Issue::Download)?;
        if res.status() != reqwest::StatusCode::OK {
            return Err(Issue::Download);
        }
        Ok(res)
    }
    async fn metadata(&self, url: &str) -> Result<Vec<u8>> {
        let mut response = self.get(url).await?;
        let mut bytes = vec![];
        while let Some(chunk) = response.chunk().await.map_err(|_| Issue::Download)? {
            if bytes.len() + chunk.len() > 2 * 1024 * 1024 {
                return Err(Issue::Integrity);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    async fn json(&self, url: &str) -> Result<Value> {
        serde_json::from_slice(&self.metadata(url).await?).map_err(|_| Issue::Integrity)
    }
    async fn versions(&self) -> Result<[String; 3]> {
        let cli = self
            .json(&format!(
                "https://{}/@anthropic-ai%2fclaude-code/stable",
                registry(self.region)
            ))
            .await?;
        let version = cli["version"].as_str().ok_or(Issue::Integrity)?;
        let v = stable(version)?;
        if (v.major, v.minor) != (2, 1) {
            return Err(Issue::Incompatible);
        }
        npm_digest(&cli, "@anthropic-ai/claude-code", version)?;
        let node = self
            .json(&format!("https://{}/index.json", distribution(self.region)))
            .await?;
        let (node, npx) = node_release(&node)?;
        Ok([version.to_owned(), node.to_string(), npx.to_string()])
    }
    async fn artifact(&self, kind: Component, version: &str) -> Result<Artifact> {
        stable(version)?;
        let (os, arch) = platform()?;
        if kind == Component::Node {
            let base = format!("https://{}/v{version}", distribution(self.region));
            let folder = format!("node-v{version}-darwin-{arch}");
            let (file, member) = if os == "win32" {
                (format!("win-{arch}/node.exe"), None)
            } else {
                (
                    format!("{folder}.tar.gz"),
                    Some(format!("{folder}/bin/node")),
                )
            };
            let raw = self.metadata(&format!("{base}/SHASUMS256.txt")).await?;
            let body = std::str::from_utf8(&raw).map_err(|_| Issue::Integrity)?;
            let mut matches = body
                .lines()
                .filter_map(|line| line.split_once("  "))
                .filter(|(_, path)| *path == file);
            let (hex, _) = matches.next().ok_or(Issue::Integrity)?;
            if matches.next().is_some()
                || hex.len() != 64
                || !hex.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(Issue::Integrity);
            }
            let digest = (0..64)
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| Issue::Integrity))
                .collect::<Result<_>>()?;
            return Ok(Artifact {
                url: format!("{base}/{file}"),
                digest,
                member,
            });
        }
        let name = if kind == Component::Cli {
            format!("@anthropic-ai/claude-code-{os}-{arch}")
        } else {
            "npm".to_owned()
        };
        let doc = self
            .json(&format!(
                "https://{}/{}/{version}",
                registry(self.region),
                name.replace('/', "%2f")
            ))
            .await?;
        let digest = npm_digest(&doc, &name, version)?;
        let leaf = name.rsplit('/').next().ok_or(Issue::Integrity)?;
        let filename = format!("{leaf}-{version}.tgz");
        let url = match self.region {
            Region::International => format!("https://registry.npmjs.org/{name}/-/{filename}"),
            Region::China => format!(
                "https://cdn.npmmirror.com/packages/{}/{version}/{filename}",
                name.replace('@', "%40")
            ),
        };
        let member = (kind == Component::Cli)
            .then(|| format!("package/claude{}", std::env::consts::EXE_SUFFIX));
        Ok(Artifact {
            url,
            digest,
            member,
        })
    }
    async fn download(&self, kind: Component, artifact: &Artifact, path: &Path) -> Result<()> {
        let mut response = self.get(&artifact.url).await?;
        let limit = match kind {
            Component::Cli => 400 * MB,
            Component::Node => 180 * MB,
            Component::Npx => 20 * MB,
        };
        let mut file = fs::File::create_new(path)?;
        let mut bytes = 0;
        let mut last = 0;
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| Issue::Download)? {
            bytes += chunk.len() as u64;
            if bytes > limit {
                return Err(Issue::Integrity);
            }
            if kind == Component::Node {
                sha256.update(&chunk)
            } else {
                sha512.update(&chunk)
            }
            file.write_all(&chunk)?;
            if bytes - last >= MB {
                last = bytes;
                (self.progress)(UpdateProgress::Downloading {
                    component: kind,
                    received: bytes,
                });
            }
        }
        let digest = if kind == Component::Node {
            sha256.finalize().to_vec()
        } else {
            sha512.finalize().to_vec()
        };
        if bytes == 0 || digest != artifact.digest {
            return Err(Issue::Integrity);
        }
        (self.progress)(UpdateProgress::Downloading {
            component: kind,
            received: bytes,
        });
        Ok(())
    }
}

/// Only validated, unchanged components may be copied into a replacement set.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    if !private_root(from) {
        return Err(Issue::Integrity);
    }
    fs::create_dir(to)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        let dst = to.join(item.file_name());
        let kind = item.file_type()?;
        if kind.is_dir() {
            copy_tree(&item.path(), &dst)?;
        } else if kind.is_file() {
            fs::copy(item.path(), dst)?;
        } else {
            return Err(Issue::Integrity);
        }
    }
    Ok(())
}

fn install_one(dir: &Path, kind: Component, archive: &Path, member: Option<&str>) -> Result<()> {
    let p = paths(dir);
    match kind {
        Component::Cli => packages::extract_binary(archive, &p.cli, member),
        Component::Node => packages::extract_binary(archive, &p.node, member),
        Component::Npx => {
            let temp = tempfile::tempdir_in(dir)?;
            let tree = npm::unpack(archive, temp.path())?;
            fs::rename(tree, dir.join("npm"))?;
            Ok(())
        }
    }
}
fn publish(
    store: &Store,
    previous: Option<Uuid>,
    dir: tempfile::TempDir,
    versions: [String; 3],
    region: Region,
) -> Result<Inspection> {
    let hashes = fingerprints(dir.path())?;
    let id = Uuid::new_v4();
    let entries = std::array::from_fn(|i| Entry {
        version: versions[i].clone(),
        digest: hashes[i].2.clone(),
        bytes: hashes[i].0,
        files: hashes[i].1,
    });
    let record = Receipt {
        schema: 1,
        id,
        entries,
    };
    let sizes = record.entries.each_ref().map(|e| e.bytes);
    let selected = Active {
        program: paths(dir.path()),
        versions: versions.clone(),
        sizes,
    }
    .inspect(region)?;
    let target = commit_set(store, previous, dir, &record)?;
    Ok(Inspection {
        program: Some(paths(&target).with_cli(&versions[0])),
        ..selected
    })
}

/// First stage an immutable set with its receipt. Only the subsequent vault
/// commit makes it discoverable. Never borrow the vault across probes or downloads.
fn commit_set(
    store: &Store,
    previous: Option<Uuid>,
    dir: tempfile::TempDir,
    record: &Receipt,
) -> Result<PathBuf> {
    let root = store.runtime_root();
    let target = root.join(format!("set-{}", record.id));
    if dir.path().parent() != Some(&root) || !private_root(dir.path()) || target.try_exists()? {
        return Err(Issue::Stale);
    }
    // Recheck the staged files after the version probes and before selecting the set.
    verify_files(dir.path(), record)?;
    let bytes = serde_json::to_vec(record).map_err(|_| Issue::Storage)?;
    let digest: [u8; 32] = Sha256::digest(&bytes).into();
    let mut file = fs::File::create_new(dir.path().join(RECEIPT))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    #[cfg(unix)]
    fs::File::open(dir.path())?.sync_all()?;
    fs::rename(dir.path(), &target)?;
    #[cfg(unix)]
    fs::File::open(&root)?.sync_all()?;
    // The new generation may already be selected on a late sync failure. Never
    // delete either generation or switch back based on an ambiguous error.
    store
        .save_runtime_seal(previous, record.id, &digest)
        .map_err(|_| Issue::Storage)?;
    Ok(target)
}

fn client(limit: u64) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(std::time::Duration::from_secs(12))
        .read_timeout(std::time::Duration::from_secs(25))
        .timeout(std::time::Duration::from_secs(limit))
        .user_agent("desktop-tool-update")
        .build()
        .map_err(|_| Issue::Download)
}

/// The prompt and the installer share one rule: an older component rejects the whole set.
fn newer(current: [&str; 3], next: &[String; 3]) -> Result<[bool; 3]> {
    let mut changed = [false; 3];
    for (i, v) in next.iter().enumerate() {
        let (old, new) = (stable(current[i])?, stable(v)?);
        if new < old {
            return Err(Issue::Stale);
        }
        changed[i] = new > old;
    }
    Ok(changed)
}

/// Versions for display only. Reads the sealed receipt without hashing or launching tools,
/// so this result must never authorize a launch or an install.
fn recorded(store: &Store) -> Result<[String; 3]> {
    if let Some((id, digest)) = store.runtime_seal().map_err(|_| Issue::Storage)? {
        let dir = store.runtime_root().join(format!("set-{id}"));
        return Ok(receipt(&dir, id, &digest)?.entries.map(|e| e.version));
    }
    let [cli, node, npx] = COMPONENTS.map(|kind| Package::for_region(kind, Region::International));
    Ok([cli?.version, node?.version, npx?.version])
}

/// Background check: public version metadata only. No artifact, account, project or device data.
pub fn available_updates(store: &Store, region: Region) -> Result<[Option<String>; 3]> {
    let current = recorded(store)?;
    let reactor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let next = reactor.block_on(async {
        Feed {
            client: client(60)?,
            region,
            progress: &|_| {},
        }
        .versions()
        .await
    })?;
    let changed = newer(current.each_ref().map(String::as_str), &next)?;
    let mut changed = changed.into_iter();
    Ok(next.map(|v| changed.next().unwrap_or(false).then_some(v)))
}

/// Called only on a dedicated blocking worker, after an explicit settings click.
pub fn update_tools(
    store: &Store,
    roots: &[PathBuf],
    region: Region,
    progress: &(dyn Fn(UpdateProgress) + Sync),
) -> Result<(Inspection, bool)> {
    let root = &store.runtime_root();
    progress(UpdateProgress::Checking);
    if !check_root(root, roots)? {
        return Err(Issue::Incompatible);
    }
    let previous = store
        .runtime_seal()
        .map_err(|_| Issue::Storage)?
        .map(|s| s.0);
    let old = Inspection::review(store, roots, region)?;
    let current = old.program.clone().ok_or(Issue::Incompatible)?;
    let reactor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    reactor.block_on(async {
        let feed = Feed {
            client: client(600)?,
            region,
            progress,
        };
        let versions = feed.versions().await?;
        let changed = newer(
            old.tools.each_ref().map(|t| t.package.version.as_str()),
            &versions,
        )?;
        if !changed.contains(&true) {
            return Ok((old, false));
        }
        let dir = tempfile::tempdir_in(root)?;
        let p = paths(dir.path());
        for (i, kind) in COMPONENTS.into_iter().enumerate() {
            if changed[i] {
                let artifact = feed.artifact(kind, &versions[i]).await?;
                let staging = tempfile::tempdir_in(root)?;
                let archive = staging.path().join("release");
                feed.download(kind, &artifact, &archive).await?;
                install_one(dir.path(), kind, &archive, artifact.member.as_deref())?;
            } else {
                match kind {
                    Component::Cli => {
                        fs::copy(&current.cli, &p.cli)?;
                    }
                    Component::Node => {
                        fs::copy(&current.node, &p.node)?;
                    }
                    Component::Npx => copy_tree(
                        current
                            .npx
                            .parent()
                            .and_then(Path::parent)
                            .ok_or(Issue::Storage)?,
                        &dir.path().join("npm"),
                    )?,
                }
            }
        }
        progress(UpdateProgress::Verifying);
        Ok((publish(store, previous, dir, versions, region)?, true))
    })
}

#[cfg(test)]
mod tests;
