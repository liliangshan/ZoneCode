//! Model policies must survive disk round trips and affect the actual CLI relay, not just the UI.
use super::*;
use crate::storage::{CacheMode, CatalogAction, ModelSettings, ReasoningMode, SamplingMode};

fn project(tmp: &tempfile::TempDir, store: &Store) -> Uuid {
    let path = tmp.path().join("site");
    fs::create_dir(&path).unwrap();
    store.register(&path).unwrap().project_id
}

fn save(store: &Store, protocol: Protocol, settings: &ModelSettings) -> Uuid {
    let row = store
        .provider_rows()
        .unwrap()
        .into_iter()
        .find(|r| r.protocol == protocol)
        .unwrap();
    let action = serde_json::from_value(
        json!({"kind":"save", "modelId":"local/one", "enabled":true, "settings":settings}),
    )
    .unwrap();
    let rows = store.change_catalog(row.id, row.revision, action).unwrap();
    store
        .choose_default(row.id, "local/one", rows[0].revision)
        .unwrap();
    row.id
}

#[test]
fn extension_import_keeps_model_settings_not_unrelated_fields() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let path = tmp.path().join("import.json");
    let mut source = export("https://fixture.invalid/v1");
    source["providers"][2]["models"] = json!([
        {"modelId":"alias","displayName":"Local alias","contextLength":0,"maxTokens":8192,
         "temperature":0,"topP":0.7,"samplingMode":"top_p","cacheMode":"passthrough",
         "explicitCache":true,"reasoningMode":"off","vision":false,"tools":true,"apiKey":"fixture-only-secret"},
        {"modelId":"custom","contextLength":200000}
    ]);
    fs::write(&path, source.to_string()).unwrap();
    let plan = store.preview_export(&path).unwrap();
    store.import_export(&plan, plan.token).unwrap();
    let rows = store.provider_rows().unwrap();
    let models = &rows[2].model_details;
    assert_eq!(
        models[0].settings,
        ModelSettings {
            display_name: "Local alias".into(),
            context_length: 512_000,
            max_tokens: 8192,
            temperature: 0.,
            top_p: 0.7,
            sampling_mode: SamplingMode::TopP,
            cache_mode: CacheMode::Passthrough,
            explicit_cache: true,
            reasoning_mode: ReasoningMode::Off,
        }
    );
    assert_eq!(models[1].settings.context_length, 200_000);
    let stored = fs::read_to_string(tmp.path().join("data/models/models.json")).unwrap();
    assert!(
        !stored.contains("fixture-only")
            && !stored.contains("\"vision\"")
            && !stored.contains("\"tools\"")
    );
}

#[test]
fn global_context_applies_at_handoff_not_to_an_inflight_request() {
    let (temp, store) = imported("https://fixture.invalid/v1");
    let project = project(&temp, &store);
    save(&store, Anthropic, &ModelSettings::default());
    let prepare =
        |area, role| BoundRequest::prepare(&store, (project, area), role, "test").unwrap();
    let inflight = prepare(Area::Main, ModelRole::Normal);
    let start = store.catalog_view().unwrap();
    let future = store
        .set_default_context(start.revision, 128_000, false)
        .unwrap();
    assert_eq!(
        prepare(Area::Parallel, ModelRole::TaskFlow).context_limit(),
        512_000
    );
    store
        .set_default_context(future.revision, 128_000, true)
        .unwrap();
    assert_eq!(inflight.context_limit(), 512_000);
    assert_eq!(inflight.compact_at(), 393_600);
    for area in [Area::Main, Area::Parallel] {
        for role in [
            ModelRole::Normal,
            ModelRole::TaskFlow,
            ModelRole::Compaction,
        ] {
            let next = prepare(area, role);
            assert_eq!(next.context_limit(), 128_000);
            assert_eq!(next.compact_at(), 95_000);
        }
    }
    assert_eq!(store.normal_context(project).unwrap(), 128_000);
}

