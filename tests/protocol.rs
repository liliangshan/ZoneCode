//! Read exactly the same routes, message bodies and negative cases as the desktop adapter.
use super::*;
use serde_json::json;

static DATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../packages/chat-protocol/samples.json")).unwrap()
});

/// Assemble an independent wire frame from the shared fixture without editing its message body.
fn frame(name: &str, direction: Direction, route: &str) -> Value {
    let mut f = json!({"route":DATA["routes"][route],"message":DATA["messages"][name]});
    if matches!(direction, Direction::Event) {
        f["seq"] = json!(1);
    }
    if matches!(name, "running" | "stop") {
        f["executionId"] = json!("run-1");
    }
    f
}

/// Represents one consistent authoritative state. Tests do not mutate real projects or queues.
fn targets() -> Targets<'static> {
    Targets {
        queue: &DATA["messages"]["queue"]["snapshot"],
        execution: Some("run-1"),
        question: Some(&DATA["messages"]["ask"]),
    }
}

/// Every sample parses in the declared direction and survives unchanged.
#[test]
fn shared_payloads() {
    let bound = &DATA["routes"]["A"];
    for group in ["initial", "events", "requests"] {
        for sample in DATA[group].as_array().unwrap() {
            let name = sample.as_str().unwrap();
            let direction = if group == "requests" {
                Direction::Request
            } else {
                Direction::Event
            };
            let mut f = frame(name, direction, "A");
            if group == "initial" {
                f["initial"] = json!(9);
            }
            let result = if name == "follow" {
                Targets {
                    queue: &DATA["messages"]["heldQueue"]["snapshot"],
                    execution: None,
                    question: None,
                }
                .authorize(&f, bound)
            } else if group == "requests" {
                targets().authorize(&f, bound)
            } else {
                decode(&f, direction, bound)
            };
            assert_eq!(result, Ok(&DATA["messages"][name]), "{name}");
        }
    }
}

/// Apply the same one-field mutations and require the same failures on both sides of IPC.
#[test]
fn shared_rejections_and_authoritative_conflicts() {
    let bound = &DATA["routes"]["A"];
    for row in DATA["reject"].as_array().unwrap() {
        let dir = if row[1] == "request" {
            Direction::Request
        } else {
            Direction::Event
        };
        let mut f = frame(row[0].as_str().unwrap(), dir, row[2].as_str().unwrap());
        f["message"]
            .as_object_mut()
            .unwrap()
            .extend(row[3].as_object().unwrap().clone());
        assert_eq!(decode(&f, dir, bound).unwrap_err(), row[4], "{row}");
    }
    for row in DATA["conflicts"].as_array().unwrap() {
        let mut f = frame(row[0].as_str().unwrap(), Direction::Request, "A");
        f["message"]
            .as_object_mut()
            .unwrap()
            .extend(row[1].as_object().unwrap().clone());
        assert_eq!(targets().authorize(&f, bound).unwrap_err(), row[2], "{row}");
    }
}

/// The returned A view is not the first A view, even if both refer to the same queue.
#[test]
fn a_b_a_rejects_retired_requests_and_events() {
    let routes = &DATA["routes"];
    for name in ["A", "B", "A2"] {
        check_route(&routes[name]).unwrap();
        for origin in ["A", "B", "A2"] {
            for (message, dir) in [
                ("history", Direction::Event),
                ("receipt", Direction::Event),
                ("patch", Direction::Event),
                ("submit", Direction::Request),
                ("stop", Direction::Request),
            ] {
                let f = frame(message, dir, origin);
                let result = decode(&f, dir, &routes[name]);
                if name == origin {
                    assert!(result.is_ok());
                } else {
                    assert_eq!(result, Err("STALE_VIEW"));
                }
            }
        }
    }
}

/// Execution rollover and question closure invalidate operations without changing the route.
#[test]
fn current_target_is_checked_at_dispatch() {
    let bound = &DATA["routes"]["A"];
    let mut live = targets();
    let stop = frame("stop", Direction::Request, "A");
    live.execution = Some("run-2");
    assert_eq!(live.authorize(&stop, bound), Err("STALE_EXECUTION"));
    live.execution = None;
    assert_eq!(live.authorize(&stop, bound), Err("STALE_EXECUTION"));
    live.question = None;
    assert_eq!(
        live.authorize(&frame("answer", Direction::Request, "A"), bound),
        Err("STALE_QUESTION")
    );
    let mut queue = live.queue.clone();
    queue["items"][2]["editableHere"] = json!(false);
    live.queue = &queue;
    for op in ["pick", "save", "cancelEdit"] {
        assert_eq!(
            live.authorize(&frame(op, Direction::Request, "A"), bound),
            Err("QUEUE_CONFLICT")
        );
    }
}
