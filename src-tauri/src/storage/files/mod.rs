//! Main-window project inspector. No API accepts replacement bytes, a root path, or a caller-created change.
use super::{Area, ProjectState, Store};
use crate::runtime::Execution;
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use uuid::Uuid;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
use platform::Folder;
#[cfg(windows)]
use windows as platform;
pub(crate) mod archive;
mod clock;
pub(crate) use clock::local_offset;
pub(crate) mod images;
pub(crate) mod mcp;
pub mod media;
mod private;
pub(crate) mod redact;
#[cfg(test)]
mod tests;

const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 1024 * 1024;
const READ_MAX_BYTES: usize = 100 * 1024 * 1024;
const JOURNAL_BYTES: usize = 16 * MAX_BYTES;

/// Closed categories only. Never forward an OS error, path or file content as a diagnostic.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Issue {
    Unavailable,
    Limit,
    Text,
    Conflict,
    Recovery,
}
pub type Result<T> = std::result::Result<T, Issue>;
impl From<io::Error> for Issue {
    /// Distinguish an unreadable file from a verified absence at the OS boundary.
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

/// List one level only. No arbitrary filesystem handle or absolute path crosses the bridge.
#[derive(Serialize)]
pub struct Entry {
    pub name: String,
    pub directory: bool,
}

/// A file or folder that the user dropped into the chat. Only its path is passed on.
#[derive(Serialize, Debug, PartialEq, Eq)]
pub struct Dropped {
    pub name: String,
    pub path: String,
}

/// Extra identity checks reject a replacement even when it has the same length and timestamp.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    identity: (u64, u64),
    size: u64,
    modified: SystemTime,
    mode: u32,
}

/// Native profile files use the same pinned, no-follow handles as the inspector. This is
/// not a renderer command; the caller supplies a fixed directory and a UUID-derived leaf.
pub(super) fn private_bytes(
    root: &Path,
    directory: &str,
    name: &str,
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    let dir = Folder::open(root, &[directory])?;
    let Some(file) = dir.file(name)? else {
        return Ok(None);
    };
    let before = platform::stamp(&file)?;
    #[cfg(unix)]
    if before.mode & 0o077 != 0 {
        return Err(Issue::Unavailable);
    }
    if before.size > limit as u64 {
        return Err(Issue::Limit);
    }
    let mut bytes = Vec::new();
    (&file).take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != before.size || platform::stamp(&file)? != before {
        return Err(Issue::Conflict);
    }
    Ok(Some(bytes))
}

