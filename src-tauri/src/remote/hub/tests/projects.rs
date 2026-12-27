//! Open directories on the one connection. The controller and the phone follow a script here; the real controller takes
//! the same steps in `tests/remote-owner`.
use super::*;
use crate::{
    remote::{
        Grant,
        hub::projects::{End, Line, Project},
        registration::tests::{PROOF, ROUTE, answer, link, listed, offer_model, presence, receipt},
        scheduler::Ask,
        transport::lines,
    },
    runtime::{ClosePlan, QueueAction, QueueTarget},
    storage::{Area, CloseKind, recovery::Startup},
};
use std::time::UNIX_EPOCH;

mod batch;

/// Both chats of a directory.
const CHATS: [Area; 2] = [Area::Main, Area::Parallel];

/// The application with its directories, and the controller's end of its connection.
struct Floor {
    lab: Lab,
    desk: Desk,
    sites: Vec<Site>,
    /// Everything that the application has said on this connection.
    said: Vec<String>,
    /// The number of the last status. The controller refuses one that is not higher.
    seq: u64,
}

struct Site {
    id: Uuid,
    /// The record of its grant, as the controller has it now.
    grant: Option<(String, u64)>,
}

/// What the controller knows after it has opened a directory: the request, and the status of each chat.
struct Opened {
    attach: Value,
    status: [Value; 2],
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_millis() as u64
}

/// So many open directories, each with a controlled CLI in both chats.
pub(super) fn workspace(root: &std::path::Path, store: &Store, count: usize) -> Projects {
    offer_model(store);
    let ids: Vec<_> = (0..count)
        .map(|n| {
            let folder = root.join(format!("project-{n}"));
            std::fs::create_dir(&folder).unwrap();
            store.register(&folder).unwrap().project_id
        })
        .collect();
    let runtimes = Runtimes::control_fixtures(store, &ids);
    for key in ids.iter().flat_map(|id| CHATS.map(|area| (*id, area))) {
        runtimes.control_target(key);
    }
    (runtimes, ids)
}
pub(super) type Projects = (Runtimes, Vec<Uuid>);

impl Floor {
    /// `all` directories are open on this computer. The first `granted` ones belong to this application.
    async fn new(pace: Pace, all: usize, granted: usize) -> Self {
        Self::greeted(pace, all, granted, async |lab: &Lab| lab.online("a").await).await
    }

    /// The same, but the controller greets in another way.
    async fn greeted(
        pace: Pace,
        all: usize,
        granted: usize,
        greet: impl AsyncFnOnce(&Lab) -> Desk,
    ) -> Self {
        let mut ids = Vec::new();
        let projects = |root: &std::path::Path, store: &Store| {
            let (runtimes, open) = workspace(root, store, all);
            ids = open;
            runtimes
        };
        let lab = Lab::working(pace, projects, |_| {}).await;
        let sites = ids.into_iter().enumerate();
        let sites = sites.map(|(n, id)| Site {
            id,
            grant: (n < granted).then(|| (format!("binding-{n}"), 7)),
        });
        let mut floor = Self {
            sites: sites.collect(),
            desk: greet(&lab).await,
            said: Vec::new(),
            seq: 0,
            lab,
        };
        if floor.lab.office.hub.now() == Remote::Online {
            floor.survey().await;
        }
        floor
    }

    /// Another connection, after the last one was lost.
    async fn again(&mut self, name: &str) {
        self.desk = self.lab.online(name).await;
        self.seq = 0;
        self.survey().await;
    }

    /// What the list of the account shows of this application.
    fn rows(&self) -> Vec<Value> {
        let granted = self.sites.iter();
        let granted = granted.filter_map(|site| Some((site.id, site.grant.as_ref()?)));
        granted
            .flat_map(|(id, (binding, revision))| listed(&self.lab.store, id, binding, *revision))
            .collect()
    }

    /// The application reads the lists of the account.
    async fn survey(&mut self) {
        for (list, body) in [
            ("workspaces", json!({"items":self.rows(),"nextAfter":""})),
            ("computers", presence()),
        ] {
            let visit = self.lab.visit().await;
            self.said.push(format!("{} {}", visit.line, visit.body));
            let line = format!("GET /workspace/api/v1/{list} HTTP/1.1");
            assert_eq!(visit.line, line);
            visit.reply(200, body).await;
        }
    }

    /// The next frame of the application.
    async fn frame(&mut self) -> Value {
        loop {
            let message = self.desk.next().await.expect("still open");
            if let Message::Text(text) = message {
                self.said.push(text.to_string());
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "workspace.status" {
                    let seq = frame["seq"].as_u64().unwrap();
                    // Whichever directory sends it, nothing overtakes and nothing is left out.
                    assert_eq!(seq, self.seq + 1);
                    self.seq = seq;
                }
                return frame;
            }
        }
    }

    async fn expect(&mut self, kind: &str) -> Value {
        let frame = self.frame().await;
        assert_eq!(frame["type"], kind, "{frame}");
        frame
    }

    /// The next frame of this kind. Every opening and every status before it gets its answer.
    async fn find(&mut self, kind: &str) -> Value {
        loop {
            let frame = self.frame().await;
            if frame["type"] == kind {
                return frame;
            }
            self.reply(&frame).await;
        }
    }

    /// Nothing is said for much longer than any look takes.
    async fn quiet(&mut self) {
        let more = timeout(WHILE, self.frame()).await;
        assert!(more.is_err(), "unexpected frame {}", more.unwrap());
    }

    async fn send(&mut self, frame: Value) {
        self.desk.send(frame).await;
    }

    /// The connection breaks without a goodbye.
    async fn lose(&mut self) {
        self.desk.0.get_mut().shutdown().await.unwrap();
    }

    async fn reply(&mut self, frame: &Value) {
        let raw = match frame["type"].as_str().unwrap() {
            "workspace.status" => receipt(frame),
            _ => serde_json::from_slice(&answer(frame, "")).unwrap(),
        };
        self.desk.send(raw).await;
    }

    /// Open every directory that asks for it, until `count` of them are open with both chats registered.
    async fn open(&mut self, count: usize) -> HashMap<String, Opened> {
        let mut open: HashMap<String, Opened> = HashMap::new();
        for _ in 0..count * 3 {
            let frame = self.frame().await;
            let binding = frame["bindingId"].as_str().unwrap().to_owned();
            if frame["type"] == "workspace.attach" {
                let opened = Opened {
                    attach: frame.clone(),
                    status: Default::default(),
                };
                assert!(open.insert(binding, opened).is_none(), "opened twice");
            } else {
                assert_eq!(frame["remoteQueueV1"], true, "{frame}");
                let area = usize::from(frame["chatArea"] == "parallel");
                let status = &mut open.get_mut(&binding).unwrap().status[area];
                assert!(status.is_null(), "said twice");
                *status = frame.clone();
            }
            self.reply(&frame).await;
        }
        open
    }

    fn target(&self, site: usize, area: Area) -> QueueTarget {
        self.lab
            .runtimes
            .control_target((self.sites[site].id, area))
    }

    fn queue(&self, site: usize, area: Area) -> crate::storage::Queue {
        let session = self.lab.store.session(self.sites[site].id, area).unwrap();
        session.queue().unwrap()
    }

    fn opened(&self) -> Vec<usize> {
        let open = self.lab.office.hub.board.open();
        let sites = self.sites.iter().enumerate();
        let found = sites.filter(|(_, site)| open.contains(&site.id));
        found.map(|(n, _)| n).collect()
    }

