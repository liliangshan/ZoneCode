//! Project credentials for a single, validated top-level model call.
mod fetch;
pub(super) mod recovery;
pub(super) use fetch::Flight;
mod fill;
pub(super) mod reference;
use super::{Execution, Instance, Status};
use crate::{
    http_tool::{self, CREATE_NAME, LIST_NAME, UPDATE_NAME},
    providers::ModelRole,
    storage::{Queue, credentials::Fault},
};
pub(super) use fill::Fill;
pub use fill::{FillDecision, FillRequest};
use serde_json::{Value, json};
use uuid::Uuid;

pub(super) const DENIED: &str = "HTTP_CREDENTIAL_NOT_ALLOWED";

/// Work on the archive copy only, after protocol conversion. Keep the original call IDs and
/// unrelated HTTP results, not private request arguments, targets or responses.
pub(super) fn omit_from_copy(body: &mut Value) {
    fn archived(name: &Value, args: &Value) -> bool {
        let Some(name) = name.as_str() else {
            return false;
        };
        if name == http_tool::NAME
            && let Some(raw) = args.as_str()
        {
            return serde_json::from_str::<Value>(raw)
                .map_or(true, |v| http_tool::protected(name, &v));
        }
        http_tool::protected(name, args)
    }
    let mut calls = std::collections::HashSet::<String>::new();
    let key = if body["messages"].is_array() {
        "messages"
    } else {
        "input"
    };
    let Some(rows) = body.get_mut(key).and_then(Value::as_array_mut) else {
        return;
    };
    for row in rows {
        if let Some(parts) = row.get_mut("content").and_then(Value::as_array_mut) {
            for part in parts {
                if part["type"] == "tool_use" && archived(&part["name"], &part["input"]) {
                    if let Some(id) = part["id"].as_str() {
                        calls.insert(id.into());
                    }
                    part["input"] = json!({});
                } else if part["type"] == "tool_result"
                    && part["tool_use_id"]
                        .as_str()
                        .is_some_and(|id| calls.contains(id))
                {
                    part["content"] = "[redacted]".into();
                }
            }
        }
        if let Some(tools) = row.get_mut("tool_calls").and_then(Value::as_array_mut) {
            for tool in tools
                .iter_mut()
                .filter(|tool| archived(&tool["function"]["name"], &tool["function"]["arguments"]))
            {
                if let Some(id) = tool["id"].as_str() {
                    calls.insert(id.into());
                }
                tool["function"]["arguments"] = "{}".into();
            }
        }
        if row["role"] == "tool"
            && row["tool_call_id"]
                .as_str()
                .is_some_and(|id| calls.contains(id))
        {
            row["content"] = "[redacted]".into();
        }
        if row["type"] == "function_call" && archived(&row["name"], &row["arguments"]) {
            if let Some(id) = row["call_id"].as_str() {
                calls.insert(id.into());
            }
            row["arguments"] = "{}".into();
        } else if row["type"] == "function_call_output"
            && row["call_id"].as_str().is_some_and(|id| calls.contains(id))
        {
            row["output"] = "[redacted]".into();
        }
    }
}

/// Frozen when the turn is offered, not inferred from an SDK tool name or the current UI.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Claim {
    pub(super) owner: Execution,
    queue: Uuid,
    context: u64,
    item: Uuid,
    revision: u64,
    step: Option<String>,
    offered: [bool; 4],
}

