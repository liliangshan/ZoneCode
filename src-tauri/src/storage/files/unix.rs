//! Descriptor-relative project reads. Only one checked directory component crosses an OS call.
use super::{Entry, Issue, Result, Stamp, private::named, valid};
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags, RenameFlags};
use std::{
    fs::File,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

/// A pinned parent, not a previously validated string that may now traverse a different link.
pub(super) struct Folder(File);

impl Folder {
    /// Use only fixed application directory components, relative to a pinned parent.
    pub fn ensure_child(&self, name: &str) -> Result<()> {
        match fs::mkdirat(&self.0, name, Mode::RWXU) {
            Ok(_) => self.sync(),
            Err(rustix::io::Errno::EXIST) => Ok(()),
            _ => Err(Issue::Unavailable),
        }
    }
    /// Walk using directory handles. On macOS the kernel also rejects links anywhere in the registered root.
    pub fn open(root: &Path, parts: &[&str]) -> Result<Self> {
        // Darwin rejects O_NOFOLLOW combined with O_NOFOLLOW_ANY (EINVAL).
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        #[cfg(target_os = "macos")]
        let flags = flags | OFlags::NOFOLLOW_ANY;
        #[cfg(not(target_os = "macos"))]
        let flags = flags | OFlags::NOFOLLOW;
        let mut dir = fs::open(root, flags, Mode::empty()).map_err(|_| Issue::Unavailable)?;
        for name in parts {
            dir = fs::openat(&dir, *name, flags, Mode::empty()).map_err(|_| Issue::Unavailable)?;
        }
        Ok(Self(dir.into()))
    }

    /// Preserve the directory's identity across the approval, the result and the undo request.
    pub fn identity(&self) -> Result<(u64, u64)> {
        let meta = self.0.metadata()?;
        Ok((meta.dev(), meta.ino()))
    }

    /// Enumerate direct entries without following symlinks, devices, FIFOs, or hard-linked files.
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let mut rows = Vec::new();
        for entry in Dir::read_from(&self.0).map_err(|_| Issue::Unavailable)? {
            let entry = entry.map_err(|_| Issue::Unavailable)?;
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if !valid(name) && !named(name) {
                continue;
            }
            let Ok(stat) = fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) else {
                continue;
            };
            let directory = match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => true,
                FileType::RegularFile if stat.st_nlink == 1 => false,
                _ => continue,
            };
            rows.push(Entry {
                name: name.into(),
                directory,
            });
            if rows.len() > super::MAX_ENTRIES {
                return Err(Issue::Limit);
            }
        }
        Ok(rows)
    }

    /// Missing is distinct from an unreadable, linked, non-regular or changing entry.
    pub fn file(&self, name: &str) -> Result<Option<File>> {
        let stat = match fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(_) => return Err(Issue::Unavailable),
            Ok(stat) => stat,
        };
        if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_nlink != 1 {
            return Err(Issue::Unavailable);
        }
        let file = fs::openat(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| Issue::Unavailable)?;
        let value = File::from(file);
        if stamp(&value)?.identity != (stat.st_dev as u64, stat.st_ino) {
            return Err(Issue::Conflict);
        }
        Ok(Some(value))
    }

    /// Create only a fresh private sibling, never truncate an existing entry or follow a link.
    pub fn create(&self, name: &str) -> Result<File> {
        fs::openat(
            &self.0,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::RUSR | Mode::WUSR,
        )
        .map(Into::into)
        .map_err(|_| Issue::Unavailable)
    }

    /// Keep executable and read-only bits when restoring a text version. Do not create privileged files.
    pub fn permissions(file: &File, mode: u32) -> Result<()> {
        file.set_permissions(std::fs::Permissions::from_mode(mode & 0o777))?;
        Ok(())
    }

    /// Neither publication nor rollback may replace a name created after validation.
    pub fn move_new(&self, from: &str, to: &str) -> Result<()> {
        fs::renameat_with(&self.0, from, &self.0, to, RenameFlags::NOREPLACE)
            .map_err(|_| Issue::Conflict)
    }

    /// Publish over an application-owned file. A link under that name is replaced, not followed.
    pub fn replace(&self, from: &str, to: &str) -> Result<()> {
        fs::renameat(&self.0, from, &self.0, to).map_err(|_| Issue::Unavailable)
    }

    /// Remove only a private, unpredictable transaction name, never the public target path.
    pub fn discard(&self, name: &str) -> Result<()> {
        fs::unlinkat(&self.0, name, AtFlags::empty()).map_err(|_| Issue::Recovery)
    }

    /// Fails while anything is left in the folder.
    pub fn remove_child(&self, name: &str) -> Result<()> {
        fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR).map_err(|_| Issue::Unavailable)
    }

    /// Sync the directory only after publication has completed.
    pub fn sync(&self) -> Result<()> {
        self.0.sync_all().map_err(|_| Issue::Recovery)
    }
}

/// Check descriptor metadata again after reading; modification time alone is never proof of equal content.
pub(super) fn stamp(file: &File) -> Result<Stamp> {
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.mode() & 0o7000 != 0 {
        return Err(Issue::Unavailable);
    }
    Ok(Stamp {
        identity: (m.dev(), m.ino()),
        size: m.len(),
        modified: m.modified()?,
        mode: m.mode() & 0o777,
    })
}
