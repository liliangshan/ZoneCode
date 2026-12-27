//! Recover project HTTP evidence without reconstructing requests or accepting the CLI's guesses.
use crate::{
    http_tool,
    mcp::receipts::{CredentialReview, Lost},
    storage::{
        Area, Store,
        credentials::receipt::{Receipt, Stage},
    },
};
use serde_json::{Value, json};
use std::collections::HashSet;
use uuid::Uuid;

pub(in crate::runtime) const PREFIX: &str = "project-http:";

fn verdict(stage: Stage) -> &'static str {
    match stage {
        Stage::Unknown => {
            "Project HTTP request: outcome unknown; it may have taken effect. Check the actual state first. Do not replay."
        }
        Stage::Undelivered => {
            "Project HTTP request: response received, result not delivered. Check the actual state first. Do not replay."
        }
        Stage::Withheld => {
            "Project HTTP request: response received, content withheld. Check the actual state first. Do not replay."
        }
        Stage::CheckedApplied => {
            "Project HTTP request: the user confirmed it took effect. Do not replay."
        }
        Stage::CheckedNotApplied => {
            "Project HTTP request: the user confirmed no effect. Do not replay automatically."
        }
    }
}

/// No record from another area or context can rewrite this history. A missing tool block (e.g.
/// interrupted CLI journal) gets a fixed note, not an invented user turn or a replay instruction.
pub(in crate::runtime) fn correct(
    store: &Store,
    project: Uuid,
    area: Area,
    conversation: (Uuid, u64),
    body: &mut Value,
) -> Option<String> {
    let rows = match Receipt::read(store, project) {
        Ok(rows) => rows,
        Err(_) => return Some(
            "Project HTTP receipts unavailable. Check effects before continuing. Do not replay."
                .into(),
        ),
    };
    let scoped: std::collections::HashMap<_, _> = rows
        .iter()
        .filter(|r| r.area == area && (r.conversation, r.context) == conversation)
        .map(|r| (r.call.as_str(), r.stage))
        .collect();
    if scoped.is_empty() {
        return None;
    }
    let mut matched = HashSet::new();
    let mut found = HashSet::new();
    for turn in body
        .get_mut("messages")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let assistant = turn["role"] == "assistant";
        let user = turn["role"] == "user";
        for part in turn
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if assistant
                && part["type"] == "tool_use"
                && let Some(id) = part["id"].as_str()
                && scoped.contains_key(id)
            {
                if part["name"] == http_tool::NAME && part["input"].get("credential").is_some() {
                    matched.insert(id.to_owned());
                } else {
                    matched.remove(id);
                }
            }
            if user
                && part["type"] == "tool_result"
                && let Some(id) = part["tool_use_id"].as_str()
                && matched.remove(id)
            {
                let message = verdict(scoped[id]);
                found.insert(id.to_owned());
                part["content"] = json!([{"type":"text","text":message}]);
                part["is_error"] = true.into();
            }
        }
    }
    let mut notes = Vec::new();
    for row in rows
        .iter()
        .filter(|r| r.area == area && (r.conversation, r.context) == conversation)
    {
        let message = verdict(row.stage);
        if !found.contains(&row.call) && row.stage.pending() && !notes.contains(&message) {
            notes.push(message);
        }
    }
    (!notes.is_empty()).then(|| notes.join("\n"))
}

pub(in crate::runtime) fn lost(
    store: &Store,
    project: Uuid,
    active: &HashSet<Uuid>,
) -> crate::storage::Result<Vec<Lost>> {
    Ok(Receipt::read(store, project)?
        .into_iter()
        .rev()
        .filter(|r| r.stage.pending() && !active.contains(&r.execution))
        .map(|row| Lost {
            id: format!("{PREFIX}{}", row.witness()),
            service: "ZoneCode".into(),
            tool: http_tool::FETCH.into(),
            at: None,
            credential: Some(CredentialReview {
                area: row.area,
                execution: row.execution,
                stage: match row.stage {
                    Stage::Withheld => "withheld",
                    Stage::Undelivered => "undelivered",
                    _ => "unknown",
                },
            }),
        })
        .collect())
}
