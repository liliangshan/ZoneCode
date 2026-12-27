//! Incremental, bounded SSE/JSON normalization. Untrusted tool arguments remain data.
use super::{Answer, Call, Failure, Protocol, Result, Tool, Value};
use std::collections::{BTreeMap, HashSet};
mod summary;

/// Calls may interleave; a block index identifies fragments only within one response.
#[derive(Default)]
struct Pending {
    id: String,
    name: String,
    args: String,
    // Messages requires content_block_stop. Responses can carry an
    // authoritative arguments.done snapshot before response.completed.
    sealed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Text,
    Tools,
    Response,
}

const BOM: &[u8] = b"\xef\xbb\xbf";

/// Decoder state lives for exactly one request, even if its connection is reused.
pub(super) struct Decoder {
    // Some(n): only the first n BOM bytes have arrived. None: never inspect a prefix again.
    bom_prefix: Option<usize>,
    // Native Messages supports LF and CRLF, never a standalone CR. A CR
    // at the end of a read is not yet part of the deliverable wire.
    pending_cr: bool,
    /// Safe native prefix length within this feed's two returned slices.
    pub(super) native_boundary: usize,
    protocol: Protocol,
    answer: Answer,
    calls: BTreeMap<u64, Pending>,
    line: Vec<u8>,
    data: Vec<u8>,
    capture: Option<bool>,
    blocks: Vec<(bool, String)>,
    summaries: BTreeMap<(u64, u64), String>,
    stop: Option<Stop>,
    done: bool,
    started: bool,
    summary_check: Option<summary::Checks>,
    pub(super) message_id: Option<String>,
    /// Set only for the CLI's own web search request.
    pub(super) search: Option<super::web_search::Found>,
}

/// Require wire fields rather than silently converting a malformed response into empty text.
fn string(value: &Value) -> Result<&str> {
    value.as_str().ok_or(Failure::Invalid)
}
/// A missing index must not merge a tool's arguments into another call.
fn index(value: &Value) -> Result<u64> {
    value.as_u64().filter(|n| *n < 4096).ok_or(Failure::Invalid)
}

impl Decoder {
    /// Initialize a fresh protocol-specific parser without any buffered text or usage.
    pub(super) fn new(protocol: Protocol) -> Self {
        Self {
            bom_prefix: Some(0),
            pending_cr: false,
            native_boundary: 0,
            protocol,
            answer: Answer::default(),
            calls: BTreeMap::new(),
            line: vec![],
            data: vec![],
            capture: None,
            blocks: vec![],
            summaries: BTreeMap::new(),
            stop: None,
            done: false,
            started: false,
            summary_check: None,
            message_id: None,
            search: None,
        }
    }

    /// Native tool frames must not become executable until their complete arguments are bound.
    pub(super) fn has_calls(&self) -> bool {
        !self.calls.is_empty()
    }

    /// Only the CLI adapter needs an ordered copy of text and public reasoning summaries.
    pub(super) fn capture_blocks(&mut self, reasoning: bool) {
        self.capture = Some(reasoning);
    }
    pub(super) fn take_blocks(&mut self) -> Vec<(bool, String)> {
        std::mem::take(&mut self.blocks)
    }
    fn reasoning(&mut self, part: &Value, key: Option<(u64, u64)>, final_value: bool) {
        if self.capture != Some(true) {
            return;
        }
        let Some(mut text) = part.as_str().filter(|s| !s.is_empty()) else {
            return;
        };
        if let Some(key) = key {
            let seen = self.summaries.entry(key).or_default();
            if final_value {
                let Some(rest) = text.strip_prefix(seen.as_str()) else {
                    return;
                };
                text = rest;
            }
            seen.push_str(text);
        }
        if !text.is_empty() {
            self.blocks.push((true, text.to_owned()));
        }
    }
    fn summary(&mut self, index: u64, item: &Value) {
        if let Some(parts) = item["summary"].as_array() {
            for (n, part) in parts.iter().enumerate() {
                if part["type"] == "summary_text" {
                    self.reasoning(&part["text"], Some((index, n as u64)), true);
                }
            }
        }
    }
    /// Newer Anthropic usage splits cache writes by lifetime instead of one total.
    fn sum_cache_creation(value: &Value) -> Option<u64> {
        let one = value["ephemeral_1h_input_tokens"].as_u64();
        let five = value["ephemeral_5m_input_tokens"].as_u64();
        match (one, five) {
            (Some(a), Some(b)) => a.checked_add(b),
            _ => None,
        }
    }

