//! Exercise the admitted CLI path, including the real image scanner, rather
//! than timing an isolated unlock helper. All object traffic is loopback-only.
use super::*;
use crate::{
    providers::{BoundRequest, Failure as ModelFailure, ModelRole, RequestSignal},
    storage::{Area, AreaPreferences, Protocol, ProviderEdit},
};
use std::sync::atomic::Ordering::SeqCst;
use tokio::time::timeout;

impl Store {
    pub(crate) fn seed_cloud(&self) -> Uuid {
        let draft = draft(Kind::AwsS3);
        let token = Uuid::new_v4();
        *self.cloud.writer.lock().unwrap() = Some(Proof {
            token,
            stamp: draft.stamp(&self.cloud_read().unwrap()).unwrap(),
            until: Instant::now() + Duration::from_secs(60),
            access: Access::Signed,
        });
        let view = self
            .cloud_commit(Command {
                revision: Some(Uuid::nil()),
                action: Action::Save {
                    draft,
                    proof: Some(token),
                },
            })
            .unwrap();
        let id = view.profiles[0].id;
        self.cloud_commit(Command {
            revision: Some(view.revision),
            action: Action::Enable { id: Some(id) },
        })
        .unwrap();
        id
    }
    pub(crate) fn image_turn(&self, project: Uuid) -> (BoundRequest, Value) {
        let mut body = message();
        body.as_object_mut().unwrap().remove("tools");
        body["messages"][0]["content"]
            .as_array_mut()
            .unwrap()
            .truncate(2);
        body["max_tokens"] = json!(16);
        body["stream"] = json!(true);
        let provider = Uuid::new_v4();
        self.write_provider(
            ProviderEdit {
                id: provider,
                name: "Synthetic".into(),
                protocol: Protocol::Anthropic,
                models: vec!["fixture".into()],
                enabled: Some(true),
                base_url: Some("http://127.0.0.1:1/v1".into()),
                revision: None,
            },
            true,
            None,
        )
        .unwrap();
        self.set_area_preferences(
            project,
            Area::Main,
            AreaPreferences {
                normal_model_id: Some(self.catalog().unwrap().models[0].id),
                ..Default::default()
            },
        )
        .unwrap();
        let request = BoundRequest::prepare_blocks(
            self,
            (project, Area::Main),
            ModelRole::Normal,
            "image",
            body["messages"][0]["content"].as_array().unwrap().clone(),
        )
        .unwrap();
        assert!(request.accepts_cli(&body, None));
        (request, body)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Cold,
    Opening,
    Ready,
    Writing,
    Denied,
    Exit,
    Cancel,
}

async fn relay(case: Case) {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&tmp.path().join("data")).unwrap();
    let dir = tmp.path().join("project");
    std::fs::create_dir(&dir).unwrap();
    let project = store.register(&dir).unwrap().project_id;
    let gate = store.pause_unlock(|s| {
        s.seed_cloud();
    });
    let (request, body) = store.image_turn(project);
    let puts = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let addr = counted_fixture(false, puts.clone(), requests.clone()).await;
    let deadline = Duration::from_secs(1);
    gate.denied.store(case == Case::Denied, SeqCst);
    if matches!(case, Case::Ready | Case::Writing) {
        gate.release();
        assert_eq!(store.unlock_vault(false), "ready");
    }
    let writer = (case == Case::Writing).then(|| store.pause_ready_write());
    let opening = (case == Case::Opening).then(|| {
        let s = store.clone();
        std::thread::spawn(move || s.unlock_vault(false))
    });
    if opening.is_some() {
        timeout(deadline, gate.entered.notified()).await.unwrap();
    }
    let sends = AtomicUsize::new(0);
    let run = || {
        objects::SERVER.scope(addr, async {
            request
                .relay_checked(
                    body.clone(),
                    &mut tokio::io::sink(),
                    &mut Default::default(),
                    || panic!("unlock failure must not change channels"),
                    |signal| {
                        if matches!(signal, RequestSignal::Prepared(_)) {
                            return Ok(());
                        }
                        if matches!(signal, RequestSignal::Sending) {
                            sends.fetch_add(1, SeqCst);
                        }
                        // Stop at the exact provider send boundary, before any model I/O.
                        Err(ModelFailure::Cancelled)
                    },
                )
                .await
        })
    };
    let started = Instant::now();
    let success = matches!(
        case,
        Case::Cold | Case::Opening | Case::Ready | Case::Writing
    );
    let mut pending = std::array::from_fn::<_, 4, _>(|_| Box::pin(run()));
    for attempt in &mut pending {
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(
                attempt.as_mut().poll(cx).is_pending()
            ))
            .await,
            "relay stalled until the backend returned"
        );
    }
    if opening.is_none() {
        timeout(deadline, gate.entered.notified()).await.unwrap();
    }
    let peer = store.clone();
    let policy = tokio::spawn(async move {
        peer.request_settings(project, Area::Parallel, |p, _| p.policy())
            .unwrap()
    });
    timeout(deadline, policy).await.unwrap().unwrap();
    let elapsed = started.elapsed();
    eprintln!(
        "z30_vault case={case:?} peer_ms={} waiters={} expired={}",
        elapsed.as_millis(),
        pending.len(),
        gate.expired.load(SeqCst)
    );
    if let Some((release, worker)) = writer {
        let _ = release.send(());
        assert!(worker.join().unwrap());
    }
    assert!(!gate.expired.load(SeqCst));
    assert_eq!(sends.load(SeqCst), 0);
    if case == Case::Exit {
        store.close_vault();
    } else if case != Case::Cancel {
        gate.release();
    }
    if case == Case::Cancel {
        drop(pending);
    } else {
        // Each waiter can own the object-flight or I/O permit needed by its
        // peers. Keep polling all four, including the semaphore's next owner.
        let [a, b, c, d] = pending;
        let (a, b, c, d) = timeout(deadline, async { tokio::join!(a, b, c, d) })
            .await
            .unwrap();
        for result in [a, b, c, d] {
            let expected = if success {
                ModelFailure::Cancelled
            } else {
                ModelFailure::Configuration
            };
            assert!(matches!(result,Err(e) if e==expected));
        }
    }
    if case == Case::Denied {
        gate.denied.store(false, SeqCst);
        assert_eq!(store.unlock_vault(false), "locked");
    }
    gate.release();
    timeout(deadline, gate.returned.notified()).await.unwrap();
    if let Some(owner) = opening {
        assert_eq!(owner.join().unwrap(), "ready");
    }
    let status = store.unlock_vault(false);
    assert_eq!(
        status,
        if success || case == Case::Cancel {
            "ready"
        } else {
            "locked"
        }
    );
    assert_eq!(gate.reads.load(SeqCst), 1);
    // A successful batch has one HEAD, one PUT and a verification HEAD.
    assert_eq!(requests.load(SeqCst), if success { 3 } else { 0 });
    assert_eq!(puts.load(SeqCst), usize::from(success));
    assert_eq!(sends.load(SeqCst), if success { 4 } else { 0 });
    if case == Case::Denied {
        assert_eq!(store.unlock_vault(true), "ready");
        assert_eq!(gate.reads.load(SeqCst), 2);
        assert_eq!(sends.load(SeqCst), 0);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_cold_relay() {
    relay(Case::Cold).await
}
#[tokio::test(flavor = "current_thread")]
async fn z30_vault_opening_relay() {
    relay(Case::Opening).await
}
#[tokio::test(flavor = "current_thread")]
async fn z30_vault_ready_relay() {
    relay(Case::Ready).await
}
#[tokio::test(flavor = "current_thread")]
async fn z30_vault_busy_writer_relay() {
    relay(Case::Writing).await
}
#[tokio::test(flavor = "current_thread")]
async fn z30_vault_denied_relay() {
    relay(Case::Denied).await
}
#[tokio::test(flavor = "current_thread")]
async fn z30_vault_exit_relay() {
    relay(Case::Exit).await
}
#[tokio::test(flavor = "current_thread")]
async fn z30_vault_cancel_relay() {
    relay(Case::Cancel).await
}

// TCP accept may win before the client has sent its headers. Drive the
// client until the server actually observes HEAD, including on one thread.
async fn accept_lookup(server: &TcpListener) -> tokio::net::TcpStream {
    let (mut socket, _) = server.accept().await.unwrap();
    let mut verb = [0; 5];
    socket.read_exact(&mut verb).await.unwrap();
    assert!(&verb == b"HEAD ");
    socket
}

async fn close_during_lookup(late_reply: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let dir = tmp.path().join("project");
    std::fs::create_dir(&dir).unwrap();
    let project = store.register(&dir).unwrap().project_id;
    store.seed_cloud();
    let admission = store.cloud_admit(project, Uuid::new_v4()).unwrap().unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = server.local_addr().unwrap();
    let mut body = message();
    let mut rewrite = Box::pin(objects::SERVER.scope(addr, admission.rewrite(&mut body)));
    timeout(Duration::from_secs(1), async {
        let mut socket = tokio::select! {
            _ = &mut rewrite => panic!("missing object lookup"),
            socket = accept_lookup(&server) => socket,
        };
        store.close_vault();
        if late_reply {
            socket
                .write_all(b"HTTP/1.1 404 Missing\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
        }
        tokio::select! {
            result = timeout(Duration::from_millis(750), &mut rewrite) => assert!(matches!(result,Ok(Err(KEYS)))),
            _ = server.accept() => panic!("object request after vault close"),
        }
    })
    .await
    .unwrap();
    drop(rewrite);
    assert!(body == message());
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_exit_during_object_lookup_does_not_upload_or_fall_back() {
    close_during_lookup(true).await
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_exit_interrupts_stalled_object_lookup() {
    close_during_lookup(false).await
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_saved_cloud_enable_waits_off_loop() {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&tmp.path().join("data")).unwrap();
    let gate = store.pause_unlock(|s| {
        s.seed_cloud();
    });
    gate.denied.store(true, SeqCst);
    let c = store.cloud_read().unwrap();
    let mut enable = Box::pin(store.cloud_settings(Command {
        revision: Some(c.revision),
        action: Action::Enable { id: c.active },
    }));
    tokio::select! { biased;
        _ = &mut enable => panic!("enable blocked event loop"),
        _ = gate.entered.notified() => gate.release(),
    }
    assert!(matches!(enable.await, Err(KEYS)));
    assert!(!gate.expired.load(SeqCst));
    assert_eq!(store.cloud_read().unwrap().revision, c.revision);
    assert_eq!(gate.reads.load(SeqCst), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_cancel_saved_cloud_probe_during_opening() {
    cancel_probe(false).await
}

#[tokio::test(flavor = "current_thread")]
async fn z30_vault_cancel_saved_cloud_probe_during_writer() {
    cancel_probe(true).await
}

async fn cancel_probe(writing: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let mut store = Store::open(&tmp.path().join("data")).unwrap();
    let gate = store.pause_unlock(|s| {
        s.seed_cloud();
    });
    let writer = writing.then(|| {
        gate.release();
        assert_eq!(store.unlock_vault(false), "ready");
        store.pause_ready_write()
    });
    gate.denied.store(true, SeqCst);
    let c = store.cloud_read().unwrap();
    let id = Uuid::new_v4();
    let probe = Command {
        revision: Some(c.revision),
        action: Action::Test {
            id,
            draft: Draft {
                id: c.active,
                config: c.profiles[0].config.clone(),
                keep: true,
                keys: None,
            },
        },
    };
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut probe =
        Box::pin(objects::SERVER.scope(server.local_addr().unwrap(), store.cloud_settings(probe)));
    let start = Instant::now();
    let cancelled = tokio::select! { biased;
        _ = &mut probe => false,
        _ = gate.entered.notified() => {
            store.cloud_settings(Command{revision:None,action: Action::Cancel{id}}).await.unwrap();
            matches!(probe.await, Err("CANCELLED"))
        }
    };
    eprintln!("z30_vault probe_cancel_ms={}", start.elapsed().as_millis());
    gate.release();
    if let Some((release, worker)) = writer {
        let _ = release.send(());
        assert!(worker.join().unwrap());
    } else {
        assert_eq!(store.unlock_vault(false), "locked");
    }
    assert!(cancelled && !gate.expired.load(SeqCst));
    assert_eq!(gate.reads.load(SeqCst), 1);
}
