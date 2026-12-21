use super::*;

mod wait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
fn keys() -> Keys {
    Keys {
        access: "exampleUser".into(),
        secret: "exampleValue".into(),
        token: String::new(),
        expires: None,
    }
}
fn config(kind: Kind) -> Config {
    let compatible = kind == Kind::S3Compatible;
    Config {
        name: "testing".into(),
        kind,
        bucket: if kind == Kind::TencentCos {
            "example-bucket-12345"
        } else {
            "example-bucket"
        }
        .into(),
        region: match kind {
            Kind::TencentCos => "ap-guangzhou",
            Kind::AliyunOss => "oss-cn-hangzhou",
            _ => "us-east-1",
        }
        .into(),
        endpoint: if compatible {
            "https://objects.example.com"
        } else {
            ""
        }
        .into(),
        path_style: compatible,
        ttl: 60,
        prefix: "test/".into(),
        on_failure: Failure::Inline,
    }
}
const KINDS: [Kind; 4] = [
    Kind::AwsS3,
    Kind::S3Compatible,
    Kind::TencentCos,
    Kind::AliyunOss,
];
#[test]
fn signed_get_matches_sdk_vectors() {
    // Fixed 2024-01-02 03:04:05 UTC. Smithy SignatureV4, COS.getAuthorization, ali-oss signUtils.
    for (kind, sig) in KINDS.into_iter().zip([
        "dab71aa833deb01e65d77d81357cd2a48d95056190ed46e701acf737526f2d01",
        "2833f04ba4fbe056be38056700b26a13b931a506548f8effdf0b01d726152d0b",
        "78ee7abbd2bdf65b5be720f49a406d289b77a457",
        "a55181c25dbbacdce61de9f2ed34faf5f7cd7fc399e1f17079b59e504615cf24",
    ]) {
        let c = config(kind);
        c.validate().unwrap();
        let mut url = c.url("test/a.png").unwrap();
        c.sign(
            &keys(),
            "GET",
            &mut url,
            &mut sign::Headers::new(),
            1704164645,
            "",
        )
        .unwrap();
        assert_eq!(
            url.query_pairs()
                .find(|(k, _)| k.to_lowercase().ends_with("-signature"))
                .unwrap()
                .1,
            sig
        );
    }
}
#[test]
fn validate_destination_and_expiry() {
    let mut c = config(Kind::S3Compatible);
    for s in [
        "http://example.com",
        "https://127.0.0.1",
        "https://user@example.com",
        "https://example.com/path",
        "https://example.com?q=x",
        "https://test.internal",
        "https://example.com#foo",
        "https://[::1]",
    ] {
        c.endpoint = s.into();
        assert!(c.validate().is_err());
    }
    c.endpoint = "https://example.com".into();
    c.prefix = "a/../b/".into();
    assert!(c.validate().is_err());
    let mut k = keys();
    k.token = "session".into();
    assert!(k.check().is_err());
    k.expires = Some(now() - 1);
    assert!(k.check().is_err());
}

