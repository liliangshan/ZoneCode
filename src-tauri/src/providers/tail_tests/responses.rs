//! Synthetic Responses fields and events. No payloads, identifiers or private reasoning in diagnostics.
use super::*;
use crate::storage::ReasoningMode;

fn message() -> Value {
    json!({"type":"message","id":"m","role":"assistant","content":[{"type":"output_text","text":TEXT}]})
}
fn reasoning() -> Value {
    json!({"type":"reasoning","id":"r","summary":[]})
}
fn finish(output: Value) -> Value {
    json!({"type":"response.completed","response":{"status":"completed","output":output}})
}
fn both() -> Value {
    finish(json!([reasoning(), message()]))
}
fn field(target: &mut Value, key: &str, value: Option<Value>) {
    if let Some(value) = value {
        target[key] = value;
    } else {
        target.as_object_mut().unwrap().remove(key);
    }
}
fn raw(events: &[Value]) -> Vec<u8> {
    events
        .iter()
        .map(|v| data(v.clone()))
        .collect::<String>()
        .into_bytes()
}

// Only compare typed outcomes, not the contents of a failed answer.
fn pure(bytes: &[u8], compact: bool, width: usize) -> Result<()> {
    let mut d = if compact {
        Decoder::summary_stream(V1Response)
    } else {
        Decoder::new(V1Response)
    };
    let mut visible = String::new();
    for part in bytes.chunks(width) {
        d.feed(part, &mut |s| visible.push_str(s))?;
    }
    let answer = d.finish(&[])?;
    assert!(visible == TEXT && answer.text == TEXT && answer.calls.is_empty());
    Ok(())
}

async fn relay(peer: &Peer, bytes: &[u8], public: bool) -> Result<usize> {
    let mut bound = BoundRequest::prepare(
        &peer.store,
        (peer.project, Area::Main),
        ModelRole::Compaction,
        "sample",
    )
    .unwrap();
    bound.target.settings.reasoning_mode = if public {
        ReasoningMode::Passthrough
    } else {
        ReasoningMode::Off
    };
    let source =
        json!({"stream":true,"max_tokens":256,"messages":[{"role":"user","content":"sample"}]});
    assert!(bound.accepts_cli(&source, None));
    let complete = AtomicUsize::new(0);
    let mut out = Output {
        complete: &complete,
        before: 0,
        bytes: Vec::new(),
    };
    let mut progress = ResponseProgress::default();
    let mut posts = 0;
    let mut public_signals = 0;
    let run = bound.relay_checked(
        source,
        &mut out,
        &mut progress,
        || panic!(),
        |signal| {
            match signal {
                RequestSignal::Sending => posts += 1,
                RequestSignal::Completed(a) => {
                    assert!(a.text == TEXT && a.calls.is_empty());
                    complete.fetch_add(1, SeqCst);
                }
                RequestSignal::PublicSummary => public_signals += 1,
                RequestSignal::Prepared(_)
                | RequestSignal::SummaryStatus(200)
                | RequestSignal::Response(_) => (),
                _ => panic!("unexpected observation"),
            }
            Ok(())
        },
    );
    let serve = async {
        let mut socket = peer.post(V1Response).await;
        let mut entity = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", bytes.len()).into_bytes();
        entity.extend_from_slice(bytes);
        socket.write_all(&entity).await.unwrap();
    };
    let (result, ()) = timeout(Duration::from_secs(4), async { tokio::join!(run, serve) })
        .await
        .unwrap();
    assert_eq!((posts, out.before), (1, 0));
    tokio::select! { biased; _=peer.listener.accept()=>panic!("repeat POST"), _=std::future::ready(())=>(), }
    assert_eq!(progress.started(), result.is_ok());
    assert_eq!(progress.headers_complete(), result.is_ok());
    assert_eq!(complete.load(SeqCst), usize::from(result.is_ok()));
    if result.is_ok() {
        let wire = std::str::from_utf8(&out.bytes).unwrap();
        assert!(wire.starts_with("HTTP/1.1 200 "));
        let body = wire.split_once("\r\n\r\n").unwrap().1;
        Decoder::verify_summary(body.as_bytes(), TEXT).unwrap();
        assert_eq!(body.matches("\"type\":\"message_start\"").count(), 1);
        assert_eq!(body.matches("\"type\":\"message_stop\"").count(), 1);
        assert_eq!(
            body.matches("\"type\":\"thinking_delta\"").count(),
            public_signals
        );
        assert!(public || public_signals == 0);
    } else {
        assert!(out.bytes.is_empty());
    }
    result.map(|calls| {
        assert!(calls.is_empty());
        public_signals
    })
}

