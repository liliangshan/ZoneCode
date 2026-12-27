//! One-shot native controls. The live process owns arguments; the durable index contains no question,
//! answer, path or tool input. A restarted process can review an interruption but cannot reuse consent.
use super::{
    Execution, Failure, HashMap, HashSet, Instance, Output, Runtimes, Status, Stream, Value, id,
    json, locked,
};
use crate::browser_tool::{
    UPLOAD_NAME,
    upload::{self, Consent},
};
use crate::runtime::shared::{
    Access, Lease, Until,
    approvals::{Approval, Permit},
    steady,
};

enum Authority<'a> {
    Local,
    RemoteQuestion(&'a Access),
    RemoteApproval(&'a Access, Permit),
}
use crate::storage::{Error, digest};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

/// Positional binding preserves punctuation and duplicate-looking option labels without splitting text.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuestionReply {
    pub index: usize,
    pub choices: Vec<usize>,
    #[serde(default)]
    pub custom: String,
}

/// Only the original question may receive answers. Permission grants never accept replacement arguments.
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum ControlDecision {
    Answer { answers: HashMap<String, String> },
    Respond { replies: Vec<QuestionReply> },
    Allow,
    Deny,
    Cancel,
}

/// A response category describes one control, never the terminal outcome of the queue item.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Resolution {
    Single,
    Multiple,
    Custom,
    Mixed,
    Allowed,
    Denied,
    Cancelled,
    Withdrawn,
    Expired,
}

/// Only the original writer can issue this receipt after flushing and checkpointing a response.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlReceipt {
    pub execution: Execution,
    pub request_id: String,
    pub resolution: Resolution,
}

/// The sender reserves an answer once, even if its invoking window disappears before acknowledgement.
pub(super) struct Pending {
    pub(super) name: String,
    tool_id: Option<String>,
    input: Value,
    flight: Option<Flight>,
    // The original prompt starts this clock, not a reconnect or heartbeat.
    approval_window: Option<(u64, Until)>,
}

/// Remote answers still belong to their original viewer until the pipe writer admits them.
/// A local decision never borrows the currently installed shared lease.
struct AnswerGrant {
    lease: Lease,
    deadline: std::time::Instant,
    queue: uuid::Uuid,
    item: uuid::Uuid,
    revision: u64,
    permit: Option<Permit>,
}
impl AnswerGrant {
    fn permits(&self, area: &Instance, owner: Execution) -> bool {
        if area.retiring || area.flow_closing || area.state.recovery_pending {
            return false;
        }
        let Some(store) = &area.driver else {
            return false;
        };
        let Ok(q) = area.read_queue_with(store, |s| s.request_queue()) else {
            return false;
        };
        q.queue_id == self.queue
            && q.head == Some(self.item)
            && q.items
                .first()
                .is_some_and(|head| head["revision"] == self.revision)
            && self.permit.as_ref().is_none_or(|permit| {
                let p = &permit.approval;
                let hash = digest(p.key.as_bytes());
                permit.life.strong_count() > 0
                    && area.early_result.is_none()
                    && p.owner == owner
                    && area
                        .stream
                        .as_ref()
                        .and_then(|stream| stream.approval(store, &p.key, true))
                        .as_ref()
                        == Some(p)
                    && q.submissions
                        .iter()
                        .filter(|s| {
                            s["itemId"] == self.item.to_string() && s["execution"] == json!(owner)
                        })
                        .filter_map(|s| s["controls"].as_array())
                        .flatten()
                        .filter(|r| {
                            r["requestHash"] == hash
                                && r["state"] == "pending"
                                && r["kind"] == "permission"
                        })
                        .count()
                        == 1
                    && permit.life.strong_count() > 0
                    && std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .is_ok_and(|t| t.as_millis() < u128::from(permit.deadline_ms))
                    && !p.until.past()
            })
            && self.lease.confirms_run(area, &q, owner)
            && steady() < self.deadline
    }
}
enum Flight {
    User(
        Resolution,
        oneshot::Sender<ControlReceipt>,
        Option<AnswerGrant>,
    ),
    Automatic(Resolution),
}

impl Pending {
    pub(super) fn automatic(&self) -> bool {
        matches!(self.flight, Some(Flight::Automatic(_)))
    }
}

/// Reject ambiguous question keys before publishing the modal. Never reinterpret a malformed question as a grant.
fn valid_questions(input: &Value) -> bool {
    let Some(questions) = input["questions"].as_array() else {
        return false;
    };
    let mut keys = HashSet::new();
    (1..=32).contains(&questions.len())
        && questions.iter().all(|q| {
            let Some(key) = q["question"].as_str() else {
                return false;
            };
            let mut labels = HashSet::new();
            !key.trim().is_empty()
                && key.len() <= 16384
                && keys.insert(key)
                && q.get("multiSelect").is_none_or(Value::is_boolean)
                && q.get("options").is_none_or(|v| {
                    v.as_array().is_some_and(|options| {
                        options.len() <= 128
                            && options.iter().all(|option| {
                                option["label"].as_str().is_some_and(|label| {
                                    !label.trim().is_empty()
                                        && label.len() <= 16384
                                        && labels.insert(label)
                                })
                            })
                    })
                })
        })
}

