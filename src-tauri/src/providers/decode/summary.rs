//! Additional wire invariants for one bound maintenance turn. Ordinary tool
//! rounds retain the general decoder's compatibility and authorization rules.
use super::{Decoder, Failure, Protocol, Result, Value, index, string};
use std::collections::{BTreeMap, HashSet};

impl Decoder {
    pub(in crate::providers) fn summary_stream(protocol: Protocol) -> Self {
        Self {
            summary_check: Some(Checks::default()),
            ..Self::new(protocol)
        }
    }

    // Once the protocol has stopped, no more fields (not even data: [DONE])
    // can contribute to the answer. Reuse the line buffer across HTTP reads;
    // remember just one byte for whitespace and require complete UTF-8 comments.
    pub(super) fn tail_byte(&mut self, byte: u8) -> Result<()> {
        if byte == b'\n' {
            std::str::from_utf8(&self.line).map_err(|_| Failure::Invalid)?;
            self.line.clear();
        } else if self.line.first() == Some(&b':') {
            // A bare CR must not conceal another SSE field inside a comment.
            if self.line.last() == Some(&b'\r') {
                return Err(Failure::Upstream);
            }
            self.line.push(byte);
        } else if byte.is_ascii_whitespace() || (byte == b':' && self.line.is_empty()) {
            if self.line.is_empty() {
                self.line.push(byte);
            }
        } else {
            return Err(Failure::Upstream);
        }
        Ok(())
    }