/// Complete source bytes only: no lossy decoding, newline conversion or truncated undo records.
#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    stamp: Stamp,
    text: String,
}
impl Snapshot {
    /// Read from the validated handle up to `limit` bytes, including a second metadata check against concurrent writes.
    fn read_limited(file: File, limit: usize) -> Result<Self> {
        let stamp = platform::stamp(&file)?;
        if stamp.size > limit as u64 {
            return Err(Issue::Text);
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(usize::try_from(stamp.size).map_err(|_| Issue::Text)?)
            .map_err(|_| Issue::Text)?;
        (&file).take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != stamp.size || platform::stamp(&file)? != stamp {
            return Err(Issue::Conflict);
        }
        if bytes.contains(&0) {
            return Err(Issue::Text);
        }
        let text = String::from_utf8(bytes).map_err(|_| Issue::Text)?;
        Ok(Self { stamp, text })
    }
}

/// Reject traversal, alternate streams, platform aliases, private staging names, and common secrets.
fn valid(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or_default();
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
        && !lower.starts_with(".zonecode-undo-")
        && !lower.starts_with(".env")
        && !matches!(
            lower.as_str(),
            ".git" | ".ssh" | ".llsoai" | ".npmrc" | ".netrc" | "id_rsa" | "id_ed25519"
        )
        && !lower.ends_with(".pem")
        && !lower.ends_with(".key")
        && !matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !((stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Parse a single portable project-relative path. Only directory listing accepts the empty root.
fn parts(path: &str) -> Result<Vec<&str>> {
    if path.is_empty() {
        return Ok(vec![]);
    }
    let parts: Vec<_> = path.split('/').take(65).collect();
    if path.len() > 4096 || parts.len() > 64 || !parts.iter().all(|s| valid(s)) {
        return Err(Issue::Unavailable);
    }
    Ok(parts)
}

/// Resolve the parent once and keep it pinned for the whole transaction.
fn parent<'a>(root: &Path, path: &'a str) -> Result<(Folder, &'a str)> {
    let mut components = parts(path)?;
    let name = components.pop().ok_or(Issue::Unavailable)?;
    Ok((Folder::open(root, &components)?, name))
}

/// What the user can look at also includes `.LLSOAI`. Changes, undo and page previews keep to `parts`.
fn visible(path: &str) -> Result<Vec<&str>> {
    let names: Vec<_> = path.split('/').take(65).collect();
    if path.is_empty() {
        return Ok(vec![]);
    }
    if path.len() > 4096
        || names.len() > 64
        || !(0..names.len()).all(|i| private::shown(&names[..i], names[i]))
    {
        return Err(Issue::Unavailable);
    }
    Ok(names)
}

/// Captured from an original tool invocation before its authorization can leave the native owner.
pub(crate) struct Capture {
    path: String,
    parent: (u64, u64),
    before: Option<Snapshot>,
    expected: Option<String>,
}

/// A recent explicit file read can supply a comparison, never an execution or undo authority.
struct Viewed {
    project_id: Uuid,
    path: String,
    parent: (u64, u64),
    snapshot: Option<Snapshot>,
}

/// Only a successful tool result matching the predicted file bytes has an execution owner.
struct Change {
    id: Uuid,
    project_id: Uuid,
    owner: Option<Execution>,
    path: String,
    parent: (u64, u64),
    before: Option<Snapshot>,
    after: Option<Snapshot>,
    undone: bool,
}

/// Session-local only: do not create a project-side backup, log file, or replayable authorization.
#[derive(Default)]
pub(super) struct Journal {
    rows: VecDeque<Change>,
    viewed: VecDeque<Viewed>,
    bytes: usize,
}

impl Journal {
    /// Append one immutable comparison. Only retain bounded in-memory versions for this app session.
    fn push(&mut self, change: Change) {
        self.bytes += change.bytes();
        self.rows.push_front(change);
        while self.bytes > JOURNAL_BYTES || self.rows.len() > 128 {
            if let Some(old) = self.rows.pop_back() {
                self.bytes -= old.bytes();
            }
        }
    }

    /// Compare only complete observations of the same name in the same physical parent. Neither
    /// a read failure nor a missing permission is evidence that an entry was deleted.
    fn observe(&mut self, next: Viewed) {
        if let Some(index) = self
            .viewed
            .iter()
            .position(|v| v.project_id == next.project_id && v.path == next.path)
            && let Some(previous) = self.viewed.remove(index)
            && previous.parent == next.parent
            && previous.snapshot.as_ref().map(|s| &s.text)
                != next.snapshot.as_ref().map(|s| &s.text)
        {
            self.push(Change {
                id: Uuid::new_v4(),
                project_id: next.project_id,
                owner: None,
                path: next.path.clone(),
                parent: next.parent,
                before: previous.snapshot,
                after: next.snapshot.clone(),
                undone: false,
            });
        }
        self.viewed.push_front(next);
        self.viewed.truncate(8);
    }

    /// Refresh just the most recent explicit reads; never walk a directory or follow a moved parent.
    fn compare_viewed(&mut self, root: &Path, project_id: Uuid) {
        let paths: Vec<_> = self
            .viewed
            .iter()
            .rev()
            .filter(|v| v.project_id == project_id)
            .map(|v| (v.path.clone(), v.parent))
            .collect();
        for (path, identity) in paths {
            let Ok((dir, name)) = parent(root, &path) else {
                continue;
            };
            if dir.identity().ok() != Some(identity) {
                continue;
            }
            let Ok(snapshot) = dir.snapshot(name) else {
                continue;
            };
            self.observe(Viewed {
                project_id,
                path,
                parent: identity,
                snapshot,
            });
        }
    }
}

/// Compact list projection. File bodies are retrieved separately on expansion.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: Uuid,
    pub path: String,
    pub kind: &'static str,
    pub chat_area: Option<Area>,
    pub undone: bool,
}

/// Null means absent, not empty. Only the native owner decides whether a reversal is eligible.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Detail {
    pub id: Uuid,
    pub before: Option<String>,
    pub after: Option<String>,
    pub can_undo: bool,
    pub undone: bool,
}

impl Change {
    /// Bound both the number and total byte size of retained versions across all open projects.
    fn bytes(&self) -> usize {
        self.before
            .iter()
            .chain(&self.after)
            .map(|s| s.text.len())
            .sum()
    }
    /// Revalidate in the original parent, without following a link substituted after the tool returned.
    fn matching<'a>(&'a self, root: &Path) -> Result<(Folder, &'a str)> {
        if self.undone || self.owner.is_none() {
            return Err(Issue::Conflict);
        }
        let (dir, name) = parent(root, &self.path)?;
        if dir.identity()? != self.parent || dir.snapshot(name)? != self.after {
            return Err(Issue::Conflict);
        }
        Ok((dir, name))
    }
}

