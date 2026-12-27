//! Only the verified native operation can create a grant. The controller and
//! renderer get opaque identifiers plus a closed set of display values.
use super::*;
use crate::remote::protocol::{Operation, OperationKind};
use crate::runtime::shared::{
    Access, Reply,
    approvals::{Approval, Permit},
};

pub(super) struct Issued {
    original: Approval,
    target: QueueTarget,
    frame: Value,
    life: Option<Arc<()>>,
    reserved: bool,
}
impl Issued {
    fn matches(&self, f: &Operation) -> bool {
        let b = &f.body;
        self.frame["approvalId"] == b.approval_id
            && self.frame["sessionId"] == b.session_id
            && self.frame["digest"] == b.digest
            && self.frame["toolUseId"] == b.tool_use_id
            && self.frame["expiresAt"] == b.expires_at
            && self.frame["runId"] == b.run_id
            && self.frame["targetVersion"] == f.route.target_version
    }
}
impl Operation {
    pub(super) fn approval_ack(&self, code: &str) -> Value {
        let b = &self.body;
        let mut out = envelope("approval.ack", &self.proof, &self.route);
        let fields = json!({"browserId":b.browser_id,"requestId":b.request_id,"sessionId":b.session_id,"approvalId":b.approval_id,"runId":b.run_id,"toolUseId":b.tool_use_id,"digest":b.digest,"expiresAt":b.expires_at,"deadline":b.deadline,"decision":b.decision,"code":code});
        out.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        out
    }
}
impl Registration {
    /// Called after queue.registered, never during status construction. A
    /// heartbeat does not extend the original minute or renew a spent permit.
    pub(in crate::remote) fn issue_approval(
        &self,
        socket: Uuid,
        store: &Store,
        r: &Runtimes,
        area: Area,
    ) -> Option<Value> {
        let (target, version, receipt, session, run) = {
            let now = self.opened(socket).ok()?;
            let p = now.held(area)?;
            let (session, run) = p.permission.as_ref()?;
            if p.until.past() {
                return None;
            }
            (
                p.target,
                p.version,
                p.receipt.clone(),
                session.clone(),
                run.clone(),
            )
        };
        let original = r.project_approval(store, target, &self.scope(target), version)?;
        if original.owner.execution_id.to_string() != run {
            return None;
        }
        let mut now = self.opened(socket).ok()?;
        let p = now.held(area)?;
        if p.receipt != receipt || p.until.past() || original.until.past() {
            return None;
        }
        if let Some(old) = now.clients.approvals.get(&area)
            && old.original == original
        {
            return None;
        }
        let id = fresh_request();
        let mut frame = envelope("approval.request", &receipt.proof, &receipt.route);
        // Do not send raw call IDs, paths or a dictionary-testable hash of the input.
        let call = digest(json!([id, original.call]).to_string().as_bytes());
        let seal = digest(
            json!([
                Uuid::new_v4(),
                frame,
                id,
                session,
                original.owner,
                original.model,
                original.fingerprint
            ])
            .to_string()
            .as_bytes(),
        );
        let fields = json!({"approvalId":id,"toolUseId":call,"runId":run,"digest":seal,"sessionId":session,"expiresAt":original.expires,"tool":original.tool,"document":original.document,"bytes":original.bytes});
        frame.as_object_mut()?.extend(fields.as_object()?.clone());
        now.clients.approvals.insert(
            area,
            Issued {
                original,
                target,
                frame: frame.clone(),
                life: Some(Arc::new(())),
                reserved: false,
            },
        );
        Some(frame)
    }

    pub(in crate::remote) fn withdrawn_approval(
        &self,
        socket: Uuid,
        store: &Store,
        r: &Runtimes,
        area: Area,
    ) -> Option<Value> {
        let (target, original, version) = {
            let now = self.opened(socket).ok()?;
            let old = now.clients.approvals.get(&area)?;
            if old.reserved {
                return None;
            }
            let p = now.held(area)?;
            (old.target, old.original.clone(), p.version)
        };
        if self.confirmed(socket, target, version)
            && r.project_approval(store, target, &self.scope(target), version)
                .as_ref()
                == Some(&original)
        {
            return None;
        }
        // A local response is not a remote ACK. Report it as processed only
        // after the exact original control has a native written disposition.
        let processed = r.observe(original.owner).is_some_and(|(events,_)|events.iter().rev().any(|packet|matches!(&packet.event,
            crate::runtime::Output::Closed{request_id,resolution:crate::runtime::Resolution::Allowed|crate::runtime::Resolution::Denied} if request_id==&original.key)));
        let mut now = self.opened(socket).ok()?;
        let old = now.clients.approvals.get_mut(&area)?;
        if old.original != original || old.reserved {
            return None;
        }
        old.life = None;
        old.reserved = true;
        let mut out = old.frame.clone();
        for name in ["tool", "document", "bytes"] {
            out.as_object_mut()?.remove(name);
        }
        out["type"] = json!("approval.closed");
        out["reason"] = json!(if processed {
            "processed"
        } else if original.until.past() {
            "expired"
        } else {
            "withdrawn"
        });
        Some(out)
    }

    pub(super) fn close_approval(&self, socket: Uuid, f: &Operation) -> Result<()> {
        let mut now = self.opened(socket)?;
        let old = now
            .clients
            .approvals
            .get_mut(&f.route.chat_area)
            .filter(|v| v.matches(f))
            .ok_or(Issue::Stale)?;
        old.life = None;
        old.reserved = true;
        Ok(())
    }

    pub(super) async fn decide_approval(
        &self,
        socket: Uuid,
        store: &Store,
        r: &Runtimes,
        a: &Access,
        f: &Operation,
    ) -> Reply {
        if f.kind != OperationKind::Approval {
            return Err("STALE_TARGET");
        }
        let permit = {
            let mut now = self.opened(socket).map_err(|_| "STALE_TARGET")?;
            let held = now.held(a.target.chat_area).ok_or("STALE_TARGET")?;
            if held.target != a.target
                || held.until.past()
                || held.permission.as_ref().is_none_or(|(session, run)| {
                    *session != f.body.session_id || *run != f.body.run_id
                })
            {
                return Err("STALE_TARGET");
            }
            if !now
                .mount
                .as_ref()
                .is_some_and(|m| m.link.greeting().remote_approval)
            {
                return Err("STALE_TARGET");
            }
            let old = now
                .clients
                .approvals
                .get_mut(&a.target.chat_area)
                .filter(|v| v.target == a.target && v.matches(f))
                .ok_or("STALE_TARGET")?;
            if old.reserved || old.original.until.past() || steady() >= a.deadline {
                return Err("APPROVAL_EXPIRED");
            }
            old.reserved = true;
            Permit {
                approval: old.original.clone(),
                life: Arc::downgrade(old.life.as_ref().ok_or("STALE_TARGET")?),
                allow: f.body.decision == "allow",
                deadline_ms: f.body.deadline,
            }
        };
        let result = r.decide_approval(store, a, permit).await;
        if let Ok(mut now) = self.opened(socket)
            && let Some(old) = now
                .clients
                .approvals
                .get_mut(&a.target.chat_area)
                .filter(|v| v.matches(f))
        {
            old.life = None;
        }
        result
    }
}