    /// Wait for something that follows from a frame but is not visible on the connection.
    async fn until(&self, mut done: impl FnMut(&Self) -> bool) {
        let waiting = async {
            while !done(self) {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(LIMIT, waiting).await.expect("did not happen");
    }
}

/// What the controller passes on from a viewer who sees the chat of `status`.
pub(super) fn request(status: &Value, queue: Value) -> Value {
    let mut frame = json!({"type":"queue.request","identityVersion":4,"browserId":"viewer-0000000001",
        "requestId":Uuid::new_v4(),"relayId":"a".repeat(48),"deadline":now() + 20000,"queue":queue});
    for key in PROOF.iter().chain(&ROUTE) {
        frame[*key] = status[*key].clone();
    }
    frame
}

/// D02. Ten directories are open on this computer and three of them are granted. There is one connection, three openings and
/// six chats. Looking at the state from several places changes nothing, and nobody learns that there are others.
#[tokio::test]
async fn d02_only_granted_directories_are_open_on_the_one_connection() {
    let mut floor = Floor::new(quick(), 10, 3).await;
    let open = floor.open(3).await;
    let mut chats: Vec<_> = open
        .values()
        .flat_map(|opened| &opened.status)
        .map(|status| ROUTE.map(|key| status[key].to_string()).join(" "))
        .collect();
    chats.sort();
    chats.dedup();
    assert_eq!((open.len(), chats.len()), (3, 6));
    for opened in open.values() {
        let targets = opened.attach["targets"].as_array().unwrap();
        for (target, status) in targets.iter().zip(&opened.status) {
            for key in ["chatArea", "conversationId", "target", "targetVersion"] {
                assert_eq!(target[key], status[key]);
            }
        }
    }
    for _ in 0..4 {
        let app = floor.lab.app.clone();
        let revision = app.office.snapshot().await.revision;
        let look = app.office.act(&app.store, revision, Action::Refresh {});
        let (seen, ()) = tokio::join!(look, floor.survey());
        assert_eq!(seen.problem, None);
        let granted = |g: &&Grant| **g == Grant::Authorized;
        assert_eq!(seen.grants.values().filter(granted).count(), 3);
        app.office.act(&app.store, revision, Action::Wake {}).await;
    }
    floor.quiet().await;
    floor.lab.nobody().await;
    assert_eq!(floor.opened(), [0, 1, 2]);
    assert_eq!(floor.lab.office.hub.now(), Remote::Online);
    // The window says so of these three alone.
    let shown = json!(floor.lab.office.snapshot().await);
    assert_eq!(shown["presence"].as_object().unwrap().len(), 3);
    for site in &floor.sites[..3] {
        let both = json!({"main":"online","parallel":"online"});
        assert_eq!(shown["presence"][site.id.to_string()], both);
    }
    for site in &floor.sites[3..] {
        let store = &floor.lab.store;
        for word in [
            site.id.to_string(),
            store.office_conversation(site.id).unwrap().to_string(),
            store.office_directory(site.id).unwrap(),
        ] {
            assert!(!floor.said.iter().any(|said| said.contains(&word)));
        }
    }
}

/// D22. The greeting says how many frames are left. If there are none, or if it says nothing that makes sense, then nothing is
/// sent, and the window shows that the connection is not of use yet. Only the controller's own answer changes that. No other
/// connection is opened for it.
#[tokio::test]
async fn d22_nothing_is_said_without_a_usable_count() {
    let mut contradiction = count(197, 850, 59_200);
    contradiction["nextAvailableInMs"] = json!(60_000);
    for budget in [
        count(0, 100, 59_000),
        json!({}),
        contradiction,
        count(241, 0, 0),
    ] {
        let mut greeting = hello("a");
        greeting["frameBudget"] = budget;
        let greet = async |lab: &Lab| {
            let mut desk = lab.visit().await.upgrade().await;
            desk.send(greeting).await;
            lab.shows(Remote::Recovering).await;
            desk
        };
        let mut floor = Floor::greeted(quick(), 1, 1, greet).await;
        let mut asked = 0;
        while asked < 4 {
            let visit = floor.lab.visit().await;
            let path = visit.line.strip_prefix("GET /workspace/api/v1/").unwrap();
            let answer = match path.strip_suffix(" HTTP/1.1").unwrap() {
                "workspaces" => json!({"items":floor.rows(),"nextAfter":""}),
                "computers" => presence(),
                "computers/a/host/frame-budget" => {
                    assert_eq!(visit.header("x-host-id"), Some("host-a"));
                    asked += 1;
                    assert_eq!(floor.lab.office.hub.now(), Remote::Recovering);
                    match asked {
                        1 => {
                            visit.refuse(503, "INTERNAL_ERROR").await;
                            continue;
                        }
                        2 => json!({"frameBudget":null}),
                        3 => json!({"frameBudget":count(0, 50, 58_000)}),
                        _ => {
                            floor.quiet().await;
                            json!({"frameBudget":count(200, 900, 50_000)})
                        }
                    }
                }
                other => panic!("unexpected request for {other}"),
            };
            visit.reply(200, answer).await;
        }
        floor.lab.shows(Remote::Online).await;
        floor.open(1).await;
        assert_eq!(floor.opened(), [0]);
        floor.lab.nobody().await;
    }
}

/// A controller that cannot tell its count is asked less and less often.
#[tokio::test]
async fn a_failed_question_gets_longer_pauses() {
    let soon = Duration::from_millis(100);
    let late = LIMIT;
    let pace = Pace {
        soon,
        late,
        ..quick()
    };
    let lab = Lab::new(pace).await;
    let mut greeting = hello("a");
    greeting["frameBudget"] = json!(null);
    let mut desk = lab.visit().await.upgrade().await;
    desk.send(greeting).await;
    let mut last = Instant::now();
    for n in 0..4 {
        let question = lab.visit().await;
        assert!(question.line.contains("/computers/a/host/frame-budget "));
        // Each pause is up to a quarter shorter or longer.
        assert!(n == 0 || last.elapsed() >= soon.mul_f64(0.75) * (1 << (n - 1)));
        last = Instant::now();
        question.refuse(503, "INTERNAL_ERROR").await;
    }
    assert_eq!(lab.office.hub.now(), Remote::Recovering);
}

/// The controller counts while the others go on. What was said after the question is not in its answer, so that comes on top.
#[tokio::test]
async fn what_is_said_during_the_question_counts_as_well() {
    let greet = async |lab: &Lab| {
        // An earlier process has used up nearly everything. After one opening there is too little left for another.
        let mut greeting = hello("a");
        greeting["frameBudget"] = count(27, 300, 50_000);
        let mut desk = lab.visit().await.upgrade().await;
        desk.send(greeting).await;
        lab.shows(Remote::Online).await;
        desk
    };
    let mut floor = Floor::greeted(quick(), 2, 2, greet).await;
    let first = floor.open(1).await;
    let status = &first.values().next().unwrap().status[0];
    let question = floor.lab.visit().await;
    assert!(question.line.contains("/computers/a/host/frame-budget "));
    let stop = json!({"op":"stop","runId":Uuid::new_v4(),"queueVersion":1,"queueId":"-"});
    floor.send(request(status, stop)).await;
    let reply = floor.expect("queue.reply").await;
    assert_eq!(reply["code"], "QUEUE_CONFLICT");
    // Without that reply there would be just enough now.
    let answer = json!({"frameBudget":count(28, 1000, 3000)});
    question.reply(200, answer).await;
    floor.quiet().await;
    let second = floor.open(1).await;
    assert!(first.keys().ne(second.keys()));
}

/// D04. Closing A and opening it again on the same connection gives it another number and leaves B alone. Whatever was
/// still on its way for the first opening has no effect any more, however high its number is.
#[tokio::test]
async fn d04_a_directory_opens_again_without_touching_the_others() {
    let mut floor = Floor::new(quick(), 2, 2).await;
    let first = floor.open(2).await;
    let (a, b) = (&first["binding-0"], &first["binding-1"]);
    // A viewer of B is editing a message meanwhile.
    let kept = floor.target(1, Area::Main);
    let edited = floor.edited(&b.status[0], kept).await;
    let store = floor.lab.store.clone();
    let runtimes = floor.lab.runtimes.clone();
    let site = floor.sites[0].id;
    let plan = runtimes
        .begin_close(&store, site, CloseKind::Close)
        .unwrap();
    floor.lab.office.recheck();
    let detach = floor.expect("workspace.detach").await;
    assert!(PROOF.iter().all(|key| detach[*key] == a.attach[*key]));
    floor.reply(&detach).await;
    floor.until(|floor| floor.opened() == [1]).await;
    runtimes
        .cancel_close(&store, site, plan.intent.token)
        .unwrap();
    floor.lab.office.recheck();
    let attach = floor.expect("workspace.attach").await;
    assert_eq!(attach["bindingId"], "binding-0");
    assert_eq!(
        (&a.attach["mountId"], &attach["mountId"]),
        (&json!("1"), &json!("2"))
    );
    let submit = json!({"op":"submit","queueId":"-","submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"late"});
    for late in [
        receipt(&a.status[0]),
        request(&a.status[0], submit),
        serde_json::from_slice(&answer(&detach, "")).unwrap(),
        serde_json::from_slice(&answer(&a.attach, "STALE_OWNER")).unwrap(),
        revoked(&a.attach),
    ] {
        floor.send(late).await;
    }
    floor.quiet().await;
    floor.reply(&attach).await;
    let mut second = Vec::new();
    for _ in CHATS {
        let status = floor.expect("workspace.status").await;
        assert_eq!(
            (&status["bindingId"], &status["mountId"]),
            (&json!("binding-0"), &json!("2"))
        );
        second.push(status);
    }
    second.sort_by_key(|status| status["chatArea"].to_string());
    // An answer to the first opening registers nothing here, even one with a higher number.
    let mut old = receipt(&a.status[0]);
    old["seq"] = json!(9000);
    floor.send(old).await;
    floor.send(request(&second[0], json!({"op":"read"}))).await;
    floor.quiet().await;
    for status in &second {
        floor.reply(status).await;
    }
    floor
        .send(request(&a.status[0], json!({"op":"read"})))
        .await;
    floor.send(request(&second[0], json!({"op":"read"}))).await;
    let read = floor.expect("queue.reply").await;
    assert_eq!((&read["code"], &read["mountId"]), (&json!(""), &json!("2")));
    assert_eq!(floor.queue(0, Area::Main).items.len(), 0);
    // B still has its opening, and the message can be saved.
    let mut save = edited;
    save["op"] = json!("save");
    save["prompt"] = json!("changed");
    floor.send(request(&b.status[0], save)).await;
    let saved = floor.expect("queue.reply").await;
    assert_eq!(
        (&saved["code"], &saved["mountId"]),
        (&json!(""), &json!("1"))
    );
    assert_eq!(floor.queue(1, Area::Main).items[0]["text"], "changed");
    assert_eq!(floor.opened(), [0, 1]);
    floor.lab.nobody().await;
}

fn revoked(attach: &Value) -> Value {
    let mut notice = json!({"type":"workspace.revoked","directoryBinding":true});
    for key in PROOF.iter().chain(&["computerId", "workspacePath"]) {
        notice[*key] = attach[*key].clone();
    }
    notice
}

impl Floor {
    /// A viewer begins to edit a waiting message. Returns the fields that name it.
    async fn edited(&mut self, status: &Value, target: QueueTarget) -> Value {
        let version = self.lab.store.session(target.project_id, target.chat_area);
        let version = version.unwrap().queue().unwrap().version;
        let pause = QueueAction::Pause { version };
        let runtimes = self.lab.runtimes.clone();
        runtimes
            .change_queue(&self.lab.store, target, pause)
            .unwrap();
        let changed = self.expect("workspace.status").await;
        self.reply(&changed).await;
        self.send(request(status, json!({"op":"read"}))).await;
        let read = self.expect("queue.reply").await;
        let queue = read["queue"]["snapshot"]["queueId"].clone();
        let submit = json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"first"});
        self.send(request(status, submit)).await;
        let (saved, _) = self.replied().await;
        let item = saved["queue"]["receipt"]["itemId"].clone();
        let begin = json!({"op":"begin","queueId":queue,"itemId":item,"itemRevision":1});
        self.send(request(status, begin)).await;
        let (begun, _) = self.replied().await;
        assert_eq!(begun["queue"]["itemRevision"], 2);
        json!({"queueId":queue,"itemId":item,"itemRevision":2})
    }

    /// An answer to the viewer, and the status that follows from what was done.
    async fn replied(&mut self) -> (Value, Value) {
        let (mut reply, mut status) = (Value::Null, Value::Null);
        while reply.is_null() || status.is_null() {
            let frame = self.frame().await;
            if frame["type"] == "queue.reply" {
                assert_eq!(frame["code"], "", "{frame}");
                reply = frame;
            } else {
                self.reply(&frame).await;
                status = frame;
            }
        }
        (reply, status)
    }
}

/// A viewer that asks for the latest state compares the numbers. So the new status goes first. If one is still on its way,
/// the viewer gets its list without waiting for that.
#[tokio::test]
async fn a_refresh_says_the_state_before_the_list() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    assert!(main.get("refreshStatus").is_none());
    let refresh = || {
        let mut read = request(&main, json!({"op":"read"}));
        read["refreshStatus"] = json!(true);
        read
    };
    for round in 0..2 {
        floor.send(refresh()).await;
        let status = floor.expect("workspace.status").await;
        assert_eq!(status["refreshStatus"], true, "{round}");
        assert_eq!(status["chatArea"], "main");
        floor.send(refresh()).await;
        for _ in 0..2 {
            assert_eq!(floor.expect("queue.reply").await["code"], "");
        }
        floor.reply(&status).await;
        floor.quiet().await;
    }
}

/// Something changes on this computer, and at the same moment a viewer asks for the latest state. Whoever says it first, the
/// controller hears it once.
#[tokio::test]
async fn a_change_is_said_once() {
    let glance = WHILE / 4;
    let mut floor = Floor::new(Pace { glance, ..quick() }, 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    let target = floor.target(0, Area::Main);
    let app = floor.lab.app.clone();
    for pause in [true, false, true, false] {
        let version = floor.queue(0, Area::Main).version;
        let action = if pause {
            QueueAction::Pause { version }
        } else {
            QueueAction::Resume { version }
        };
        app.runtimes
            .change_queue(&app.store, target, action)
            .unwrap();
        let mut read = request(&main, json!({"op":"read"}));
        read["refreshStatus"] = json!(true);
        floor.send(read).await;
        let status = floor.expect("workspace.status").await;
        let version = floor.queue(0, Area::Main).version;
        assert_eq!(status["queueVersion"], version);
        floor.expect("queue.reply").await;
        // Until both have noticed it.
        sleep(WHILE / 2).await;
        floor.reply(&status).await;
        floor.quiet().await;
    }
}

/// There is not always room for one more status. Then the viewer gets its list alone, and does not have to wait.
#[tokio::test]
async fn a_refresh_does_not_wait_for_room() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    for _ in 0..15 {
        let mut read = request(&main, json!({"op":"read"}));
        read["refreshStatus"] = json!(true);
        floor.send(read).await;
        let first = floor.frame().await;
        if first["type"] == "queue.reply" {
            assert_eq!(first["code"], "");
            return;
        }
        floor.reply(&first).await;
        floor.expect("queue.reply").await;
    }
    panic!("every list had a status before it");
}

/// The user continues a queue on this computer whose next task came from a phone. Only the answer to this very click lets it
/// go on, once and in time. No other answer does, and nothing repeats the click later.
#[tokio::test]
async fn a_click_continues_a_queue_with_its_own_answer() {
    // On a slow disk the application might think that the computer has slept, and ask whether the connection is still there.
    // Nobody here would answer while a click waits.
    let look = LIMIT * 4;
    let mut floor = Floor::new(Pace { look, ..quick() }, 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    let target = floor.target(0, Area::Main);
    let app = floor.lab.app.clone();
    let mut cancel = floor.edited(&main, target).await;
    cancel["op"] = json!("cancel");
    floor.send(request(&main, cancel)).await;
    floor.replied().await;
    let version = floor.queue(0, Area::Main).version;
    let waits = || app.runtimes.waits_for_phone(&app.store, target, version);
    let click = |version| app.office.go_on(target, version);
    let inputs = || app.runtimes.control_counts(target, None)[0];
    // As long as the connection lasts, the queue does not need another one.
    assert!(!waits());
    floor.lose().await;
    floor.until(|floor| floor.opened().is_empty()).await;
    assert!(waits());
    assert_eq!(click(version).await, Err(Issue::Offline));
    floor.again("b").await;
    floor.open(1).await;
    assert!(waits());
    assert_eq!(click(version + 1).await, Err(Issue::Stale));
    let (late, status) = tokio::join!(click(version), floor.expect("workspace.status"));
    assert_eq!(late, Err(Issue::Unconfirmed));
    floor.reply(&status).await;
    floor.quiet().await;
    assert_eq!((inputs(), floor.queue(0, Area::Main).version), (0, version));
    let (done, ()) = tokio::join!(click(version), async {
        let status = floor.expect("workspace.status").await;
        assert_eq!(status["queueVersion"], version);
        floor.reply(&status).await;
    });
    assert_eq!(done, Ok(()));
    floor.until(|_| inputs() == 1).await;
    let listen = async {
        loop {
            let status = floor.expect("workspace.status").await;
            floor.reply(&status).await;
        }
    };
    let repeated = tokio::select! {
        repeated = click(version) => repeated,
        () = listen => unreachable!(),
    };
    assert_eq!(repeated, Err(Issue::Stale));
    assert_eq!(inputs(), 1);
}

/// One directory is stuck: its pictures never get through. It says so instead of piling up more work, but a stop still
/// arrives, and the other directory does not notice anything.
#[tokio::test]
async fn a_stuck_directory_holds_up_only_itself() {
    let mut floor = Floor::new(quick(), 2, 2).await;
    let open = floor.open(2).await;
    let [a, b] = ["binding-0", "binding-1"].map(|b| open[b].status[0].clone());
    let mut stuck = Vec::new();
    for _ in 0..16 {
        let mut preview = request(&a, json!({"op":"preview"}));
        preview["type"] = json!("queue.preview");
        floor.send(preview).await;
        stuck.push(floor.lab.visit().await);
    }
    let stop = json!({"op":"stop","runId":Uuid::new_v4(),"queueVersion":1,"queueId":"-"});
    for (status, queue, code) in [
        (&a, json!({"op":"read"}), "BUSY"),
        (&a, stop, "QUEUE_CONFLICT"),
        (&b, json!({"op":"read"}), ""),
    ] {
        floor.send(request(status, queue)).await;
        let reply = floor.expect("queue.reply").await;
        assert_eq!(reply["code"], code);
        assert_eq!(reply["bindingId"], status["bindingId"]);
    }
    for visit in stuck.drain(..) {
        visit.reply(204, Value::Null).await;
    }
    let read = || request(&a, json!({"op":"read"}));
    loop {
        floor.send(read()).await;
        match floor.expect("queue.reply").await["code"].as_str() {
            Some("") => break,
            code => assert_eq!(code, Some("BUSY")),
        }
    }
}

/// W05. No read or write reply can leave while these reservations are held.
/// An invalid stop still has a control reply, without an interrupt or a queue change.
#[tokio::test]
async fn rejected_stop_uses_control_even_when_both_reply_classes_are_full() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    let target = floor.target(0, Area::Main);
    let before = floor.queue(0, Area::Main).version;
    let initial = floor.lab.runtimes.control_counts(target, None);
    let plan = floor.lab.office.hub.plan.clone();
    let hold = |ask| std::iter::from_fn(|| plan.now(ask)).collect::<Vec<_>>();
    let reads = hold(Ask::read("viewer-0000000001"));
    let writes = hold(Ask::Write);
    assert_eq!((reads.len(), writes.len()), (30, 30));
    let mut stop = request(
        &main,
        json!({"op":"stop", "queueId":"-", "queueVersion":1,
        "runId":Uuid::new_v4()}),
    );
    stop["deadline"] = json!(now() + 5000);
    floor.send(stop.clone()).await;
    let reply = timeout(LIMIT, floor.expect("queue.reply")).await.unwrap();
    assert_eq!(reply["requestId"], stop["requestId"]);
    assert_eq!(reply["code"], "QUEUE_CONFLICT");
    assert_eq!(floor.queue(0, Area::Main).version, before);
    assert_eq!(floor.lab.runtimes.control_counts(target, None), initial);
    assert!(plan.now(Ask::Write).is_none());
    assert!(plan.now(Ask::read("viewer-0000000002")).is_none());
    drop((reads, writes));
}

/// A control request without a reply slot must not signal the child now or after expiry.
#[tokio::test]
async fn a_stop_needs_its_own_reply_before_interrupting() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    let target = floor.target(0, Area::Main);
    floor.send(request(&main, json!({"op":"read"}))).await;
    let read = floor.expect("queue.reply").await;
    let queue = &read["queue"]["snapshot"]["queueId"];
    let submit = json!({"op":"submit", "queueId":queue, "submissionId":Uuid::new_v4(), "draftRevision":1, "prompt":"fixture"});
    floor.send(request(&main, submit)).await;
    let mut accepted = false;
    let mut live = None;
    while !accepted || live.is_none() {
        let frame = floor.frame().await;
        match frame["type"].as_str() {
            Some("queue.reply") => {
                assert_eq!(frame["code"], "");
                accepted = true;
            }
            Some("workspace.status") => {
                floor.reply(&frame).await;
                if frame["waitReason"] == "desktopQuestion" {
                    live = Some(frame);
                }
            }
            _ => panic!("unexpected frame before stop"),
        }
    }
    let status = live.unwrap();
    let run = &status["runId"];
    let stop =
        json!({"op":"stop","runId":run,"queueVersion":status["queueVersion"],"queueId":queue});
    let plan = floor.lab.office.hub.plan.clone();
    let held: Vec<_> = std::iter::from_fn(|| plan.now(Ask::Control)).collect();
    assert_eq!(held.len(), 40);
    let runtime = floor.lab.runtimes.clone();
    let before = runtime.control_counts(target, None);
    assert_eq!(before[0], 1);
    let mut expired = request(&status, stop.clone());
    expired["deadline"] = json!(now() + 200);
    floor.send(expired).await;
    // An ordinary read on the same connection still has its own allowance.
    floor.send(request(&status, json!({"op":"read"}))).await;
    assert_eq!(floor.expect("queue.reply").await["code"], "");
    floor.quiet().await;
    drop(held);
    floor.quiet().await;
    assert_eq!(runtime.control_counts(target, None), before);
    assert!(floor.queue(0, Area::Main).results.is_empty());
    // Only a fresh explicit request can stop this execution. Match the reply and terminal separately.
    let fresh = request(&status, stop);
    floor.send(fresh.clone()).await;
    let (mut replied, mut ended) = (false, false);
    while !replied || !ended {
        let frame = floor.frame().await;
        match frame["type"].as_str() {
            Some("workspace.status") => floor.reply(&frame).await,
            Some("queue.reply") => {
                assert!(!replied);
                assert_eq!(frame["requestId"], fresh["requestId"]);
                assert_eq!(frame["code"], "");
                replied = true;
            }
            Some("queue.ended") => {
                assert_eq!(frame["runId"], *run);
                assert_eq!(frame["status"], "cancelled");
                ended = true;
            }
            _ => panic!("unexpected frame after stop"),
        }
    }
    assert_eq!(
        runtime.control_counts(target, None),
        [1, before[1] + 1, before[2]]
    );
    assert_eq!(floor.queue(0, Area::Main).results.len(), 1);
}

