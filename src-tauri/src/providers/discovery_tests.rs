//! Exercise the desktop /models transport against isolated loopback fixtures only.
use super::*;
use crate::storage::ProviderEdit;
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

#[tokio::test]
async fn three_protocols_fetch_only_ids_and_keep_gateway_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(tmp.path()).unwrap();
    for (protocol, suffix, pages) in [
        (
            Protocol::Anthropic,
            "/messages",
            vec![
                r#"{"data":[{"id":"beta"}],"has_more":true,"last_id":"beta"}"#,
                r#"{"data":[{"id":"alpha"}],"has_more":false}"#,
            ],
        ),
        (
            Protocol::OpenaiCompatible,
            "/chat/completions/",
            vec![
                r#"{"data":[{"id":"beta","display_name":"not an ID"},{"id":"alpha"},{"id":"beta"}]}"#,
            ],
        ),
        (
            Protocol::V1Response,
            "/responses",
            vec![r#"{"models":[{"name":"alpha"},"beta"]}"#],
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!(
            "http://{}/gateway/v1{suffix}",
            listener.local_addr().unwrap()
        );
        let server = thread::spawn(move || {
            for (index, body) in pages.into_iter().enumerate() {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut lines = BufReader::new(socket.try_clone().unwrap()).lines();
                let path = if index == 0 {
                    "/gateway/v1/models"
                } else {
                    "/gateway/v1/models?after_id=beta"
                };
                assert!(
                    lines
                        .next()
                        .unwrap()
                        .unwrap()
                        .starts_with(&format!("GET {path} HTTP/"))
                );
                let mut version = false;
                for line in lines {
                    let line = line.unwrap().to_ascii_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    version |= line.starts_with("anthropic-version:");
                    assert!(!line.starts_with("authorization:") && !line.starts_with("x-api-key:"));
                }
                assert_eq!(version, protocol == Protocol::Anthropic);
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        let (_tx, rx) = watch::channel(false);
        let source = ModelSource {
            protocol,
            base_url,
            saved: None,
        };
        let ids = fetch_models(&store, source, None, rx).await.unwrap();
        assert_eq!(ids, ["alpha", "beta"]);
        server.join().unwrap();
        assert!(store.provider_rows().unwrap().is_empty());
    }
}

#[test]
fn invalid_or_oversized_lists_are_not_successes() {
    for body in [
        "{}",
        "invalid",
        r#"{"models":[{}]}"#,
        r#"{"data":["a\nb"]}"#,
        r#"{"data":[],"has_more":true}"#,
        r#"{"error":"private response","data":[]}"#,
    ] {
        assert!(parse_page(body.as_bytes(), &mut BTreeSet::new()).is_err());
    }
    let mut ids = BTreeSet::new();
    assert_eq!(parse_page(b"[]", &mut ids), Ok(None));
    assert!(ids.is_empty());
    parse_page(
        br#"[" alpha ",{"id":"alpha"},{"name":"beta"},null]"#,
        &mut ids,
    )
    .unwrap();
    assert_eq!(ids.into_iter().collect::<Vec<_>>(), ["alpha", "beta"]);
    let large = (0..4097).map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_page(&serde_json::to_vec(&large).unwrap(), &mut BTreeSet::new()),
        Err(Failure::TooLarge)
    );
}

#[tokio::test]
async fn source_binding_does_not_require_a_model_or_contact_a_changed_destination() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let protocol = Protocol::OpenaiCompatible;
    let url = "https://fixture.invalid/v1";
    let id = Uuid::new_v4();
    let rows = store
        .write_provider(
            ProviderEdit {
                id,
                protocol,
                name: "Sample".into(),
                base_url: Some(url.into()),
                enabled: Some(true),
                revision: None,
                models: vec![],
            },
            true,
            None,
        )
        .unwrap();
    let revision = rows[0].revision;
    assert!(store.model_source(id, revision, protocol, url).is_ok());
    assert!(
        store
            .model_source(id, Uuid::new_v4(), protocol, url)
            .is_err()
    );
    assert!(
        store
            .model_source(id, revision, Protocol::Anthropic, url)
            .is_err()
    );
    assert!(
        store
            .model_source(id, revision, protocol, "https://other.invalid/v1")
            .is_err()
    );
    for (base, expected) in [
        ("https://fixture.invalid/", "/models"),
        ("https://fixture.invalid/v1/", "/v1/models"),
        ("https://fixture.invalid/v1/models", "/v1/models"),
    ] {
        let source = ModelSource {
            protocol,
            base_url: base.into(),
            saved: None,
        };
        assert_eq!(
            list_url(&source.target(&store, None).unwrap())
                .unwrap()
                .path(),
            expected
        );
    }
    let source = ModelSource {
        protocol,
        base_url: url.into(),
        saved: Some(SavedSource {
            provider_id: id,
            revision,
        }),
    };
    assert!(matches!(
        source.target(&store, None),
        Err(Failure::Credential)
    ));
    let (_tx, rx) = watch::channel(true);
    assert_eq!(
        fetch_models(&store, source, None, rx).await,
        Err(Failure::Cancelled)
    );
}