    /// Check the actual CLI body, including the last native or synthesized frame.
    /// The transport has already consumed the one permitted leading BOM.
    pub(in crate::providers) fn verify_summary(body: &[u8], expected: &str) -> Result<()> {
        let mut cli = Self::summary_stream(Protocol::Anthropic);
        cli.bom_prefix = None;
        cli.feed(body, &mut |_| {})?;
        if cli.finish(&[])?.text != expected {
            return Err(Failure::Invalid);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Checks {
    pub(super) event_name: Option<String>,
    next: u64,
    text_block: Option<bool>,
    // Responses can repeat a part at several different levels before the final output.
    added_parts: BTreeMap<(u64, u64), String>,
    done_parts: BTreeMap<(u64, u64), String>,
    visible: BTreeMap<(u64, u64), String>,
    // Bind explicit event identities without retaining any reasoning content.
    outputs: BTreeMap<u64, (&'static str, Option<String>)>,
    anonymous_reasoning: bool,
}

impl Checks {
    pub(super) fn event(&mut self, protocol: Protocol, v: &Value) -> Result<()> {
        if let Some(name) = self.event_name.take()
            && !matches!(name.as_str(), "" | "message")
            && v["type"] != name
        {
            return Err(Failure::Upstream);
        }
        if !v["refusal"].is_null() {
            return Err(Failure::Upstream);
        }
        match protocol {
            Protocol::Anthropic => self.messages(v),
            Protocol::OpenaiCompatible => {
                let delta = &v["choices"][0]["delta"];
                if !delta["function_call"].is_null()
                    || delta["tool_calls"]
                        .as_array()
                        .is_some_and(|calls| !calls.is_empty())
                {
                    return Err(Failure::Upstream);
                }
                Ok(())
            }
            Protocol::V1Response => self.responses(v),
        }
    }

    fn messages(&mut self, v: &Value) -> Result<()> {
        let m = &v["message"];
        match string(&v["type"])? {
            "message_start"
                if m.is_object()
                    && m["stop_reason"].is_null()
                    && m["refusal"].is_null()
                    && m.get("content")
                        .is_none_or(|a| a.as_array().is_some_and(Vec::is_empty))
                    && m.get("role").is_none_or(|role| role == "assistant") => {}
            "ping" => {}
            "content_block_start"
                if self.text_block.is_none() && index(&v["index"])? == self.next =>
            {
                self.text_block = Some(match string(&v["content_block"]["type"])? {
                    "text" => true,
                    "thinking" | "redacted_thinking" => false,
                    _ => return Err(Failure::Upstream),
                });
            }
            "content_block_delta" if index(&v["index"])? == self.next => {
                match (self.text_block, string(&v["delta"]["type"])?) {
                    (Some(true), "text_delta" | "citations_delta")
                    | (Some(false), "thinking_delta" | "signature_delta") => {}
                    _ => return Err(Failure::Upstream),
                }
            }
            "content_block_stop"
                if self.text_block.is_some() && index(&v["index"])? == self.next =>
            {
                self.text_block = None;
                self.next += 1;
            }
            "message_delta" | "message_stop"
                if self.text_block.is_none() && v["delta"]["refusal"].is_null() => {}
            _ => return Err(Failure::Upstream),
        }
        Ok(())
    }

    fn part(&mut self, key: (u64, u64), text: &Value, added: bool) -> Result<()> {
        if added && text.is_null() {
            return Ok(());
        }
        let text = string(text)?;
        let parts = if added {
            &mut self.added_parts
        } else {
            &mut self.done_parts
        };
        let seen = parts.entry(key).or_insert_with(|| text.to_owned());
        if seen != text {
            return Err(Failure::Upstream);
        }
        Ok(())
    }

    /// A provisional item may still be in progress. An explicit status on a
    /// completed item is evidence, including on non-visible reasoning items.
    fn item(item: &Value, added: bool) -> Result<&'static str> {
        if item
            .get("status")
            .is_some_and(|s| s != "completed" && !(added && s == "in_progress"))
            || !item["refusal"].is_null()
            || !item["incomplete_details"].is_null()
            || !item["error"].is_null()
            || item
                .get("id")
                .is_some_and(|id| id.as_str().is_none_or(str::is_empty))
        {
            return Err(Failure::Upstream);
        }
        let (kind, part_type) = match string(&item["type"])? {
            "reasoning" => ("reasoning", "reasoning_text"),
            "message" if item.get("role").is_none_or(|role| role == "assistant") => {
                ("message", "output_text")
            }
            _ => return Err(Failure::Upstream),
        };
        for (field, expected) in [("content", part_type), ("summary", "summary_text")] {
            let Some(parts) = item.get(field) else {
                continue;
            };
            for part in parts.as_array().ok_or(Failure::Upstream)? {
                if part["type"] != expected || !part["refusal"].is_null() {
                    return Err(Failure::Upstream);
                }
            }
        }
        Ok(kind)
    }

    fn bind(&mut self, i: u64, kind: &'static str, id: Option<&Value>) -> Result<()> {
        let (known, key) = self.outputs.entry(i).or_insert((kind, None));
        if *known != kind {
            return Err(Failure::Upstream);
        }
        if let Some(value) = id {
            let id = value
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or(Failure::Upstream)?;
            if key.as_deref().is_some_and(|prior| prior != id) {
                return Err(Failure::Upstream);
            }
            key.get_or_insert_with(|| id.to_owned());
        }
        Ok(())
    }

    fn completed(&self, response: &Value) -> Result<()> {
        if !response["incomplete_details"].is_null() || !response["refusal"].is_null() {
            return Err(Failure::Upstream);
        }
        let output = response["output"].as_array().ok_or(Failure::Invalid)?;
        let mut ids = HashSet::new();
        for item in output {
            Self::item(item, false)?;
            if let Some(id) = item["id"].as_str()
                && !ids.insert(id)
            {
                return Err(Failure::Upstream);
            }
        }
        // Legacy summary events can omit both identifiers. Do not silently
        // attach them to the first of multiple possible reasoning items.
        if self.anonymous_reasoning
            && output
                .iter()
                .filter(|item| item["type"] == "reasoning")
                .count()
                != 1
        {
            return Err(Failure::Upstream);
        }
        for (&i, (kind, id)) in &self.outputs {
            let item = output.get(i as usize).ok_or(Failure::Upstream)?;
            if item["type"] != *kind || id.as_ref().is_some_and(|s| item["id"] != *s) {
                return Err(Failure::Upstream);
            }
        }
        for (&(i, n), prefix) in &self.added_parts {
            let text = &response["output"][i as usize]["content"][n as usize]["text"];
            if !text.as_str().is_some_and(|s| s.starts_with(prefix)) {
                return Err(Failure::Upstream);
            }
        }
        for (&(i, n), text) in self.done_parts.iter().chain(&self.visible) {
            let item = &response["output"][i as usize];
            if item["type"] != "message" || item["content"][n as usize]["text"] != *text {
                return Err(Failure::Upstream);
            }
        }
        Ok(())
    }

    fn responses(&mut self, v: &Value) -> Result<()> {
        let kind = string(&v["type"])?;
        let position = |field: &str| match v.get(field) {
            None => Ok(0),
            Some(n) => n
                .as_u64()
                .filter(|i| usize::try_from(*i).is_ok())
                .ok_or(Failure::Upstream),
        };
        let i = position("output_index")?;
        let id = v.get("item_id");
        match kind {
            "response.output_item.added" | "response.output_item.done" => {
                let item = &v["item"];
                let added = kind.ends_with(".added");
                let ty = Self::item(item, added)?;
                self.bind(i, ty, item.get("id"))?;
                if id.is_some() {
                    self.bind(i, ty, id)?;
                }
                if ty == "message" {
                    for (n, part) in item["content"].as_array().into_iter().flatten().enumerate() {
                        self.part((i, n as u64), &part["text"], added)?;
                    }
                } else if v.get("output_index").is_none()
                    && id.is_none()
                    && item.get("id").is_none()
                {
                    self.anonymous_reasoning = true;
                }
            }
            "response.content_part.added" | "response.content_part.done" => {
                let part = &v["part"];
                if part["type"] != "output_text" || !part["refusal"].is_null() {
                    return Err(Failure::Upstream);
                }
                self.bind(i, "message", id)?;
                let key = (i, position("content_index")?);
                self.part(key, &part["text"], kind.ends_with(".added"))?;
            }
            "response.output_text.delta" | "response.output_text.done" => {
                let key = (i, position("content_index")?);
                if kind.ends_with(".done") {
                    self.bind(i, "message", id)?;
                    self.part(key, &v["text"], false)?;
                } else if self.done_parts.contains_key(&key) {
                    return Err(Failure::Upstream);
                } else if v.get("output_index").is_some() || id.is_some() {
                    // The legacy unindexed stream is aggregate-only. Never infer that
                    // its first visible delta belongs to output[0] (possibly reasoning).
                    self.bind(i, "message", id)?;
                    self.visible
                        .entry(key)
                        .or_default()
                        .push_str(string(&v["delta"])?);
                }
            }
            "response.reasoning_summary_text.delta"
            | "response.reasoning_summary_text.done"
            | "response.reasoning_summary_part.added"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_text.delta"
            | "response.reasoning_text.done" => {
                self.bind(i, "reasoning", id)?;
                self.anonymous_reasoning |= v.get("output_index").is_none() && id.is_none();
                position("summary_index")?;
                if kind.starts_with("response.reasoning_summary_part.")
                    && (v["part"]["type"] != "summary_text" || !v["part"]["refusal"].is_null())
                {
                    return Err(Failure::Upstream);
                }
            }
            "response.completed" => self.completed(&v["response"])?,
            _ if kind.contains("refusal") || kind.contains("_call") => {
                return Err(Failure::Upstream);
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod completion_tests {
    use super::*;
    use serde_json::json;

    // Observe evidence directly, without weakening any production check.
    #[test]
    fn z75_binding_part_and_final_are_separate_checks() {
        let delta = json!({"type":"response.output_text.delta","delta":"ok"});
        let done = json!({"type":"response.output_text.done","text":"ok"});
        let first = json!({"type":"response.output_item.done","output_index":0,
            "item":{"type":"reasoning","id":"r"}});
        let end = json!({"output":[first["item"],{"type":"message","id":"m",
            "content":[{"type":"output_text","text":"ok"}]}]});
        let mut known = Checks::default();
        known.responses(&first).unwrap();
        known.responses(&delta).unwrap();
        assert!(known.visible.is_empty() && known.done_parts.is_empty());
        assert!(known.completed(&end).is_ok());
        assert_eq!(known.responses(&done), Err(Failure::Upstream));
        assert!(known.done_parts.is_empty() && known.outputs[&0].0 == "reasoning");

        let mut late = Checks::default();
        late.responses(&delta).unwrap();
        assert!(late.outputs.is_empty() && late.visible.is_empty());
        late.responses(&done).unwrap();
        assert!(late.outputs[&0] == ("message", None));
        assert!(late.done_parts.len() == 1 && late.done_parts[&(0, 0)] == "ok");
        assert_eq!(late.completed(&end), Err(Failure::Upstream));
        assert_eq!(late.responses(&first), Err(Failure::Upstream));

        // Isolate the part invariant: even with no binding, the recorded
        // completion cannot follow the same text to a different output.
        let mut part = Checks::default();
        part.part((0, 0), &done["text"], false).unwrap();
        assert!(part.outputs.is_empty());
        assert_eq!(part.completed(&end), Err(Failure::Upstream));
        let single = json!({"output":[end["output"][1]]});
        assert!(part.completed(&single).is_ok());
        assert_eq!(
            part.part((0, 0), &json!("different"), false),
            Err(Failure::Upstream)
        );

        let mut located = Checks::default();
        located.responses(&first).unwrap();
        let mut explicit = done;
        explicit["output_index"] = json!(1);
        explicit["item_id"] = json!("m");
        explicit["content_index"] = json!(0);
        located.responses(&explicit).unwrap();
        assert!(located.done_parts.contains_key(&(1, 0)) && located.completed(&end).is_ok());
        eprintln!(
            "Z75 steps delta_bind=0 known_conflict=1 prior_parts=0 implicit_part=0/0 final_conflict=1 part_only_conflict=1 explicit=1/0"
        );
    }
}
