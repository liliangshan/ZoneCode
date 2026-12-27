//! A model selection and its context changes have one commit point: the catalog revision.
use super::*;
use crate::storage::{AreaPreferences, Project, digest};
use std::io::Write;

const JOURNAL: &str = ".context-transaction";

/// A failed rollback must not let another writer consume a mixed configuration.
pub(in crate::storage) fn ready(dir: &Path) -> Result<()> {
    if exists(&dir.join(JOURNAL), false)? {
        return Err(Error::DurabilityUncertain);
    }
    Ok(())
}

/// Only fixed targets and their digests are recorded. Prior files stay beside
/// their destinations so rollback needs no new space on a full volume.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Intent {
    schema_version: u32,
    before: Uuid,
    after: Uuid,
    files: Vec<Change>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    project: Option<Uuid>,
    prior: Option<String>,
    next: String,
}

fn saved(path: &Path, revision: Uuid) -> PathBuf {
    path.with_file_name(format!(".context-{revision}.bak"))
}

fn current(path: &Path) -> Result<Option<Vec<u8>>> {
    if exists(path, false)? {
        Ok(Some(fs::read(path)?))
    } else {
        Ok(None)
    }
}

pub(in crate::storage) fn recover(root: &Path) -> Result<()> {
    let dir = root.join("models");
    let path = dir.join(JOURNAL);
    if !exists(&path, false)? {
        return Ok(());
    }
    let intent: Intent = read(&path)?;
    let (revision, _) = load_pair(&dir)?;
    if ![intent.before, intent.after].contains(&revision)
        || intent.before == intent.after
        || intent.files.len() > 2
    {
        return Err(Error::InvalidData);
    }
    let mut clean = Vec::new();
    for file in &intent.files {
        let target = match file.project {
            Some(id) => root.join("projects").join(format!("{id}.json")),
            None => dir.join("workspace.json"),
        };
        let backup = saved(&target, intent.after);
        let actual = current(&target)?.as_deref().map(digest);
        if revision == intent.after {
            if actual.as_ref() != Some(&file.next) {
                return Err(Error::StaleRevision);
            }
        } else if actual != file.prior {
            if actual.as_ref() != Some(&file.next) {
                return Err(Error::StaleRevision);
            }
            if let Some(expected) = &file.prior {
                if current(&backup)?.as_deref().map(digest).as_ref() != Some(expected) {
                    return Err(Error::InvalidData);
                }
                atomic::restore(&backup, &target)?;
            } else {
                fs::remove_file(&target)?;
            }
        }
        atomic::sync_dir(target.parent().unwrap())?;
        clean.push(backup);
    }
    atomic::sync_dir(&dir)?;
    fs::remove_file(path)?;
    atomic::sync_dir(&dir)?;
    for backup in clean {
        let _ = fs::remove_file(backup);
    }
    Ok(())
}

fn bytes(record: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|_| Error::InvalidData)?;
    bytes.push(b'\n');
    Ok(bytes)
}

impl Store {
    /// Callers hold both writers. A failure before the models rename restores
    /// project and template; a visible matching revision commits the new set.
    pub(super) fn publish_context(
        &self,
        before: Uuid,
        data: Catalog,
        project: Option<&Project>,
        template: Option<AreaPreferences>,
    ) -> Result<()> {
        data.validate()?;
        let dir = self.dir("models")?;
        let mut targets = vec![];
        if let Some(row) = project {
            targets.push((
                Some(row.project_id),
                self.dir("projects")?
                    .join(format!("{}.json", row.project_id)),
                bytes(row)?,
            ));
        }
        if let Some(preferences) = template {
            targets.push((
                None,
                dir.join("workspace.json"),
                bytes(&defaults::Template {
                    schema_version: SCHEMA,
                    preferences,
                })?,
            ));
        }
        if targets.is_empty() {
            return publish(&dir, data);
        }
        ready(&dir)?;
        let after = Uuid::new_v4();
        let mut intent = Intent {
            schema_version: SCHEMA,
            before,
            after,
            files: vec![],
        };
        let mut staged = vec![];
        let journal = dir.join(JOURNAL);
        let mut backups = vec![];
        let result = (|| {
            for (id, path, body) in &targets {
                let prior = current(path)?;
                if prior.as_ref() == Some(body) {
                    continue;
                }
                let stage = atomic::stage(path, |file| Ok(file.write_all(body)?))?;
                if let Some(original) = &prior {
                    let backup = saved(path, after);
                    atomic::stage(&backup, |file| Ok(file.write_all(original)?))?.create()?;
                    backups.push(backup);
                }
                staged.push((stage, prior.is_some()));
                intent.files.push(Change {
                    project: *id,
                    prior: prior.as_deref().map(digest),
                    next: digest(body),
                });
            }
            atomic::json(&journal, &intent)?.create()?;
            for (stage, replace) in staged {
                if replace {
                    stage.replace()?
                } else {
                    stage.create()?
                }
            }
            publish_at(&dir, data, after)
        })();
        if exists(&journal, false)? {
            recover(&self.root).map_err(|_| Error::DurabilityUncertain)?;
            // The recovery barrier may have confirmed a late models rename. Report
            // the same outcome to the live picker and lifecycle owner as on restart.
            if result == Err(Error::DurabilityUncertain) && load_pair(&dir)?.0 == after {
                return Ok(());
            }
        } else {
            for path in backups {
                let _ = fs::remove_file(path);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_interrupted_switch_recovers_by_catalog_commit_point() {
        for committed in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("data");
            let store = Store::open(&root).unwrap();
            let site = tmp.path().join("project");
            fs::create_dir(&site).unwrap();
            let mut project = store.register(&site).unwrap();
            let path = root
                .join("projects")
                .join(format!("{}.json", project.project_id));
            let dir = root.join("models");
            let (before, mut catalog) = load(&dir).unwrap();
            let after = Uuid::new_v4();
            let prior = fs::read(&path).unwrap();
            let backup = saved(&path, after);
            fs::write(&backup, &prior).unwrap();
            project.pinned = true;
            let next = bytes(&project).unwrap();
            let intent = Intent {
                schema_version: SCHEMA,
                before,
                after,
                files: vec![Change {
                    project: Some(project.project_id),
                    prior: Some(digest(&prior)),
                    next: digest(&next),
                }],
            };
            atomic::json(&dir.join(JOURNAL), &intent)
                .unwrap()
                .create()
                .unwrap();
            atomic::write(&path, &project).unwrap();
            if committed {
                catalog.default_compaction_context_length = Some(2_000_000);
                publish_at(&dir, catalog, after).unwrap();
            }
            assert!(matches!(store.catalog(), Err(Error::DurabilityUncertain)));
            drop(store);
            let store = Store::open(&root).unwrap();
            assert_eq!(store.list_projects().unwrap()[0].pinned, committed);
            assert_eq!(
                store
                    .catalog_view()
                    .unwrap()
                    .default_compaction_context_length,
                if committed { 2_000_000 } else { 1_000_000 }
            );
            assert!(!dir.join(JOURNAL).exists() && !backup.exists());
        }
    }
}