// Real HTTP framing with an isolated in-memory bucket. No production endpoint override exists.
async fn fixture(public: bool, puts: Arc<AtomicUsize>) -> std::net::SocketAddr {
    counted_fixture(public, puts, Arc::default()).await
}
async fn counted_fixture(
    public: bool,
    puts: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
) -> std::net::SocketAddr {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(async move {
        let mut data = HashMap::<String, (Vec<u8>, String)>::new();
        loop {
            let (mut socket, _) = server.accept().await.unwrap();
            requests.fetch_add(1, Ordering::SeqCst);
            let mut bytes = Vec::new();
            let mut buf = [0; 4096];
            while !bytes.windows(4).any(|b| b == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend(&buf[..n]);
            }
            let cut = bytes.windows(4).position(|b| b == b"\r\n\r\n").unwrap() + 4;
            let raw = std::str::from_utf8(&bytes[..cut]).unwrap().to_string();
            let mut lines = raw.lines();
            let mut line = lines.next().unwrap().split_whitespace();
            let verb = line.next().unwrap();
            let path = line.next().unwrap();
            let key = path.split('?').next().unwrap();
            let headers = lines
                .filter_map(|l| l.split_once(": "))
                .collect::<HashMap<_, _>>();
            let len = headers
                .get("content-length")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            while bytes.len() < cut + len {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0);
                bytes.extend(&buf[..n]);
            }
            let mut meta = String::new();
            let mut size = 0;
            let mut body = Vec::new();
            let code = match verb {
                "PUT" => {
                    assert!(headers.contains_key("authorization"));
                    let s3 = headers.contains_key("if-none-match");
                    assert!(s3 || headers.keys().any(|k| k.ends_with("forbid-overwrite")));
                    if data.contains_key(key) {
                        let reason = if s3 {
                            "PreconditionFailed"
                        } else {
                            "FileAlreadyExists"
                        };
                        body = format!("<Error><Code>{reason}</Code></Error>").into_bytes();
                        size = body.len();
                        if s3 { 412 } else { 409 }
                    } else {
                        if !key.contains("_probe/") {
                            puts.fetch_add(1, Ordering::SeqCst);
                        }
                        let h = headers
                            .iter()
                            .filter(|(k, _)| k.contains("-meta-") || **k == "content-type")
                            .map(|(k, v)| format!("{k}: {v}\r\n"))
                            .collect();
                        data.insert(key.to_owned(), (bytes[cut..].to_vec(), h));
                        200
                    }
                }
                "HEAD" => {
                    assert!(headers.contains_key("authorization"));
                    if let Some((object, h)) = data.get(key) {
                        size = object.len();
                        meta = h.clone();
                        200
                    } else {
                        404
                    }
                }
                "GET" => {
                    assert!(!headers.contains_key("authorization"));
                    if public || path.to_lowercase().contains("-signature=") {
                        body = data[key].0.clone();
                        size = body.len();
                        200
                    } else {
                        403
                    }
                }
                _ => panic!(),
            };
            socket.write_all(format!("HTTP/1.1 {code} reply\r\nConnection: close\r\n{meta}Content-Length: {size}\r\n\r\n").as_bytes()).await.unwrap();
            socket.write_all(&body).await.unwrap();
        }
    });
    addr
}
fn message() -> Value {
    let part = json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":STANDARD.encode(objects::sample(19).unwrap().bytes)}});
    json!({"messages":[{"role":"user","content":[part,{"type":"text","text":"image"},{"type":"tool_result","content":[part]}]}],"tools":[{"input_schema":part}]})
}
fn draft(kind: Kind) -> Draft {
    Draft {
        id: None,
        config: config(kind),
        keep: false,
        keys: Some(keys()),
    }
}
#[tokio::test]
async fn probe_proof_vault_global_reuse_and_revoke() {
    for kind in KINDS {
        for public in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("data");
            let dir = tmp.path().join("project");
            std::fs::create_dir(&dir).unwrap();
            let store = Store::open(&root).unwrap();
            let project = store.register(&dir).unwrap().project_id;
            let provider = Uuid::new_v4();
            let puts = Arc::new(AtomicUsize::new(0));
            let addr = fixture(public, puts.clone()).await;
            objects::SERVER
                .scope(addr, async {
                    let v = store
                        .cloud_settings(Command {
                            revision: Some(Uuid::nil()),
                            action: Action::Test {
                                id: Uuid::new_v4(),
                                draft: draft(kind),
                            },
                        })
                        .await
                        .unwrap();
                    assert_eq!(
                        v.access,
                        Some(if public {
                            Access::Public
                        } else {
                            Access::Signed
                        })
                    );
                    assert!(!root.join("models/cloud.json").exists());
                    assert!(v.profiles.is_empty());
                    let mut changed = draft(kind);
                    changed.keys.as_mut().unwrap().secret.push('x');
                    assert!(
                        store
                            .cloud_commit(Command {
                                revision: Some(v.revision),
                                action: Action::Save {
                                    draft: changed,
                                    proof: v.proof
                                }
                            })
                            .is_err()
                    );
                    let v = store
                        .cloud_commit(Command {
                            revision: Some(v.revision),
                            action: Action::Save {
                                draft: draft(kind),
                                proof: v.proof,
                            },
                        })
                        .unwrap();
                    let id = v.profiles[0].id;
                    assert!(store.cloud_admit(project, provider).unwrap().is_none());
                    let v = store
                        .cloud_commit(Command {
                            revision: Some(v.revision),
                            action: Action::Enable { id: Some(id) },
                        })
                        .unwrap();
                    let file = std::fs::read_to_string(root.join("models/cloud.json")).unwrap();
                    let mut visible = serde_json::to_string(&v).unwrap();
                    visible.push_str(&file);
                    store
                        .backup_config(&tmp.path().join("out.zcbackup"))
                        .unwrap();
                    visible.push_str(
                        &std::fs::read_to_string(tmp.path().join("out.zcbackup")).unwrap(),
                    );
                    for marker in ["exampleValue", "exampleUser", "-Signature=", "-signature="] {
                        assert!(!visible.contains(marker));
                    }
                    let a = store.cloud_admit(project, provider).unwrap().unwrap();
                    let mut one = message();
                    let mut two = message();
                    let (r1, r2) = tokio::join!(a.rewrite(&mut one), a.rewrite(&mut two));
                    let Transfer::Linked(guard) = r1.unwrap() else {
                        panic!("not linked")
                    };
                    assert!(matches!(r2, Ok(Transfer::Linked(_))));
                    assert_eq!(one, two);
                    assert_eq!(puts.load(Ordering::SeqCst), 1);
                    let content = &one["messages"][0]["content"];
                    let url = content[0]["source"]["url"].as_str().unwrap();
                    assert_eq!(url.contains('?'), !public);
                    assert_eq!(content[0], content[2]["content"][0]);
                    assert_eq!(one["tools"], message()["tools"]);
                    assert!(!guard.safe(format!("data: {}\n", json!({"text":url})).as_bytes()));
                    assert!(guard.safe(b"data: {\"text\":\"ok\"}\n"));
                    let (start, end) = url.split_at(13);
                    let chunks = format!(
                        "data: {}\n\ndata: {}\n\n",
                        json!({"delta":{"text":start,"type":"text_delta"},"index":0}),
                        json!({"delta":{"text":end,"type":"text_delta"},"index":0})
                    );
                    assert!(!guard.safe(chunks.as_bytes()));
                    // Cold cache: verify remote metadata without a second create.
                    store.cloud.links.lock().unwrap().clear();
                    assert!(matches!(
                        a.rewrite(&mut message()).await,
                        Ok(Transfer::Linked(_))
                    ));
                    assert_eq!(puts.load(Ordering::SeqCst), 1);
                    let other = tmp.path().join("other");
                    std::fs::create_dir(&other).unwrap();
                    let b = store
                        .cloud_admit(store.register(&other).unwrap().project_id, provider)
                        .unwrap()
                        .unwrap();
                    let mut other = message();
                    assert!(matches!(
                        b.rewrite(&mut other).await,
                        Ok(Transfer::Linked(_))
                    ));
                    assert_ne!(other["messages"][0]["content"][0]["source"]["url"], url);
                    assert_eq!(puts.load(Ordering::SeqCst), 2);
                    let mut malformed = message();
                    malformed["messages"][0]["content"][2]["content"][0]["source"]["data"] =
                        json!("bad");
                    assert!(a.rewrite(&mut malformed).await.is_err());
                    let second = Store::cloud_commit(
                        &store,
                        Command {
                            revision: Some(v.revision),
                            action: Action::Inline {
                                id: provider,
                                enabled: true,
                            },
                        },
                    )
                    .unwrap();
                    assert!(a.rewrite(&mut message()).await.is_err());
                    assert!(store.cloud_admit(project, provider).unwrap().is_none());
                    assert!(
                        store
                            .cloud_commit(Command {
                                revision: Some(v.revision),
                                action: Action::Enable { id: None }
                            })
                            .is_err()
                    );
                    let old = store
                        .cloud_read()
                        .unwrap()
                        .profile(id)
                        .unwrap()
                        .binding()
                        .unwrap()
                        .unwrap();
                    store
                        .cloud_commit(Command {
                            revision: Some(second.revision),
                            action: Action::Remove { id },
                        })
                        .unwrap();
                    assert!(store.vault_read(old).is_err());
                })
                .await;
        }
    }
}

