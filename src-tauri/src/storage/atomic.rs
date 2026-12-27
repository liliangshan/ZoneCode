//! Same-directory publication. The calling store owns the lock from the initial read through commit.
use super::{Error, Result, exists};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};
use tempfile::{NamedTempFile, TempPath};

/// Sync a directory entry on Unix. Windows requests write-through as part of each move instead.
pub(super) fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(test)]
    if super::tests::fault(dir, super::tests::Fault::Directory) {
        return Err(Error::Io);
    }
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Resolve only a direct, existing parent in the store's already validated directory tree.
fn parent(path: &Path) -> Result<&Path> {
    let dir = path.parent().ok_or(Error::UnsafePath)?;
    if !exists(dir, true)? {
        return Err(Error::UnsafePath);
    }
    Ok(dir)
}

/// A flushed file that has not changed the live name yet. Dropping it cancels publication.
pub(super) struct Staged<'a> {
    path: &'a Path,
    temp: TempPath,
}

/// Finish writing and flushing a temporary file before any rename, including for recovery copies.
pub(super) fn stage(path: &Path, fill: impl FnOnce(&mut File) -> Result<()>) -> Result<Staged<'_>> {
    let mut temp = NamedTempFile::new_in(parent(path)?)?;
    fill(temp.as_file_mut())?;
    // Delayed allocation can report ENOSPC at the flush even after all writes succeeded.
    #[cfg(test)]
    if super::tests::fault(path, super::tests::Fault::Full) {
        return Err(io::Error::from(io::ErrorKind::StorageFull).into());
    }
    temp.as_file().sync_all()?;
    Ok(Staged {
        path,
        temp: temp.into_temp_path(),
    })
}

/// Serialize a whole JSON snapshot without touching its destination; callers may stage a pair first.
pub(super) fn json<'a>(path: &'a Path, value: &impl Serialize) -> Result<Staged<'a>> {
    stage(path, |file| {
        serde_json::to_writer_pretty(&mut *file, value).map_err(|error| {
            if error.is_io() {
                Error::from(io::Error::from(error))
            } else {
                Error::InvalidData
            }
        })?;
        file.write_all(b"\n")?;
        Ok(())
    })
}

/// Replace a snapshot only after the caller has read and validated its schema and revision under lock.
pub(super) fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    json(path, value)?.replace()
}

impl Staged<'_> {
    /// Publish a new unique file. Initialization and recovery must never overwrite another file.
    pub(super) fn create(self) -> Result<()> {
        self.publish(false)
    }

    /// Replace only the existing ordinary file read by the owner; do not recreate missing data.
    pub(super) fn replace(self) -> Result<()> {
        self.publish(true)
    }

    /// Commit the name in one filesystem operation, then distinguish late sync failure from rejection.
    fn publish(self, replace: bool) -> Result<()> {
        if exists(self.path, false)? != replace {
            return Err(Error::InvalidData);
        }
        #[cfg(test)]
        if super::tests::fault(self.path, super::tests::Fault::Replace) {
            // Make the real platform move fail without changing the old destination or its permissions.
            fs::remove_file(&self.temp)?;
        }
        #[cfg(not(windows))]
        if replace {
            self.temp
                .persist(self.path)
                .map_err(|e| Error::from(e.error))?;
        } else {
            self.temp
                .persist_noclobber(self.path)
                .map_err(|e| Error::from(e.error))?;
        }
        #[cfg(windows)]
        {
            // keep clears FILE_ATTRIBUTE_TEMPORARY before handing the closed file to MoveFileExW.
            let source = self.temp.keep().map_err(|e| Error::from(e.error))?;
            if let Err(error) = move_through(&source, self.path, replace) {
                let _ = fs::remove_file(source);
                return Err(error);
            }
        }
        finish(self.path)
    }
}

/// The destination is already visible. An unsuccessful barrier must not be reported as a pre-move error.
fn finish(path: &Path) -> Result<()> {
    #[cfg(test)]
    if super::tests::fault(path, super::tests::Fault::Directory) {
        return Err(Error::DurabilityUncertain);
    }
    parent(path)
        .and_then(sync_dir)
        .map_err(|_| Error::DurabilityUncertain)
}

/// Retire or reinstate a private file without ever replacing a competing destination.
pub(super) fn move_new(source: &Path, path: &Path) -> Result<()> {
    let dir = parent(source)?;
    if dir != parent(path)? || !exists(source, false)? || exists(path, false)? {
        return Err(Error::UnsafePath);
    }
    #[cfg(test)]
    if super::tests::fault(path, super::tests::Fault::Replace) {
        return Err(Error::Io);
    }
    #[cfg(unix)]
    {
        use rustix::fs::{Mode, OFlags, RenameFlags, open, renameat_with};
        let dir = open(
            dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(io::Error::from)?;
        renameat_with(
            &dir,
            source.file_name().ok_or(Error::UnsafePath)?,
            &dir,
            path.file_name().ok_or(Error::UnsafePath)?,
            RenameFlags::NOREPLACE,
        )
        .map_err(io::Error::from)?;
    }
    #[cfg(windows)]
    move_through(source, path, false)?;
    finish(path)
}

/// Reinstall an already flushed, validated catalog half without allocating another file on a full disk.
pub(super) fn restore(saved: &Path, path: &Path) -> Result<()> {
    if parent(saved)? != parent(path)? || !exists(saved, false)? || !exists(path, false)? {
        return Err(Error::UnsafePath);
    }
    #[cfg(not(windows))]
    fs::rename(saved, path)?;
    #[cfg(windows)]
    move_through(saved, path, true)?;
    finish(path)
}

/// Rename within one Windows directory without a copy/delete fallback or a separate volume flush.
#[cfg(windows)]
pub(super) fn move_through(source: &Path, path: &Path, replace: bool) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let source: Vec<u16> = source.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut flags = MOVEFILE_WRITE_THROUGH;
    if replace {
        flags |= MOVEFILE_REPLACE_EXISTING;
    }
    // SAFETY: both NUL-terminated native paths remain live until the synchronous call returns.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), flags) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
