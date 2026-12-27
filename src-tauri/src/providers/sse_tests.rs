//! SSE framing is stream-scoped, not packet-, line- or event-scoped.
use super::*;

const BOM: &str = "\u{feff}";
const FIRST: &str = "首\u{feff}片";
const LAST: &str = "\u{feff}尾";

fn chat(first: &str) -> String {
    let delta = json!({"choices":[{"delta":{"content":first}}]});
    let stop = json!({"choices":[{"delta":{"content":LAST},"finish_reason":"stop"}]});
    format!("data: {delta}\r\n\r\ndata: {stop}\r\n\r\ndata: [DONE]\r\n\r\n")
}

fn messages() -> String {
    let start = json!({"type":"message_start","message":{"id":"m1","usage":{"input_tokens":9}}});
    let block =
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}});
    let text =
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":FIRST}});
    let close = json!({"type":"content_block_stop","index":0});
    let stop = json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}});
    format!(
        "data: {start}\r\n\r\n: {BOM}heartbeat\r\n\r\ndata: {block}\r\n\r\ndata: {text}\r\n\r\ndata: {close}\r\n\r\ndata: {stop}\r\n\r\ndata: {{\"type\":\"message_stop\"}}\r\n\r\n"
    )
}

/// Inject precise slices here; a TCP write is not a guarantee of a read boundary.
fn decode<'a>(
    protocol: Protocol,
    chunks: impl IntoIterator<Item = &'a [u8]>,
) -> (Vec<String>, Result<Answer>) {
    let mut d = decode::Decoder::new(protocol);
    let mut visible = vec![];
    for chunk in chunks {
        match d.feed(chunk, &mut |s| visible.push(s.to_owned())) {
            Ok(false) => {}
            Ok(true) => break,
            Err(error) => return (visible, Err(error)),
        }
    }
    (visible, d.finish(&[]))
}

#[test]
fn z47_data_and_event_all_splits() {
    for event in ["", "event: delta\r\n"] {
        for mark in ["", BOM] {
            let wire = format!("{mark}{event}{}", chat(FIRST));
            for cut in 0..=wire.len() {
                let (a, b) = wire.as_bytes().split_at(cut);
                let (visible, answer) = decode(OpenaiCompatible, [&[][..], a, &[], b]);
                assert_eq!(visible.len(), 2, "cut={cut}, prefix={}", mark.len());
                assert!(visible == [FIRST, LAST]);
                assert!(answer.unwrap().text == visible.concat());
            }
        }
    }
}

#[test]
fn z47_messages_first_event() {
    let body = messages();
    let (parts, answer) = decode(Anthropic, format!("{BOM}{body}").as_bytes().chunks(1));
    let answer = answer.unwrap();
    assert!(parts == [FIRST] && answer.text == FIRST);
    assert_eq!(
        (answer.usage.input, answer.usage.output),
        (Some(9), Some(2))
    );
}

#[test]
fn z47_responses_first_event() {
    let first = json!({"type":"response.output_text.delta","delta":FIRST});
    let last = json!({"type":"response.output_text.delta","delta":LAST});
    let text = format!("{FIRST}{LAST}");
    let end = json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":text}]}]}});
    let prefix = format!("{BOM}data: {first}\n\ndata: {last}\n\n");
    let (parts, missing) = decode(V1Response, prefix.as_bytes().chunks(1));
    assert!(parts == [FIRST, LAST] && matches!(missing, Err(Failure::Invalid)));
    let wire = format!("{prefix}data: {end}\n\n");
    let (parts, answer) = decode(V1Response, wire.as_bytes().chunks(1));
    assert!(parts == [FIRST, LAST] && answer.unwrap().text == text);
}

#[test]
fn z47_event_first_does_not_consume_data() {
    let wire = format!("{BOM}event: message_start\r\n{}", messages());
    let (parts, answer) = decode(Anthropic, wire.as_bytes().chunks(1));
    assert!(parts == [FIRST] && answer.unwrap().text == FIRST);
}

#[test]
fn z47_multiline_crlf_and_empty_chunks() {
    let wire = chat(FIRST).replacen("{\"choices\"", "{\r\ndata: \"choices\"", 1);
    let bytes = BOM.as_bytes();
    for (a, b) in [(3, 3), (1, 3), (2, 3), (1, 2)] {
        let prefix = [
            &[][..],
            &bytes[..a],
            &[],
            &bytes[a..b],
            &[],
            &bytes[b..],
            &[],
        ];
        let (parts, answer) = decode(
            OpenaiCompatible,
            prefix.into_iter().chain(wire.as_bytes().chunks(1)),
        );
        assert!(answer.is_ok(), "split={a}/{b}");
        assert!(parts == [FIRST, LAST]);
    }
}

