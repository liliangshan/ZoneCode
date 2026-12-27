//! The controller sees only the set of active, confirmed, built-in calls. No raw name
//! from an external server, completion data, paths, call IDs or arguments are projected.
use super::*;

const VISIBLE: [&str; 8] = [
    "Read",
    "Write",
    "Edit",
    "Glob",
    "Grep",
    "Bash",
    "WebFetch",
    "WebSearch",
];

impl Stream {
    pub(super) fn bind_progress(&mut self, request: Uuid, calls: &[crate::providers::Call]) {
        self.progress.clear();
        if calls.len() > 32 {
            return;
        }
        for call in calls {
            if let Some(&name) = VISIBLE.iter().find(|&&name| name == call.name)
                && calls.iter().filter(|other| other.id == call.id).count() == 1
            {
                self.progress.push((request, call.id.clone(), name));
            }
        }
    }

    /// A provider proposal is not an execution. Require a matching, complete SDK block
    /// from the same main response, with no receipt and no outstanding decision.
    pub(in crate::runtime) fn progress_mask(&self) -> u8 {
        if self.progress.is_empty() || self.wait_kind().is_some() || self.relay_issue.is_some() {
            return 0;
        }
        let mut mask = 0;
        for (request, id, name) in &self.progress {
            if self.private_calls.contains(id) || !self.current_call(id, *request) {
                continue;
            }
            let Some(ToolSlot::Ready(segment)) = self.tools.get(id) else {
                continue;
            };
            if self.blocks.iter().any(|((message, _), b)| {
                b.segment == *segment
                    && b.published
                    && b.id == *id
                    && b.name == *name
                    && self.trace.message(message) == Some(*request)
            }) && let Some(n) = VISIBLE.iter().position(|tool| tool == name)
            {
                mask |= 1 << n;
            }
        }
        mask
    }

    pub(in crate::runtime) fn progress_names(&self) -> Vec<&'static str> {
        let mask = self.progress_mask();
        VISIBLE
            .into_iter()
            .enumerate()
            .filter_map(|(n, name)| (mask & (1 << n) != 0).then_some(name))
            .collect()
    }
}

#[test]
fn progress_is_a_verified_name_only_until_its_result() {
    use crate::providers::{Answer, Call, RequestSignal};
    let mut s = Stream::new((Uuid::new_v4(), Area::Main), 1, Uuid::new_v4());
    let req = Uuid::new_v4();
    let calls = ["Read", "mcp__private__fixture", "Write", "Grep"]
        .into_iter()
        .enumerate()
        .map(|(n, name)| Call {
            id: format!("fixture-{n}"),
            name: name.into(),
            arguments: json!({"secret":"private"}),
        })
        .collect();
    let answer = Answer {
        calls,
        ..Default::default()
    };
    s.observe_request(s.owner, req, None, false, RequestSignal::Sending);
    s.observe_request(s.owner, req, None, false, RequestSignal::Response("msg"));
    s.bind_progress(req, &answer.calls);
    s.observe_request(s.owner, req, None, false, RequestSignal::Completed(&answer));
    assert_eq!(s.progress_mask(), 0);
    let frame = json!({"type":"assistant","message":{"id":"msg","content":[
        {"type":"tool_use","id":"fixture-0","name":"Read","input":{"file_path":"/fixture/private"}},
        {"type":"tool_use","id":"fixture-1","name":"mcp__private__fixture","input":{"config":"private"}},
        {"type":"tool_use","id":"fixture-2","name":"Bash","input":{"env":"private"}},
        {"type":"tool_use","id":"fixture-3","name":"Grep","input":{}}
    ]}});
    s.ingest(&frame, false).unwrap();
    assert_eq!(s.progress_names(), ["Read", "Grep"]);
    s.ingest(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"fixture-0","content":"private result"}]}}),false).unwrap();
    assert_eq!(s.progress_names(), ["Grep"]);
    s.finish_delivery(req, false);
    assert_eq!(s.progress_mask(), 0);
}
