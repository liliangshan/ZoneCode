//! The rules by themselves, with a clock that only moves when everybody waits. `hub/tests/backlog.rs` follows whole
//! directories through several minutes of it.
use super::*;
use tokio::time::{advance, sleep, timeout};

const MS: Duration = Duration::from_millis(1);
const WINDOW: Duration = Duration::from_millis(60_500);

fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn count(remaining: u64, next: u64, rest: u64) -> FrameBudgetSnapshot {
    FrameBudgetSnapshot::read(
        serde_json::json!({"windowMs":60000,"limit":240,"remaining":remaining,
        "nextAvailableInMs":next,"fullyReleasedInMs":rest}),
    )
    .unwrap()
}

fn begin(count: Option<FrameBudgetSnapshot>) -> Arc<Scheduler> {
    let plan = Arc::new(Scheduler::default());
    plan.resume("login", count, Times::default());
    let giving = plan.clone();
    tokio::spawn(async move { giving.run().await });
    plan
}

fn fresh() -> Arc<Scheduler> {
    begin(Some(count(240, 0, 0)))
}

/// Say something as often as that is possible without waiting.
async fn rush(plan: &Arc<Scheduler>, ask: Ask) -> usize {
    let mut said = 0;
    while let Ok(turn) = timeout(MS, plan.turn(ask)).await {
        turn.spend();
        said += 1;
    }
    said
}

/// How long somebody waits for a turn.
async fn wait(plan: &Arc<Scheduler>, ask: Ask) -> Duration {
    let begun = Instant::now();
    plan.turn(ask).await.spend();
    begun.elapsed()
}

/// What the three projects have agreed on.
fn contract() -> serde_json::Value {
    let sample = include_str!("../../../../tests/remote-owner/remote-office-v1.json");
    serde_json::from_str::<serde_json::Value>(sample).unwrap()["budget"].take()
}

/// D22. Every case of the common sample, from a full window to no usable count at all.
#[tokio::test(start_paused = true)]
async fn the_agreed_numbers_are_kept() {
    let agreed = contract();
    let window = Times::default().window.as_millis() as u64;
    assert_eq!(agreed["localWindowMs"], window);
    assert_eq!(agreed["localLimit"], TOTAL);
    assert_eq!(
        (&agreed["projectInFlight"], &agreed["hostInFlight"]),
        (&EACH.into(), &ALL.into())
    );
    let names = [
        "control",
        "registration",
        "mutationReply",
        "readReply",
        "sync",
    ];
    for (name, share) in names.iter().zip(SHARES) {
        assert_eq!(agreed["classes"][*name], share, "{name}");
    }
    assert_eq!(SHARES.iter().sum::<usize>(), TOTAL);
    for case in agreed["cases"].as_array().unwrap() {
        let plan = Scheduler::default();
        plan.resume("login", Some(count(240, 0, 0)), Times::default());
        for _ in 0..case["localUsed"].as_u64().unwrap_or(0) {
            let sent = (Instant::now(), Kind::Sync);
            plan.lock().budget.sent.push_back(sent);
        }
        advance(MS).await;
        let seen = FrameBudgetSnapshot::read(case["snapshot"].clone());
        plan.resume("login", seen, Times::default());
        let state = plan.lock();
        let (now, budget) = (Instant::now(), &state.budget);
        let left = match budget.count {
            Count::Known { limit, .. } => {
                limit.saturating_sub(budget.missing(now) + budget.sent.len())
            }
            Count::Unknown => 0,
        };
        assert_eq!(case["allow"], left, "{}", case["id"]);
        let kinds = Kind::ALL.iter().map(|kind| budget.free(*kind, now));
        assert!(kinds.max().unwrap() <= left, "{}", case["id"]);
        if left == 0 {
            // It is not of use before the controller has said more.
            assert!(!state.is_ready(now));
            let unknown = matches!(budget.count, Count::Unknown);
            assert_eq!(state.doubt(now).is_some(), unknown);
        }
    }
}