    /// Merge cumulative counters; absent fields do not erase a previously reported input count.
    fn usage(&mut self, v: &Value) {
        let u = &mut self.answer.usage;
        u.input = v["input_tokens"]
            .as_u64()
            .or(v["prompt_tokens"].as_u64())
            .or(u.input);
        u.output = v["output_tokens"]
            .as_u64()
            .or(v["completion_tokens"].as_u64())
            .or(u.output);
        u.cached = v["cache_read_input_tokens"]
            .as_u64()
            .or(v["prompt_tokens_details"]["cached_tokens"].as_u64())
            .or(v["input_tokens_details"]["cached_tokens"].as_u64())
            .or(u.cached);
        u.cache_write = v["cache_creation_input_tokens"]
            .as_u64()
            .or(v["cache_write_tokens"].as_u64())
            .or(v["cache_creation_tokens"].as_u64())
            .or(v["prompt_tokens_details"]["cache_write_tokens"].as_u64())
            .or(v["input_tokens_details"]["cache_write_tokens"].as_u64())
            .or(Self::sum_cache_creation(&v["cache_creation"]))
            .or(u.cache_write)
            // Some gateways omit a zero write; a reported read proves that caching is in use,
            // and the VS Code extension shows such a response as write 0 as well.
            .or_else(|| u.cached.map(|_| 0));
    }
    /// Emit only newly arrived text, not a second copy of the final aggregate.
    fn text(&mut self, v: &Value, emit: &mut impl FnMut(&str)) -> Result<()> {
        let part = string(v)?;
        if !part.is_empty() {
            self.answer.text.push_str(part);
            if self.capture.is_some() {
                self.blocks.push((false, part.to_owned()));
            }
            emit(part);
        }
        Ok(())
    }
    /// Enforce identity on repeated final frames and reconcile a streamed argument prefix.
    fn call(&mut self, i: u64, id: &Value, name: &Value, args: &str) -> Result<()> {
        let id = id.as_str().ok_or(Failure::ToolArguments)?;
        let name = name.as_str().ok_or(Failure::ToolArguments)?;
        if id.trim().is_empty() || name.trim().is_empty() {
            return Err(Failure::ToolArguments);
        }
        let entry = self.calls.entry(i).or_default();
        if (!entry.id.is_empty() && entry.id != id)
            || (!entry.name.is_empty() && entry.name != name)
            || (entry.sealed && entry.args != args)
            || !args.starts_with(&entry.args)
        {
            return Err(Failure::Invalid);
        }
        entry.id = id.into();
        entry.name = name.into();
        entry.args = args.into();
        Ok(())
    }
    /// Validate terminal reasons before exposing calls. Truncated or refused output is not a success.
    fn stop(&mut self, v: &Value) -> Result<()> {
        if self.stop.is_some() {
            return Err(Failure::Upstream);
        }
        self.stop = Some(match (self.protocol, string(v)?) {
            (Protocol::Anthropic, "end_turn" | "stop_sequence")
            | (Protocol::OpenaiCompatible, "stop") => Stop::Text,
            (Protocol::Anthropic, "tool_use") | (Protocol::OpenaiCompatible, "tool_calls") => {
                Stop::Tools
            }
            _ => return Err(Failure::Upstream),
        });
        Ok(())
    }
    /// Parse indexed chat-completions tool fragments and the final usage-only chunk.
    fn chat(&mut self, v: &Value, stream: bool, emit: &mut impl FnMut(&str)) -> Result<()> {
        self.usage(&v["usage"]);
        let choices = v["choices"].as_array().ok_or(Failure::Invalid)?;
        if let Some(search) = &mut self.search {
            let late = search.chat(v);
            for choice in choices {
                search.chat(&choice[if stream { "delta" } else { "message" }]);
            }
            // Sources can arrive in a chunk of their own, also after the finish reason.
            if late && choices.is_empty() && stream {
                return Ok(());
            }
        }
        if choices.is_empty() && stream && v["usage"].is_object() {
            return Ok(());
        }
        if self.stop.is_some() {
            return Err(Failure::Upstream);
        }
        if choices.len() != 1 || choices[0]["index"].as_u64().is_some_and(|n| n != 0) {
            return Err(Failure::Invalid);
        }
        let c = &choices[0];
        let message = &c[if stream { "delta" } else { "message" }];
        if !message.is_object() || !message["refusal"].is_null() {
            return Err(Failure::Upstream);
        }
        self.reasoning(&message["reasoning_content"], None, false);
        if !message["content"].is_null() {
            self.text(&message["content"], emit)?;
        }
        if !message["tool_calls"].is_null() {
            for (position, call) in message["tool_calls"]
                .as_array()
                .ok_or(Failure::Invalid)?
                .iter()
                .enumerate()
            {
                let key = if stream {
                    index(&call["index"])?
                } else {
                    position as u64
                };
                let tool = self.calls.entry(key).or_default();
                if let Some(id) = call["id"].as_str() {
                    if !tool.id.is_empty() && tool.id != id {
                        return Err(Failure::Invalid);
                    }
                    tool.id = id.into();
                }
                let f = &call["function"];
                if let Some(name) = f["name"].as_str() {
                    tool.name.push_str(name);
                }
                if let Some(args) = f["arguments"].as_str() {
                    tool.args.push_str(args);
                }
            }
        }
        if !c["finish_reason"].is_null() {
            self.stop(&c["finish_reason"])?;
        }
        Ok(())
    }
    /// A Responses completion may repeat streamed outputs. Compare the aggregate instead of appending twice.
    fn responses(&mut self, v: &Value, emit: &mut impl FnMut(&str)) -> Result<()> {
        if v["status"] != "completed" || !v["error"].is_null() {
            return Err(Failure::Upstream);
        }
        self.usage(&v["usage"]);
        let mut text = String::new();
        let mut completed_calls = 0;
        for (i, item) in v["output"]
            .as_array()
            .ok_or(Failure::Invalid)?
            .iter()
            .enumerate()
        {
            if matches!(item["type"].as_str(), Some("message" | "function_call"))
                && item.get("status").is_some_and(|s| s != "completed")
            {
                return Err(Failure::Upstream);
            }
            if let Some(search) = &mut self.search {
                search.item(item);
            }
            match string(&item["type"])? {
                "reasoning" => self.summary(i as u64, item),
                "message" => {
                    for part in item["content"].as_array().ok_or(Failure::Invalid)? {
                        match string(&part["type"])? {
                            "output_text" => text.push_str(string(&part["text"])?),
                            "refusal" => return Err(Failure::Upstream),
                            _ => {}
                        }
                    }
                }
                "function_call" => {
                    self.call(
                        i as u64,
                        &item["call_id"],
                        &item["name"],
                        string(&item["arguments"])?,
                    )?;
                    completed_calls += 1;
                }
                _ => {}
            }
        }
        // A streamed function that disappeared from the completed output
        // is not an executable call. The same applies to provisional text.
        if self.summary_check.is_some()
            && ((!self.answer.text.is_empty() && self.answer.text != text)
                || v.get("output_text")
                    .is_some_and(|aggregate| aggregate != &text))
        {
            return Err(Failure::Upstream);
        }
        if completed_calls != self.calls.len() || !text.starts_with(&self.answer.text) {
            return Err(Failure::Upstream);
        }
        if !text.is_empty() {
            let rest = text
                .strip_prefix(&self.answer.text)
                .ok_or(Failure::Invalid)?;
            if !rest.is_empty() {
                if self.capture.is_some() {
                    self.blocks.push((false, rest.to_owned()));
                }
                emit(rest);
                self.answer.text = text;
            }
        }
        self.stop = Some(Stop::Response);
        self.done = true;
        Ok(())
    }
    /// Parse a complete JSON reply under its selected protocol only.
    pub(super) fn full(&mut self, v: &Value, emit: &mut impl FnMut(&str)) -> Result<()> {
        if !v["error"].is_null() {
            return Err(Failure::Upstream);
        }
        match self.protocol {
            Protocol::Anthropic => {
                if v["type"] != "message" || v["role"] != "assistant" {
                    return Err(Failure::Invalid);
                }
                self.stop(&v["stop_reason"])?;
                self.usage(&v["usage"]);
                for (i, part) in v["content"]
                    .as_array()
                    .ok_or(Failure::Invalid)?
                    .iter()
                    .enumerate()
                {
                    match string(&part["type"])? {
                        "text" => self.text(&part["text"], emit)?,
                        "tool_use" => self.call(
                            i as u64,
                            &part["id"],
                            &part["name"],
                            &part["input"].to_string(),
                        )?,
                        _ => {}
                    }
                }
            }
            Protocol::OpenaiCompatible => self.chat(v, false, emit)?,
            Protocol::V1Response => self.responses(v, emit)?,
        }
        self.done = true;
        Ok(())
    }
    /// Interpret one complete SSE data payload. No EOF, heartbeat or HTTP 200 alone confirms a response.
    fn event(&mut self, data: &[u8], emit: &mut impl FnMut(&str)) -> Result<()> {
        if data == b"[DONE]" && self.protocol == Protocol::OpenaiCompatible {
            self.done = true;
            return Ok(());
        }
        let v: Value = serde_json::from_slice(data).map_err(|_| Failure::Invalid)?;
        if !v["error"].is_null() || v["type"] == "error" {
            return Err(Failure::Upstream);
        }
        if let Some(check) = &mut self.summary_check {
            check.event(self.protocol, &v)?;
        }
        if self.protocol == Protocol::OpenaiCompatible {
            return self.chat(&v, true, emit);
        }
        let kind = string(&v["type"])?;
        match self.protocol {
            Protocol::Anthropic => match kind {
                "message_start" if !self.started => {
                    self.started = true;
                    self.message_id = v["message"]["id"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 1024)
                        .map(str::to_owned);
                    self.usage(&v["message"]["usage"]);
                }
                "ping" => {}
                _ if !self.started || kind == "message_start" => return Err(Failure::Invalid),
                "content_block_start" | "content_block_delta" | "content_block_stop"
                    if self.stop.is_some() =>
                {
                    return Err(Failure::Upstream);
                }
                "content_block_start" => {
                    let part = &v["content_block"];
                    if part["type"] == "tool_use" {
                        let i = index(&v["index"])?;
                        if self.calls.contains_key(&i) {
                            return Err(Failure::ToolArguments);
                        }
                        self.call(i, &part["id"], &part["name"], "")?;
                        if let Some(input) = part.get("input") {
                            if !input.is_object() {
                                return Err(Failure::ToolArguments);
                            }
                            if input.as_object().is_some_and(|o| !o.is_empty()) {
                                self.calls.get_mut(&i).expect("new call").args = input.to_string();
                            }
                        }
                    }
                    if part["type"] == "text" {
                        self.text(&part["text"], emit)?;
                    }
                }
                "content_block_delta" => {
                    let d = &v["delta"];
                    match string(&d["type"])? {
                        "text_delta" => self.text(&d["text"], emit)?,
                        // The words of a search that the provider runs itself.
                        "input_json_delta"
                            if self.search.is_some()
                                && !self.calls.contains_key(&index(&v["index"])?) => {}
                        "input_json_delta" => self
                            .calls
                            .get_mut(&index(&v["index"])?)
                            .filter(|call| !call.sealed)
                            .ok_or(Failure::Invalid)?
                            .args
                            .push_str(string(&d["partial_json"])?),
                        _ => {}
                    }
                }
                "content_block_stop" => {
                    if let Some(tool) = self.calls.get_mut(&index(&v["index"])?) {
                        if tool.sealed {
                            return Err(Failure::ToolArguments);
                        }
                        tool.sealed = true;
                        if tool.args.is_empty() {
                            tool.args = "{}".into();
                        }
                    }
                }
                "message_delta" => {
                    self.usage(&v["usage"]);
                    if !v["delta"]["stop_reason"].is_null() {
                        self.stop(&v["delta"]["stop_reason"])?;
                    }
                }
                "message_stop" => self.done = true,
                _ => {}
            },
            Protocol::V1Response => match kind {
                "response.reasoning_summary_text.delta"
                | "response.reasoning_summary_text.done"
                | "response.reasoning_summary_part.done" => {
                    let key = (
                        v["output_index"].as_u64().unwrap_or(0),
                        v["summary_index"].as_u64().unwrap_or(0),
                    );
                    let delta = kind.ends_with(".delta");
                    let part = if delta {
                        &v["delta"]
                    } else if kind.ends_with("part.done") {
                        &v["part"]["text"]
                    } else {
                        &v["text"]
                    };
                    self.reasoning(part, Some(key), !delta);
                }
                "response.output_item.done" if v["item"]["type"] == "reasoning" => {
                    self.summary(v["output_index"].as_u64().unwrap_or(0), &v["item"])
                }
                "response.output_item.done" if v["item"]["type"] == "web_search_call" => {
                    if let Some(search) = &mut self.search {
                        search.item(&v["item"]);
                    }
                }
                "response.output_text.delta" => self.text(&v["delta"], emit)?,
                "response.output_item.added" | "response.output_item.done"
                    if v["item"]["type"] == "function_call" =>
                {
                    let item = &v["item"];
                    self.call(
                        index(&v["output_index"])?,
                        &item["call_id"],
                        &item["name"],
                        item["arguments"].as_str().unwrap_or(""),
                    )?;
                    if kind == "response.output_item.done" {
                        if item.get("status").is_some_and(|v| v != "completed") {
                            return Err(Failure::Upstream);
                        }
                        self.calls
                            .get_mut(&index(&v["output_index"])?)
                            .ok_or(Failure::Invalid)?
                            .sealed = true;
                    }
                }
                "response.function_call_arguments.delta" => self
                    .calls
                    .get_mut(&index(&v["output_index"])?)
                    .filter(|c| !c.sealed)
                    .ok_or(Failure::Invalid)?
                    .args
                    .push_str(string(&v["delta"])?),
                "response.function_call_arguments.done" => {
                    let tool = self
                        .calls
                        .get_mut(&index(&v["output_index"])?)
                        .ok_or(Failure::Invalid)?;
                    let args = string(&v["arguments"])?;
                    if (tool.sealed && args != tool.args) || !args.starts_with(&tool.args) {
                        return Err(Failure::Invalid);
                    }
                    tool.args = args.into();
                    tool.sealed = true;
                }
                "response.completed" => self.responses(&v["response"], emit)?,
                "response.failed" | "response.incomplete" | "response.cancelled" => {
                    return Err(Failure::Upstream);
                }
                _ => {}
            },
            Protocol::OpenaiCompatible => unreachable!(),
        }
        Ok(())
    }
    /// Consume only an absolute stream-leading BOM. On a mismatch replay any held bytes;
    /// the parser and native writer must see exactly the same slices, even for a split prefix.
    fn sse_bytes<'a>(&mut self, chunk: &'a [u8]) -> [&'a [u8]; 2] {
        let Some(held) = self.bom_prefix.take() else {
            return [&[], chunk];
        };
        let rest = &BOM[held..];
        if let Some(bytes) = chunk.strip_prefix(rest) {
            [&[], bytes]
        } else if rest.starts_with(chunk) {
            self.bom_prefix = Some(held + chunk.len());
            #[cfg(test)]
            let _ = super::SSE_PREFIX.try_with(|tx| tx.send(held + chunk.len()));
            [&[], &[]]
        } else {
            [&BOM[..held], chunk]
        }
    }

    /// A truncated prefix is not a BOM. EOF still fails the normal terminal checks.
    pub(super) fn pending_prefix(&self) -> &'static [u8] {
        &BOM[..self.bom_prefix.unwrap_or(0)]
    }

    pub(super) fn feed(&mut self, chunk: &[u8], emit: &mut impl FnMut(&str)) -> Result<bool> {
        self.feed_wire(chunk, emit).map(|(done, _)| done)
    }

    pub(super) fn feed_wire<'a>(
        &mut self,
        chunk: &'a [u8],
        emit: &mut impl FnMut(&str),
    ) -> Result<(bool, [&'a [u8]; 2])> {
        let native = self.protocol == Protocol::Anthropic;
        self.native_boundary = 0;
        if native && self.done && self.summary_check.is_none() {
            return Ok((false, [&[], &[]]));
        }
        let mut bytes = self.sse_bytes(chunk);
        if self.pending_cr {
            if chunk.is_empty() {
                return Ok((false, bytes));
            }
            // A held BOM prefix and a held line ending are mutually exclusive.
            debug_assert!(bytes[0].is_empty());
            bytes[0] = b"\r";
            self.pending_cr = false;
        }
        let was_done = self.done;
        // Validate native framing before interpreting *any* field, including
        // comments, unknown fields, and post-terminal summary whitespace.
        for (offset, &b) in bytes.into_iter().flatten().enumerate() {
            if native {
                if self.pending_cr && b != b'\n' {
                    return Err(Failure::Upstream);
                }
                self.pending_cr = b == b'\r';
                if self.pending_cr {
                    continue;
                }
            }
            if self.done && self.summary_check.is_some() {
                self.tail_byte(b)?;
                continue;
            }
            if b != b'\n' {
                self.line.push(b);
                continue;
            }
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            // A complete comment outside a data frame is already safe to
            // forward. A heartbeat need not be followed by a blank line.
            if native
                && (self.line.is_empty() || (self.data.is_empty() && self.line.starts_with(b":")))
            {
                self.native_boundary = offset + 1;
            }
            if self.line.is_empty() && !self.data.is_empty() {
                let payload = std::mem::take(&mut self.data);
                let had_stop = self.stop.is_some();
                self.event(&payload, emit)?;
                if self.done && self.summary_check.is_none() {
                    // Ordinary requests end here even when another field was
                    // coalesced into this HTTP read. Never forward unread data.
                    if native {
                        bytes[1] = &bytes[1][..offset + 1 - bytes[0].len()];
                    }
                    return Ok((true, bytes));
                }
                // A stop reason seals the text. A usage trailer may follow, but
                // neither it nor a later marker can repair an invalid summary.
                if self.summary_check.is_some() && !had_stop {
                    if self.stop.is_some() {
                        self.check_summary()?;
                    } else if self.done {
                        return Err(Failure::Invalid);
                    }
                }
            } else if let Some(value) = self.line.strip_prefix(b"data:") {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data
                    .extend_from_slice(value.strip_prefix(b" ").unwrap_or(value));
            } else if let Some(check) = &mut self.summary_check {
                if self.line.is_empty() {
                    check.event_name = None;
                } else if let Some(name) = self.line.strip_prefix(b"event:") {
                    let name = std::str::from_utf8(name.strip_prefix(b" ").unwrap_or(name))
                        .map_err(|_| Failure::Invalid)?;
                    if name == "error" || name.contains("refusal") || name.contains("_call") {
                        return Err(Failure::Upstream);
                    }
                    if self.protocol != Protocol::OpenaiCompatible {
                        check.event_name = Some(name.to_owned());
                    }
                }
            }
            self.line.clear();
        }
        if self.pending_cr {
            bytes[1] = &bytes[1][..bytes[1].len() - 1];
        }
        // Signal the transition only once. For summaries this is not HTTP EOF.
        Ok((self.done && !was_done, bytes))
    }

    fn check_summary(&self) -> Result<()> {
        if self.answer.text.trim().is_empty() || self.has_calls() || self.stop == Some(Stop::Tools)
        {
            return Err(Failure::Upstream);
        }
        Ok(())
    }

    /// Require a genuine terminal event, unique call IDs, declared tools and complete object arguments.
    pub(super) fn finish(mut self, declared: &[Tool<'_>]) -> Result<Answer> {
        if self.pending_cr || !self.done || self.stop.is_none() {
            return Err(Failure::Invalid);
        }
        if self.summary_check.is_some() {
            self.check_summary()?;
            if self.line.first() == Some(&b':') {
                return Err(Failure::Invalid);
            }
        }
        if matches!(self.stop, Some(Stop::Tools)) && self.calls.is_empty()
            || matches!(self.stop, Some(Stop::Text)) && !self.calls.is_empty()
            || self.started
                && self.protocol == Protocol::Anthropic
                && self.calls.values().any(|c| !c.sealed)
        {
            return Err(Failure::ToolArguments);
        }
        if self.answer.text.is_empty() && self.calls.is_empty() && self.search.is_none() {
            return Err(Failure::Invalid);
        }
        let mut ids = HashSet::new();
        for tool in self.calls.into_values() {
            if tool.id.trim().is_empty()
                || tool.name.trim().is_empty()
                || !ids.insert(tool.id.clone())
            {
                return Err(Failure::ToolArguments);
            }
            // A complete response requesting an unavailable tool is a definite
            // rejection, not a lost connection. Do not deliver any part of this batch.
            // Our own MCP namespace is the exception: the CLI answers it with an error.
            if !declared.iter().any(|d| d.name == tool.name) && !crate::mcp::owns(&tool.name) {
                return Err(Failure::ToolUnavailable);
            }
            let arguments: Value =
                serde_json::from_str(&tool.args).map_err(|_| Failure::ToolArguments)?;
            if !arguments.is_object() {
                return Err(Failure::ToolArguments);
            }
            self.answer.calls.push(Call {
                id: tool.id,
                name: tool.name,
                arguments,
            });
        }
        // Unlike Messages, both OpenAI totals already include the cache counters.
        let u = &mut self.answer.usage;
        if self.protocol != Protocol::Anthropic
            && let Some(total) = u.input.as_mut()
        {
            for n in [&mut u.cached, &mut u.cache_write].into_iter().flatten() {
                *n = (*n).min(*total);
                *total -= *n;
            }
        }
        Ok(self.answer)
    }
}