#[test]
fn settings_persist_and_disable_is_not_delete() {
    let (tmp, store) = imported("https://fixture.invalid/v1");
    let original = store.provider_rows().unwrap().remove(2);
    let defaults = &original.model_details[0].settings;
    assert_eq!(
        (
            defaults.context_length,
            defaults.max_tokens,
            defaults.compact_at()
        ),
        (512_000, 0, 393_600)
    );
    let settings = ModelSettings {
        display_name: "Daily".into(),
        context_length: 200_000,
        max_tokens: 8_000,
        temperature: 0.,
        top_p: 0.8,
        sampling_mode: SamplingMode::Both,
        cache_mode: CacheMode::Passthrough,
        explicit_cache: true,
        reasoning_mode: ReasoningMode::Off,
    };
    assert_eq!(settings.compact_at(), 172_800);
    let id = save(&store, V1Response, &settings);
    assert!(
        store
            .change_catalog(id, original.revision, CatalogAction::DeleteProvider)
            .is_err()
    );
    let backup = tmp.path().join("models.zcbackup");
    store.backup_config(&backup).unwrap();
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let get = || {
        store
            .provider_rows()
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap()
    };
    let apply = |action| store.change_catalog(id, get().revision, action).unwrap();
    assert_eq!(get().model_details[0].settings, settings);
    for bad in [
        json!({"temperature":2.1}),
        json!({"topP":-0.2}),
        json!({"contextLength":0}),
        json!({"maxTokens":1001,"contextLength":1000}),
    ] {
        let action = serde_json::from_value(
            json!({"kind":"save","modelId":"local/one","enabled":true,"settings":bad}),
        )
        .unwrap();
        let revision = get().revision;
        assert!(store.change_catalog(id, revision, action).is_err());
        assert_eq!(revision, get().revision);
    }
    apply(CatalogAction::Toggle {
        model_id: "local/one".into(),
        enabled: false,
    });
    assert!(get().models.is_empty() && get().default_model.is_none());
    assert!(
        store
            .checked_provider(id, "local/one", get().revision)
            .is_err()
    );
    apply(CatalogAction::Add {
        model_ids: vec!["local/one".into(), "new".into()],
    });
    assert_eq!(get().models, ["new"]);
    assert_eq!(get().model_details.len(), 2);
    assert_eq!(get().model_details[0].settings, settings);
    apply(CatalogAction::Remove {
        model_id: "local/one".into(),
    });
    assert_eq!(get().model_details.len(), 1);
    let plan = store.preview_restore(&backup).unwrap();
    // Restoration applies the current ordinary window, unlike an enable toggle.
    let restored = ModelSettings {
        context_length: 512_000,
        ..settings
    };
    let preview = plan.rows.iter().find(|row| row.id == id).unwrap();
    assert_eq!(preview.model_details[0].settings, restored);
    let token = plan.token;
    store.restore_config(plan, token).unwrap();
    assert_eq!(get().model_details[0].settings, restored);
    assert_eq!(get().models, ["local/one", "new"]);
    apply(CatalogAction::DeleteProvider);
    assert!(!store.provider_rows().unwrap().iter().any(|p| p.id == id));
    assert!(
        store
            .catalog()
            .unwrap()
            .active_model(id, "local/one")
            .is_err()
    );
}

