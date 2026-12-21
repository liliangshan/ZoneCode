//! Immutable, area-owned resources. IPC supplies bytes or a reference already owned by this draft/row, never a host path.
use crate::storage::{Attachment, Error, Result, Session};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::Cursor;
use uuid::Uuid;

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_TEXT: usize = 1024 * 1024;

/// Retained references are resolved from the previous native revision, not renderer-supplied hashes.
#[derive(Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields, rename_all_fields = "camelCase")]
pub enum FileInput {
    Upload { name: String, base64: String },
    Retain { resource_id: Uuid },
}

/// Bound the combined payload before decoding or writing. A pure-image turn has no synthetic user text.
pub(super) fn validate(text: &str, count: usize) -> Result<()> {
    if count > 5
        || text.len() > MAX_TEXT
        || (text.trim().is_empty() && count == 0)
        || (count > 0 && super::submission::command(text).is_some())
    {
        return Err(Error::Attachment);
    }
    Ok(())
}

/// Recognize only local raster image types. Never offer HTML or SVG as an executable preview.
pub(crate) fn image_type(name: &str) -> Option<&'static str> {
    match name.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Require the file name and bytes to agree. Reject bad images instead of treating them as text.
pub(crate) fn check(name: &str, bytes: &[u8]) -> Result<()> {
    check_limited(name, bytes, MAX_BYTES)
}

pub(crate) fn check_limited(name: &str, bytes: &[u8], limit: usize) -> Result<()> {
    if name.trim().is_empty()
        || name.len() > 512
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
        || bytes.is_empty()
        || bytes.len() > limit
    {
        return Err(Error::Attachment);
    }
    let ok = match image_type(name) {
        Some("image/png") => {
            let mut decoder = png::Decoder::new(Cursor::new(bytes));
            decoder.set_limits(png::Limits {
                bytes: 32 * 1024 * 1024,
            });
            let mut reader = decoder.read_info().map_err(|_| Error::Attachment)?;
            let size = reader
                .output_buffer_size()
                .filter(|n| *n <= 32 * 1024 * 1024)
                .ok_or(Error::Attachment)?;
            reader.next_frame(&mut vec![0; size]).is_ok() && reader.finish().is_ok()
        }
        Some(mime) => {
            // A signature and trailer alone cannot establish that even the first frame decodes.
            let format = match mime {
                "image/jpeg" if bytes.ends_with(&[255, 217]) => image::ImageFormat::Jpeg,
                "image/gif" if bytes.ends_with(b";") => image::ImageFormat::Gif,
                "image/webp"
                    if bytes.len() >= 12
                        && bytes.get(4..8)
                            == Some(&((bytes.len() - 8) as u32).to_le_bytes()[..]) =>
                {
                    image::ImageFormat::WebP
                }
                _ => return Err(Error::Attachment),
            };
            let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(32 * 1024 * 1024);
            limits.max_image_width = Some(8192);
            limits.max_image_height = Some(8192);
            reader.limits(limits);
            reader.decode().is_ok()
        }
        None => {
            bytes.len() <= MAX_TEXT && !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
        }
    };
    if ok { Ok(()) } else { Err(Error::Attachment) }
}