impl Store {
    /// Keep the lifecycle gate through access. Never authorize a closed, moved, archived or removed project.
    fn inspect<T>(&self, id: Uuid, action: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
        let _gate = self.projects.lock().map_err(|_| Issue::Unavailable)?;
        let row = self.project(id).map_err(|_| Issue::Unavailable)?;
        if row.state != ProjectState::Open
            || row.closing.is_some()
            || row.removed
            || row.path.canonicalize()? != row.path
            || row.path.starts_with(&self.root)
            || self.root.starts_with(&row.path)
        {
            return Err(Issue::Unavailable);
        }
        action(&row.path)
    }

    /// Check the registered open root without reading any file, including on each preview action.
    pub fn preview_ready(&self, id: Uuid) -> Result<()> {
        self.inspect(id, |root| Folder::open(root, &[]).map(|_| ()))
    }

    /// Read a limited public web resource only, through the inspector's pinned directory handles.
    /// Do not update the change journal or offer arbitrary file extensions to page scripts.
    pub fn preview_asset(&self, id: Uuid, path: &str) -> Result<(&'static str, Vec<u8>)> {
        if path.split('/').any(|part| part.starts_with('.')) {
            return Err(Issue::Unavailable);
        }
        let mime = match path
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref()
        {
            Some("html" | "htm") => "text/html; charset=utf-8",
            Some("js" | "mjs") => "text/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("webp") => "image/webp",
            Some("gif") => "image/gif",
            Some("svg") => "image/svg+xml",
            Some("ico") => "image/x-icon",
            Some("woff") => "font/woff",
            Some("woff2") => "font/woff2",
            _ => return Err(Issue::Unavailable),
        };
        self.inspect(id, |root| {
            let (dir, name) = parent(root, path)?;
            let file = dir.file(name)?.ok_or(Issue::Unavailable)?;
            let initial = platform::stamp(&file)?;
            if initial.size > 8 * MAX_BYTES as u64 {
                return Err(Issue::Limit);
            }
            let mut bytes = Vec::new();
            (&file).take(initial.size + 1).read_to_end(&mut bytes)?;
            if initial.size != bytes.len() as u64 || initial != platform::stamp(&file)? {
                return Err(Issue::Conflict);
            }
            Ok((mime, bytes))
        })
    }

    /// Load one explicitly requested directory; selecting a project never scans descendants.
    pub fn list_files(&self, id: Uuid, path: &str) -> Result<Vec<Entry>> {
        self.inspect(id, |root| {
            let folder = visible(path)?;
            let mut entries = Folder::open(root, &folder)?.entries()?;
            entries.retain(|entry| private::shown(&folder, &entry.name));
            entries.sort_by(|a, b| {
                b.directory
                    .cmp(&a.directory)
                    .then_with(|| a.name.cmp(&b.name))
            });
            Ok(entries)
        })
    }