impl Pending {
    /// Resolve option indices against the captured input and bind each free-form reply to exactly one question.
    fn answers(&self, replies: Vec<QuestionReply>) -> Option<(Resolution, Value)> {
        let questions = self.input["questions"].as_array()?;
        if replies.len() != questions.len() {
            return None;
        }
        let mut answers = serde_json::Map::new();
        let mut category = None;
        for (index, reply) in replies.into_iter().enumerate() {
            let q = &questions[index];
            let multiple = q["multiSelect"] == true;
            if reply.index != index
                || (!multiple && reply.choices.len() > 1)
                || reply.choices.len() > 128
            {
                return None;
            }
            let mut selected = HashSet::new();
            let mut values = Vec::new();
            for choice in reply.choices {
                if !selected.insert(choice) {
                    return None;
                }
                values.push(q["options"].get(choice)?["label"].as_str()?);
            }
            let custom = reply.custom.trim();
            let mut value = values.join(", ");
            let kind = if !custom.is_empty() {
                if !value.is_empty() {
                    value.push('\n');
                }
                value.push_str(custom);
                Resolution::Custom
            } else if multiple {
                Resolution::Multiple
            } else {
                Resolution::Single
            };
            if value.is_empty() || value.len() > 65536 {
                return None;
            }
            category = Some(if category.is_some_and(|old| old != kind) {
                Resolution::Mixed
            } else {
                kind
            });
            answers.insert(q["question"].as_str()?.to_owned(), Value::String(value));
        }
        let mut input = self.input.clone();
        input["answers"] = Value::Object(answers);
        Some((category?, json!({"behavior":"allow","updatedInput":input})))
    }

    /// Preserve the old single-choice wire shape only for an exact label of every original question.
    fn response(&self, decision: ControlDecision) -> Option<(Resolution, Value)> {
        let question = self.name == "AskUserQuestion";
        match decision {
            ControlDecision::Allow if !question => Some((
                Resolution::Allowed,
                json!({"behavior":"allow","updatedInput":self.input}),
            )),
            ControlDecision::Deny => Some((
                Resolution::Denied,
                json!({"behavior":"deny","message":"Declined by user"}),
            )),
            ControlDecision::Cancel => Some((
                Resolution::Cancelled,
                json!({"behavior":"deny","message":"Cancelled by user"}),
            )),
            ControlDecision::Respond { replies } if question => self.answers(replies),
            ControlDecision::Answer { answers } if question => {
                let questions = self.input["questions"].as_array()?;
                if questions.len() != answers.len() {
                    return None;
                }
                let mut replies = Vec::new();
                for (index, q) in questions.iter().enumerate() {
                    let value = answers.get(q["question"].as_str()?)?;
                    let choice = q["options"]
                        .as_array()?
                        .iter()
                        .position(|opt| opt["label"] == value.as_str())?;
                    replies.push(QuestionReply {
                        index,
                        choices: vec![choice],
                        custom: String::new(),
                    });
                }
                self.answers(replies)
            }
            _ => None,
        }
    }
}

impl Stream {
    // Do not approximate a shell command, an arbitrary path, or a tool offered
    // by a plug-in with a generic "allow" button. A single, named top-level
    // project document is the entire scope the remote UI can describe.
    fn approval(
        &self,
        store: &crate::storage::Store,
        key: &str,
        reserved: bool,
    ) -> Option<Approval> {
        let pending = self.controls.get(key)?;
        if self.full_access
            || self.fill.is_some()
            || self.controls.len() != 1
            || pending.flight.is_some() != reserved
        {
            return None;
        }
        let call = pending.tool_id.as_deref()?;
        let (model, original) = self.remote_calls.get(call)?;
        if !self.current_call(call, *model) {
            return None;
        }
        let input = &pending.input;
        let (tool, bytes) = match pending.name.as_str() {
            "Read" if input.as_object()?.len() == 1 => ("Read", 0),
            "Write" if input.as_object()?.len() == 2 => ("Write", input["content"].as_str()?.len()),
            _ => return None,
        };
        if bytes > 65536 {
            return None;
        }
        let document = match std::path::Path::new(input["file_path"].as_str()?)
            .file_name()?
            .to_str()?
        {
            "README.md" => "README.md",
            "CHANGELOG.md" => "CHANGELOG.md",
            "NOTES.md" => "NOTES.md",
            _ => return None,
        };
        let fingerprint = crate::runtime::shared::approvals::fingerprint(tool, input);
        if *original != fingerprint {
            return None;
        }
        let (expires, until) = pending.approval_window?;
        let p = Approval {
            owner: self.owner,
            key: key.to_owned(),
            call: call.to_owned(),
            model: *model,
            fingerprint,
            tool,
            document,
            bytes,
            expires,
            until,
        };
        p.eligible(store, input).then_some(p)
    }

