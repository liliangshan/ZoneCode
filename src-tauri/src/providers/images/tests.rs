use super::*;
use crate::storage::images::{Auth, Edit, KeyAction};
use std::fs;
mod delivery;
mod shutdown;

fn setup() -> (tempfile::TempDir, Store, Scope) {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("profile")).unwrap();
    let project = temp.path().join("project");
    fs::create_dir(&project).unwrap();
    let id = store.register(&project).unwrap().project_id;
    let scope = Scope::current(&store, id, Area::Main).unwrap();
    (temp, store, scope)
}
fn custom() -> Config {
    Config {
        source: Source::Custom,
        enabled: true,
        base_url: "https://images.example.org/v1".into(),
        model_id: "image".into(),
        auth_mode: Auth::None,
        ..Default::default()
    }
}
fn edit(config: Config) -> Edit {
    Edit {
        config,
        expected_revision: Uuid::nil(),
        catalog_revision: None,
        key_action: KeyAction::Keep,
    }
}
#[test]
fn only_the_four_local_image_queries_are_read_only() {
    let queries = [
        "openapi_image_generation_info",
        "openapi_get_image_task",
        "openapi_list_images",
        "openapi_search_images",
    ];
    for name in queries {
        assert!(is_query(name));
    }
    for name in [
        GENERATE,
        EDIT,
        "openapi_image_generation_info_extra",
        "new_tool",
        "AskUserQuestion",
    ] {
        assert!(!is_query(name));
    }
    for tool in definitions(&custom()) {
        let name = tool["name"].as_str().unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], queries.contains(&name));
    }
}

#[test]
fn draft_checks_do_not_publish_or_request() {
    let (tmp, store, scope) = setup();
    assert!(!store.image_config().unwrap().config.enabled);
    assert!(list(&store, scope).unwrap().is_empty());
    assert!(!tmp.path().join("project/.LLSOAI").exists());
    for mut config in [
        Config {
            supports_png: false,
            ..custom()
        },
        Config {
            auth_mode: Auth::Bearer,
            ..custom()
        },
        Config {
            base_url: "https://example.org/v1?token=bad".into(),
            ..custom()
        },
        Config {
            base_url: "http://example.org".into(),
            ..custom()
        },
    ] {
        config.enabled = true;
        assert!(store.edit_images(edit(config), None).is_err());
    }
    let mut check = edit(Config {
        auth_mode: Auth::Bearer,
        ..custom()
    });
    check.key_action = KeyAction::Replace;
    assert!(store.edit_images(check, None).is_ok());
    assert!(store.image_config().unwrap().revision.is_nil());
    let saved = store.edit_images(edit(custom()), Some(None)).unwrap();
    assert!(store.edit_images(edit(custom()), Some(None)).is_err());
    assert!(
        !serde_json::to_string(&saved)
            .unwrap()
            .contains("credential")
    );
    let binding = Binding::current(&store, scope.project_id, scope.chat_area).unwrap();
    let info = call(&store, &binding, "openapi_image_generation_info", json!({})).unwrap();
    assert_eq!(info["formats"], json!(["png"]));
    assert!(!info.to_string().contains("example.org"));
    drop(store);
    let reloaded = Store::open(&tmp.path().join("profile")).unwrap();
    assert_eq!(reloaded.image_config().unwrap().revision, saved.revision);
}
/// Exercise a real edit POST, durable task ownership, result notifications and replay protection.
#[test]
fn edit_once_then_search_and_reopen() {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
    };
    let (tmp, store, scope) = setup();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/gateway/v1", listener.local_addr().unwrap());
    let id = Uuid::new_v4();
    let rows = store
        .write_provider(
            crate::storage::ProviderEdit {
                id,
                name: "Image example".into(),
                protocol: crate::storage::Protocol::V1Response,
                base_url: Some(base),
                models: vec!["image-only".into()],
                enabled: Some(true),
                revision: None,
            },
            true,
            None,
        )
        .unwrap();
    let mut change = edit(Config {
        enabled: true,
        source: Source::Provider,
        provider_id: Some(id),
        model_id: "image-only".into(),
        supports_svg: true,
        ..Default::default()
    });
    change.catalog_revision = Some(rows[0].revision);
    store.edit_images(change, Some(None)).unwrap();
    let binding = Binding::current(&store, scope.project_id, scope.chat_area).unwrap();
    let events = subscribe(&store);
    let mut raw = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut raw, 1, 1);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[42]).unwrap();
        w.finish().unwrap();
    }
    fs::write(tmp.path().join("project/source.png"), &raw).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut r = BufReader::new(&stream);
        let mut line = String::new();
        r.read_line(&mut line).unwrap();
        assert_eq!(line, "POST /gateway/v1/images/edits HTTP/1.1\r\n");
        let mut size = 0;
        loop {
            line.clear();
            assert_ne!(r.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let lower = line.to_ascii_lowercase();
            assert!(!lower.starts_with("authorization:") && !lower.starts_with("x-api-key:"));
            if let Some(len) = lower.strip_prefix("content-length: ") {
                size = len.trim().parse().unwrap();
            }
        }
        let mut data = vec![0; size];
        r.read_exact(&mut data).unwrap();
        let body: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(body["model"], "image-only");
        assert_eq!(body["output_format"], "svg");
        assert_eq!(body["images"][0]["image_url"], media::inline("png", &raw));
        assert_eq!(body["n"], 1);
        assert!(body.get("frame_count").is_none());
        let bytes = STANDARD.encode(b"<svg><circle r='3'/></svg>");
        let reply = json!({"data":[{"b64_json":bytes}]}).to_string();
        write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",reply.len(),reply).unwrap();
        listener
    });
    let args =
        json!({"image":"source.png","size":"512x512","prompt":"Round Shape","output_format":"svg"});
    let receipt = call(&store, &binding, EDIT, args.clone()).unwrap();
    let task_id: Uuid = serde_json::from_value(receipt["taskId"].clone()).unwrap();
    let completion = events.recv_timeout(Duration::from_secs(8)).unwrap();
    let (target, done) = completion.identity();
    assert!(completion.prompt.contains("image/svg+xml"));
    assert!(
        !completion.prompt.contains("source.png") && !completion.prompt.contains("Round Shape")
    );
    assert!(target == scope && done == task_id);
    let listener = server.join().unwrap();
    assert!(
        submit(
            &store,
            &binding,
            task_id,
            serde_json::from_value(args).unwrap()
        )
        .is_err()
    );
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(
        call(&store, &binding, "openapi_list_images", json!({})).unwrap()["total"],
        1
    );
    assert_eq!(
        call(
            &store,
            &binding,
            "openapi_search_images",
            json!({"query":"rouND"})
        )
        .unwrap()["total"],
        1
    );
    let got = call(
        &store,
        &binding,
        "openapi_get_image_task",
        json!({"taskId":task_id}),
    )
    .unwrap();
    assert_eq!(got["status"], "succeeded");
    assert!(!got.to_string().contains("base64"));
    let file = serde_json::from_value(got["images"][0]["id"].clone()).unwrap();
    let other = Scope::current(&store, scope.project_id, Area::Parallel).unwrap();
    assert!(preview(&store, other, task_id, file).is_err());
    drop(store);
    let reopened = Store::open(&tmp.path().join("profile")).unwrap();
    assert_eq!(
        preview(&reopened, scope, task_id, file).unwrap()["source"],
        "<svg><circle r='3'/></svg>"
    );
    let path = tmp
        .path()
        .join("project")
        .join(got["images"][0]["relativePath"].as_str().unwrap());
    fs::write(path, b"<svg/>").unwrap();
    assert!(preview(&reopened, scope, task_id, file).is_err());
}