impl Claim {
    fn capture(q: &Queue, owner: Execution, context: u64, role: ModelRole) -> Option<Self> {
        let row = q.items.first()?;
        let item = q.head?;
        if row["projectId"] != json!(owner.project_id)
            || row["chatArea"] != owner.chat_area.name()
            || row["queueId"] != json!(q.queue_id)
            || row["itemId"] != json!(item)
            || row["executionId"] != json!(owner.execution_id)
            || row["revision"] != row["claimedRevision"]
            || row["directOnly"] == true
            || row["autoCompacting"] == true
        {
            return None;
        }
        let step = match role {
            ModelRole::Normal if row["taskFlow"] != true && row["modelRole"].is_null() => None,
            ModelRole::TaskFlow
                if row["modelRole"] == "taskFlow"
                    && super::task_mcp::allowed(row) == Some(super::task_mcp::UPDATE) =>
            {
                let attempt = &row["flowAttempt"];
                let step = super::task_mcp::step_id(row).ok()??;
                if attempt["executionId"] != row["executionId"]
                    || attempt["stepId"] != step
                    || attempt["observed"] == "completed"
                {
                    return None;
                }
                Some(step)
            }
            _ => return None,
        };
        Some(Self {
            owner,
            queue: q.queue_id,
            context,
            item,
            revision: row["revision"].as_u64()?,
            step,
            offered: [false; 4],
        })
    }

    pub(super) fn allows(&self, name: &str) -> bool {
        match name {
            LIST_NAME => self.offered[0],
            CREATE_NAME => self.offered[1],
            http_tool::NAME => self.offered[2],
            UPDATE_NAME => self.offered[3],
            _ => false,
        }
    }

    fn matches(&self, current: Option<Self>) -> bool {
        current.is_some_and(|mut other| {
            other.offered = self.offered;
            *self == other
        })
    }

    fn role(&self) -> ModelRole {
        if self.step.is_some() {
            ModelRole::TaskFlow
        } else {
            ModelRole::Normal
        }
    }
}

impl Instance {
    pub(super) fn credential_claim(&self, owner: Execution, role: ModelRole) -> Option<Claim> {
        let q = self.queue.as_ref()?;
        if !self.matches(owner)
            || self.state.execution != Some(owner)
            || self
                .process
                .as_ref()
                .is_none_or(|process| process.queue_id != q.queue_id)
            || self.key() != (owner.project_id, owner.chat_area)
            || self.state.conversation_id != Some(q.queue_id)
            || self.state.status != Status::Running
            || self.state.recovery_pending
            || self.driver.is_none()
            || self.interrupt.is_some()
            || self.retiring
            || self.flow_closing
            || self.early_result.is_some()
        {
            return None;
        }
        Claim::capture(q, owner, self.state.context_generation, role)
    }

    pub(super) fn current_credential_claim(&self, claim: &Claim) -> bool {
        claim.matches(self.credential_claim(claim.owner, claim.role()))
    }
}

/// Only explicitly offered, implemented capabilities can be bound. The special web child
/// bypasses most ordinary filtering, but must not inherit project access either.
pub(super) fn filter(tools: &mut Vec<Value>, claim: Option<Claim>) -> Option<Claim> {
    let mut listed = false;
    let mut create = false;
    let mut update = false;
    let mut fetch = false;
    tools.retain_mut(|tool| {
        let name = tool["name"].as_str().unwrap_or_default();
        if name == http_tool::NAME {
            for path in ["/input_schema/properties", "/inputSchema/properties"] {
                if let Some(fields) = tool.pointer_mut(path).and_then(Value::as_object_mut) {
                    if claim.is_none() {
                        fields.remove("credential");
                    } else {
                        fetch |= fields.contains_key("credential");
                    }
                }
            }
            return true;
        }
        if http_tool::credential_tool(name) {
            let seen = match name {
                LIST_NAME => &mut listed,
                CREATE_NAME => &mut create,
                UPDATE_NAME => &mut update,
                _ => return false,
            };
            return claim.is_some() && !std::mem::replace(seen, true);
        }
        !name.starts_with(http_tool::PREFIX)
    });
    claim
        .filter(|_| listed || create || fetch || update)
        .map(|mut claim| {
            claim.offered = [listed, create, fetch, update];
            claim
        })
}