/// All turns for looks are used up, and more looks wait for the next window. They never take every place of the directory,
/// so a change is still made and answered at once.
#[tokio::test]
async fn waiting_looks_leave_places_for_changes() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    let look = || request(&main, json!({"op":"read"}));
    let mut queue = Value::Null;
    for _ in 0..30 {
        floor.send(look()).await;
        let reply = floor.expect("queue.reply").await;
        assert_eq!(reply["code"], "");
        queue = reply["queue"]["snapshot"]["queueId"].clone();
    }
    for _ in 0..20 {
        floor.send(look()).await;
    }
    floor.quiet().await;
    let version = floor.queue(0, Area::Main).version;
    let pause = json!({"op":"pause","queueId":queue,"queueVersion":version});
    floor.send(request(&main, pause)).await;
    floor.replied().await;
    assert!(floor.queue(0, Area::Main).version > version);
    floor.quiet().await;
}

/// A viewer hears about everything that it changes. As long as there is no place for the answer, nothing is changed. What
/// nobody waits for any longer is not done later either, and does not keep others from their turn.
#[tokio::test]
async fn nothing_is_changed_without_a_place_for_the_answer() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    floor.send(request(&main, json!({"op":"read"}))).await;
    let read = floor.expect("queue.reply").await;
    let version = floor.queue(0, Area::Main).version;
    let pause =
        json!({"op":"pause","queueId":read["queue"]["snapshot"]["queueId"],"queueVersion":version});
    let plan = floor.lab.office.hub.plan.clone();
    let taken: Vec<_> = std::iter::from_fn(|| plan.now(Ask::Write)).collect();
    assert_eq!(taken.len(), 30);
    for _ in 0..16 {
        let mut short = request(&main, pause.clone());
        short["deadline"] = json!(now() + 200);
        floor.send(short).await;
    }
    floor.quiet().await;
    floor.send(request(&main, json!({"op":"read"}))).await;
    assert_eq!(floor.expect("queue.reply").await["code"], "");
    floor.send(request(&main, pause)).await;
    floor.quiet().await;
    assert_eq!(floor.queue(0, Area::Main).version, version);
    drop(taken);
    floor.replied().await;
    assert!(floor.queue(0, Area::Main).version > version);
    floor.quiet().await;
}

