//! The CLI's WebSearch request through every protocol, with the provider doing the searching.
use super::*;

fn source() -> Value {
    json!({"stream":true,"max_tokens":256,"tool_choice":{"type":"auto"},
        "messages":[{"role":"user","content":[{"type":"text","text":"Perform a web search for the query: river walks"}]}],
        "tools":[{"type":"web_search_20250305","name":"web_search","allowed_domains":["example.com"],"max_uses":8}]})
}

/// What the provider received, what the CLI received, and the outcome.
async fn search(p: Protocol, source: Value, wire: &str) -> (Value, Vec<Value>, Result<()>) {
    let peer = Peer::new(p).await;
    let key = (peer.project, Area::Main);
    let bound = BoundRequest::prepare(&peer.store, key, ModelRole::Normal, "sample").unwrap();
    let mut progress = ResponseProgress::default();
    let mut out = Vec::new();
    let run = bound.relay_checked(source, &mut out, &mut progress, || panic!(), |_| Ok(()));
    let serve = async {
        let (mut socket, _) = peer.listener.accept().await.unwrap();
        let mut data = Vec::new();
        let body = loop {
            let mut part = [0; 4096];
            let n = socket.read(&mut part).await.unwrap();
            assert!(n > 0);
            data.extend_from_slice(&part[..n]);
            let text = String::from_utf8_lossy(&data);
            if let Some((_, body)) = text.split_once("\r\n\r\n")
                && let Ok(body) = serde_json::from_str::<Value>(body)
            {
                break body;
            }
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n",
            wire.len()
        );
        let _ = socket.write_all((head + wire).as_bytes()).await;
        body
    };
    let (got, body) = tokio::join!(run, serve);
    let events = String::from_utf8(out)
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str(line.strip_prefix("data: ")?).ok())
        .collect();
    (body, events, got.map(|_| ()))
}

fn blocks(events: &[Value]) -> Vec<&Value> {
    let starts = events.iter().filter(|e| e["type"] == "content_block_start");
    starts.map(|e| &e["content_block"]).collect()
}

fn text(events: &[Value]) -> String {
    let parts = events.iter().filter_map(|e| e["delta"]["text"].as_str());
    parts.collect()
}

fn responses(items: &[Value]) -> String {
    let mut wire = data(json!({"type":"response.created","response":{"id":"r1"}}));
    for (n, item) in items.iter().enumerate() {
        wire += &data(json!({"type":"response.output_item.added","output_index":n,"item":item}));
        if item["type"] == "message" {
            wire += &data(
                json!({"type":"response.output_text.delta","output_index":n,"content_index":0,
                "item_id":item["id"],"delta":item["content"][0]["text"]}),
            );
        }
        wire += &data(json!({"type":"response.output_item.done","output_index":n,"item":item}));
    }
    wire + &data(
        json!({"type":"response.completed","response":{"id":"r1","status":"completed",
        "output":items,"usage":{"input_tokens":1,"output_tokens":1}}}),
    )
}

