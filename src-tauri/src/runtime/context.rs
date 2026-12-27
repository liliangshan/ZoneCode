//! Context generations and read-only export are separate from the transcript and from queue dispatch.
use super::{Instance, QueueTarget, Runtimes, State, Status, locked, queue::increment};
use crate::storage::{
    Area, Context, Error, Result, Store,
    recovery::{DisplayView, Startup},
};
use std::sync::RwLock;
use uuid::Uuid;

/// Keep the stage separate from the storage code: a queue read and the
/// context rename can both report DurabilityUncertain, with different effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetError {
    Busy,
    Rejected(Error),
    Uncertain,
    Committed(Error),
}

impl From<Error> for ResetError {
    fn from(error: Error) -> Self {
        Self::Rejected(error)
    }
}

impl ResetError {
    pub(super) fn storage(self) -> Error {
        match self {
            Self::Busy => Error::ProjectBusy,
            Self::Rejected(error) | Self::Committed(error) => error,
            Self::Uncertain => Error::DurabilityUncertain,
        }
    }
}

type ResetResult<T> = std::result::Result<T, ResetError>;

impl Runtimes {
    /// The desktop shares the exit cache only for the commit and reservation.
    pub fn reset_area(
        &self,
        store: &Store,
        recovery: &RwLock<Result<Startup>>,
        target: QueueTarget,
        version: u64,
    ) -> Option<ResetResult<State>> {
        let reserved = {
            let mut cache = recovery.write().ok()?;
            self.reserve_reset(store, cache.as_mut().ok()?, target, version)
        };
        Some(reserved.and_then(|job| self.finish_reset(store, job, Some(recovery))))
    }

    /// Serialize reset with claims, retirement and retry. A failed context write leaves the old
    /// process in place; once committed, only a fresh, non-resumed generation may serve the area.
    pub fn reset_context(
        &self,
        store: &Store,
        startup: &mut Startup,
        target: QueueTarget,
        version: u64,
    ) -> Result<State> {
        self.reserve_reset(store, startup, target, version)
            .and_then(|job| self.finish_reset(store, job, None))
            .map_err(ResetError::storage)
    }

    fn finish_reset(
        &self,
        store: &Store,
        job: super::Replacement<'_>,
        recovery: Option<&RwLock<Result<Startup>>>,
    ) -> ResetResult<State> {
        // Only a confirmed write or a visible rename can produce this job.
        // Both must retire the predecessor, even if exit interrupts the start.
        let state = self
            .finish_replacement(store, job, recovery)
            .map_err(|_| ResetError::Uncertain)?
            .ok_or(ResetError::Committed(Error::ProjectBusy))?;
        if state.failure.is_some() {
            return Err(ResetError::Committed(Error::Io));
        }
        Ok(state)
    }

    fn reserve_reset(
        &self,
        store: &Store,
        startup: &mut Startup,
        target: QueueTarget,
        version: u64,
    ) -> ResetResult<super::Replacement<'_>> {
        let key = (target.project_id, target.chat_area);
        let registry = locked(&self.registry);
        if registry.closed || registry.exiting || registry.closing.contains_key(&key.0) {
            return Err(Error::ProjectBusy.into());
        }
        let slot = registry
            .slots
            .get(&key)
            .cloned()
            .ok_or(Error::UnknownProject)?;
        let mut old = super::checked(&slot)?;
        let area = startup
            .areas
            .get_mut(&key)
            .ok_or(Error::UnknownProject)?
            .as_mut()
            .map_err(|e| *e)?;
        if old.state.generation != target.generation
            || old.state.conversation_id != Some(target.queue_id)
            || old.state.context_generation != area.context.generation
            || (area.project_id, area.chat_area) != key
            || area.queue_id != target.queue_id
        {
            return Err(Error::StaleRevision.into());
        }
        let q = store.read_active_queue(key.0, key.1, &area.cwd, |s| s.request_queue())?;
        // Reset advances the remote slot. Do not strand an earlier result on a
        // target that will never be registered again.
        if old.current.is_some()
            || q.head.is_some()
            || !q.items.is_empty()
            || !q.pending_reports.is_empty()
        {
            return Err(ResetError::Busy);
        }
        if old.state.recovery_pending || !old.can_send_direct() || old.driver.is_some() {
            return Err(Error::ProjectBusy.into());
        }
        if q.queue_id != target.queue_id
            || q.version != version
            || q.version < area.queue_version.max(old.state.queue_version)
        {
            return Err(Error::StaleRevision.into());
        }
        let session = store.session(key.0, key.1)?;
        let prior = session.context()?;
        if prior.generation != area.context.generation || prior.resume_id != area.context.resume_id
        {
            return Err(Error::StaleRevision.into());
        }
        let next = increment(registry.next)?;
        let context = Context {
            schema_version: prior.schema_version,
            generation: increment(prior.generation)?,
            resume_id: None,
        };
        let write = session.save_context(&context);
        if let Err(error) = write
            && error != Error::DurabilityUncertain
        {
            return Err(error.into());
        }
        // Even a directory sync error can follow a visible rename. Never continue the old conversation then.
        old.state.execution_ready = false;
        old.state.status = Status::Failed;
        old.state.generation = 0;
        old.retiring = true;
        let child = old.process.take();
        old.relay.take();
        drop(old);
        area.context = context;
        // The confirmed reset target, not the older startup view, sets the
        // minimum queue version for this handoff and subsequent retries.
        area.queue_version = q.version;
        Ok(self.reserve_replacement(
            store,
            registry,
            Instance::new(key, next),
            Some(area),
            child,
            write,
        ))
    }
}

