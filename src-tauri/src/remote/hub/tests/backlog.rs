//! D16 and D17 without a network. The directories are whole, with their real queues on the disk, and so are the turns and the
//! writer's lines. Only the clock is synthetic: it stands still while anybody works, and otherwise it jumps to the next timer.
//! The controller follows the rules of the real one here, and the test ends where that one would hang up.
use super::{
    projects::{request, workspace},
    *,
};
use crate::{
    remote::{
        Grant,
        hub::projects::{Line, Tasks},
        protocol::Negotiated,
        registration::tests::{answer, receipt},
        transport::{Lines, lines},
    },
    runtime::{QueueAction, QueueTarget},
    storage::{Area, CloseKind, reports::public_queue},
};
use std::{collections::VecDeque, sync::Mutex as Lock};
use tokio::sync::oneshot;

const MS: Duration = Duration::from_millis(1);
/// One way through the network.
const WAY: Duration = Duration::from_millis(40);
const MINUTE: Duration = seconds(60);
/// A status may come this much later than planned. The thread that watches a CLI holds its area for a moment, ten times a
/// second. If the writer looks at the area just then, it says nothing, and the area is looked at again after a second.
const LATE: Duration = seconds(5);

const fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// What the controller and the phones have seen.
#[derive(Default)]
struct Seen {
    counted: VecDeque<Instant>,
    /// Every frame, by what it answers. A status may be a renewal or news, which looks the same here.
    frames: Vec<(Instant, &'static str)>,
    /// The last word about each chat, by directory and area.
    chats: HashMap<(String, String), (Value, Instant)>,
    /// The longest time between two words about the same chat.
    silence: Duration,
    /// How often each result has arrived.
    results: HashMap<String, usize>,
    /// Results that are not confirmed yet, and since when. The receipts of some get lost.
    air: HashMap<String, Instant>,
    lost: usize,
    /// While the controller cannot save anything, the receipt that each result is waiting for.
    stuck: Option<HashMap<String, Value>>,
    asked: HashMap<String, (&'static str, oneshot::Sender<Value>)>,
    /// How long each answer took, and how many never came.
    answers: HashMap<&'static str, Vec<Duration>>,
    unanswered: HashMap<&'static str, usize>,
    admitted: VecDeque<Instant>,
}
impl Seen {
    fn count(&mut self, kind: &'static str) {
        let now = Instant::now();
        self.counted.retain(|at| *at + MINUTE > now);
        assert!(self.counted.len() < 240, "the controller would hang up");
        self.counted.push_back(now);
        self.frames.push((now, kind));
    }

    /// As the greeting of the next connection reports it.
    fn left(&mut self) -> Value {
        let now = Instant::now();
        self.counted.retain(|at| *at + MINUTE > now);
        let until = |at: Option<&Instant>| {
            at.map_or(0, |at| (*at + MINUTE).duration_since(now).as_millis()) as u64
        };
        count(
            240 - self.counted.len() as u64,
            until(self.counted.front()),
            until(self.counted.back()),
        )
    }

    /// The most frames of these kinds in any window of the application.
    fn peak(&self, kinds: &[&str]) -> usize {
        let mine = self.frames.iter().filter(|(_, kind)| kinds.contains(kind));
        let times: Vec<_> = mine.map(|(at, _)| *at).collect();
        let end = |from: Instant| times.partition_point(|at| *at < from + Times::default().window);
        let windows = times.iter().enumerate();
        windows.map(|(n, from)| end(*from) - n).max().unwrap_or(0)
    }
}

/// The application, the controller and the network between them.
struct World {
    app: Arc<Desktop>,
    ids: Vec<Uuid>,
    seen: Lock<Seen>,
    /// The controller refuses looks that the application could not answer. An earlier one passes on everything.
    gate: bool,
    /// How long the network needs for one frame.
    wire: Lock<Duration>,
}
impl World {
    /// So many open directories, all of them granted. Nothing is connected yet.
    async fn new(root: &std::path::Path, count: usize, gate: bool) -> Arc<Self> {
        let store = Store::open(&root.join("data")).unwrap();
        let (runtimes, ids) = workspace(root, &store, count);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app = Arc::new(Desktop {
            office: Arc::new(office(&listener, Pace::default())),
            store,
            runtimes: Arc::new(runtimes),
        });
        for (n, id) in ids.iter().enumerate() {
            let mut state = app.office.session.write().await;
            state.managed.insert(*id, (format!("binding-{n}"), 7));
            state.set_grant(*id, Grant::Authorized);
        }
        Arc::new(Self {
            app,
            ids,
            seen: Lock::default(),
            gate,
            wire: Lock::new(MS),
        })
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    fn target(&self, site: usize, area: Area) -> QueueTarget {
        self.app.runtimes.control_target((self.ids[site], area))
    }

    fn queue(&self, site: usize, area: Area) -> crate::storage::Queue {
        let session = self.app.store.session(self.ids[site], area).unwrap();
        session.queue().unwrap()
    }

    /// Both chats of A have finished so many tasks, and the controller knows nothing about it.
    async fn finish(&self, each: usize) {
        let office = &self.app.office;
        let reg = office.registration(&self.app.store, self.ids[0]).await;
        let reg = reg.unwrap();
        for area in [Area::Main, Area::Parallel] {
            let target = self.target(0, area);
            let scope = reg.fixture_report_scope(target);
            self.app.store.fixture_results(target, &scope, each);
        }
    }

    /// Results that the controller has not confirmed.
    fn missing(&self) -> usize {
        let queues = [Area::Main, Area::Parallel].map(|area| self.queue(0, area));
        queues.iter().map(|queue| queue.pending_reports.len()).sum()
    }

    /// Something from the controller, a moment later.
    fn send(self: &Arc<Self>, after: Duration, frame: Value) {
        let world = self.clone();
        tokio::spawn(async move {
            sleep(after + WAY).await;
            if frame["type"] == "queue.saved" {
                let run = frame["runId"].as_str().unwrap();
                world.seen().air.remove(run);
            }
            let frame = HostFrame::decode(frame.to_string().as_bytes()).unwrap();
            world.app.office.hub.board.deliver(frame);
        });
    }

    /// A frame of the application reaches the controller.
    fn arrive(self: &Arc<Self>, frame: &Value) {
        let now = Instant::now();
        let mut seen = self.seen();
        let text = |name: &str| frame[name].as_str().unwrap().to_owned();
        match frame["type"].as_str().unwrap() {
            "workspace.attach" => {
                seen.count("registration");
                self.send(5 * MS, serde_json::from_slice(&answer(frame, "")).unwrap());
            }
            "workspace.status" => {
                seen.count("status");
                let chat = (text("bindingId"), text("chatArea"));
                let earlier = seen.chats.insert(chat, (frame.clone(), now));
                seen.silence = seen
                    .silence
                    .max(earlier.map_or(Duration::ZERO, |(_, at)| now - at));
                self.send(5 * MS, receipt(frame));
            }
            "queue.ended" => {
                seen.count("result");
                let run = text("runId");
                let times = seen.results.entry(run.clone()).or_default();
                *times += 1;
                let first = *times == 1;
                seen.air.insert(run, now);
                let waiting = seen.air.values().filter(|at| at.elapsed() < seconds(5));
                assert!(waiting.count() <= 2, "too many results on their way");
                let mut saved = frame.clone();
                saved["type"] = json!("queue.saved");
                saved.as_object_mut().unwrap().remove("occurredAt");
                if let Some(stuck) = &mut seen.stuck {
                    stuck.insert(text("runId"), saved);
                    return;
                }
                // Some receipts never arrive, and some only after the result was sent once more.
                match seen.results.len() % 13 {
                    5 if first => seen.lost += 1,
                    9 if first => self.send(seconds(7), saved),
                    _ => self.send(60 * MS, saved),
                }
            }
            "workspace.detach" => seen.count("control"),
            "queue.reply" => {
                let asked = seen.asked.remove(&text("requestId"));
                let (kind, waiting) = asked.expect("nobody has asked");
                seen.count(kind);
                let _ = waiting.send(frame.clone());
            }
            other => panic!("unexpected {other}"),
        }
    }

    /// A phone asks for something. It waits as long as the controller does.
    async fn call(
        self: &Arc<Self>,
        kind: &'static str,
        (site, area): (usize, &str),
        op: Value,
    ) -> Option<Value> {
        let begun = Instant::now();
        let (answered, answer) = oneshot::channel();
        {
            let mut seen = self.seen();
            seen.admitted.retain(|at| *at + MINUTE > begun);
            if kind == "read" && self.gate {
                if seen.admitted.len() >= 28 {
                    return None;
                }
                seen.admitted.push_back(begun);
            }
            let chat = (format!("binding-{site}"), area.to_owned());
            let mut asked = request(&seen.chats.get(&chat)?.0, op);
            asked["browserId"] = json!(format!("viewer-{site}-{area:0>10}"));
            let id = asked["requestId"].as_str().unwrap().to_owned();
            seen.asked.insert(id, (kind, answered));
            self.send(Duration::ZERO, asked);
        }
        let reply = timeout(seconds(17), answer).await;
        let mut seen = self.seen();
        let Ok(Ok(reply)) = reply else {
            *seen.unanswered.entry(kind).or_default() += 1;
            return None;
        };
        let took = begun.elapsed();
        seen.answers.entry(kind).or_default().push(took);
        Some(reply)
    }

    /// One phone looks at a chat again and again. It does not even wait for the answers.
    async fn look(self: Arc<Self>, chat: (usize, &'static str), every: Duration) {
        loop {
            sleep(every).await;
            let world = self.clone();
            let look = json!({"op":"read"});
            tokio::spawn(async move { world.call("read", chat, look).await });
        }
    }

    /// Another one adds a message to B, edits it and removes it, again and again.
    async fn edit(self: Arc<Self>) {
        let target = self.target(1, Area::Parallel);
        let office = &self.app.office;
        let reg = office.registration(&self.app.store, self.ids[1]).await;
        let scope = reg.unwrap().fixture_report_scope(target);
        let queue = public_queue(&scope, target.queue_id);
        let change = async |op: Value| {
            let reply = self.call("write", (1, "parallel"), op).await?;
            (reply["code"] == "").then(|| reply["queue"].clone())
        };
        loop {
            sleep(seconds(10)).await;
            let submit = json!({"op":"submit","queueId":queue,"submissionId":Uuid::new_v4(),
                "draftRevision":1,"prompt":"first"});
            let Some(saved) = change(submit).await else {
                continue;
            };
            let item = &saved["receipt"]["itemId"];
            for (op, revision) in [("begin", 1), ("save", 2), ("remove", 3)] {
                let mut next =
                    json!({"op":op,"queueId":queue,"itemId":item,"itemRevision":revision});
                if op == "save" {
                    next["prompt"] = json!("second");
                }
                change(next).await;
            }
        }
    }

    /// Somebody presses stop in B. There is nothing to stop, and the answer says so.
    async fn stop(self: Arc<Self>) {
        loop {
            sleep(seconds(5)).await;
            let stop = json!({"op":"stop","runId":Uuid::new_v4(),"queueVersion":1,"queueId":"-"});
            if let Some(reply) = self.call("control", (1, "main"), stop).await {
                assert_eq!(reply["code"], "QUEUE_CONFLICT");
            }
        }
    }

    /// Open every directory on a new connection.
    async fn connect(self: &Arc<Self>, name: &str) -> Connection {
        let mut greeting = hello(name);
        greeting["frameBudget"] = self.seen().left();
        let greeting = Negotiated::from_hello(greeting.to_string().as_bytes()).unwrap();
        let count = greeting.budget;
        assert!(count.is_some());
        let office = &self.app.office;
        let identity = Identity::read(&*office.session.write().await).unwrap();
        let link = Arc::new(Link::new(identity, greeting));
        let plan = office.hub.plan.clone();
        plan.resume(link.login(), count, Times::default());
        let (exit, lines) = lines();
        let work = [
            tokio::spawn(async move { match plan.run().await {} }),
            tokio::spawn(self.clone().write(lines)),
        ];
        let line = Line {
            app: self.app.clone(),
            link: link.clone(),
            exit,
        };
        let mut tasks = Tasks::new();
        for id in &self.ids {
            line.open(*id, &mut tasks).await;
        }
        Connection { link, tasks, work }
    }

    async fn write(self: Arc<Self>, mut lines: Lines) {
        while let Some(decide) = lines.next().await {
            if let Some(frame) = decide() {
                let wire = *self.wire.lock().unwrap();
                sleep(wire).await;
                let world = self.clone();
                tokio::spawn(async move {
                    sleep(WAY).await;
                    world.arrive(&frame);
                });
            }
        }
    }

    /// The connection breaks. Returns what the phones had asked for and will never hear about.
    async fn lose(&self, mut connection: Connection) -> Vec<&'static str> {
        connection.link.end();
        self.app.office.hub.board.clear();
        while connection.tasks.join_next().await.is_some() {}
        connection.work.iter().for_each(JoinHandle::abort);
        let mut seen = self.seen();
        seen.air.clear();
        seen.asked.drain().map(|(_, (kind, _))| kind).collect()
    }
}

struct Connection {
    link: Arc<Link>,
    tasks: Tasks,
    work: [JoinHandle<()>; 2],
}

/// Many results of A are waiting when the connection opens. Three phones look at their chats all the time, one of them edits
/// messages of B, and somebody presses stop in B every few seconds. For a while the network is slow, and once the connection
/// breaks. The controller never hangs up, no registration runs out, no change is lost, and every result arrives.
async fn backlog(gate: bool, each: usize) {
    let root = tempfile::tempdir().unwrap();
    let world = World::new(root.path(), 3, gate).await;
    let app = &world.app;
    world.finish(each).await;
    // The messages that are edited must not start.
    let version = world.queue(1, Area::Parallel).version;
    let pause = QueueAction::Pause { version };
    let edited = world.target(1, Area::Parallel);
    app.runtimes
        .change_queue(&app.store, edited, pause)
        .unwrap();

    tokio::time::pause();
    let begun = Instant::now();
    let first = world.connect("a").await;
    sleep(seconds(1)).await;
    let people = [
        tokio::spawn(world.clone().look((0, "main"), 1500 * MS)),
        tokio::spawn(world.clone().look((0, "parallel"), 1500 * MS)),
        tokio::spawn(world.clone().look((2, "main"), 1000 * MS)),
        tokio::spawn(world.clone().edit()),
        tokio::spawn(world.clone().stop()),
    ];
    sleep(seconds(20)).await;
    *world.wire.lock().unwrap() = 300 * MS;
    sleep(seconds(25)).await;
    *world.wire.lock().unwrap() = MS;
    sleep(seconds(5)).await;
    let before = world.missing();
    assert!((1..2 * each).contains(&before), "{before}");
    let broken = world.lose(first).await;
    sleep(seconds(2)).await;
    let second = world.connect("b").await;
    while world.missing() > 0 {
        assert!(begun.elapsed() < seconds(700), "{} left", world.missing());
        sleep(seconds(10)).await;
    }
    // It becomes quiet, and everybody stays registered.
    sleep(seconds(100)).await;
    people.iter().for_each(JoinHandle::abort);
    for (chat, (_, at)) in &world.seen().chats {
        assert!(at.elapsed() < seconds(30) + LATE, "{chat:?}");
    }
    world.lose(second).await;

    let seen = world.seen();
    assert_eq!(seen.results.len(), 2 * each);
    let again: usize = seen.results.values().map(|times| times - 1).sum();
    assert!(seen.lost >= each / 10 && (seen.lost..each).contains(&again));
    assert!(seen.silence < seconds(30) + LATE, "{:?}", seen.silence);
    // Nobody has used more than its part, and all together stay below the limit.
    for (kinds, most) in [
        (&["control"][..], 40),
        (&["registration", "status"], 120),
        (&["write"], 30),
        (&["read"], 30),
        (&["result"], 60),
        (
            &[
                "control",
                "registration",
                "status",
                "write",
                "read",
                "result",
            ],
            220,
        ),
    ] {
        let peak = seen.peak(kinds);
        assert!((1..=most).contains(&peak), "{kinds:?} {peak}");
    }
    // Neither a stop nor a change waits for its turn. While the network is slow, a stop has to wait for the frame that is
    // just being written, and a change also for a stop and the renewals of all six areas.
    for (kind, most) in [("control", 1), ("write", 3)] {
        let slowest = seen.answers[kind].iter().max().unwrap();
        assert!(*slowest < seconds(most), "{kind} {slowest:?}");
        let unanswered = seen.unanswered.get(kind).copied().unwrap_or(0);
        let broken = broken.iter().filter(|broken| **broken == kind).count();
        // On the new connection the first question may still name the old one.
        assert!(unanswered <= broken + 1, "{kind}: {unanswered}");
    }
    let looks = &seen.answers["read"];
    let slowest = looks.iter().max().unwrap();
    assert!(looks.len() > 80, "{}", looks.len());
    assert!(*slowest < seconds(if gate { 1 } else { 17 }), "{slowest:?}");
}

#[tokio::test]
async fn a_backlog_leaves_room_for_everything_else() {
    backlog(true, 150).await;
}

/// An earlier controller passes on every look. As many as possible are answered, and nobody else notices anything.
#[tokio::test]
async fn a_flood_of_looks_changes_nothing_for_the_others() {
    backlog(false, 40).await;
}

/// The controller cannot save anything for a while. Then only so many results are said again and again, and the others wait.
/// The first one that it has saved makes room for another at once, and in the end none is missing.
#[tokio::test]
async fn a_saved_result_makes_room_for_the_next_one() {
    let root = tempfile::tempdir().unwrap();
    let world = World::new(root.path(), 1, true).await;
    world.finish(10).await;
    world.seen().stuck = Some(HashMap::new());
    tokio::time::pause();
    let connection = world.connect("a").await;
    // Every place is taken. For a while nothing has to be repeated, and no chat registers again.
    let plan = &world.app.office.hub.plan;
    let calm = || {
        let later = Instant::now() + 2 * LATE;
        let seen = world.seen();
        let mut words = seen.chats.values().map(|(_, at)| *at);
        plan.due(world.ids[0], Uuid::nil()) > later && words.all(|at| at + seconds(30) > later)
    };
    let found = async {
        while !calm() {
            sleep(seconds(1)).await;
        }
    };
    timeout(30 * MINUTE, found).await.expect("never full");
    let known = || world.seen().results.len();
    assert_eq!(known(), 16);
    let receipt = world.seen().stuck.take().unwrap().into_values().next();
    world.send(Duration::ZERO, receipt.unwrap());
    sleep(LATE).await;
    assert!(known() > 16);
    let saving = Instant::now();
    while world.missing() > 0 {
        assert!(saving.elapsed() < 2 * MINUTE, "{} left", world.missing());
        sleep(seconds(1)).await;
    }
    assert_eq!(known(), 20);
    world.lose(connection).await;
}

/// More directories are granted than the controller's count has room for. Those that are open stay registered. As long as
/// others wait, every area is renewed when 30 of its 90 seconds are left, and not earlier. The others get what that leaves.
#[tokio::test]
async fn only_as_many_directories_open_as_can_be_kept() {
    let root = tempfile::tempdir().unwrap();
    let world = World::new(root.path(), 20, true).await;
    tokio::time::pause();
    let connection = world.connect("a").await;
    let open = || world.seen().chats.len() / 2;
    sleep(LATE).await;
    assert_eq!(open(), 12);
    // After a minute the openings do not count any more. The last place depends on how close the renewals follow each other.
    let full = 14..=15;
    sleep(seconds(600)).await;
    assert!(full.contains(&open()), "{}", open());
    let named = |site: &usize| format!("binding-{site}");
    let is_open = |site: &usize| {
        let chat = (named(site), "main".to_owned());
        world.seen().chats.contains_key(&chat)
    };
    // The window names those that still wait for a place, and calls none of them online.
    let shown = json!(world.app.office.snapshot().await.presence);
    let [online, waiting] = ["online", "waiting"].map(|area| json!({"main":area,"parallel":area}));
    for site in 0..20 {
        let right = if is_open(&site) { &online } else { &waiting };
        assert_eq!(&shown[world.ids[site].to_string()], right, "{site}");
    }
    // Four of them are closed on this computer, and others take their places.
    let closed: Vec<_> = (0..20).filter(is_open).take(4).collect();
    for site in &closed {
        let (store, runtimes) = (&world.app.store, &world.app.runtimes);
        let id = world.ids[*site];
        runtimes.begin_close(store, id, CloseKind::Close).unwrap();
    }
    sleep(seconds(6)).await;
    let gone: Vec<_> = closed.iter().map(named).collect();
    world.seen().chats.retain(|chat, _| !gone.contains(&chat.0));
    sleep(seconds(100)).await;
    assert!(full.contains(&open()), "{}", open());
    {
        let seen = world.seen();
        let since = seen.chats.values().map(|(_, at)| at.elapsed());
        let silence = since.fold(seen.silence, Duration::max);
        assert!(silence < seconds(60) + LATE, "{silence:?}");
        assert!(seen.peak(&["registration", "status"]) <= 60);
    }
    world.lose(connection).await;
}