async fn verdict(peer: &Peer, events: &[Value]) -> Result<()> {
    let bytes = raw(events);
    let got = pure(&bytes, true, bytes.len());
    assert_eq!(got, pure(&bytes, true, 1));
    assert_eq!(got, relay(peer, &bytes, true).await.map(|_| ()));
    got
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Field {
    Aggregate,
    Top,
    Message,
    Reasoning,
    MessageDone,
    ReasoningDone,
    MessageAdded,
    ReasoningAdded,
}

fn sample(which: Field, value: Option<Value>) -> Vec<Value> {
    use Field::*;
    let mut end = both();
    match which {
        Aggregate => field(&mut end["response"], "output_text", value),
        Top => field(&mut end["response"], "status", value),
        Message => field(&mut end["response"]["output"][1], "status", value),
        Reasoning => field(&mut end["response"]["output"][0], "status", value),
        MessageDone | ReasoningDone | MessageAdded | ReasoningAdded => {
            let added = matches!(which, MessageAdded | ReasoningAdded);
            let i = usize::from(matches!(which, MessageDone | MessageAdded));
            let mut item = end["response"]["output"][i].clone();
            if added && i == 1 {
                item["content"] = json!([]);
            }
            field(&mut item, "status", value);
            let kind = if added {
                "response.output_item.added"
            } else {
                "response.output_item.done"
            };
            return vec![json!({"type":kind,"output_index":i,"item":item}), end];
        }
    }
    vec![end]
}

fn mark(r: Result<()>) -> char {
    match r {
        Ok(()) => 'Y',
        Err(Failure::Upstream) => 'U',
        Err(Failure::Invalid) => 'I',
        Err(_) => '?',
    }
}

async fn fields(which: &[Field]) {
    use Field::*;
    let peer = Peer::new(V1Response).await;
    let mut wrong = 0;
    for &f in which {
        let values = [
            None,
            Some(Value::Null),
            Some(json!(if f == Aggregate { TEXT } else { "completed" })),
            Some(json!(42)),
            Some(json!(if f == Aggregate {
                "other"
            } else {
                "incomplete"
            })),
            Some(json!("in_progress")),
            Some(json!("failed")),
        ];
        let mut actual = String::new();
        let mut ordinary = String::new();
        for value in values {
            let events = sample(f, value);
            actual.push(mark(verdict(&peer, &events).await));
            ordinary.push(mark(pure(&raw(&events), false, 1)));
        }
        let want = match f {
            Top => "UUYUUUU",
            MessageAdded | ReasoningAdded => "YUYUUYU",
            _ => "YUYUUUU",
        };
        let normal = match f {
            Top => "UUYUUUU",
            Message => "YUYUUUU",
            _ => "YYYYYYY",
        };
        eprintln!("Z64 fields {f:?} expected={want} actual={actual} normal={ordinary}");
        assert_eq!(ordinary, normal);
        wrong += usize::from(actual != want);
    }
    assert_eq!(wrong, 0);
}

#[tokio::test]
async fn z64_aggregate_and_top_status() {
    fields(&[Field::Aggregate, Field::Top]).await;
}
#[tokio::test]
async fn z64_message_and_reasoning_final_status() {
    fields(&[Field::Message, Field::Reasoning]).await;
}
#[tokio::test]
async fn z64_item_done_status() {
    fields(&[Field::MessageDone, Field::ReasoningDone]).await;
}
#[tokio::test]
async fn z64_item_added_status_is_not_terminal() {
    fields(&[Field::MessageAdded, Field::ReasoningAdded]).await;
}

#[path = "completion.rs"]
mod completion;
#[path = "events.rs"]
mod events;
