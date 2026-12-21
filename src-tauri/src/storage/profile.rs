//! The current user's .zonecode is the only desktop profile. Do not search other roots.
use super::{Error, Result, Store};
use std::path::Path;

impl Store {
    /// Tauri resolves the Windows Profile known folder or the macOS/Linux home directory.
    /// A missing profile always starts empty, even if an older installation is present.
    pub fn open_profile(home: &Path) -> Result<Self> {
        if !home.is_absolute() || !home.is_dir() {
            return Err(Error::UnsafePath);
        }
        Self::open(&home.canonicalize()?.join(".zonecode"))
    }
}
