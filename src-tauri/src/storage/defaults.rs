//! Workspace defaults are a template, not a second provider catalog or a queue snapshot.
use super::*;
use crate::storage::{Area, AreaPolicy, AreaPreferences, Project, ProjectState, policy::stored};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Template {
    pub(super) schema_version: u32,
    pub(super) preferences: AreaPreferences,
}

/// The webview uses provider/model pairs. Only stable catalog IDs go to disk.
#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceDefaults {
    pub revision: Uuid,
    pub choices: ModelChoices,
    pub image: Option<ModelKey>,
    pub policy: AreaPolicy,
}

impl Catalog {
    fn image_id(&self, key: &ModelKey) -> Result<Uuid> {
        // A provider's chat protocol does not describe the capabilities of each model.
        self.active_model(key.provider_id, &key.model_id)
            .map(|(_, model)| model.id)
    }

    fn template(&self, edit: &WorkspaceDefaults) -> Result<AreaPreferences> {
        let resolve = |k: &ModelKey| {
            self.active_model(k.provider_id, &k.model_id)
                .map(|(_, m)| m.id)
        };
        Ok(AreaPreferences {
            normal_model_id: Some(resolve(
                edit.choices
                    .normal
                    .as_ref()
                    .ok_or(Error::InvalidReference)?,
            )?),
            task_flow_model_id: edit.choices.task_flow.as_ref().map(resolve).transpose()?,
            compaction_model_id: edit.choices.compaction.as_ref().map(resolve).transpose()?,
            image_model_id: edit
                .image
                .as_ref()
                .map(|key| self.image_id(key))
                .transpose()?,
            workspace_initialized: true,
            reasoning_effort: Some(stored(edit.policy.reasoning_effort)?),
            permission_mode: Some(stored(edit.policy.permission_mode)?),
            auto_compact: Some(edit.policy.auto_compact),
            subagents: false,
        })
    }
}

impl Store {
    /// Serialized with project edits. Never treat malformed or future data as an empty template.
    pub(in crate::storage) fn default_preferences(&self) -> Result<Option<AreaPreferences>> {
        context_commit::ready(&self.dir("models")?)?;
        let path = self.dir("models")?.join("workspace.json");
        if !exists(&path, false)? {
            return Ok(None);
        }
        let row: Template = read(&path)?;
        row.preferences.policy()?;
        if row.preferences.normal_model_id.is_none() {
            return Err(Error::InvalidReference);
        }
        Ok(Some(row.preferences))
    }

    /// Caller holds the catalog lock. The catalog's initial choice is only a fallback before
    /// setup. Never advertise a disabled workspace choice or silently pick the old fallback.
    pub(super) fn effective_catalog(&self) -> Result<(Uuid, Catalog)> {
        let (revision, mut data) = load(&self.dir("models")?)?;
        if let Some(defaults) = self.default_preferences()? {
            data.default_model_id = data.model_key(defaults.normal_model_id).and_then(|key| {
                data.active_model(key.provider_id, &key.model_id)
                    .ok()
                    .map(|(_, model)| model.id)
            });
        }
        Ok((revision, data))
    }

    /// Return the adjusted template for the same transaction as the restored catalog.
    pub(super) fn restored_template(&self, model: Option<Uuid>) -> Result<Option<AreaPreferences>> {
        let Some(mut preferences) = self.default_preferences()? else {
            return Ok(None);
        };
        if model.is_none() || model == preferences.normal_model_id {
            return Ok(None);
        }
        preferences.normal_model_id = model;
        Ok(Some(preferences))
    }

    pub fn workspace_defaults(&self) -> Result<WorkspaceDefaults> {
        let _writer = lock(&self.projects)?;
        let _catalog = lock(&self.catalog)?;
        let (revision, catalog) = load(&self.dir("models")?)?;
        let prefs = match self.default_preferences()? {
            Some(saved) => saved,
            None => AreaPreferences {
                normal_model_id: catalog.default_model_id,
                // Suggest full access only for a new template; no permission changes until Save.
                permission_mode: Some(stored(crate::storage::Permission::BypassPermissions)?),
                ..Default::default()
            },
        };
        Ok(WorkspaceDefaults {
            revision,
            choices: catalog.choices(&prefs),
            image: catalog.model_key(prefs.image_model_id),
            policy: prefs.policy()?,
        })
    }

    pub fn workspace_configured(&self) -> Result<bool> {
        let _writer = lock(&self.projects)?;
        let _catalog = lock(&self.catalog)?;
        let Some(prefs) = self.default_preferences()? else {
            return Ok(false);
        };
        let (_, catalog) = load(&self.dir("models")?)?;
        Ok(catalog
            .model_key(prefs.normal_model_id)
            .is_some_and(|key| catalog.active_model(key.provider_id, &key.model_id).is_ok()))
    }

