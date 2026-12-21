//! Isolated desktop connection exercise. Go passes WebSocket frames through a bounded loopback
//! pipe; the normal Rust controller client performs catalog reads and the actual CLI owns the FIFO.
use super::*;
use crate::remote::{
    Action, Office,
    registration::{RESUME_WAIT, Registration},
};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpStream,
};

/// Private framing for the test adapter. No access to the user's network endpoints or credentials.
pub(super) struct Wire(BufReader<TcpStream>);

impl Wire {
    /// Connect exclusively to the Go test process and bound each read and write.
    pub(super) fn connect() -> Self {
        let port = std::env::var("ZONECODE_FRAME_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let stream =
            TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), RESUME_WAIT).unwrap();
        stream.set_read_timeout(Some(RESUME_WAIT)).unwrap();
        stream.set_write_timeout(Some(RESUME_WAIT)).unwrap();
        Self(BufReader::new(stream))
    }

    /// Exchange one instruction or status frame for one unmodified server response.
    pub(super) fn exchange(&mut self, value: &Value) -> Vec<u8> {
        writeln!(self.0.get_mut(), "{value}").unwrap();
        let mut bytes = Vec::new();
        let size = self.0.read_until(b'\n', &mut bytes).unwrap();
        assert!((2..=16384).contains(&size));
        bytes
    }

    /// A new transport must start at hello and recheck the saved directory with no viewer present.
    pub(super) async fn open(
        &mut self,
        reg: &mut Registration,
        office: &Office,
        store: &Store,
    ) -> Uuid {
        let socket = reg.begin();
        assert!(reg.reconcile(socket, office, store).await.is_err());
        let hello = self.exchange(&json!({"type":"open"}));
        reg.hello(socket, &hello).unwrap();
        reg.reconcile(socket, office, store).await.unwrap();
        socket
    }

    /// Wait for the server to remove both owners before beginning a different connection.
    pub(super) fn close(&mut self, reg: &mut Registration, socket: Uuid) {
        reg.disconnect(socket);
        let reply: Value =
            serde_json::from_slice(&self.exchange(&json!({"type":"close"}))).unwrap();
        assert_eq!(reply["closed"], true);
    }
}

/// Enqueue a second local item while an earlier desktop confirmation is in transit. Neither
/// the stale version nor a late click may unpause the changed FIFO or write to its child.
#[test]
fn changed_queue_and_expired_click_retain_pause() {
    let (_tmp, store, [project, _], startup) = setup();
    let id = project.project_id;
    let r = controlled(fixture, 8);
    r.open(&store, &startup, id);
    let main = target(&r, &store, (id, Area::Main));
    let session = store.session(id, Area::Main).unwrap();
    r.change_queue(
        &store,
        main,
        Pause {
            version: session.queue().unwrap().version,
        },
    )
    .unwrap();
    r.submit_text(&store, input(&store, main, "A")).unwrap();
    let original = session.queue().unwrap().version;
    r.submit_text(&store, input(&store, main, "B")).unwrap();
    let latest = session.queue().unwrap();
    assert!(
        r.resume_registered(&store, main, original, Instant::now() + RESUME_WAIT)
            .is_err()
    );
    assert!(
        r.resume_registered(&store, main, latest.version, Instant::now())
            .is_err()
    );
    let after = session.queue().unwrap();
    assert_eq!(after.version, latest.version);
    assert_eq!(after.items, latest.items);
    assert_eq!(after.paused.as_deref(), Some("manual"));
    assert!(
        !profile(&store, (id, Area::Main))
            .join("received.jsonl")
            .exists()
    );
    r.shutdown();
}

