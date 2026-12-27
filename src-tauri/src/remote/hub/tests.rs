//! The loop against a controller that follows a script on this computer. The real controller answers in
//! `tests/remote-owner`.
use super::*;
use crate::{
    remote::{Account, HostProof, Machine, Route, Session, Snapshot},
    runtime::Runtimes,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, handshake::derive_accept_key, protocol::Role},
};

mod backlog;
mod controller;
mod projects;

const LIMIT: Duration = Duration::from_secs(5);
/// Long enough for several attempts of `quick`.
const WHILE: Duration = Duration::from_millis(400);

/// Pauses are short. Only the other side has much time to answer, because a busy disk may stop this whole process for a while.
fn quick() -> Pace {
    let ms = Duration::from_millis;
    Pace {
        limits: Limits {
            address: ms(1000),
            tls: ms(1000),
            answer: ms(1000),
            greeting: ms(300),
            silence: LIMIT * 4,
            write: ms(1000),
        },
        look: ms(200),
        doubt: LIMIT * 4,
        soon: ms(20),
        late: ms(80),
        apart: ms(20),
        cool: LIMIT * 4,
        seldom: LIMIT * 4,
        steady: LIMIT * 4,
        goodbye: ms(200),
        attach: LIMIT * 4,
        answer: LIMIT * 4,
        glance: ms(20),
        renew: LIMIT * 4,
        lapse: LIMIT * 12,
        ask: ms(30),
        times: Times {
            answer: ms(100),
            longest: ms(400),
            ..Times::default()
        },
    }
}

/// The parts of the application that the loop works with. Without a window, but otherwise as in the application.
#[derive(Clone)]
struct Desktop {
    office: Arc<Office>,
    store: Store,
    runtimes: Arc<Runtimes>,
}
impl App for Desktop {
    fn office(&self) -> &Office {
        &self.office
    }
    fn store(&self) -> &Store {
        &self.store
    }
    fn runtimes(&self) -> &Runtimes {
        &self.runtimes
    }
}
impl Desktop {
    fn run(&self) -> JoinHandle<()> {
        let app = Arc::new(self.clone());
        tokio::spawn(Office::run_hub(app))
    }
}

struct Lab {
    app: Desktop,
    listener: TcpListener,
    task: JoinHandle<()>,
    _root: tempfile::TempDir,
}
impl std::ops::Deref for Lab {
    type Target = Desktop;
    fn deref(&self) -> &Desktop {
        &self.app
    }
}

/// One request of the application, whatever it is for.
struct Visit {
    stream: TcpStream,
    line: String,
    headers: HashMap<String, String>,
    body: Value,
}

/// The controller's end of an open connection.
struct Desk(WebSocketStream<TcpStream>);

