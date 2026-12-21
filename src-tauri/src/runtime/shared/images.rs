//! Mobile photos are verified before the FIFO writer runs. Only immutable, native JPEGs and an
//! authorization seal enter the queue; neither a relay locator nor a browser path is persisted.
use super::*;
use crate::runtime::{FileInput, attachments};
use crate::storage::Attachment;
use base64::{Engine as _, engine::general_purpose::STANDARD};

/// The desktop sharing gesture deliberately has no attachment parameter.
pub(crate) enum Origin {
    Desktop,
    Mobile(Photos),
}

/// A retained opaque handle is resolved against the editor's original item, never the desktop draft.
enum Photo {
    New { hash: String, bytes: Vec<u8> },
    Keep(String),
}

/// In-memory transfer, in wire order. Empty is distinct from a missing image field on save.
#[derive(Default)]
pub(crate) struct Photos {
    entries: Vec<Photo>,
    bytes: usize,
}

impl Photos {
    /// Verify the content address, JPEG dimensions, decode and cumulative limit before any disk write.
    pub(crate) fn push(
        &mut self,
        hash: String,
        bytes: Vec<u8>,
    ) -> std::result::Result<(), &'static str> {
        if self.entries.len() >= 5
            || bytes.len() > 2 * 1024 * 1024
            || self.bytes + bytes.len() > 4 * 1024 * 1024
            || digest(&bytes) != hash
        {
            return Err("INVALID_IMAGE");
        }
        check_jpeg(&bytes).map_err(|_| "INVALID_IMAGE")?;
        self.bytes += bytes.len();
        self.entries.push(Photo::New { hash, bytes });
        Ok(())
    }

    /// Keep one position for an old resource. An actual file is required again at commit time.
    pub(crate) fn retain(&mut self, handle: String) -> std::result::Result<(), &'static str> {
        if self.entries.len() >= 5
            || self
                .entries
                .iter()
                .any(|p| matches!(p, Photo::Keep(id) if *id == handle))
        {
            return Err("INVALID_IMAGE");
        }
        self.entries.push(Photo::Keep(handle));
        Ok(())
    }

    /// A new submission must contain newly fetched images only. A save may mix retained and new bytes.
    pub(super) fn resolve(self, row: Option<&Value>) -> Result<(Vec<FileInput>, Vec<String>)> {
        let previous = row.map(authorized).transpose()?.unwrap_or_default();
        let mut files = Vec::new();
        let mut hashes = Vec::new();
        for (index, entry) in self.entries.into_iter().enumerate() {
            match entry {
                Photo::New { hash, bytes } => {
                    hashes.push(hash);
                    files.push(FileInput::Upload {
                        name: format!("photo-{}.jpg", index + 1),
                        base64: STANDARD.encode(bytes),
                    });
                }
                Photo::Keep(handle) => {
                    let row = row.ok_or(Error::Attachment)?;
                    let file = previous
                        .iter()
                        .find(|file| resource(row, file) == handle)
                        .ok_or(Error::Attachment)?;
                    files.push(FileInput::Retain {
                        resource_id: file.id,
                    });
                    hashes.push(file.sha256.clone());
                }
            }
        }
        Ok((files, hashes))
    }
}

/// Match the controller's pixel and size limits as well as the local decoder's full-frame checks.
fn check_jpeg(bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
        return Err(Error::Attachment);
    }
    let (w, h) =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg)
            .into_dimensions()
            .map_err(|_| Error::Attachment)?;
    if !(1..=1000).contains(&w) || !(1..=1000).contains(&h) {
        return Err(Error::Attachment);
    }
    attachments::check("photo.jpg", bytes)
}

/// Bind a grant to this item and its entire ordered manifest. Editing state alone can change the
/// row revision without changing bytes, so each preview/save independently compares the live revision.
fn seal(row: &Value) -> String {
    digest(
        json!([
            row["sharedScope"],
            row["queueId"],
            row["itemId"],
            row["attachments"]
        ])
        .to_string()
        .as_bytes(),
    )
}

/// Issue image access only after the immutable local manifest matches all validated input digests.
pub(in crate::runtime) fn bind(row: &mut Value, hashes: &[String]) -> Result<()> {
    let saved = attachments::manifest(row)?;
    if saved.len() != hashes.len()
        || saved
            .iter()
            .zip(hashes)
            .any(|(file, hash)| file.sha256 != *hash)
    {
        return Err(Error::Attachment);
    }
    if saved.is_empty() {
        row.as_object_mut()
            .ok_or(Error::InvalidData)?
            .remove("sharedImages");
    } else {
        if row["sharedDesktop"] != false {
            return Err(Error::Attachment);
        }
        row["sharedImages"] = json!(seal(row));
    }
    Ok(())
}

