//! Hold the actual HTTP exchange open until the native exit decision or a conversation switch.
use super::*;
use crate::{providers::images::shutdown, runtime::Runtimes};
use std::{
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc::TryRecvError,
    thread,
    time::Instant,
};

const LIMIT: Duration = Duration::from_secs(2);

fn local(store: &Store, scope: Scope) -> (TcpListener, Binding) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let config = Config {
        base_url: format!("http://{}/v1", listener.local_addr().unwrap()),
        supports_svg: true,
        ..custom()
    };
    store.edit_images(edit(config), Some(None)).unwrap();
    let binding = Binding::current(store, scope.project_id, scope.chat_area).unwrap();
    (listener, binding)
}

fn input() -> Input {
    serde_json::from_value(json!({"prompt":"fixture", "size":"16x16", "output_format":"svg"}))
        .unwrap()
}

// Read the entire request, not just the handshake. No helper thread can unblock the client.
fn hold(listener: &TcpListener, method: &str) -> TcpStream {
    let until = Instant::now() + LIMIT;
    let socket = loop {
        match listener.accept() {
            Ok((socket, addr)) => {
                assert!(addr.ip().is_loopback());
                break socket;
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < until => {
                thread::sleep(Duration::from_millis(2));
            }
            _ => panic!("missing loopback request"),
        }
    };
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(LIMIT)).unwrap();
    let mut r = BufReader::new(&socket);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        assert!(r.read_line(&mut headers).unwrap() > 0 && headers.len() < 16384);
    }
    assert!(headers.starts_with(method));
    let lower = headers.to_ascii_lowercase();
    assert!(!lower.contains("authorization:") && !lower.contains("x-api-key:"));
    let len = lower
        .lines()
        .find_map(|s| s.strip_prefix("content-length: "))
        .map(|v| v.parse::<usize>().unwrap())
        .unwrap_or(0);
    assert!(len < 4096 && (len != 0) == method.starts_with("POST"));
    r.read_exact(&mut vec![0; len]).unwrap();
    socket
}

fn reply(mut socket: TcpStream, result: Value) {
    let body = json!({"data":[result]}).to_string();
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    )
    .unwrap();
}

fn settle(store: &Store, confirmed: bool) {
    let runtime = Runtimes::default(); // No launch or restore.
    let mut startup = store.recover_open().unwrap();
    let plans = runtime.begin_exit(store).unwrap();
    runtime
        .resolve_exit(store, &mut startup, &plans, confirmed)
        .unwrap();
    if confirmed {
        shutdown(store);
    }
}

fn closed(mut socket: TcpStream, timeout: Duration) -> bool {
    socket
        .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))
        .unwrap();
    match socket.read(&mut [0]) {
        Ok(0) => true,
        Err(e) => e.kind() == ErrorKind::ConnectionReset,
        _ => false,
    }
}