impl Visit {
    async fn read(mut stream: TcpStream) -> Self {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap();
        let mut lines = head.lines();
        let line = lines.next().unwrap().to_owned();
        let headers: HashMap<_, _> = lines
            .filter_map(|l| l.split_once(": "))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
            .collect();
        let length = headers
            .get("content-length")
            .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await.unwrap();
        Self {
            stream,
            line,
            headers,
            body: serde_json::from_slice(&body).unwrap_or_default(),
        }
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
    /// The earlier connection and its token, as this attempt names them.
    fn continues(&self) -> Option<(&str, &str)> {
        self.header("x-host-previous-connection")
            .zip(self.header("x-host-resume-token"))
    }
    async fn reply(mut self, status: u16, body: Value) {
        let body = body.to_string();
        let answer = format!(
            "HTTP/1.1 {status} Test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        self.stream.write_all(answer.as_bytes()).await.unwrap();
    }
    async fn refuse(self, status: u16, code: &str) {
        self.reply(status, json!({"code":code,"message":"-"})).await;
    }
    async fn upgrade(mut self) -> Desk {
        assert_eq!(self.line, "GET /workspace/ws HTTP/1.1");
        let key = derive_accept_key(self.header("sec-websocket-key").unwrap().as_bytes());
        let answer = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {key}\r\n\r\n"
        );
        self.stream.write_all(answer.as_bytes()).await.unwrap();
        Desk(WebSocketStream::from_raw_socket(self.stream, Role::Server, None).await)
    }
    async fn greet(self, name: &str) -> Desk {
        let mut desk = self.upgrade().await;
        desk.send(hello(name)).await;
        desk
    }
}

impl Desk {
    async fn send(&mut self, frame: Value) {
        let text = Message::text(frame.to_string());
        self.0.send(text).await.unwrap();
    }
    async fn next(&mut self) -> Option<Message> {
        let next = timeout(LIMIT, self.0.next()).await.expect("still open");
        next.and_then(|m| m.ok())
    }
    /// Read to the end and tell whether the application said goodbye.
    async fn ended(mut self) -> bool {
        while let Some(message) = self.next().await {
            if message.is_close() {
                let _ = self.0.flush().await;
                return true;
            }
        }
        false
    }
}

fn hello(name: &str) -> Value {
    json!({"type":"hello","epoch":format!("epoch-{name}"),"connectionId":format!("connection-{name}"),
        "identityVersion":4,"hostId":"host-a","hostBindingV1":true,"mountV1":true,"remoteQueueV1":true,
        "unifiedQueueV1":true,"desktopWaitV1":true,"resumeToken":format!("fixture-resume-{name}-1"),"frameBudget":count(240, 0, 0)})
}

/// The frames that the controller still takes from this login, when the next one of the used ones is over, and when all are.
fn count(remaining: u64, next: u64, rest: u64) -> Value {
    json!({"windowMs":60000,"limit":240,"remaining":remaining,"nextAvailableInMs":next,"fullyReleasedInMs":rest})
}

fn account(token: &str) -> Account {
    Account {
        route: Route::Cn,
        email: "fixture@example.invalid".into(),
        user_id: "u".into(),
        token: token.into(),
        expires_at: 4_102_444_800_000,
    }
}

fn office(listener: &TcpListener, pace: Pace) -> Office {
    let mut office = Office::new(false);
    let address = listener.local_addr().unwrap();
    office.service.loopback = Some(format!("http://{address}/workspace/api/v1"));
    office.hub.pace = pace;
    let state = Arc::get_mut(&mut office.session).unwrap().get_mut();
    state.user = Some(account("test-session"));
    state.machine = Some(Machine {
        id: "a".into(),
        name: "a".into(),
        identity_version: 4,
        credential: "test-machine".into(),
        host: Some(HostProof {
            id: "host-a".into(),
            computer_id: "a".into(),
            identity_version: 4,
            version: 1,
            credential: "test-host".into(),
        }),
        different: Vec::new(),
    });
    office
}

impl Lab {
    async fn new(pace: Pace) -> Self {
        Self::with(pace, |_| {}).await
    }
    /// The same application, but with other facts about its login or computer.
    async fn with(pace: Pace, change: impl FnOnce(&mut Session)) -> Self {
        Self::working(pace, |_, _| Runtimes::default(), change).await
    }
    /// The same application, but with projects of its own.
    async fn working(
        pace: Pace,
        projects: impl FnOnce(&std::path::Path, &Store) -> Runtimes,
        change: impl FnOnce(&mut Session),
    ) -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("data")).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut office = office(&listener, pace);
        change(Arc::get_mut(&mut office.session).unwrap().get_mut());
        assert_eq!(office.hub.now(), Remote::Disconnected);
        let app = Desktop {
            office: Arc::new(office),
            runtimes: Arc::new(projects(root.path(), &store)),
            store,
        };
        Self {
            task: app.run(),
            app,
            listener,
            _root: root,
        }
    }
    /// Another start of the application on the same data. The earlier one ends without any goodbye.
    async fn restart(&mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
        self.app.office = Arc::new(office(&self.listener, self.office.hub.pace));
        self.task = self.app.run();
    }
    async fn visit(&self) -> Visit {
        timeout(LIMIT, async {
            Visit::read(self.listener.accept().await.unwrap().0).await
        })
        .await
        .expect("expected a request")
    }
    /// Nothing arrives, however often the loop could have tried.
    async fn nobody(&self) {
        let visit = timeout(WHILE, self.listener.accept()).await;
        assert!(visit.is_err(), "unexpected request");
    }
    async fn shows(&self, remote: Remote) {
        let mut seen = self.office.watch();
        let found = timeout(LIMIT, seen.wait_for(|r| *r == remote)).await;
        assert!(
            found.is_ok(),
            "{:?} instead of {remote:?}",
            self.office.hub.now()
        );
    }
    async fn online(&self, name: &str) -> Desk {
        let desk = self.visit().await.greet(name).await;
        self.shows(Remote::Online).await;
        desk
    }
    async fn act(&self, action: Action) -> Snapshot {
        let revision = self.office.snapshot().await.revision;
        self.office.act(&self.store, revision, action).await
    }
}