    pub fn save_workspace_defaults(&self, edit: &WorkspaceDefaults) -> Result<()> {
        let _writer = lock(&self.projects)?;
        let _catalog = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (revision, catalog) = load(&dir)?;
        if edit.revision != revision {
            return Err(Error::StaleRevision);
        }
        let row = Template {
            schema_version: SCHEMA,
            preferences: catalog.template(edit)?,
        };
        let path = dir.join("workspace.json");
        let prior = self.default_preferences()?;
        if prior.is_some() {
            write(&path, &row)
        } else {
            atomic::json(&path, &row)?.create()
        }
    }

    /// Seed missing fields once on open. Explicit project values (including false and
    /// following the normal model for optional roles) must survive later global edits.
    pub(in crate::storage) fn inherit_workspace(&self, project: &mut Project) -> Result<()> {
        let choices = |area: &AreaPreferences| {
            (
                area.normal_model_id,
                area.task_flow_model_id,
                area.compaction_model_id,
                area.image_model_id,
            )
        };
        let before = [choices(&project.main), choices(&project.parallel)];
        if !self.fill_workspace_roles(project)? {
            return Ok(());
        }
        let changed = before != [choices(&project.main), choices(&project.parallel)];
        if !changed || !self.publish_role_change(project, true)? {
            write(
                &self
                    .dir("projects")?
                    .join(format!("{}.json", project.project_id)),
                project,
            )?;
        }
        Ok(())
    }

    /// Reopens must compute their final roles before any window is reduced.
    pub(in crate::storage) fn fill_workspace_roles(&self, project: &mut Project) -> Result<bool> {
        let Some(defaults) = self.default_preferences()? else {
            return Ok(false);
        };
        let before = project.clone();
        for prefs in [&mut project.main, &mut project.parallel] {
            if prefs.normal_model_id.is_none() {
                prefs.normal_model_id = defaults.normal_model_id;
                prefs.task_flow_model_id = prefs.task_flow_model_id.or(defaults.task_flow_model_id);
                prefs.compaction_model_id =
                    prefs.compaction_model_id.or(defaults.compaction_model_id);
            }
            if !prefs.workspace_initialized {
                prefs.image_model_id = prefs.image_model_id.or(defaults.image_model_id);
                prefs.workspace_initialized = true;
            }
            if prefs.reasoning_effort.is_none() {
                prefs.reasoning_effort = defaults.reasoning_effort.clone();
            }
            if prefs.permission_mode.is_none() {
                prefs.permission_mode = defaults.permission_mode.clone();
            }
            prefs.auto_compact = prefs.auto_compact.or(defaults.auto_compact);
        }
        Ok(*project != before)
    }

    /// Hold the project writer throughout. Stage and flush both files before publishing, and
    /// retain the original area on a rejected second write. Never overwrite unrelated defaults.
    pub(in crate::storage) fn commit_area(
        &self,
        project: &Project,
        update: impl FnOnce(&mut AreaPreferences),
    ) -> Result<()> {
        let path = self
            .dir("projects")?
            .join(format!("{}.json", project.project_id));
        let Some(mut defaults) = self.default_preferences()? else {
            // A pre-setup profile has no template yet; only explicit setup creates it.
            return write(&path, project);
        };
        let previous = defaults.clone();
        update(&mut defaults);
        if defaults == previous {
            return write(&path, project);
        }
        let global = self.dir("models")?.join("workspace.json");
        let rollback = atomic::json(&path, &self.project(project.project_id)?)?;
        let local = atomic::json(&path, project)?;
        let next = atomic::json(
            &global,
            &Template {
                schema_version: SCHEMA,
                preferences: defaults,
            },
        )?;
        local.replace()?;
        if let Err(err) = next.replace() {
            if err != Error::DurabilityUncertain {
                rollback.replace().map_err(|_| Error::DurabilityUncertain)?;
            }
            return Err(err);
        }
        Ok(())
    }

    pub fn choose_image(
        &self,
        id: Uuid,
        area: Area,
        key: &ModelKey,
        expected: Uuid,
    ) -> Result<AreaPreferences> {
        let _writer = lock(&self.projects)?;
        let mut project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        let _catalog = lock(&self.catalog)?;
        let (revision, catalog) = load(&self.dir("models")?)?;
        if expected != revision {
            return Err(Error::StaleRevision);
        }
        let image = Some(catalog.image_id(key)?);
        let prefs = match area {
            Area::Main => &mut project.main,
            Area::Parallel => &mut project.parallel,
        };
        prefs.image_model_id = image;
        let saved = prefs.clone();
        self.commit_area(&project, |global| global.image_model_id = image)?;
        Ok(saved)
    }
}
