//! The CLI's WebSearch sends a request of its own, in which the provider does the searching.
//! Map that request and its real sources, as the VS Code extension does. Nothing here opens a URL.
use super::{Failure, Protocol, Result, Value, json};
use std::collections::BTreeMap;

const PROMPT: &str = "Perform a web search for the query: ";
const UNVERIFIED: &str = "\n\n[Search evidence: the provider returned answer text without structured search records. Any links above are provider-generated answer links; live search execution is not independently verified.]";

/// Only the provider-side tool, never the CLI's own function named WebSearch.
fn native(tool: &Value) -> bool {
    tool["name"] == "web_search"
        && tool["type"]
            .as_str()
            .and_then(|kind| kind.strip_prefix("web_search_"))
            .is_some_and(|date| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
}

fn prompt(body: &Value) -> Option<&str> {
    let rows = body["messages"].as_array().filter(|rows| rows.len() == 1)?;
    let row = rows.first().filter(|row| row["role"] == "user")?;
    let content = &row["content"];
    content
        .as_str()
        .or_else(|| match content.as_array()?.as_slice() {
            [part] if part["type"] == "text" => part["text"].as_str(),
            _ => None,
        })
}

pub(crate) fn requested(body: &Value) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|tools| tools.iter().any(native))
}

/// The search for exactly this query, with no other tool beside it.
pub(crate) fn searches(body: &Value, query: &str) -> bool {
    body["stream"] == true
        && body["tools"]
            .as_array()
            .is_some_and(|tools| tools.len() == 1)
        && requested(body)
        && prompt(body).and_then(|text| text.strip_prefix(PROMPT)) == Some(query)
}

fn domains(value: &Value) -> Result<Vec<&str>> {
    match value {
        Value::Null => Ok(vec![]),
        Value::Array(names) => names
            .iter()
            .map(|name| {
                name.as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or(Failure::Search)
            })
            .collect(),
        _ => Err(Failure::Search),
    }
}

/// An exclusion cannot be passed on. Refuse it instead of silently searching more than was asked.
pub(super) fn apply(body: &mut Value, source: &Value, protocol: Protocol) -> Result<()> {
    let tool = source["tools"]
        .as_array()
        .and_then(|tools| tools.iter().find(|tool| native(tool)))
        .ok_or(Failure::Search)?;
    if !domains(&tool["blocked_domains"])?.is_empty() {
        return Err(Failure::Search);
    }
    let mut mapped = json!({"type":"web_search"});
    let allowed = domains(&tool["allowed_domains"])?;
    if !allowed.is_empty() {
        mapped["filters"] = json!({"allowed_domains":allowed});
    }
    if tool["user_location"].is_object() {
        mapped["user_location"] = json!({"type":"approximate"});
        for key in ["city", "region", "country", "timezone"] {
            if let Some(value) = tool["user_location"][key].as_str() {
                mapped["user_location"][key] = value.into();
            }
        }
    }
    let responses = protocol == Protocol::V1Response;
    let forced = source["tool_choice"]["type"] == "tool";
    body["tools"] = json!([mapped]);
    body["tool_choice"] = match (forced, responses) {
        (false, _) => json!("auto"),
        (true, true) => json!({"type":"web_search"}),
        (true, false) => json!("required"),
    };
    if responses {
        body["include"] = json!(["web_search_call.action.sources"]);
    }
    Ok(())
}

/// Evidence of one search. Links are taken from structured fields only, never from the answer's prose.
#[derive(Clone, Default)]
pub(super) struct Found {
    query: String,
    items: BTreeMap<String, Value>,
    citations: Vec<Value>,
}

impl Found {
    pub(super) fn new(source: &Value) -> Self {
        let text = prompt(source).unwrap_or_default();
        Self {
            query: text.strip_prefix(PROMPT).unwrap_or(text).to_owned(),
            ..Self::default()
        }
    }