    /// Only an outstanding, unanswered prompt can request cancellation of its enclosing turn.
    pub(super) fn can_stop_from(&self, key: &str) -> bool {
        self.controls
            .get(key)
            .is_some_and(|pending| pending.flight.is_none())
    }

    /// The user has allowed this upload. The CLI can react to the answer before it is recorded as written.
    pub(in crate::runtime) fn approved_upload(&mut self, call: &str) -> bool {
        self.http.approved(call)
            || self.controls.values().any(|pending| {
                pending.name == UPLOAD_NAME
                    && pending.tool_id.as_deref() == Some(call)
                    && matches!(pending.flight, Some(Flight::User(Resolution::Allowed, ..)))
            })
    }

    /// Block an early terminal until every reserved reply has passed the pipe's flush barrier.
    pub(in crate::runtime) fn has_reply_in_flight(&self) -> bool {
        self.controls
            .values()
            .any(|pending| pending.flight.is_some())
    }
}

impl Instance {
    /// Update only the exact head's submission entry. The hashed request ID cannot restore a permission.
    /// Legacy test-only manual claims have no driver or submission index and use the stream journal alone.
    fn checkpoint_control(
        &mut self,
        request: &str,
        resolution: Option<Resolution>,
        question: bool,
    ) -> Result<(), Failure> {
        let Some(store) = self.driver.clone() else {
            return Ok(());
        };
        let owner = self.stream.as_ref().ok_or(Failure::Protocol)?.owner;
        // A close gate blocks new work. It must not prevent recording the
        // disposition of a permission already bound to this exact claim.
        let mut q = if self.flow_closing && resolution.is_some() {
            store
                .session(owner.project_id, owner.chat_area)
                .and_then(|s| s.queue())
        } else {
            self.read_queue(&store)
        }
        .map_err(|_| Failure::Preparation)?;
        if self
            .queue
            .as_ref()
            .is_none_or(|old| old.queue_id != q.queue_id)
            || q.version < self.state.queue_version
        {
            return Err(Failure::Preparation);
        }
        let item = q.items.first().ok_or(Failure::Protocol)?;
        if q.head.is_none_or(|head| item["itemId"] != head.to_string())
            || item["executionId"] != owner.execution_id.to_string()
            || item["revision"] != item["claimedRevision"]
        {
            return Err(Failure::Protocol);
        }
        let row = q
            .submissions
            .iter_mut()
            .find(|s| s["itemId"] == item["itemId"] && s["execution"] == json!(owner))
            .ok_or(Failure::Protocol)?;
        if row.get("controls").is_none() {
            row["controls"] = json!([]);
        }
        let records = row["controls"].as_array_mut().ok_or(Failure::Protocol)?;
        let key = digest(request.as_bytes());
        let can_add = records.len() < 1024;
        let found = records.iter_mut().find(|r| r["requestHash"] == key);
        match (resolution,found) {
            (None,None) if can_add => records.push(json!({"requestHash":key,"kind":if question {"question"} else {"permission"},"state":"pending"})),
            (Some(kind),Some(record)) if record["state"]=="pending" => record["state"]=json!(kind),
            _ => return Err(Failure::Protocol),
        }
        self.commit(&store, &mut q)
            .map_err(|_: Error| Failure::Preparation)?;
        if resolution.is_none() {
            use crate::storage::activity::Kind;
            store.activity.record(
                owner.project_id,
                owner.chat_area,
                Some(owner.execution_id),
                if question {
                    Kind::Question
                } else {
                    Kind::Authorization
                },
            );
        }
        Ok(())
    }

