//! The mounted host protocol as this application reads it. A frame is taken whole or not at all: exact names, no name
//! twice at any depth, nothing unknown, and always with the mount it belongs to. No released ZoneCode ever used the
//! earlier frames, so one of those is refused instead of being read with an empty mount.
use super::{Issue, Result as Outcome, opaque};
use crate::storage::Area;
use serde::{Deserialize, Serialize, de, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::fmt;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Binding and mount are required. Desktop wait hints are optional and never grant answers.
pub(super) const CAPABILITIES: &str = "hostBindingV1, mountV1, desktopWaitV1, batchSyncV1, remoteQuestionsV1, areaChangeV1, remoteApprovalV1";
/// JSON numbers stay exact in every client up to here.
pub(super) const MAX_SAFE: u64 = 9_007_199_254_740_991;
/// A path alone may take 8 KiB.
const SMALL: usize = 24 * 1024;
/// Only a prompt or an answer to a question may need more.
const LARGE: usize = 96 * 1024;
const DEPTH: usize = 32;

/// Why a frame was not taken. The controller has the same names for the same cases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Invalid,
    Unproven,
    Unknown,
    StaleMount,
    StaleOwner,
    StaleTarget,
}
impl Refusal {
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "INVALID_REQUEST",
            Self::Unproven => "HOST_PROOF_REQUIRED",
            Self::Unknown => "UNKNOWN_MESSAGE",
            Self::StaleMount => "STALE_MOUNT",
            Self::StaleOwner => "STALE_OWNER",
            Self::StaleTarget => "STALE_TARGET",
        }
    }
}
impl From<Refusal> for Issue {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Invalid | Refusal::Unproven | Refusal::Unknown => Self::Invalid,
            Refusal::StaleMount | Refusal::StaleOwner | Refusal::StaleTarget => Self::Stale,
        }
    }
}
type Read<T> = Result<T, Refusal>;
type Fields = Map<String, Value>;

/// Builds a value from exactly what was sent. serde_json alone keeps the last of two equal names without a word, so
/// both sides could read different values from the same bytes.
#[derive(Clone, Copy)]
struct Exact(usize);
impl Exact {
    fn inside<E: de::Error>(self) -> Result<Self, E> {
        let depth = self.0.checked_sub(1);
        depth
            .map(Self)
            .ok_or_else(|| E::custom("nested too deeply"))
    }
}
impl<'de> de::DeserializeSeed<'de> for Exact {
    type Value = Value;
    fn deserialize<D: de::Deserializer<'de>>(self, input: D) -> Result<Value, D::Error> {
        input.deserialize_any(self)
    }
}
impl<'de> de::Visitor<'de> for Exact {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value without repeated names")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_str<E>(self, value: &str) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_string<E>(self, value: String) -> Result<Value, E> {
        Ok(value.into())
    }
    fn visit_seq<A: de::SeqAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let inside = self.inside()?;
        let mut values = Vec::new();
        while let Some(value) = input.next_element_seed(inside)? {
            values.push(value);
        }
        Ok(values.into())
    }
    fn visit_map<A: de::MapAccess<'de>>(self, mut input: A) -> Result<Value, A::Error> {
        let inside = self.inside()?;
        let mut fields = Fields::new();
        while let Some(name) = input.next_key()? {
            if fields
                .insert(name, input.next_value_seed(inside)?)
                .is_some()
            {
                return Err(de::Error::custom("repeated name"));
            }
        }
        Ok(fields.into())
    }
}

/// Every field of one message, or nothing.
pub(super) fn fields(raw: &[u8]) -> Read<Fields> {
    let mut input = serde_json::Deserializer::from_slice(raw);
    let value = de::DeserializeSeed::deserialize(Exact(DEPTH), &mut input);
    match value.and_then(|v| input.end().map(|()| v)) {
        Ok(Value::Object(fields)) => Ok(fields),
        _ => Err(Refusal::Invalid),
    }
}

/// Read the remaining fields as exactly this message.
fn rest<T: DeserializeOwned>(fields: Fields) -> Read<T> {
    serde_json::from_value(fields.into()).map_err(|_| Refusal::Invalid)
}

