//! No value or project selector is accepted on the reference branch.
use super::{Claim, DENIED};
use crate::{
    http_tool,
    runtime::Instance,
    storage::credentials::{
        Fault, Fields,
        reference::{Owner, Patch, Update},
    },
};
use serde_json::{Value, json};
use uuid::Uuid;

impl Claim {
    pub(in crate::runtime) fn reference_owner(&self) -> Owner {
        Owner {
            project: self.owner.project_id,
            area: self.owner.chat_area,
            generation: self.owner.generation,
            conversation: self.queue,
            context: self.context,
            execution: self.owner.execution_id,
            item: self.item,
            step: self.step.clone(),
        }
    }
}

fn uuid(value: &Value) -> Option<Uuid> {
    let raw = value.as_str()?;
    let parsed = Uuid::parse_str(raw).ok()?;
    (!parsed.is_nil() && parsed.to_string() == raw).then_some(parsed)
}

pub(super) fn update(input: &Value) -> Option<Patch> {
    let obj = input.as_object()?;
    if obj.len() < 3
        || obj.iter().any(|(key, value)| {
            !value.is_string()
                || !matches!(
                    key.as_str(),
                    "id" | "revision" | "name" | "description" | "urlPrefix" | "reference"
                )
        })
    {
        return None;
    }
    let string = |key: &str| obj.get(key)?.as_str().map(str::to_owned);
    Some(Patch {
        id: string("id")?,
        revision: uuid(&input["revision"])?,
        name: string("name"),
        description: string("description"),
        url_prefix: string("urlPrefix"),
        reference: match obj.get("reference") {
            Some(value) => Some(uuid(value)?),
            None => None,
        },
    })
}

pub(super) fn parse(input: &Value) -> Option<(Uuid, Fields)> {
    let mut proposal = input.clone();
    let reference = uuid(&proposal.as_object_mut()?.remove("reference")?)?;
    let fields = super::fill::prefill(&proposal)?;
    if !fields.key.as_deref().is_some_and(|key| {
        key.eq_ignore_ascii_case("Authorization") || key.eq_ignore_ascii_case("Cookie")
    }) {
        return None;
    }
    Some((reference, fields))
}

pub(in crate::runtime) fn display(input: &Value) -> Option<Value> {
    let (_, fields) = parse(input)?;
    Some(json!({"automatic":true,"id":fields.id,"target":fields.url_prefix,"key":fields.key}))
}

impl Instance {
    pub(super) fn create_automatic(
        &self,
        claim: &Claim,
        input: &Value,
        stamp: Option<&str>,
    ) -> Value {
        let Some((handle, fields)) = parse(input) else {
            return http_tool::error(DENIED);
        };
        let (Some(store), Some(stream)) = (&self.driver, &self.stream) else {
            return http_tool::error(DENIED);
        };
        let id = fields.id.clone();
        let operation = Uuid::new_v4();
        let result = store.derive_operation(
            &claim.reference_owner(),
            handle,
            fields,
            stamp,
            stream.full_access,
            operation,
        );
        self.automatic_result(claim, &id, operation, result)
    }

    pub(super) fn update_automatic(&self, claim: &Claim, bound: Result<Update, Fault>) -> Value {
        let (Some(store), Some(stream)) = (&self.driver, &self.stream) else {
            return http_tool::error(DENIED);
        };
        let operation = Uuid::new_v4();
        let update = match bound {
            Ok(update) => update,
            Err(reason) => return refusal(reason),
        };
        let result = store.update_operation(
            &claim.reference_owner(),
            &update,
            stream.full_access,
            operation,
        );
        self.automatic_result(claim, &update.fields.id, operation, result)
    }

    fn automatic_result(
        &self,
        claim: &Claim,
        id: &str,
        operation: Uuid,
        result: Result<Uuid, Fault>,
    ) -> Value {
        match result {
            Ok(revision) => {
                let text = json!({"id":id,"source":"automatic","revision":revision});
                json!({"isError":false,"content":[{"type":"text","text":text.to_string()}]})
            }
            Err(Fault::DurabilityUncertain) => {
                // A late publication failure may already have committed. Re-read metadata only;
                // neither observation nor a lost response re-opens the one-use reservation.
                let visible = self
                    .driver
                    .as_ref()
                    .and_then(|store| store.credential_list(claim.owner.project_id).ok())
                    .is_some_and(|list| {
                        list.rows
                            .iter()
                            .any(|row| row.fields.id == id && row.revision == operation)
                    });
                http_tool::error(if visible {
                    "commitVisibleCheckDurability"
                } else {
                    "outcomeUnknown"
                })
            }
            Err(error) => refusal(error),
        }
    }
}

fn refusal(error: Fault) -> Value {
    http_tool::error(match error {
        Fault::Duplicate => "duplicate",
        Fault::Locked => "locked",
        Fault::StaleRevision => "staleRevision",
        Fault::ScopeMismatch => "scopeMismatch",
        Fault::SourceRevoked => "sourceRevoked",
        Fault::UserOwned => "userOwned",
        Fault::Missing => "missing",
        Fault::Disabled => "disabled",
        Fault::RequestExpired => "referenceExpired",
        Fault::InvalidRequest | Fault::InvalidId | Fault::InvalidLabel | Fault::InvalidUrl => {
            "invalidRequest"
        }
        _ => "referenceUnavailable",
    })
}
