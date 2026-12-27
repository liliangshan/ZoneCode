//! A narrow public description, never a way to supply a tool or its arguments.
use super::*;
use crate::runtime::Resolution;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Approval {
    pub owner: Execution,
    pub key: String,
    pub call: String,
    pub fingerprint: String,
    pub model: Uuid,
    pub tool: &'static str,
    pub document: &'static str,
    pub bytes: usize,
    pub expires: u64,
    pub until: Until,
}

// The opening owns the only strong handle; losing it invalidates a queued write.
pub(crate) struct Permit {
    pub approval: Approval,
    pub life: Weak<()>,
    pub allow: bool,
    pub deadline_ms: u64,
}

pub(crate) fn fingerprint(name: &str, input: &Value) -> String {
    let mut data = json!([name, input]);
    data.sort_all_objects();
    digest(data.to_string().as_bytes())
}

impl Approval {
    pub(in crate::runtime) fn eligible(&self, store: &Store, input: &Value) -> bool {
        if self.until.past()
            || !store
                .request_settings(self.owner.project_id, self.owner.chat_area, |prefs, _| {
                    Ok(prefs.policy()?.permission_mode == crate::storage::Permission::AcceptEdits)
                })
                .unwrap_or(false)
        {
            return false;
        }
        let Ok((root, _)) = store.office_root(self.owner.project_id) else {
            return false;
        };
        let path = root.join(self.document);
        let Some(raw) = input["file_path"].as_str() else {
            return false;
        };
        if raw != self.document && Some(raw) != path.to_str() {
            return false;
        }
        // Neither directory traversal, links nor an unbounded collection can be
        // expressed by the document chip. Require a single regular file.
        match std::fs::symlink_metadata(&path) {
            Ok(m) => {
                m.is_file() && !m.is_symlink() && m.len() <= 1024 * 1024 && {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        m.nlink() == 1
                    }
                    #[cfg(not(unix))]
                    {
                        self.tool == "Read"
                    }
                }
            }
            Err(e) => self.tool == "Write" && e.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

impl Runtimes {
    pub(crate) fn project_approval(
        &self,
        store: &Store,
        target: QueueTarget,
        scope: &str,
        version: u64,
    ) -> Option<Approval> {
        self.with_queue(store, target, |area, q| {
            let Some(owner) = controls::live(Binding { target, scope }, area, &q) else {
                return Ok(None);
            };
            if q.version != version
                || area.interrupt.is_some()
                || area.early_result.is_some()
                || area.flow_closing
                || area.retiring
                || area.state.recovery_pending
            {
                return Ok(None);
            }
            Ok(area.pending_approval(store, owner))
        })
        .ok()
        .flatten()
    }
    pub(crate) async fn decide_approval(&self, store: &Store, a: &Access, permit: Permit) -> Reply {
        let p = &permit.approval;
        let owner = p.owner;
        let key = p.key.clone();
        let expected = if permit.allow {
            Resolution::Allowed
        } else {
            Resolution::Denied
        };
        if self.shared_owner(store, a) != Some(owner) {
            return Err("STALE_TARGET");
        }
        let receipt = self
            .reserve_remote_decision(owner, &key, a, permit)
            .ok_or("APPROVAL_WITHDRAWN")?;
        // Once a write was admitted a lost receipt is never permission to try again.
        let Ok(Ok(saved)) = tokio::time::timeout_at(a.deadline.into(), receipt).await else {
            return Err("APPROVAL_UNKNOWN");
        };
        if saved.execution != owner
            || saved.request_id != key
            || saved.resolution != expected
            || !a.lease.live()
            || steady() >= a.deadline
        {
            return Err("APPROVAL_UNKNOWN");
        }
        Ok(json!({}))
    }
}