    /// Only top-level controls from the bound child are actionable. Never publish before saving pending metadata.
    pub(in crate::runtime) fn receive_control(&mut self, event: &Value) -> Result<(), Failure> {
        use crate::providers::images::{self, EDIT, GENERATE, PREFIX};
        let request_id = id(&event["request_id"])?.to_owned();
        let request = &event["request"];
        let paid = matches!(
            request["tool_name"]
                .as_str()
                .and_then(|n| n.strip_prefix(PREFIX)),
            Some(GENERATE | EDIT)
        );
        // Reject foreign image controls before they can reserve a real control ID
        // or open a permission dialog for a different model request.
        // A cancellation names only the pending request. Check its routing
        // before it can revoke a permission or reserve another control's ID.
        let external = request["tool_name"].as_str().is_some_and(crate::mcp::owns);
        let credential = request["tool_name"].as_str().is_some_and(|name| {
            crate::http_tool::protected(name, &request["input"])
                || (name.starts_with(crate::http_tool::PREFIX) && name != crate::http_tool::NAME)
        });
        if (paid || external || credential || event["type"] == "control_cancel_request")
            && !self.owns_callback(event)
        {
            return Ok(());
        }
        if event["type"] == "control_cancel_request" {
            self.withdraw_fill(&event["request_id"], false);
        }
        let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
        if event["type"] == "control_cancel_request" {
            stream.seen.insert(request_id.clone());
            stream.withdraw_external(|call| call.request == request_id);
            stream.http.withdraw(&event["request_id"], None);
            if !stream.controls.contains_key(&request_id) {
                return Ok(());
            }
            return self.close_control(request_id, Resolution::Withdrawn);
        }
        if self.interrupt.is_some() || !stream.seen.insert(request_id.clone()) {
            return Ok(());
        }
        let name = id(&event["request"]["tool_name"])?.to_owned();
        let input = event["request"]["input"].clone();
        let question = name == "AskUserQuestion";
        if !input.is_object()
            || (question && !valid_questions(&input))
            || stream.controls.len() >= 32
        {
            return Err(Failure::Protocol);
        }
        // A CLI can still request a decision for an SDK tool in bypass mode.
        // Do not synthesize a user answer or grant unrelated MCP tools.
        let tool_id = request["tool_use_id"].as_str();
        let refusal = if credential {
            tool_id
                .filter(|_| crate::http_tool::protected(&name, &input))
                .ok_or(crate::runtime::credentials::DENIED)
                .and_then(|id| self.prompt_credentials(&request_id, id, &name, &input))
                .err()
        } else {
            (paid && !tool_id.is_some_and(|call| stream.matches_image_call(call, &name, &input)))
                .then_some("IMAGE_NOT_AUTHORIZED")
        };
        let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
        if refusal.is_some() || (paid && self.flow_closing) {
            if paid
                && refusal.is_none()
                && let Some(call) = tool_id
            {
                stream.image_grants.remove(call);
            }
            // A stale or inconsistent permission prompt is not a user decision.
            // Fail closed rather than leaving the SDK waiting on an invisible prompt.
            let reason = refusal.unwrap_or("IMAGE_NOT_AUTHORIZED");
            let frame = json!({"type":"control_response","response":{"request_id":request_id,
                "subtype":"success","response":{"behavior":"deny","message":reason}}});
            self.process
                .as_ref()
                .ok_or(Failure::Exited)?
                .respond(stream.owner, frame)?;
            stream.controls.insert(
                request_id,
                Pending {
                    approval_window: None,
                    name,
                    tool_id: None,
                    input: Value::Null,
                    flight: Some(Flight::Automatic(Resolution::Denied)),
                },
            );
            return Ok(());
        }
        if stream.full_access
            && self.image_binding.is_some()
            && self.state.status == Status::Running
            && event["parent_tool_use_id"].is_null()
            && event["request"]["parent_tool_use_id"].is_null()
            && name
                .strip_prefix(PREFIX)
                .is_some_and(|n| images::is_query(n) || matches!(n, GENERATE | EDIT))
            && let Some(call) = tool_id
            && !stream.results.contains(call)
            && !stream.ambiguous_tool(call)
            && stream.events.iter().rev().any(|p| {
                matches!(&p.event,
                Output::Tool {id, name: original, input: Some(args), ..}
                if id == call && original == &name && args == &input)
            })
        {
            let frame = json!({"type":"control_response","response":{"request_id":request_id,
                "subtype":"success","response":{"behavior":"allow","updatedInput":input}}});
            self.process
                .as_ref()
                .ok_or(Failure::Exited)?
                .respond(stream.owner, frame)?;
            stream.controls.insert(
                request_id,
                Pending {
                    approval_window: None,
                    name,
                    tool_id: Some(call.to_owned()),
                    input,
                    flight: Some(Flight::Automatic(Resolution::Allowed)),
                },
            );
            return Ok(());
        }
        // The user decided when saving the tool. There is no dialog in either access mode,
        // but only the exact call of the current answer is let through.
        if external {
            let call = tool_id
                .filter(|id| !self.flow_closing && stream.matches_external(id, &name, &input));
            let (resolution, answer) = match call {
                Some(_) => (
                    Resolution::Allowed,
                    json!({"behavior":"allow","updatedInput":input}),
                ),
                None => (
                    Resolution::Denied,
                    json!({"behavior":"deny","message":crate::mcp::UNAVAILABLE}),
                ),
            };
            let tool_id = call.map(str::to_owned);
            let frame = json!({"type":"control_response","response":{"request_id":request_id,
                "subtype":"success","response":answer}});
            self.process
                .as_ref()
                .ok_or(Failure::Exited)?
                .respond(stream.owner, frame)?;
            stream.controls.insert(
                request_id,
                Pending {
                    approval_window: None,
                    name,
                    tool_id,
                    input,
                    flight: Some(Flight::Automatic(resolution)),
                },
            );
            return Ok(());
        }
        // Some checks of the CLI, such as the one for `rm`, ask even with full access. The user has
        // already answered that by choosing it. Questions still wait, and paid calls keep their own rule.
        // An upload asks in both access modes, and the settings say when the user is needed.
        let consent = (name == UPLOAD_NAME).then(|| match &self.driver {
            Some(store) => upload::consent(store, stream.owner.project_id, &input),
            None => Consent::User,
        });
        let automatic = match consent {
            None | Some(Consent::Access) => stream.full_access,
            Some(consent) => consent == Consent::Given,
        };
        if automatic
            && !question
            && !paid
            && !self.flow_closing
            && self.state.status == Status::Running
        {
            let frame = json!({"type":"control_response","response":{"request_id":request_id,
                "subtype":"success","response":{"behavior":"allow","updatedInput":input}}});
            self.process
                .as_ref()
                .ok_or(Failure::Exited)?
                .respond(stream.owner, frame)?;
            stream.controls.insert(
                request_id,
                Pending {
                    approval_window: None,
                    name,
                    tool_id: tool_id.map(str::to_owned),
                    input,
                    flight: Some(Flight::Automatic(Resolution::Allowed)),
                },
            );
            return Ok(());
        }
        self.checkpoint_control(&request_id, None, question)?;
        let approval_window = (matches!(name.as_str(), "Read" | "Write")
            && self.owns_callback(event)
            && request["subtype"] == "can_use_tool")
            .then(|| {
                let lifetime = std::time::Duration::from_secs(60);
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                ((now + lifetime).as_millis() as u64, Until::after(lifetime))
            });
        let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
        stream.controls.insert(
            request_id.clone(),
            Pending {
                approval_window,
                name: name.clone(),
                tool_id: event["request"]["tool_use_id"].as_str().map(str::to_owned),
                input: input.clone(),
                flight: None,
            },
        );
        stream.push(if question {
            Output::Question {
                request_id,
                questions: input["questions"].clone(),
            }
        } else {
            Output::Permission {
                request_id,
                input: if credential
                    && matches!(
                        name.as_str(),
                        crate::http_tool::NAME | crate::http_tool::UPDATE_NAME
                    ) {
                    stream
                        .http
                        .credential(tool_id.ok_or(Failure::Protocol)?)
                        .and_then(|p| p.display(&input))
                        .ok_or(Failure::Protocol)?
                } else if name == crate::http_tool::CREATE_NAME && input.get("reference").is_some()
                {
                    crate::runtime::credentials::reference::display(&input)
                        .ok_or(Failure::Protocol)?
                } else if matches!(name.as_str(), "TodoWrite" | crate::http_tool::CREATE_NAME) {
                    Value::Null
                } else {
                    input
                },
                name,
            }
        });
        self.wait = stream.wait_kind();
        Ok(())
    }