    /// Where a listed file or folder is, for the system's file manager. Its content is not read.
    pub fn locate(&self, id: Uuid, path: &str) -> Result<PathBuf> {
        self.inspect(id, |root| {
            let names = visible(path)?;
            let (name, parents) = names.split_last().ok_or(Issue::Unavailable)?;
            let dir = Folder::open(root, parents)?;
            if Folder::open(root, &names).is_err() && dir.file(name)?.is_none() {
                return Err(Issue::Unavailable);
            }
            let mut full = root.to_owned();
            full.extend(&names);
            Ok(full)
        })
    }

    /// Name dropped files the way the chat does: relative inside the project, in full outside, folders with `/`.
    pub fn dropped(&self, id: Uuid, files: Vec<PathBuf>) -> Result<Vec<Dropped>> {
        self.inspect(id, |root| {
            files
                .into_iter()
                .map(|file| {
                    let name = file.file_name().ok_or(Issue::Unavailable)?;
                    // Resolve the folder only. A link keeps the name that the user sees.
                    let real = file.parent().ok_or(Issue::Unavailable)?;
                    let real = real.canonicalize()?.join(name);
                    let inside = real.strip_prefix(root).ok();
                    let mut path = inside
                        .unwrap_or(&file)
                        .to_str()
                        .ok_or(Issue::Text)?
                        .to_owned();
                    if cfg!(windows) {
                        path = path.replace('\\', "/");
                    }
                    if path.is_empty() {
                        path.push('.');
                    }
                    if file.is_dir() {
                        path.push('/');
                    }
                    // The path is sent as one line of the message.
                    if path.contains(char::is_control) {
                        return Err(Issue::Text);
                    }
                    let name = name.to_str().ok_or(Issue::Text)?.to_owned();
                    Ok(Dropped { name, path })
                })
                .collect()
        })
    }

    /// Expose only complete bounded UTF-8 text, never executable markup or a writable file handle.
    pub fn read_file(&self, id: Uuid, path: &str) -> Result<String> {
        self.inspect(id, |root| {
            let mut folder = visible(path)?;
            let name = folder.pop().ok_or(Issue::Unavailable)?;
            let dir = Folder::open(root, &folder)?;
            let snapshot = dir
                .snapshot_limited(name, READ_MAX_BYTES)?
                .ok_or(Issue::Unavailable)?;
            // Private text (including `.LLSOAI/zonecode/*.json`) and large (> 1 MiB) files are read-only
            // and never retained in the in-memory change journal.
            if folder.iter().any(|part| private::named(part)) || snapshot.text.len() > MAX_BYTES {
                return Ok(snapshot.text);
            }
            let text = snapshot.text.clone();
            self.changes
                .lock()
                .map_err(|_| Issue::Unavailable)?
                .observe(Viewed {
                    project_id: id,
                    path: path.to_owned(),
                    parent: dir.identity()?,
                    snapshot: Some(snapshot),
                });
            Ok(text)
        })
    }

