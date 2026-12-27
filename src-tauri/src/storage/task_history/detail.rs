//! Strict projection from the same aliases and validated text spans as chat recovery.
use super::{Identity, Queue, Uuid, Value, id};
use crate::{
    runtime::{
        filtered_text,
        presentation::{Origin, SavedTrace},
    },
    storage::Event,
};
use serde::Serialize;
use std::collections::HashSet;

const TEXT: usize = 64_000;
const MAX: usize = 1024 * 1024;
#[derive(Serialize, Default)]
pub(super) struct Detail {
    pub(super) original: String,
    attachments: Vec<String>,
    replies: Vec<String>,
    answer: String,
    // Display truncation of a prompt or intermediate messages is not a clipped reply.
    // Not part of the existing on-disk proof; it is derived again from the sealed spans.
    #[serde(skip)]
    answer_clipped: bool,
    truncated: bool,
    #[serde(rename = "missingReplies", skip_serializing_if = "std::ops::Not::not")]
    missing_replies: bool,
    #[serde(skip)]
    pub(super) evidence: Option<String>,
}
fn cut(text: &mut String, limit: usize) -> bool {
    if let Some((at, _)) = text.char_indices().nth(limit) {
        text.truncate(at);
        true
    } else {
        false
    }
}
fn name(s: &str) -> bool {
    !s.trim().is_empty()
        && !matches!(s, "." | "..")
        && !s.contains(['/', '\\', ':'])
        && !s.chars().any(char::is_control)
        && s.chars().count() <= 255
}
impl Detail {
    pub(super) fn format(&self) -> u64 {
        if self.evidence.is_some() { 2 } else { 1 }
    }
    fn bind(&mut self, e: &Event) {
        if let Some(hash) = &mut self.evidence {
            // Include full event bytes before display truncation and filtering.
            *hash = super::digest(&serde_json::to_vec(&(&*hash, e)).expect("typed event"));
        }
    }
    pub(super) fn matches(&self, item: &Value) -> bool {
        item["text"]
            .as_str()
            .is_some_and(|s| s.chars().take(TEXT).eq(self.original.chars()))
            && item["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["name"].as_str())
                .filter(|s| name(s))
                .take(32)
                .eq(self.attachments.iter().map(String::as_str))
    }
    fn fit(&mut self) {
        // Even JSON-escaped control characters count towards the byte budget.
        // Keep the answer intact in preference to the tail of the process log.
        while serde_json::to_vec(self).expect("detail").len() > MAX {
            self.truncated = true;
            if self.replies.is_empty() {
                break;
            }
            self.replies.truncate(self.replies.len() / 2);
        }
    }
    /// This type also contains prompts, filenames and intermediate messages. Never serialize it to a viewer.
    pub(super) fn into_reply(self) -> Option<(String, bool)> {
        if self.answer.trim().is_empty() {
            return None;
        }
        let mut text = filtered_text(&self.answer, false)
            .split('\n')
            .map(|line| {
                let lower = line.to_ascii_lowercase();
                if lower.contains("file:")
                    || lower.contains("\\\\")
                    || lower.contains(":\\")
                    || lower
                        .split(|c: char| c.is_whitespace() || "\"'`([=:：，".contains(c))
                        .any(|part| {
                            part.starts_with("~/")
                                || part.starts_with("../")
                                || part.starts_with("./")
                                || part.starts_with('/')
                                    && !part.starts_with("//")
                                    && part.len() > 1
                        })
                {
                    "[redacted]"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        text.retain(|c| !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            && (!c.is_control() || matches!(c, '\n' | '\t' | '\r')));
        // Both viewers count UTF-16 units, not Unicode scalar values or UTF-8 bytes.
        let mut units = 0;
        let mut clipped = self.answer_clipped;
        if let Some((at, _)) = text.char_indices().find(|(_, c)| {
            units += c.len_utf16();
            units > 32_000
        }) {
            text.truncate(at);
            clipped = true;
        }
        (!text.trim().is_empty()).then_some((text, clipped))
    }

    pub(super) fn filter(&mut self) {
        for text in std::iter::once(&mut self.original)
            .chain(&mut self.replies)
            .chain(std::iter::once(&mut self.answer))
        {
            *text = filtered_text(text, false);
        }
        let mut remaining = TEXT;
        self.truncated |= cut(&mut self.original, TEXT);
        self.truncated |= cut(&mut self.answer, TEXT);
        for text in &mut self.replies {
            self.truncated |= cut(text, remaining);
            remaining -= text.chars().count();
        }
        self.replies.retain(|s| !s.is_empty());
        self.attachments
            .retain(|s| name(s) && filtered_text(s, false) == *s);
        self.fit();
    }
}

pub(super) struct Collector<'a> {
    key: Identity,
    queue: &'a Queue,
    marker: String,
    claims: Vec<Uuid>,
    expected: HashSet<Uuid>,
    gaps: HashSet<Uuid>,
    maintenance: HashSet<Uuid>,
    payload: Option<String>,
    user_after: usize,
    next: usize,
    seen_user: bool,
    invalid: bool,
    budget: usize,
    detail: Detail,
}
impl<'a> Collector<'a> {
    pub(super) fn new(key: Identity, queue: &'a Queue, receipt: &Value) -> Option<Self> {
        let first = id(&receipt["displayAnchor"])?;
        let mut claims = Vec::new();
        let mut gaps = HashSet::new();
        let mut maintenance = HashSet::new();
        let start = receipt["displayStartTurn"]
            .as_u64()
            .unwrap_or(1)
            .checked_sub(1)? as usize;
        let attempts = receipt["attempts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if start > attempts.len() {
            return None;
        }
        for (i, row) in attempts.iter().enumerate().skip(start) {
            let execution = id(&row["executionId"])?;
            if row["compaction"] == true {
                maintenance.insert(execution);
            }
            if row.get("reviewGap").is_some() {
                if execution == key.execution
                    || !crate::runtime::workflow::reviewed_gap(
                        row,
                        i + 1,
                        key.project,
                        key.queue,
                        key.item,
                        execution,
                    )
                {
                    return None;
                }
                gaps.insert(execution);
            }
            claims.push(execution);
        }
        if claims.last() != Some(&key.execution) {
            claims.push(key.execution);
        }
        let expected: HashSet<_> = claims.iter().copied().collect();
        if claims.first() != Some(&first) || expected.len() != claims.len() {
            return None;
        }
        let mut detail = Detail::default();
        let mut user_after = 0;
        let payload = if let Some(p) = receipt.get("payloadClaim") {
            let offset = (p["ordinal"].as_u64()? as usize).checked_sub(start + 1)?;
            if p["format"] != 1
                || p["revision"].as_u64()? == 0
                || claims.get(offset) != Some(&id(&p["executionId"])?)
                || maintenance.contains(claims.get(offset)?)
                || !claims[..offset].iter().all(|id| maintenance.contains(id))
            {
                return None;
            }
            user_after = offset;
            Some(p["digest"].as_str()?.to_owned())
        } else {
            None
        };
        if payload.is_some() || !gaps.is_empty() {
            detail.evidence = Some(super::digest(
                &serde_json::to_vec(&(
                    receipt["submissionId"].clone(),
                    first,
                    start,
                    attempts,
                    &receipt["payloadClaim"],
                    &receipt["execution"],
                ))
                .ok()?,
            ));
            detail.missing_replies = !gaps.is_empty();
        }
        Some(Self {
            key,
            queue,
            marker: format!("cli-user-{first}"),
            claims,
            expected,
            gaps,
            maintenance,
            payload,
            user_after,
            next: 0,
            seen_user: false,
            invalid: false,
            budget: TEXT,
            detail,
        })
    }
    pub(super) fn push(&mut self, e: &Event) {
        if self.invalid {
            return;
        }
        while self
            .claims
            .get(self.next)
            .is_some_and(|id| self.gaps.contains(id))
        {
            self.next += 1;
        }
        if e.message_id == self.marker {
            if let Some(expected) = &self.payload
                && (self.next < self.user_after
                    || *expected
                        != super::payload_digest(
                            &serde_json::json!(e.text),
                            &serde_json::json!(e.attachments),
                        ))
            {
                self.invalid = true;
                return;
            }
            self.detail.bind(e);
            if self.seen_user || e.role != "user" || e.segment_id.is_some() || e.result_id.is_some()
            {
                self.invalid = true;
                return;
            }
            self.seen_user = true;
            self.detail.original.clone_from(&e.text);
            self.detail.truncated = cut(&mut self.detail.original, TEXT);
            for file in &e.attachments {
                if self.detail.attachments.len() == 32 || !name(&file.name) {
                    self.detail.truncated = true;
                } else {
                    self.detail.attachments.push(file.name.clone());
                }
            }
            return;
        }
        let Some(execution) = e
            .message_id
            .strip_prefix("cli-reply-")
            .and_then(|s| Uuid::parse_str(s).ok())
            .filter(|u| self.expected.contains(u))
        else {
            return;
        };
        if self.gaps.contains(&execution) {
            self.invalid = true;
            return;
        }
        self.detail.bind(e);
        if e.segment_id
            .as_ref()
            .is_some_and(|s| s.starts_with("relay-"))
        {
            return;
        }
        if (!self.seen_user && self.next >= self.user_after)
            || e.role != "assistant"
            || e.segment_id.is_some()
            || e.result_id.as_deref() != Some(execution.to_string().as_str())
            || self.claims.get(self.next) != Some(&execution)
        {
            self.invalid = true;
            return;
        }
        self.next += 1;
        let last = execution == self.key.execution && self.key.outcome == "succeeded";
        let Some(mut trace) = e
            .request_trace
            .clone()
            .and_then(|raw| SavedTrace::restore(raw, &e.message_id, &e.text, last))
        else {
            self.invalid = true;
            return;
        };
        let Some(task) = trace.task.as_mut().filter(|t| t.item_id == self.key.item) else {
            self.invalid = true;
            return;
        };
        if !task.verify(self.queue, execution)
            || task.compaction != self.maintenance.contains(&execution)
        {
            self.invalid = true;
            return;
        }
        if task.compaction {
            return;
        }
        let children: HashSet<_> = trace
            .requests
            .iter()
            .filter(|r| r.origin == Origin::Child)
            .map(|r| r.model_request_id)
            .collect();
        let finals: HashSet<_> = trace.final_segments.into_iter().collect();
        for mut part in trace.spans {
            if part.model_request_id.is_some_and(|v| children.contains(&v)) || part.text.is_empty()
            {
                continue;
            }
            if last && finals.contains(&part.segment) {
                self.detail.answer.push_str(&part.text);
                continue;
            }
            if self.detail.replies.len() == 200 || self.budget == 0 {
                self.detail.truncated = true;
                continue;
            }
            self.detail.truncated |= cut(&mut part.text, self.budget);
            self.budget -= part.text.chars().count();
            self.detail.replies.push(part.text);
        }
    }
    pub(super) fn finish(mut self) -> Option<Detail> {
        if self.invalid || !self.seen_user || self.next != self.claims.len() {
            return None;
        }
        self.detail.answer_clipped = cut(&mut self.detail.answer, TEXT);
        self.detail.truncated |= self.detail.answer_clipped;
        self.detail.fit();
        Some(self.detail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_results_redact_before_utf16_clipping_and_never_return_process_text() {
        let mut d = Detail {
            original: "private-input".into(),
            truncated: true,
            replies: vec!["private-progress".into()],
            attachments: vec!["private.jpg".into()],
            ..Default::default()
        };
        assert!(Detail::default().into_reply().is_none());
        d.answer="## Heading\nAuthorization: canary\nfile:///fixture/sample\n[local](/tmp/example)\nCookie: canary\n**answer**\u{202e}".into();
        let (text, clipped) = d.into_reply().unwrap();
        assert_eq!(
            text,
            "## Heading\n[redacted]\n[redacted]\n[redacted]\n[redacted]\n**answer**"
        );
        assert!(!clipped);
        for (count, clipped) in [(15999, false), (16000, true)] {
            let d = Detail {
                answer: format!("!{}", "🧪".repeat(count)),
                ..Default::default()
            };
            let (body, cut) = d.into_reply().unwrap();
            assert_eq!(cut, clipped);
            assert_eq!(body.encode_utf16().count(), 31999);
            assert!(body.ends_with('🧪'));
        }
    }

    #[test]
    fn unicode_byte_limits_safe_files_and_plain_text_copy() {
        let mut original = "🧪".repeat(TEXT + 2);
        assert!(cut(&mut original, TEXT));
        assert_eq!(original.chars().count(), TEXT);
        let mut d = Detail {
            original: "\u{0001}".repeat(TEXT),
            attachments: vec!["safe.png".into(), "..\\private".into(), "../file".into()],
            replies: vec!["\u{0002}".repeat(320); 200],
            answer: "\u{0003}".repeat(TEXT),
            truncated: false,
            ..Default::default()
        };
        d.fit();
        assert!(d.truncated);
        assert!(serde_json::to_vec(&d).unwrap().len() <= MAX);
        d.answer = [
            "if (a < b) {}",
            "data:image/png;base64,x",
            "cookie: fixture",
            "",
        ]
        .join("\n");
        d.filter();
        assert_eq!(d.attachments, ["safe.png"]);
        assert_eq!(d.answer, "if (a < b) {}\n[redacted]\n[redacted]\n");
    }
}