#[tokio::test]
async fn responses_search_returns_its_real_sources() {
    let answer = json!({"type":"message","id":"m1","role":"assistant","status":"completed","content":[
        {"type":"output_text","text":"Two walks.","annotations":[
            {"type":"url_citation","url":"https://example.com/a","title":"Walk A"}]}]});
    let call = json!({"type":"web_search_call","id":"ws1","status":"completed","action":{
        "type":"search","query":"river walks","sources":[
        {"type":"url","url":"https://example.com/a"},{"type":"url","url":"javascript:alert(1)"}]}});
    let wire = responses(&[call, answer.clone()]);
    let (sent, events, got) = search(V1Response, source(), &wire).await;
    assert_eq!(got, Ok(()));
    assert_eq!(sent["tools"][0]["type"], "web_search");
    assert_eq!(sent["tools"].as_array().unwrap().len(), 1);
    assert_eq!(
        sent["tools"][0]["filters"]["allowed_domains"],
        json!(["example.com"])
    );
    assert_eq!(sent["include"], json!(["web_search_call.action.sources"]));
    let shown = blocks(&events);
    let kinds: Vec<_> = shown.iter().map(|b| b["type"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["server_tool_use", "web_search_tool_result", "text"]);
    assert_eq!(shown[0]["id"], shown[1]["tool_use_id"]);
    assert_eq!(
        shown[1]["content"],
        json!([{"type":"web_search_result","url":"https://example.com/a","title":"Walk A"}])
    );
    assert_eq!(text(&events), "Two walks.");

    // An answer without a search must not pass for one.
    let (_, _, got) = search(V1Response, source(), &responses(&[answer])).await;
    assert_eq!(got, Err(Failure::Search));
}

#[tokio::test]
async fn chat_search_marks_answers_without_sources() {
    let chunk = |delta: Value, end: Value| {
        data(json!({"id":"c1","choices":[{"index":0,"delta":delta,"finish_reason":end}]}))
    };
    for cited in [true, false] {
        let mut delta = json!({"role":"assistant","content":"Two walks."});
        if cited {
            delta["annotations"] = json!([{"type":"url_citation","url_citation":
                {"url":"https://example.com/a","title":"Walk A"}}]);
        }
        let wire = chunk(delta, Value::Null) + &chunk(json!({}), json!("stop")) + DONE;
        let (sent, events, got) = search(OpenaiCompatible, source(), &wire).await;
        assert_eq!(got, Ok(()));
        assert_eq!(sent["tools"][0]["type"], "web_search");
        let shown = blocks(&events);
        assert_eq!(shown.len(), if cited { 3 } else { 1 });
        assert!(text(&events).starts_with("Two walks."));
        assert_eq!(text(&events).contains("not independently verified"), !cited);
    }
}

#[tokio::test]
async fn anthropic_search_passes_through() {
    let wire = [
        json!({"type":"message_start","message":{"id":"m1","type":"message","role":"assistant","content":[],"usage":{"input_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"server_tool_use","id":"srvtoolu_1","name":"web_search","input":{}}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"query\":\"river walks\"}"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"web_search_tool_result","tool_use_id":"srvtoolu_1","content":[
            {"type":"web_search_result","url":"https://example.com/a","title":"Walk A","encrypted_content":"x"}]}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"content_block_start","index":2,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"Two walks."}}),
        json!({"type":"content_block_stop","index":2}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
        json!({"type":"message_stop"}),
    ];
    let wire: String = wire
        .iter()
        .map(|e| {
            format!(
                "event: {}\n{}",
                e["type"].as_str().unwrap(),
                data(e.clone())
            )
        })
        .collect();
    let (sent, events, got) = search(Anthropic, source(), &wire).await;
    assert_eq!(got, Ok(()));
    assert_eq!(sent["tools"], source()["tools"]);
    assert_eq!(sent["tool_choice"], json!({"type":"auto"}));
    let shown = blocks(&events);
    assert_eq!(shown.len(), 3);
    assert_eq!(shown[0]["type"], "server_tool_use");
    assert_eq!(shown[1]["content"][0]["title"], "Walk A");
    assert_eq!(text(&events), "Two walks.");
}

/// Leaving out an exclusion silently would search more than was asked.
#[tokio::test]
async fn excluded_domains_are_refused_before_sending() {
    for p in [V1Response, OpenaiCompatible] {
        let peer = Peer::new(p).await;
        let key = (peer.project, Area::Main);
        let bound = BoundRequest::prepare(&peer.store, key, ModelRole::Normal, "sample").unwrap();
        let mut source = source();
        source["tools"][0]["blocked_domains"] = json!(["example.org"]);
        let mut progress = ResponseProgress::default();
        let mut out = tokio::io::sink();
        let got = bound
            .relay_checked(source, &mut out, &mut progress, || panic!(), |_| Ok(()))
            .await;
        assert_eq!(got.map(|_| ()), Err(Failure::Search));
    }
}