/// Everything that was allowed through a connection ends with it, in every directory. The next connection starts its own
/// numbers, and a page from before cannot act through it.
#[tokio::test]
async fn a_lost_connection_ends_every_permission() {
    let mut floor = Floor::new(quick(), 2, 2).await;
    let open = floor.open(2).await;
    let target = floor.target(1, Area::Parallel);
    let status = open["binding-1"].status[1].clone();
    let mut save = floor.edited(&status, target).await;
    let state = |floor: &Floor| floor.queue(1, Area::Parallel).items[0]["state"].clone();
    assert_eq!(state(&floor), "editing");
    floor.lose().await;
    floor.until(|floor| state(floor) == "waiting").await;
    assert!(floor.opened().is_empty());
    floor.again("b").await;
    let next = floor.open(2).await;
    assert_eq!(next["binding-1"].attach["mountId"], "1");
    assert_eq!(next["binding-1"].attach["epoch"], "epoch-b");
    save["op"] = json!("save");
    save["prompt"] = json!("late");
    floor.send(request(&status, save.clone())).await;
    floor.quiet().await;
    floor
        .send(request(&next["binding-1"].status[1], save))
        .await;
    assert_ne!(floor.expect("queue.reply").await["code"], "");
    assert_eq!(floor.queue(1, Area::Parallel).items[0]["text"], "first");
    // The application ends with open directories. That takes no longer than without them.
    let begun = Instant::now();
    floor.lab.office.close_hub().await;
    assert!(begun.elapsed() < Duration::from_secs(1));
    assert!(floor.opened().is_empty());
}

