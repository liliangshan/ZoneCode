//! Loopback-only tests. Servers accept one synthetic request and never forward traffic or execute tools.
use super::*;
use crate::storage::{Area, ModelChoices, ProjectAction, ProjectState, ProviderEdit};
use Protocol::*;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};
#[path = "model_tests.rs"]
mod model_tests;
#[path = "sse_tests.rs"]
mod sse_tests;
#[path = "tail_tests.rs"]
mod tail_tests;
#[path = "terminal_tests.rs"]
mod terminal_tests;
const PROTOCOLS: [Protocol; 3] = [Anthropic, OpenaiCompatible, V1Response];

/// Build actual extension v1 export records, including inert fields excluded from the desktop catalog.
fn export(base: &str) -> Value {
    let providers = ["anthropic","openai-compatible","v1-response"].map(|protocol|json!({
        "id":protocol,"name":protocol,"baseUrl":base,"apiType":protocol,"enabled":true,
        "models":[{"modelId":"local/one"},{"modelId":"off","enabled":false}],"apiKey":"fixture-only-secret","customHeaders":["fixture-only-header"]
    }));
    json!({"version":1,"providers":providers,"currentModel":{"providerId":"anthropic","modelId":"local/one"}})
}

/// Import a private disposable export without reading any installed extension, keys or customer projects.
fn imported(base: &str) -> (tempfile::TempDir, Store) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let store = Store::open(&root.join("data")).unwrap();
    let file = root.join("export.json");
    let original = export(base).to_string();
    fs::write(&file, &original).unwrap();
    let plan = store.preview_export(&file).unwrap();
    assert!(store.catalog().unwrap().providers.is_empty());
    assert!(
        !serde_json::to_string(&plan)
            .unwrap()
            .contains("fixture-only")
    );
    assert_eq!(store.import_export(&plan, plan.token).unwrap().len(), 3);
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    for name in ["providers.json", "models.json"] {
        assert!(
            !fs::read_to_string(root.join("data/models").join(name))
                .unwrap()
                .contains("fixture-only")
        );
    }
    (temp, store)
}

/// A complete call is returned in each native format. The text and opaque tool ID intentionally match.
fn full(p: Protocol) -> Value {
    let usage = json!({"input_tokens":13,"output_tokens":7});
    match p {
        Anthropic => {
            json!({"type":"message","role":"assistant","content":[{"type":"text","text":"早安"},{"type":"tool_use","id":"c1","name":"lookup","input":{"city":"杭州"}}],"stop_reason":"tool_use","usage":usage})
        }
        OpenaiCompatible => {
            json!({"choices":[{"index":0,"finish_reason":"tool_calls","message":{"role":"assistant","content":"早安","tool_calls":[{"id":"c1","type":"function","function":{"name":"lookup","arguments":"{\"city\":\"杭州\"}"}}]}}],"usage":{"prompt_tokens":13,"completion_tokens":7}})
        }
        V1Response => {
            json!({"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"早安"}]},{"type":"function_call","name":"lookup","call_id":"c1","arguments":"{\"city\":\"杭州\"}"}],"usage":usage})
        }
    }
}

/// Include real SSE terminators, cumulative usage and arguments fragmented inside a string.
fn stream(p: Protocol) -> String {
    let events = match p {
        Anthropic => vec![
            json!({"type":"message_start","message":{"usage":{"input_tokens":13,"output_tokens":1}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"早"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"安"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"c1","name":"lookup","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":\"杭"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"州\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":7}}),
            json!({"type":"message_stop"}),
        ],
        OpenaiCompatible => vec![
            json!({"choices":[{"index":0,"delta":{"content":"早"}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"安"}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"lookup","arguments":"{\"city\":\"杭"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"州\"}"}}]},"finish_reason":"tool_calls"}]}),
            json!({"choices":[],"usage":{"prompt_tokens":13,"completion_tokens":7}}),
        ],
        V1Response => vec![
            json!({"type":"response.output_text.delta","delta":"早"}),
            json!({"type":"response.output_text.delta","delta":"安"}),
            json!({"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","name":"lookup","call_id":"c1","arguments":""}}),
            json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"{\"city\":\"杭"}),
            json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":"州\"}"}),
            json!({"type":"response.function_call_arguments.done","output_index":1,"arguments":"{\"city\":\"杭州\"}"}),
            json!({"type":"response.completed","response":full(p)}),
        ],
    };
    let mut wire = String::from(": heartbeat\r\n\r\n");
    for event in events {
        wire.push_str(&format!("data: {event}\r\n\r\n"));
    }
    if p == OpenaiCompatible {
        wire.push_str("data: [DONE]\r\n\r\n");
    }
    wire
}