/// Take one group of fields out of a message. Whatever stays behind has to belong to the rest of it.
fn take<T: DeserializeOwned>(fields: &mut Fields, names: &[&str]) -> Read<T> {
    rest(
        names
            .iter()
            .filter_map(|name| fields.remove_entry(*name))
            .collect(),
    )
}

/// The only accepted spelling of request, viewer and relay numbers. They are never empty or shortened.
pub(super) fn identifier(value: &str) -> bool {
    (16..=80).contains(&value.len()) && opaque(value)
}

/// One opening of a directory on a connection. Openings are ordered by this number and never as text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub struct MountId(u64);
impl MountId {
    pub(super) fn new(number: u64) -> Option<Self> {
        (1..=MAX_SAFE).contains(&number).then_some(Self(number))
    }
}
impl TryFrom<String> for MountId {
    type Error = &'static str;
    /// A sign, a leading zero or an exponent would give one mount several names.
    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
            .ok()
            .and_then(Self::new)
            .filter(|id| id.0.to_string() == text)
            .ok_or("not a mount number")
    }
}
impl From<MountId> for String {
    fn from(id: MountId) -> Self {
        id.0.to_string()
    }
}

/// Which grant and which opening of a directory a frame belongs to. The epoch names the connection.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RouteProof {
    pub epoch: String,
    pub binding_id: String,
    pub owner_revision: u64,
    pub mount_id: MountId,
}
impl RouteProof {
    const NAMES: [&'static str; 4] = ["epoch", "bindingId", "ownerRevision", "mountId"];

    /// A missing part is told from a malformed one: it marks a frame of the earlier protocol.
    fn read(fields: &mut Fields) -> Read<Self> {
        if Self::NAMES.iter().any(|name| !fields.contains_key(*name)) {
            return Err(Refusal::Unproven);
        }
        let proof: Self = take(fields, &Self::NAMES)?;
        proof.valid().then_some(proof).ok_or(Refusal::Invalid)
    }

    pub(super) fn valid(&self) -> bool {
        opaque(&self.epoch)
            && opaque(&self.binding_id)
            && (1..=MAX_SAFE).contains(&self.owner_revision)
    }

    /// Compare a received proof with the open mount. The grant comes before the mount, as in the controller, and no
    /// sequence number can make up for either.
    pub fn matches(&self, received: &Self) -> Read<()> {
        if self.epoch != received.epoch || self.binding_id != received.binding_id {
            Err(Refusal::StaleMount)
        } else if self.owner_revision != received.owner_revision {
            Err(Refusal::StaleOwner)
        } else if self.mount_id != received.mount_id {
            Err(Refusal::StaleMount)
        } else {
            Ok(())
        }
    }

    /// An answer counts only for the request that is still waiting for it.
    pub fn matches_ack(&self, request: &str, ack: &MountReceipt) -> Read<()> {
        self.matches(&ack.proof)?;
        if ack.request_id == request {
            Ok(())
        } else {
            Err(Refusal::StaleMount)
        }
    }
}

/// One chat area of a directory, with the target that was granted.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatRoute {
    pub computer_id: String,
    pub workspace_path: String,
    pub chat_area: Area,
    pub conversation_id: String,
    pub target: String,
    pub target_version: u64,
}
impl ChatRoute {
    const NAMES: [&'static str; 6] = [
        "computerId",
        "workspacePath",
        "chatArea",
        "conversationId",
        "target",
        "targetVersion",
    ];
}

/// The identity that every business frame for the controller starts with.
pub(super) fn envelope(kind: &str, proof: &RouteProof, route: &ChatRoute) -> Value {
    #[derive(Serialize)]
    struct Envelope<'a> {
        #[serde(rename = "type")]
        kind: &'a str,
        #[serde(flatten)]
        proof: &'a RouteProof,
        #[serde(flatten)]
        route: &'a ChatRoute,
    }
    json!(Envelope { kind, proof, route })
}

/// The answer to an attach or a detach. An empty code means that it was done.
pub struct MountReceipt {
    pub proof: RouteProof,
    pub request_id: String,
    pub code: String,
}
impl MountReceipt {
    fn read(mut fields: Fields) -> Read<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Rest {
            request_id: String,
            code: String,
        }
        let proof = RouteProof::read(&mut fields)?;
        let Rest { request_id, code } = rest(fields)?;
        Ok(Self {
            proof,
            request_id,
            code,
        })
    }
}