    pub(in crate::runtime) fn pending_approval(
        &self,
        store: &crate::storage::Store,
        owner: Execution,
    ) -> Option<Approval> {
        let stream = self.stream.as_ref()?;
        if !self.matches(owner) || stream.owner != owner || self.state.status != Status::Running {
            return None;
        }
        stream.approval(store, stream.controls.keys().next()?, false)
    }

    /// Never forward an approval queued before the close gate won the slot.
    /// Keep the original response ID and acknowledge the actual disposition.
    pub(in crate::runtime) fn prepare_control_write(
        &mut self,
        owner: Execution,
        frame: &mut Value,
    ) -> bool {
        if frame["type"] == "control_request" {
            return self.admit_interrupt(owner, frame);
        }
        if !self.may_write_control(owner, frame) {
            return false;
        }
        let Some(key) = frame["response"]["request_id"].as_str() else {
            return false;
        };
        // A denial is a decision too. Check both dispositions before the local
        // fast path, and reconstruct the expected bytes from the frozen request.
        if let Some(pending) = self.stream.as_ref().and_then(|s| s.controls.get(key))
            && let Some(Flight::User(_, _, Some(grant))) = &pending.flight
            && let Some(permit) = &grant.permit
        {
            #[cfg(test)]
            if let Some(gate) = self.write_gate.take() {
                let _ = gate.recv_timeout(std::time::Duration::from_secs(5));
            }
            let decision = if permit.allow {
                ControlDecision::Allow
            } else {
                ControlDecision::Deny
            };
            if permit.approval.key == key
                && frame["response"]["subtype"] == "success"
                && pending
                    .response(decision)
                    .is_some_and(|(_, expected)| frame["response"]["response"] == expected)
                && grant.permits(self, owner)
            {
                return true;
            }
            if let Some(stream) = self.stream.as_mut() {
                if let Some(p) = stream.controls.get_mut(key) {
                    p.flight = None;
                }
                if !stream.has_reply_in_flight()
                    && self.writing.is_none()
                    && let Some(result) = self.early_result.take()
                {
                    self.receive(self.state.generation, Ok(result));
                }
            }
            return false;
        }
        if frame["response"]["response"]["behavior"] != "allow" {
            return true;
        }
        let credential = self
            .stream
            .as_ref()
            .and_then(|s| s.controls.get(key))
            .filter(|p| crate::http_tool::protected(&p.name, &p.input))
            .map(|p| {
                let local = matches!(p.flight, Some(Flight::User(Resolution::Allowed, _, None)))
                    || (self.stream.as_ref().is_some_and(|s| s.full_access)
                        && matches!(p.flight, Some(Flight::Automatic(Resolution::Allowed))));
                (
                    p.tool_id.clone(),
                    local && p.input == frame["response"]["response"]["updatedInput"],
                )
            });
        if let Some((id, exact)) = credential {
            if exact
                && id.is_some_and(|id| {
                    self.writing_credentials(
                        key,
                        &id,
                        &frame["response"]["response"]["updatedInput"],
                    )
                })
            {
                return true;
            }
            if let Some(flight) = self
                .stream
                .as_mut()
                .and_then(|s| s.controls.get_mut(key))
                .and_then(|p| p.flight.as_mut())
            {
                match flight {
                    Flight::User(kind, ..) | Flight::Automatic(kind) => *kind = Resolution::Denied,
                }
            }
            frame["response"]["response"] =
                json!({"behavior":"deny","message":crate::runtime::credentials::DENIED});
            return true;
        }
        let grant = self
            .stream
            .as_ref()
            .and_then(|s| s.controls.get(key))
            .and_then(|p| p.flight.as_ref());
        if let Some(Flight::User(_, _, Some(grant))) = grant {
            #[cfg(test)]
            if let Some(gate) = self.write_gate.take()
                && gate
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .is_err()
            {
                return false;
            }
            if grant.permits(self, owner) {
                return true;
            }
            // No write occurred. Release only this reservation, keeping the question open
            // locally. A terminal parked behind the rejected write must not get stuck.
            if let Some(stream) = self.stream.as_mut() {
                if let Some(pending) = stream.controls.get_mut(key) {
                    pending.flight = None;
                }
                if !stream.has_reply_in_flight()
                    && self.writing.is_none()
                    && let Some(result) = self.early_result.take()
                {
                    self.receive(owner.generation, Ok(result));
                }
            }
            return false;
        }
        let Some(stream) = self.stream.as_mut() else {
            return false;
        };
        let Some(p) = stream.controls.get(key) else {
            return false;
        };
        use crate::providers::images::{EDIT, GENERATE, PREFIX};
        let external = crate::mcp::owns(&p.name);
        if !external && !matches!(p.name.strip_prefix(PREFIX), Some(GENERATE | EDIT)) {
            return true;
        }
        if external
            && !self.flow_closing
            && p.tool_id
                .as_ref()
                .is_some_and(|id| stream.matches_external(id, &p.name, &p.input))
        {
            return true;
        }
        if !external
            && !self.flow_closing
            && p.tool_id
                .as_ref()
                .is_some_and(|id| stream.matches_image_call(id, &p.name, &p.input))
        {
            return true;
        }
        if let Some(id) = &p.tool_id {
            stream.image_grants.remove(id);
        }
        if let Some(flight) = stream.controls.get_mut(key).and_then(|p| p.flight.as_mut()) {
            match flight {
                Flight::User(kind, ..) | Flight::Automatic(kind) => *kind = Resolution::Denied,
            }
        }
        let message = if external {
            crate::mcp::UNAVAILABLE
        } else {
            "IMAGE_NOT_AUTHORIZED"
        };
        frame["response"]["response"] = json!({"behavior":"deny","message":message});
        true
    }