fn render_main(req: &BoundRequest, source: &Value, tools: &[Tool<'_>]) -> Result<Value> {
    req.cli_body(
        source,
        tools,
        crate::runtime::instruction_layout(req, source, false),
    )
}

fn source() -> Value {
    let hint = json!({"type":"ephemeral","ttl":"1h"});
    json!({"stream":true,"max_tokens":32000,"temperature":0.99,"top_p":0.5,
        "metadata":{"user_id":"not-a-cache-key"},"thinking":{"type":"enabled","budget_tokens":4096},
        "system":[{"type":"text","text":"fixed","cache_control":hint}],
        "tools":[{"name":"read","input_schema":{"type":"object"},"cache_control":hint}],
        "messages":[{"role":"user","content":[{"type":"text","text":"hello","cache_control":hint}]}]})
}

#[test]
fn image_links_across_all_provider_protocols() {
    let (temp, store) = imported("https://fixture.invalid/v1");
    let owner = (project(&temp, &store), Area::Main);
    for protocol in PROTOCOLS {
        save(&store, protocol, &ModelSettings::default());
        let req = BoundRequest::prepare(&store, owner, ModelRole::Normal, "hello").unwrap();
        for host in [
            "b.s3.us-east-1.amazonaws.com",
            "b-123.cos.ap-guangzhou.myqcloud.com",
            "b.oss-cn-hangzhou.aliyuncs.com",
            "objects.example.com",
        ] {
            for query in ["", "?test=private"] {
                let url = format!("https://{host}/sample.png{query}");
                let mut src = source();
                let block = json!({"type":"image","source":{"type":"url","url":url}});
                src["messages"][0]["content"] = json!([{"type":"text","text":"hello"},block]);
                let body = render_main(&req, &src, &[]).unwrap();
                let link = match protocol {
                    Anthropic => &body["messages"][0]["content"][1]["source"]["url"],
                    OpenaiCompatible => &body["messages"][1]["content"][1]["image_url"]["url"],
                    V1Response => &body["input"][1]["content"][1]["image_url"],
                };
                assert_eq!(link, &url);
                src["messages"][0]["content"] = json!([{"type":"tool_result","tool_use_id":"tool","content":[{"type":"text","text":"hello"},block]}]);
                let nested = render_main(&req, &src, &[]).unwrap().to_string();
                assert!(nested.contains(&url) && nested.contains("hello"));
            }
        }
    }
}

#[test]
fn sampling_and_breakpoints_follow_the_selected_model() {
    let (temp, store) = imported("https://fixture.invalid/v1");
    let owner = (project(&temp, &store), Area::Main);
    let tools = [Tool {
        name: "read",
        description: "",
        schema: json!({"type":"object"}),
    }];
    let id = Uuid::new_v4();
    for protocol in PROTOCOLS {
        for (mode, temperature, top_p) in [
            (SamplingMode::Both, true, true),
            (SamplingMode::Temperature, true, false),
            (SamplingMode::TopP, false, true),
            (SamplingMode::None, false, false),
        ] {
            let settings = ModelSettings {
                sampling_mode: mode,
                temperature: 0.,
                top_p: 0.8,
                max_tokens: 8192,
                cache_mode: CacheMode::Passthrough,
                ..Default::default()
            };
            save(&store, protocol, &settings);
            let mut req = BoundRequest::prepare(&store, owner, ModelRole::Normal, "hello").unwrap();
            req.bind_session(id);
            let body = render_main(&req, &source(), &tools).unwrap();
            assert_eq!(
                body.get("temperature").and_then(Value::as_f64),
                (temperature && protocol != Anthropic).then_some(0.)
            );
            assert_eq!(
                body.get("top_p").and_then(Value::as_f64),
                (top_p && protocol != Anthropic).then_some(0.8)
            );
            assert_eq!(
                body[if protocol == V1Response {
                    "max_output_tokens"
                } else {
                    "max_tokens"
                }],
                8192
            );
            assert!(body.get("prompt_cache_key").is_none());
            assert_eq!(body.to_string().matches("\"cache_control\"").count(), 3);
            assert_eq!(body.get("instructions").is_some(), protocol == V1Response);
            req.target.settings.cache_mode = CacheMode::Off;
            let off = render_main(&req, &source(), &tools).unwrap();
            assert!(!off.to_string().contains("cache_control"));
            req.target.settings.explicit_cache = true;
            let mut missing = source();
            missing["system"] = "  ".into();
            assert!(
                render_main(&req, &missing, &tools)
                    .unwrap()
                    .get("prompt_cache_key")
                    .is_none()
            );
            if protocol == Anthropic {
                assert!(
                    render_main(&req, &source(), &tools)
                        .unwrap()
                        .get("prompt_cache_key")
                        .is_none()
                );
            }
        }
    }
}

/// Inspect actual loopback requests and replay public reasoning summaries and token counts.
#[tokio::test]
async fn gateway_explicit_cache_and_reasoning() {
    for protocol in [OpenaiCompatible, V1Response] {
        let responses = protocol == V1Response;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (temp, store) = imported(&format!("http://{}/v1", listener.local_addr().unwrap()));
        let project = project(&temp, &store);
        let main = Uuid::new_v4();
        let parallel = Uuid::new_v4();
        let worker = thread::spawn(move || {
            for (n, session) in [main, main, parallel].into_iter().enumerate() {
                let (mut socket, peer) = listener.accept().unwrap();
                assert!(peer.ip().is_loopback());
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut input = BufReader::new(&socket);
                let mut length = 0;
                let mut path = String::new();
                input.read_line(&mut path).unwrap();
                assert_eq!(
                    path,
                    if responses {
                        "POST /v1/responses HTTP/1.1\r\n"
                    } else {
                        "POST /v1/chat/completions HTTP/1.1\r\n"
                    }
                );
                let mut agents = Vec::new();
                let mut session_ids = Vec::new();
                let mut app_versions = Vec::new();
                loop {
                    let mut line = String::new();
                    assert!(input.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap();
                        } else if name.eq_ignore_ascii_case("user-agent") {
                            agents.push(value.trim().to_owned());
                        } else if name.eq_ignore_ascii_case("x-session-id") {
                            session_ids.push(value.trim().to_owned());
                        } else if name.eq_ignore_ascii_case("x-zcode-app-version") {
                            app_versions.push(value.trim().to_owned());
                        }
                        assert!(!name.to_ascii_lowercase().starts_with("anthropic-"));
                    }
                }
                let mut bytes = vec![0; length];
                input.read_exact(&mut bytes).unwrap();
                assert_eq!(session_ids, [session.to_string()]);
                assert_eq!(app_versions, [env!("CARGO_PKG_VERSION")]);
                if responses {
                    let product = concat!("zonecode/", env!("CARGO_PKG_VERSION"));
                    let expected = if n == 0 {
                        product.to_owned()
                    } else {
                        format!("claude-cli/2.1.352 (external, sdk-cli) {product}")
                    };
                    assert_eq!(agents, [expected]);
                    assert!(bytes.starts_with(br#"{"model":"local/one","input":"#));
                } else {
                    assert!(agents.is_empty());
                }
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                if !responses {
                    assert!(body.get("metadata").is_none() && body.get("user").is_none());
                }
                assert!(body.get("cliAgent").is_none());
                assert!(body.get("x-session-id").is_none());
                assert!(body.get("x-zcode-app-version").is_none());
                assert_eq!(body["prompt_cache_key"], session.to_string());
                assert_eq!(
                    body["prompt_cache_options"],
                    json!({"mode":"explicit","ttl":"30m"})
                );
                assert!(!body.to_string().contains("not-a-cache-key"));
                assert!(!body.to_string().contains("ephemeral"));
                assert_eq!(body["model"], "local/one");
                if responses {
                    assert_eq!(body["instructions"], "Follow the developer instructions.");
                    assert_eq!(
                        body["input"],
                        json!([
                            {"role":"developer","content":[{"type":"input_text","text":"fixed"}]},
                            {"role":"user","content":[{"type":"input_text","text":"hello"}]}
                        ])
                    );
                    assert_eq!(
                        body["reasoning"]["summary"].as_str(),
                        (n != 2).then_some("auto")
                    );
                    assert!(!body.to_string().contains("cache_control"));
                } else {
                    assert_eq!(
                        body["messages"][0]["cache_control"]["prompt_cache_breakpoint"]["mode"],
                        "explicit"
                    );
                    assert_eq!(
                        body["reasoning_effort"].as_str(),
                        (n != 2).then_some("medium")
                    );
                }
                let frames = if responses {
                    vec![
                        json!({"type":"response.reasoning_summary_text.delta","delta":"plan"}),
                        json!({"type":"response.reasoning_summary_text.done","text":"plan"}),
                        json!({"type":"response.output_text.delta","delta":"OK"}),
                        json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"reasoning","summary":[{"type":"summary_text","text":"plan"}]},{"type":"message","content":[{"type":"output_text","text":"OK"}]}],"usage":{"input_tokens":100,"input_tokens_details":{"cached_tokens":70},"cache_write_tokens":10,"output_tokens":4}}}),
                    ]
                } else {
                    vec![
                        json!({"choices":[{"delta":{"reasoning_content":"plan"}}]}),
                        json!({"choices":[{"delta":{"content":"OK"},"finish_reason":"stop"}]}),
                        json!({"choices":[],"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":70},"cache_write_tokens":10,"completion_tokens":4}}),
                    ]
                };
                let mut sse = frames
                    .iter()
                    .map(|f| format!("data: {f}\n\n"))
                    .collect::<String>();
                if !responses {
                    sse.push_str("data: [DONE]\n\n");
                }
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",sse.len()).unwrap();
            }
        });
        for (n, session) in [main, main, parallel].into_iter().enumerate() {
            let settings = ModelSettings {
                explicit_cache: true,
                cache_mode: CacheMode::Passthrough,
                reasoning_mode: if n == 2 {
                    ReasoningMode::Off
                } else {
                    ReasoningMode::Passthrough
                },
                ..Default::default()
            };
            save(&store, protocol, &settings);
            let mut req = BoundRequest::prepare(
                &store,
                (project, if n == 2 { Area::Parallel } else { Area::Main }),
                ModelRole::Normal,
                "hello",
            )
            .unwrap();
            req.bind_session(session);
            let mut source = source();
            source["metadata"]["session_id"] = "foreign".into();
            source["x-session-id"] = "foreign".into();
            source["x-zcode-app-version"] = "untrusted".into();
            if n != 0 {
                let cli = "claude-cli/2.1.352 (external, sdk-cli)";
                source["cliAgent"] = if n == 1 {
                    cli.into()
                } else {
                    format!("{cli} zonecode/{}", env!("CARGO_PKG_VERSION")).into()
                };
            }
            let mut bytes = Vec::new();
            req.relay_cli(source, &mut bytes).await.unwrap();
            let events = String::from_utf8(bytes).unwrap();
            assert_eq!(
                events.matches("thinking_delta").count(),
                usize::from(n != 2)
            );
            assert_eq!(events.matches("plan").count(), usize::from(n != 2));
            assert_eq!(events.matches("text_delta").count(), 1);
            assert!(
                events.contains("\"input_tokens\":20")
                    && events.contains("\"cache_read_input_tokens\":70")
                    && events.contains("\"cache_creation_input_tokens\":10")
            );
        }
        worker.join().unwrap();
    }
}