/// Reconnect the desktop alone, reject delayed evidence, continue by explicit desktop action,
/// and compare idle/running/idle heartbeats against a real controlled child and its saved queue.
#[tokio::test]
#[ignore = "requires npm run test:reconnect with the isolated Go controller"]
async fn desktop_without_phone() {
    let port = std::env::var("ZONECODE_OFFICE_TEST_PORT")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let (_tmp, store, [project, _], startup) = setup();
    let id = project.project_id;
    let office = Office::isolated_registration(port);
    let lookup = office
        .act(
            &store,
            office.snapshot().await.revision(),
            Action::Refresh {},
        )
        .await;
    let _consent = office
        .act(
            &store,
            lookup.revision(),
            Action::Authorize {
                project_id: id,
                name: "a".into(),
            },
        )
        .await;
    let mut reg = office.registration(&store, id).await.unwrap();
    let r = controlled(fixture, 8);
    r.open(&store, &startup, id);
    let main = target(&r, &store, (id, Area::Main));
    let parallel = target(&r, &store, (id, Area::Parallel));
    let session = store.session(id, Area::Main).unwrap();
    let before = session.queue().unwrap();
    r.change_queue(
        &store,
        main,
        Pause {
            version: before.version,
        },
    )
    .unwrap();
    r.submit_text(&store, input(&store, main, "A")).unwrap();
    let paused = session.queue().unwrap();
    assert_eq!(paused.paused.as_deref(), Some("manual"));
    assert!(paused.head.is_none() && paused.items.len() == 1);
    let mut wire = Wire::connect();
    let first = wire.open(&mut reg, &office, &store).await;
    let initial = reg.status(first, &store, &r, main, true).unwrap();
    assert_eq!(initial["ready"], true);
    assert_eq!(initial["isRunning"], false);
    let previous = wire.exchange(&initial);
    assert_eq!(reg.registered(first, &previous), Ok(Area::Main));
    assert!(reg.confirmed(first, main, paused.version));
    let other = reg.status(first, &store, &r, parallel, true).unwrap();
    assert_eq!(
        reg.registered(first, &wire.exchange(&other)),
        Ok(Area::Parallel)
    );
    wire.close(&mut reg, first);
    assert!(!reg.confirmed(first, main, paused.version));
    let current = wire.open(&mut reg, &office, &store).await;
    let next = reg.status(current, &store, &r, main, true).unwrap();
    assert_eq!(next["seq"], 1);
    assert_ne!(next["requestId"], initial["requestId"]);
    assert_eq!(next["sessionId"], initial["sessionId"]);
    assert!(reg.registered(first, &previous).is_err());
    assert!(reg.registered(current, &previous).is_err());
    let ack = wire.exchange(&next);
    assert!(reg.registered(first, &ack).is_err());
    assert!(!reg.confirmed(current, main, paused.version));
    assert_eq!(reg.registered(current, &ack), Ok(Area::Main));
    assert!(!reg.confirmed(current, parallel, paused.version));
    let sibling = reg.status(current, &store, &r, parallel, true).unwrap();
    assert_eq!(
        reg.registered(current, &wire.exchange(&sibling)),
        Ok(Area::Parallel)
    );
    let untouched = session.queue().unwrap();
    assert_eq!(untouched.paused.as_deref(), Some("manual"));
    assert_eq!(untouched.version, paused.version);
    assert_eq!(untouched.items, paused.items);
    assert!(
        !profile(&store, (id, Area::Main))
            .join("received.jsonl")
            .exists()
    );
    // A click triggers a fresh request, not a synthetic phone queue.read or an automatic resume.
    let (probe, intent) = reg
        .resume_probe(current, &store, &r, main, paused.version, true)
        .unwrap();
    assert!(reg.registered(current, &ack).is_err());
    assert_eq!(
        reg.registered(current, &wire.exchange(&probe)),
        Ok(Area::Main)
    );
    assert_eq!(session.queue().unwrap().paused.as_deref(), Some("manual"));
    reg.continue_desktop(intent, &office, &store, &r)
        .await
        .unwrap();
    assert!(!reg.confirmed(current, main, paused.version));
    saved(&store, main, |q| {
        q.items.first().is_some_and(|v| v["phase"] == "written")
    });
    let running = wait(&r, (id, Area::Main), Status::Running);
    let active = reg.status(current, &store, &r, main, true).unwrap();
    assert_eq!(active["isRunning"], true);
    assert_eq!(active["ready"], true);
    // This is a private local question. Do not grant a remote stop, expose the options or signal idle.
    for key in ["runId", "questions", "isGenerating"] {
        assert!(active.get(key).is_none(), "private status included {key}");
    }
    assert_eq!(
        reg.registered(current, &wire.exchange(&active)),
        Ok(Area::Main)
    );
    assert!(!reg.confirmed(current, main, paused.version));
    answer(&r, running.execution.unwrap());
    let end = saved(&store, main, |q| q.results.len() == 1);
    assert!(end.paused.is_none() && end.items.is_empty());
    let done = reg.status(current, &store, &r, main, true).unwrap();
    assert_eq!(done["isRunning"], false);
    assert_eq!(done["ready"], true);
    assert_eq!(
        reg.registered(current, &wire.exchange(&done)),
        Ok(Area::Main)
    );
    assert_eq!(received(&r, &store, main), ["A"]);
    assert!(
        !profile(&store, (id, Area::Parallel))
            .join("received.jsonl")
            .exists()
    );
    wire.close(&mut reg, current);
    assert!(!reg.confirmed(current, main, end.version));
    r.shutdown();
}