/// A list request can only narrow the current project. No paths, IDs supplied as authority,
/// transport fields, or caller-selected values are accepted.
fn query(input: &Value) -> Option<(&str, &str)> {
    let object = input.as_object()?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "domain" | "search"))
    {
        return None;
    }
    let domain = match object.get("domain") {
        None => "",
        Some(value) => {
            let domain = value.as_str()?;
            if domain.is_empty()
                || domain.len() > 253
                || domain.ends_with('.')
                || !domain.is_ascii()
                || !matches!(url::Host::parse(domain), Ok(host) if host.to_string().eq_ignore_ascii_case(domain))
            {
                return None;
            }
            domain
        }
    };
    let search = match object.get("search") {
        None => "",
        Some(value) => value.as_str()?,
    };
    if search.chars().count() > 1024 || search.chars().any(char::is_control) {
        return None;
    }
    Some((domain, search))
}

pub(super) fn valid_call(name: &str, input: &Value) -> bool {
    match name {
        LIST_NAME => valid(input),
        CREATE_NAME if input.get("reference").is_some() => reference::parse(input).is_some(),
        CREATE_NAME => fill::prefill(input).is_some(),
        UPDATE_NAME => reference::update(input).is_some(),
        http_tool::NAME => http_tool::credential::method(input).is_some(),
        _ => false,
    }
}

pub(super) fn valid(input: &Value) -> bool {
    query(input).is_some()
}

fn list(store: &crate::storage::Store, project: Uuid, stamp: Option<&str>, input: &Value) -> Value {
    let Some((domain, search)) = query(input) else {
        return http_tool::error(DENIED);
    };
    let mut list = match store.credential_list_at(project, stamp) {
        Ok(list) => list,
        Err(reason) => {
            let code = match reason {
                Fault::Locked => "locked",
                Fault::StaleRevision => "staleRevision",
                Fault::RestoreRequired => "restoreRequired",
                Fault::Newer => "newer",
                Fault::Damaged => "damaged",
                Fault::Foreign => "foreign",
                _ => "unavailable",
            };
            return http_tool::error(code);
        }
    };
    let word = search.trim().to_lowercase();
    list.rows.retain(|row| {
        (domain.is_empty() || domain.eq_ignore_ascii_case(&row.domain))
            && (word.is_empty()
                || [&row.fields.id, &row.fields.name, &row.fields.description]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&word)))
    });
    // The editor needs the saved input mode. It is not a model-selectable business field.
    for row in &mut list.rows {
        row.body_format = None;
    }
    let text = json!({"rows":list.rows}).to_string();
    json!({"isError":false,"content":[{"type":"text","text":text}]})
}

/// The same grant has to survive model delivery, permission, pipe flush and the callback.
/// An early callback reserves only its two return addresses, never a second copy of the input.
pub(super) struct Permit {
    claim: Claim,
    name: String,
    selected: Option<Result<(crate::storage::credentials::Selection, String), Fault>>,
    update: Option<Result<crate::storage::credentials::reference::Update, Fault>>,
    approval: Approval,
}

enum Approval {
    Fresh,
    Prompt {
        key: String,
        stamp: String,
    },
    Writing {
        key: String,
        stamp: String,
        early: Option<Reply>,
    },
    Confirmed {
        key: String,
        stamp: String,
    },
}

#[derive(Clone)]
struct Reply {
    request: String,
    rpc: Value,
}

impl Permit {
    pub(super) fn new(claim: Claim, name: &str) -> Self {
        Self {
            claim,
            name: name.to_owned(),
            selected: None,
            update: None,
            approval: Approval::Fresh,
        }
    }

    pub(super) fn cancelled_by(&self, id: &Value, rpc: bool) -> bool {
        match &self.approval {
            Approval::Fresh => false,
            Approval::Prompt { key, .. } | Approval::Confirmed { key, .. } => !rpc && *id == *key,
            Approval::Writing { key, early, .. } => {
                if rpc {
                    early.as_ref().is_some_and(|reply| *id == reply.rpc)
                } else {
                    *id == *key || early.as_ref().is_some_and(|reply| *id == reply.request)
                }
            }
        }
    }
}

