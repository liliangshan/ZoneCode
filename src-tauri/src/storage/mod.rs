//! ZoneCode's single native file owner. Never derive the data root from a selected workspace.
pub mod activity;
mod atomic;
pub(crate) mod batch;
mod catalog;
mod closing;
pub mod cloud;
pub mod conversations;
pub mod credentials;
pub mod files;
pub mod images;
pub use closing::{CloseDecision, CloseIntent, CloseKind};
pub(crate) use closing::{Commit, HeadCommit};
mod policy;
mod profile;
pub use policy::{AreaPolicy, Effort, Permission, PolicyChange};
mod projects;
pub use projects::ProjectAction;
pub mod recovery;
pub(crate) mod reports;
mod sessions;
pub mod system;
pub mod task_history;
#[cfg(test)]
pub(crate) mod tests;
mod transcript;
mod vault;
mod wakeups;
pub(crate) use files::local_offset;
pub(crate) use wakeups::Receipt as WakeupReceipt;
pub use wakeups::Wakeup;

use atomic::write;
pub(crate) use catalog::endpoint;
pub use catalog::{
    CacheMode, Catalog, CatalogAction, CatalogView, ContextGroup, ContextPreview, ImportPlan,
    Model, ModelChoices, ModelKey, ModelRow, ModelSettings, Protocol, Provider, ProviderEdit,
    ProviderInput, ProviderRow, ReasoningMode, RestorePlan, SamplingMode, SelectionPreview,
    WorkspaceDefaults,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
pub use sessions::{Area, Attachment, Context, Draft, Event, Queue, Session, ToolCall};
pub(crate) use sessions::{Publication, digest};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use uuid::Uuid;

const SCHEMA: u32 = 1;

/// Fixed errors are safe for IPC: do not disclose a path, the offending JSON or secret values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Io,
    StorageFull,
    /// A new name or transcript bytes may be visible, but durability was not confirmed.
    DurabilityUncertain,
    InUse,
    InvalidData,
    UnsupportedVersion,
    UnknownProject,
    InvalidDirectory,
    InvalidName,
    FolderExists,
    ProjectBusy,
    Attachment,
    UnsafePath,
    InvalidReference,
    StaleRevision,
    Preferences,
    KeyStore,
}
pub type Result<T> = std::result::Result<T, Error>;

impl From<io::Error> for Error {
    /// Preserve a full-disk diagnosis without attaching untrusted filenames to UI errors.
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::StorageFull {
            Self::StorageFull
        } else {
            Self::Io
        }
    }
}

/// Serialize mutations even across different IPC requests for the same resource.
fn lock<T>(guard: &Mutex<T>) -> Result<MutexGuard<'_, T>> {
    guard.lock().map_err(|_| Error::Io)
}

/// Never follow links, junctions or devices inside a private storage tree.
fn exists(path: &Path, directory: bool) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(Error::UnsafePath);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !directory && meta.nlink() != 1 {
            return Err(Error::UnsafePath);
        }
    }
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(Error::UnsafePath);
    }
    Ok(true)
}

/// Create only a direct child of a verified directory. Existing files are never reinitialized.
fn folder(parent: &Path, name: &str) -> Result<PathBuf> {
    let path = parent.join(name);
    if !exists(&path, true)? {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path)?;
        atomic::sync_dir(parent)?;
    }
    Ok(path)
}

/// Read a version header before the typed body. Duplicate keys must not mask a newer schema.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    schema_version: u64,
}

/// Reject unsupported schemas before deserializing or changing a record. Never synthesize defaults.
fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    if !exists(path, false)? {
        return Err(Error::InvalidData);
    }
    let bytes = fs::read(path)?;
    let header: Header = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)?;
    if header.schema_version != u64::from(SCHEMA) {
        return Err(Error::UnsupportedVersion);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)
}

/// The lifecycle belongs to a project; changing the label never moves its history.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectState {
    Open,
    Closed,
    Archived,
}

/// Keep stable model references, not provider credentials, in each area's independent settings.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AreaPreferences {
    pub normal_model_id: Option<Uuid>,
    pub task_flow_model_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction_model_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_model_id: Option<Uuid>,
    /// Distinguish an intentional empty image role from projects predating workspace defaults.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace_initialized: bool,
    pub reasoning_effort: Option<String>,
    pub permission_mode: Option<String>,
    pub auto_compact: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subagents: bool,
}

/// One serializable project record is sufficient to populate both sidebar rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Project {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub path: PathBuf,
    pub display_name: String,
    pub pinned: bool,
    pub state: ProjectState,
    /// Durable dispatch barrier; an interrupted transition is never a startup candidate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing: Option<CloseIntent>,
    /// Removed entries keep their original identity for explicit folder selection, not sidebar discovery.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    pub main: AreaPreferences,
    pub parallel: AreaPreferences,
    /// Independent of the CLI context, task queue, account and process lifetime. Older projects
    /// acquire the ID on explicit directory consent, never during a read-only catalog scan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parallel_conversation_id: Option<Uuid>,
}