fn no_replay(listener: &TcpListener) {
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn z30_images_exit_closes_post_and_download_then_cold_start_only_observes() {
    let (tmp, store, scope) = setup();
    let (listener, binding) = local(&store, scope);
    let events = subscribe(&store);
    let ids = [Uuid::new_v4(), Uuid::new_v4()];
    submit(&store, &binding, ids[0], input()).unwrap();
    let post = hold(&listener, "POST /v1/images/generations ");
    submit(&store, &binding, ids[1], input()).unwrap();
    let next = hold(&listener, "POST /v1/images/generations ");
    reply(
        next,
        json!({"url":format!("http://{}/result",listener.local_addr().unwrap())}),
    );
    let download = hold(&listener, "GET /result ");
    let other = Scope::current(&store, scope.project_id, Area::Parallel).unwrap();
    assert!(list(&store, other).unwrap().is_empty());
    let active = list(&store, scope).unwrap();
    assert_eq!(active.len(), 2);
    assert!(active.iter().all(|t| t.status == "running"));
    assert_eq!(store.image_tasks.stop.receiver_count(), 2);
    let start = Instant::now();
    // Read concurrently so even a regression that joins before cancelling has a bounded fixture.
    let (elapsed, closed) = thread::scope(|s| {
        let exit = s.spawn(|| {
            settle(&store, true);
            start.elapsed()
        });
        let count = [post, download]
            .into_iter()
            .map(|socket| usize::from(closed(socket, LIMIT.saturating_sub(start.elapsed()))))
            .sum::<usize>();
        (exit.join().unwrap(), count)
    });
    eprintln!(
        "z30_images exit_ms={} closed={closed}/2 elapsed_ms={}",
        elapsed.as_millis(),
        start.elapsed().as_millis()
    );
    assert_eq!(closed, 2);
    assert!(start.elapsed() < LIMIT);
    assert_eq!(store.image_tasks.stop.receiver_count(), 0);
    assert!(
        store
            .image_tasks
            .registry
            .lock()
            .unwrap()
            .workers
            .is_empty()
    );
    shutdown(&store);
    assert!(matches!(
        subscribe(&store).try_recv(),
        Err(TryRecvError::Disconnected)
    ));
    assert!(matches!(events.try_recv(), Err(TryRecvError::Disconnected)));
    assert!(matches!(
        submit(&store, &binding, Uuid::new_v4(), input()),
        Err("IMAGE_BUSY")
    ));
    assert!(
        list(&store, scope)
            .unwrap()
            .iter()
            .all(|t| t.status == "interrupted")
    );
    drop(store);
    let fresh = Store::open(&tmp.path().join("profile")).unwrap();
    let events = subscribe(&fresh);
    fresh.recover_open().unwrap();
    let tasks = list(&fresh, scope).unwrap();
    assert_eq!(tasks.len(), 2);
    for id in ids {
        let task = tasks.iter().find(|t| t.task_id == id).unwrap();
        assert!(task.status == "interrupted" && task.images.is_empty() && task.error.is_none());
        assert!(submit(&fresh, &binding, id, input()).is_err());
    }
    assert_eq!(
        scope
            .output(&fresh, false)
            .unwrap()
            .unwrap()
            .list()
            .unwrap()
            .len(),
        2
    );
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    assert!(
        fresh
            .history(scope.project_id, scope.chat_area)
            .unwrap()
            .is_empty()
    );
    no_replay(&listener);
}

#[test]
fn z30_images_cold_start_does_not_resume_an_unfinished_record() {
    let (tmp, store, scope) = setup();
    let (listener, binding) = local(&store, scope);
    let id = Uuid::new_v4();
    submit(&store, &binding, id, input()).unwrap();
    let socket = hold(&listener, "POST /v1/images/generations ");
    let old_events = subscribe(&store);
    drop(store);
    let fresh = Store::open(&tmp.path().join("profile")).unwrap();
    let events = subscribe(&fresh);
    fresh.recover_open().unwrap();
    let rows = list(&fresh, scope).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "interrupted");
    assert_eq!(rows[0].task_id, id);
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    assert!(
        closed(socket, LIMIT),
        "the last owner left the old worker waiting"
    );
    assert!(matches!(
        old_events.try_recv(),
        Err(TryRecvError::Disconnected)
    ));
    assert_eq!(list(&fresh, scope).unwrap()[0].status, "interrupted");
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    no_replay(&listener);
}

#[test]
fn z30_images_cancel_exit_keeps_original_task_and_late_success_out_of_new_chat() {
    let (_tmp, store, scope) = setup();
    let (listener, binding) = local(&store, scope);
    let events = subscribe(&store);
    let id = Uuid::new_v4();
    submit(&store, &binding, id, input()).unwrap();
    let socket = hold(&listener, "POST /v1/images/generations ");
    settle(&store, false);
    assert_eq!(list(&store, scope).unwrap()[0].status, "running");
    let key = (scope.project_id, scope.chat_area);
    let startup = store.recover_open().unwrap();
    let old = startup.areas[&key].as_ref().unwrap();
    let (next, uncertain) = store.choose_conversation(old, None).unwrap();
    assert!(!uncertain);
    let current = Scope::current(&store, key.0, key.1).unwrap();
    assert_ne!(scope.queue_id, current.queue_id);
    reply(socket, json!({"b64_json":STANDARD.encode(b"<svg/>")}));
    let event = events.recv_timeout(LIMIT).unwrap();
    assert!(event.identity() == (scope, id));
    assert_eq!(event.result.status, "succeeded");
    assert!(list(&store, scope).is_err());
    assert!(list(&store, current).unwrap().is_empty());
    assert!(preview(&store, current, id, event.result.images[0].id).is_err());
    let queue = store.session(key.0, key.1).unwrap().queue().unwrap();
    assert_eq!(queue.version, next.queue_version);
    assert!(queue.submissions.is_empty() && store.history(key.0, key.1).unwrap().is_empty());
    let (_, uncertain) = store
        .choose_conversation(&next, Some(scope.queue_id))
        .unwrap();
    assert!(!uncertain);
    assert_eq!(list(&store, scope).unwrap()[0].status, "succeeded");
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    no_replay(&listener);
}
