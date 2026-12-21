//! A process-local diagnostic ring. No free-form strings or IPC-provided records enter it.
use super::{Area, Error, Result};
use serde::Serialize;
use std::{
    collections::VecDeque,
    io::Write,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::SystemTime,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Ready,
    CliError,
    Question,
    Authorization,
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
    NotificationError,
    TodoSaveError,
}

/// Deliberately exclude the destination, task identity, PID, names, paths and error details from exports.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    at: u64,
    chat_area: Area,
    pub kind: Kind,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub project_id: Uuid,
    pub chat_area: Area,
    pub execution_id: Uuid,
    pub kind: Kind,
}

#[derive(Default)]
struct Inner {
    rows: VecDeque<Entry>,
    sink: Option<mpsc::Sender<Notice>>,
    enabled: [bool; 3],
}

#[derive(Clone, Default)]
pub struct Journal(Arc<Mutex<Inner>>);

impl Journal {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A single native owner, independent of the mounted chat or the window's visibility.
    pub fn subscribe(&self) -> mpsc::Receiver<Notice> {
        let (tx, rx) = mpsc::channel();
        self.inner().sink = Some(tx);
        rx
    }

    pub fn configure(&self, finished: bool, question: bool, authorization: bool) {
        self.inner().enabled = [finished, question, authorization];
    }

    /// Invoke only at a new, committed transition, not on history reads or repeated stream subscriptions.
    pub fn record(&self, project_id: Uuid, chat_area: Area, execution: Option<Uuid>, kind: Kind) {
        let mut inner = self.inner();
        let at = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if inner.rows.len() >= 256 {
            inner.rows.pop_front();
        }
        inner.rows.push_back(Entry {
            at,
            chat_area,
            kind,
        });
        let enabled = match kind {
            Kind::Question => inner.enabled[1],
            Kind::Authorization => inner.enabled[2],
            Kind::Succeeded | Kind::Failed | Kind::Cancelled | Kind::Unknown => inner.enabled[0],
            _ => false,
        };
        if enabled && let (Some(execution_id), Some(tx)) = (execution, &inner.sink) {
            let _ = tx.send(Notice {
                project_id,
                chat_area,
                execution_id,
                kind,
            });
        }
    }

    pub fn rows(&self) -> Vec<Entry> {
        self.inner().rows.iter().rev().copied().collect()
    }
    pub fn clear(&self) {
        self.inner().rows.clear();
    }

    /// Require a new text file. Never allow a save dialog to overwrite a transcript, config or project file.
    pub fn export(&self, path: &Path) -> Result<()> {
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("txt"))
        {
            return Err(Error::InvalidData);
        }
        let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or(Error::UnsafePath)?)?;
        for row in self.rows() {
            serde_json::to_writer(&mut file, &row).map_err(|_| Error::Io)?;
            file.write_all(b"\n")?;
        }
        file.as_file().sync_all()?;
        file.persist_noclobber(path)
            .map_err(|e| Error::from(e.error))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;
    #[test]
    fn independent_preferences_and_safe_clear() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("profile")).unwrap();
        let folder = root.path().join("private-project");
        std::fs::create_dir(&folder).unwrap();
        let id = store.register(&folder).unwrap().project_id;
        let session = store.session(id, Area::Parallel).unwrap();
        session
            .save_draft(0, "private draft".into(), vec![])
            .unwrap();
        session
            .append(&[crate::storage::Event {
                sequence: 1,
                message_id: "sample".into(),
                segment_id: None,
                request_trace: None,
                image_result: None,
                usage: None,
                created_at: 1,
                role: "user".into(),
                text: "private chat".into(),
                result_id: None,
                attachments: vec![],
            }])
            .unwrap();
        let journal = &store.activity;
        let rx = journal.subscribe();
        let execution = Uuid::new_v4();
        for (i, kind) in [Kind::Succeeded, Kind::Question, Kind::Authorization]
            .into_iter()
            .enumerate()
        {
            journal.configure(i == 0, i == 1, i == 2);
            for event in [Kind::Succeeded, Kind::Question, Kind::Authorization] {
                journal.record(id, Area::Parallel, Some(execution), event);
            }
            let notice = rx.try_recv().unwrap();
            assert_eq!(
                (
                    notice.project_id,
                    notice.chat_area,
                    notice.execution_id,
                    notice.kind
                ),
                (id, Area::Parallel, execution, kind)
            );
            assert!(rx.try_recv().is_err());
        }
        for _ in 0..300 {
            journal.record(id, Area::Main, None, Kind::CliError);
        }
        let file = root.path().join("safe.txt");
        journal.export(&file).unwrap();
        assert!(journal.export(&file).is_err());
        let text = std::fs::read_to_string(file).unwrap();
        assert_eq!(text.lines().count(), 256);
        for line in text.lines() {
            let v: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(v.as_object().unwrap().len(), 3);
            assert!(v["at"].is_u64());
            assert_eq!(v["chatArea"], "main");
            assert_eq!(v["kind"], "cliError");
        }
        journal.clear();
        assert!(journal.rows().is_empty());
        assert_eq!(session.draft().unwrap().text, "private draft");
        let mut chat = Vec::new();
        session.visit_events(|event| chat.push(event.text)).unwrap();
        assert_eq!(chat, ["private chat"]);
    }
}