/// Validate the whole batch before publishing any bytes. Old revisions remain reachable on all errors.
pub(super) fn persist(
    session: &Session<'_>,
    input: &[FileInput],
    previous: &[Attachment],
) -> Result<Vec<Attachment>> {
    if input.len() > 5 {
        return Err(Error::Attachment);
    }
    let mut total = 0usize;
    let mut retained = std::collections::HashSet::new();
    let mut batch = Vec::with_capacity(input.len());
    for file in input {
        let (name, bytes, existing) = match file {
            FileInput::Retain { resource_id } => {
                let old = previous
                    .iter()
                    .find(|f| f.id == *resource_id && f.size <= MAX_BYTES as u64)
                    .ok_or(Error::Attachment)?;
                if !retained.insert(old.id) {
                    return Err(Error::Attachment);
                }
                (
                    old.name.as_str(),
                    session.attachment(old).map_err(|_| Error::Attachment)?,
                    Some(old),
                )
            }
            FileInput::Upload { name, base64 } => {
                if base64.len() > MAX_BYTES.div_ceil(3) * 4 {
                    return Err(Error::Attachment);
                }
                (
                    name.as_str(),
                    STANDARD.decode(base64).map_err(|_| Error::Attachment)?,
                    None,
                )
            }
        };
        total += bytes.len();
        if total > MAX_BYTES {
            return Err(Error::Attachment);
        }
        check(name, &bytes)?;
        batch.push((name, bytes, existing));
    }
    batch
        .into_iter()
        .map(|(name, bytes, existing)| match existing {
            Some(resource) => Ok(resource.clone()),
            None => session
                .store_attachment(name.to_owned(), &bytes)
                .map_err(|_| Error::Attachment),
        })
        .collect()
}

/// Deserialize only the durable manifest, never a list of paths supplied by a later UI message.
pub(super) fn manifest(item: &Value) -> Result<Vec<Attachment>> {
    let files =
        Vec::<Attachment>::deserialize(&item["attachments"]).map_err(|_| Error::Attachment)?;
    if files.len() > 5
        || files
            .iter()
            .try_fold(0u64, |sum, f| sum.checked_add(f.size))
            .is_none_or(|size| size > MAX_BYTES as u64)
    {
        return Err(Error::Attachment);
    }
    Ok(files)
}

/// Read and hash each resource before claim. The exact verified buffers, never another disk read, go to stdin.
pub(super) fn content(session: &Session<'_>, item: &Value) -> Result<Vec<Value>> {
    let files = manifest(item)?;
    let text = item["text"].as_str().ok_or(Error::InvalidData)?;
    validate(text, files.len())?;
    let mut blocks = Vec::new();
    for file in files {
        let bytes = session.attachment(&file).map_err(|_| Error::Attachment)?;
        check(&file.name, &bytes)?;
        if let Some(mime) = image_type(&file.name) {
            blocks.push(json!({"type":"image","source":{"type":"base64","media_type":mime,"data":STANDARD.encode(bytes)}}));
        } else {
            let body = String::from_utf8(bytes).map_err(|_| Error::Attachment)?;
            blocks.push(json!({"type":"text","text":format!("File: {}\n{}",file.name,body)}));
        }
    }
    if !text.trim().is_empty() {
        blocks.push(json!({"type":"text","text":text}));
    }
    if serde_json::to_vec(&blocks)
        .map_err(|_| Error::Attachment)?
        .len()
        > 7 * 1024 * 1024
    {
        return Err(Error::Attachment);
    }
    Ok(blocks)
}

/// A preview must refer to the current item revision in the visible queue; a UUID alone grants no access.
impl super::Runtimes {
    /// Return only a checked inline image for this exact waiting or running item.
    pub fn preview_attachment(
        &self,
        store: &crate::storage::Store,
        target: super::QueueTarget,
        item_id: Uuid,
        revision: u64,
        resource_id: Uuid,
    ) -> Result<String> {
        self.with_queue(store, target, |_, q| {
            let row = q
                .items
                .iter()
                .find(|v| v["itemId"] == item_id.to_string() && v["revision"] == revision)
                .ok_or(Error::StaleRevision)?;
            let resource = manifest(row)?
                .into_iter()
                .find(|a| a.id == resource_id)
                .ok_or(Error::Attachment)?;
            let mime = image_type(&resource.name).ok_or(Error::Attachment)?;
            let bytes = store
                .session(target.project_id, target.chat_area)?
                .attachment(&resource)
                .map_err(|_| Error::Attachment)?;
            check(&resource.name, &bytes)?;
            Ok(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
        })
    }
}