#[test]
fn format_capabilities_are_enforced_before_billing() {
    let (_tmp, store, scope) = setup();
    let mut config = custom();
    let mut input: Input =
        serde_json::from_value(json!({"size":"1024x1024","prompt":"test"})).unwrap();
    assert!(
        payload(&store, scope, &config, &mut input)
            .unwrap()
            .get("output_format")
            .is_none()
    );
    input.output_format = Some("gif".into());
    assert!(payload(&store, scope, &config, &mut input).is_err());
    config.supports_gif = true;
    let body = payload(&store, scope, &config, &mut input).unwrap();
    assert_eq!(body["frame_count"], 9);
    assert_eq!(body["frame_duration_ms"], 200);
    input.size = "1023x1024".into();
    assert!(payload(&store, scope, &config, &mut input).is_err());
    input.size = "512x512".into();
    input.output_format = Some("jpg".into());
    config.supports_jpg = true;
    assert!(payload(&store, scope, &config, &mut input).is_err());
    input.frame_count = None;
    input.frame_duration_ms = None;
    assert_eq!(
        payload(&store, scope, &config, &mut input).unwrap()["output_format"],
        "jpeg"
    );
    assert_eq!(
        media::verify(br#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0"/></svg>"#)
            .unwrap(),
        "svg"
    );
    for bad in [
        "<svg onload='x'/>",
        "<svg><script/></svg>",
        "<svg><use href='https://example.org'/></svg>",
        "<svg>",
        "<html/>",
    ] {
        assert!(media::verify(bad.as_bytes()).is_err());
    }
}
#[test]
fn edit_paths_are_checked_and_not_returned_as_image_bytes() {
    let (tmp, store, scope) = setup();
    let input = |image: Value| {
        serde_json::from_value::<Input>(json!({"size":"512x512","prompt":"test","image":image}))
            .unwrap()
    };
    for path in [
        "../outside.png",
        "https://example.org/image.png",
        "data:image/png;base64,AA==",
        "missing.png",
    ] {
        assert!(payload(&store, scope, &custom(), &mut input(json!(path))).is_err());
    }
    let mut raw = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut raw, 1, 1);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&[36]).unwrap();
        w.finish().unwrap();
    }
    let file = tmp.path().join("project/sample.png");
    fs::write(&file, &raw).unwrap();
    let body = payload(
        &store,
        scope,
        &custom(),
        &mut input(json!(["sample.png", file.canonicalize().unwrap()])),
    )
    .unwrap();
    assert_eq!(body["images"].as_array().unwrap().len(), 2);
    assert_eq!(body["n"], 1);
    assert!(!body.to_string().contains("sample.png"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(file, tmp.path().join("project/link.png")).unwrap();
        assert!(payload(&store, scope, &custom(), &mut input(json!("link.png"))).is_err());
    }
}