/// Inspect one HTTP request at the real socket, without logging any payload or header data.
fn serve(
    listener: TcpListener,
    protocol: Protocol,
    streaming: bool,
    status: u16,
    body: impl Into<Vec<u8>>,
    stop: Option<watch::Sender<bool>>,
) -> thread::JoinHandle<()> {
    let body = body.into();
    thread::spawn(move || {
        let (mut socket, source) = listener.accept().unwrap();
        assert!(source.ip().is_loopback());
        socket
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let suffix = match protocol {
            Anthropic => "messages",
            OpenaiCompatible => "chat/completions",
            V1Response => "responses",
        };
        assert!(line.starts_with(&format!("POST /v1/{suffix} HTTP/")));
        let mut length = 0;
        let mut version = false;
        let mut agents = Vec::new();
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            let field = line.to_lowercase();
            if let Some(n) = field.strip_prefix("content-length: ") {
                length = n.trim().parse::<usize>().unwrap();
            }
            if field.starts_with("anthropic-version:") {
                version = true;
            }
            if let Some(value) = field.strip_prefix("user-agent:") {
                agents.push(value.trim().to_owned());
            }
            assert!(
                !field.starts_with("x-session-id:") && !field.starts_with("x-zcode-app-version:")
            );
            assert!(!field.starts_with("authorization:") && !field.starts_with("x-api-key:"));
        }
        assert_eq!(version, protocol == Anthropic);
        assert!(length > 0 && length < 65536);
        let mut input = vec![0; length];
        reader.read_exact(&mut input).unwrap();
        if protocol == V1Response {
            assert!(input.starts_with(br#"{"model":"local/one","input":"#));
            assert_eq!(agents, [concat!("zonecode/", env!("CARGO_PKG_VERSION"))]);
        } else {
            assert!(agents.is_empty());
        }
        let req: Value = serde_json::from_slice(&input).unwrap();
        assert_eq!(req["model"], "local/one");
        assert_eq!(req["stream"], streaming);
        let tool = &req["tools"][0];
        match protocol {
            Anthropic => {
                assert_eq!(tool["input_schema"]["type"], "object");
                assert_eq!(req["messages"][0]["content"], "sample");
            }
            OpenaiCompatible => {
                assert_eq!(tool["function"]["name"], "lookup");
                if streaming {
                    assert_eq!(req["stream_options"]["include_usage"], true);
                }
            }
            V1Response => {
                assert_eq!(req["input"], "sample");
                assert_eq!(req["store"], false);
                assert_eq!(tool["name"], "lookup");
            }
        }
        let mime = if streaming {
            "text/event-stream"
        } else {
            "application/json"
        };
        write!(socket,"HTTP/1.1 {status} Test\r\nContent-Type: {mime}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",body.len()).unwrap();
        if let Some(signal) = stop {
            socket.write_all(b": waiting\n\n").unwrap();
            signal.send(true).unwrap();
            let mut byte = [0];
            assert!(matches!(reader.read(&mut byte), Ok(0) | Err(_)));
            return;
        }
        for part in body.chunks(7) {
            if socket.write_all(part).is_err() {
                break;
            }
        }
    })
}

/// Check raw bytes, not the parsed map (whose keys are sorted again).
#[test]
fn responses_put_model_before_large_input_without_changing_nested_fields() {
    let target = Target {
        protocol: V1Response,
        url: "https://fixture.invalid/v1".into(),
        model: "fixture/quoted-\"name\"".into(),
        settings: Default::default(),
        key: None,
    };
    let input = json!({
        "model":target.model, "input":[{"role":"user","content":"a".repeat(1_800_000)}],
        "metadata":{"model":"inner"}, "store":false, "temperature":1,
        "tools":[{"type":"function","strict":false}], "prompt_cache_key":"synthetic"
    });
    let req = target.post_stream(&input, None).unwrap();
    for builder in [req.try_clone().unwrap(), req] {
        let request = builder.build().unwrap();
        let bytes = request.body().unwrap().as_bytes().unwrap();
        assert!(bytes.starts_with(br#"{"model":"fixture/quoted-\"name\"","input":["#));
        assert_eq!(request.headers().get_all("user-agent").iter().count(), 1);
        assert_eq!(request.headers()["user-agent"], PRODUCT);
        assert_eq!(request.headers()["content-type"], "application/json");
        assert!(serde_json::from_slice::<Value>(bytes).unwrap() == input);
        let wire = std::str::from_utf8(bytes).unwrap();
        assert_eq!(wire.matches("\"model\":").count(), 2); // one top-level, one nested
    }
}

/// Match the extension's path join for bare roots, versioned gateways and complete endpoints.
#[test]
fn provider_routes_keep_the_configured_prefix() {
    for (protocol, suffix) in
        PROTOCOLS
            .into_iter()
            .zip(["messages", "chat/completions", "responses"])
    {
        for prefix in ["", "/v1", "/gateway/v1"] {
            let expected = format!("https://fixture.invalid{prefix}/{suffix}");
            for base in [
                format!("https://fixture.invalid{prefix}/"),
                format!("{expected}/"),
            ] {
                let target = Target {
                    protocol,
                    url: base,
                    model: "local/one".into(),
                    settings: Default::default(),
                    key: None,
                };
                assert_eq!(target.route().unwrap().as_str(), expected);
            }
        }
    }
}

/// Round-trip both output forms, streamed tools, usage, cancellation, HTTP and protocol failures for each API.
#[tokio::test]
async fn isolated_provider_matrix() {
    let tools = [Tool {
        name: "lookup",
        description: "Fixture only",
        schema: json!({"type":"object","properties":{"city":{"type":"string"}}}),
    }];
    for protocol in PROTOCOLS {
        for scenario in ["full", "sse", "cancel", "http", "error", "truncated"] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let (_tmp, store) = imported(&format!("http://{}/v1/", listener.local_addr().unwrap()));
            let row = store
                .provider_rows()
                .unwrap()
                .into_iter()
                .find(|p| p.protocol == protocol)
                .unwrap();
            assert_eq!(row.models, ["local/one"]);
            let (tx, rx) = watch::channel(false);
            let streaming = scenario != "full";
            let body = match scenario {
                "full" => full(protocol).to_string(),
                "sse" => stream(protocol),
                "cancel" => " ".repeat(4096),
                "http" => "untrusted failure".into(),
                "error" => {
                    "data: {\"type\":\"error\",\"error\":{\"message\":\"private\"}}\n\n".into()
                }
                _ => ": no terminal\n\n".into(),
            };
            let server = serve(
                listener,
                protocol,
                streaming,
                if scenario == "http" { 429 } else { 200 },
                body,
                (scenario == "cancel").then(|| tx.clone()),
            );
            let mut deltas = vec![];
            let turn = Turn {
                prompt: "sample",
                tools: &tools,
                stream: streaming,
                limit: 128,
            };
            let response = tokio::time::timeout(
                Duration::from_secs(6),
                execute(
                    &store,
                    row.id,
                    "local/one",
                    row.revision,
                    &turn,
                    rx,
                    |part| deltas.push(part.to_owned()),
                ),
            )
            .await
            .unwrap();
            drop(tx);
            tokio::task::spawn_blocking(move || server.join().unwrap())
                .await
                .unwrap();
            match scenario {
                "full" | "sse" => {
                    let answer = response.unwrap();
                    assert_eq!(answer.text, "早安");
                    assert_eq!(deltas.concat(), "早安");
                    assert_eq!(deltas.len(), if streaming { 2 } else { 1 });
                    assert_eq!(
                        answer.calls,
                        [Call {
                            id: "c1".into(),
                            name: "lookup".into(),
                            arguments: json!({"city":"杭州"})
                        }]
                    );
                    assert_eq!(
                        (answer.usage.input, answer.usage.output),
                        (Some(13), Some(7))
                    );
                }
                "cancel" => assert_eq!(response, Err(Failure::Cancelled)),
                "http" => assert_eq!(response, Err(Failure::Http(429))),
                "error" => assert_eq!(response, Err(Failure::Upstream)),
                _ => assert_eq!(response, Err(Failure::Invalid)),
            }
        }
        println!(
            "{protocol:?}: JSON + SSE, lookup(c1), input=13 output=7, cancel, HTTP 429, error frame, EOF: pass"
        );
    }
}

/// Split even inside multibyte characters; malformed tool JSON or undeclared tools must not be accepted.
#[test]
fn fragmented_tool_validation() {
    for p in PROTOCOLS {
        let mut decoder = decode::Decoder::new(p);
        let mut output = String::new();
        for b in stream(p).bytes() {
            decoder
                .feed(&[b], &mut |part| output.push_str(part))
                .unwrap();
        }
        assert_eq!(output, "早安");
        assert_eq!(decoder.finish(&[]), Err(Failure::ToolUnavailable));
        let mut decoder = decode::Decoder::new(p);
        decoder.full(&full(p), &mut |_| {}).unwrap();
        assert!(
            decoder
                .finish(&[Tool {
                    name: "other",
                    description: "fixture",
                    schema: json!({})
                }])
                .is_err()
        );
    }
}

/// Only our own MCP namespace may reach the CLI undeclared. Its arguments are still checked.
#[test]
fn undeclared_mcp_names_do_not_reject_the_turn() {
    for p in PROTOCOLS {
        let finish = |name: &str| {
            let mut decoder = decode::Decoder::new(p);
            for b in stream(p).replace("lookup", name).bytes() {
                decoder.feed(&[b], &mut |_| {}).unwrap();
            }
            decoder.finish(&[])
        };
        let name = "mcp__zonecodeMcp__db__gone";
        assert_eq!(finish(name).unwrap().calls[0].name, name);
        for other in [
            "mcp__zonecodeMcp__",
            "mcp__zonecodeMcp",
            "mcp__zonecodemcp__db__gone",
            "x_mcp__zonecodeMcp__db__gone",
            "mcp__other__db__gone",
            "db__gone",
        ] {
            assert_eq!(finish(other), Err(Failure::ToolUnavailable), "{other}");
        }
    }
}

/// Optional and nested arguments have to reach each provider exactly as declared.
#[test]
fn tool_definitions_stay_non_strict() {
    let schema = json!({"type":"object","required":["id"],"properties":{
        "id":{"type":"string"},"filter":{"type":"object"},"limit":{"type":"integer","default":5}}});
    let (name, description) = ("mcp__zonecodeMcp__db__find", "Find rows");
    let common = json!({"name":name,"description":description});
    let with = |fields: Value| {
        let mut tool = common.clone();
        for (key, value) in fields.as_object().unwrap() {
            tool[key] = value.clone();
        }
        tool
    };
    for protocol in PROTOCOLS {
        let target = Target {
            protocol,
            url: "https://fixture.invalid/v1".into(),
            model: "local/one".into(),
            settings: Default::default(),
            key: None,
        };
        let tools = [Tool {
            name,
            description,
            schema: schema.clone(),
        }];
        let turn = Turn {
            prompt: "sample",
            tools: &tools,
            stream: true,
            limit: 64,
        };
        let body = target.body(&turn, Default::default()).unwrap();
        let expected = match protocol {
            Anthropic => with(json!({"input_schema":schema})),
            OpenaiCompatible => {
                json!({"type":"function","function":with(json!({"parameters":schema}))})
            }
            V1Response => with(json!({"type":"function","parameters":schema,"strict":false})),
        };
        assert_eq!(body["tools"], json!([expected]));
    }
}

/// Local writes preserve identity and failed writes leave the previous catalog and selection intact.
#[test]
fn providers_edit_disable_reselect_without_network() {
    let (tmp, store) = imported("https://fixture.invalid/v1");
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let id = store.register(&project).unwrap().project_id;
    let rows = store.provider_rows().unwrap();
    let p = &rows[1];
    let old = p.revision;
    let edit = |revision, enabled| ProviderEdit {
        id: p.id,
        name: "Renamed".into(),
        protocol: p.protocol,
        base_url: p.base_url.clone(),
        enabled: Some(enabled),
        models: vec!["local/one".into(), "local/new".into()],
        revision: Some(revision),
    };
    let initial = store
        .catalog()
        .unwrap()
        .active_model(p.id, "local/one")
        .unwrap()
        .1
        .id;
    let rows = store.write_provider(edit(old, true), false, None).unwrap();
    assert!(store.write_provider(edit(old, false), false, None).is_err());
    let rows = store
        .choose_default(p.id, "local/one", rows[0].revision)
        .unwrap();
    assert_eq!(store.catalog().unwrap().default_model_id, Some(initial));
    let choices: ModelChoices =
        serde_json::from_value(json!({"normal":{"providerId":p.id,"modelId":"local/one"}}))
            .unwrap();
    let selected = store
        .choose_models(id, Area::Parallel, &choices, rows[0].revision)
        .unwrap();
    assert_eq!(selected.normal_model_id, Some(initial));
    let rows = store
        .write_provider(edit(rows[0].revision, false), false, None)
        .unwrap();
    assert!(!rows[1].enabled);
    assert!(
        store
            .checked_provider(p.id, "local/one", rows[0].revision)
            .is_err()
    );
    assert!(
        store
            .choose_models(id, Area::Main, &choices, rows[0].revision)
            .is_err()
    );
    let saved = store.list_projects().unwrap().remove(0);
    assert_eq!(saved.main.normal_model_id, None);
    assert_eq!(saved.parallel.normal_model_id, Some(initial));
    assert!(store.catalog().unwrap().default_model_id.is_none());
    let startup = store.recover_open().unwrap();
    assert!(startup.view(&store, id, Area::Parallel).is_ok());
    let rows = store
        .write_provider(edit(rows[0].revision, true), false, None)
        .unwrap();
    assert_eq!(
        store
            .catalog()
            .unwrap()
            .active_model(p.id, "local/one")
            .unwrap()
            .1
            .id,
        initial
    );
    let mut invalid = edit(rows[0].revision, true);
    invalid.base_url = Some("http://outside.invalid/path?key=never".into());
    assert!(store.write_provider(invalid, false, None).is_err());
    crate::storage::tests::failing("models.json", crate::storage::tests::Fault::Replace, || {
        store.write_provider(edit(rows[0].revision, false), false, None)
    });
    assert!(store.provider_rows().unwrap()[1].enabled);
    store
        .change_project(id, ProjectState::Open, &ProjectAction::Archive)
        .unwrap();
    assert!(
        store
            .choose_models(id, Area::Parallel, &choices, rows[0].revision)
            .is_err()
    );
}

/// Gateways may omit a zero cache write while reporting reads. The CLI and the extension treat
/// that response as write 0, so the hit rate can still be shown.
#[test]
fn missing_cache_write_with_reported_read_counts_as_zero() {
    for (usage, cached, write) in [
        (
            json!({"input_tokens":1006,"output_tokens":5746,"cache_read_input_tokens":99072}),
            Some(99072),
            Some(0),
        ),
        (json!({"input_tokens":13,"output_tokens":7}), None, None),
        (
            json!({"input_tokens":10,"cache_read_input_tokens":5,"cache_creation_input_tokens":7}),
            Some(5),
            Some(7),
        ),
        (
            json!({"input_tokens":10,"cache_read_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":3,"ephemeral_5m_input_tokens":4}}),
            Some(5),
            Some(7),
        ),
    ] {
        let mut message = full(Anthropic);
        message["usage"] = usage;
        let mut decoder = decode::Decoder::new(Anthropic);
        decoder.full(&message, &mut |_| {}).unwrap();
        let answer = decoder
            .finish(&[Tool {
                name: "lookup",
                description: "fixture",
                schema: json!({}),
            }])
            .unwrap();
        assert_eq!(
            (answer.usage.cached, answer.usage.cache_write),
            (cached, write)
        );
    }
}