/// The loop does not get as far as an ordinary end. The message that a viewer was editing is free all the same.
#[tokio::test]
async fn nothing_stays_reserved_if_the_loop_breaks_off() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let status = floor.open(1).await["binding-0"].status[0].clone();
    let target = floor.target(0, Area::Main);
    floor.edited(&status, target).await;
    let state = |floor: &Floor| floor.queue(0, Area::Main).items[0]["state"].clone();
    assert_eq!(state(&floor), "editing");
    floor.lab.task.abort();
    floor.until(|floor| state(floor) == "waiting").await;
}

/// A question to the user is no decision. While the application asks whether it may end, no directory takes anything new, and
/// the phone hears that at once. When the user goes back, all of them are offered again on the same connection. A confirmed
/// exit keeps what has not arrived and does not wait until it has.
#[tokio::test]
async fn an_exit_that_is_called_off_leaves_nothing_offline() {
    // Only the signal makes the loop look again in time.
    let look = LIMIT * 4;
    let mut floor = Floor::new(Pace { look, ..quick() }, 2, 2).await;
    let first = floor.open(2).await;
    let app = floor.lab.app.clone();
    let plans = app.runtimes.begin_exit(&app.store).unwrap();
    let submit = json!({"op":"submit","queueId":"-","submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"late"});
    floor
        .send(request(&first["binding-0"].status[0], submit))
        .await;
    app.office.recheck();
    let mut left = Vec::new();
    while left.len() < 2 {
        let frame = floor.frame().await;
        if frame["type"] == "workspace.detach" {
            floor.reply(&frame).await;
            left.push(frame["bindingId"].clone());
        } else {
            // The message came too late, and its viewer may be told so.
            assert_eq!(frame["type"], "queue.reply", "{frame}");
            assert_ne!(frame["code"], "");
        }
    }
    left.sort_by_key(Value::to_string);
    assert_eq!(left, ["binding-0", "binding-1"]);
    floor.until(|floor| floor.opened().is_empty()).await;
    assert_eq!(app.office.hub.now(), Remote::Online);
    floor.quiet().await;
    let settle = |plans: Vec<ClosePlan>, stop| {
        let app = app.clone();
        tokio::task::spawn_blocking(move || {
            let mut startup = Startup::default();
            app.runtimes
                .resolve_exit(&app.store, &mut startup, &plans, stop)
        })
    };
    settle(plans, false).await.unwrap().unwrap();
    app.office.recheck();
    let again = floor.open(2).await;
    let mounts: Vec<_> = again.values().map(|o| &o.attach["mountId"]).collect();
    assert_eq!(mounts, ["2", "2"]);
    assert!(floor.queue(0, Area::Main).items.is_empty());
    floor.lab.nobody().await;
    // This time the user confirms, while a result is on its way.
    let target = floor.target(0, Area::Main);
    let reg = app.office.registration(&app.store, target.project_id);
    let from = reg.await.unwrap().fixture_provenance(Area::Main);
    let scope = from.scope(target.project_id, Area::Main, target.queue_id);
    app.store.fixture_from(target, &scope, Some(&from), 1);
    floor.find("queue.ended").await;
    let plans = app.runtimes.begin_exit(&app.store).unwrap();
    settle(plans, true).await.unwrap().unwrap();
    let begun = Instant::now();
    app.office.close_hub().await;
    assert!(begun.elapsed() < Duration::from_secs(1));
    assert_eq!(app.office.hub.now(), Remote::Disconnected);
    assert_eq!(floor.queue(0, Area::Main).pending_reports.len(), 1);
}

/// D13. Another account has its own connection and its own directories. Nothing of the earlier one goes on there.
#[tokio::test]
async fn d13_another_account_opens_nothing_of_the_earlier_one() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    let status = floor.open(1).await["binding-0"].status[0].clone();
    let target = floor.target(0, Area::Main);
    floor.edited(&status, target).await;
    let version = floor.queue(0, Area::Main).version;
    let app = floor.lab.app.clone();
    let (out, ()) = tokio::join!(floor.lab.act(Action::Logout {}), async {
        floor.lab.visit().await.reply(200, json!({"ok":true})).await;
    });
    assert!(out.email.is_none() && out.grants.is_empty());
    floor.until(|floor| floor.opened().is_empty()).await;
    assert!(
        app.runtimes
            .waits_for_phone(&app.store, target, version + 1)
    );
    // The message is free again, although nobody is signed in any more.
    assert_eq!(floor.queue(0, Area::Main).items[0]["state"], "waiting");
    {
        let mut other = account("test-other");
        other.user_id = "v".into();
        let mut state = app.office.session.write().await;
        let mut machine = office(&floor.lab.listener, quick());
        let machine = Arc::get_mut(&mut machine.session).unwrap().get_mut();
        (state.user, state.machine) = (Some(other), machine.machine.take());
        state.fence();
    }
    app.office.hub.changed();
    let earlier = floor.sites[0].grant.take();
    floor.again("other").await;
    floor.send(request(&status, json!({"op":"read"}))).await;
    floor.quiet().await;
    assert!(earlier.is_some() && floor.opened().is_empty());
    let shown = app.office.snapshot().await;
    assert_eq!(shown.grants[&floor.sites[0].id], Grant::Unauthorized);
}

/// The controller withdraws a grant. The directory closes without a word, because the controller has closed it already, and
/// the list decides how it goes on. The other directory stays as it is.
#[tokio::test]
async fn a_withdrawn_grant_is_looked_up_once() {
    let pause = LIMIT * 4;
    let pace = Pace {
        soon: pause,
        late: pause,
        ..quick()
    };
    let mut floor = Floor::new(pace, 2, 2).await;
    let open = floor.open(2).await;
    let id = floor.sites[0].id;
    floor.sites[0].grant = None;
    floor.send(revoked(&open["binding-0"].attach)).await;
    floor.survey().await;
    floor.quiet().await;
    assert_eq!(floor.opened(), [1]);
    let app = floor.lab.app.clone();
    assert_eq!(app.office.snapshot().await.grants[&id], Grant::Unauthorized);
    floor.lab.nobody().await;
    // Granted once more, here or on another device, it is a new record. That one does not wait for the end of any pause.
    floor.sites[0].grant = Some(("binding-new".into(), 9));
    let revision = app.office.snapshot().await.revision;
    let look = app.office.act(&app.store, revision, Action::Refresh {});
    let (seen, ()) = tokio::join!(look, floor.survey());
    assert_eq!(seen.grants[&id], Grant::Authorized);
    let next = floor.open(1).await;
    let attach = &next["binding-new"].attach;
    assert_eq!(
        (&attach["ownerRevision"], &attach["mountId"]),
        (&json!(9), &json!("1"))
    );
    floor
        .send(request(&open["binding-1"].status[0], json!({"op":"read"})))
        .await;
    assert_eq!(floor.expect("queue.reply").await["code"], "");
}

/// Everything may change between the moment when something is ready and its turn on the wire. Then nothing is said, and no
/// number is used up for it. Only the goodbye is still said for an opening that has ended, and it never comes first.
#[tokio::test]
async fn nothing_outdated_is_written() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("data")).unwrap();
    let (runtimes, ids) = workspace(root.path(), &store, 1);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let app = Arc::new(Desktop {
        office: Arc::new(office(&listener, quick())),
        store,
        runtimes: Arc::new(runtimes),
    });
    let grant = |state: &mut Session| {
        state.managed.insert(ids[0], ("binding-0".into(), 7));
        state.set_grant(ids[0], Grant::Authorized);
    };
    grant(&mut *app.office.session.write().await);
    let reg = app.office.registration(&app.store, ids[0]).await.unwrap();
    let (exit, mut turns) = lines();
    let line = Line {
        app: app.clone(),
        link: link(&reg, true, true),
        exit,
    };
    let count = FrameBudgetSnapshot::read(count(240, 0, 0));
    app.office
        .hub
        .plan
        .resume("fixture", count, Times::default());
    let plan = app.office.hub.plan.clone();
    tokio::spawn(async move { plan.run().await });
    let target = app.runtimes.control_target((ids[0], Area::Main));
    let happen = async |what: &str, project: &Project| match what {
        "the queue" => {
            let session = app.store.session(ids[0], Area::Main).unwrap();
            let queue = session.queue().unwrap();
            let version = queue.version;
            let action = if queue.paused.is_some() {
                QueueAction::Resume { version }
            } else {
                QueueAction::Pause { version }
            };
            let changed = app.runtimes.change_queue(&app.store, target, action);
            changed.unwrap();
        }
        "the grant" => {
            let mut state = app.office.session.write().await;
            state.set_grant(ids[0], Grant::Unauthorized);
        }
        "the opening" => project.reg.disconnect(project.socket),
        "the connection" => line.link.end(),
        _ => {}
    };
    let mut last = 0;
    for change in [
        "nothing",
        "the queue",
        "the grant",
        "the opening",
        "nothing",
        "the connection",
    ] {
        for status in [true, false] {
            if change == "the connection" && !status {
                continue; // It has ended already.
            }
            grant(&mut *app.office.session.write().await);
            let project = line.project(ids[0]).await.unwrap();
            let request = project.reg.attach(project.socket).unwrap();
            let opened = answer(&request, "");
            project.reg.attached(project.socket, &opened).unwrap();
            let ready = async {
                if !status {
                    let turn = line.plan().turn(Ask::Write).await;
                    project.reply(turn, json!({"type":"queue.reply"})).await;
                    return None;
                }
                let turn = line.plan().turn(Ask::News(ids[0])).await;
                let said = project.speak(project.lane(Area::Main), turn, false);
                said.await.and_then(|said| said.number)
            };
            let (said, frame) = tokio::join!(ready, async {
                let turn = turns.next().await.unwrap();
                happen(change, &project).await;
                turn()
            });
            // A reply describes a change that is already saved, so another state does not make it wrong.
            let right = change == "nothing" || change == "the queue" && !status;
            assert_eq!(frame.is_some(), right, "{change} {status}");
            if status && right {
                last += 1;
                assert_eq!((said, &frame.unwrap()["seq"]), (Some(last), &json!(last)));
            } else {
                assert_eq!(said, None);
            }
            if change == "nothing" {
                let ((), goodbye) = tokio::join!(project.close(End::Changed), async {
                    let turn = turns.next().await.unwrap();
                    assert!(!project.reg.is_open(project.socket));
                    turn().unwrap()
                });
                assert_eq!(goodbye["type"], "workspace.detach");
            }
        }
    }
}

