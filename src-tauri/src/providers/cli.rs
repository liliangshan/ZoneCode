//! Convert CLI messages to the already-bound native destination. Never consult the current sidebar or credentials again.
use super::{BoundRequest, Effort, Failure, Protocol, Result, Tool, Turn, Value, decode, json};
use crate::storage::{CacheMode, ReasoningMode};
use tokio::io::{AsyncWrite, AsyncWriteExt};

/// Only textual content can be flattened. Unsupported content must not be silently sent as an empty prompt.
fn text(v: &Value) -> Result<String> {
    if let Some(s) = v.as_str() {
        return Ok(s.to_owned());
    }
    let mut parts = Vec::new();
    for part in v.as_array().ok_or(Failure::Configuration)? {
        if part["type"] != "text" {
            return Err(Failure::Configuration);
        }
        parts.push(part["text"].as_str().ok_or(Failure::Configuration)?);
    }
    Ok(parts.join("\n"))
}

/// Only copy the hint at the declared block boundary, never into tool arguments or image data.
fn marked(mut output: Value, source: &Value, pass: bool) -> Value {
    if pass && let Some(hint) = source.get("cache_control") {
        output["cache_control"] = hint.clone();
    }
    output
}
fn text_part(part: &Value, responses: bool, role: &str, pass: bool) -> Value {
    let kind = if !responses {
        "text"
    } else if role == "assistant" {
        "output_text"
    } else {
        "input_text"
    };
    marked(json!({"type":kind,"text":part["text"]}), part, pass)
}

/// Convert only image blocks; ordinary text and tool arguments are never scanned for data URIs.
fn picture(part: &Value, responses: bool, pass: bool) -> Result<Value> {
    let source = &part["source"];
    let url = match source["type"].as_str() {
        Some("url") => source["url"]
            .as_str()
            .filter(|v| v.starts_with("https://"))
            .ok_or(Failure::Configuration)?
            .to_owned(),
        Some("base64") => {
            let mime = source["media_type"]
                .as_str()
                .filter(|s| matches!(*s, "image/png" | "image/jpeg" | "image/gif" | "image/webp"))
                .ok_or(Failure::Configuration)?;
            let data = source["data"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or(Failure::Configuration)?;
            format!("data:{mime};base64,{data}")
        }
        _ => return Err(Failure::Configuration),
    };
    Ok(marked(
        if responses {
            json!({"type":"input_image","image_url":url})
        } else {
            json!({"type":"image_url","image_url":{"url":url}})
        },
        part,
        pass,
    ))
}

/// Determined by the relay after ownership checks, not by a field in the CLI request.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstructionLayout {
    Original,
    /// Ordinary Chat Completions: keep the merged system prefix, but route by chat session.
    ChatCompletions,
    Developer,
}

const SHORT_INSTRUCTIONS: &str = "Follow the developer instructions.";

/// The extension joins top-level text unless individual breakpoints need a
/// container. Historical reminders always retain their own block boundaries.
fn developer(content: &Value, flat: Option<&str>, pass: bool) -> Result<Value> {
    let parts = content.as_array();
    let keep_parts =
        pass && parts.is_some_and(|p| p.iter().any(|b| b.get("cache_control").is_some()));
    let content = if let Some(s) = flat.filter(|_| !keep_parts).or_else(|| content.as_str()) {
        json!([{"type":"input_text","text":s}])
    } else {
        let parts = parts.ok_or(Failure::Configuration)?;
        if !parts
            .iter()
            .all(|p| p["type"] == "text" && p["text"].is_string())
        {
            return Err(Failure::Configuration);
        }
        Value::Array(
            parts
                .iter()
                .map(|p| text_part(p, true, "developer", pass))
                .collect(),
        )
    };
    Ok(json!({"role":"developer","content":content}))
}