/// A failed post-move barrier belongs to the same exclusive writer as the
/// transcript. A second handle cannot overwrite it or acknowledge a report.
#[derive(Default)]
struct WriterState {
    transcript: transcript::Checkpoint,
    uncertain: Option<sessions::QueueWitness>,
}
type AreaWriter = std::sync::Arc<Mutex<WriterState>>;
/// Different project/area keys can commit independently; the map itself never guards disk I/O.
type AreaWriters = std::collections::HashMap<(Uuid, Area), AreaWriter>;

/// Share ownership of the lock, not just its descriptor. An unrelated child in the middle of
/// spawning may briefly hold a duplicate descriptor even after the last Store has closed.
struct WriterLease(File);

impl WriterLease {
    fn acquire(projects: &Path) -> Result<Self> {
        let path = projects.join(".writer.lock");
        exists(&path, false)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        file.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => Error::InUse,
            fs::TryLockError::Error(_) => Error::Io,
        })?;
        Ok(Self(file))
    }
}

impl Drop for WriterLease {
    /// Explicitly unlock once on the last Store drop. Closing the file remains the OS fallback.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Native area workers share the original file lease, writer locks and transcript checkpoints, never reopen the root.
#[derive(Clone)]
pub struct Store {
    root: PathBuf,
    _lease: Arc<WriterLease>,
    vault: Arc<vault::Vault>,
    credential_reviews: Arc<Mutex<credentials::Reviews>>,
    credential_references: Arc<Mutex<credentials::reference::Pool>>,
    credential_session: Uuid,
    credential_changes: tokio::sync::broadcast::Sender<credentials::Changed>,
    pub(crate) credential_requests: tokio::sync::broadcast::Sender<Uuid>,
    preferences: Arc<Mutex<()>>,
    projects: Arc<Mutex<()>>,
    /// Only uncertain lifecycle releases. Readers keep seeing the frozen project
    /// until its original decision confirms the exact replacement.
    releases: Arc<Mutex<std::collections::HashMap<Uuid, closing::Release>>>,
    catalog: Arc<Mutex<()>>,
    image_writer: Arc<Mutex<()>>,
    cloud: Arc<cloud::State>,
    pub(crate) image_tasks: Arc<crate::providers::images::Tasks>,
    sessions: Arc<Mutex<AreaWriters>>,
    changes: Arc<Mutex<files::Journal>>,
    task_history: Arc<Mutex<task_history::Index>>,
    wakeups: Arc<wakeups::Book>,
    pub activity: activity::Journal,
    /// A wake-up only. The authoritative event order always comes from the area's queue.json.
    report_wake: tokio::sync::watch::Sender<()>,
}

impl Store {
    /// Open a resolved native profile or an isolated test root. No current-directory fallback.
    pub fn open(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err(Error::UnsafePath);
        }
        if !exists(root, true)? {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(root)?;
            atomic::sync_dir(root.parent().ok_or(Error::UnsafePath)?)?;
        }
        let root = root.canonicalize()?;
        let projects = folder(&root, "projects")?;
        let lease = Arc::new(WriterLease::acquire(&projects)?);
        let models = folder(&root, "models")?;
        folder(&root, "sessions")?;
        catalog::initialize(&models)?;
        catalog::recover_context(&root)?;
        Ok(Self {
            root,
            _lease: lease,
            vault: Arc::default(),
            credential_reviews: Arc::default(),
            credential_references: Arc::default(),
            credential_session: Uuid::new_v4(),
            credential_changes: tokio::sync::broadcast::channel(32).0,
            credential_requests: tokio::sync::broadcast::channel(32).0,
            preferences: Arc::default(),
            projects: Arc::default(),
            releases: Arc::default(),
            catalog: Arc::default(),
            image_writer: Arc::default(),
            cloud: Arc::default(),
            image_tasks: Arc::default(),
            sessions: Arc::default(),
            changes: Arc::default(),
            task_history: Arc::default(),
            wakeups: Arc::default(),
            activity: activity::Journal::default(),
            report_wake: tokio::sync::watch::channel(()).0,
        })
    }

    /// Resolve a known top-level directory again on each operation, including after a rename.
    fn dir(&self, name: &str) -> Result<PathBuf> {
        let path = self.root.join(name);
        if !exists(&self.root, true)? || !exists(&path, true)? {
            return Err(Error::UnsafePath);
        }
        Ok(path)
    }

    /// The npm cache and Node.js link shared by the third-party tools of all workspaces.
    pub(crate) fn mcp_home(&self) -> Result<PathBuf> {
        let path = self.root.join(".mcp");
        if !exists(&path, true)? {
            std::fs::create_dir(&path)?;
        }
        Ok(path)
    }

    /// Cookies and storage of the built-in browser, one directory for each project and area.
    pub(crate) fn browser_home(&self) -> Result<PathBuf> {
        let path = self.root.join(".browser");
        if !exists(&path, true)? {
            std::fs::create_dir(&path)?;
        }
        Ok(path)
    }

    /// A private non-business directory for optional executables; discovery never creates it.
    pub fn runtime_root(&self) -> PathBuf {
        self.root.join(".runtime")
    }

