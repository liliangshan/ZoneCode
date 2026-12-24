//! One local policy per project area. Neither provider metadata nor credentials are copied into it.
use super::{Area, AreaPreferences, Error, ProjectState, Result, Store, lock};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Only the effort levels supported by the shared chat selector may cross IPC.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    #[default]
    Auto,
    Low,
    Medium,
    High,
    Xhigh,
}

/// The default never grants full access. This setting is local and is not a provider parameter.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    #[default]
    AcceptEdits,
    BypassPermissions,
}

/// Effective non-model controls. A fresh area follows automatic reasoning, restricted access and no auto compact.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AreaPolicy {
    pub reasoning_effort: Effort,
    pub permission_mode: Permission,
    pub auto_compact: bool,
    #[serde(default)]
    pub subagents: bool,
}

/// Single-field writes cannot reset another control, copy model IDs or change another area's defaults.
#[derive(Clone, Copy, Deserialize)]
#[serde(
    tag = "field",
    content = "value",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub enum PolicyChange {
    ReasoningEffort(Effort),
    PermissionMode(Permission),
    AutoCompact(bool),
    Subagents(bool),
}

impl AreaPreferences {
    /// Decode legacy optional strings strictly. Refuse unknown values instead of silently escalating access.
    pub fn policy(&self) -> Result<AreaPolicy> {
        let parse = |value: &str| serde_json::Value::String(value.to_owned());
        Ok(AreaPolicy {
            reasoning_effort: serde_json::from_value(parse(
                self.reasoning_effort.as_deref().unwrap_or("auto"),
            ))
            .map_err(|_| Error::InvalidData)?,
            permission_mode: serde_json::from_value(parse(
                self.permission_mode.as_deref().unwrap_or("acceptEdits"),
            ))
            .map_err(|_| Error::InvalidData)?,
            auto_compact: self.auto_compact.unwrap_or(false),
            subagents: self.subagents,
        })
    }
}

/// Use the exact serialized enum names in existing string fields without accepting free-form values.
pub(super) fn stored(value: impl Serialize) -> Result<String> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => Ok(name),
        _ => Err(Error::InvalidData),
    }
}

impl Store {
    /// Read one consistent project/catalog pair for dispatch. The callback never performs network I/O.
    pub(crate) fn request_settings<T>(
        &self,
        id: Uuid,
        area: Area,
        resolve: impl FnOnce(&AreaPreferences, &super::Catalog) -> Result<T>,
    ) -> Result<T> {
        let _writer = lock(&self.projects)?;
        let project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        let prefs = match area {
            Area::Main => &project.main,
            Area::Parallel => &project.parallel,
        };
        resolve(prefs, &self.catalog()?)
    }

    /// The smallest context among the models that ordinary messages of a project use now.
    pub(crate) fn normal_context(&self, id: Uuid) -> Result<u32> {
        let mut smallest = u32::MAX;
        for area in [Area::Main, Area::Parallel] {
            let context = self.request_settings(id, area, |prefs, catalog| {
                let selected = prefs.normal_model_id.or(catalog.default_model_id);
                Ok(catalog
                    .models
                    .iter()
                    .find(|m| Some(m.id) == selected)
                    .map(|m| m.settings.context_length)
                    .unwrap_or_else(|| super::ModelSettings::default().context_length))
            })?;
            smallest = smallest.min(context);
        }
        Ok(smallest)
    }

    /// Merge a single policy field under the project writer. The caller updates recovery only after commit.
    pub fn change_policy(
        &self,
        id: Uuid,
        area: Area,
        change: PolicyChange,
    ) -> Result<AreaPreferences> {
        let _writer = lock(&self.projects)?;
        let mut project = self.project(id)?;
        if project.state != ProjectState::Open || project.removed || project.closing.is_some() {
            return Err(Error::InvalidReference);
        }
        let preferences = match area {
            Area::Main => &mut project.main,
            Area::Parallel => &mut project.parallel,
        };
        match change {
            PolicyChange::ReasoningEffort(value) => {
                preferences.reasoning_effort = Some(stored(value)?)
            }
            PolicyChange::PermissionMode(value) => {
                preferences.permission_mode = Some(stored(value)?)
            }
            PolicyChange::AutoCompact(value) => preferences.auto_compact = Some(value),
            PolicyChange::Subagents(value) => preferences.subagents = value,
        }
        preferences.policy()?;
        let saved = preferences.clone();
        self.commit_area(&project, |global| match change {
            PolicyChange::ReasoningEffort(_) => {
                global.reasoning_effort.clone_from(&saved.reasoning_effort)
            }
            PolicyChange::PermissionMode(_) => {
                global.permission_mode.clone_from(&saved.permission_mode)
            }
            PolicyChange::AutoCompact(_) => global.auto_compact = saved.auto_compact,
            // A tool grant belongs only to this area, never to the next project.
            PolicyChange::Subagents(_) => {}
        })?;
        Ok(saved)
    }
}