/// Something that needs a registration right now.
fn urgent() -> Ask {
    Ask::Registration(Instant::now())
}

/// What one kind has used up is missing nowhere else. Its frames come back one by one, a whole window after each was sent.
#[tokio::test(start_paused = true)]
async fn each_kind_has_its_own_part_of_a_window() {
    let plan = fresh();
    let begun = Instant::now();
    assert_eq!(rush(&plan, Ask::Read(1)).await, 30);
    advance(seconds(10)).await;
    assert_eq!(rush(&plan, Ask::Write).await, 30);
    assert_eq!(rush(&plan, urgent()).await, 60);
    assert_eq!(rush(&plan, Ask::Control).await, 40);
    // Nobody could use more than that, and nothing was given back meanwhile.
    for ask in [Ask::Read(2), Ask::Write, urgent(), Ask::Control] {
        assert_eq!(rush(&plan, ask).await, 0, "{ask:?}");
    }
    let waited = wait(&plan, Ask::Read(1)).await;
    assert!(
        waited > seconds(40) && begun.elapsed() >= WINDOW && begun.elapsed() < WINDOW + 40 * MS
    );
    assert_eq!(rush(&plan, Ask::Read(1)).await, 29);
    assert_eq!(rush(&plan, Ask::Write).await, 0);
}

/// D22. What the controller has counted limits everybody, whether this process knows those frames or not. The first one that
/// leaves its window is one frame and not the whole window.
#[tokio::test(start_paused = true)]
async fn the_count_of_the_controller_is_what_is_left() {
    let everything = async |plan: &Arc<Scheduler>| {
        let mut said = 0;
        for ask in [Ask::Control, urgent(), Ask::Write, Ask::Read(1)] {
            said += rush(plan, ask).await;
        }
        said
    };
    // 43 frames of an earlier run are still counted, so 177 are left of 220. The last kind takes what the others leave.
    let plan = begin(Some(count(197, 850, 59_200)));
    assert!(plan.is_ready());
    let news = |plan: &Arc<Scheduler>| plan.lock().budget.free(Kind::Sync, Instant::now());
    assert_eq!(everything(&plan).await, 160);
    assert_eq!(news(&plan), 17);
    advance(seconds(1)).await;
    assert_eq!(news(&plan), 18);
    advance(seconds(58)).await;
    assert_eq!(news(&plan), 18);
    advance(seconds(1)).await;
    assert_eq!(news(&plan), 60);
    // Nothing is left at all. The next frame is free after 20 seconds.
    let plan = begin(Some(count(0, 20_000, 58_000)));
    assert!(!plan.is_ready());
    assert_eq!(everything(&plan).await, 0);
    let begun = Instant::now();
    plan.ready().await;
    assert!(begun.elapsed() > seconds(57), "{:?}", begun.elapsed());
    assert_eq!(everything(&plan).await, 160);
}

/// Frames leave the window by themselves. That counts even if no directory is open and nobody has anything to say.
#[tokio::test(start_paused = true)]
async fn it_is_ready_again_without_anybody_asking() {
    // It is of no use if a directory cannot be registered, and neither if a stop cannot be answered.
    for (ask, used) in [(urgent(), 60), (Ask::Control, 40)] {
        let plan = fresh();
        let begun = Instant::now();
        assert_eq!(rush(&plan, ask).await, used);
        let seen = count(240 - used as u64, 60_000, 60_000);
        plan.resume("login", Some(seen), Times::default());
        assert!(!plan.is_ready());
        let ready = timeout(seconds(600), plan.ready()).await;
        assert!(ready.is_ok() && plan.is_ready());
        assert!(begun.elapsed() >= WINDOW && begun.elapsed() < WINDOW + 100 * MS);
    }
}