/// Registrations have used up all of their places. What a chat is doing still goes out, because it does not need one of them.
#[tokio::test]
async fn news_takes_no_place_of_a_registration() {
    let mut floor = Floor::new(quick(), 1, 1).await;
    floor.open(1).await;
    let plan = floor.lab.office.hub.plan.clone();
    while let Some(turn) = plan.now(Ask::Registration(Instant::now())) {
        turn.spend();
    }
    let version = floor.queue(0, Area::Main).version;
    let target = floor.target(0, Area::Main);
    let app = floor.lab.app.clone();
    app.runtimes
        .change_queue(&app.store, target, QueueAction::Pause { version })
        .unwrap();
    let news = floor.expect("workspace.status").await;
    let version = floor.queue(0, Area::Main).version;
    assert_eq!(news["queueVersion"], version);
}

/// The controller forgets a registration after a while. It is renewed in time, although nothing happens. An answer that got
/// lost does not have to wait for that: the status is repeated soon.
#[tokio::test]
async fn a_registration_is_renewed_and_a_lost_answer_repeated() {
    let ms = Duration::from_millis;
    for (renew, answer, lost) in [(ms(150), LIMIT, false), (LIMIT, ms(150), true)] {
        let pace = Pace {
            renew,
            answer,
            ..quick()
        };
        let mut floor = Floor::new(pace, 1, 1).await;
        let first = floor.open(1).await["binding-0"].status.clone();
        if lost {
            // The answers to the opening have arrived. Then something happens in one chat, and nobody answers.
            floor.quiet().await;
            let version = floor.queue(0, Area::Main).version;
            let target = floor.target(0, Area::Main);
            let pause = QueueAction::Pause { version };
            let app = floor.lab.app.clone();
            app.runtimes
                .change_queue(&app.store, target, pause)
                .unwrap();
        }
        let begun = Instant::now();
        let mut last = json!(null);
        for _ in 0..if lost { 3 } else { 6 } {
            let next = floor.expect("workspace.status").await;
            let area = usize::from(next["chatArea"] == "parallel");
            assert_ne!(next["requestId"], first[area]["requestId"]);
            if lost {
                assert_eq!(area, 0);
                assert_ne!(next["queueVersion"], first[0]["queueVersion"]);
            } else {
                assert_eq!(next["queueVersion"], first[area]["queueVersion"]);
                floor.reply(&next).await;
            }
            last = next;
        }
        assert!(begun.elapsed() >= ms(250), "{lost}");
        if lost {
            // The last one is answered, and that is enough.
            floor.reply(&last).await;
            floor.quiet().await;
        }
    }
}