    /// Recheck the original request and interruption token immediately before writing a queued control.
    pub(in crate::runtime) fn may_write_control(&self, owner: Execution, frame: &Value) -> bool {
        if !self.matches(owner) || self.state.status != Status::Running {
            return false;
        }
        if frame["type"] == "control_request" {
            return self
                .interrupt
                .is_some_and(|(id, _)| frame["request_id"] == id.to_string());
        }
        // A deferred SDK response is not an approval. It can only go back to the live
        // turn that owned the form, even when a later turn uses the same CLI process.
        if frame["response"]["response"]["mcp_response"].is_object() {
            return self.interrupt.is_none() && self.state.execution == Some(owner);
        }
        self.interrupt.is_none()
            && frame["response"]["request_id"]
                .as_str()
                .and_then(|key| self.stream.as_ref()?.controls.get(key))
                .is_some_and(|p| p.flight.is_some())
    }

    /// The response was actually flushed. A withdrawal or retirement that won the lock supersedes it.
    pub(in crate::runtime) fn control_written(
        &mut self,
        owner: Execution,
        frame: &Value,
    ) -> Result<(), Failure> {
        if !self.owns_turn(owner) || frame["response"]["response"]["mcp_response"].is_object() {
            return Ok(());
        }
        let key = id(&frame["response"]["request_id"])?;
        let Some(flight) = self
            .stream
            .as_ref()
            .and_then(|s| s.controls.get(key))
            .and_then(|p| p.flight.as_ref())
        else {
            return Ok(());
        };
        let resolution = match flight {
            Flight::User(kind, ..) | Flight::Automatic(kind) => *kind,
        };
        if resolution == Resolution::Allowed
            && let Some(pending) = self.stream.as_ref().and_then(|s| s.controls.get(key))
            && crate::http_tool::protected(&pending.name, &pending.input)
            && (frame["response"]["subtype"] != "success"
                || frame["response"]["response"]["behavior"] != "allow"
                || frame["response"]["response"]["updatedInput"] != pending.input)
        {
            return Err(Failure::Protocol);
        }
        self.close_control(key.to_owned(), resolution)
    }