    /// A Responses item. The completed copy has the sources and replaces the first one.
    pub(super) fn item(&mut self, item: &Value) {
        if item["type"] == "web_search_call"
            && let Some(id) = item["id"].as_str().filter(|id| !id.is_empty())
        {
            self.items.insert(id.to_owned(), item.clone());
        }
        for part in item["content"].as_array().into_iter().flatten() {
            for note in part["annotations"].as_array().into_iter().flatten() {
                if note["type"] == "url_citation" {
                    self.citations.push(note.clone());
                }
            }
        }
    }

    /// Chat Completions gateways have no common place for sources. Returns whether there were any.
    pub(super) fn chat(&mut self, value: &Value) -> bool {
        let before = self.citations.len();
        for key in [
            "annotations",
            "citations",
            "search_results",
            "web_search_results",
        ] {
            for entry in value[key].as_array().into_iter().flatten() {
                self.citations.push(match entry {
                    Value::String(url) => json!({"url":url}),
                    _ if entry["url_citation"].is_object() => entry["url_citation"].clone(),
                    _ => entry.clone(),
                });
            }
        }
        self.citations.len() > before
    }

    /// The blocks that the CLI reads, or an error: an answer without any search must not look like one.
    pub(super) fn blocks(&self, protocol: Protocol, text: &str) -> Result<Vec<Value>> {
        if protocol == Protocol::V1Response {
            if self.items.is_empty() {
                return Err(Failure::Search);
            }
            let only = self.items.len() == 1;
            let mut blocks = Vec::new();
            for (id, item) in &self.items {
                let action = &item["action"];
                let sources = action["sources"].as_array().map_or(&[][..], Vec::as_slice);
                let cited = self
                    .citations
                    .iter()
                    .filter(|c| only || sources.iter().any(|s| s["url"] == c["url"]));
                let query = action["query"].as_str().unwrap_or(&self.query);
                let found = if item["status"] == "completed" {
                    links(sources.iter().chain(cited))
                } else {
                    vec![]
                };
                blocks.extend(pair(id, query, found));
            }
            blocks.push(json!({"type":"text","text":text}));
            return Ok(blocks);
        }
        let found = links(self.citations.iter());
        if !found.is_empty() {
            let mut blocks = pair("chat", &self.query, found);
            blocks.push(json!({"type":"text","text":text}));
            return Ok(blocks);
        }
        if text.trim().is_empty() {
            return Err(Failure::Search);
        }
        Ok(vec![
            json!({"type":"text","text":format!("{text}{UNVERIFIED}")}),
        ])
    }
}

/// One entry per URL, with a real title if any record has one.
fn links<'a>(values: impl Iterator<Item = &'a Value>) -> Vec<Value> {
    let mut found: Vec<(&str, &str)> = Vec::new();
    for value in values {
        let Some(address) = value["url"].as_str() else {
            continue;
        };
        if !url::Url::parse(address).is_ok_and(|u| {
            matches!(u.scheme(), "http" | "https")
                && u.username().is_empty()
                && u.password().is_none()
        }) {
            continue;
        }
        let title = value["title"]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(address);
        match found.iter_mut().find(|(known, _)| *known == address) {
            Some(known) if known.1 == address => known.1 = title,
            Some(_) => {}
            None => found.push((address, title)),
        }
    }
    found
        .into_iter()
        .map(|(url, title)| json!({"type":"web_search_result","url":url,"title":title}))
        .collect()
}

fn pair(id: &str, query: &str, found: Vec<Value>) -> Vec<Value> {
    let id = format!("srvtoolu_{id}");
    let content = if found.is_empty() {
        json!({"type":"web_search_tool_result_error","error_code":"unavailable"})
    } else {
        found.into()
    };
    vec![
        json!({"type":"server_tool_use","id":id,"name":"web_search","input":{"query":query}}),
        json!({"type":"web_search_tool_result","tool_use_id":id,"content":content}),
    ]
}