/// All timers stand still while the computer sleeps, but the time of the controller goes on. So everything is registered
/// again right after that, although the timers have not seen the end of any registration.
#[tokio::test]
async fn a_registration_is_renewed_right_after_a_sleep() {
    let renew = Duration::from_millis(1500);
    let look = Duration::from_millis(20);
    let mut floor = Floor::new(
        Pace {
            renew,
            look,
            ..quick()
        },
        1,
        1,
    )
    .await;
    floor.open(1).await;
    floor.quiet().await;
    tokio::time::pause();
    std::thread::sleep(renew);
    tokio::time::resume();
    for _ in CHATS {
        let next = timeout(renew / 2, floor.expect("workspace.status")).await;
        floor.reply(&next.expect("too late")).await;
    }
    floor.quiet().await;
}

/// The page reads the lists by itself from time to time. While the loop does the same, it gets what is known so far and
/// neither an error nor a second read. The result follows as a notice.
#[tokio::test]
async fn a_page_does_not_collide_with_the_loop() {
    let projects = |root: &std::path::Path, store: &Store| workspace(root, store, 1).0;
    let lab = Lab::working(quick(), projects, |_| {}).await;
    let mut seen = lab.office.watch();
    let _desk = lab.online("a").await;
    let list = lab.visit().await;
    seen.mark_unchanged();
    let shown = lab.act(Action::Refresh {}).await;
    assert!(shown.problem.is_none() && !shown.checked);
    lab.nobody().await;
    assert!(!seen.has_changed().unwrap());
    let empty = json!({"items":[],"nextAfter":""});
    list.reply(200, empty).await;
    lab.visit().await.reply(200, presence()).await;
    timeout(LIMIT, seen.changed()).await.unwrap().unwrap();
    let shown = lab.office.snapshot().await;
    assert!(shown.checked && shown.problem.is_none());
}

/// The user withdraws a grant here. The controller's notice about that arrives before the decision is complete, and it does
/// not get in the way of it. Another decision that is on its way does not notice anything either.
#[tokio::test]
async fn a_notice_does_not_disturb_the_decision_behind_it() {
    let look = LIMIT * 4;
    for mine in [true, false] {
        let mut floor = Floor::new(Pace { look, ..quick() }, 3, 2).await;
        let open = floor.open(2).await;
        let app = floor.lab.app.clone();
        let id = |site: usize| floor.sites[site].id;
        let (action, decided) = if mine {
            (Action::Revoke { project_id: id(0) }, id(0))
        } else {
            (Action::Revoke { project_id: id(1) }, id(1))
        };
        let gone = id(0);
        let revision = app.office.snapshot().await.revision;
        let act = app.office.act(&app.store, revision, action);
        let (seen, ()) = tokio::join!(act, async {
            floor.survey().await;
            let decision = floor.lab.visit().await;
            assert_eq!(
                decision.line,
                "POST /workspace/api/v1/computers/a/host/revoke HTTP/1.1"
            );
            floor.send(revoked(&open["binding-0"].attach)).await;
            floor.until(|floor| !floor.opened().contains(&0)).await;
            floor.sites[0].grant = None;
            if !mine {
                floor.sites[1].grant = None;
            }
            decision.reply(200, json!({"state":"committed"})).await;
            let list = floor.lab.visit().await;
            assert_eq!(list.line, "GET /workspace/api/v1/workspaces HTTP/1.1");
            list.reply(200, json!({"items":floor.rows(),"nextAfter":""}))
                .await;
        });
        assert_eq!(seen.problem, None, "{mine}");
        assert_eq!(seen.grants[&decided], Grant::Unauthorized);
        if mine {
            // Nothing is left to look up.
            floor.lab.nobody().await;
            assert_eq!(floor.opened(), [1]);
        } else {
            floor.survey().await;
            floor.until(|floor| floor.opened().is_empty()).await;
        }
        let looked_up = async {
            while app.office.snapshot().await.grants[&gone] != Grant::Unauthorized {
                sleep(Duration::from_millis(5)).await;
            }
        };
        timeout(LIMIT, looked_up).await.expect("still in doubt");
    }
}

/// A directory that cannot be opened now is tried again after longer and longer pauses, each time under a new number. A
/// refused grant is looked up first. Neither concerns the other directory.
#[tokio::test]
async fn a_refused_opening_is_tried_again() {
    let soon = Duration::from_millis(80);
    let mut floor = Floor::new(
        Pace {
            soon,
            late: LIMIT,
            ..quick()
        },
        2,
        2,
    )
    .await;
    let mut refused: Option<Instant> = None;
    for (n, (mount, code)) in [("1", "BUSY"), ("2", "STALE_OWNER"), ("3", "BUSY")]
        .into_iter()
        .enumerate()
    {
        loop {
            let frame = floor.frame().await;
            if frame["bindingId"] == "binding-1" {
                floor.reply(&frame).await;
                continue;
            }
            assert_eq!(
                (&frame["type"], &frame["mountId"]),
                (&json!("workspace.attach"), &json!(mount))
            );
            if let Some(refused) = refused {
                // Each pause is twice as long, up to a quarter shorter.
                let least = soon.mul_f64(0.75) * (1 << (n - 1));
                assert!(refused.elapsed() >= least, "{n}");
            }
            let refusal = serde_json::from_slice(&answer(&frame, code)).unwrap();
            floor.send(refusal).await;
            refused = Some(Instant::now());
            break;
        }
        if code == "STALE_OWNER" {
            floor.survey().await;
        }
    }
    let next = floor.open(1).await;
    assert_eq!(next["binding-0"].attach["mountId"], "4");
    assert_eq!(floor.opened(), [0, 1]);
    floor.lab.nobody().await;
}

