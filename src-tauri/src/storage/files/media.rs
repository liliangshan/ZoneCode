//! Pictures, videos and PDF files, shown but never edited. They are read in parts straight from the
//! project, so no size limit applies, and they stay out of the change journal.
use super::{Folder, Issue, Result, Stamp, Store, archive, platform, visible};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::UNIX_EPOCH,
};
use uuid::Uuid;

/// One answer to a player that asks for a range. It asks again for the rest.
const PART: u64 = 4 * 1024 * 1024;

/// What the page asked for, as in an HTTP `Range` header. The end is inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    All,
    From(u64, Option<u64>),
    Last(u64),
}

#[derive(Debug)]
pub struct Part {
    pub mime: &'static str,
    pub start: u64,
    pub size: u64,
    pub bytes: Vec<u8>,
}

/// The name decides the type. Nothing that could run in the app's own page is listed.
fn mime(path: &str) -> Result<&'static str> {
    let extension = path.rsplit_once('.').ok_or(Issue::Unavailable)?.1;
    Ok(match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "pdf" => "application/pdf",
        _ => return Err(Issue::Unavailable),
    })
}

fn open(root: &Path, path: &str) -> Result<(File, Stamp)> {
    let mut folder = visible(path)?;
    if archive::holds(&folder) {
        return Err(Issue::Unavailable);
    }
    let name = folder.pop().ok_or(Issue::Unavailable)?;
    let file = Folder::open(root, &folder)?
        .file(name)?
        .ok_or(Issue::Unavailable)?;
    let stamp = platform::stamp(&file)?;
    Ok((file, stamp))
}

impl Store {
    /// Changes whenever the file does, so a video keeps playing while the rest of the panel refreshes.
    pub fn media_version(&self, id: Uuid, path: &str) -> Result<String> {
        mime(path)?;
        let (_, stamp) = self.inspect(id, |root| open(root, path))?;
        let modified = stamp.modified.duration_since(UNIX_EPOCH);
        let modified = modified.map_or(0, |time| time.as_nanos());
        Ok(format!(
            "{:x}-{:x}-{modified:x}",
            stamp.identity.1, stamp.size
        ))
    }

    /// Only opening the file holds the project. Reading a large one does not keep others waiting.
    pub fn media(&self, id: Uuid, path: &str, span: Span) -> Result<Part> {
        let mime = mime(path)?;
        let (mut file, stamp) = self.inspect(id, |root| open(root, path))?;
        let size = stamp.size;
        let (start, length) = match span {
            // WebKit plays WebM from one answer and never asks for the rest, so it must be whole.
            Span::All => (0, size),
            Span::From(start, end) if start < size && end.is_none_or(|end| end >= start) => {
                let end = end.map_or(size, |end| end.saturating_add(1).min(size));
                (start, (end - start).min(PART))
            }
            Span::Last(count) if count > 0 && size > 0 => {
                let count = count.min(size);
                (size - count, count.min(PART))
            }
            _ => return Err(Issue::Limit),
        };
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(usize::try_from(length).map_err(|_| Issue::Unavailable)?)
            .map_err(|_| Issue::Unavailable)?;
        (&file).take(length).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != length || platform::stamp(&file)? != stamp {
            return Err(Issue::Conflict);
        }
        Ok(Part {
            mime,
            start,
            size,
            bytes,
        })
    }
}