/// A count that is missing or impossible is not an unused one. Only a valid one ends that, however long it takes.
#[tokio::test(start_paused = true)]
async fn without_a_count_nothing_is_said() {
    let plan = begin(None);
    let asked = timeout(MS, plan.doubtful()).await;
    assert!(asked.is_ok() && !plan.is_ready());
    assert!(
        timeout(seconds(600), plan.turn(Ask::Control))
            .await
            .is_err()
    );
    plan.correct(count(100, 500, 9_000), Instant::now());
    assert!(plan.is_ready());
    // 140 frames are gone, so 80 of 220 are left. The most important kind can have its whole part of them.
    assert_eq!(rush(&plan, Ask::Control).await, 40);
}

/// A later count replaces the earlier one. Frames that this process has sent are in it already, except for those that it sent
/// after asking.
#[tokio::test(start_paused = true)]
async fn no_frame_is_counted_twice_and_none_is_forgotten() {
    let plan = begin(Some(count(120, 1_000, 50_000)));
    let left = |plan: &Arc<Scheduler>| {
        let state = plan.lock();
        TOTAL - state.budget.missing(Instant::now()) - state.budget.sent.len()
    };
    assert_eq!(left(&plan), 100);
    for _ in 0..10 {
        plan.turn(Ask::Write).await.spend();
    }
    assert_eq!(left(&plan), 90);
    advance(MS).await;
    let asked = Instant::now();
    plan.turn(Ask::Write).await.spend();
    advance(MS).await;
    // The controller has seen the first ten: 130 in all. It says nothing about the last one.
    plan.correct(count(110, 1_000, 50_000), asked);
    assert_eq!(left(&plan), 89);
    // A new connection of the same process: all eleven are in the count, and they still belong to their kind.
    advance(MS).await;
    plan.resume("login", Some(count(109, 900, 50_000)), Times::default());
    assert_eq!(left(&plan), 89);
    // The next one that leaves the controller's window may be one of them, so it says nothing about the others.
    advance(seconds(1)).await;
    assert_eq!(left(&plan), 89);
    assert_eq!(rush(&plan, Ask::Write).await, 19);
    // The controller reports less than what was certainly sent here. The stricter side counts.
    advance(MS).await;
    plan.resume("login", Some(count(240, 0, 0)), Times::default());
    assert_eq!(left(&plan), 190);
    assert_eq!(rush(&plan, Ask::Write).await, 0);
    // Another login has a window of its own.
    plan.resume("other", Some(count(240, 0, 0)), Times::default());
    assert_eq!(rush(&plan, Ask::Write).await, 30);
    // The controller has just let go of these, and here they still count for a moment. Its ten frames are ten others.
    advance(seconds(60) + 200 * MS).await;
    plan.resume("other", Some(count(230, 5_000, 50_000)), Times::default());
    assert_eq!(left(&plan), 180);
}

/// If only a few frames are left, they may all open directories, but for a part that is kept for a stop. Progress can never
/// use up what the others may need.
#[tokio::test(start_paused = true)]
async fn little_room_is_used_for_what_matters_most() {
    let news = Ask::News(Uuid::nil());
    // 30 frames are left. As parts of them, the more important kinds have 5, 8, 4 and 4.
    for (first, said) in [(urgent(), [25, 0, 0, 5]), (news, [9, 0, 0, 5])] {
        let plan = begin(Some(count(50, 30_000, 59_000)));
        let mut order = vec![rush(&plan, first).await];
        if said[0] == 9 {
            assert_eq!(rush(&plan, urgent()).await, 16);
        }
        for ask in [Ask::Write, news, Ask::Control] {
            order.push(rush(&plan, ask).await);
        }
        assert_eq!(order, said);
    }
}