#[test]
fn z47_only_absolute_start_and_no_false_terminal() {
    for prefix in [
        "\u{feff}\u{feff}",
        "\r\n\u{feff}",
        ": ping\n\n\u{feff}",
        " \u{feff}",
        "\u{fefe}",
    ] {
        let raw = format!("{prefix}{}", chat(FIRST));
        let (parts, answer) = decode(OpenaiCompatible, raw.as_bytes().chunks(1));
        // A prefixed field that isn't exactly 'data:' is still an unknown SSE field.
        assert!(parts == [LAST] && answer.unwrap().text == LAST);
    }
    for n in 0..=3 {
        let (parts, result) = decode(Anthropic, BOM.as_bytes()[..n].chunks(1));
        assert!(parts.is_empty() && matches!(result, Err(Failure::Invalid)));
    }
    for (protocol, raw, terminal) in [
        (Anthropic, messages(), "data: {\"type\":\"message_stop\"}"),
        (OpenaiCompatible, chat(FIRST), "data: [DONE]"),
    ] {
        let (rest, _) = raw.split_once(terminal).unwrap();
        for prefix in ["", BOM] {
            let wire = format!("{prefix}{rest}");
            let (parts, answer) = decode(protocol, wire.as_bytes().chunks(1));
            assert!(parts.first().is_some_and(|s| s == FIRST));
            assert!(matches!(answer, Err(Failure::Invalid)));
        }
    }
}

/// Inspect the slices consumed by the relay independently of HTTP packet coalescing.
#[test]
fn z47_wire_prefix_partition_and_mismatch() {
    for mark in [
        &b""[..],
        b"\xef\xbb\xbf",
        b"\xef\xbb\xbf\xef\xbb\xbf",
        b"\xef\xbb\x80",
        b"\xef\x80\x80",
        b"\xef\xef\xbb\xbf",
        b"\0\xef\xbb\xbf",
    ] {
        for event in ["", "event: message_start\r\n"] {
            // Only use a valid message_start field after unknown prefixes.
            if event.is_empty() && !matches!(mark, b"" | b"\xef\xbb\xbf") {
                continue;
            }
            let body = messages();
            let input = [mark, event.as_bytes(), body.as_bytes()].concat();
            let expected = input.strip_prefix(BOM.as_bytes()).unwrap_or(&input);
            for a in 0..=mark.len() {
                for b in a..=mark.len() {
                    let mut d = decode::Decoder::new(Anthropic);
                    let mut wire = Vec::new();
                    let mut bindings = 0;
                    for chunk in [&[][..], &input[..a], &[], &input[a..b], &[], &input[b..]] {
                        let (_, parts) = d.feed_wire(chunk, &mut |_| {}).unwrap();
                        if let Some(id) = d.message_id.take() {
                            assert!(id == "m1");
                            bindings += 1;
                        }
                        for part in parts {
                            wire.extend_from_slice(part);
                        }
                    }
                    assert!(wire == expected, "length={}, split={a}/{b}", mark.len());
                    assert_eq!(bindings, 1);
                    assert!(d.pending_prefix().is_empty());
                    assert!(d.finish(&[]).unwrap().text == FIRST);
                }
            }
        }
    }
}

#[test]
fn z47_prefix_never_delays_ordinary_data_or_restarts() {
    let mut d = decode::Decoder::new(Anthropic);
    for (index, chunk) in [b"d".as_slice(), b"ata:", b" ", BOM.as_bytes()]
        .into_iter()
        .enumerate()
    {
        let (done, parts) = d.feed_wire(chunk, &mut |_| {}).unwrap();
        assert!(!done && parts.concat() == chunk, "index={index}");
    }
    // A BOM in a field value is data, not framing. It cannot repair malformed JSON.
    let payload = b"{\"type\":\"message_start\"}\r\n\r\n";
    assert!(matches!(
        d.feed(payload, &mut |_| {}),
        Err(Failure::Invalid)
    ));
    for n in 1..=2 {
        let mut d = decode::Decoder::new(Anthropic);
        for byte in BOM.as_bytes()[..n].chunks(1) {
            let (_, parts) = d.feed_wire(byte, &mut |_| {}).unwrap();
            assert!(parts.iter().all(|p| p.is_empty()));
        }
        assert!(d.pending_prefix() == &BOM.as_bytes()[..n]);
        assert!(matches!(d.finish(&[]), Err(Failure::Invalid)));
    }
}

#[test]
fn z47_initial_error_cannot_be_hidden_by_bom() {
    let wire = format!("{BOM}data: {{\"type\":\"error\"}}\n\n{}", chat(FIRST));
    let (parts, result) = decode(OpenaiCompatible, wire.as_bytes().chunks(1));
    assert!(parts.is_empty() && matches!(result, Err(Failure::Upstream)));
}