/// D09, D19 and the user's own choice. One loop holds one connection. A pause is stronger than every signal and than a
/// restart, and only the user ends it.
#[tokio::test]
async fn one_connection_follows_the_choice_of_the_user() {
    // Every reaction here has to come from its signal. The regular look would be much too late.
    let look = LIMIT * 4;
    let mut lab = Lab::new(Pace { look, ..quick() }).await;
    let mut desk = lab.online("a").await;
    // A second loop ends at once and opens nothing.
    let second = lab.app.run();
    timeout(LIMIT, second).await.unwrap().unwrap();
    for restarted in [false, true] {
        // An interruption first, so that there is an earlier connection to name.
        drop(desk);
        let visit = lab.visit().await;
        assert!(visit.continues().is_some());
        desk = visit.greet("again").await;
        lab.shows(Remote::Online).await;
        let (paused, goodbye) = tokio::join!(lab.act(Action::Disconnect {}), desk.ended());
        assert!(goodbye && paused.remote == Remote::Paused);
        assert!(paused.problem.is_none() && paused.email.is_some());
        if restarted {
            lab.restart().await;
            lab.shows(Remote::Paused).await;
        }
        let woken = lab.act(Action::Wake {}).await;
        assert_eq!(woken.remote, Remote::Paused);
        lab.office.hub.changed();
        lab.nobody().await;
        let resumed = lab.act(Action::Connect {}).await;
        assert!(resumed.remote == Remote::Connecting && resumed.problem.is_none());
        let visit = lab.visit().await;
        // The user ended the earlier connection. This one is new and does not claim to continue it.
        assert_eq!(visit.continues(), None);
        desk = visit.greet("b").await;
        lab.shows(Remote::Online).await;
    }
    // An outdated view decides nothing, and its refusal changes nothing.
    let refused = lab
        .office
        .act(&lab.store, Uuid::new_v4(), Action::Disconnect {})
        .await;
    assert_eq!(refused.problem, Some(Issue::Stale));
    assert_eq!(refused.remote, Remote::Online);
    lab.nobody().await;
    // Signing out ends the connection first, however long the controller takes to answer.
    let (out, ()) = tokio::join!(lab.act(Action::Logout {}), async {
        let logout = lab.visit().await;
        assert!(desk.ended().await);
        logout.reply(200, json!({"ok":true})).await;
    });
    assert!(out.email.is_none() && out.remote == Remote::Disconnected);
    lab.nobody().await;
}