/// The controller is asked again only if its count holds somebody back, and not before the next frame has left it.
#[tokio::test(start_paused = true)]
async fn the_controller_is_asked_only_when_it_helps() {
    let doubts = async |plan: &Arc<Scheduler>| timeout(seconds(30), plan.doubtful()).await.is_ok();
    let plan = begin(Some(count(20, 12_000, 59_000)));
    assert!(!doubts(&plan).await);
    let plan = begin(Some(count(20, 12_000, 59_000)));
    for viewer in 0..3 {
        let waiting = plan.clone();
        tokio::spawn(async move { waiting.turn(Ask::Read(viewer)).await.spend() });
    }
    let begun = Instant::now();
    assert!(doubts(&plan).await);
    assert_eq!(begun.elapsed().as_secs(), 12);
    plan.correct(count(200, 1_000, 40_000), begun);
    assert!(!doubts(&plan).await);
    // Its own frames are no reason to ask, and neither is a controller that allows less: it would only say the same again.
    let small = FrameBudgetSnapshot {
        limit: 100,
        remaining: 100,
        ..count(240, 0, 0)
    };
    for (seen, reads, writes) in [(count(200, 1_000, 59_000), 30, 30), (small, 30, 25)] {
        let plan = begin(Some(seen));
        assert_eq!(rush(&plan, Ask::Read(1)).await, reads);
        assert_eq!(rush(&plan, Ask::Write).await, writes);
        let waiting = plan.clone();
        tokio::spawn(async move { waiting.turn(Ask::Write).await.spend() });
        assert!(!doubts(&plan).await);
    }
}

