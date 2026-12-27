//! Derive roles from confirmed, open projects. The workspace template is not a reference.
use super::*;
use crate::storage::{Area, AreaPreferences, Project, ProjectState, digest};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum ContextGroup {
    Compaction,
    Normal,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextUse {
    pub project: String,
    pub area: Area,
    pub compaction: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextRow {
    pub provider: String,
    pub model: String,
    pub length: u32,
    pub max_tokens: u32,
    pub disabled: bool,
    pub uses: Vec<ContextUse>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextPreview {
    pub token: String,
    pub rows: Vec<ContextRow>,
    pub retired: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionImpact {
    pub provider: String,
    pub model: String,
    pub before: u32,
    pub after: u32,
    pub max_tokens: u32,
    pub references: usize,
    pub shared: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionPreview {
    pub token: String,
    pub changes: Vec<SelectionImpact>,
}

#[derive(Default)]
pub(super) struct Roles {
    pub compact: BTreeSet<Uuid>,
    uses: BTreeMap<Uuid, Vec<ContextUse>>,
    pub token: String,
}

fn ids(p: &AreaPreferences) -> impl Iterator<Item = Uuid> {
    [
        p.compaction_model_id,
        p.normal_model_id,
        p.task_flow_model_id,
        p.image_model_id,
    ]
    .into_iter()
    .flatten()
}

impl Catalog {
    pub fn default_compaction_context_length(&self) -> u32 {
        self.default_compaction_context_length.unwrap_or(1_000_000)
    }
    pub(super) fn apply_roles(&mut self, roles: &Roles, affected: &HashSet<Uuid>) -> bool {
        let normal = self.default_context_length();
        let compact = self.default_compaction_context_length();
        let live: HashSet<_> = self
            .providers
            .iter()
            .filter(|p| !p.removed)
            .map(|p| p.id)
            .collect();
        let mut changed = false;
        for model in self
            .models
            .iter_mut()
            .filter(|m| affected.contains(&m.id) && m.listed() && live.contains(&m.provider_id))
        {
            let target = if roles.compact.contains(&model.id) {
                compact
            } else {
                normal
            };
            if model.settings.context_length != target {
                model.settings.apply_context(target);
                changed = true;
            }
        }
        changed
    }
}

impl Store {
    /// Callers hold projects then catalog. Pending closes still count during lifecycle
    /// writes; user previews wait for those decisions to settle.
    pub(super) fn context_roles(
        &self,
        data: &Catalog,
        replacement: Option<&Project>,
        stable: bool,
    ) -> Result<Roles> {
        let mut projects = self.project_index()?;
        if let Some(next) = replacement {
            projects.retain(|p| p.project_id != next.project_id);
            projects.push(next.clone());
        }
        projects.retain(|p| p.state == ProjectState::Open && !p.removed);
        projects.sort_by_key(|p| p.project_id);
        let known: HashSet<_> = data.models.iter().map(|m| m.id).collect();
        let mut roles = Roles::default();
        let mut witness = vec![];
        for p in &projects {
            if stable && p.closing.is_some() {
                return Err(Error::StaleRevision);
            }
            for (area, prefs) in [(Area::Main, &p.main), (Area::Parallel, &p.parallel)] {
                witness.push((
                    p.project_id,
                    &p.display_name,
                    area,
                    prefs.normal_model_id,
                    prefs.task_flow_model_id,
                    prefs.compaction_model_id,
                    prefs.image_model_id,
                ));
                for id in ids(prefs).collect::<BTreeSet<_>>() {
                    if !known.contains(&id) {
                        return Err(Error::InvalidReference);
                    }
                    let compaction = prefs.compaction_model_id == Some(id);
                    if compaction {
                        roles.compact.insert(id);
                    }
                    roles.uses.entry(id).or_default().push(ContextUse {
                        project: p.display_name.clone(),
                        area,
                        compaction,
                    });
                }
            }
        }
        roles.token = fingerprint(&witness)?;
        Ok(roles)
    }

    /// Snapshot the role partition once; the editor can recalculate counts as the user types.
    pub fn preview_context(&self, revision: Uuid, group: ContextGroup) -> Result<ContextPreview> {
        let _projects = lock(&self.projects)?;
        let _catalog = lock(&self.catalog)?;
        let (rev, data) = self.effective_catalog()?;
        if rev != revision {
            return Err(Error::StaleRevision);
        }
        let mut roles = self.context_roles(&data, None, true)?;
        let mut rows = vec![];
        let mut retired = 0;
        for model in &data.models {
            let provider = data
                .providers
                .iter()
                .find(|p| p.id == model.provider_id)
                .ok_or(Error::InvalidReference)?;
            if !model.listed() || provider.removed {
                retired += usize::from(roles.compact.contains(&model.id));
                continue;
            }
            if roles.compact.contains(&model.id) != (group == ContextGroup::Compaction) {
                continue;
            }
            rows.push(ContextRow {
                provider: provider.name.clone(),
                model: model.model_id.clone(),
                length: model.settings.context_length,
                max_tokens: model.settings.max_tokens,
                disabled: !provider.enabled || !model.enabled,
                uses: roles.uses.remove(&model.id).unwrap_or_default(),
            });
        }
        Ok(ContextPreview {
            token: fingerprint(&(revision, group, roles.token))?,
            rows,
            retired,
        })
    }

    pub fn save_context(
        &self,
        expected: Uuid,
        group: ContextGroup,
        length: u32,
        sync: bool,
        preview: Option<&str>,
    ) -> Result<CatalogView> {
        if length == 0 {
            return Err(Error::InvalidData);
        }
        let _projects = lock(&self.projects)?;
        let _catalog = lock(&self.catalog)?;
        let dir = self.dir("models")?;
        let (revision, mut data) = load(&dir)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        self.default_preferences()?;
        if sync {
            let roles = self.context_roles(&data, None, true)?;
            if preview != Some(fingerprint(&(revision, group, &roles.token))?.as_str()) {
                return Err(Error::StaleRevision);
            }
            let retained: HashSet<_> = data
                .providers
                .iter()
                .filter(|p| !p.removed)
                .map(|p| p.id)
                .collect();
            for m in &mut data.models {
                if retained.contains(&m.provider_id)
                    && m.listed()
                    && roles.compact.contains(&m.id) == (group == ContextGroup::Compaction)
                {
                    m.settings.apply_context(length);
                }
            }
        }
        match group {
            ContextGroup::Compaction => {
                data.default_compaction_context_length = (length != 1_000_000).then_some(length)
            }
            ContextGroup::Normal => data.default_context_length = Some(length),
        }
        data.validate()?;
        publish(&dir, data)?;
        let (revision, data) = self.effective_catalog()?;
        Ok(data.view(revision))
    }

    /// Only reactivated records need repartitioning. Do not touch unrelated custom lengths.
    pub(super) fn restored_contexts(
        &self,
        data: &mut Catalog,
        affected: &HashSet<Uuid>,
    ) -> Result<()> {
        if !affected.is_empty() {
            let roles = self.context_roles(data, None, true)?;
            data.apply_roles(&roles, affected);
        }
        Ok(())
    }

    /// Recalculate only the entering project's models or the departing compression roles.
    pub(in crate::storage) fn publish_role_change(
        &self,
        project: &Project,
        opening: bool,
    ) -> Result<bool> {
        let mut affected = HashSet::new();
        for prefs in [&project.main, &project.parallel] {
            if opening {
                affected.extend(ids(prefs));
            } else {
                affected.extend(prefs.compaction_model_id);
            }
        }
        if affected.is_empty() {
            return Ok(false);
        }
        let _catalog = lock(&self.catalog)?;
        let (rev, mut data) = load(&self.dir("models")?)?;
        let roles = self.context_roles(&data, Some(project), false)?;
        if !opening {
            affected.retain(|id| !roles.compact.contains(id));
        }
        if !data.apply_roles(&roles, &affected) {
            return Ok(false);
        }
        self.publish_context(rev, data, Some(project), None)?;
        Ok(true)
    }

    /// Preview and confirm use the same resolver and post-edit reference set.
    pub fn selection_context(
        &self,
        id: Uuid,
        area: Area,
        choices: &ModelChoices,
        expected: Uuid,
        prior: &ModelChoices,
    ) -> Result<SelectionPreview> {
        self.edit_selection(id, area, choices, expected, Some(prior), None, false)
            .map(|v| v.1)
    }

    pub fn confirm_selection(
        &self,
        id: Uuid,
        area: Area,
        choices: &ModelChoices,
        expected: Uuid,
        prior: &ModelChoices,
        token: Option<&str>,
    ) -> Result<(AreaPreferences, CatalogView)> {
        let (prefs, _, catalog) =
            self.edit_selection(id, area, choices, expected, Some(prior), token, true)?;
        Ok((prefs, catalog.ok_or(Error::InvalidData)?))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn edit_selection(
        &self,
        id: Uuid,
        area: Area,
        choices: &ModelChoices,
        expected: Uuid,
        prior: Option<&ModelChoices>,
        token: Option<&str>,
        commit: bool,
    ) -> Result<(AreaPreferences, SelectionPreview, Option<CatalogView>)> {
        let _writer = lock(&self.projects)?;
        let mut project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        let _guard = lock(&self.catalog)?;
        let (revision, mut data) = load(&self.dir("models")?)?;
        if revision != expected {
            return Err(Error::StaleRevision);
        }
        let prefs = match area {
            Area::Main => &mut project.main,
            Area::Parallel => &mut project.parallel,
        };
        if prior.is_some_and(|old| old != &data.choices(prefs)) {
            return Err(Error::StaleRevision);
        }
        let original = prefs.clone();
        let resolve = |k: &ModelKey| {
            data.active_model(k.provider_id, &k.model_id)
                .map(|(_, m)| m.id)
        };
        prefs.normal_model_id = Some(resolve(
            choices.normal.as_ref().ok_or(Error::InvalidReference)?,
        )?);
        prefs.task_flow_model_id = choices.task_flow.as_ref().map(resolve).transpose()?;
        prefs.compaction_model_id = choices.compaction.as_ref().map(resolve).transpose()?;
        let result = prefs.clone();
        let old = original.compaction_model_id;
        let new = result.compaction_model_id;
        let defaults = self.default_preferences()?;
        let update = |g: &mut AreaPreferences| {
            g.normal_model_id = result.normal_model_id;
            if original.task_flow_model_id != result.task_flow_model_id {
                g.task_flow_model_id = result.task_flow_model_id;
            }
            if old != new {
                g.compaction_model_id = new;
            }
        };
        let mut preview = SelectionPreview {
            token: String::new(),
            changes: vec![],
        };
        if old != new {
            let roles = self.context_roles(&data, Some(&project), true)?;
            preview.token = fingerprint(&(
                revision,
                id,
                area,
                &original,
                choices,
                &defaults,
                &roles.token,
            ))?;
            if commit && prior.is_some() && token != Some(&preview.token) {
                return Err(Error::StaleRevision);
            }
            let normal = data.default_context_length();
            let compact = data.default_compaction_context_length();
            for key in [new, old].into_iter().flatten() {
                let m = data
                    .models
                    .iter_mut()
                    .find(|m| m.id == key)
                    .ok_or(Error::InvalidReference)?;
                let p = data
                    .providers
                    .iter()
                    .find(|p| p.id == m.provider_id)
                    .ok_or(Error::InvalidReference)?;
                if !m.listed() || p.removed {
                    continue;
                }
                let uses = roles.uses.get(&key).map(Vec::as_slice).unwrap_or_default();
                let references = uses.iter().filter(|u| u.compaction).count();
                let before = m.settings.context_length;
                let after = if new == Some(key) {
                    compact
                } else if references == 0 {
                    normal
                } else {
                    before
                };
                preview.changes.push(SelectionImpact {
                    provider: p.name.clone(),
                    model: m.model_id.clone(),
                    before,
                    after,
                    max_tokens: m.settings.max_tokens,
                    references,
                    shared: uses.len(),
                });
                m.settings.apply_context(after);
            }
        }
        if !commit {
            return Ok((result, preview, None));
        }
        if old != new {
            let template = defaults.map(|mut g| {
                update(&mut g);
                g
            });
            self.publish_context(revision, data, Some(&project), template)?;
        } else {
            self.commit_area(&project, update)?;
        }
        let (revision, saved) = self.effective_catalog()?;
        Ok((result, preview, Some(saved.view(revision))))
    }
}

fn fingerprint(value: &impl Serialize) -> Result<String> {
    Ok(digest(
        &serde_json::to_vec(value).map_err(|_| Error::InvalidData)?,
    ))
}