/// Local files never gain consent just by having a JPEG name or appearing under a shared text row.
pub(super) fn authorized(row: &Value) -> Result<Vec<Attachment>> {
    let files = attachments::manifest(row)?;
    if files.is_empty() && row.get("sharedImages").is_none() {
        return Ok(files);
    }
    if files.is_empty()
        || row["sharedDesktop"] != false
        || row["sharedImages"] != seal(row)
        || files
            .iter()
            .any(|f| f.size == 0 || f.size > 2 * 1024 * 1024 || !f.name.ends_with(".jpg"))
    {
        return Err(Error::Attachment);
    }
    Ok(files)
}

/// The public UUID is not a filename in the app data directory. It remains usable across Begin
/// solely as a reference to the same image of the same row; a dropped image cannot be reclaimed.
fn resource(row: &Value, file: &Attachment) -> String {
    let scope = row["sharedScope"].as_str().unwrap_or_default();
    let key = scoped_id(
        scope,
        &format!("photo:{}:{}:{}", row["itemId"], file.id, file.sha256),
    );
    format!("{key}.jpg")
}

/// Publish only synthetic labels and handles. The viewer must request every preview separately.
pub(super) fn project(row: &Value, files: &[Attachment]) -> Value {
    Value::Array(files.iter().enumerate().map(|(index, file)| {
        json!({"resourceId":resource(row, file), "name": format!("photo-{}.jpg", index + 1)})
    }).collect())
}

/// Missing images preserve the saved group; only an explicit empty list removes all photos.
/// A desktop summary is a display value, never evidence that the user edited the full text.
pub(super) fn replacement(
    row: &Value,
    prompt: &str,
    photos: Option<Photos>,
) -> Result<(Vec<FileInput>, Vec<String>)> {
    let original = row["text"].as_str().ok_or(Error::InvalidData)?;
    let old = authorized(row)?;
    if !caption(original, !old.is_empty()) {
        return Err(Error::InvalidReference);
    }
    if row["sharedDesktop"] == true {
        if photos.as_ref().is_some_and(|p| !p.entries.is_empty()) {
            return Err(Error::Attachment);
        }
        if original.chars().count() > 160 && original.chars().take(160).eq(prompt.chars()) {
            return Err(Error::StaleRevision);
        }
    }
    let (files, hashes) = if let Some(photos) = photos {
        photos.resolve(Some(row))?
    } else {
        (
            old.iter()
                .map(|file| FileInput::Retain {
                    resource_id: file.id,
                })
                .collect(),
            old.into_iter().map(|file| file.sha256).collect(),
        )
    };
    if !caption(prompt, !files.is_empty()) {
        return Err(Error::InvalidData);
    }
    Ok((files, hashes))
}

/// Empty captions are valid only when the committed request contains at least one image.
pub(super) fn caption(text: &str, has_images: bool) -> bool {
    (has_images && text.is_empty()) || visible(text)
}

/// Maintain compatibility with existing shared text receipts. Photo fingerprints use content and
/// order, not the transfer date, relay lifetime, random local IDs or current model selection.
fn identity(
    scope: &str,
    id: &str,
    revision: u64,
    text: &str,
    desktop: bool,
    hashes: &[String],
) -> serde_json::Result<Vec<u8>> {
    let base = (scope, id, revision, text, desktop);
    if hashes.is_empty() {
        serde_json::to_vec(&base)
    } else {
        serde_json::to_vec(&(base, hashes))
    }
}

/// At revision one the live payload is still the submitted payload. Do not
/// read attachment bytes or use a later edit to reconstruct the submission.
pub(super) fn verify_original(
    row: &Value,
    id: &str,
    revision: u64,
    scope: &str,
    original: &str,
) -> Result<()> {
    if row["sharedScope"] != scope {
        return Err(Error::InvalidReference);
    }
    let desktop = row["sharedDesktop"].as_bool().ok_or(Error::InvalidData)?;
    let text = row["text"].as_str().ok_or(Error::InvalidData)?;
    let hashes: Vec<_> = authorized(row)?
        .into_iter()
        .map(|file| file.sha256)
        .collect();
    let bytes =
        identity(scope, id, revision, text, desktop, &hashes).map_err(|_| Error::InvalidData)?;
    (digest(&bytes) == original)
        .then_some(())
        .ok_or(Error::InvalidReference)
}