/// Whoever ends first is registered first. An opening comes after that, but before a renewal that can still wait.
#[tokio::test(start_paused = true)]
async fn registrations_go_by_their_end() {
    let plan = begin(None);
    let (said, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let start = Instant::now();
    let asks = [
        ("opening", Ask::Opening(Uuid::new_v4())),
        ("late", Ask::Registration(start + seconds(60))),
        ("soon", Ask::Registration(start + seconds(20))),
        ("click", Ask::Registration(start + seconds(4))),
        ("sooner", Ask::Registration(start + seconds(10))),
    ];
    for (name, ask) in asks {
        let (plan, said) = (plan.clone(), said.clone());
        tokio::spawn(async move {
            let turn = plan.turn(ask).await;
            said.send(name).unwrap();
            for _ in 0..ask.size() {
                sleep(MS).await;
            }
            drop(turn);
        });
    }
    sleep(MS).await;
    plan.correct(count(240, 0, 0), start);
    let mut order = Vec::new();
    for _ in asks {
        order.push(heard.recv().await.unwrap());
    }
    assert_eq!(order, ["click", "sooner", "soon", "opening", "late"]);
}

/// Open directories. Returns their names.
async fn open(plan: &Arc<Scheduler>, number: u128) -> Vec<Uuid> {
    let ids: Vec<_> = (0..number).map(Uuid::from_u128).collect();
    for id in &ids {
        let mut opening = plan.turn(Ask::Opening(*id)).await;
        for _ in 0..3 {
            opening.part().spend();
        }
    }
    ids
}

/// A renewal that can still wait leaves room for every other area. In its last 30 seconds it goes ahead by itself.
#[tokio::test(start_paused = true)]
async fn a_renewal_goes_ahead_when_its_end_is_near() {
    let plan = fresh();
    open(&plan, 10).await;
    for _ in 0..15 {
        plan.turn(urgent()).await.spend();
    }
    // 15 frames are left for 20 areas.
    let end = Instant::now() + seconds(50);
    let waited = wait(&plan, Ask::Registration(end)).await;
    assert!(
        waited >= seconds(20) && waited < seconds(20) + 10 * MS,
        "{waited:?}"
    );
}

/// An opening waits until there is room for itself, for its own first renewal, and for that of every other area. It goes on
/// as soon as enough others have left.
#[tokio::test(start_paused = true)]
async fn an_opening_needs_room_for_everybody() {
    let plan = fresh();
    let new = Ask::Opening(Uuid::new_v4());
    for _ in 0..55 {
        plan.turn(urgent()).await.spend();
    }
    drop(plan.now(new).unwrap());
    plan.turn(urgent()).await.spend();
    assert!(plan.now(new).is_none());
    // 24 frames are left for the 24 areas of twelve directories.
    let plan = fresh();
    let ids = open(&plan, 12).await;
    let waiting = plan.clone();
    let waiting = tokio::spawn(async move { drop(waiting.turn(new).await) });
    for id in &ids[..3] {
        sleep(seconds(1)).await;
        assert!(!waiting.is_finished());
        plan.leave(*id);
    }
    sleep(MS).await;
    assert!(waiting.is_finished());
}

/// Directories that register both areas again and again, as `hub/projects.rs` does.
#[derive(Default)]
struct Kept {
    open: Mutex<usize>,
    /// The longest time between two registrations of an area.
    latest: Mutex<Duration>,
}
impl Kept {
    async fn keep(self: Arc<Self>, plan: Arc<Scheduler>) {
        let mut opening = plan.turn(Ask::Opening(Uuid::new_v4())).await;
        *self.open.lock().unwrap() += 1;
        for _ in 0..3 {
            opening.part().spend();
        }
        drop(opening);
        let areas = [(); 2].map(|()| async {
            loop {
                let since = Instant::now();
                sleep(seconds(30)).await;
                let ask = Ask::Registration(since + seconds(90));
                plan.turn(ask).await.spend();
                let mut latest = self.latest.lock().unwrap();
                *latest = (*latest).max(since.elapsed());
            }
        });
        futures_util::future::join_all(areas).await;
    }

    fn open(&self) -> usize {
        *self.open.lock().unwrap()
    }

    fn latest(&self) -> Duration {
        *self.latest.lock().unwrap()
    }
}

/// Every open directory can always be renewed in time, however many ask to be opened. The others wait until there is room.
#[tokio::test(start_paused = true)]
async fn nothing_is_opened_that_could_not_be_kept() {
    let (plan, kept) = (fresh(), Arc::new(Kept::default()));
    for _ in 0..30 {
        tokio::spawn(kept.clone().keep(plan.clone()));
    }
    for (wait, open) in [(1, 12), (1800, 14)] {
        sleep(seconds(wait)).await;
        assert_eq!(kept.open(), open);
    }
    assert!(kept.latest() <= seconds(60) + MS, "{:?}", kept.latest());
    assert!(plan.lock().budget.sent.len() <= SHARES[1]);
}

/// Renewals come as early as they can, but not while somebody waits to open a directory. Otherwise they would use up the room
/// that this needs, over and over. So another one opens within one window, until there are fourteen.
#[tokio::test(start_paused = true)]
async fn early_renewals_make_way_for_an_opening() {
    for others in 1..14 {
        let (plan, kept) = (fresh(), Arc::new(Kept::default()));
        let mut all = tokio::task::JoinSet::new();
        for _ in 0..others {
            all.spawn(kept.clone().keep(plan.clone()));
            sleep(seconds(3)).await;
        }
        sleep(seconds(300)).await;
        assert!(kept.latest() == seconds(30) || others > 8);
        all.spawn(kept.clone().keep(plan.clone()));
        sleep(WINDOW).await;
        assert_eq!(kept.open(), others + 1);
        sleep(seconds(300)).await;
        assert!(kept.latest() <= seconds(60) + MS, "{:?}", kept.latest());
    }
}

/// Viewers and directories take turns, however much one of them asks for. News goes before results, but after three of them
/// one result gets its turn.
#[tokio::test(start_paused = true)]
async fn whoever_waits_gets_a_turn() {
    let plan = begin(None);
    let ids = [1, 2, 3].map(Uuid::from_u128);
    let (said, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let ask = |name: String, ask: Ask| {
        let (plan, said) = (plan.clone(), said.clone());
        tokio::spawn(async move {
            plan.turn(ask).await.spend();
            said.send(name).unwrap();
        });
    };
    for (viewer, reads) in [("a", 5), ("b", 2), ("c", 1)] {
        for n in 1..=reads {
            ask(format!("{viewer}{n}"), Ask::read(viewer));
        }
        sleep(MS).await;
    }
    plan.correct(count(240, 0, 0), Instant::now());
    let mut order = Vec::new();
    for _ in 0..8 {
        order.push(heard.recv().await.unwrap());
    }
    assert_eq!(order, ["a1", "b1", "c1", "a2", "b2", "a3", "a4", "a5"]);
    // The burst is over, so there is a turn only now and then.
    assert_eq!(rush(&plan, Ask::News(ids[0])).await, BURST);
    for n in 1..=5 {
        ask(format!("news{n}"), Ask::News(ids[0]));
    }
    sleep(MS).await;
    ask("other".into(), Ask::News(ids[1]));
    for n in 1..=2 {
        ask(format!("result{n}"), Ask::Result(ids[2]));
    }
    order.clear();
    for _ in 0..8 {
        order.push(heard.recv().await.unwrap());
    }
    let turns = [
        "result1", "other", "news1", "news2", "result2", "news3", "news4", "news5",
    ];
    assert_eq!(order, turns);
    // The results of a directory have turns of their own, however much news it has.
    for earlier in [Ask::Result(ids[0]), Ask::Result(ids[1]), Ask::News(ids[0])] {
        wait(&plan, earlier).await;
    }
    ask("second".into(), Ask::Result(ids[1]));
    ask("first".into(), Ask::Result(ids[0]));
    assert_eq!(heard.recv().await.unwrap(), "first");
}

/// Many changes at once: the first ten go out immediately, and then there is one every 1.2 seconds. So the latest state of an
/// area never has to wait for a whole window.
#[tokio::test(start_paused = true)]
async fn news_never_waits_for_a_whole_window() {
    let plan = fresh();
    let news = Ask::News(Uuid::nil());
    let begun = Instant::now();
    assert_eq!(rush(&plan, news).await, 10);
    let mut longest = Duration::ZERO;
    for _ in 0..400 {
        longest = longest.max(wait(&plan, news).await);
    }
    assert!(longest <= WINDOW / 50 + MS, "{longest:?}");
    assert!(plan.lock().budget.taken()[Kind::Sync as usize] <= 60);
    assert!(begun.elapsed() <= seconds(490), "{:?}", begun.elapsed());
}

/// However many results there are, and even if each one is confirmed at once, they do not use up what news needs.
#[tokio::test(start_paused = true)]
async fn results_leave_room_for_news() {
    let plan = fresh();
    let busy = plan.clone();
    tokio::spawn(async move {
        loop {
            let run = Uuid::new_v4();
            let turn = busy.turn(Ask::Result(Uuid::nil())).await;
            turn.about(run).spend();
            busy.settled(run);
        }
    });
    let mut longest = Duration::ZERO;
    for _ in 0..100 {
        sleep(seconds(7)).await;
        longest = longest.max(wait(&plan, Ask::News(Uuid::nil())).await);
    }
    assert!(longest <= WINDOW / 50 + MS, "{longest:?}");
}

/// At most two results of a directory and eight of all are on their way. One that is not confirmed is sent again after longer
/// and longer pauses, and meanwhile its place is free for the next one.
#[tokio::test(start_paused = true)]
async fn results_are_on_their_way_in_small_numbers() {
    let plan = fresh();
    let ids: Vec<_> = (0..6).map(Uuid::from_u128).collect();
    let mut sent = Vec::new();
    for id in &ids {
        let mut mine = 0;
        while let Ok(turn) = timeout(MS, plan.turn(Ask::Result(*id))).await {
            let run = Uuid::new_v4();
            turn.about(run).spend();
            sent.push((*id, run));
            mine += 1;
        }
        assert!(mine <= EACH);
    }
    assert_eq!(sent.len(), ALL);
    // One is confirmed, and its place is free at once, also for another directory that has been waiting.
    let (waiting, last) = (plan.clone(), Ask::Result(ids[5]));
    let waiting = tokio::spawn(async move { waiting.turn(last).await });
    sleep(MS).await;
    assert!(!waiting.is_finished());
    plan.settled(sent[0].1);
    let turn = timeout(MS, waiting).await.unwrap().unwrap();
    // Giving it back costs nothing.
    drop(turn);
    let turn = timeout(MS, plan.turn(last)).await.unwrap();
    let kept = Uuid::new_v4();
    turn.about(kept).spend();
    let (project, run) = sent[1];
    let mut pauses = Vec::new();
    for _ in 0..7 {
        let since = Instant::now();
        let again = plan.due(project, run);
        pauses.push(again.duration_since(since).as_secs_f64());
        sleep_until(again).await;
        plan.turn(Ask::Result(project)).await.about(run).spend();
        assert!(plan.due(project, run) > Instant::now());
    }
    // The first look came a moment after sending. Chance makes every pause a little longer, so that many computers that have
    // lost their connection together do not go on together.
    let least = [5.0, 10.0, 20.0, 40.0, 60.0, 60.0, 60.0];
    for (pause, least) in pauses.iter().zip(least) {
        assert!(
            (least - 0.1..=least * 1.25 + 0.1).contains(pause),
            "{pauses:?}"
        );
    }
    let mut longer = pauses.iter().zip(least).skip(1);
    assert!(longer.any(|(pause, least)| *pause > least * 1.01));
    // Another connection does not start the pause again. Only the place is free.
    let before = plan.due(project, run);
    plan.resume("login", Some(count(240, 0, 0)), Times::default());
    assert_eq!(plan.due(project, run), before);
    assert_eq!(plan.lock().window.in_air(Instant::now(), None), 0);
    plan.forget(project);
    assert!(plan.due(project, run) <= Instant::now());
    assert!(plan.lock().window.0.contains_key(&kept));
}

/// If nothing is ever confirmed, only a few results are tried over and over, and the memory for them stays small.
#[tokio::test(start_paused = true)]
async fn unconfirmed_results_do_not_pile_up() {
    let plan = fresh();
    let project = Uuid::new_v4();
    let runs: Vec<_> = (0..100).map(|_| Uuid::new_v4()).collect();
    let end = Instant::now() + seconds(1200);
    while Instant::now() < end {
        let due = runs.iter().map(|run| (plan.due(project, *run), *run));
        let next = due.clone().find(|(at, _)| *at <= Instant::now());
        let Some((_, run)) = next else {
            sleep_until(due.map(|(at, _)| at).min().unwrap()).await;
            continue;
        };
        let turn = plan.turn(Ask::Result(project)).await;
        turn.about(run).spend();
        assert!(plan.lock().window.0.len() <= OPEN);
    }
    {
        let state = plan.lock();
        assert_eq!(state.window.0.len(), OPEN);
        assert!(state.window.0.values().all(|t| t.count > 10));
    }
    // Another directory is not held up by that.
    assert!(plan.due(Uuid::new_v4(), Uuid::new_v4()) <= Instant::now());
    // One that is due again goes before a new one, even if its turn takes a while.
    sleep(seconds(80)).await;
    for run in runs {
        let known = plan.lock().window.0.contains_key(&run);
        assert_eq!(plan.due(project, run) <= Instant::now(), known);
    }
    // Nobody confirms them any more, so a later connection forgets about them.
    sleep(seconds(600)).await;
    plan.resume("login", Some(count(240, 0, 0)), Times::default());
    assert!(plan.lock().window.0.is_empty());
}

/// A turn that nobody uses goes back, and one of an earlier connection is worth nothing.
#[tokio::test(start_paused = true)]
async fn turns_come_back() {
    let plan = fresh();
    // All who fit in go on together. Nobody has to wait until another one has used its turn.
    let all = futures_util::future::join_all((0..30).map(|_| plan.turn(Ask::Write)));
    let held = timeout(MS, all).await.unwrap();
    assert!(plan.now(Ask::Write).is_none());
    drop(held);
    assert!(plan.now(Ask::Write).is_some());
    // An opening that failed after its first frame.
    let project = Uuid::new_v4();
    let mut opening = plan.turn(Ask::Opening(project)).await;
    opening.part().spend();
    assert_eq!(plan.lock().budget.taken()[1], 3);
    drop(opening);
    plan.leave(project);
    {
        let state = plan.lock();
        assert_eq!(state.budget.taken()[1], 1);
        assert!(state.open.is_empty());
    }
    // A result takes its place with its turn, and not only when it is written.
    let mut held = Vec::new();
    for id in (0..ALL / EACH).map(|n| Uuid::from_u128(n as u128)) {
        for _ in 0..EACH {
            held.push(plan.now(Ask::Result(id)).unwrap());
        }
        assert!(plan.now(Ask::Result(id)).is_none());
    }
    assert!(plan.now(Ask::Result(project)).is_none());
    drop(held);
    let late = [
        plan.turn(Ask::Write).await,
        plan.turn(Ask::Result(project)).await,
        plan.turn(Ask::Opening(project)).await,
    ];
    plan.resume("login", Some(count(239, 9, 9)), Times::default());
    let [write, result, opening] = late;
    write.spend();
    drop((result, opening));
    {
        let state = plan.lock();
        assert_eq!((state.budget.held, state.budget.sent.len()), ([0; 5], 1));
        assert!(state.results.is_empty() && state.open.is_empty());
    }
    // Whoever still waits for the earlier connection gets nothing from this one.
    let plan = begin(None);
    let waiting = plan.clone();
    let waiting = tokio::spawn(async move { waiting.turn(Ask::Write).await.spend() });
    sleep(MS).await;
    plan.resume("login", Some(count(240, 0, 0)), Times::default());
    sleep(seconds(1)).await;
    assert!(!waiting.is_finished() && plan.lock().budget.sent.is_empty());
}

/// Nobody who asks right now gets ahead of those who have been waiting.
#[tokio::test(start_paused = true)]
async fn nobody_jumps_the_line() {
    let plan = fresh();
    rush(&plan, Ask::Write).await;
    let first = plan.clone();
    let first = tokio::spawn(async move { first.turn(Ask::Write).await.spend() });
    sleep(WINDOW).await;
    assert!(first.is_finished());
    let waiting = plan.turn(Ask::Write);
    let mut waiting = std::pin::pin!(waiting);
    // It has asked, but nobody has looked yet.
    assert!(futures_util::FutureExt::now_or_never(waiting.as_mut()).is_none());
    assert!(plan.now(Ask::Write).is_none());
    waiting.await.spend();
    // Somebody who has gone is not in the way, and neither is somebody who waits for something else.
    for (ask, stays) in [(Ask::Write, false), (Ask::Read(1), true)] {
        let mut other = Box::pin(plan.turn(ask));
        assert!(futures_util::FutureExt::now_or_never(other.as_mut()).is_none());
        let _other = stays.then_some(other);
        assert!(plan.now(Ask::Write).is_some(), "{ask:?}");
    }
    // The window also goes on while nobody waits and nothing happens.
    while let Some(turn) = plan.now(Ask::Write) {
        turn.spend();
    }
    sleep(MS).await;
    advance(WINDOW + MS).await;
    assert!(plan.now(Ask::Write).is_some());
}

/// A connection begins with what is true by then, and whoever waits for that finds out.
#[tokio::test(start_paused = true)]
async fn a_connection_begins_with_the_present() {
    let plan = Arc::new(Scheduler::default());
    let waiting = plan.clone();
    let waiting = tokio::spawn(async move { waiting.ready().await });
    sleep(MS).await;
    assert!(!waiting.is_finished());
    let times = Times {
        window: seconds(10),
        ..Times::default()
    };
    plan.resume("login", Some(count(240, 0, 0)), times);
    sleep(MS).await;
    assert!(waiting.is_finished());
    let use_up = || {
        while let Some(turn) = plan.now(urgent()) {
            turn.spend();
        }
        assert!(!plan.is_ready());
    };
    use_up();
    // The computer sleeps meanwhile, so nobody looks at the window.
    advance(seconds(10)).await;
    plan.resume("login", Some(count(240, 0, 0)), times);
    assert!(plan.is_ready());
    // From here on its own window counts.
    use_up();
    assert!(timeout(seconds(10) + MS, plan.ready()).await.is_ok());
}
