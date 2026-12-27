//! Copies of requests in the project's `.LLSOAI/zonecode/`. The task never waits for them, and a copy
//! that cannot be written changes nothing else.
use crate::providers::{BoundRequest, Failure, ModelRole, RequestSignal};
use crate::storage::{Store, files::archive::Record};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

pub(super) struct Copies {
    /// None when this area has no project storage. Nothing is kept then.
    store: Option<Store>,
    project: Uuid,
    session: Option<Uuid>,
    compact: bool,
    child: bool,
    detail: Value,
    sent: Option<Arc<Value>>,
    reply: Option<String>,
    late: bool,
}

impl Copies {
    pub(super) fn new(
        store: Option<Store>,
        owner: crate::runtime::Execution,
        request: &BoundRequest,
        child: bool,
    ) -> Self {
        let (_, area, role, provider, model) = request.identity();
        let compact = role == ModelRole::Compaction;
        Self {
            store,
            project: owner.project_id,
            session: request.session(),
            compact,
            child,
            detail: json!({
                "area": area,
                "session": request.session(),
                "provider": provider,
                "protocol": request.protocol(),
                "model": model,
                "compaction": compact,
                "subagent": child,
            }),
            sent: None,
            reply: None,
            late: false,
        }
    }

    fn save(&self, record: impl FnOnce() -> Record + Send + 'static) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let (project, session) = (self.project, self.session);
        tokio::task::spawn_blocking(move || store.archive(project, session, record()));
    }

    /// True when the signal was only meant for these copies.
    pub(super) fn observe(&mut self, signal: &RequestSignal<'_>) -> bool {
        match signal {
            RequestSignal::Prepared(body) if self.store.is_some() => {
                // Keep credential list filters and results out of project-local diagnostic copies.
                let mut archived = (*body).clone();
                super::super::credentials::omit_from_copy(&mut archived);
                let body = Arc::new(archived);
                self.sent = Some(body.clone());
                // A subagent has a short history of its own, which would hide the one of the chat.
                if self.compact {
                    self.save(move || Record::Compact((*body).clone()));
                } else if !self.child {
                    self.save(move || Record::Latest((*body).clone()));
                }
            }
            RequestSignal::Prepared(_) => {}
            RequestSignal::Refused(text) => self.reply = Some((*text).to_owned()),
            RequestSignal::TimedOut => self.late = true,
            _ => return false,
        }
        true
    }

    /// Stopping a task is not a failure.
    pub(super) fn failed(self, error: Failure) {
        let label = match error {
            Failure::Cancelled => return,
            Failure::Http(status) => status.to_string(),
            Failure::Network if self.late => "timeout".into(),
            Failure::Network => "network".into(),
            Failure::Configuration | Failure::Credential => "configuration".into(),
            Failure::ToolUnavailable | Failure::ToolArguments | Failure::WriteTarget => {
                "tool".into()
            }
            Failure::Search => "search".into(),
            Failure::Invalid => "invalid-response".into(),
            Failure::Upstream => "upstream".into(),
            Failure::TooLarge => "too-large".into(),
        };
        let mut detail = self.detail.clone();
        detail["error"] = format!("{error:?}").into();
        // The answer is usually JSON. Keep it readable then.
        detail["response"] = self.reply.as_deref().map_or(Value::Null, |text| {
            serde_json::from_str(text).unwrap_or_else(|_| text.into())
        });
        let request = self.sent.clone();
        self.save(move || Record::Failed {
            label,
            detail,
            request: request.map(|body| (*body).clone()),
        });
    }
}
