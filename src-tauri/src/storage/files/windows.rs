//! Windows project access: pin every directory against rename and never traverse a reparse point.
use super::{Entry, Issue, Result, Stamp, private::named, valid};
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
};

/// No FILE_SHARE_DELETE: ancestors cannot be replaced while a child operation uses its full path.
pub(super) struct Folder {
    path: PathBuf,
    pins: Vec<File>,
}

/// Use the open handle, not another metadata lookup, for the volume/file identity and link count.
fn info(file: &File) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut raw = std::mem::MaybeUninit::uninit();
    // SAFETY: the file stays open for this call and the result is read only on successful initialization.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), raw.as_mut_ptr()) } == 0 {
        return Err(Issue::Unavailable);
    }
    // SAFETY: GetFileInformationByHandle initialized every field on the successful branch.
    let value = unsafe { raw.assume_init() };
    if value.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(Issue::Unavailable);
    }
    Ok(value)
}

/// Reject identities not supplied by the filesystem rather than guessing from timestamps.
fn identity(file: &File) -> Result<(u64, u64)> {
    let value = info(file)?;
    let index = (u64::from(value.nFileIndexHigh) << 32) | u64::from(value.nFileIndexLow);
    if index == 0 {
        return Err(Issue::Unavailable);
    }
    Ok((u64::from(value.dwVolumeSerialNumber), index))
}

/// Read a regular single-link file only. Read-only files remain read-only in the inspector.
pub(super) fn stamp(file: &File) -> Result<Stamp> {
    let m = file.metadata()?;
    if !m.is_file() || info(file)?.nNumberOfLinks != 1 {
        return Err(Issue::Unavailable);
    }
    Ok(Stamp {
        identity: identity(file)?,
        size: m.len(),
        modified: m.modified()?,
        mode: m.file_attributes(),
    })
}

impl Folder {
    pub fn ensure_child(&self, name: &str) -> Result<()> {
        match fs::create_dir(self.path.join(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    /// Check the root and each relative component separately; deny junctions and symlink directories.
    pub fn open(root: &Path, parts: &[&str]) -> Result<Self> {
        let mut pins = vec![];
        let mut path = root.to_owned();
        for name in std::iter::once("").chain(parts.iter().copied()) {
            if !name.is_empty() {
                path.push(name);
            }
            let pin = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path)?;
            if !pin.metadata()?.is_dir() || info(&pin).is_err() || path.canonicalize()? != path {
                return Err(Issue::Unavailable);
            }
            pins.push(pin);
        }
        Ok(Self { path, pins })
    }
    /// Compare the pinned directory, not the path's spelling.
    pub fn identity(&self) -> Result<(u64, u64)> {
        identity(self.pins.last().ok_or(Issue::Unavailable)?)
    }
    /// List one level, excluding junctions and unknown file types.
    pub fn entries(&self) -> Result<Vec<Entry>> {
        let mut rows = vec![];
        for item in fs::read_dir(&self.path)? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if !valid(&name) && !named(&name) {
                continue;
            }
            let meta = item.metadata()?;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || !(meta.is_file() || meta.is_dir())
            {
                continue;
            }
            rows.push(Entry {
                name,
                directory: meta.is_dir(),
            });
            if rows.len() > super::MAX_ENTRIES {
                return Err(Issue::Limit);
            }
        }
        Ok(rows)
    }
    /// Deny concurrent writes and replacement while capturing a version, including the last component.
    pub fn file(&self, name: &str) -> Result<Option<File>> {
        match OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(self.path.join(name))
        {
            Ok(file) => {
                stamp(&file)?;
                Ok(Some(file))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    /// Stage privately under a new sibling name; existing files can never be truncated here.
    pub fn create(&self, name: &str) -> Result<File> {
        Ok(OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(self.path.join(name))?)
    }
    /// Preserve the original read-only flag when republishing a captured text file.
    pub fn permissions(file: &File, mode: u32) -> Result<()> {
        let mut permissions = file.metadata()?.permissions();
        if mode & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY != 0 {
            permissions.set_readonly(true);
            file.set_permissions(permissions)?;
        }
        Ok(())
    }
    /// MoveFileEx without REPLACE_EXISTING is the Windows no-clobber primitive.
    pub fn move_new(&self, from: &str, to: &str) -> Result<()> {
        super::super::atomic::move_through(&self.path.join(from), &self.path.join(to), false)
            .map_err(|_| Issue::Conflict)
    }
    /// Publish over an application-owned file. A link under that name is replaced, not followed.
    pub fn replace(&self, from: &str, to: &str) -> Result<()> {
        super::super::atomic::move_through(&self.path.join(from), &self.path.join(to), true)
            .map_err(|_| Issue::Unavailable)
    }
    /// Only a private staging or displaced name can be discarded.
    pub fn discard(&self, name: &str) -> Result<()> {
        fs::remove_file(self.path.join(name)).map_err(|_| Issue::Recovery)
    }
    /// Fails while anything is left in the folder.
    pub fn remove_child(&self, name: &str) -> Result<()> {
        fs::remove_dir(self.path.join(name)).map_err(|_| Issue::Unavailable)
    }
    /// The individual moves already requested write-through.
    pub fn sync(&self) -> Result<()> {
        Ok(())
    }
}