/// Omit credential-bearing lines, private keys and inline data. No queue, provider, draft or tool
/// control object is serialized. A Markdown viewer must not auto-fetch embedded HTML images.
pub(crate) fn safe_text(text: &str) -> String {
    filtered_text(text, true)
}

pub(crate) fn filtered_text(text: &str, markdown: bool) -> String {
    let mut private = false;
    let filter = |line: &str| {
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin") && lower.contains("private key") {
            private = true;
        }
        let redact = private
            || [
                "authorization:",
                "bearer ",
                "api_key",
                "api-key",
                "apikey",
                "password",
                "secret=",
                "token=",
                "access_token",
                "sk-",
                "ghp_",
                "data:image/",
            ]
            .iter()
            .any(|key| lower.contains(key));
        if lower.contains("-----end") && lower.contains("private key") {
            private = false;
        }
        if redact
            || (!markdown
                && ([
                    "signature=",
                    "sig=",
                    "accesskey",
                    "secret:",
                    "token:",
                    "credential=",
                    "cookie:",
                    "base64,",
                    "data:application/",
                    "private key",
                ]
                .iter()
                .any(|k| lower.contains(k))
                    || line.split_whitespace().any(|s| {
                        s.len() >= 128
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
                            && s.contains(['+', '/', '='])
                    })))
        {
            "[redacted]".into()
        } else if !markdown {
            line.to_owned()
        } else {
            line.replace('<', "&lt;").replace("![", "\\![")
        }
    };
    if markdown {
        text.lines().map(filter).collect::<Vec<_>>().join("\n")
    } else {
        text.split('\n').map(filter).collect::<Vec<_>>().join("\n")
    }
}

/// Publish Markdown only after all bytes reach disk. The path comes from a native picker, never IPC.
/// Cancellation happens before calling this function, so it cannot truncate an existing destination.
pub fn save_markdown(path: &std::path::Path, text: &str) -> Result<()> {
    use std::io::Write;
    if text.is_empty()
        || !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("md"))
    {
        return Err(Error::InvalidData);
    }
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::UnsafePath)?)?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(path)
        .map_err(|error| Error::from(error.error))?;
    Ok(())
}

/// Re-read the authorized area's current committed messages at export time, not the mount-time snapshot.
pub fn history_markdown(
    store: &Store,
    startup: &Startup,
    id: Uuid,
    area: Area,
    labels: &[String; 6],
) -> Result<String> {
    if labels
        .iter()
        .any(|s| s.is_empty() || s.len() > 128 || s.chars().any(char::is_control))
    {
        return Err(Error::InvalidData);
    }
    let messages = match startup.display(store, id, area)? {
        DisplayView::Open(view) => view.messages,
        DisplayView::Archived { messages, .. } => messages,
    };
    let mut rows: Vec<String> = Vec::new();
    let mut anchors = std::collections::HashMap::new();
    for row in messages {
        // Export the same physical text once per execution. Never serialize
        // the trace, raw controls, command output or a private compaction turn.
        if let Some(task) = row.request_trace.as_ref().and_then(|r| r.task.as_ref()) {
            use super::presentation::Phase;
            let mut body = if task.compaction {
                String::new()
            } else {
                row.segments
                    .iter()
                    .filter(|s| s.id == "body")
                    .map(|s| s.text.as_str())
                    .collect::<String>()
            };
            let status = match task.phase {
                Phase::Failed | Phase::Paused => Some(&labels[3]),
                Phase::Cancelled => Some(&labels[4]),
                Phase::Review => Some(&labels[5]),
                Phase::Succeeded if body.is_empty() => Some(&labels[2]),
                _ => None,
            };
            if let Some(label) = status {
                if !body.is_empty() {
                    body.push_str("\n\n");
                }
                body.push_str(label);
            }
            if body.is_empty() {
                continue;
            }
            let index = *anchors
                .entry((task.queue_id, task.item_id, task.anchor_id))
                .or_insert_with(|| {
                    rows.push(format!("## {}", safe_text(&labels[1])));
                    rows.len() - 1
                });
            rows[index].push_str("\n\n");
            rows[index].push_str(&safe_text(&body));
            continue;
        }
        let role = match row.role.as_str() {
            "user" => labels[0].as_str(),
            "assistant" => labels[1].as_str(),
            other => other,
        };
        let body = match row.outcome {
            Some("succeeded") => labels[2].clone(),
            Some("failed") => labels[3].clone(),
            Some("cancelled") => labels[4].clone(),
            Some("unknown") => labels[5].clone(),
            _ => row
                .segments
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
        };
        rows.push(format!("## {}\n\n{}", safe_text(role), safe_text(&body)));
    }
    Ok(rows.join("\n\n"))
}
