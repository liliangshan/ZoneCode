//! Read transcripts without changing them. Only the area writer may repair a torn final record.
use super::{Error, Event, Header, Result, SCHEMA, atomic, exists};
use std::{
    fs::{File, Metadata, OpenOptions},
    io::{self, BufRead, BufReader, Read, Seek, Take, Write},
    path::Path,
    time::SystemTime,
};
use uuid::Uuid;

/// Cache a verified, newline-terminated file only while it still matches the last successful append.
#[derive(Default)]
pub(super) struct Checkpoint(Option<Stamp>);

/// Invalidate validation after a restart, unexpected write, replacement or metadata lookup failure.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    created: SystemTime,
}

impl Stamp {
    /// Missing timestamps disable the fast path; they never permit skipping a validation pass.
    pub(super) fn from_metadata(meta: &Metadata) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            #[cfg(windows)]
            created: meta.created().ok()?,
        })
    }
}

/// Open only an existing ordinary transcript, limiting the reader to this instant's byte count.
pub(super) fn snapshot(path: &Path) -> Result<Take<File>> {
    if !exists(path, false)? {
        return Err(Error::InvalidData);
    }
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    Ok(file.take(len))
}

/// Legacy events have no schema field. Explicit versions must be recognized before decoding the body.
fn decode(bytes: &[u8], terminated: bool) -> Result<Option<Event>> {
    if let Ok(event) = serde_json::from_slice(bytes) {
        return Ok(Some(event));
    }
    // A complete but unknown record is not a torn write, even if its final newline is missing.
    let mut value: serde_json::Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(_) if !terminated => return Ok(None),
        Err(_) => return Err(Error::InvalidData),
    };
    let header: Header = serde_json::from_slice(bytes).map_err(|_| Error::InvalidData)?;
    if header.schema_version != u64::from(SCHEMA) {
        return Err(Error::UnsupportedVersion);
    }
    value
        .as_object_mut()
        .ok_or(Error::InvalidData)?
        .remove("schemaVersion");
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| Error::InvalidData)
}

/// Return the verified prefix size and whether its last valid event still needs a line separator.
fn scan(input: impl Read, mut visit: impl FnMut(Event) -> Result<()>) -> Result<(u64, bool)> {
    let mut reader = BufReader::new(input);
    let mut line = Vec::new();
    let mut boundary = 0;
    loop {
        line.clear();
        let count = reader.read_until(b'\n', &mut line)?;
        if count == 0 {
            return Ok((boundary, false));
        }
        let terminated = line.last() == Some(&b'\n');
        let Some(event) = decode(&line, terminated)? else {
            return Ok((boundary, false));
        };
        visit(event)?;
        boundary += count as u64;
        if !terminated {
            return Ok((boundary, true));
        }
    }
}

/// A list needs only the first visible prompt, never the rest of the transcript.
pub(super) fn summary(snapshot: Take<File>) -> Result<String> {
    let mut input = BufReader::new(snapshot);
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? > 0 {
        if let Some(event) = decode(&line, line.last() == Some(&b'\n'))?
            && event.role == "user"
        {
            let title = event
                .text
                .trim()
                .lines()
                .next()
                .filter(|s| !s.is_empty())
                .or_else(|| event.attachments.first().map(|a| a.name.as_str()));
            if let Some(text) = title {
                return Ok(text.chars().filter(|c| !c.is_control()).take(180).collect());
            }
        }
        line.clear();
    }
    Ok(String::new())
}

/// Absence is proof only at a fully decoded boundary, not a torn prefix.
pub(super) fn strict(snapshot: Take<File>, mut visit: impl FnMut(Event)) -> Result<()> {
    strict_while(snapshot, |event| {
        visit(event);
        Ok(())
    })
}

/// Cease reading when a remote viewer loses its lease or the request expires.
pub(super) fn strict_while(
    snapshot: Take<File>,
    visit: impl FnMut(Event) -> Result<()>,
) -> Result<()> {
    let size = snapshot.limit();
    if scan(snapshot, visit)?.0 != size {
        return Err(Error::InvalidData);
    }
    Ok(())
}

/// Deliver complete events up to the frozen horizon. Never skip a malformed terminated line.
pub(super) fn visit(snapshot: Take<File>, mut visit: impl FnMut(Event)) -> Result<()> {
    scan(snapshot, |event| {
        visit(event);
        Ok(())
    })
    .map(|_| ())
}

/// Copy exactly the requested bytes, including non-UTF-8 fragments in a recovery image.
fn copy_prefix(source: &mut File, destination: &mut File, len: u64) -> Result<()> {
    source.rewind()?;
    if io::copy(&mut source.take(len), destination)? != len {
        return Err(Error::Io);
    }
    Ok(())
}

/// Flush a unique full recovery copy before publishing the intact prefix and new batch together.
fn repair(path: &Path, file: &mut File, len: u64, boundary: u64, bytes: &[u8]) -> Result<()> {
    let backup = path.with_file_name(format!("messages.jsonl.{}.bak", Uuid::new_v4()));
    atomic::stage(&backup, |out| copy_prefix(file, out, len))?.create()?;
    atomic::stage(path, |out| {
        copy_prefix(file, out, boundary)?;
        out.write_all(bytes)?;
        Ok(())
    })?
    .replace()
}

/// Validate once per unchanged history, not once per streamed segment. Never acknowledge a failed flush.
pub(super) fn append(path: &Path, checkpoint: &mut Checkpoint, batch: &[Event]) -> Result<()> {
    if !exists(path, false)? {
        return Err(Error::InvalidData);
    }
    let mut file = OpenOptions::new().read(true).append(true).open(path)?;
    let meta = file.metadata()?;
    let cached = checkpoint.0.take();
    let (boundary, separator) = if cached.is_some() && cached == Stamp::from_metadata(&meta) {
        (meta.len(), false)
    } else {
        scan(&file, |_| Ok(()))?
    };
    if batch.is_empty() {
        return Ok(());
    }
    let mut bytes = Vec::new();
    if separator {
        bytes.push(b'\n');
    }
    for event in batch {
        serde_json::to_writer(&mut bytes, event).map_err(|_| Error::InvalidData)?;
        bytes.push(b'\n');
    }
    if boundary < meta.len() {
        return repair(path, &mut file, meta.len(), boundary, &bytes);
    }
    // Ordinary batches stay append-only. Revalidate on the next call after a short write or sync error.
    #[cfg(test)]
    if super::tests::fault(path, super::tests::Fault::Full) {
        return Err(Error::Io);
    }
    if let Err(error) = file.write_all(&bytes) {
        return Err(match file.metadata() {
            Ok(after) if after.len() == meta.len() => error.into(),
            _ => Error::DurabilityUncertain,
        });
    }
    file.sync_all().map_err(|_| Error::DurabilityUncertain)?;
    checkpoint.0 = file
        .metadata()
        .ok()
        .and_then(|after| Stamp::from_metadata(&after));
    Ok(())
}
