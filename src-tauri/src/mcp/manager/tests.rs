//! Real service processes. The service itself records every call that reached it.
use super::super::{
    PREFIX,
    catalog::Catalog,
    manage::tests::{Desk, desk},
};
use super::*;
use std::fs;
use tokio::sync::oneshot;

const WAIT: Duration = Duration::from_secs(10);

/// One saved service with five tools. Saving started it once and called nothing.
async fn saved() -> (Desk, Manager) {
    let d = desk();
    let content = d.content("calls", json!({"DB_PASSWORD":"fixture-pass"}));
    d.save("db", content, None, false).await.unwrap();
    assert_eq!((d.starts().len(), calls(&d)), (1, vec![]));
    (d, Manager::default())
}

fn calls(d: &Desk) -> Vec<String> {
    fs::read_to_string(d.root.join("starts.calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn target(d: &Desk, tool: &str) -> Target {
    let catalog = Catalog::load(&d.store, d.project, None, None);
    let name = format!("{PREFIX}db__{tool}");
    catalog.find(&name).unwrap().target.clone()
}

struct Running {
    flight: Arc<Flight>,
    cancel: watch::Sender<bool>,
    outcome: oneshot::Receiver<Outcome>,
    /// Every change between waiting for a free place and running.
    waits: Arc<std::sync::Mutex<Vec<bool>>>,
}

fn start(d: &Desk, manager: &Manager, target: Target, live: bool) -> Option<Running> {
    start_in(d, manager, target, live, 0)
}

fn start_in(
    d: &Desk,
    manager: &Manager,
    target: Target,
    live: bool,
    conversation: u64,
) -> Option<Running> {
    let (cancel, cancelled) = watch::channel(false);
    let flight = Arc::new(Flight::default());
    let (send, outcome) = oneshot::channel();
    let waits = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = waits.clone();
    let call = Call {
        id: "toolu_1".into(),
        flight: flight.clone(),
        conversation: (Uuid::nil(), conversation),
        store: d.store.clone(),
        project: d.project,
        area: Area::Main,
        target,
        arguments: json!({"id":5}),
        setting: Setting {
            program: d.setting.program.clone(),
        },
        live: Box::new(move || live),
        waiting: Box::new(move |on| seen.lock().unwrap().push(on)),
    };
    manager
        .submit(call, cancelled, move |outcome| async move {
            let _ = send.send(outcome);
        })
        .then_some(Running {
            flight,
            cancel,
            outcome,
            waits,
        })
}

/// Calls on record, as another run of the app would find them.
fn recorded(d: &Desk) -> Vec<String> {
    let path = d.root.join("work/.LLSOAI/zonecode-mcp/calls.json");
    let Ok(data) = fs::read(path) else {
        return Vec::new();
    };
    assert!(!String::from_utf8_lossy(&data).contains("arguments"));
    let rows: Vec<receipts::Receipt> = serde_json::from_slice(&data).unwrap();
    rows.into_iter().map(|row| row.tool).collect()
}

async fn run(d: &Desk, manager: &Manager, target: Target) -> Outcome {
    let running = start(d, manager, target, true).unwrap();
    let outcome = tokio::time::timeout(WAIT, running.outcome).await;
    outcome.unwrap().unwrap()
}

/// Close idle instances, so that the next call starts one.
async fn renew(d: &Desk, manager: &Manager) {
    manager.close_project(d.project);
    until(|| d.gone()).await;
}

async fn until(check: impl Fn() -> bool) {
    let end = Instant::now() + WAIT;
    while !check() {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn not_run(outcome: Outcome, reason: &str) {
    let Outcome::NotRun(text) = &outcome else {
        panic!("{outcome:?}")
    };
    assert!(text.contains(reason), "{text}");
    assert!(!text.contains("fixture-pass"));
}

#[tokio::test]
async fn external_stdio_is_tested_reopened_and_reused_without_private_node() {
    let mut d = desk();
    d.setting.program = None;
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/fixtures/mcp-service.py"
    );
    let manager = Manager::default();
    for (i, command) in ["python3", "/usr/bin/python3"].into_iter().enumerate() {
        let content = json!({"type":"stdio","command":command,
            "args":["-I",script,"calls",d.root.join("starts")],"env":{"PATH":"/usr/bin:/bin"}})
        .to_string();
        let revision = d.save("db", content.clone(), None, i > 0).await.unwrap();
        assert!(d.gone());
        let list = d.services.list(&d.store, d.project).unwrap();
        assert_eq!(list.rows[0].kind, "stdio");
        assert!(!serde_json::to_string(&list).unwrap().contains("python3"));
        assert_eq!(
            d.services.content(&d.store, d.project, "db").unwrap(),
            content
        );
        d.services
            .retest(
                &d.store,
                &d.setting,
                d.project,
                Uuid::new_v4(),
                &revision,
                "db",
                &|_| {},
            )
            .await
            .unwrap();
        assert!(d.gone());
        let before = d.starts().len();
        for _ in 0..2 {
            let result = run(&d, &manager, target(&d, "read")).await;
            assert_eq!(
                result,
                Outcome::Done(Output::text("got {\"id\": 5}".into(), false))
            );
        }
        assert_eq!(d.starts().len(), before + 1);
        assert!(manager.instances(d.project)[0].local);
        renew(&d, &manager).await;
    }
    let calls = calls(&d);
    assert_eq!(calls.len(), 4);
    for line in calls {
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap(),
            json!(["read", {"id":5}])
        );
    }
}

#[tokio::test]
async fn each_call_is_sent_once_and_its_service_ends() {
    let (d, manager) = saved().await;
    for (tool, failed, text) in [
        ("read", false, "got {\"id\": 5}"),
        ("write", true, "Tool execution failed.\ngot {\"id\": 5}"),
        ("refuse", true, "Tool execution failed.\nunknown table"),
    ] {
        let expected = Output::text(text.into(), failed);
        let outcome = run(&d, &manager, target(&d, tool)).await;
        assert_eq!(outcome, Outcome::Done(expected));
    }
    // It ended after taking the request, so nobody can say whether it did the work.
    let outcome = run(&d, &manager, target(&d, "crash")).await;
    assert_eq!(outcome, Outcome::Unknown);
    assert!(Outcome::Unknown.output().text.contains("Do not repeat it"));
    assert_eq!(calls(&d).len(), 4);
    // One instance served them all.
    assert_eq!(d.starts().len(), 2);
    until(|| d.gone()).await;
}

#[tokio::test]
async fn a_failed_check_sends_nothing() {
    let (d, manager) = saved().await;
    let read = target(&d, "read");
    let switch = |on: bool, tool: Option<&str>| {
        d.services
            .switch(&d.store, d.project, &d.revision(), "db", on, tool, false)
            .unwrap()
    };
    // Switched off after the model made its call: the service is not even started.
    for tool in [None, Some("read")] {
        switch(false, tool);
        not_run(run(&d, &manager, read.clone()).await, "switched off");
        switch(true, tool);
    }
    assert_eq!(d.starts().len(), 1);

    // The turn ended while the service was starting.
    let late = start(&d, &manager, read.clone(), false).unwrap();
    not_run(late.outcome.await.unwrap(), "cancelled");
    assert_eq!((d.starts().len(), calls(&d).len()), (2, 0));
    assert!(recorded(&d).is_empty());

    let flag = |name: &str| d.root.join("work").join(name);
    renew(&d, &manager).await;
    fs::write(flag("broken"), "").unwrap();
    let outcome = run(&d, &manager, read.clone()).await;
    not_run(outcome, "cannot start with [redacted]");
    fs::remove_file(flag("broken")).unwrap();

    renew(&d, &manager).await;
    // A different definition is not called with arguments made for the old one.
    fs::write(flag("changed"), "").unwrap();
    not_run(run(&d, &manager, read.clone()).await, "changed this tool");
    assert_eq!(calls(&d).len(), 0);
    let renewed = target(&d, "read");
    assert_ne!(renewed.saved, read.saved);
    not_run(run(&d, &manager, read).await, "switched off or changed");
    assert!(matches!(
        run(&d, &manager, renewed.clone()).await,
        Outcome::Done(_)
    ));
    assert_eq!(calls(&d).len(), 1);

    d.store.close_vault();
    not_run(run(&d, &manager, renewed).await, "locked");
    manager.close_project(d.project);
    until(|| d.gone()).await;
}

#[tokio::test]
async fn stopping_tells_unsent_from_unknown() {
    let (d, manager) = saved().await;
    let slow = d.root.join("work/slow");
    fs::write(&slow, "").unwrap();
    let first = start(&d, &manager, target(&d, "read"), true).unwrap();
    until(|| d.starts().len() == 2).await;
    first.cancel.send_replace(true);
    not_run(first.outcome.await.unwrap(), "cancelled");
    assert!(!first.flight.cancel() && recorded(&d).is_empty());
    assert_eq!(calls(&d).len(), 0);
    fs::remove_file(&slow).unwrap();

    let second = start(&d, &manager, target(&d, "hold"), true).unwrap();
    until(|| calls(&d).len() == 1).await;
    // On record before the service could see it, and the canceller knows at once.
    assert_eq!(recorded(&d), ["hold"]);
    assert!(second.flight.cancel());
    assert_eq!(second.outcome.await.unwrap(), Outcome::Unknown);
    assert_eq!(recorded(&d), ["hold"]);
    drop(second.cancel);
    until(|| d.gone()).await;

    // Quitting ends the process at once and refuses everything after it.
    let third = start(&d, &manager, target(&d, "hold"), true).unwrap();
    until(|| calls(&d).len() == 2).await;
    let began = Instant::now();
    manager.shutdown();
    assert!(began.elapsed() < Duration::from_secs(2));
    assert!(d.gone());
    assert_eq!(third.outcome.await.unwrap(), Outcome::Unknown);
    assert!(start(&d, &manager, target(&d, "read"), true).is_none());
    manager.shutdown();
}

fn alive(d: &Desk) -> usize {
    use super::super::stdio::tests::members;
    d.starts().iter().filter(|pid| members(**pid) > 0).count()
}

#[tokio::test]
async fn callers_share_one_start_and_run_in_order() {
    let (d, manager) = saved().await;
    let slow = d.root.join("work/slow");
    fs::write(&slow, "").unwrap();
    let read = target(&d, "read");
    let mut all: Vec<_> = (0..11)
        .map(|_| start(&d, &manager, read.clone(), true).unwrap())
        .collect();
    until(|| d.starts().len() == 2).await;
    // The one that caused the start gives up. The start goes on for the others.
    let first = all.remove(0);
    first.cancel.send_replace(true);
    not_run(first.outcome.await.unwrap(), "cancelled");
    fs::remove_file(&slow).unwrap();
    for one in all {
        assert!(matches!(one.outcome.await.unwrap(), Outcome::Done(_)));
    }
    assert_eq!((d.starts().len(), calls(&d).len()), (2, 10));

    // A failed start is not repeated for everybody who waited for it.
    renew(&d, &manager).await;
    fs::write(&slow, "").unwrap();
    fs::write(d.root.join("work/broken"), "").unwrap();
    let all: Vec<_> = (0..5)
        .map(|_| start(&d, &manager, read.clone(), true).unwrap())
        .collect();
    until(|| d.starts().len() == 3).await;
    fs::remove_file(&slow).unwrap();
    for one in all {
        not_run(one.outcome.await.unwrap(), "cannot start");
    }
    assert_eq!((d.starts().len(), calls(&d).len()), (3, 10));
}

#[tokio::test]
async fn idle_instances_end_after_thirty_minutes() {
    let (d, manager) = saved().await;
    let read = target(&d, "read");
    let again = async || {
        let outcome = run(&d, &manager, read.clone()).await;
        assert!(matches!(outcome, Outcome::Done(_)));
        d.starts().len()
    };
    let sweep = async || {
        let pool = manager.pool.clone();
        let host = locked(&manager.host).clone().unwrap();
        host.spawn(async move { pool.sweep() }).await.unwrap();
    };
    assert_eq!(again().await, 2);
    manager
        .pool
        .age(Duration::from_secs(29 * 60 + 59) - Duration::from_millis(900));
    sweep().await;
    assert_eq!(manager.pool.count(), 1);
    // Used again, so the time starts over.
    assert_eq!(again().await, 2);
    manager.pool.age(Duration::from_secs(29 * 60));
    sweep().await;
    assert_eq!(alive(&d), 1);
    manager.pool.age(Duration::from_secs(60));
    sweep().await;
    assert_eq!(manager.pool.count(), 0);
    until(|| d.gone()).await;
    assert_eq!(again().await, 3);

    // Expired but not swept yet: not used any more either.
    manager.pool.age(super::super::pool::IDLE);
    assert_eq!(again().await, 4);
    // Asleep for a while, and the process has stopped answering meanwhile.
    fs::write(d.root.join("work/mute"), "").unwrap();
    manager.pool.age(Duration::from_secs(120));
    assert_eq!(again().await, 5);
    // Gone while idle.
    let last = d.starts()[4].to_string();
    let killed = std::process::Command::new("/bin/kill")
        .args(["-9", &last])
        .status();
    assert!(killed.unwrap().success());
    tokio::time::sleep(Duration::from_millis(200)).await;
    sweep().await;
    until(|| d.gone()).await;
    assert_eq!(again().await, 6);

    // Sweeping and evicting at any moment never costs a call its instance.
    for n in 0..40 {
        if n % 2 == 0 {
            manager.pool.age(super::super::pool::IDLE);
        }
        let running = start(&d, &manager, read.clone(), true).unwrap();
        tokio::time::sleep(Duration::from_millis(n % 7)).await;
        sweep().await;
        assert!(matches!(running.outcome.await.unwrap(), Outcome::Done(_)));
    }
    assert_eq!(calls(&d).len(), 6 + 40);
    until(|| alive(&d) == 1).await;
}

#[tokio::test]
async fn at_most_six_local_instances_and_two_starts() {
    let (d, manager) = saved().await;
    let slow = d.root.join("work/slow");
    fs::write(&slow, "").unwrap();
    let hold = target(&d, "hold");
    let begin = |n| start_in(&d, &manager, hold.clone(), true, n).unwrap();
    let mut held: Vec<_> = (0..6).map(begin).collect();
    until(|| d.starts().len() == 3).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(alive(&d), 2);
    fs::remove_file(&slow).unwrap();
    until(|| calls(&d).len() == 6).await;
    assert_eq!(alive(&d), 6);

    // All in use: wait, and waiting can be cancelled.
    let (seventh, eighth) = (begin(6), begin(7));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(d.starts().len(), 7);
    until(|| eighth.waits.lock().unwrap().first() == Some(&true)).await;
    assert!(
        held.iter()
            .all(|one| one.waits.lock().unwrap().last() != Some(&true))
    );
    seventh.cancel.send_replace(true);
    not_run(seventh.outcome.await.unwrap(), "cancelled");
    let first = held.remove(0);
    first.cancel.send_replace(true);
    assert_eq!(first.outcome.await.unwrap(), Outcome::Unknown);
    until(|| calls(&d).len() == 7).await;
    until(|| *eighth.waits.lock().unwrap() == [true, false]).await;
    assert!(alive(&d) <= 6);
    for one in held.into_iter().chain([eighth]) {
        one.cancel.send_replace(true);
        assert_eq!(one.outcome.await.unwrap(), Outcome::Unknown);
    }
    until(|| d.gone()).await;

    // All idle: the one that has rested longest makes room.
    let read = target(&d, "read");
    let mut pids = Vec::new();
    for n in 0..6 {
        let one = start_in(&d, &manager, read.clone(), true, n).unwrap();
        assert!(matches!(one.outcome.await.unwrap(), Outcome::Done(_)));
        pids.push(*d.starts().last().unwrap());
    }
    let one = start_in(&d, &manager, read, true, 9).unwrap();
    assert!(matches!(one.outcome.await.unwrap(), Outcome::Done(_)));
    use super::super::stdio::tests::members;
    let left: Vec<_> = pids.iter().map(|pid| members(*pid) > 0).collect();
    assert_eq!(left, [false, true, true, true, true, true]);
    assert_eq!(alive(&d), 6);
}

#[tokio::test]
async fn a_change_closes_idle_instances_now_and_busy_ones_after_their_call() {
    let (d, manager) = saved().await;
    let in_conversation = async |n| {
        let one = start_in(&d, &manager, target(&d, "read"), true, n).unwrap();
        assert!(matches!(one.outcome.await.unwrap(), Outcome::Done(_)));
    };
    in_conversation(1).await;
    in_conversation(2).await;
    assert_eq!(alive(&d), 2);
    // Another conversation: only the instance of the current one stays.
    manager.keep_conversation(d.project, Area::Parallel, (Uuid::nil(), 9));
    manager.keep_conversation(d.project, Area::Main, (Uuid::nil(), 2));
    until(|| alive(&d) == 1).await;
    in_conversation(2).await;
    assert_eq!(d.starts().len(), 3);

    // Nothing has changed for the service itself.
    manager.reload(&d.store, d.project);
    manager.close_project(Uuid::max());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(alive(&d), 1);

    // Switched off in the middle of a call. The call may finish, then the instance ends.
    let busy = start_in(&d, &manager, target(&d, "hold"), true, 2).unwrap();
    until(|| calls(&d).last().is_some_and(|c| c.contains("hold"))).await;
    d.services
        .switch(&d.store, d.project, &d.revision(), "db", false, None, false)
        .unwrap();
    manager.reload(&d.store, d.project);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(alive(&d), 1);
    busy.cancel.send_replace(true);
    assert_eq!(busy.outcome.await.unwrap(), Outcome::Unknown);
    until(|| d.gone()).await;

    // Switched off while idle, then edited: neither instance waits for its thirty minutes.
    d.services
        .switch(&d.store, d.project, &d.revision(), "db", true, None, false)
        .unwrap();
    in_conversation(2).await;
    assert_eq!(alive(&d), 1);
    let content = d.content("calls", json!({"DB_PASSWORD":"another-pass"}));
    d.save("db", content, None, true).await.unwrap();
    manager.reload(&d.store, d.project);
    until(|| d.gone()).await;
    in_conversation(2).await;

    // Quitting closes an idle one in order and quickly.
    let began = Instant::now();
    manager.shutdown();
    assert!(d.gone() && began.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn the_list_shows_each_state_and_the_user_can_close_it() {
    use super::super::pool::Phase;
    let (d, manager) = saved().await;
    let slow = d.root.join("work/slow");
    let shown = || -> Vec<_> {
        let rows = manager.instances(d.project);
        rows.iter().map(|row| row.phase).collect()
    };
    let close = async |force| {
        let label = "db".to_owned();
        manager.close(d.project, Area::Main, label, force).await
    };
    // Nothing was ever started: looking and closing change nothing.
    assert!(shown().is_empty() && close(false).await);

    fs::write(&slow, "").unwrap();
    let first = start(&d, &manager, target(&d, "hold"), true).unwrap();
    until(|| shown() == [Phase::Starting] && d.starts().len() == 2).await;
    // A start has sent nothing yet, so it can be closed without a question.
    assert!(close(false).await);
    not_run(first.outcome.await.unwrap(), "user closed");
    until(|| d.gone()).await;
    assert!(shown().is_empty());
    fs::remove_file(&slow).unwrap();

    let busy = start(&d, &manager, target(&d, "hold"), true).unwrap();
    until(|| calls(&d).len() == 1).await;
    let row = manager.instances(d.project).remove(0);
    assert_eq!(
        (row.phase, row.area, row.idle),
        (Phase::Busy, Area::Main, None)
    );
    assert!(
        (1..500).contains(&(row.memory.unwrap() / 1_048_576)),
        "{row:?}"
    );
    assert!(row.local && manager.instances(Uuid::max()).is_empty());
    // Running: refused until the user has accepted that the result is lost.
    assert!(!close(false).await);
    assert_eq!((shown(), alive(&d)), (vec![Phase::Busy], 1));
    let queued = start(&d, &manager, target(&d, "read"), true).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(close(true).await);
    assert_eq!(busy.outcome.await.unwrap(), Outcome::Unknown);
    not_run(queued.outcome.await.unwrap(), "user closed");
    until(|| d.gone() && shown().is_empty()).await;
    assert_eq!((calls(&d).len(), recorded(&d)), (1, vec!["hold".into()]));

    // The next call starts a new one. Looking at it is not using it.
    assert!(matches!(
        run(&d, &manager, target(&d, "read")).await,
        Outcome::Done(_)
    ));
    manager.pool.age(Duration::from_secs(754));
    let row = manager.instances(d.project).remove(0);
    assert_eq!((row.phase, row.idle), (Phase::Idle, Some(754)));
    assert_eq!(manager.instances(d.project)[0].idle, Some(754));

    // Switched off in the middle of a call: still listed until it is over.
    let busy = start(&d, &manager, target(&d, "hold"), true).unwrap();
    until(|| calls(&d).len() == 3).await;
    manager.close_project(d.project);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(shown(), [Phase::Busy]);
    assert!(close(true).await);
    assert_eq!(busy.outcome.await.unwrap(), Outcome::Unknown);
    until(|| d.gone() && shown().is_empty()).await;
}

#[test]
fn time_limits_follow_the_kind_of_service() {
    let seconds =
        |content: Value| limit(&Definition::parse(&content.to_string(), None).unwrap()).as_secs();
    let local = |env: Value| json!({"command":"npx","args":["p"],"env":env});
    assert_eq!(seconds(json!({"url":"https://fixture.invalid/"})), 60);
    assert_eq!(seconds(local(json!({}))), 120);
    // The SSH template: its own limit plus ten seconds, never below the general one.
    for (value, expected) in [
        ("30000", 120),
        ("600000", 610),
        ("99999999", 3610),
        ("x", 120),
    ] {
        assert_eq!(
            seconds(local(json!({"SSH_COMMAND_TIMEOUT_MS":value}))),
            expected
        );
    }
}

#[tokio::test]
async fn an_area_that_is_switched_off_gets_and_runs_nothing() {
    let (d, manager) = saved().await;
    let read = target(&d, "read");
    let output = run(&d, &manager, read.clone()).await.output();
    assert!(!output.failed);
    assert_eq!(output.text.matches(super::super::result::NOTICE).count(), 1);
    assert!(output.text.starts_with(super::super::result::NOTICE));

    let place = |area, on| {
        d.services
            .place(&d.store, d.project, &d.revision(), "db", area, on)
            .unwrap();
    };
    let offered = |area| {
        let catalog = Catalog::load(&d.store, d.project, Some(area), None);
        catalog.find(&format!("{PREFIX}db__read")).is_some()
    };
    place(Area::Main, false);
    assert!(!offered(Area::Main) && offered(Area::Parallel));
    assert_eq!(
        d.services.list(&d.store, d.project).unwrap().rows[0].off,
        [Area::Main]
    );
    // A model that still knows the tool does not get past the check.
    let sent = calls(&d).len();
    not_run(run(&d, &manager, read.clone()).await, "switched off");
    assert_eq!(calls(&d).len(), sent);
    place(Area::Main, true);
    assert!(offered(Area::Main));
    assert!(matches!(run(&d, &manager, read).await, Outcome::Done(_)));
    manager.close_project(d.project);
    until(|| d.gone()).await;
}
