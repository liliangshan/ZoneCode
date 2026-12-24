//! `.LLSOAI/zonecode-mcp/` in one open project. The VS Code extension shares `.LLSOAI`, so
//! nothing outside this directory is touched. Every access goes through pinned handles.
use super::{Folder, Issue, Result, Store, platform};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

const BASE: [&str; 2] = [".LLSOAI", "zonecode-mcp"];

pub(crate) struct Space {
    root: PathBuf,
}

impl Space {
    fn folder(&self, child: Option<&str>) -> Result<Folder> {
        let mut parts = BASE.to_vec();
        parts.extend(child);
        Folder::open(&self.root, &parts)
    }

    /// False only for a confirmed absence. A link or a file in its place is an error.
    fn has(&self, child: Option<&str>) -> Result<bool> {
        let mut path = self.root.clone();
        for name in BASE.into_iter().chain(child) {
            path.push(name);
            if !super::super::exists(&path, true).map_err(|_| Issue::Unavailable)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn ensure(&self, child: Option<&str>) -> Result<Folder> {
        let mut parts = Vec::new();
        for name in BASE.into_iter().chain(child) {
            Folder::open(&self.root, &parts)?.ensure_child(name)?;
            parts.push(name);
        }
        Folder::open(&self.root, &parts)
    }

    pub(crate) fn read(
        &self,
        child: Option<&str>,
        name: &str,
        limit: usize,
    ) -> Result<Option<Vec<u8>>> {
        if !self.has(child)? {
            return Ok(None);
        }
        let Some(file) = self.folder(child)?.file(name)? else {
            return Ok(None);
        };
        let stamp = platform::stamp(&file)?;
        if stamp.size > limit as u64 {
            return Err(Issue::Limit);
        }
        let mut data = Vec::new();
        (&file).take(limit as u64 + 1).read_to_end(&mut data)?;
        if stamp != platform::stamp(&file)? || data.len() as u64 != stamp.size {
            return Err(Issue::Conflict);
        }
        Ok(Some(data))
    }

    /// Complete, flushed and private before it gets its name. An error leaves the old file.
    pub(crate) fn write(&self, child: Option<&str>, name: &str, data: &[u8]) -> Result<()> {
        let dir = self.ensure(child)?;
        // Never replace something that is not a plain file of ours.
        dir.file(name)?;
        let stage = format!(".zonecode-mcp-{}", Uuid::new_v4());
        let mut file = dir.create(&stage)?;
        let written = file.write_all(data).and_then(|()| file.sync_all());
        drop(file);
        if written.is_err() || dir.replace(&stage, name).is_err() {
            let _ = dir.discard(&stage);
            return Err(Issue::Unavailable);
        }
        dir.sync()
    }

    /// The directory must never be committed, whatever the project's own rules are.
    pub(crate) fn ignore(&self) -> Result<()> {
        const RULE: &[u8] = b"*\n";
        if self
            .read(None, ".gitignore", 4096)
            .ok()
            .flatten()
            .as_deref()
            == Some(RULE)
        {
            return Ok(());
        }
        self.write(None, ".gitignore", RULE)
    }

    /// Created here so that a service never writes through a link left in the project.
    pub(crate) fn logs(&self, label: &str) -> Result<PathBuf> {
        let logs = self.ensure(Some("logs"))?;
        logs.ensure_child(label)?;
        Folder::open(&self.root, &[BASE[0], BASE[1], "logs", label])?;
        Ok(self.log_path(label))
    }

    fn log_path(&self, label: &str) -> PathBuf {
        self.root
            .join(BASE[0])
            .join(BASE[1])
            .join("logs")
            .join(label)
    }

    /// Only the directory of this one service, and never the target of a link.
    pub(crate) fn clear_logs(&self, label: &str) -> Result<()> {
        if !self.has(Some("logs"))? {
            return Ok(());
        }
        let path = self.log_path(label);
        if !super::super::exists(&path, true).map_err(|_| Issue::Unavailable)? {
            return Ok(());
        }
        drop(Folder::open(
            &self.root,
            &[BASE[0], BASE[1], "logs", label],
        )?);
        std::fs::remove_dir_all(path)?;
        Ok(())
    }

    pub(crate) fn rename(&self, from: &str, to: &str) -> Result<()> {
        let dir = self.folder(None)?;
        dir.replace(from, to)?;
        dir.sync()
    }

    pub(crate) fn remove(&self, child: Option<&str>, name: &str) -> Result<()> {
        if !self.has(child)? {
            return Ok(());
        }
        let dir = self.folder(child)?;
        if dir.file(name)?.is_some() {
            dir.discard(name)?;
            dir.sync()?;
        }
        Ok(())
    }
}

/// The project import command has no general-purpose path argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Source {
    #[serde(rename = ".vscode/mcp.json")]
    VsCode,
    #[serde(rename = ".cursor/mcp.json")]
    Cursor,
    #[serde(rename = ".mcp.json")]
    Root,
}

impl Store {
    /// Read a single bounded, ordinary file. Never record its passwords in the file inspector journal.
    pub(crate) fn project_mcp_config(
        &self,
        project: Uuid,
        source: Source,
    ) -> Result<Option<String>> {
        self.inspect(project, |root| {
            let (parts, name): (&[&str], &str) = match source {
                Source::VsCode => (&[".vscode"], "mcp.json"),
                Source::Cursor => (&[".cursor"], "mcp.json"),
                Source::Root => (&[], ".mcp.json"),
            };
            if let Some(folder) = parts.first()
                && !super::super::exists(&root.join(folder), true)
                    .map_err(|_| Issue::Unavailable)?
            {
                return Ok(None);
            }
            let folder = Folder::open(root, parts)?;
            Ok(folder.snapshot(name)?.map(|snapshot| snapshot.text))
        })
    }

    /// Keeps the project open and serialises every reader and writer in this app.
    pub(crate) fn mcp_space<T>(
        &self,
        project: Uuid,
        action: impl FnOnce(&Space) -> T,
    ) -> Result<T> {
        self.inspect(project, |root: &Path| {
            // Also rejects a project root that has become a link.
            Folder::open(root, &[])?;
            Ok(action(&Space {
                root: root.to_owned(),
            }))
        })
    }
}