impl Submission<'_> {
    /// Build the same fingerprint used by the pre-download duplicate check under the queue writer.
    pub(in crate::runtime) fn identity(
        &self,
        revision: u64,
        text: &str,
    ) -> serde_json::Result<Vec<u8>> {
        identity(
            &self.access.lease.scope,
            &self.id,
            revision,
            text,
            self.desktop,
            &self.hashes,
        )
    }

    /// Reject local references at the mobile submission boundary, including a UUID from a draft.
    pub(in crate::runtime) fn accepts(&self, files: &[FileInput]) -> bool {
        self.hashes.len() == files.len()
            && (!self.desktop || files.is_empty())
            && files.iter().all(
                |file| matches!(file, FileInput::Upload { name, .. } if name.ends_with(".jpg")),
            )
    }

    /// Verify the committed bytes before allowing an image grant to be stored on this row.
    pub(in crate::runtime) fn bind(&self, row: &mut Value) -> Result<()> {
        bind(row, &self.hashes)
    }
}

impl Access {
    fn preview_file(
        &self,
        q: &Queue,
        item: Uuid,
        revision: u64,
        handle: &str,
    ) -> Result<Attachment> {
        self.check(q)?;
        let row = q
            .items
            .iter()
            .find(|r| r["itemId"] == item.to_string() && r["revision"] == revision && self.owns(r))
            .ok_or(Error::InvalidReference)?;
        authorized(row)?
            .into_iter()
            .find(|file| resource(row, file) == handle)
            .ok_or(Error::Attachment)
    }
}

impl Runtimes {
    /// Stop duplicates and foreign or stale edits before downloading. The writer repeats the
    /// revision and ownership checks after the transfer; this check never reserves a queue slot.
    pub(crate) fn photo_check(
        &self,
        store: &Store,
        access: &Access,
        op: &Intent,
        hashes: &[String],
    ) -> std::result::Result<Option<Value>, &'static str> {
        let target = access.target;
        let mut conflict = STALE;
        self.with_queue(store, target, |area, q| match op {
            Intent::Submit {
                submission_id: id,
                draft_revision,
                prompt,
            } => {
                access.check_submit(&q)?;
                let bytes = identity(
                    &access.lease.scope,
                    id,
                    *draft_revision,
                    prompt,
                    false,
                    hashes,
                )
                .map_err(|_| Error::InvalidData)?;
                conflict = "SUBMISSION_CONFLICT";
                let saved =
                    access.receipt(area, &q, id, Some((*draft_revision, &digest(&bytes))))?;
                Ok(saved.map(|r| json!({"receipt":wire_receipt(id, &r)})))
            }
            Intent::Save {
                item_id,
                item_revision,
                ..
            } => {
                access.check(&q)?;
                let row = q
                    .items
                    .iter()
                    .find(|row| {
                        row["itemId"] == item_id.to_string() && row["revision"] == *item_revision
                    })
                    .ok_or(Error::StaleRevision)?;
                if !access.owns(row)
                    || row["sharedDesktop"] != false
                    || row["state"] != "editing"
                    || row["editorId"] != access.editor().to_string()
                {
                    return Err(Error::StaleRevision);
                }
                Ok(None)
            }
            _ => Err(Error::InvalidData),
        })
        .map_err(|e| {
            if e == Error::StaleRevision {
                conflict
            } else {
                code(e)
            }
        })
    }

    /// Revalidate the original manifest after an async wait without loading the image again.
    pub(crate) fn shared_preview_current(
        &self,
        store: &Store,
        access: &Access,
        item: Uuid,
        revision: u64,
        handle: &str,
    ) -> bool {
        self.with_queue(store, access.target, |_, q| {
            access.preview_file(&q, item, revision, handle).map(|_| ())
        })
        .is_ok()
    }

    /// Read one explicitly shared photo of an exact revision. Any mismatch maps to an empty
    /// response at the transport boundary; never resolve the supplied identifier as a local path.
    pub(crate) fn shared_preview(
        &self,
        store: &Store,
        access: &Access,
        item: Uuid,
        revision: u64,
        handle: &str,
    ) -> Result<Vec<u8>> {
        let target = access.target;
        self.with_queue(store, target, |_, q| {
            let file = access.preview_file(&q, item, revision, handle)?;
            let bytes = store
                .session(target.project_id, target.chat_area)?
                .attachment(&file)?;
            check_jpeg(&bytes)?;
            access.check(&q)?;
            Ok(bytes)
        })
    }
}
