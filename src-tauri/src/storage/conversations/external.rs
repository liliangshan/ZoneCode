//! Explicit, bounded, local-only discovery. No tools, auth, system prompts or CLI settings are imported.
use super::*;
use crate::storage::{Event, digest, folder};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Component, Path},
};

// Bound the materialized conversation, not the volume of discarded tool output.
const MAX_TEXT: usize = 16 * 1024 * 1024;
const MAX_LINE: usize = 4 * 1024 * 1024;
const MAX_MESSAGES: usize = 10_000;
const MAX_SESSIONS: usize = 500;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRow {
    pub key: String,
    pub revision: String,
    pub title: String,
    pub modified: u64,
    pub imported: bool,
    pub count: usize,
    pub resume: bool,
    pub partial: bool,
}
#[derive(Default, Serialize)]
pub struct SourceList {
    pub rows: Vec<SourceRow>,
    pub skipped: Skipped,
}
#[derive(Default, Serialize)]
pub struct Skipped {
    pub limited: usize,
    pub unrelated: usize,
    pub unreadable: usize,
    pub remaining: usize,
}
#[derive(Serialize)]
pub struct ScanProgress {
    pub done: usize,
    pub total: usize,
    pub percent: u8,
    pub row: Option<SourceRow>,
}
#[derive(Serialize)]
pub struct Sample {
    role: String,
    text: String,
}
#[derive(Serialize)]
pub struct Preview {
    pub row: SourceRow,
    pub messages: Vec<Sample>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Source {
    pub parent: bool,
    pub key: String,
    pub revision: String,
}

/// Native-only prepared text. Never install the external config or use its original CLI ID.
pub struct Import {
    pub(super) project: Uuid,
    pub(super) cwd: PathBuf,
    pub(super) key: String,
    pub(super) title: String,
    pub(super) events: Vec<Event>,
    pub(super) resume: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Origin {
    schema_version: u32,
    key: String,
    pub(super) resumed: bool,
}

fn encoded(cwd: &Path) -> Result<String> {
    let key = cwd
        .to_str()
        .ok_or(Error::InvalidDirectory)?
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    if key.is_empty() || key.len() > 200 {
        return Err(Error::InvalidDirectory);
    }
    Ok(key)
}

fn summary(text: &str, n: usize) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .take(n)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn ordinary_text(text: &str) -> bool {
    let s = text.trim_start();
    !s.is_empty()
        && ![
            "<local-command-",
            "<command-",
            "<system-reminder>",
            "<task-notification>",
            "<ide_",
            "[Request interrupted",
        ]
        .iter()
        .any(|tag| s.starts_with(tag))
}

/// Only top-level visible text crosses into the new conversation. Never descend into tool results.
fn visible(row: &Value) -> Option<String> {
    if row["isMeta"] == true
        || row["isCompactSummary"] == true
        || row["isVisibleInTranscriptOnly"] == true
        || row.get("toolUseResult").is_some()
    {
        return None;
    }
    match &row["message"]["content"] {
        Value::String(s) if ordinary_text(s) => Some(s.clone()),
        Value::Array(parts) => {
            let text = parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .filter(|s| ordinary_text(s))
                .collect::<Vec<_>>()
                .join("\n");
            (!text.is_empty()).then_some(text)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadMode {
    List,
    Preview,
    Restore,
}

struct Parsed {
    row: SourceRow,
    samples: std::collections::VecDeque<Sample>,
    events: Vec<Event>,
}

/// The first message must establish the exact scope. Later cwd values are labels only:
/// allow `cd` within that same tree, never resolve or open a path provided by a record.
fn within_scope(root: &Path, cwd: &Path, first: bool) -> bool {
    cwd == root
        || (!first
            && cwd.strip_prefix(root).is_ok_and(|relative| {
                relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
            }))
}

/// Ok(None) means a line or the retained history exceeds a materialization limit.
/// Listing does not build Events or keep previously scanned message bodies.
fn parse(
    path: &Path,
    cwd: &Path,
    source_id: Uuid,
    version: Option<&str>,
    parent: bool,
    mode: ReadMode,
    mut progress: impl FnMut(u8) -> bool,
) -> Result<Option<Parsed>> {
    if !exists(path, false)? {
        return Err(Error::StaleRevision);
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() == 0 {
        return Err(Error::InvalidData);
    }
    let modified = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let key = source_key(cwd, source_id)?;
    let session = source_id.to_string();
    let mut reader = BufReader::with_capacity(128 * 1024, file.take(meta.len()));
    let mut line = Vec::new();
    let mut hash = Sha256::new();
    let mut bytes = 0u64;
    let mut next_report = 4 * 1024 * 1024;
    let mut events = vec![];
    let mut samples = std::collections::VecDeque::new();
    let mut manual = String::new();
    let mut automatic = String::new();
    let mut prompt = None;
    let mut first = true;
    let mut last_assistant = false;
    let mut count = 0;
    let mut text_bytes = 0;
    let mut partial = false;
    let mut resume = !parent && version == Some("2.1.352");
    loop {
        line.clear();
        let n = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if n > MAX_LINE && !line.ends_with(b"\n") {
            return Ok(None);
        }
        hash.update(&line);
        bytes += n as u64;
        if bytes >= next_report {
            next_report = bytes + 4 * 1024 * 1024;
            if !progress((bytes.saturating_mul(100) / meta.len()) as u8) {
                return Err(Error::StaleRevision);
            }
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let row: Value = match serde_json::from_slice(&line) {
            Ok(v) => v,
            Err(_) => {
                partial = true;
                continue;
            }
        };
        let Some(role) = row["type"].as_str() else {
            continue;
        };
        if matches!(role, "custom-title" | "ai-title") {
            if row["sessionId"] == session && row["isSidechain"] != true {
                let (field, target) = if role == "custom-title" {
                    ("customTitle", &mut manual)
                } else {
                    ("aiTitle", &mut automatic)
                };
                if let Some(value) = row[field].as_str() {
                    let title = summary(value.trim(), 60);
                    if !title.is_empty() {
                        *target = title;
                    }
                }
            }
            continue;
        }
        if !matches!(role, "user" | "assistant") {
            continue;
        }
        let path = Path::new(row["cwd"].as_str().ok_or(Error::InvalidReference)?);
        if !within_scope(cwd, path, first)
            || row["sessionId"] != session
            || row["message"]["role"] != role
        {
            return Err(Error::InvalidReference);
        }
        if row["isSidechain"] == true {
            continue;
        }
        first = false;
        resume &= path == cwd && row["version"].as_str() == version;
        let Some(text) = visible(&row) else { continue };
        text_bytes += text.len();
        if text_bytes > MAX_TEXT || count >= MAX_MESSAGES {
            return Ok(None);
        }
        if role == "user" && prompt.is_none() {
            prompt = Some(summary(text.trim(), 60));
        }
        last_assistant = role == "assistant";
        resume &= count > 0 || !last_assistant;
        count += 1;
        if mode == ReadMode::Preview {
            if samples.len() == 6 {
                samples.pop_front();
            }
            samples.push_back(Sample {
                role: role.into(),
                text: text.chars().take(500).collect(),
            });
        }
        if mode != ReadMode::Restore {
            continue;
        }
        let created_at = row["timestamp"]
            .as_str()
            .and_then(|s| {
                time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()
            })
            .and_then(|t| u64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok())
            .unwrap_or(modified);
        events.push(Event {
            sequence: events.len() as u64 + 1,
            message_id: format!("restored-{}", Uuid::new_v4()),
            segment_id: None,
            created_at,
            role: role.into(),
            text,
            result_id: None,
            usage: None,
            request_trace: None,
            image_result: None,
            attachments: vec![],
        });
    }
    // Listing reads a frozen prefix even if the CLI is still appending. Both preview
    // and confirmation require an unchanged source and verify the full content digest.
    if bytes != meta.len()
        || (mode != ReadMode::List
            && transcript::Stamp::from_metadata(&meta)
                != transcript::Stamp::from_metadata(&fs::symlink_metadata(path)?))
    {
        return Err(Error::StaleRevision);
    }
    let prompt = prompt.ok_or(Error::InvalidData)?;
    let title = if !manual.is_empty() {
        manual
    } else if !automatic.is_empty() {
        automatic
    } else {
        prompt
    };
    resume &= !partial && last_assistant && text_bytes <= 512 * 1024;
    Ok(Some(Parsed {
        row: SourceRow {
            key,
            revision: sessions::digest_hex(hash.finalize().into()),
            title,
            modified,
            imported: false,
            count,
            resume,
            partial,
        },
        samples,
        events,
    }))
}

fn source_key(cwd: &Path, id: Uuid) -> Result<String> {
    Ok(digest(
        &serde_json::to_vec(&(cwd, id)).map_err(|_| Error::InvalidData)?,
    ))
}

pub(super) fn origin(dir: &Path) -> Result<Option<Origin>> {
    let path = dir.join("claude-origin.json");
    if !exists(&path, false)? {
        return Ok(None);
    }
    let source: Origin = read(&path)?;
    if source.key.len() != 64 || !source.key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::InvalidData);
    }
    Ok(Some(source))
}

impl Store {
    fn source_dir(&self, id: Uuid, parent: bool) -> Result<(PathBuf, PathBuf)> {
        let project = {
            let _gate = lock(&self.projects)?;
            self.recovery_project(id)?
                .filter(|p| !p.removed)
                .ok_or(Error::UnknownProject)?
        };
        let mut cwd = project.path;
        if parent && (!cwd.pop() || cwd.parent().is_none()) {
            return Err(Error::InvalidDirectory);
        }
        let mut dir = self.root.parent().ok_or(Error::UnsafePath)?.join(".claude");
        for name in ["projects".to_owned(), encoded(&cwd)?] {
            if exists(&dir, true)? && dir.canonicalize()? != dir {
                return Err(Error::UnsafePath);
            }
            dir.push(name);
        }
        if exists(&dir, true)? && dir.canonicalize()? != dir {
            return Err(Error::UnsafePath);
        }
        Ok((cwd, dir))
    }
    pub(super) fn imported_keys(&self, id: Uuid, index: &Index) -> Result<HashSet<String>> {
        let mut keys = HashSet::new();
        for &key in &index.saved {
            if let Some(row) = origin(&self.conversation_dir(id, Location::Saved(key))?)? {
                keys.insert(row.key);
            }
        }
        Ok(keys)
    }

    #[cfg(test)]
    pub fn external_chats(
        &self,
        id: Uuid,
        parent: bool,
        version: Option<&str>,
    ) -> Result<SourceList> {
        self.scan_external_chats(id, parent, version, |_| true)
    }

    /// Resolve only canonical top-level session files inside the explicitly requested scope.
    pub fn scan_external_chats(
        &self,
        id: Uuid,
        parent: bool,
        version: Option<&str>,
        mut send: impl FnMut(ScanProgress) -> bool,
    ) -> Result<SourceList> {
        let (cwd, dir) = self.source_dir(id, parent)?;
        let mut list = SourceList::default();
        if !exists(&dir, true)? {
            return Ok(list);
        }
        let known = {
            let _guard = lock(&self.projects)?;
            self.imported_keys(id, &self.conversation_index(id)?)?
        };
        let mut paths = vec![];
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let Some(sid) = source_id(&entry.path()) else {
                continue;
            };
            let Some(meta) = entry.metadata().ok().filter(fs::Metadata::is_file) else {
                list.skipped.unreadable += 1;
                continue;
            };
            paths.push((meta.modified()?, entry.path(), sid, meta.len()));
        }
        paths.sort_by_key(|row| std::cmp::Reverse(row.0));
        list.skipped.remaining = paths.len().saturating_sub(MAX_SESSIONS);
        paths.truncate(MAX_SESSIONS);
        // Show small histories first rather than queuing them behind a large active session.
        paths.sort_by_key(|row| row.3 > 8 * 1024 * 1024);
        let total = paths.len();
        let mut report = |done, percent, row| {
            send(ScanProgress {
                done,
                total,
                percent,
                row,
            })
        };
        if !report(0, 0, None) {
            return Err(Error::StaleRevision);
        }
        for (index, (_, path, sid, _)) in paths.into_iter().enumerate() {
            let mut cancelled = false;
            let parsed = parse(
                &path,
                &cwd,
                sid,
                version,
                parent,
                ReadMode::List,
                |percent| {
                    cancelled = !report(index, percent, None);
                    !cancelled
                },
            );
            let mut ready = None;
            match parsed {
                Ok(Some(mut parsed)) => {
                    parsed.row.imported = known.contains(&parsed.row.key);
                    ready = Some(parsed.row.clone());
                    list.rows.push(parsed.row);
                }
                Ok(None) => list.skipped.limited += 1,
                Err(Error::InvalidReference) => list.skipped.unrelated += 1,
                Err(_) if cancelled => return Err(Error::StaleRevision),
                Err(_) => list.skipped.unreadable += 1,
            }
            if !report(index + 1, 0, ready) {
                return Err(Error::StaleRevision);
            }
        }
        list.rows.sort_by_key(|row| std::cmp::Reverse(row.modified));
        Ok(list)
    }

    fn reviewed_chat(
        &self,
        id: Uuid,
        source: &Source,
        version: Option<&str>,
        mode: ReadMode,
    ) -> Result<(PathBuf, Parsed)> {
        let (cwd, dir) = self.source_dir(id, source.parent)?;
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            let Some(sid) = source_id(&path) else {
                continue;
            };
            if source_key(&cwd, sid)? != source.key {
                continue;
            }
            let parsed = parse(&path, &cwd, sid, version, source.parent, mode, |_| true)?
                .ok_or(Error::InvalidData)?;
            if parsed.row.revision != source.revision {
                return Err(Error::StaleRevision);
            }
            return Ok((cwd, parsed));
        }
        Err(Error::StaleRevision)
    }

    pub fn preview_external(
        &self,
        id: Uuid,
        source: &Source,
        version: Option<&str>,
    ) -> Result<Preview> {
        let (_, mut parsed) = self.reviewed_chat(id, source, version, ReadMode::Preview)?;
        let _guard = lock(&self.projects)?;
        parsed.row.imported = self
            .imported_keys(id, &self.conversation_index(id)?)?
            .contains(&source.key);
        Ok(Preview {
            row: parsed.row,
            messages: parsed.samples.into(),
        })
    }

    pub fn prepare_external(
        &self,
        id: Uuid,
        source: &Source,
        version: Option<&str>,
        resume: bool,
    ) -> Result<Import> {
        let (cwd, parsed) = self.reviewed_chat(id, source, version, ReadMode::Restore)?;
        if resume && !parsed.row.resume {
            return Err(Error::InvalidReference);
        }
        let project = self.recovery_project(id)?.ok_or(Error::UnknownProject)?;
        let actual = if source.parent {
            project.path.parent()
        } else {
            Some(project.path.as_path())
        };
        if actual != Some(cwd.as_path()) {
            return Err(Error::StaleRevision);
        }
        Ok(Import {
            project: id,
            cwd: project.path,
            key: parsed.row.key,
            title: parsed.row.title,
            events: parsed.events,
            resume: version.filter(|_| resume).map(str::to_owned),
        })
    }
}

fn source_id(path: &Path) -> Option<Uuid> {
    let name = path.file_name()?.to_str()?;
    let sid = Uuid::parse_str(name.strip_suffix(".jsonl")?).ok()?;
    (!sid.is_nil() && name == format!("{sid}.jsonl")).then_some(sid)
}

impl Import {
    /// Rebuild a private text-only branch with fresh IDs. No external message IDs,
    /// command records, tool blocks, approvals, device IDs or provider keys survive.
    pub(super) fn install(&self, dir: &Path, conversation_id: Uuid) -> Result<()> {
        transcript::append(
            &dir.join("messages.jsonl"),
            &mut Default::default(),
            &self.events,
        )?;
        atomic::json(
            &dir.join("claude-origin.json"),
            &Origin {
                schema_version: SCHEMA,
                key: self.key.clone(),
                resumed: self.resume.is_some(),
            },
        )?
        .create()?;
        if Title::valid(&self.title) && !self.title.is_empty() {
            atomic::json(
                &dir.join("title.json"),
                &Title {
                    schema_version: SCHEMA,
                    conversation_id,
                    text: self.title.clone(),
                },
            )?
            .create()?;
        }
        let Some(version) = &self.resume else {
            return Ok(());
        };
        let cli = folder(dir, "cli")?;
        let projects = folder(&cli, "projects")?;
        let project = folder(&projects, &encoded(&self.cwd)?)?;
        let session = Uuid::new_v4();
        let target = project.join(format!("{session}.jsonl"));
        atomic::stage(&target, |out| {
            let mut parent = None::<Uuid>;
            for event in &self.events {
                let mut message = json!({"role":event.role,"content":[{"type":"text","text":event.text}]});
                if event.role == "assistant" {
                    message["id"] = json!(format!("msg_{}", Uuid::new_v4().simple()));
                    message["type"] = json!("message");
                    message["stop_reason"] = json!("end_turn");
                }
                let uuid = Uuid::new_v4();
                let timestamp = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(event.created_at) * 1_000_000)
                    .map_err(|_| Error::InvalidData)?
                    .format(&time::format_description::well_known::Rfc3339)
                    .map_err(|_| Error::InvalidData)?;
                let line = json!({"type":event.role,"message":message,"cwd":self.cwd,"sessionId":session,
                    "version":version,"timestamp":timestamp,"isSidechain":false,"uuid":uuid,"parentUuid":parent});
                writeln!(out, "{line}")?;
                parent = Some(uuid);
            }
            Ok(())
        })?.create()?;
        atomic::write(
            &dir.join("context.json"),
            &Context {
                schema_version: SCHEMA,
                generation: 0,
                resume_id: Some(session.to_string()),
            },
        )
    }
}