impl Instance {
    /// Restrict the local prompt to the original call and to the encrypted version the user is reviewing.
    pub(super) fn prompt_credentials(
        &mut self,
        key: &str,
        id: &str,
        name: &str,
        input: &Value,
    ) -> Result<(), &'static str> {
        let permit = self.credential_permit(id, input).ok_or(DENIED)?;
        if permit.name != name || !matches!(permit.approval, Approval::Fresh) {
            return Err(DENIED);
        }
        let store = self.driver.as_ref().ok_or(DENIED)?;
        if name == CREATE_NAME
            && input.get("reference").is_some()
            && !reference::parse(input).is_some_and(|(id, fields)| {
                store.reference_current(&permit.claim.reference_owner(), id, &fields)
            })
        {
            return Err(DENIED);
        }
        let stamp = if name == UPDATE_NAME {
            let Some(Ok(update)) = &permit.update else {
                return Err(DENIED);
            };
            store
                .update_current(&permit.claim.reference_owner(), update)
                .map_err(|_| DENIED)?;
            // As with fetch, unrelated project edits do not supersede this row's authority.
            String::new()
        } else if name == http_tool::NAME {
            // Only the exact, live request may learn why it cannot be approved. A failed
            // selection is final; a later edit must not turn this denial into a grant.
            if !self.credential_queue_current(&permit.claim) {
                return Err(DENIED);
            }
            let current = match permit.selected.as_ref().ok_or(DENIED)? {
                Ok((selection, _)) => store.http_current(selection),
                Err(error) => Err(*error),
            };
            if let Err(error) = current {
                self.stream
                    .as_mut()
                    .ok_or(DENIED)?
                    .http
                    .retire_credential(id);
                return Err(fetch::reason(error));
            }
            String::new()
        } else {
            store
                .credential_stamp(permit.claim.owner.project_id)
                .map_err(|_| DENIED)?
        };
        let permit = self
            .stream
            .as_mut()
            .and_then(|s| s.http.credential_mut(id))
            .ok_or(DENIED)?;
        permit.approval = Approval::Prompt {
            key: key.into(),
            stamp,
        };
        Ok(())
    }

    fn credential_permit(&self, id: &str, input: &Value) -> Option<&Permit> {
        let stream = self.stream.as_ref()?;
        let grant = stream.credential_grant(id, input)?;
        self.current_credential_claim(&grant.claim).then_some(grant)
    }

    pub(super) fn credential_pending(&self, key: &str, id: &str, input: &Value) -> bool {
        self.credential_permit(id, input).is_some_and(|permit| {
            matches!(&permit.approval, Approval::Prompt { key: original, .. } if original == key)
        })
    }

    /// Queued approval is not permission. Enter Writing only at admission to the original pipe.
    pub(super) fn writing_credentials(&mut self, key: &str, id: &str, input: &Value) -> bool {
        if !self.credential_pending(key, id, input) {
            return false;
        }
        let Some(permit) = self.stream.as_mut().and_then(|s| s.http.credential_mut(id)) else {
            return false;
        };
        let Approval::Prompt { key, stamp } =
            std::mem::replace(&mut permit.approval, Approval::Fresh)
        else {
            return false;
        };
        permit.approval = Approval::Writing {
            key,
            stamp,
            early: None,
        };
        true
    }

    /// Called only after the control has actually been flushed and (for user decisions) checkpointed.
    pub(super) fn settle_credentials(
        &mut self,
        key: &str,
        id: &str,
        input: &Value,
        allowed: bool,
    ) -> Result<(), super::Failure> {
        let allowed = allowed && self.credential_permit(id, input).is_some();
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        let Some(permit) = stream.http.credential_mut(id) else {
            return Ok(());
        };
        let early = if let Approval::Writing {
            key: original,
            stamp,
            early,
        } = &mut permit.approval
            && original == key
        {
            let reply = early.take();
            if allowed {
                permit.approval = Approval::Confirmed {
                    key: key.into(),
                    stamp: std::mem::take(stamp),
                };
            } else {
                stream.http.retire_credential(id);
            }
            reply
        } else {
            stream.http.retire_credential(id);
            return Ok(());
        };
        if let Some(reply) = early {
            let owner = stream.owner;
            if let Some(result) = self.run_credential(id, input, &reply)
                && self.matches(owner)
                && self.interrupt.is_none()
            {
                reply.send(self, result)?;
            }
        }
        Ok(())
    }

    pub(super) fn invoke_credential(
        &mut self,
        id: &str,
        name: &str,
        input: &Value,
        event: &Value,
    ) -> Option<Value> {
        let rpc = &event["request"]["message"]["id"];
        let request = event["request_id"].as_str().unwrap_or_default();
        if request.is_empty()
            || request.len() > 1024
            || !(rpc.is_number()
                || rpc
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 1024))
            || self
                .credential_permit(id, input)
                .is_none_or(|p| p.name != name)
        {
            return Some(if name == http_tool::NAME {
                fetch::failure(DENIED, false)
            } else {
                http_tool::error(DENIED)
            });
        }
        let reply = Reply {
            request: request.to_owned(),
            rpc: rpc.clone(),
        };
        let stream = self.stream.as_mut().expect("validated execution");
        let permit = stream.http.credential_mut(id).expect("validated grant");
        if let Approval::Writing { early, .. } = &mut permit.approval {
            if early.is_some() {
                return Some(http_tool::error(DENIED));
            }
            *early = Some(reply);
            return None;
        }
        self.run_credential(id, input, &reply)
    }

    fn credential_queue_current(&self, claim: &Claim) -> bool {
        let Some(store) = self.driver.as_ref() else {
            return false;
        };
        let Ok(queue) = self.read_queue_with(store, |s| s.request_queue()) else {
            return false;
        };
        claim.matches(Claim::capture(
            &queue,
            claim.owner,
            claim.context,
            claim.role(),
        )) && queue.items[0]["state"] == "running"
            && queue.items[0]["phase"] == "written"
    }

    fn run_credential(&mut self, id: &str, input: &Value, reply: &Reply) -> Option<Value> {
        let denied = || {
            Some(if input.get("credential").is_some() {
                fetch::failure(DENIED, false)
            } else {
                http_tool::error(DENIED)
            })
        };
        let Some(permit) = self.credential_permit(id, input) else {
            return denied();
        };
        let create = permit.name == CREATE_NAME;
        let update = (permit.name == UPDATE_NAME)
            .then(|| permit.update.clone().unwrap_or(Err(Fault::InvalidRequest)));
        let fetch = permit.name == http_tool::NAME;
        let selected = permit.selected.as_ref().map(|bound| match bound {
            Ok((selection, _)) => Ok(selection.clone()),
            Err(error) => Err(*error),
        });
        let claim = permit.claim.clone();
        let (stamp, approval) = match &permit.approval {
            Approval::Fresh if self.stream.as_ref().is_some_and(|s| s.full_access) => {
                (Ok(None), None)
            }
            Approval::Confirmed { stamp, key } => (Ok(Some(stamp.clone())), Some(key.clone())),
            _ => (Err(()), None),
        };
        self.stream
            .as_mut()
            .expect("validated execution")
            .http
            .retire_credential(id);
        let Ok(stamp) = stamp else { return denied() };
        let Some(store) = self.driver.as_ref() else {
            return denied();
        };
        if !self.credential_queue_current(&claim) {
            return denied();
        }
        if fetch {
            let selected = match selected {
                Some(Ok(selection)) => selection,
                Some(Err(error)) => return Some(fetch::failure(fetch::reason(error), false)),
                None => return denied(),
            };
            return self.start_fetch(claim, id, input, reply.clone(), selected, approval);
        }
        if let Some(bound) = update {
            return Some(self.update_automatic(&claim, bound));
        }
        if create && input.get("reference").is_some() {
            return Some(self.create_automatic(&claim, input, stamp.as_deref()));
        }
        if create {
            return self.start_fill(claim, id, input, reply.clone(), stamp.as_deref());
        }
        Some(list(store, claim.owner.project_id, stamp.as_deref(), input))
    }
}