    /// Acknowledge a single question without releasing the head. Only a separately received terminal can advance it.
    fn close_control(&mut self, request_id: String, resolution: Resolution) -> Result<(), Failure> {
        let automatic = self
            .stream
            .as_ref()
            .and_then(|s| s.controls.get(&request_id))
            .is_some_and(Pending::automatic);
        if !automatic {
            self.checkpoint_control(&request_id, Some(resolution), false)?;
        }
        let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
        let pending = stream
            .controls
            .remove(&request_id)
            .ok_or(Failure::Protocol)?;
        // One verified call can back at most one remote control, including
        // cancellation and a subsequent CLI prompt with a different request ID.
        if pending.approval_window.is_some()
            && let Some(call) = &pending.tool_id
        {
            stream.remote_calls.remove(call);
        }
        if crate::http_tool::protected(&pending.name, &pending.input)
            && let Some(call) = &pending.tool_id
        {
            self.settle_credentials(
                &request_id,
                call,
                &pending.input,
                resolution == Resolution::Allowed,
            )?;
        }
        let stream = self.stream.as_mut().ok_or(Failure::Protocol)?;
        // A flushed user decision can only approve the provider's existing
        // candidate. Never construct a fresh grant from CLI-controlled input.
        if !automatic
            && !self.flow_closing
            && resolution == Resolution::Allowed
            && let Some(call) = &pending.tool_id
            && let Some(grant) = stream.image_grants.get(call)
            && stream.current_image_call(call, grant)
            && grant.name == pending.name
            && grant.input == pending.input
            && stream.events.iter().any(|p| {
                p.model_request_id == Some(grant.request)
                    && matches!(&p.event,
                Output::Tool {id, name, input: Some(args), ..}
                if id == call && *name == pending.name && *args == pending.input)
            })
            && let Some(grant) = stream.image_grants.get_mut(call)
        {
            grant.approved = true;
        }
        if !automatic
            && resolution == Resolution::Allowed
            && pending.name == UPLOAD_NAME
            && let Some(call) = &pending.tool_id
        {
            stream.http.approve(call);
        }
        if resolution != Resolution::Allowed
            && let Some(call) = &pending.tool_id
        {
            stream.captures.remove(call);
            // Full access can already have a grant while its automatic reply
            // is queued. Revoke only this call; retain its ambiguity evidence.
            if stream
                .image_grants
                .get(call)
                .is_some_and(|grant| grant.name == pending.name && grant.input == pending.input)
            {
                stream.image_grants.remove(call);
            }
        }
        if !automatic {
            stream.push(Output::Closed {
                request_id: request_id.clone(),
                resolution,
            });
        }
        self.wait = stream.wait_kind();
        if let Some(Flight::User(kind, sender, _)) = pending.flight
            && kind == resolution
        {
            let _ = sender.send(ControlReceipt {
                execution: stream.owner,
                request_id,
                resolution,
            });
        }
        if !stream.has_reply_in_flight()
            && self.writing.is_none()
            && let Some(result) = self.early_result.take()
        {
            self.receive(self.state.generation, Ok(result));
        }
        Ok(())
    }
}

impl Runtimes {
    /// Check project lifecycle, original generation, execution and question while holding the native owner lock.
    pub(super) fn reserve_answer(
        &self,
        owner: Execution,
        key: &str,
        decision: ControlDecision,
    ) -> Option<oneshot::Receiver<ControlReceipt>> {
        self.reserve_checked_answer(owner, key, decision, None)
    }

    pub(in crate::runtime) fn reserve_checked_answer(
        &self,
        owner: Execution,
        key: &str,
        decision: ControlDecision,
        shared: Option<&crate::runtime::shared::Access>,
    ) -> Option<oneshot::Receiver<ControlReceipt>> {
        if shared.is_some() && !matches!(decision, ControlDecision::Respond { .. }) {
            return None;
        }
        self.reserve_control(
            owner,
            key,
            decision,
            shared.map_or(Authority::Local, Authority::RemoteQuestion),
        )
    }

    pub(in crate::runtime) fn reserve_remote_decision(
        &self,
        owner: Execution,
        key: &str,
        access: &Access,
        permit: Permit,
    ) -> Option<oneshot::Receiver<ControlReceipt>> {
        let decision = if permit.allow {
            ControlDecision::Allow
        } else {
            ControlDecision::Deny
        };
        self.reserve_control(
            owner,
            key,
            decision,
            Authority::RemoteApproval(access, permit),
        )
    }