/// Exercise the actual native response writer, including request binding and terminal publication.
async fn native(raw: impl Into<Vec<u8>>) -> (Vec<u8>, Vec<&'static str>, Result<Vec<Call>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (temp, store) = imported(&format!("http://{}/v1", listener.local_addr().unwrap()));
    let path = temp.path().join("site");
    fs::create_dir(&path).unwrap();
    let id = store.register(&path).unwrap().project_id;
    let request =
        BoundRequest::prepare(&store, (id, Area::Main), ModelRole::Normal, "sample").unwrap();
    let source = json!({"stream":true,"max_tokens":128,"tools":[{"name":"lookup","input_schema":{"type":"object"}}],"messages":[{"role":"user","content":"sample"}]});
    let server = serve(listener, Anthropic, true, 200, raw, None);
    let mut output = vec![];
    let mut signals = vec![];
    let result = request
        .relay_checked(
            source,
            &mut output,
            &mut Default::default(),
            || panic!(),
            |signal| {
                signals.push(match signal {
                    RequestSignal::Prepared(_) => return Ok(()),
                    RequestSignal::Sending => "send",
                    RequestSignal::Response("m1") => "bound",
                    RequestSignal::Completed(answer) if answer.text == FIRST => "complete",
                    _ => panic!("unexpected observation"),
                });
                Ok(())
            },
        )
        .await;
    server.join().unwrap();
    let start = output.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
    (output.split_off(start), signals, result)
}

#[tokio::test]
async fn z47_native_data_wire() {
    let raw = messages().replacen("data: {", "data: {\r\ndata: ", 1);
    for prefix in ["", BOM] {
        let (bytes, signals, result) = native(format!("{prefix}{raw}")).await;
        assert!(result.unwrap().is_empty());
        assert_eq!(signals, ["send", "bound", "complete"]);
        assert!(bytes == raw.as_bytes());
    }
}

#[tokio::test]
async fn z47_native_event_wire_preserves_other_prefixes() {
    for prefix in [
        "\u{fefe}",
        "\u{efff}",
        "\n\u{feff}",
        "\u{feff}\u{feff}",
        BOM,
    ] {
        let raw = format!("{prefix}event: message_start\r\n{}", messages());
        let (bytes, signals, result) = native(raw.clone()).await;
        assert!(result.unwrap().is_empty());
        assert_eq!(signals, ["send", "bound", "complete"]);
        let expected = raw.strip_prefix(BOM).unwrap_or(&raw);
        assert!(
            bytes == expected.as_bytes(),
            "unexpected wire length {} vs {}",
            bytes.len(),
            expected.len()
        );
    }
}

#[tokio::test]
async fn z47_native_missing_terminal_stays_invalid() {
    let raw = messages();
    let (partial, _) = raw.rsplit_once("data: ").unwrap();
    let (bytes, signals, result) = native(format!("{BOM}{partial}")).await;
    assert!(matches!(result, Err(Failure::Invalid)));
    assert_eq!(signals, ["send", "bound"]);
    assert!(bytes == partial.as_bytes());
}

#[tokio::test]
async fn z47_native_truncated_prefix_is_not_a_bom() {
    for n in 0..=3 {
        let prefix = &BOM.as_bytes()[..n];
        let (bytes, signals, result) = native(prefix).await;
        assert!(matches!(result, Err(Failure::Invalid)));
        assert_eq!(signals, ["send"]);
        assert_eq!(bytes.len(), if n == 3 { 0 } else { n });
        assert!(prefix.starts_with(&bytes));
    }
}

#[tokio::test]
async fn z47_native_first_error_prevents_completion() {
    let raw = format!("{BOM}data: {{\"type\":\"error\"}}\n\n{}", messages());
    let (bytes, signals, result) = native(raw).await;
    assert!(matches!(result, Err(Failure::Upstream)));
    assert_eq!(signals, ["send"]);
    assert!(!bytes.windows(12).any(|w| w == b"message_stop"));
}

#[tokio::test]
async fn z47_json_is_not_sse() {
    for prefix in ["", BOM] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = Target {
            protocol: Anthropic,
            url: format!("http://{}/v1", listener.local_addr().unwrap()),
            model: "local/one".into(),
            settings: Default::default(),
            key: None,
        };
        let mut reply = full(Anthropic);
        reply["content"][0]["text"] = json!(FIRST);
        let server = serve(
            listener,
            Anthropic,
            false,
            200,
            format!("{prefix}{reply}"),
            None,
        );
        let turn = Turn {
            prompt: "sample",
            limit: 128,
            stream: false,
            tools: &[Tool {
                name: "lookup",
                description: "",
                schema: json!({"type":"object"}),
            }],
        };
        let (_tx, rx) = watch::channel(false);
        let mut parts = vec![];
        let result = target
            .send(&turn, Effort::Auto, rx, |s| parts.push(s.to_owned()))
            .await;
        server.join().unwrap();
        if prefix.is_empty() {
            assert!(result.unwrap().text == FIRST && parts == [FIRST]);
        } else {
            assert!(matches!(result, Err(Failure::Invalid)) && parts.is_empty());
        }
    }
}