/// A finished task is reported until the controller has saved it, also through the next connection. A break does not shorten
/// the pause before it is said again, but a new grant does not have to wait for it. Only once it is saved the user may put
/// another conversation in its place.
#[tokio::test]
async fn a_result_is_reported_until_it_is_saved() {
    let pause = WHILE * 4;
    let times = Times {
        answer: pause,
        longest: LIMIT * 4,
        ..quick().times
    };
    let mut floor = Floor::new(Pace { times, ..quick() }, 1, 1).await;
    let main = floor.open(1).await["binding-0"].status[0].clone();
    let folder = floor.lab._root.path().join("project-0");
    std::fs::write(folder.join("finish-on-answer"), []).unwrap();
    floor.send(request(&main, json!({"op":"read"}))).await;
    let read = floor.expect("queue.reply").await;
    let submit = json!({"op":"submit","queueId":read["queue"]["snapshot"]["queueId"],
        "submissionId":Uuid::new_v4(),"draftRevision":1,"prompt":"work"});
    floor.send(request(&main, submit)).await;
    assert_eq!(floor.find("queue.reply").await["code"], "");
    let asked = loop {
        let status = floor.find("workspace.status").await;
        floor.reply(&status).await;
        if status["waitReason"] == "desktopQuestion" {
            assert!(status.get("questions").is_none());
            break status;
        }
    };
    let runtime = &floor.lab.runtimes;
    let owner = runtime
        .states()
        .into_iter()
        .find(|s| s.chat_area == Area::Main)
        .unwrap()
        .execution
        .unwrap();
    assert_eq!(asked["runId"], json!(owner.execution_id));
    let since = Instant::now();
    assert!(runtime.answer_execution(
        owner,
        "q",
        crate::runtime::ControlDecision::Respond {
            replies: vec![crate::runtime::QuestionReply {
                index: 0,
                choices: vec![0],
                custom: String::new()
            }],
        }
    ));
    let first = floor.find("queue.ended").await;
    assert_eq!(first["status"], "succeeded");
    let waiting = |floor: &Floor| floor.queue(0, Area::Main).pending_reports.len();
    assert_eq!(waiting(&floor), 1);
    // The result says itself where its message was allowed, so nobody has to ask the controller about that later.
    let reg = floor
        .lab
        .office
        .registration(&floor.lab.store, floor.sites[0].id);
    let from = reg.await.unwrap().fixture_provenance(Area::Main);
    let results = |floor: &Floor| floor.queue(0, Area::Main).results;
    let before = results(&floor);
    assert_eq!(before[0]["sharedProvenance"], json!(from));
    let early = timeout(WHILE, floor.find("queue.ended")).await;
    assert!(early.is_err(), "said again at once");
    // The answer got lost with the connection.
    floor.lose().await;
    floor.again("b").await;
    let second = floor.find("queue.ended").await;
    assert!(since.elapsed() >= pause);
    // This time the pause would be twice as long.
    let since = Instant::now();
    floor.sites[0].grant = Some(("binding-new".into(), 9));
    let app = floor.lab.app.clone();
    let revision = app.office.snapshot().await.revision;
    let look = app.office.act(&app.store, revision, Action::Refresh {});
    tokio::join!(look, floor.survey());
    let mut third = floor.find("queue.ended").await;
    assert!(since.elapsed() < pause.mul_f64(1.5));
    for (frame, binding) in [(&second, "binding-0"), (&third, "binding-new")] {
        assert_eq!(frame["epoch"], "epoch-b");
        assert_eq!(frame["bindingId"], binding);
        for key in ["queueId", "itemId", "runId", "status", "occurredAt"] {
            assert_eq!(first[key], frame[key], "{key}");
        }
    }
    third["type"] = json!("queue.saved");
    third.as_object_mut().unwrap().remove("occurredAt");
    floor.send(third).await;
    floor.until(|floor| waiting(floor) == 0).await;
    assert_eq!(results(&floor), before);
    floor.quiet().await;
}

/// D09, and a route that is gone. What finishes without a connection waits on the disk, and the window says so without one.
/// All of it arrives through the next connection. The results of an earlier registration of this computer never do. They
/// disturb nothing, and the user ends exactly them. The window learns all this from its one subscription.
#[tokio::test]
async fn what_finished_offline_arrives_unless_its_route_is_gone() {
    let mut floor = Floor::new(quick(), 2, 2).await;
    floor.open(2).await;
    let app = floor.lab.app.clone();
    let [kept, lost] = [0, 1].map(|site| floor.sites[site].id.to_string());
    let (window, mut seen) = watch::channel(Value::Null);
    let follower = tokio::spawn({
        let app = app.clone();
        async move {
            let show = |view: Snapshot| window.send(json!(view)).is_ok();
            app.office.follow(&app.store, show).await;
        }
    });
    let mut shows = async |what: &str, right: &dyn Fn(&Value) -> bool| {
        let found = timeout(LIMIT, seen.wait_for(|view| right(view))).await;
        found.expect(what).unwrap().clone()
    };
    let both = json!({"main":"online","parallel":"online"});
    let open = |view: &Value| {
        [&kept, &lost]
            .iter()
            .all(|id| view["presence"][*id] == both)
    };
    let first = shows("open", &open).await;
    assert_eq!(
        (&first["remote"], &first["deliveries"]),
        (&json!("online"), &json!({}))
    );
    floor.lose().await;
    let nothing = |view: &Value| view["remote"] == "recovering" && view["presence"] == json!({});
    shows("lost", &nothing).await;
    for (site, area, version, count) in [
        (0, Area::Main, 4, 3),
        (0, Area::Parallel, 4, 3),
        (1, Area::Main, 3, 2),
    ] {
        let target = floor.target(site, area);
        let reg = app.office.registration(&app.store, floor.sites[site].id);
        let mut from = reg.await.unwrap().fixture_provenance(area);
        assert_eq!(from.identity_version, 4);
        from.identity_version = version;
        let scope = from.scope(target.project_id, area, target.queue_id);
        app.store.fixture_from(target, &scope, Some(&from), count);
    }
    let late = |view: &Value| {
        view["deliveries"][&kept] == json!({"waiting":6,"issues":[]})
            && view["deliveries"][&lost]["issues"][0]["count"] == 2
    };
    let offline = shows("late", &late).await;
    assert_eq!(offline["presence"], json!({}));
    let gone = offline["deliveries"][&lost].clone();
    let (cause, standing) = (&gone["issues"][0]["cause"], &gone["issues"][0]["standing"]);
    assert_eq!(
        (cause, standing),
        (&json!("identity"), &json!("undeliverable"))
    );
    floor.again("b").await;
    // The controller saves each of them. It may hear one twice if this computer is slow.
    let mut saved = std::collections::HashSet::new();
    while saved.len() < 6 {
        let mut ended = floor.find("queue.ended").await;
        assert_eq!(
            (&ended["bindingId"], &ended["epoch"]),
            (&json!("binding-0"), &json!("epoch-b"))
        );
        saved.insert(ended["runId"].to_string());
        ended["type"] = json!("queue.saved");
        ended.as_object_mut().unwrap().remove("occurredAt");
        floor.send(ended).await;
    }
    let arrived = |view: &Value| open(view) && view["deliveries"].get(&kept).is_none();
    let online = shows("arrived", &arrived).await;
    assert_eq!(online["deliveries"], json!({ &lost: gone }));
    floor.quiet().await;
    let records = gone["issues"][0]["records"].as_array().unwrap();
    let ids: Vec<_> = records.iter().map(|record| &record["id"]).collect();
    let decision = json!({"projectId":lost,"chatArea":"main","cause":"identity","records":ids});
    let decision: crate::remote::Decision = serde_json::from_value(decision).unwrap();
    let revision = app.office.snapshot().await.revision;
    let (store, runtimes) = (&app.store, &app.runtimes);
    let ended = app
        .office
        .end_deliveries(store, runtimes, revision, &decision);
    let ended = json!(ended.await);
    assert_eq!(
        (&ended["problem"], &ended["deliveries"]),
        (&Value::Null, &json!({}))
    );
    let over = |view: &Value| open(view) && view["deliveries"] == json!({});
    shows("over", &over).await;
    // No other connection was needed for any of it, and the phone hears nothing.
    floor.quiet().await;
    floor.lab.nobody().await;
    let queue = floor.queue(1, Area::Main);
    let marked = |row: &&Value| row["undelivered"]["reason"] == "identity";
    let marked = queue.results.iter().filter(marked).count();
    assert_eq!((marked, queue.pending_reports.len()), (2, 0));
    drop(seen);
    app.office.hub.news();
    let left = timeout(LIMIT, follower).await;
    left.expect("nobody looks any more").unwrap();
}