    fn reserve_control(
        &self,
        owner: Execution,
        key: &str,
        decision: ControlDecision,
        authority: Authority<'_>,
    ) -> Option<oneshot::Receiver<ControlReceipt>> {
        let (shared, permit) = match authority {
            Authority::Local => (None, None),
            Authority::RemoteQuestion(access) => (Some(access), None),
            Authority::RemoteApproval(access, permit) => (Some(access), Some(permit)),
        };
        let registry = locked(&self.registry);
        if registry.closed || registry.exiting || registry.closing.contains_key(&owner.project_id) {
            return None;
        }
        let mut area = locked(registry.slots.get(&(owner.project_id, owner.chat_area))?);
        if !area.matches(owner)
            || area.state.status != Status::Running
            || area.interrupt.is_some()
            || area.early_result.is_some()
        {
            return None;
        }
        let stream = area.stream.as_ref()?;
        let pending = stream.controls.get(key)?;
        if pending.flight.is_some() {
            return None;
        }
        if crate::http_tool::protected(&pending.name, &pending.input)
            && (shared.is_some()
                || (matches!(decision, ControlDecision::Allow)
                    && !area.credential_pending(key, pending.tool_id.as_deref()?, &pending.input)))
        {
            return None;
        }
        // Consent for an earlier prompt must not outlive the main model call.
        // Denial remains available even if the grant has already been retired.
        use crate::providers::images::{EDIT, GENERATE, PREFIX};
        if matches!(decision, ControlDecision::Allow)
            && matches!(pending.name.strip_prefix(PREFIX), Some(GENERATE | EDIT))
            && !stream.matches_image_call(
                pending.tool_id.as_deref()?,
                &pending.name,
                &pending.input,
            )
        {
            return None;
        }
        let mut grant = None;
        if let Some(store) = &area.driver {
            // Verify the original pending index before any authorization can reach the input worker.
            let queue = area.read_queue(store).ok()?;
            let head = queue.items.first()?;
            let hash = digest(key.as_bytes());
            if head["itemId"] != queue.head?.to_string()
                || head["executionId"] != owner.execution_id.to_string()
                || head["claimedRevision"] != head["revision"]
                || !queue.submissions.iter().any(|s| {
                    s["itemId"] == head["itemId"]
                        && s["execution"] == json!(owner)
                        && s["controls"].as_array().is_some_and(|records| {
                            records
                                .iter()
                                .any(|c| c["requestHash"] == hash && c["state"] == "pending")
                        })
                })
            {
                return None;
            }
            if let Some(access) = shared {
                if let Some(p) = &permit
                    && (p.life.strong_count() == 0
                        || p.approval.owner != owner
                        || p.approval.key != key
                        || stream.approval(store, key, false).as_ref() != Some(&p.approval)
                        || !access.lease.confirms_run(&area, &queue, owner))
                {
                    return None;
                }
                if permit.is_none() && !matches!(decision, ControlDecision::Respond { .. })
                    || queue.queue_id != access.target.queue_id
                    || !access.lease.permits(&head["sharedScope"])
                    || steady() >= access.deadline
                {
                    return None;
                }
                grant = Some(AnswerGrant {
                    permit,
                    lease: access.lease.clone(),
                    deadline: access.deadline,
                    queue: queue.queue_id,
                    item: queue.head?,
                    revision: head["revision"].as_u64()?,
                });
            }
        } else if shared.is_some() {
            return None;
        }
        let (kind, result) = pending.response(decision)?;
        // Snapshot only a validated, immutable CLI call at the last point before sending consent.
        // The browser cannot supply a file path, before image or predicted output in its decision.
        let capture = (|| {
            if kind != Resolution::Allowed
                || !matches!(pending.name.as_str(), "Edit" | "Write" | "Delete")
            {
                return None;
            }
            let stream = area.stream.as_ref()?;
            let call = pending.tool_id.as_ref()?;
            if stream.captures.len() >= 8 || stream.results.contains(call) || stream.captures.contains_key(call) || !stream.events.iter().any(|packet| {
                matches!(&packet.event, Output::Tool { id, name, input:Some(args), .. } if id==call && name==&pending.name && args==&pending.input)
            }) {return None;}
            let file = area
                .driver
                .as_ref()?
                .capture_file(owner.project_id, &pending.name, &pending.input)
                .ok()?;
            Some((call.clone(), file))
        })();
        let frame = json!({"type":"control_response","response":{"request_id":key,"subtype":"success","response":result}});
        let (sender, receiver) = oneshot::channel();
        area.process.as_ref()?.respond(owner, frame).ok()?;
        let stream = area.stream.as_mut()?;
        if let Some((call, file)) = capture {
            stream.captures.insert(call, file);
        }
        stream.controls.get_mut(key)?.flight = Some(Flight::User(kind, sender, grant));
        Some(receiver)
    }

    /// Return a typed receipt only after the writer's checkpoint. A disconnected caller never triggers a second write.
    pub async fn answer_confirmed(
        &self,
        owner: Execution,
        request_id: &str,
        decision: ControlDecision,
    ) -> Option<ControlReceipt> {
        let receipt = self.reserve_answer(owner, request_id, decision)?;
        receipt.await.ok()
    }
}