    /// Compute an unambiguous postimage from the native CLI's exact tool arguments. This observes
    /// an operation; it never authorizes, writes or deletes a file on the tool's behalf.
    pub(crate) fn capture_file(&self, id: Uuid, tool: &str, input: &Value) -> Result<Capture> {
        self.inspect(id, |root| {
            let file = Path::new(input["file_path"].as_str().ok_or(Issue::Unavailable)?);
            let relative = if file.is_absolute() {
                file.strip_prefix(root).map_err(|_| Issue::Unavailable)?
            } else {
                file
            };
            let path = relative
                .to_str()
                .ok_or(Issue::Unavailable)?
                .replace(std::path::MAIN_SEPARATOR, "/");
            let (dir, name) = parent(root, &path)?;
            let before = dir.snapshot(name)?;
            let text = before.as_ref().map(|s| s.text.as_str());
            let expected = match tool {
                "Edit" => {
                    let from = input["old_string"].as_str().ok_or(Issue::Unavailable)?;
                    let to = input["new_string"].as_str().ok_or(Issue::Unavailable)?;
                    let old = text.unwrap_or_default();
                    if from.is_empty() && old.is_empty() {
                        Some(to.to_owned())
                    } else {
                        if from.is_empty() {
                            return Err(Issue::Unavailable);
                        }
                        let count = old.matches(from).count();
                        if count == 0
                            || (count > 1 && input["replace_all"] != true)
                            || count.saturating_mul(to.len()) > MAX_BYTES
                        {
                            return Err(Issue::Unavailable);
                        }
                        Some(old.replace(from, to))
                    }
                }
                "Write" => Some(
                    input["content"]
                        .as_str()
                        .ok_or(Issue::Unavailable)?
                        .to_owned(),
                ),
                "Delete" if before.is_some() => None,
                _ => return Err(Issue::Unavailable),
            };
            if expected.as_deref() == text
                || expected
                    .as_ref()
                    .is_some_and(|v| v.len() > MAX_BYTES || v.contains('\0'))
            {
                return Err(Issue::Unavailable);
            }
            Ok(Capture {
                path,
                parent: dir.identity()?,
                before,
                expected,
            })
        })
    }

    /// Publish only after reopening the same parent and checking every expected byte, including absence.
    pub(crate) fn record_file(&self, owner: Execution, capture: Capture) -> Result<Uuid> {
        self.inspect(owner.project_id, |root| {
            let (dir, name) = parent(root, &capture.path)?;
            let after = dir.snapshot(name)?;
            if dir.identity()? != capture.parent
                || after.as_ref().map(|s| s.text.as_str()) != capture.expected.as_deref()
            {
                return Err(Issue::Conflict);
            }
            let id = Uuid::new_v4();
            let change = Change {
                id,
                project_id: owner.project_id,
                owner: Some(owner),
                path: capture.path,
                parent: capture.parent,
                before: capture.before,
                after,
                undone: false,
            };
            let mut journal = self.changes.lock().map_err(|_| Issue::Unavailable)?;
            // A user may have refreshed the panel between the file write and the tool receipt.
            // Promote that exact observation instead of displaying the same change twice.
            if let Some(view) = journal.viewed.iter_mut().find(|v| {
                v.project_id == owner.project_id
                    && v.path == change.path
                    && v.parent == change.parent
            }) {
                view.snapshot = change.after.clone();
            }
            if let Some(row) = journal
                .rows
                .iter_mut()
                .find(|c| c.project_id == owner.project_id && c.path == change.path)
                && row.owner.is_none()
                && row.parent == change.parent
                && row.before == change.before
                && row.after == change.after
            {
                row.owner = Some(owner);
                return Ok(row.id);
            }
            journal.push(change);
            Ok(id)
        })
    }

    /// Report a saved edit on preview failure only for this exact, still-current entry. A prior
    /// version, external observation, deleted file or undone change is not evidence of a saved page.
    pub fn preview_entry_changed(&self, id: Uuid, path: &str) -> bool {
        self.inspect(id, |root| {
            let journal = self.changes.lock().map_err(|_| Issue::Unavailable)?;
            Ok(journal
                .rows
                .iter()
                .find(|row| row.project_id == id && row.path == path)
                .is_some_and(|row| row.after.is_some() && row.matching(root).is_ok()))
        })
        .unwrap_or(false)
    }

    /// Both areas share a directory; list their records with the originating area clearly identified.
    pub fn file_changes(&self, id: Uuid) -> Result<Vec<Summary>> {
        self.inspect(id, |root| {
            let mut journal = self.changes.lock().map_err(|_| Issue::Unavailable)?;
            journal.compare_viewed(root, id);
            Ok(journal
                .rows
                .iter()
                .filter(|c| c.project_id == id)
                .map(|c| Summary {
                    id: c.id,
                    path: c.path.clone(),
                    chat_area: c.owner.map(|o| o.chat_area),
                    undone: c.undone,
                    kind: if c.before.is_none() {
                        "added"
                    } else if c.after.is_none() {
                        "deleted"
                    } else {
                        "modified"
                    },
                })
                .collect())
        })
    }