#[path = "response_layout_tests.rs"]
mod layout;

/// `claude-opus-5-6` answers any value with "does not support temperature; omit it".
#[test]
fn anthropic_requests_never_carry_sampling() {
    let (temp, store) = imported("https://fixture.invalid/v1");
    let owner = (project(&temp, &store), Area::Main);
    for value in [1., 0.5] {
        let settings = ModelSettings {
            sampling_mode: SamplingMode::Both,
            temperature: value,
            top_p: value,
            ..Default::default()
        };
        for protocol in PROTOCOLS {
            save(&store, protocol, &settings);
            let req = BoundRequest::prepare(&store, owner, ModelRole::Normal, "hello").unwrap();
            let mut cli = source();
            cli["temperature"] = 1.into();
            cli["top_p"] = 1.into();
            let body = render_main(&req, &cli, &[]).unwrap();
            for key in ["temperature", "top_p"] {
                let expected = (protocol != Anthropic).then_some(value);
                assert_eq!(body.get(key).and_then(Value::as_f64), expected);
            }
        }
    }
}

#[test]
fn history_from_another_provider_is_valid_for_anthropic() {
    let (temp, store) = imported("https://fixture.invalid/v1");
    let owner = (project(&temp, &store), Area::Main);
    save(&store, Anthropic, &ModelSettings::default());
    let req = BoundRequest::prepare(&store, owner, ModelRole::Normal, "hello").unwrap();
    let signed = json!({"type":"thinking","thinking":"","signature":"s".repeat(300)});
    let call = json!({"type":"tool_use","id":"t1","name":"read","input":{}});
    let mut body = source();
    body["messages"] = json!([
        {"role":"user","content":"one"},
        {"role":"assistant","content":[{"type":"thinking","thinking":"converted","signature":""}]},
        {"role":"assistant","content":[{"type":"thinking","thinking":"converted"},{"type":"text","text":""},call]},
        {"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},
        {"role":"assistant","content":[signed,{"type":"text","text":"two"}]},
        {"role":"user","content":"hello"}
    ]);
    let sent = render_main(&req, &body, &[]).unwrap();
    assert_eq!(
        sent["messages"],
        json!([
            {"role":"user","content":"one"},
            {"role":"assistant","content":[call]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]},
            {"role":"assistant","content":[signed,{"type":"text","text":"two"}]},
            {"role":"user","content":"hello"}
        ])
    );
}