    /// Exclude every known source folder (including hidden and dormant projects) from executable discovery.
    pub fn workspace_roots(&self) -> Result<Vec<PathBuf>> {
        Ok(self.project_index()?.into_iter().map(|p| p.path).collect())
    }

    /// Read the actual file, not the gated projection. Reserved for exact
    /// lifecycle read-back and tests of the publication boundary.
    fn project_file(&self, id: Uuid) -> Result<Project> {
        let file = self.dir("projects")?.join(format!("{id}.json"));
        if !exists(&file, false)? {
            return Err(Error::UnknownProject);
        }
        let row: Project = read(&file)?;
        if row.project_id != id || !row.path.is_absolute() || row.display_name.trim().is_empty() {
            return Err(Error::InvalidData);
        }
        Ok(row)
    }

    /// Scan the index only. Do not stat the workspace, enumerate attachments, or parse model/session files.
    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let mut rows = self.project_index()?;
        rows.retain(|row| !row.removed);
        Ok(rows)
    }

    /// Include hidden identities for deduplication only. Removed projects must never start on cold launch.
    fn project_index(&self) -> Result<Vec<Project>> {
        let mut rows = Vec::new();
        for entry in fs::read_dir(self.dir("projects")?)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or(Error::InvalidData)?;
            let id = Uuid::parse_str(stem).map_err(|_| Error::InvalidData)?;
            if id.to_string() != stem {
                return Err(Error::InvalidData);
            }
            rows.push(self.project(id)?);
        }
        rows.sort_by_key(|row| (!row.pinned, row.display_name.clone(), row.project_id));
        Ok(rows)
    }

    /// Resolve user-selected directories by actual identity. Publish the project only after both areas exist.
    pub fn register(&self, selected: &Path) -> Result<Project> {
        if !selected.is_absolute() {
            return Err(Error::InvalidDirectory);
        }
        let path = selected
            .canonicalize()
            .map_err(|_| Error::InvalidDirectory)?;
        if !path.is_dir()
            || path.to_str().is_none()
            || path.starts_with(&self.root)
            || self.root.starts_with(&path)
        {
            return Err(Error::InvalidDirectory);
        }
        let _writer = lock(&self.projects)?;
        for mut row in self.project_index()? {
            if row.path == path || same_file::is_same_file(&row.path, &path).unwrap_or(false) {
                if row.removed {
                    // The UUID is reused even if the directory itself has been replaced.
                    self.detach_credentials(row.project_id)?;
                    row.removed = false;
                    write(
                        &self
                            .dir("projects")?
                            .join(format!("{}.json", row.project_id)),
                        &row,
                    )?;
                }
                return Ok(row);
            }
        }
        let project_id = Uuid::new_v4();
        let defaults = self.default_preferences()?.unwrap_or_default();
        let row = Project {
            schema_version: SCHEMA,
            project_id,
            display_name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            path,
            pinned: false,
            removed: false,
            closing: None,
            state: ProjectState::Open,
            main: defaults.clone(),
            parallel: defaults,
            parallel_conversation_id: Some(Uuid::new_v4()),
        };
        let project_dir = self.dir("sessions")?.join(project_id.to_string());
        if exists(&project_dir, true)? {
            return Err(Error::InvalidData);
        }
        let project_file = self.dir("projects")?.join(format!("{project_id}.json"));
        let project_dir = folder(&self.dir("sessions")?, &project_id.to_string())?;
        let publish = || -> Result<()> {
            for area in [Area::Main, Area::Parallel] {
                sessions::initialize(&project_dir, area)?;
            }
            if self.publish_role_change(&row, true)? {
                return Ok(());
            }
            atomic::json(&project_file, &row)?.create()
        };
        if let Err(error) = publish() {
            // A failed directory barrier can leave a visible index. Never orphan that project's areas.
            if matches!(exists(&project_file, false), Ok(false)) {
                let _ = fs::remove_dir_all(project_dir);
            }
            return Err(error);
        }
        Ok(row)
    }

    /// Merge only one area's preferences into the latest config under the project writer.
    pub fn set_area_preferences(&self, id: Uuid, area: Area, prefs: AreaPreferences) -> Result<()> {
        let _writer = lock(&self.projects)?;
        let mut project = self.project(id)?;
        if project.state != ProjectState::Open || project.closing.is_some() || project.removed {
            return Err(Error::InvalidReference);
        }
        if prefs.normal_model_id.is_some()
            || prefs.task_flow_model_id.is_some()
            || prefs.compaction_model_id.is_some()
            || prefs.image_model_id.is_some()
        {
            let catalog = self.catalog()?;
            for model_id in [
                prefs.normal_model_id,
                prefs.task_flow_model_id,
                prefs.compaction_model_id,
                prefs.image_model_id,
            ]
            .into_iter()
            .flatten()
            {
                if !catalog.models.iter().any(|m| m.id == model_id) {
                    return Err(Error::InvalidReference);
                }
            }
        }
        match area {
            Area::Main => project.main = prefs,
            Area::Parallel => project.parallel = prefs,
        }
        write(&self.dir("projects")?.join(format!("{id}.json")), &project)
    }
}