    /// Stale records remain inspectable but do not advertise an undo operation.
    pub fn file_change(&self, id: Uuid, change_id: Uuid) -> Result<Detail> {
        self.inspect(id, |root| {
            let journal = self.changes.lock().map_err(|_| Issue::Unavailable)?;
            let row = journal
                .rows
                .iter()
                .find(|c| c.id == change_id && c.project_id == id)
                .ok_or(Issue::Unavailable)?;
            Ok(Detail {
                id: row.id,
                before: row.before.as_ref().map(|s| s.text.clone()),
                after: row.after.as_ref().map(|s| s.text.clone()),
                can_undo: row.matching(root).is_ok(),
                undone: row.undone,
            })
        })
    }

    /// Reopen under the project writer. Clients supply only identities; a stale detail response grants no rights.
    pub fn undo_change(&self, id: Uuid, change_id: Uuid) -> Result<()> {
        self.inspect(id, |root| {
            let mut journal = self.changes.lock().map_err(|_| Issue::Unavailable)?;
            let row = journal
                .rows
                .iter_mut()
                .find(|c| c.id == change_id && c.project_id == id)
                .ok_or(Issue::Conflict)?;
            let (dir, name) = row.matching(root).map_err(|_| Issue::Conflict)?;
            dir.restore(name, row, || {})?;
            row.undone = true;
            let changed_path = row.path.clone();
            journal
                .viewed
                .retain(|v| v.project_id != id || v.path != changed_path);
            dir.sync()
        })
    }
}

impl Folder {
    /// Decode only validated ordinary files for the read-only inspector.
    fn snapshot(&self, name: &str) -> Result<Option<Snapshot>> {
        self.snapshot_limited(name, MAX_BYTES)
    }

    fn snapshot_limited(&self, name: &str, limit: usize) -> Result<Option<Snapshot>> {
        self.file(name)?
            .map(|file| Snapshot::read_limited(file, limit))
            .transpose()
    }

    /// Stage and flush original bytes first. Move the live entry aside without overwriting any name,
    /// verify the actual displaced version and publish only into a vacant slot. A racing replacement
    /// always wins; in a double conflict preserve the displaced file for manual recovery.
    fn restore(&self, name: &str, row: &Change, before_move: impl FnOnce()) -> Result<()> {
        let stage = format!(".zonecode-undo-{}", Uuid::new_v4());
        let held = format!(".zonecode-undo-{}", Uuid::new_v4());
        if let Some(old) = &row.before {
            let mut file = self.create(&stage)?;
            let prepared = (|| -> Result<()> {
                file.write_all(old.text.as_bytes())?;
                Self::permissions(&file, old.stamp.mode)?;
                file.sync_all()?;
                Ok(())
            })();
            drop(file);
            if let Err(issue) = prepared {
                self.discard(&stage)?;
                return Err(issue);
            }
        }
        before_move();
        let displaced = row.after.is_some();
        let mut moved = false;
        let result = (|| -> Result<()> {
            if displaced {
                self.move_new(name, &held)?;
                moved = true;
                if self.snapshot(&held)? != row.after {
                    return Err(Issue::Conflict);
                }
            }
            if row.before.is_some() {
                self.move_new(&stage, name)?;
            }
            Ok(())
        })();
        if let Err(issue) = result {
            let rollback = if moved {
                self.move_new(&held, name)
            } else {
                Ok(())
            };
            if row.before.is_some() {
                self.discard(&stage)?;
            }
            rollback.map_err(|_| Issue::Recovery)?;
            return Err(issue);
        }
        if displaced {
            if self.snapshot(&held).map_err(|_| Issue::Recovery)? != row.after {
                return Err(Issue::Recovery);
            }
            self.discard(&held)?;
        }
        Ok(())
    }
}
