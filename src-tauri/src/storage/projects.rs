//! Project operations edit one project file. Directory selection is the only way to bind a path.
use super::{Area, Error, Project, ProjectState, Result, Store, atomic, lock, write};
use serde::Deserialize;
use std::{
    fs,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

/// Each operation is explicit, so a stale reopen cannot restore an archived project or reverse a pin.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ProjectAction {
    Pin,
    Unpin,
    Rename { name: String },
    Close,
    Archive,
    Reopen,
    Restore,
    Remove,
}

/// Display names are text, never filesystem components. Reject invisible or multiline labels.
fn label(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
        return Err(Error::InvalidName);
    }
    Ok(name)
}

/// Create only one new child under the parent selected in the system dialog. Never adopt or remove an existing child.
pub(crate) fn create_child(parent: &Path, name: &str) -> Result<PathBuf> {
    let name = label(name)?;
    let mut parts = Path::new(name).components();
    if !matches!(parts.next(), Some(Component::Normal(_)))
        || parts.next().is_some()
        || name.contains(['/', '\\', ':'])
        || name.ends_with('.')
    {
        return Err(Error::InvalidName);
    }
    let parent = parent.canonicalize().map_err(|_| Error::InvalidDirectory)?;
    let path = parent.join(name);
    fs::create_dir(&path).map_err(|err| match err.kind() {
        std::io::ErrorKind::AlreadyExists => Error::FolderExists,
        std::io::ErrorKind::PermissionDenied => Error::InvalidDirectory,
        _ => err.into(),
    })?;
    atomic::sync_dir(&parent).map_err(|_| Error::DurabilityUncertain)?;
    if path.canonicalize().map_err(|_| Error::InvalidDirectory)? != path {
        return Err(Error::InvalidDirectory);
    }
    Ok(path)
}

impl Store {
    /// Resolve the exact registered open directory under the lifecycle writer. A renderer can
    /// identify an existing project, never supply the path sent to the remote service.
    pub(crate) fn office_directory(&self, id: Uuid) -> Result<String> {
        self.office_root(id).map(|(_, uri)| uri)
    }

    /// The same directory with its verified local path, which only describes how its volume compares names.
    pub(crate) fn office_root(&self, id: Uuid) -> Result<(PathBuf, String)> {
        let (project, uri) = self.office_project(id)?;
        Ok((project.path, uri))
    }

    /// The same directory with its parallel conversation, which the first remote write has pinned. This never creates one.
    pub(crate) fn office_chats(&self, id: Uuid) -> Result<(String, Uuid)> {
        let (project, uri) = self.office_project(id)?;
        let parallel = project.parallel_conversation_id;
        let parallel = parallel.filter(|parallel| !parallel.is_nil() && *parallel != id);
        Ok((uri, parallel.ok_or(Error::InvalidReference)?))
    }

    fn office_project(&self, id: Uuid) -> Result<(Project, String)> {
        let _writer = lock(&self.projects)?;
        let project = self.project(id)?;
        if project.state != ProjectState::Open
            || project.removed
            || project.closing.is_some()
            || !project.path.is_dir()
            || project.path.canonicalize()? != project.path
        {
            return Err(Error::InvalidReference);
        }
        let uri = url::Url::from_file_path(&project.path).map_err(|_| Error::InvalidDirectory)?;
        if uri.host_str().is_some() || uri.as_str().len() > 8192 {
            return Err(Error::InvalidDirectory);
        }
        Ok((project, uri.into()))
    }

    /// Pin the parallel conversation before the first remote write. Reuse it on every later consent,
    /// even after a lost response, a context reset, sign-out, rename or an application restart.
    pub(crate) fn office_conversation(&self, id: Uuid) -> Result<Uuid> {
        let _writer = lock(&self.projects)?;
        let mut row = self.project(id)?;
        if row.state != ProjectState::Open || row.removed || row.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        if let Some(saved) = row.parallel_conversation_id {
            return (!saved.is_nil() && saved != id)
                .then_some(saved)
                .ok_or(Error::InvalidData);
        }
        let conversation = Uuid::new_v4();
        row.parallel_conversation_id = Some(conversation);
        write(&self.dir("projects")?.join(format!("{id}.json")), &row)?;
        Ok(conversation)
    }

    /// Bind an optional fresh directory to the same registration path used by ordinary folder selection.
    pub(crate) fn selected_project(&self, selected: &Path, child: Option<&str>) -> Result<Project> {
        if !selected.is_absolute() {
            return Err(Error::InvalidDirectory);
        }
        match child {
            None => self.register(selected),
            Some(name) => {
                let parent = selected
                    .canonicalize()
                    .map_err(|_| Error::InvalidDirectory)?;
                if parent.starts_with(&self.root) {
                    return Err(Error::InvalidDirectory);
                }
                self.register(&create_child(&parent, name)?)
            }
        }
    }

    /// Validate the original path, including any newly introduced symlink, before reactivating a project.
    fn check_reopen(&self, row: &Project) -> Result<()> {
        if !row.path.is_dir()
            || row
                .path
                .canonicalize()
                .map_err(|_| Error::InvalidDirectory)?
                != row.path
        {
            return Err(Error::InvalidDirectory);
        }
        fs::read_dir(&row.path).map_err(|_| Error::InvalidDirectory)?;
        for area in [Area::Main, Area::Parallel] {
            self.session(row.project_id, area)?;
        }
        Ok(())
    }

    /// Merge a single change into the latest config, retaining both areas and refusing stale lifecycle actions.
    pub(crate) fn change_project(
        &self,
        id: Uuid,
        expected: ProjectState,
        action: &ProjectAction,
    ) -> Result<Project> {
        use ProjectAction::*;
        use ProjectState::*;
        let _writer = lock(&self.projects)?;
        let mut row = self.project(id)?;
        if row.removed || row.state != expected || row.closing.is_some() {
            return Err(Error::StaleRevision);
        }
        match (action, row.state) {
            (Pin, Open | Closed) => row.pinned = true,
            (Unpin, Open | Closed) => row.pinned = false,
            (Rename { name }, _) => row.display_name = label(name)?.to_owned(),
            (Close, Open) => row.state = Closed,
            (Archive, Open | Closed) => row.state = Archived,
            (Restore, Archived) | (Reopen, Closed) => {
                self.check_reopen(&row)?;
                self.fill_workspace_roles(&mut row)?;
                row.state = Open;
            }
            (Remove, _) => {
                self.detach_credentials(id)?;
                if row.state == Open {
                    row.state = Closed;
                }
                row.removed = true;
                row.pinned = false;
            }
            _ => return Err(Error::InvalidReference),
        }
        if (row.state == Open) == (expected == Open)
            || !self.publish_role_change(&row, row.state == Open)?
        {
            write(&self.dir("projects")?.join(format!("{id}.json")), &row)?;
        }
        Ok(row)
    }
}
