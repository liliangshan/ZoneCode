//! A project owns one inventory, with two exclusive pointers. Switching changes
//! neither the transcript directory nor the queue identity of either conversation.
use super::{
    Area, Context, Draft, Error, Queue, Result, SCHEMA, Store, atomic, exists, lock, read,
    recovery::{PreparedArea, Results, history},
    sessions, transcript,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, path::PathBuf, time::UNIX_EPOCH};
use uuid::Uuid;

pub mod external;

/// Only a freshly created, still unindexed directory may be cleaned up.
struct Unpublished(PathBuf);
impl Drop for Unpublished {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Saved with the terminal queue commit, never serialized as part of the public queue view.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Continuation {
    pub generation: u64,
    pub session: Uuid,
    pub tokens: Option<u64>,
}
pub(crate) enum Settlement<'a> {
    Unadmitted {
        before: &'a str,
        published: &'a std::cell::OnceCell<String>,
    },
    Closing,
    Live,
    Continue {
        cli: Uuid,
        tokens: Option<u64>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Location {
    Original(Area),
    Saved(Uuid),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    schema_version: u32,
    project_id: Uuid,
    main: Location,
    parallel: Location,
    saved: Vec<Uuid>,
    // The pointer and its remote generation are published in the same rename.
    // A reset advances context.generation instead, including while disconnected.
    #[serde(default)]
    routes: [SlotClock; 2],
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SlotClock {
    switches: u64,
    context_at_selection: u64,
}
impl SlotClock {
    fn version(self, context: u64) -> Result<u64> {
        context
            .checked_sub(self.context_at_selection)
            .and_then(|n| n.checked_add(self.switches))
            .and_then(|n| n.checked_add(1))
            .filter(|n| *n <= 9_007_199_254_740_991)
            .ok_or(Error::InvalidData)
    }
}

impl Index {
    fn selected(&self, area: Area) -> Location {
        match area {
            Area::Main => self.main,
            Area::Parallel => self.parallel,
        }
    }
    fn locations(&self) -> impl Iterator<Item = Location> + '_ {
        [
            Location::Original(Area::Main),
            Location::Original(Area::Parallel),
        ]
        .into_iter()
        .chain(self.saved.iter().copied().map(Location::Saved))
    }
    fn owner(&self, location: Location) -> Option<Area> {
        [Area::Main, Area::Parallel]
            .into_iter()
            .find(|a| self.selected(*a) == location)
    }
    fn validate(&self, id: Uuid) -> Result<()> {
        let ids: HashSet<_> = self.saved.iter().copied().collect();
        if self.project_id != id
            || self.main == self.parallel
            || ids.len() != self.saved.len()
            || ids.contains(&Uuid::nil())
            || [self.main, self.parallel]
                .iter()
                .any(|loc| matches!(loc,Location::Saved(key) if !ids.contains(key)))
        {
            return Err(Error::InvalidData);
        }
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: Uuid,
    pub summary: String,
    pub last_modified: u64,
    pub owner: Option<Area>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restored_context: Option<bool>,
}

/// Optional display metadata belongs to the conversation, not its current area.
/// A title never participates in queue recovery, execution, or CLI history.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Title {
    schema_version: u32,
    conversation_id: Uuid,
    text: String,
}

impl Title {
    fn valid(text: &str) -> bool {
        text.encode_utf16().count() <= 120
            && !text
                .chars()
                .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    }

    fn read(dir: &std::path::Path, id: Uuid) -> Result<Option<Self>> {
        let path = dir.join("title.json");
        if !exists(&path, false)? {
            return Ok(None);
        }
        let title: Self = read(&path)?;
        if title.conversation_id != id || !Self::valid(&title.text) {
            return Err(Error::InvalidData);
        }
        Ok(Some(title))
    }
}

impl Store {
    fn session_root(&self, id: Uuid) -> Result<PathBuf> {
        let root = self.dir("sessions")?.join(id.to_string());
        if !exists(&root, true)? {
            return Err(Error::UnsafePath);
        }
        Ok(root)
    }
    fn conversation_index(&self, id: Uuid) -> Result<Index> {
        let path = self.session_root(id)?.join("conversations.json");
        if !exists(&path, false)? {
            return Ok(Index {
                schema_version: SCHEMA,
                project_id: id,
                main: Location::Original(Area::Main),
                parallel: Location::Original(Area::Parallel),
                saved: vec![],
                routes: Default::default(),
            });
        }
        let index: Index = read(&path)?;
        index.validate(id)?;
        Ok(index)
    }
    /// A slot clock survives a switch back to an earlier conversation. The opaque
    /// change ID is reproducible after a crash without sending the local queue ID.
    pub(crate) fn office_slot(&self, id: Uuid, area: Area) -> Result<(u64, String)> {
        let _gate = lock(&self.projects)?;
        let index = self.conversation_index(id)?;
        let loc = index.selected(area);
        let context: Context = read(&self.conversation_dir(id, loc)?.join("context.json"))?;
        let version =
            index.routes[usize::from(area == Area::Parallel)].version(context.generation)?;
        let change = super::digest(
            &serde_json::to_vec(&(id, area, version, loc, context.generation))
                .map_err(|_| Error::InvalidData)?,
        );
        Ok((version, change))
    }

    pub(super) fn location(&self, id: Uuid, area: Area) -> Result<Location> {
        Ok(self.conversation_index(id)?.selected(area))
    }
    pub(super) fn conversation_dir(&self, id: Uuid, loc: Location) -> Result<PathBuf> {
        let path = self.session_root(id)?.join(match loc {
            Location::Original(a) => a.name().into(),
            Location::Saved(key) => format!("chat-{key}"),
        });
        if !exists(&path, true)? {
            return Err(Error::UnsafePath);
        }
        Ok(path)
    }
    pub(super) fn history_locations(&self, id: Uuid) -> Result<Vec<Location>> {
        Ok(self.conversation_index(id)?.locations().collect())
    }
    /// A history cache miss must not index a visible but unconfirmed replacement.
    /// Freeze selection before taking the writer, in the same order as choose_conversation.
    pub(super) fn history_queue(&self, id: Uuid, loc: Location) -> Result<Queue> {
        let _gate = lock(&self.projects)?;
        let writer = self
            .conversation_index(id)?
            .owner(loc)
            .map(|area| self.session_writer(id, area))
            .transpose()?;
        let guard = writer.as_ref().map(|w| lock(w)).transpose()?;
        if guard.as_ref().is_some_and(|w| w.uncertain.is_some()) {
            return Err(Error::DurabilityUncertain);
        }
        self.conversation_queue(id, loc)
    }
    pub(super) fn conversation_queue(&self, id: Uuid, loc: Location) -> Result<Queue> {
        let q: Queue = read(&self.conversation_dir(id, loc)?.join("queue.json"))?;
        if q.queue_id.is_nil() || matches!(loc,Location::Saved(key) if key!=q.queue_id) {
            return Err(Error::InvalidReference);
        }
        Ok(q)
    }
    /// Read only this application's own project inventory; never enumerate a user's external CLI home.
    pub fn conversations(&self, id: Uuid) -> Result<Vec<Conversation>> {
        self.conversation_rows(id, false)
    }

    /// The sidebar needs at most two rows, even in a project with years of history.
    pub fn conversation_rows(&self, id: Uuid, selected_only: bool) -> Result<Vec<Conversation>> {
        let index = {
            let _gate = lock(&self.projects)?;
            self.recovery_project(id)?
                .filter(|p| !p.removed)
                .ok_or(Error::UnknownProject)?;
            self.conversation_index(id)?
        };
        let mut ids = HashSet::new();
        let mut rows = Vec::new();
        for loc in index.locations() {
            if selected_only && index.owner(loc).is_none() {
                continue;
            }
            let key = match loc {
                Location::Original(_) => self.conversation_queue(id, loc)?.queue_id,
                Location::Saved(key) => key,
            };
            if !ids.insert(key) {
                return Err(Error::InvalidData);
            }
            let dir = self.conversation_dir(id, loc)?;
            let path = dir.join("messages.jsonl");
            let snapshot = transcript::snapshot(&path)?;
            let last_modified = fs::metadata(&path)?
                .modified()?
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            // A damaged optional label cannot hide an otherwise readable chat.
            let summary = match Title::read(&dir, key).ok().flatten() {
                Some(title) if !title.text.is_empty() => title.text,
                _ => transcript::summary(snapshot)?,
            };
            rows.push(Conversation {
                id: key,
                summary,
                last_modified,
                owner: index.owner(loc),
                restored_context: external::origin(&dir).ok().flatten().map(|o| o.resumed),
            });
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.last_modified));
        Ok(rows)
    }

    /// Serialize title publication with selection. Never create or touch a transcript,
    /// mutate a queue or use a caller-provided filesystem path for a display edit.
    pub(crate) fn save_conversation_title(
        &self,
        id: Uuid,
        area: Area,
        expected: Uuid,
        text: &str,
    ) -> Result<String> {
        if !Title::valid(text) {
            return Err(Error::InvalidName);
        }
        let title = Title {
            schema_version: SCHEMA,
            conversation_id: expected,
            text: text.trim().to_owned(),
        };
        let _gate = lock(&self.projects)?;
        self.recovery_project(id)?
            .filter(|p| !p.removed)
            .ok_or(Error::UnknownProject)?;
        let loc = self.location(id, area)?;
        let writer = self.session_writer(id, area)?;
        let _guard = lock(&writer)?;
        if self.conversation_queue(id, loc)?.queue_id != expected {
            return Err(Error::StaleRevision);
        }
        let dir = self.conversation_dir(id, loc)?;
        let path = dir.join("title.json");
        let previous = Title::read(&dir, expected)?;
        let summary = if title.text.is_empty() {
            transcript::summary(transcript::snapshot(&dir.join("messages.jsonl"))?)?
        } else {
            title.text.clone()
        };
        if previous.is_some() {
            atomic::write(&path, &title)?;
        } else if !title.text.is_empty() {
            atomic::json(&path, &title)?.create()?;
        }
        Ok(summary)
    }

    /// Registry and slot locks are held by the caller. Only publication of the
    /// index transfers ownership. An earlier failure (even a directory sync in
    /// a new, unselected conversation) leaves the original selection intact.
    #[cfg(test)]
    pub(crate) fn choose_conversation(
        &self,
        prior: &PreparedArea,
        wanted: Option<Uuid>,
    ) -> Result<(PreparedArea, bool)> {
        self.select_conversation(prior, wanted, None)
    }

    pub(crate) fn select_conversation(
        &self,
        prior: &PreparedArea,
        wanted: Option<Uuid>,
        import: Option<&external::Import>,
    ) -> Result<(PreparedArea, bool)> {
        let id = prior.project_id;
        let area = prior.chat_area;
        let _gate = lock(&self.projects)?;
        let project = self
            .recovery_project(id)?
            .filter(|p| !p.removed && p.path == prior.cwd)
            .ok_or(Error::InvalidReference)?;
        let prefs = match area {
            Area::Main => project.main,
            Area::Parallel => project.parallel,
        };
        self.check_selection(&prefs)?;
        let session = self.session(id, area)?;
        let writer = self.session_writer(id, area)?;
        let mut checkpoint = lock(&writer)?;
        session.before_switch(&mut checkpoint, prior.queue_id)?;
        let mut index = self.conversation_index(id)?;
        let root = self.session_root(id)?;
        let active = self.conversation_queue(id, index.selected(area))?;
        if active.queue_id != prior.queue_id {
            return Err(Error::StaleRevision);
        }
        let idle =
            |q: &Queue| q.head.is_none() && q.items.is_empty() && q.pending_reports.is_empty();
        if !idle(&active) {
            return Err(Error::ProjectBusy);
        }
        if let Some(from) = import {
            if wanted.is_some()
                || from.project != id
                || from.cwd != prior.cwd
                || self.imported_keys(id, &index)?.contains(&from.key)
            {
                return Err(Error::StaleRevision);
            }
            if active
                .paused
                .as_deref()
                .is_some_and(|reason| matches!(reason, "unknown" | "review"))
            {
                return Err(Error::ProjectBusy);
            }
        }
        let mut uncommitted = None;
        let loc = if let Some(key) = wanted {
            let mut found = None;
            for loc in index.locations() {
                let matches = match loc {
                    Location::Saved(saved) => saved == key,
                    Location::Original(_) => self.conversation_queue(id, loc)?.queue_id == key,
                };
                if matches && found.replace(loc).is_some() {
                    return Err(Error::InvalidData);
                }
            }
            let loc = found.ok_or(Error::InvalidReference)?;
            if index.owner(loc).is_some() {
                return Err(Error::InUse);
            }
            loc
        } else {
            let key = Uuid::new_v4();
            let name = format!("chat-{key}");
            if exists(&root.join(&name), true)? {
                return Err(Error::InvalidData);
            }
            if import.is_some() {
                let path = root.join(&name);
                let mut builder = fs::DirBuilder::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                builder.create(&path)?;
                uncommitted = Some(Unpublished(path));
                atomic::sync_dir(&root)?;
            }
            sessions::initialize_at(&root, &name, key)?;
            if let Some(from) = import {
                from.install(&root.join(&name), key)?;
            }
            index.saved.push(key);
            Location::Saved(key)
        };
        let dir = self.conversation_dir(id, loc)?;
        let q = self.conversation_queue(id, loc)?;
        if !idle(&q) {
            return Err(Error::ProjectBusy);
        }
        let context: Context = read(&dir.join("context.json"))?;
        if let Some(resume) = context.resume_id.as_ref() {
            Uuid::parse_str(resume).map_err(|_| Error::InvalidData)?;
        }
        let _: Draft = read(&dir.join("draft.json"))?;
        let results = Results::read(&q, id, area)?;
        history::rebuild(transcript::snapshot(&dir.join("messages.jsonl"))?, &results)?;
        let clock = &mut index.routes[usize::from(area == Area::Parallel)];
        *clock = SlotClock {
            switches: clock.version(prior.context.generation)?,
            context_at_selection: context.generation,
        };
        clock.version(context.generation)?;
        match area {
            Area::Main => index.main = loc,
            Area::Parallel => index.parallel = loc,
        }
        index.validate(id)?;
        let path = root.join("conversations.json");
        let staged = atomic::json(&path, &index)?;
        let publish = if exists(&path, false)? {
            staged.replace()
        } else {
            staged.create()
        };
        let uncertain = match publish {
            Ok(()) => false,
            Err(Error::DurabilityUncertain) => true,
            Err(error) => return Err(error),
        };
        // Even a late sync failure can leave the new selection visible.
        if let Some(mut directory) = uncommitted {
            directory.0.clear();
        }
        *checkpoint = Default::default();
        let prepared = PreparedArea {
            project_id: id,
            chat_area: area,
            cwd: project.path,
            preferences: prefs,
            context,
            queue_id: q.queue_id,
            queue_version: q.version,
            claim_generation: None, // Only an idle conversation may be selected.
            paused: q.paused,
        };
        Ok((prepared, uncertain))
    }
}