#[tokio::test]
async fn failed_batch_never_partially_rewrites() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let dir = tmp.path().join("project");
    std::fs::create_dir(&dir).unwrap();
    let store = Store::open(&root).unwrap();
    let project = store.register(&dir).unwrap().project_id;
    let id = Uuid::new_v4();
    let provider = Uuid::new_v4();
    let mut c = store.cloud_read().unwrap();
    c.active = Some(id);
    c.profiles.push(Profile {
        id,
        config: config(Kind::AwsS3),
        credential: Some(Uuid::new_v4()),
        vault: None,
        access: Some(Access::Signed),
        revoked: false,
        expires: None,
    });
    for policy in [Failure::Inline, Failure::Stop] {
        c.profiles[0].config.on_failure = policy;
        store.cloud_publish(&mut c).unwrap();
        let a = store.cloud_admit(project, provider).unwrap().unwrap();
        let mut body = message();
        let result = a.rewrite(&mut body).await;
        // Legacy references cannot silently change delivery channel.
        assert!(matches!(result, Err(KEYS)));
        assert!(c.view().profiles[0].needs_key && !c.view().profiles[0].has_keys);
        assert_eq!(body, message());
    }
}
#[test]
fn public_endpoints_only() {
    for addr in [
        "0.0.0.0",
        "127.0.0.1",
        "10.0.0.8",
        "169.254.169.254",
        "100.100.100.200",
        "::1",
        "::ffff:127.0.0.1",
        "fe80::1",
        "fd00::1",
        "2002:7f00:1::1",
    ] {
        assert!(!crate::public_https::public(addr.parse().unwrap()));
    }
    assert!(crate::public_https::public("1.1.1.1".parse().unwrap()));
}
