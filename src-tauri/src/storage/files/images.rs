//! Project images use pinned directories, no overwrite, no arbitrary webview paths.
use super::{Folder, Issue, Result, Store, parent, platform};
use std::{
    io::{Read, Write},
    path::Path,
};
use uuid::Uuid;

fn bytes(dir: &Folder, name: &str, limit: usize) -> Result<Vec<u8>> {
    let file = dir.file(name)?.ok_or(Issue::Unavailable)?;
    let stamp = platform::stamp(&file)?;
    if stamp.size > limit as u64 {
        return Err(Issue::Limit);
    }
    let mut result = Vec::new();
    (&file).take(limit as u64 + 1).read_to_end(&mut result)?;
    if stamp != platform::stamp(&file)? || result.len() as u64 != stamp.size {
        return Err(Issue::Conflict);
    }
    Ok(result)
}
fn create(dir: &Folder, name: &str, data: &[u8]) -> Result<()> {
    let stage = format!(".zonecode-image-{}", Uuid::new_v4());
    let mut file = dir.create(&stage)?;
    let result = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    if result.is_err() || dir.move_new(&stage, name).is_err() {
        let _ = dir.discard(&stage);
        return Err(Issue::Unavailable);
    }
    dir.sync()
}

/// Both handles remain bound to the accepted destination across navigation or a tool refresh.
pub(crate) struct Output {
    tasks: Folder,
    images: Folder,
}
impl Output {
    fn open(root: &Path, scope: &str, init: bool) -> Result<Self> {
        let mut parts = vec![];
        for child in [".LLSOAI", "openapi-image-generation"] {
            if init {
                Folder::open(root, &parts)?.ensure_child(child)?;
            }
            parts.push(child);
        }
        if init {
            let base = Folder::open(root, &parts)?;
            base.ensure_child("images")?;
            base.ensure_child("tasks")?;
        }
        parts.push("images");
        let images = Folder::open(root, &parts)?;
        parts.pop();
        parts.push("tasks");
        if init {
            Folder::open(root, &parts)?.ensure_child(scope)?;
        }
        parts.push(scope);
        Ok(Self {
            tasks: Folder::open(root, &parts)?,
            images,
        })
    }
    pub(crate) fn list(&self) -> Result<Vec<String>> {
        Ok(self
            .tasks
            .entries()?
            .into_iter()
            .filter(|e| !e.directory && e.name.ends_with(".json"))
            .map(|e| e.name)
            .collect())
    }
    pub(crate) fn task(&self, name: &str) -> Result<Vec<u8>> {
        bytes(&self.tasks, name, 65536)
    }
    pub(crate) fn record(&self, id: Uuid, done: bool, data: &[u8]) -> Result<()> {
        create(
            &self.tasks,
            &format!("{id}.{}.json", if done { "result" } else { "start" }),
            data,
        )
    }
    pub(crate) fn publish(&self, id: Uuid, ext: &str, data: &[u8]) -> Result<()> {
        create(&self.images, &format!("{id}.{ext}"), data)
    }
    pub(crate) fn read_image(&self, id: Uuid, ext: &str) -> Result<Vec<u8>> {
        bytes(&self.images, &format!("{id}.{ext}"), 20 * 1024 * 1024)
    }
}
impl Store {
    pub(crate) fn image_output(
        &self,
        project: Uuid,
        scope: &str,
        init: bool,
    ) -> Result<Option<Output>> {
        self.inspect(project, |root| {
            if !init {
                let mut path = root.to_owned();
                for name in [".LLSOAI", "openapi-image-generation", "tasks", scope] {
                    path.push(name);
                    if !super::super::exists(&path, true).map_err(|_| Issue::Unavailable)? {
                        return Ok(None);
                    }
                }
            }
            Output::open(root, scope, init).map(Some)
        })
    }
    pub(crate) fn image_source(&self, project: Uuid, path: &str) -> Result<Vec<u8>> {
        self.inspect(project, |root| {
            let local = Path::new(path);
            let relative = if local.is_absolute() {
                local.strip_prefix(root).map_err(|_| Issue::Unavailable)?
            } else {
                local
            };
            let path = relative.to_str().ok_or(Issue::Unavailable)?;
            #[cfg(windows)]
            let normalized = path.replace('\\', "/");
            #[cfg(windows)]
            let path = normalized.as_str();
            let (dir, name) = parent(root, path)?;
            bytes(&dir, name, 20 * 1024 * 1024)
        })
    }
}