/// Keep system instructions in exactly one place. Never infer a prefix from history.
fn dialogue(
    source: &Value,
    system: &str,
    responses: bool,
    pass: bool,
    layout: InstructionLayout,
) -> Result<Value> {
    let mut rows = Vec::new();
    let ordered = layout == InstructionLayout::Developer;
    if ordered {
        if !system.trim().is_empty() {
            rows.push(developer(&source["system"], Some(system), pass)?);
        }
    } else if !source["system"].is_null() && (!responses || pass) {
        let content = if pass && let Some(parts) = source["system"].as_array() {
            Value::Array(
                parts
                    .iter()
                    .map(|p| text_part(p, responses, "system", true))
                    .collect(),
            )
        } else {
            system.into()
        };
        rows.push(json!({"role":"system","content":content}));
    }
    for row in source["messages"]
        .as_array()
        .ok_or(Failure::Configuration)?
    {
        if ordered && row["role"] == "system" {
            let content = &row["content"];
            // Empty slots in older transcripts do not represent an instruction.
            if !content.as_array().is_some_and(Vec::is_empty)
                && !content.as_str().is_some_and(|s| s.trim().is_empty())
            {
                rows.push(developer(content, None, pass)?);
            }
            continue;
        }
        let role = row["role"]
            .as_str()
            .filter(|v| matches!(*v, "assistant" | "user"))
            .ok_or(Failure::Configuration)?;
        if let Some(s) = row["content"].as_str() {
            if ordered {
                let kind = if role == "assistant" {
                    "output_text"
                } else {
                    "input_text"
                };
                rows.push(json!({"role":role,"content":[{"type":kind,"text":s}]}));
            } else {
                rows.push(json!({"role":role,"content":s}));
            }
            continue;
        }
        // Keep every image and its relative order inside one user turn for both alternative APIs.
        let parts = row["content"].as_array().ok_or(Failure::Configuration)?;
        if !ordered
            && role == "user"
            && parts.iter().any(|p| p["type"] == "image")
            && !parts.iter().any(|p| p["type"] == "tool_result")
        {
            let mut content = Vec::new();
            for part in parts {
                match part["type"].as_str() {
                    Some("text") => content.push(text_part(part, responses, role, pass)),
                    Some("image") => content.push(picture(part, responses, pass)?),
                    _ => return Err(Failure::Configuration),
                }
            }
            rows.push(json!({"role":role,"content":content}));
            continue;
        }
        let mut calls = Vec::new();
        let mut attachments = Vec::new();
        // A CLI text block is a part, not another turn. Flush at each tool
        // boundary so that calls and results stay paired and in order.
        let mut content = Vec::new();
        let flush = |rows: &mut Vec<Value>, content: &mut Vec<Value>| {
            if !content.is_empty() {
                rows.push(json!({"role":role,"content":std::mem::take(content)}));
            }
        };
        for part in parts {
            match part["type"].as_str() {
                Some("text") if ordered => {
                    let text = part["text"].as_str().ok_or(Failure::Configuration)?;
                    if !text.is_empty() {
                        content.push(text_part(part, true, role, pass));
                    }
                }
                Some("image") if ordered && role == "user" => {
                    content.push(picture(part, true, pass)?)
                }
                Some("text") if pass => {
                    rows.push(json!({"role":role,"content":[text_part(part,responses,role,true)]}))
                }
                Some("text") => rows.push(json!({"role":role,"content":part["text"]})),
                Some("thinking" | "redacted_thinking") => {}
                Some("tool_use") if role == "assistant" => {
                    flush(&mut rows, &mut content);
                    let args = part["input"].to_string();
                    if responses {
                        rows.push(json!({"type":"function_call","call_id":part["id"],"name":part["name"],"arguments":args}));
                    } else {
                        calls.push(json!({"type":"function","id":part["id"],"function":{"name":part["name"],"arguments":args}}));
                    }
                }
                Some("image") if role == "user" => {
                    attachments.push(picture(part, responses, pass)?)
                }
                Some("tool_result") if role == "user" => {
                    flush(&mut rows, &mut content);
                    let output = if let Some(items) = part["content"].as_array() {
                        let mut lines = Vec::new();
                        for item in items {
                            match item["type"].as_str() {
                                Some("image") => attachments.push(picture(item, responses, pass)?),
                                Some("text") => {
                                    lines.push(item["text"].as_str().ok_or(Failure::Configuration)?)
                                }
                                _ => return Err(Failure::Configuration),
                            }
                        }
                        lines.join("\n")
                    } else {
                        text(&part["content"])?
                    };
                    rows.push(if responses {json!({"type":"function_call_output","call_id":part["tool_use_id"],"output":output})}
                        else {json!({"role":"tool","tool_call_id":part["tool_use_id"],"content":output})});
                }
                _ => return Err(Failure::Configuration),
            }
        }
        if !attachments.is_empty() {
            rows.push(json!({"role":"user","content":attachments}));
        }
        flush(&mut rows, &mut content);
        if !calls.is_empty() {
            rows.push(json!({"role":"assistant","content":null,"tool_calls":calls}));
        }
    }
    Ok(Value::Array(rows))
}

