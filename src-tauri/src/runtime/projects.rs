//! Project lifecycle operations shared by the picker and the sidebar. The caller owns the startup write lock.
use super::Runtimes;
use crate::storage::{
    Area, Error, Project, ProjectAction, ProjectState, Result, Store, recovery::Startup,
};
use std::path::Path;
use uuid::Uuid;

impl Runtimes {
    fn check_project_access(&self) -> Result<()> {
        let registry = super::checked(&self.registry)?;
        if registry.closed || registry.exiting {
            return Err(Error::ProjectBusy);
        }
        Ok(())
    }

    /// Folder selection never restores archives. Duplicate selections reuse the original two slots.
    pub fn select_folder(
        &self,
        store: &Store,
        startup: &mut Startup,
        path: &Path,
        child: Option<&str>,
    ) -> Result<Project> {
        self.check_project_access()?;
        let row = store.selected_project(path, child)?;
        if row.closing.is_some() {
            return Ok(row);
        }
        let id = row.project_id;
        match row.state {
            ProjectState::Archived => Ok(row),
            ProjectState::Closed => {
                self.project_action(store, startup, id, row.state, ProjectAction::Reopen)
            }
            ProjectState::Open => {
                if !startup.areas.contains_key(&(id, Area::Main)) {
                    startup.prepare(store, id);
                }
                self.open(store, startup, id);
                Ok(row)
            }
        }
    }

    /// Only an idle project may be retired without an explicit user decision.
    fn retire(
        &self,
        store: &Store,
        startup: &mut Startup,
        id: Uuid,
        expected: ProjectState,
        action: &ProjectAction,
    ) -> Result<Project> {
        use crate::storage::CloseKind;
        if expected != ProjectState::Open {
            return store.change_project(id, expected, action);
        }
        let kind = match action {
            ProjectAction::Close => CloseKind::Close,
            ProjectAction::Archive => CloseKind::Archive,
            ProjectAction::Remove => CloseKind::Remove,
            _ => return Err(Error::InvalidReference),
        };
        // An uncertain first write belongs to an existing confirmation. The
        // headless idle shortcut cannot supply consent or cancel it on retry.
        if self.pending_close(id, kind).is_some() {
            return Err(Error::ProjectBusy);
        }
        let plan = self.begin_close(store, id, kind)?;
        if !plan.affected.is_empty() {
            self.cancel_close(store, id, plan.intent.token)?;
            return Err(Error::ProjectBusy);
        }
        self.finish_close(store, startup, id, plan.intent.token)
    }

    /// Only an explicit reopen or restore prepares a dormant project. Metadata edits never restart a CLI.
    pub fn project_action(
        &self,
        store: &Store,
        startup: &mut Startup,
        id: Uuid,
        expected: ProjectState,
        action: ProjectAction,
    ) -> Result<Project> {
        self.check_project_access()?;
        use ProjectAction::*;
        match action {
            Close | Archive | Remove => self.retire(store, startup, id, expected, &action),
            Restore | Reopen => {
                let row = store.change_project(id, expected, &action)?;
                startup.prepare(store, id);
                self.open(store, startup, id);
                Ok(row)
            }
            Pin | Unpin | Rename { .. } => store.change_project(id, expected, &action),
        }
    }
}