/// A choice that cannot be read may have been a pause, and one that cannot be saved was not made.
#[tokio::test]
async fn an_unreadable_choice_opens_nothing() {
    let mut lab = Lab::new(quick()).await;
    let desk = lab.online("a").await;
    let file = lab._root.path().join("data/remote-office.json");
    std::fs::write(&file, br#"{"schemaVersion":99}"#).unwrap();
    let ((), goodbye) = tokio::join!(lab.shows(Remote::Paused), desk.ended());
    assert!(goodbye);
    lab.restart().await;
    lab.shows(Remote::Paused).await;
    for action in [Action::Connect {}, Action::Disconnect {}] {
        let refused = lab.act(action).await;
        assert_eq!(refused.problem, Some(Issue::Storage));
        assert_eq!(refused.remote, Remote::Paused);
    }
    lab.nobody().await;
    std::fs::write(&file, b"damaged").unwrap();
    assert_eq!(lab.act(Action::Connect {}).await.problem, None);
    let _desk = lab.online("b").await;
}

/// D09. The same process names its last connection and only the latest token of it, also when an attempt in between did
/// not get as far as a greeting.
#[tokio::test]
async fn a_lost_connection_is_continued_by_the_same_process() {
    let lab = Lab::new(quick()).await;
    let first = lab.visit().await;
    assert_eq!(first.continues(), None);
    let process = first.header("x-host-process").unwrap().to_owned();
    let mut desk = first.greet("a").await;
    for (connection, token) in [
        ("connection-b", "fixture-resume-other"),
        ("connection-a", "fixture-resume-a-2"),
    ] {
        desk.send(json!({"type":"connection.renewed","epoch":"epoch-a","connectionId":connection,"resumeToken":token}))
            .await;
    }
    // A refused frame concerns that frame alone, even if nothing in it could be read.
    desk.send(json!({"type":"error","code":"INVALID_REQUEST","frame":"","requestId":""}))
        .await;
    lab.shows(Remote::Online).await;
    lab.nobody().await;
    drop(desk);
    lab.shows(Remote::Recovering).await;
    let latest = Some(("connection-a", "fixture-resume-a-2"));
    for lost in [0, 1, 2] {
        let visit = lab.visit().await;
        assert_eq!(visit.continues(), latest);
        assert_eq!(visit.header("x-host-process"), Some(process.as_str()));
        assert_eq!(lab.office.hub.now(), Remote::Recovering);
        match lost {
            0 => drop(visit),
            1 => drop(visit.upgrade().await), // The answer arrived, but the greeting did not.
            _ => {
                let desk = visit.greet("c").await;
                lab.shows(Remote::Online).await;
                drop(desk);
            }
        }
    }
    let next = lab.visit().await;
    let latest = Some(("connection-c", "fixture-resume-c-1"));
    assert_eq!(next.continues(), latest);
}

/// D19. A running application that answered is left alone. Neither a returning network nor a new look tries again, only
/// the user does. The refusal may come before or after the connection has opened.
#[tokio::test]
async fn another_running_application_is_left_alone() {
    let lab = Lab::new(quick()).await;
    lab.visit().await.refuse(409, "INSTANCE_IN_USE").await;
    lab.shows(Remote::InUse).await;
    for _ in 0..3 {
        lab.act(Action::Wake {}).await;
        lab.office.hub.changed();
    }
    lab.nobody().await;
    let ((), again) = tokio::join!(
        async {
            let mut desk = lab.visit().await.upgrade().await;
            desk.send(json!({"type":"error","code":"INSTANCE_IN_USE"}))
                .await;
            // Nothing is left to wait for, although this end stays open.
            assert!(!desk.ended().await);
        },
        lab.act(Action::Connect {})
    );
    assert_eq!(again.problem, None);
    lab.shows(Remote::InUse).await;
    lab.nobody().await;
}

/// The controller says why before it ends an open connection. That alone decides, even if the end itself does not arrive.
#[tokio::test]
async fn a_refusal_ends_an_open_connection() {
    let lab = Lab::new(quick()).await;
    let mut desk = lab.online("a").await;
    desk.send(json!({"type":"error","code":"RATE_LIMITED"}))
        .await;
    lab.shows(Remote::Recovering).await;
    assert!(!desk.ended().await);
    // Too many frames were sent. Only waiting helps, whatever the network does.
    lab.act(Action::Wake {}).await;
    lab.nobody().await;
}

/// Every refusal has exactly one consequence, whether its code or only its status arrived.
#[tokio::test]
async fn each_refusal_has_one_consequence() {
    let lab = Lab::new(quick()).await;
    let judge = |status, code: &str| {
        lab.office.judge(&Loss::Refused {
            status,
            code: code.into(),
        })
    };
    for (code, statuses, next) in [
        ("UNAUTHORIZED", vec![401], Next::Expired),
        ("COMPUTER_AUTH_REQUIRED", vec![], Next::Unknown),
        ("HOST_PROOF_REQUIRED", vec![], Next::Unproven),
        (
            "INSTANCE_IN_USE",
            vec![409],
            Next::Rest(Remote::InUse, None),
        ),
        (
            "HOST_PROTOCOL_REQUIRED",
            vec![426],
            Next::Rest(Remote::Outdated, None),
        ),
        ("RATE_LIMITED", vec![429], Next::Cool),
        ("CONNECTION_LIMIT", vec![], Next::Cool),
        (
            "PROBE_INDETERMINATE",
            vec![302, 403, 408, 500, 502, 503, 504],
            Next::Retry,
        ),
        ("INTERNAL_ERROR", vec![], Next::Retry),
    ] {
        for status in [0, 403, 503] {
            assert_eq!(judge(status, code), next, "{code} {status}");
        }
        for status in statuses {
            assert_eq!(judge(status, ""), next, "{status}");
        }
    }
    // An unknown reason does not go away by itself, unless the status says that the service is only disturbed.
    let refused = Next::Rest(Remote::Refused, Some(quick().seldom));
    for (status, code) in [
        (0, "SOMETHING_NEW"),
        (403, "SOMETHING_NEW"),
        (400, ""),
        (404, ""),
    ] {
        assert_eq!(judge(status, code), refused, "{code} {status}");
    }
    assert_eq!(judge(503, "SOMETHING_NEW"), Next::Retry);
    for loss in [Loss::Unreachable, Loss::Closed, Loss::Silent, Loss::Broken] {
        assert_eq!(lab.office.judge(&loss), Next::Retry);
    }
}

/// D19. A login that the controller refuses is over, here and after the next start. One that has replaced it meanwhile is
/// used at once and has nothing to do with the earlier connection.
#[tokio::test]
async fn an_ended_login_is_not_used_again() {
    let lab = Lab::new(quick()).await;
    lab.office
        .vault
        .write(crate::remote::ACCOUNT, Some(&account("test-session")))
        .unwrap();
    let desk = lab.online("a").await;
    drop(desk);
    lab.visit().await.refuse(401, "UNAUTHORIZED").await;
    lab.shows(Remote::Disconnected).await;
    let ended = lab.office.snapshot().await;
    assert!(ended.email.is_none() && ended.problem == Some(Issue::Expired));
    let saved = lab.office.vault.read::<Account>(crate::remote::ACCOUNT);
    assert!(saved.unwrap().is_none());
    lab.nobody().await;
    // The next decision of a window that has not noticed it yet is told the same.
    let late = lab
        .office
        .act(&lab.store, Uuid::new_v4(), Action::Connect {})
        .await;
    assert_eq!(late.problem, Some(Issue::Expired));

    let lab = Lab::new(quick()).await;
    drop(lab.online("a").await);
    let visit = lab.visit().await;
    assert!(visit.continues().is_some());
    lab.office.session.write().await.user = Some(account("test-other"));
    visit.refuse(401, "UNAUTHORIZED").await;
    let visit = lab.visit().await;
    assert_eq!(visit.header("authorization"), Some("Bearer test-other"));
    assert_eq!(visit.continues(), None);
    let desk = visit.greet("b").await;
    lab.shows(Remote::Online).await;
    // A login that runs out by itself ends the connection as well.
    let mut state = lab.office.session.write().await;
    state.user.as_mut().unwrap().expires_at = 1;
    drop(state);
    assert_eq!(lab.office.snapshot().await.remote, Remote::Disconnected);
    let ((), goodbye) = tokio::join!(lab.shows(Remote::Disconnected), desk.ended());
    let ended = lab.office.snapshot().await;
    assert!(goodbye && ended.email.is_none() && ended.problem == Some(Issue::Expired));
}

/// A proof that the controller refuses is never shown again. The application asks for another one once, without a
/// password, and leaves the rest to the user.
#[tokio::test]
async fn a_refused_proof_is_replaced_without_a_password() {
    for known in [false, true] {
        let lab = Lab::new(quick()).await;
        let visit = lab.visit().await;
        assert_eq!(visit.header("x-host-credential"), Some("test-host"));
        let rights = {
            let (mut state, id) = (lab.office.session.write().await, Uuid::new_v4());
            state.set_grant(id, crate::remote::Grant::Authorized);
            Epoch::project(&state, id).unwrap()
        };
        visit.refuse(403, "HOST_PROOF_REQUIRED").await;
        let visit = lab.visit().await;
        assert!(rights.live().is_err()); // Nothing goes on in the name of an unknown application.
        assert_eq!(
            visit.line,
            "POST /workspace/api/v1/computers/a/host/challenge HTTP/1.1"
        );
        assert_eq!(visit.header("x-host-credential"), None);
        visit.reply(200, json!({"challenge":"fixture"})).await;
        let visit = lab.visit().await;
        assert_eq!(
            visit.line,
            "POST /workspace/api/v1/computers/a/host/enroll HTTP/1.1"
        );
        assert_eq!(visit.body, json!({"challenge":"fixture"}));
        if known {
            visit.refuse(409, "HOST_EXISTS").await;
            lab.shows(Remote::Unproven).await;
            lab.act(Action::Wake {}).await;
            lab.nobody().await;
        } else {
            visit
                .reply(
                    200,
                    json!({"id":"host-a","credential":"test-new","version":2,"identityVersion":4}),
                )
                .await;
            let visit = lab.visit().await;
            assert_eq!(visit.header("x-host-credential"), Some("test-new"));
            let _desk = visit.greet("a").await;
            lab.shows(Remote::Online).await;
        }
    }
}

/// A connection that opens and breaks again at once is a failure as well. Only one that has lasted starts the waits anew.
#[tokio::test]
async fn an_unstable_connection_waits_longer_each_time() {
    for (steady, longer) in [(LIMIT * 4, true), (Duration::ZERO, false)] {
        let lab = Lab::new(Pace {
            late: LIMIT,
            steady,
            ..quick()
        })
        .await;
        let mut waited = Duration::ZERO;
        for n in 0..6 {
            let begun = Instant::now();
            drop(lab.visit().await.greet(&n.to_string()).await);
            waited = begun.elapsed();
        }
        // The fifth wait: 20 ms doubled four times, up to a quarter shorter.
        assert_eq!(waited >= Duration::from_millis(230), longer, "{waited:?}");
    }
}

/// Each new proof waits its turn, so a controller that refuses every one of them is not asked without a pause.
#[tokio::test]
async fn refused_proofs_wait_longer_each_time() {
    let slow = Duration::from_millis(250);
    let lab = Lab::new(Pace {
        soon: slow,
        late: slow,
        ..quick()
    })
    .await;
    for version in 2..4 {
        lab.visit().await.refuse(403, "HOST_PROOF_REQUIRED").await;
        let refused = Instant::now();
        let visit = lab.visit().await;
        assert!(refused.elapsed() >= slow.mul_f64(0.7), "{version}");
        visit.reply(200, json!({"challenge":"fixture"})).await;
        let issued =
            json!({"id":"host-a","credential":"test-new","version":version,"identityVersion":4});
        lab.visit().await.reply(200, issued).await;
    }
}

/// A computer that the controller does not accept any more is looked up. If its record is gone, there is nothing left to
/// connect; the user registers it again. Otherwise the application waits.
#[tokio::test]
async fn an_unknown_computer_is_looked_up() {
    for gone in [true, false] {
        let lab = Lab::new(quick()).await;
        let mut seen = lab.office.watch();
        let first = lab.visit().await;
        seen.mark_unchanged();
        first.refuse(403, "COMPUTER_AUTH_REQUIRED").await;
        let empty = json!({"items":[],"nextAfter":""});
        lab.visit().await.reply(200, empty.clone()).await;
        let visit = lab.visit().await;
        assert_eq!(visit.line, "GET /workspace/api/v1/computers HTTP/1.1");
        let listed = json!({"items":[{"id":"a","name":"a","identityVersion":4}],"nextAfter":""});
        visit.reply(200, if gone { empty } else { listed }).await;
        let remote = if gone {
            Remote::Disconnected
        } else {
            Remote::Refused
        };
        // The window never shows a refusal that is already explained.
        timeout(LIMIT, seen.changed()).await.unwrap().unwrap();
        assert_eq!(*seen.borrow_and_update(), remote);
        lab.nobody().await;
        assert!(!seen.has_changed().unwrap());
        let shown = lab.office.snapshot().await;
        assert!(shown.replaced == gone && shown.email.is_some());
    }
}

/// D17: a delayed timer and the wall clock advance together under load. Only
/// additional wall time (sleep or a clock correction) calls for a fresh Ping.
#[tokio::test(start_paused = true)]
async fn a_late_poll_is_not_a_sleep() {
    use std::sync::atomic::Ordering::Relaxed;
    let mut hub = RemoteHub::new(false);
    hub.pace.look = Duration::from_millis(200);
    let mut slept = pin!(hub.slept());
    assert!(slept.as_mut().now_or_never().is_none());
    hub.skew.store(3_000, Relaxed);
    tokio::time::advance(Duration::from_secs(3)).await;
    assert!(slept.as_mut().now_or_never().is_none());
    hub.skew.store(6_000, Relaxed);
    tokio::time::advance(hub.pace.look).await;
    assert!(slept.as_mut().now_or_never().is_some());
}

/// D09. After a sleep or a change of the network the connection has to answer a new question. It stays if it does, and it
/// is replaced at once if it does not. Answers to earlier questions prove nothing.
#[tokio::test]
async fn a_connection_in_doubt_has_to_answer() {
    let doubt = Duration::from_secs(1);
    let lab = Lab::new(Pace { doubt, ..quick() }).await;
    let mut desk = lab.online("a").await;
    for slept in [true, false] {
        if slept {
            let hour = Duration::from_secs(3600).as_millis() as u64;
            let skew = &lab.office.hub.skew;
            skew.fetch_add(hour, std::sync::atomic::Ordering::Relaxed);
        } else {
            lab.act(Action::Wake {}).await;
        }
        let question = desk.next().await.unwrap();
        assert!(question.is_ping());
        desk.0.flush().await.unwrap(); // The library answers by itself.
        lab.nobody().await;
        assert_eq!(lab.office.hub.now(), Remote::Online);
    }
    // This time only an old answer and a message arrive. Both may have been on their way since before the sleep.
    lab.act(Action::Wake {}).await;
    let (visit, ()) = tokio::join!(lab.visit(), async {
        for part in [Message::Pong(vec![0, 0, 0, 1].into()), Message::text("{}")] {
            desk.0.send(part).await.unwrap();
        }
    });
    assert_eq!(visit.continues().unwrap().0, "connection-a");
}

/// A returning network ends a wait early, but never the pause after too many attempts. The user may always try.
#[tokio::test]
async fn a_returning_network_shortens_only_the_ordinary_wait() {
    let lab = Lab::new(Pace {
        soon: LIMIT * 4,
        late: LIMIT * 4,
        ..quick()
    })
    .await;
    lab.visit().await.refuse(503, "PROBE_INDETERMINATE").await;
    lab.shows(Remote::Recovering).await;
    lab.nobody().await;
    lab.act(Action::Wake {}).await;
    lab.visit().await.refuse(429, "RATE_LIMITED").await;
    tokio::time::sleep(quick().look).await;
    lab.act(Action::Wake {}).await;
    lab.nobody().await;
    assert_eq!(lab.office.hub.now(), Remote::Recovering);
    lab.act(Action::Connect {}).await;
    let _desk = lab.visit().await.greet("a").await;
    lab.shows(Remote::Online).await;
}

/// A network that comes and goes all the time does not turn into a storm of attempts.
#[tokio::test]
async fn signals_never_crowd_the_attempts() {
    let lab = Lab::new(Pace {
        soon: LIMIT * 4,
        late: LIMIT * 4,
        apart: Duration::from_millis(250),
        ..quick()
    })
    .await;
    lab.visit().await.refuse(503, "PROBE_INDETERMINATE").await;
    for _ in 0..3 {
        lab.shows(Remote::Recovering).await;
        let begun = Instant::now();
        let flapping = async {
            loop {
                lab.act(Action::Wake {}).await;
                sleep(Duration::from_millis(10)).await;
            }
        };
        let visit = tokio::select! {
            visit = lab.visit() => visit,
            () = flapping => unreachable!(),
        };
        assert!(begun.elapsed() >= Duration::from_millis(200));
        visit.refuse(503, "PROBE_INDETERMINATE").await;
    }
}

/// Without a login, or before this computer was ever registered, nothing is sent at all.
#[tokio::test]
async fn nothing_is_sent_without_a_registered_login() {
    for signed_in in [false, true] {
        let lab = Lab::with(quick(), |state| {
            state.machine = None;
            state.user = state.user.take().filter(|_| signed_in);
        })
        .await;
        lab.act(Action::Wake {}).await;
        let shown = lab.act(Action::Connect {}).await;
        assert_eq!(shown.problem, Some(Issue::Stale));
        lab.nobody().await;
        assert_eq!(lab.office.hub.now(), Remote::Disconnected);
    }
}

/// The first connection registers the application by itself. An older service, or something else under its address, is
/// not asked again and again.
#[tokio::test]
async fn the_first_registration_ends_in_one_clear_state() {
    for (status, code, remote, again) in [
        (404, "NOT_FOUND", Remote::Unsupported, false),
        (404, "", Remote::Refused, false),
        (400, "INVALID_REQUEST", Remote::Refused, false),
        (429, "RATE_LIMITED", Remote::Refused, false),
        (409, "HOST_EXISTS", Remote::Unproven, false),
        (401, "UNAUTHORIZED", Remote::Disconnected, false),
        (503, "", Remote::Recovering, true),
    ] {
        let lab = Lab::with(quick(), |state| {
            state.machine.as_mut().unwrap().host = None;
        })
        .await;
        let mut seen = lab.office.watch();
        let visit = lab.visit().await;
        seen.mark_unchanged();
        visit.refuse(status, code).await;
        timeout(LIMIT, seen.changed()).await.unwrap().unwrap();
        assert_eq!(*seen.borrow_and_update(), remote, "{status} {code}");
        if again {
            lab.visit().await;
        } else {
            lab.nobody().await;
        }
    }
}

/// 1, 2, 4, 8, 16 and then 30 seconds, each up to a quarter shorter or longer. Success starts anew only after a while.
#[test]
fn waits_grow_to_a_limit() {
    let pace = Pace::default();
    let middle = |n| pace.wait(n, 0.5).as_secs();
    assert_eq!(
        [0, 1, 2, 3, 4, 5, 6, 60].map(middle),
        [1, 2, 4, 8, 16, 30, 30, 30]
    );
    for n in 0..8 {
        let (least, most) = (pace.wait(n, 0.0), pace.wait(n, 1.0));
        assert_eq!(least.as_secs_f64() / most.as_secs_f64(), 0.6);
        let random = pace.wait(n, chance());
        assert!(least <= random && random <= most);
    }
}

/// The controller answers twelve questions for its count in a minute. One more would only be refused.
#[test]
fn it_is_not_asked_more_often_than_it_answers() {
    assert!(Pace::default().ask * 12 > Duration::from_secs(60));
}

/// A greeting decides whether the connection is used at all. None of these is shown as an open one.
#[tokio::test]
async fn an_unusable_greeting_opens_nothing() {
    let changed = |name: &str, value: Value| {
        let mut greeting = hello("a");
        greeting[name] = value;
        Some(greeting)
    };
    for (greeting, remote) in [
        (changed("mountV1", json!(false)), Remote::Unsupported),
        (changed("hostId", json!("host-b")), Remote::Refused),
        (changed("type", json!("welcome")), Remote::Refused),
        (None, Remote::Recovering),
    ] {
        let lab = Lab::new(quick()).await;
        let mut seen = lab.office.watch();
        let mut desk = lab.visit().await.upgrade().await;
        if let Some(greeting) = greeting {
            desk.send(greeting).await;
        }
        let found = seen.wait_for(|r| !matches!(r, Remote::Disconnected | Remote::Connecting));
        assert_eq!(*timeout(LIMIT, found).await.unwrap().unwrap(), remote);
        assert!(!desk.ended().await);
        if remote != Remote::Recovering {
            lab.nobody().await;
        }
    }
}

/// The application never waits long for its own end, whatever the connection is doing.
#[tokio::test]
async fn the_application_ends_without_waiting_for_an_answer() {
    for stage in ["dialing", "online", "waiting", "proving", "paused"] {
        let mut lab = Lab::new(quick()).await;
        // Whatever is held here never gets an answer.
        let (mut desk, mut visit) = (None, None);
        match stage {
            "online" => desk = Some(lab.online("a").await),
            "waiting" => {
                lab.visit().await.refuse(429, "RATE_LIMITED").await;
                lab.shows(Remote::Recovering).await;
            }
            "proving" => {
                lab.visit().await.refuse(403, "HOST_PROOF_REQUIRED").await;
                visit = Some(lab.visit().await);
            }
            "paused" => {
                visit = Some(lab.visit().await);
                lab.act(Action::Disconnect {}).await;
            }
            _ => visit = Some(lab.visit().await),
        }
        let begun = Instant::now();
        lab.office.close_hub().await;
        assert!(begun.elapsed() < Duration::from_secs(1), "{stage}");
        if stage != "proving" {
            assert_eq!(lab.office.hub.now(), Remote::Disconnected, "{stage}");
            timeout(LIMIT, &mut lab.task).await.unwrap().unwrap();
        }
        lab.office.hub.again.notify_one();
        let more = timeout(WHILE, lab.listener.accept()).await;
        assert!(more.is_err(), "{stage}");
        drop((desk, visit));
    }
    // A start that may not use the account never looks at it.
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).unwrap();
    let app = Desktop {
        office: Arc::new(Office::new(true)),
        store,
        runtimes: Arc::default(),
    };
    timeout(LIMIT, app.run()).await.unwrap().unwrap();
    let action = Action::Connect {};
    let shown = app.office.act(&app.store, Uuid::nil(), action).await;
    assert_eq!(shown.remote, Remote::Unavailable);
    assert_eq!(shown.problem, Some(Issue::Disabled));
}