/// Declared by the CLI in its own request header and checked by the private listener.
fn betas(source: &Value) -> impl Iterator<Item = &str> {
    source["betas"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
}

/// A conversation can start on another provider. Its converted thinking has no Anthropic signature,
/// and empty text is not valid input either; one such block rejects the entire request.
/// Signed thinking stays exactly as it is, also for the provider's cache.
fn drop_foreign_blocks(body: &mut Value) {
    let Some(rows) = body["messages"].as_array_mut() else {
        return;
    };
    rows.retain_mut(|row| {
        let assistant = row["role"] == "assistant";
        let Some(parts) = row["content"].as_array_mut() else {
            return true;
        };
        let before = parts.len();
        parts.retain(|part| match part["type"].as_str() {
            Some("text") => part["text"] != "",
            // Real signatures are hundreds of characters; converters use nothing or a UUID.
            Some("thinking") if assistant => {
                part["signature"].as_str().is_some_and(|s| s.len() >= 64)
            }
            _ => true,
        });
        before == 0 || !parts.is_empty()
    });
}

fn strip_cache_hints(body: &mut Value) {
    fn remove(value: &mut Value) {
        if let Some(block) = value.as_object_mut() {
            block.remove("cache_control");
        }
    }
    remove(body);
    for key in ["system", "tools"] {
        if let Some(items) = body.get_mut(key).and_then(Value::as_array_mut) {
            items.iter_mut().for_each(remove);
        }
    }
    if let Some(messages) = body["messages"].as_array_mut() {
        for row in messages {
            if let Some(parts) = row["content"].as_array_mut() {
                parts.iter_mut().for_each(remove);
            }
        }
    }
}

mod output;
pub(crate) use output::ResponseProgress;
use output::{Events, HEADER, Tracked, emit};

/// Observation stays in-process. The final signal precedes any executable tool or terminal frame.
pub(crate) enum RequestSignal<'a> {
    /// Exactly what is about to be sent, without the address or the key. Only for the local copy.
    Prepared(&'a Value),
    /// The service's own explanation, shortened and without the key. Only for the local copy.
    Refused(&'a str),
    /// The connection failed because of a time limit.
    TimedOut,
    Sending,
    /// Only used by the execution-local maintenance diagnostic, never by the renderer.
    SummaryStatus(u16),
    Response(&'a str),
    /// Only Responses summary blocks are explicitly public. No reasoning text crosses here.
    PublicSummary,
    Completed(&'a super::Answer),
    Retry(Retry),
}

/// The bound turn has to be the exact tail. Only native text context may come first.
fn ends_with_blocks(parts: &[Value], expected: &[Value], noted: bool) -> bool {
    let Some(start) = parts.len().checked_sub(expected.len()) else {
        return false;
    };
    let (prefix, tail) = parts.split_at(start);
    let last = expected.len().saturating_sub(1);
    prefix.iter().all(|p| p["type"] == "text")
        && tail
            .iter()
            .zip(expected)
            .enumerate()
            .all(|(i, (part, wanted))| {
                part["type"] == wanted["type"]
                    && match wanted["type"].as_str() {
                        Some("image") => part["source"] == wanted["source"],
                        Some("text") => {
                            part["text"] == wanted["text"]
                                || (noted
                                    && i == last
                                    && part["text"].as_str().and_then(|s| s.strip_suffix('\n'))
                                        == wanted["text"].as_str())
                        }
                        _ => false,
                    }
            })
}

fn accepts_blocks(parts: &[Value], expected: &[Value]) -> bool {
    let images = expected.iter().filter(|p| p["type"] == "image").count();
    ends_with_blocks(parts, expected, false)
                // Newer CLIs append one location note per image, after a line break.
                || (images > 0
                    && parts
                        .len()
                        .checked_sub(images)
                        .map(|n| parts.split_at(n))
                        .is_some_and(|(turn, notes)| {
                            notes.iter().all(image_note) && ends_with_blocks(turn, expected, true)
                        }))
}

fn image_note(part: &Value) -> bool {
    part["type"] == "text"
        && part["text"].as_str().is_some_and(|s| {
            s.starts_with("[Image: source: ") && s.ends_with(']') && !s.contains(['\n', '\r'])
        })
}

impl BoundRequest {
    /// Admit only the original user input or a continuation for the exact tool IDs in the preceding response.
    pub(crate) fn accepts_cli(&self, body: &Value, continuation: Option<&[String]>) -> bool {
        if body["stream"] != true {
            return false;
        }
        let Some(last) = body["messages"]
            .as_array()
            .and_then(|m| m.last())
            .filter(|m| m["role"] == "user")
        else {
            return false;
        };
        let value = &last["content"];
        if let Some(expected) = continuation {
            let Some(parts) = value.as_array() else {
                return false;
            };
            let Some(ids) = parts
                .iter()
                .filter(|p| p["type"] == "tool_result")
                .map(|p| p["tool_use_id"].as_str())
                .collect::<Option<Vec<_>>>()
            else {
                return false;
            };
            return !expected.is_empty()
                && ids.len() == expected.len()
                && expected.iter().all(|id| ids.contains(&id.as_str()));
        }
        // The CLI can prepend native context and add cache hints. Match the ordered tail, including
        // the exact image bytes, so a stripped image can never be billed as a text-only request.
        if let Some(expected) = &self.blocks {
            let Some(parts) = value.as_array() else {
                return false;
            };
            return accepts_blocks(parts, expected);
        }
        // The installed CLI expands /compact into a summary request rather than sending the
        // literal command. Only accept that form for a bound manual compaction with its own arguments.
        let prompt = self.prompt.trim();
        let (name, args) = prompt
            .split_once(char::is_whitespace)
            .unwrap_or((prompt, ""));
        if self.identity().2 == super::ModelRole::Compaction
            && name.eq_ignore_ascii_case("/compact")
        {
            let last_text = value
                .as_str()
                .or_else(|| value.as_array()?.last()?["text"].as_str());
            return last_text.is_some_and(|s| {
                s.starts_with("CRITICAL: Respond with TEXT ONLY. Do NOT call any tools.")
                    && s.contains("<summary>")
                    && s.contains(args.trim())
            });
        }
        value.as_str() == Some(self.prompt.as_str())
            || value.as_array().is_some_and(|parts| {
                parts
                    .iter()
                    .rev()
                    .find(|p| p["type"] == "text")
                    .and_then(|p| p["text"].as_str())
                    .is_some_and(|s| {
                        s == self.prompt
                            || s.strip_suffix(&self.prompt)
                                .is_some_and(|prefix| prefix.ends_with('\n'))
                    })
            })
    }

    /// Only admitted main-chat layouts can use the bound session for routing.
    /// Child agents and internal requests share the target, not its chat identity.
    fn gateway_session(&self, layout: InstructionLayout) -> Option<super::Uuid> {
        use InstructionLayout::{ChatCompletions, Developer};
        let settings = &self.target.settings;
        self.session.filter(|id| {
            !id.is_nil()
                && matches!(
                    (self.target.protocol, layout),
                    (Protocol::V1Response, Developer)
                        | (Protocol::OpenaiCompatible, ChatCompletions)
                )
                && (settings.explicit_cache || settings.cache_mode != CacheMode::Off)
        })
    }

    /// Keep the CLI's own context on native Messages. For other protocols use the existing Rust tool/effort mapping.
    pub(super) fn cli_body(
        &self,
        source: &Value,
        tools: &[Tool<'_>],
        layout: InstructionLayout,
    ) -> Result<Value> {
        let policy = self.policy();
        let limit = source["max_tokens"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or(Failure::Configuration)?;
        let mut body = self.target.body(
            &Turn {
                // The template is replaced below by the actual messages. Never inject a text
                // block into an image-only turn, or accept an empty unbound prompt.
                prompt: if self.blocks.is_some() && self.prompt.trim().is_empty() {
                    "attachment"
                } else {
                    &self.prompt
                },
                tools,
                stream: true,
                limit,
            },
            policy.reasoning_effort,
        )?;
        let settings = &self.target.settings;
        if self.target.protocol == Protocol::Anthropic {
            for key in [
                "system",
                "messages",
                "tools",
                "tool_choice",
                "thinking",
                "stop_sequences",
                "cache_control",
            ] {
                if let Some(value) = source.get(key) {
                    body[key] = value.clone();
                }
            }
            drop_foreign_blocks(&mut body);
            // Together with the CLI's product name, this is how gateways recognize its requests and
            // keep the betas that its other fields, such as deferred tools, depend on.
            if let Some(id) = source["metadata"]["user_id"].as_str() {
                body["metadata"] = json!({"user_id":id});
            }
            if settings.cache_mode == CacheMode::Off {
                strip_cache_hints(&mut body);
            }
            if let Some(config) = source["output_config"].as_object() {
                for (key, value) in config {
                    if key != "effort" || policy.reasoning_effort == Effort::Auto {
                        body["output_config"][key] = value.clone();
                    }
                }
            }
        } else {
            let responses = self.target.protocol == Protocol::V1Response;
            if settings.reasoning_mode == ReasoningMode::Passthrough {
                if policy.reasoning_effort == Effort::Auto
                    && source["thinking"]["type"] == "enabled"
                    && let Some(tokens) = source["thinking"]["budget_tokens"]
                        .as_u64()
                        .filter(|n| *n > 0)
                {
                    let effort = match tokens {
                        1..=4095 => "low",
                        4096..=16383 => "medium",
                        _ => "high",
                    };
                    if responses {
                        body["reasoning"]["effort"] = effort.into();
                    } else {
                        body["reasoning_effort"] = effort.into();
                    }
                }
                if responses && body["reasoning"].is_object() {
                    body["reasoning"]["summary"] = "auto".into();
                }
            }
            let pass = !settings.explicit_cache && settings.cache_mode == CacheMode::Passthrough;
            let system = if source["system"].is_null() {
                String::new()
            } else {
                text(&source["system"])?
            };
            if responses && !system.trim().is_empty() {
                if layout == InstructionLayout::Developer {
                    body["instructions"] = SHORT_INSTRUCTIONS.into();
                } else if !pass {
                    body["instructions"] = system.as_str().into();
                }
            }
            body[if responses { "input" } else { "messages" }] =
                dialogue(source, &system, responses, pass, layout)?;
            if super::web_search::requested(source) {
                super::web_search::apply(&mut body, source, self.target.protocol)?;
            }
            if pass
                && let (Some(tools), Some(original)) = (
                    body.get_mut("tools").and_then(Value::as_array_mut),
                    source["tools"].as_array(),
                )
            {
                for (tool, raw) in tools.iter_mut().zip(original) {
                    if let Some(hint) = raw.get("cache_control") {
                        tool["cache_control"] = hint.clone();
                    }
                }
            }
            // Some Responses gateways group automatic cache lookups by user/session
            // even without explicit breakpoints. Keep the extension's nested session
            // shape, but never copy CLI device, account or caller-supplied metadata.
            if responses && let Some(id) = self.gateway_session(layout) {
                let user = json!({"session_id": id}).to_string();
                body["metadata"] = json!({"session_id": id, "user_id": user});
                body["user"] = user.into();
            }
            if settings.explicit_cache
                && !system.trim().is_empty()
                && let Some(id) = self.session.filter(|id| !id.is_nil())
            {
                body["prompt_cache_key"] = id.to_string().into();
                body["prompt_cache_options"] = json!({"mode":"explicit","ttl":"30m"});
                if !responses {
                    body["messages"][0]["cache_control"] =
                        json!({"prompt_cache_breakpoint":{"mode":"explicit"}});
                }
            }
        }
        Ok(body)
    }

    #[cfg(test)]
    pub(crate) async fn relay_cli(
        &self,
        source: Value,
        out: &mut (impl AsyncWrite + Unpin + Send),
    ) -> Result<Vec<super::Call>> {
        self.relay_checked(
            source,
            out,
            &mut ResponseProgress::default(),
            || {},
            |_| Ok(()),
        )
        .await
    }

    /// What the service said about a refusal. A slow or endless answer is cut off.
    async fn explanation(&self, upstream: &mut reqwest::Response) -> String {
        const MOST: usize = 64 * 1024;
        let mut data = Vec::new();
        let read = async {
            while let Ok(Some(chunk)) = upstream.chunk().await {
                data.extend_from_slice(&chunk[..chunk.len().min(MOST - data.len())]);
                if data.len() == MOST {
                    break;
                }
            }
        };
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), read).await;
        let text = String::from_utf8_lossy(&data).into_owned();
        match self.target.key.as_ref().map(|key| std::str::from_utf8(key)) {
            Some(Ok(key)) if !key.is_empty() => text.replace(key, "[redacted]"),
            _ => text,
        }
    }

    /// Direct transport fixtures bypass runtime dispatch and have no children.
    #[cfg(test)]
    pub(crate) async fn relay_checked(
        &self,
        source: Value,
        out: &mut (impl AsyncWrite + Unpin + Send),
        progress: &mut ResponseProgress,
        fallback: impl FnOnce(),
        observe: impl FnMut(RequestSignal<'_>) -> Result<()>,
    ) -> Result<Vec<super::Call>> {
        let layout = crate::runtime::instruction_layout(self, &source, false);
        self.relay_with_layout(source, layout, out, progress, fallback, observe)
            .await
    }

    /// One upstream attempt. Only the already-admitted copy can receive storage URLs.
    pub(crate) async fn relay_with_layout(
        &self,
        mut source: Value,
        layout: InstructionLayout,
        out: &mut (impl AsyncWrite + Unpin + Send),
        progress: &mut ResponseProgress,
        fallback: impl FnOnce(),
        mut observe: impl FnMut(RequestSignal<'_>) -> Result<()>,
    ) -> Result<Vec<super::Call>> {
        use crate::storage::cloud::Transfer;
        // The provider runs this tool. It has no schema and never comes back as a call.
        let search = super::web_search::requested(&source);
        let tool_specs = source
            .get("tools")
            .filter(|_| !search)
            .cloned()
            .unwrap_or(Value::Null);
        let tools = tool_specs
            .as_array()
            .into_iter()
            .flatten()
            .map(|tool| {
                Ok(Tool {
                    name: tool["name"].as_str().ok_or(Failure::Configuration)?,
                    description: tool["description"].as_str().unwrap_or_default(),
                    schema: tool["input_schema"].clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // Validate the entire outgoing protocol and tool set before touching the bucket.
        let mut body = self.cli_body(&source, &tools, layout)?;
        let transfer = if let Some(admission) = &self.cloud {
            let mode = admission
                .rewrite(&mut source)
                .await
                .map_err(|_| Failure::Configuration)?;
            if matches!(mode, Transfer::Fallback) && admission.first_warning() {
                fallback();
            }
            if matches!(mode, Transfer::Linked(_)) {
                body = self.cli_body(&source, &tools, layout)?;
                admission.current().map_err(|_| Failure::Configuration)?;
            }
            mode
        } else {
            Transfer::Inline
        };
        let declared = betas(&source).collect::<Vec<_>>().join(",");
        // The private listener strips any body-supplied cliAgent and admits only
        // a bounded CLI header. Release the original history before encoding it.
        let agent = source["cliAgent"].as_str().map(str::to_owned);
        let found = search.then(|| super::web_search::Found::new(&source));
        drop(source);
        let mut request = self.target.post_stream(&body, agent.as_deref())?;
        // Set both fields before connect clones the request for retries. Never
        // derive a routing header from caller-supplied metadata or cache keys.
        if let Some(id) = self.gateway_session(layout) {
            let mut value = reqwest::header::HeaderValue::from_str(&id.to_string())
                .map_err(|_| Failure::Configuration)?;
            value.set_sensitive(true);
            request = request
                .header("x-session-id", value)
                .header("x-zcode-app-version", env!("CARGO_PKG_VERSION"));
        }
        if self.target.protocol == Protocol::Anthropic {
            request = request.header("accept", "application/json");
            if !declared.is_empty() {
                request = request.header("anthropic-beta", declared);
            }
        }
        #[cfg(test)]
        let request = match super::RELAY_TIMEOUT.try_with(|t| *t) {
            Ok(limit) => request.timeout(limit),
            Err(_) => request,
        };
        observe(RequestSignal::Prepared(&body))?;
        observe(RequestSignal::Sending)?;
        let compact = self.identity().2 == super::ModelRole::Compaction;
        let mut upstream = connect(request, compact, &mut observe).await?;
        if compact {
            observe(RequestSignal::SummaryStatus(upstream.status().as_u16()))?;
        }
        if !upstream.status().is_success() {
            observe(RequestSignal::Refused(
                &self.explanation(&mut upstream).await,
            ))?;
            return Err(Failure::Http(upstream.status().as_u16()));
        }
        // Keep streaming ordinary text. Once native tool frames start, hold the
        // suffix until complete arguments can be bound to the original execution.
        let mut output = Tracked {
            wire: out,
            progress,
        };
        let mut events = Events::new(&mut output, compact, transfer);
        let out = &mut events;
        let native = self.target.protocol == Protocol::Anthropic;
        let mut decoder = if compact {
            decode::Decoder::summary_stream(self.target.protocol)
        } else {
            decode::Decoder::new(self.target.protocol)
        };
        decoder.search = found;
        let mut total = 0usize;
        let mut current = None;
        let mut next_index = 0usize;
        if !native {
            decoder
                .capture_blocks(self.target.settings.reasoning_mode == ReasoningMode::Passthrough);
        }
        out.write(HEADER).await?;
        if !native {
            let message_id = format!("msg_{}", uuid::Uuid::new_v4());
            observe(RequestSignal::Response(&message_id))?;
            emit(out,json!({"type":"message_start","message":{"id":message_id,"type":"message","role":"assistant","model":self.target.model,"content":[],"usage":{},"stop_reason":null}})).await?;
        }
        loop {
            let chunk = match upstream.chunk().await {
                Ok(chunk) => chunk,
                Err(error) => {
                    if error.is_timeout() {
                        observe(RequestSignal::TimedOut)?;
                    }
                    return Err(Failure::Network);
                }
            };
            let Some(chunk) = chunk else {
                #[cfg(test)]
                let _ = super::RELAY_READ.try_with(|tx| tx.send(super::RelayRead::End(total)));
                break;
            };
            let remaining = 16 * 1024 * 1024 - total;
            total += chunk.len();
            #[cfg(test)]
            let _ = super::RELAY_READ.try_with(|tx| tx.send(super::RelayRead::Chunk(total)));
            if chunk.len() > remaining {
                // An earlier protocol rejection must not turn into a size error
                // just because the first excess byte arrived in the same read.
                if compact && remaining != 0 {
                    decoder.feed(&chunk[..remaining], &mut |_| {})?;
                }
                return Err(Failure::TooLarge);
            }
            let (done, bytes) = decoder.feed_wire(&chunk, &mut |_| {})?;
            // Bind before forwarding the chunk that completes message_start. Hold
            // even a text-only terminal chunk until its usage receipt is published.
            if let Some(id) = decoder.message_id.take() {
                observe(RequestSignal::Response(&id))?;
            }
            if native {
                out.hold |= decoder.has_calls() || done;
                out.native(bytes, decoder.native_boundary).await?;
            } else {
                // A search answer follows its sources, which are only known at the end.
                for (thinking, delta) in decoder.take_blocks().into_iter().filter(|_| !search) {
                    if current != Some(thinking) {
                        if current.is_some() {
                            emit(
                                out,
                                json!({"type":"content_block_stop","index":next_index-1}),
                            )
                            .await?;
                        }
                        let block = if thinking {
                            if self.target.protocol == Protocol::V1Response {
                                observe(RequestSignal::PublicSummary)?;
                            }
                            json!({"type":"thinking","thinking":""})
                        } else {
                            json!({"type":"text","text":""})
                        };
                        emit(out,json!({"type":"content_block_start","index":next_index,"content_block":block})).await?;
                        next_index += 1;
                        current = Some(thinking);
                    }
                    let update = if thinking {
                        json!({"type":"thinking_delta","thinking":delta})
                    } else {
                        json!({"type":"text_delta","text":delta})
                    };
                    emit(
                        out,
                        json!({"type":"content_block_delta","index":next_index-1,"delta":update}),
                    )
                    .await?;
                }
            }
            if done {
                #[cfg(test)]
                let _ = super::RELAY_READ.try_with(|tx| tx.send(super::RelayRead::Terminal(total)));
                // Only a bound compaction must validate the rest of the HTTP entity.
                // Normal streaming and tool rounds still stop at the protocol marker.
                if !compact {
                    break;
                }
            }
        }
        if native && !decoder.pending_prefix().is_empty() {
            out.write(decoder.pending_prefix()).await?;
        }
        let found = decoder.search.clone().filter(|_| !native);
        let answer = decoder.finish(&tools).map_err(|error| match error {
            Failure::ToolUnavailable if search => Failure::Search,
            other => other,
        })?;
        if !native {
            // Hold converted calls too: an SDK client can start at content_block_stop,
            // before the HTTP response has finished or even reached message_stop.
            out.hold = true;
            if current.is_some() {
                emit(
                    out,
                    json!({"type":"content_block_stop","index":next_index-1}),
                )
                .await?;
            }
            if let Some(found) = found {
                for block in found.blocks(self.target.protocol, &answer.text)? {
                    let (start, delta) = match block["type"].as_str() {
                        Some("text") => (
                            json!({"type":"text","text":""}),
                            Some(json!({"type":"text_delta","text":block["text"]})),
                        ),
                        Some("server_tool_use") => {
                            let input = block["input"].to_string();
                            let mut start = block;
                            start["input"] = json!({});
                            (
                                start,
                                Some(json!({"type":"input_json_delta","partial_json":input})),
                            )
                        }
                        _ => (block, None),
                    };
                    emit(out,json!({"type":"content_block_start","index":next_index,"content_block":start})).await?;
                    if let Some(delta) = delta {
                        emit(
                            out,
                            json!({"type":"content_block_delta","index":next_index,"delta":delta}),
                        )
                        .await?;
                    }
                    emit(out, json!({"type":"content_block_stop","index":next_index})).await?;
                    next_index += 1;
                }
            }
            for (n, call) in answer.calls.iter().enumerate() {
                let i = n + next_index;
                emit(out,json!({"type":"content_block_start","index":i,"content_block":{"type":"tool_use","id":call.id,"name":call.name,"input":{}}})).await?;
                emit(out,json!({"type":"content_block_delta","index":i,"delta":{"type":"input_json_delta","partial_json":call.arguments.to_string()}})).await?;
                emit(out, json!({"type":"content_block_stop","index":i})).await?;
            }
            let reason = if answer.calls.is_empty() {
                "end_turn"
            } else {
                "tool_use"
            };
            let mut usage = json!({});
            for (name, n) in [
                ("input_tokens", answer.usage.input),
                ("output_tokens", answer.usage.output),
                ("cache_read_input_tokens", answer.usage.cached),
                ("cache_creation_input_tokens", answer.usage.cache_write),
            ] {
                if let Some(value) = n {
                    usage[name] = value.into();
                }
            }
            emit(out,json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":usage})).await?;
            emit(out, json!({"type":"message_stop"})).await?;
        }
        let tail = events.checked_tail(&answer.text)?;
        observe(RequestSignal::Completed(&answer))?;
        if !tail.is_empty() {
            output
                .write_all(&tail)
                .await
                .map_err(|_| Failure::Network)?;
        }
        Ok(answer.calls)
    }
}

/// Why the service gave no answer yet, and how the attempts went on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RetryState {
    Waiting,
    Recovered,
    GaveUp,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Retry {
    pub state: RetryState,
    /// Attempts after the first one.
    pub attempt: u32,
    pub max: u32,
    /// None if no connection was made.
    pub status: Option<u16>,
}

/// As many as the CLI itself makes. Its own ones are off, because each of its requests is
/// admitted here only once.
const RETRIES: u32 = 10;
/// The CLI waits 600 seconds for an answer, and one attempt may use 300 of them.
const RETRY_WINDOW: std::time::Duration = std::time::Duration::from_secs(290);

/// Overload and failures of the service or a gateway before it, not a refusal of this request.
fn temporary(status: u16) -> bool {
    matches!(status, 408 | 429 | 500..=599)
}

fn pause(attempt: u32, asked: Option<u64>) -> std::time::Duration {
    #[cfg(not(test))]
    const FIRST: u64 = 500;
    #[cfg(test)]
    const FIRST: u64 = 10;
    let own = FIRST << attempt.saturating_sub(1).min(6);
    std::time::Duration::from_millis(own.max(asked.unwrap_or(0).min(60) * 1000))
}

/// Send until the service accepts the request. Only one that never left this computer or that was
/// answered with a temporary error is sent again. After a lost connection nobody knows whether it
/// was carried out, so that ends the task as before. A summary has a single attempt.
async fn connect(
    mut request: reqwest::RequestBuilder,
    compact: bool,
    observe: &mut impl FnMut(RequestSignal<'_>) -> Result<()>,
) -> Result<reqwest::Response> {
    let begun = tokio::time::Instant::now();
    let max = if compact { 2 } else { RETRIES };
    let mut last = None;
    for attempt in 0..=max {
        let again = request.try_clone().ok_or(Failure::Network)?;
        let result = request.send().await;
        let (status, asked) = match &result {
            Ok(response) if !compact && temporary(response.status().as_u16()) => {
                let after = response.headers().get("retry-after");
                let after = after.and_then(|v| v.to_str().ok()?.trim().parse().ok());
                (Some(response.status().as_u16()), after)
            }
            Err(error) if error.is_connect() => (None, None),
            _ => {
                if attempt > 0 && result.is_ok() {
                    observe(RequestSignal::Retry(Retry {
                        state: RetryState::Recovered,
                        attempt,
                        max,
                        status: last,
                    }))?;
                }
                if result.as_ref().is_err_and(reqwest::Error::is_timeout) {
                    observe(RequestSignal::TimedOut)?;
                }
                return result.map_err(|_| Failure::Network);
            }
        };
        last = status;
        let wait = pause(attempt + 1, asked);
        if attempt == max || begun.elapsed() + wait > RETRY_WINDOW {
            if attempt > 0 {
                observe(RequestSignal::Retry(Retry {
                    state: RetryState::GaveUp,
                    attempt,
                    max,
                    status,
                }))?;
            }
            if result.as_ref().is_err_and(reqwest::Error::is_timeout) {
                observe(RequestSignal::TimedOut)?;
            }
            return result.map_err(|_| Failure::Network);
        }
        // The receiver refuses this once the task has been stopped.
        observe(RequestSignal::Retry(Retry {
            state: RetryState::Waiting,
            attempt: attempt + 1,
            max,
            status,
        }))?;
        drop(result);
        tokio::time::sleep(wait).await;
        request = again;
    }
    unreachable!("the last attempt returns")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_notes_are_accepted_only_beside_the_exact_attachments() {
        let text = |s: &str| json!({"type":"text","text":s});
        let image = |data: &str| json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":data}});
        let note = |n: u8| text(&format!("[Image: source: /private/images/{n}.png]"));
        let wanted = [image("A"), image("B"), text("caption")];
        let accepts = |parts: &[Value]| accepts_blocks(parts, &wanted);
        // 2.1.141 sends the original tail; 2.1.352 adds a break and one note per image.
        assert!(accepts(&[
            text("context"),
            image("A"),
            image("B"),
            text("caption")
        ]));
        assert!(accepts(&[
            text("context"),
            image("A"),
            image("B"),
            text("caption\n"),
            note(1),
            note(2)
        ]));
        for parts in [
            vec![image("A"), image("X"), text("caption\n"), note(1), note(2)],
            vec![image("A"), text("caption\n"), note(1), note(2)],
            vec![image("B"), image("A"), text("caption\n"), note(1), note(2)],
            vec![image("A"), image("B"), text("other\n"), note(1), note(2)],
            vec![image("A"), image("B"), text("caption\n"), note(1)],
            vec![
                image("A"),
                image("B"),
                text("caption\n"),
                note(1),
                text("more"),
            ],
            vec![
                image("A"),
                image("B"),
                text("caption\n"),
                note(1),
                note(2),
                note(3),
            ],
            vec![image("A"), image("B"), text("caption\n")],
        ] {
            assert!(!accepts(&parts), "{parts:?}");
        }
        let only = [image("A")];
        assert!(accepts_blocks(&[image("A"), note(1)], &only));
        assert!(!accepts_blocks(&[text("x"), note(1)], &only));
        assert!(!accepts_blocks(&[text("a"), note(1)], &[text("a")]));
    }
}