/// The registration of one status. All parts are mandatory, including the exact request and its sequence number.
#[derive(Clone, PartialEq, Eq)]
pub struct Receipt {
    pub proof: RouteProof,
    pub route: ChatRoute,
    pub request_id: String,
    pub seq: u64,
}
impl Receipt {
    fn read(mut fields: Fields) -> Read<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Rest {
            request_id: String,
            seq: u64,
        }
        let proof = RouteProof::read(&mut fields)?;
        let route = take(&mut fields, &ChatRoute::NAMES)?;
        let Rest { request_id, seq } = rest(fields)?;
        Ok(Self {
            proof,
            route,
            request_id,
            seq,
        })
    }
}

/// The controller has stored one result. The older `run.saved` names neither the queue nor the mount, so it can never
/// stand in for this.
#[derive(PartialEq, Eq)]
pub struct Saved {
    pub proof: RouteProof,
    pub route: ChatRoute,
    pub result: SavedResult,
}
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedResult {
    pub queue_id: String,
    pub item_id: String,
    pub run_id: String,
    pub status: String,
}
impl Saved {
    fn read(mut fields: Fields) -> Read<Self> {
        Ok(Self {
            proof: RouteProof::read(&mut fields)?,
            route: take(&mut fields, &ChatRoute::NAMES)?,
            result: rest(fields)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationKind {
    Request,
    Preview,
    Detach,
    Answer,
    Approval,
    WithdrawApproval,
}

/// A remote answer names only options of the local question and text that the user typed.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub selected: Vec<usize>,
    #[serde(default)]
    pub text: String,
}

/// One operation of a viewer, forwarded for the chat it was looking at. Fields that a kind does not have stay empty.
pub struct Operation {
    pub kind: OperationKind,
    pub proof: RouteProof,
    pub route: ChatRoute,
    pub body: OperationBody,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationBody {
    pub browser_id: String,
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub relay_id: String,
    #[serde(default)]
    pub identity_version: u64,
    #[serde(default)]
    pub deadline: u64,
    /// The viewer pressed refresh. The next status may then precede the answer.
    #[serde(default)]
    pub refresh_status: bool,
    #[serde(default)]
    pub queue: Value,
    #[serde(default)]
    pub question_id: String,
    #[serde(default)]
    pub selections: Vec<Selection>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub approval_id: String,
    #[serde(default)]
    pub run_id: String,
    #[serde(default)]
    pub tool_use_id: String,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub expires_at: u64,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub reason: String,
}
impl Operation {
    fn read(kind: OperationKind, mut fields: Fields) -> Read<Self> {
        const REQUEST: [&str; 6] = [
            "browserId",
            "requestId",
            "relayId",
            "identityVersion",
            "deadline",
            "queue",
        ];
        const ANSWER: [&str; 6] = [
            "browserId",
            "requestId",
            "questionId",
            "deadline",
            "selections",
            "notes",
        ];
        let proof = RouteProof::read(&mut fields)?;
        let route = take(&mut fields, &ChatRoute::NAMES)?;
        let required: &[&str] = match kind {
            OperationKind::Request | OperationKind::Preview => &REQUEST,
            OperationKind::Answer => &ANSWER,
            OperationKind::Approval => &[
                "browserId",
                "requestId",
                "approvalId",
                "runId",
                "toolUseId",
                "digest",
                "sessionId",
                "expiresAt",
                "deadline",
                "decision",
            ],
            OperationKind::WithdrawApproval => &[
                "browserId",
                "requestId",
                "approvalId",
                "runId",
                "toolUseId",
                "digest",
                "sessionId",
                "expiresAt",
                "deadline",
                "reason",
            ],
            OperationKind::Detach => &["browserId"],
        };
        let optional = usize::from(
            kind == OperationKind::Request && fields.get("refreshStatus") == Some(&json!(true)),
        );
        if fields.len() != required.len() + optional
            || required.iter().any(|name| !fields.contains_key(*name))
        {
            return Err(Refusal::Invalid);
        }
        let body: OperationBody = rest(fields)?;
        if matches!(
            kind,
            OperationKind::Approval | OperationKind::WithdrawApproval
        ) && (![
            &body.approval_id,
            &body.run_id,
            &body.session_id,
            &body.tool_use_id,
        ]
        .iter()
        .all(|s| identifier(s))
            || body.digest.len() != 64
            || !body.digest.bytes().all(|c| c.is_ascii_hexdigit())
            || !(1..=MAX_SAFE).contains(&body.expires_at)
            || !(1..=body.expires_at).contains(&body.deadline)
            || kind == OperationKind::Approval
                && !matches!(body.decision.as_str(), "allow" | "deny")
            || kind == OperationKind::WithdrawApproval
                && !matches!(
                    body.reason.as_str(),
                    "expired" | "withdrawn" | "stale" | "unknown" | "ended"
                ))
        {
            return Err(Refusal::Invalid);
        }
        let relayed = matches!(kind, OperationKind::Request | OperationKind::Preview);
        if !identifier(&body.browser_id)
            || kind != OperationKind::Detach && !identifier(&body.request_id)
            || relayed && !(identifier(&body.relay_id) && body.queue.is_object())
        {
            return Err(Refusal::Invalid);
        }
        Ok(Self {
            kind,
            proof,
            route,
            body,
        })
    }
}

/// A control of the earlier viewers. It is read as strictly as the others, so that it can be declined at once and the
/// viewer does not wait for a timeout.
pub struct Control {
    /// The type of the answer to it.
    pub answer: &'static str,
    pub proof: RouteProof,
    pub route: ChatRoute,
    pub browser_id: String,
    pub request_id: String,
    pub run_id: Option<String>,
}
impl Control {
    fn read(kind: &str, mut fields: Fields) -> Read<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Rest {
            browser_id: String,
            request_id: String,
            #[serde(rename = "deadline")]
            _deadline: u64,
            run_id: Option<String>,
        }
        let proof = RouteProof::read(&mut fields)?;
        let route = take(&mut fields, &ChatRoute::NAMES)?;
        let body: Rest = rest(fields)?;
        // A restart names no run, and a selection has no field for one.
        let (answer, run_id) = match (kind, body.run_id) {
            ("task.stop", Some(run)) if identifier(&run) => ("task.stopAck", Some(run)),
            ("task.restart", Some(run)) if run.is_empty() => ("task.restartAck", None),
            ("chat.select", None) => ("chat.selected", None),
            _ => return Err(Refusal::Invalid),
        };
        if !identifier(&body.browser_id) || !identifier(&body.request_id) {
            return Err(Refusal::Invalid);
        }
        Ok(Self {
            answer,
            proof,
            route,
            browser_id: body.browser_id,
            request_id: body.request_id,
            run_id,
        })
    }
}

/// The grant behind one mount was withdrawn or given to another application.
pub struct Revoked {
    pub proof: RouteProof,
    pub computer_id: String,
    pub workspace_path: String,
}
impl Revoked {
    fn read(mut fields: Fields) -> Read<Self> {
        let proof = RouteProof::read(&mut fields)?;
        if fields.remove("directoryBinding") != Some(json!(true)) {
            return Err(Refusal::Invalid);
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Rest {
            computer_id: String,
            workspace_path: String,
        }
        let Rest {
            computer_id,
            workspace_path,
        } = rest(fields)?;
        Ok(Self {
            proof,
            computer_id,
            workspace_path,
        })
    }
}

/// The controller did not take one of our frames, or it refuses the whole connection.
pub struct Refused {
    /// Missing if the frame could not be read. The connection goes on nevertheless.
    pub proof: Option<RouteProof>,
    pub code: String,
    /// It names no frame. The controller closes the connection right afterwards.
    pub connection: bool,
}
impl Refused {
    fn read(mut fields: Fields) -> Read<Self> {
        let connection = !fields.contains_key("frame");
        let proof = RouteProof::NAMES[1..]
            .iter()
            .any(|name| fields.contains_key(*name))
            .then(|| RouteProof::read(&mut fields))
            .transpose()?;
        // The other fields only repeat the refused frame, as far as it could be read.
        for name in ["frame", "requestId", "seq"]
            .iter()
            .chain(&ChatRoute::NAMES)
        {
            fields.remove(*name);
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Rest {
            code: String,
        }
        let Rest { code } = rest(fields)?;
        Ok(Self {
            proof,
            code,
            connection,
        })
    }
}

/// A later proof for continuing this connection. It replaces the one from the greeting.
pub struct Renewal {
    pub epoch: String,
    pub connection_id: String,
    pub(super) resume_token: Zeroizing<String>,
}
impl Renewal {
    fn read(fields: Fields) -> Read<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Rest {
            epoch: String,
            connection_id: String,
            resume_token: String,
        }
        let body: Rest = rest(fields)?;
        let resume_token = Zeroizing::new(body.resume_token);
        if !token(&resume_token) {
            return Err(Refusal::Invalid);
        }
        Ok(Self {
            epoch: body.epoch,
            connection_id: body.connection_id,
            resume_token,
        })
    }
}

/// One frame of a mounted connection after its greeting.
pub enum HostFrame {
    Attached(MountReceipt),
    Detached(MountReceipt),
    Revoked(Revoked),
    Registered(Receipt),
    Operation(Operation),
    Control(Control),
    Saved(Saved),
    Refused(Refused),
    Renewed(Renewal),
}
impl HostFrame {
    /// The record of the grant that a frame is about. News about the connection itself names none.
    pub(super) fn grant(&self) -> Option<&str> {
        let proof = match self {
            Self::Attached(f) | Self::Detached(f) => &f.proof,
            Self::Revoked(f) => &f.proof,
            Self::Registered(f) => &f.proof,
            Self::Operation(f) => &f.proof,
            Self::Control(f) => &f.proof,
            Self::Saved(f) => &f.proof,
            Self::Refused(f) => f.proof.as_ref()?,
            Self::Renewed(_) => return None,
        };
        Some(&proof.binding_id)
    }

    /// The one way in for a frame of the controller. A type that is missing here is refused, not ignored: it needs a
    /// capability that this version did not offer.
    pub fn decode(raw: &[u8]) -> Read<Self> {
        if raw.len() > LARGE {
            return Err(Refusal::Invalid);
        }
        let mut f = fields(raw)?;
        let Some(Value::String(kind)) = f.remove("type") else {
            return Err(Refusal::Invalid);
        };
        // An absent field is left out. A null would be read as an absent one.
        if f.values().any(Value::is_null) {
            return Err(Refusal::Invalid);
        }
        if raw.len() > SMALL && !matches!(kind.as_str(), "queue.request" | "question.answer") {
            return Err(Refusal::Invalid);
        }
        Ok(match kind.as_str() {
            "workspace.attached" => Self::Attached(MountReceipt::read(f)?),
            "workspace.detached" => Self::Detached(MountReceipt::read(f)?),
            "workspace.revoked" => Self::Revoked(Revoked::read(f)?),
            "queue.registered" => Self::Registered(Receipt::read(f)?),
            "queue.saved" => Self::Saved(Saved::read(f)?),
            "queue.request" => Self::Operation(Operation::read(OperationKind::Request, f)?),
            "queue.preview" => Self::Operation(Operation::read(OperationKind::Preview, f)?),
            "queue.detach" => Self::Operation(Operation::read(OperationKind::Detach, f)?),
            "approval.decide" => Self::Operation(Operation::read(OperationKind::Approval, f)?),
            "approval.closed" => {
                Self::Operation(Operation::read(OperationKind::WithdrawApproval, f)?)
            }
            "question.answer" => Self::Operation(Operation::read(OperationKind::Answer, f)?),
            "task.stop" | "task.restart" | "chat.select" => Self::Control(Control::read(&kind, f)?),
            "error" => Self::Refused(Refused::read(f)?),
            "connection.renewed" => Self::Renewed(Renewal::read(f)?),
            _ => return Err(Refusal::Unknown),
        })
    }
}

/// The controller's own count of the frames of this login, as it was when it answered. Both waiting times are relative
/// to that moment: the oldest frame leaves first, and the window never starts over as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FrameBudgetSnapshot {
    pub window_ms: u64,
    pub limit: u64,
    pub remaining: u64,
    pub next_available_in_ms: u64,
    pub fully_released_in_ms: u64,
}
impl FrameBudgetSnapshot {
    /// A missing or contradictory count proves nothing. It must never be taken for an unused budget.
    pub fn read(value: Value) -> Option<Self> {
        serde_json::from_value(value).ok().filter(Self::validate)
    }

    fn validate(&self) -> bool {
        let unused = self.remaining == self.limit;
        (1..=MAX_SAFE).contains(&self.window_ms)
            && (1..=MAX_SAFE).contains(&self.limit)
            && self.remaining <= self.limit
            && self.next_available_in_ms <= self.fully_released_in_ms
            && self.fully_released_in_ms <= self.window_ms
            && unused == (self.next_available_in_ms == 0)
            && (!unused || self.fully_released_in_ms == 0)
    }

    /// Frames that still count, including those of an earlier connection.
    pub fn used(&self) -> u64 {
        self.limit - self.remaining
    }
}

/// What both sides agreed on for one connection. A capability counts only after the controller has confirmed it.
pub struct Negotiated {
    pub epoch: String,
    pub connection_id: String,
    pub identity_version: u64,
    /// The application that the controller has recognized.
    pub host_id: Option<String>,
    pub shared_queue: bool,
    pub remote_models: bool,
    pub remote_results: bool,
    pub desktop_wait: bool,
    pub batch_sync: bool,
    pub area_change: bool,
    /// Ordinary questions only. Tool approval has no route through this grant.
    pub remote_approval: bool,
    pub remote_questions: bool,
    /// None if the count was missing or contradictory. The connection stays, but nothing says how much may be sent.
    pub budget: Option<FrameBudgetSnapshot>,
    pub(super) resume_token: Zeroizing<String>,
}
impl Negotiated {
    /// Read the first frame of a connection. Capabilities that this version does not know are ignored; everything that
    /// a mounted connection depends on has to be there.
    pub fn from_hello(raw: &[u8]) -> Outcome<Self> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Hello {
            #[serde(rename = "type")]
            kind: String,
            epoch: String,
            connection_id: String,
            identity_version: u64,
            #[serde(default)]
            host_id: Option<String>,
            #[serde(default, rename = "hostBindingV1")]
            host_binding: bool,
            #[serde(default, rename = "mountV1")]
            mount: bool,
            #[serde(default, rename = "remoteQueueV1")]
            remote_queue: bool,
            #[serde(default, rename = "unifiedQueueV1")]
            unified_queue: bool,
            #[serde(default, rename = "remoteModelsV1")]
            remote_models: bool,
            #[serde(default, rename = "remoteResultsV1")]
            remote_results: bool,
            #[serde(default, rename = "desktopWaitV1")]
            desktop_wait: bool,
            #[serde(default, rename = "remoteApprovalV1")]
            remote_approval: bool,
            #[serde(default, rename = "remoteQuestionsV1")]
            remote_questions: bool,
            #[serde(default, rename = "areaChangeV1")]
            area_change: bool,
            #[serde(default, rename = "batchSyncV1")]
            batch_sync: bool,
            #[serde(default)]
            resume_token: String,
            #[serde(default)]
            frame_budget: Value,
        }
        if raw.len() > SMALL {
            return Err(Issue::Invalid);
        }
        let hello: Hello = rest(fields(raw)?)?;
        if hello.kind != "hello"
            || !opaque(&hello.epoch)
            || !opaque(&hello.connection_id)
            || !(1..=MAX_SAFE).contains(&hello.identity_version)
        {
            return Err(Issue::Invalid);
        }
        if !hello.host_binding || !hello.mount {
            return Err(Issue::Unsupported);
        }
        let resume_token = Zeroizing::new(hello.resume_token);
        if !token(&resume_token) {
            return Err(Issue::Invalid);
        }
        Ok(Self {
            epoch: hello.epoch,
            connection_id: hello.connection_id,
            identity_version: hello.identity_version,
            host_id: hello.host_id,
            shared_queue: hello.remote_queue && hello.unified_queue,
            remote_models: hello.remote_models,
            remote_results: hello.remote_results,
            desktop_wait: hello.desktop_wait,
            batch_sync: hello.batch_sync,
            area_change: hello.area_change,
            remote_approval: hello.remote_approval
                && hello.desktop_wait
                && hello.remote_queue
                && hello.unified_queue,
            remote_questions: hello.remote_questions
                && hello.desktop_wait
                && hello.remote_queue
                && hello.unified_queue,
            budget: FrameBudgetSnapshot::read(hello.frame_budget),
            resume_token,
        })
    }
}

/// A token travels in a header and nowhere else.
pub(super) fn token(value: &str) -> bool {
    (16..=256).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_graphic())
}

/// Numbers for our own requests.
pub(super) fn fresh_request() -> String {
    Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests;
