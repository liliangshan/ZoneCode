//! Wake-ups from the tool call to the saved chat queue.
use super::{controls::installed::upstream, image_mcp::bind, streaming::read_request, *};
use crate::{
    providers::Call,
    storage::{Permission, PolicyChange, Wakeup},
    wakeup_tool::{CANCEL, LIST, PREFIX, SCHEDULE},
};

fn job(t: QueueTarget, remaining: u64) -> Wakeup {
    Wakeup {
        id: Uuid::new_v4(),
        project_id: t.project_id,
        chat_area: t.chat_area,
        conversation_id: t.queue_id,
        prompt: "look again".into(),
        reason: None,
        created_at: 1,
        fire_at: 1,
        round: 1,
        remaining,
        interval_ms: (remaining > 1).then_some(3_600_000),
    }
}

/// A paused queue, so that messages stay where the test can count them.
fn paused(r: &Runtimes, store: &Store, key: Key) -> QueueTarget {
    let t = fifo::target(r, store, key);
    let version = store
        .session(key.0, key.1)
        .unwrap()
        .queue()
        .unwrap()
        .version;
    r.change_queue(store, t, QueueAction::Pause { version })
        .unwrap();
    t
}

fn waiting(store: &Store, key: Key) -> Vec<String> {
    let q = store.session(key.0, key.1).unwrap().queue().unwrap();
    q.items
        .iter()
        .map(|row| row["text"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn a_round_is_sent_once_and_the_next_waits_for_it() {
    let (tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = paused(&r, &store, key);
    let first = job(t, 3);
    assert!(store.add_wakeup(first.clone()).unwrap());
    r.fire_wakeups(&store, 1);
    let rows = waiting(&store, key);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].starts_with("[定时唤醒") && rows[0].ends_with("look again"));
    let next = store.wakeups().unwrap().remove(0);
    assert_eq!((next.round, next.remaining), (2, 2));
    assert!(next.fire_at > super::super::wakeups::now() + 3_500_000);

    // As if the application had ended between sending and saving: the same round is still in the file.
    let path = tmp.path().join("data/wakeups.json");
    let mut file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(!file["receipts"].to_string().contains("look again"));
    file["jobs"] = json!([first]);
    fs::write(&path, file.to_string()).unwrap();
    store.forget_wakeups();
    r.fire_wakeups(&store, 0);
    assert_eq!(waiting(&store, key).len(), 1);
    assert_eq!(store.wakeups().unwrap()[0].round, 2);

    // Round 2 is due, but round 1 is still waiting.
    let mut file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    file["jobs"][0]["fireAt"] = json!(1);
    fs::write(&path, file.to_string()).unwrap();
    store.forget_wakeups();
    r.fire_wakeups(&store, 1);
    assert_eq!(waiting(&store, key).len(), 1);
    assert_eq!(store.wakeups().unwrap()[0].round, 2);
    assert!(r.shutdown());
}

#[test]
fn another_conversation_or_a_cancelled_one_gets_nothing() {
    let (_tmp, store, [p, other], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 5);
    r.open(&store, &startup, key.0);
    let t = paused(&r, &store, key);
    let mut away = job(t, 1);
    away.conversation_id = Uuid::new_v4();
    store.add_wakeup(away.clone()).unwrap();
    r.fire_wakeups(&store, 0);
    assert!(waiting(&store, key).is_empty());
    assert_eq!(store.wakeups().unwrap(), [away.clone()]);
    assert!(!store.cancel_wakeup(other.project_id, away.id).unwrap());
    assert!(store.cancel_wakeup(key.0, away.id).unwrap());
    assert!(!store.cancel_wakeup(key.0, away.id).unwrap());

    let once = job(t, 1);
    store.add_wakeup(once).unwrap();
    r.fire_wakeups(&store, 0);
    assert_eq!(waiting(&store, key).len(), 1);
    assert!(store.wakeups().unwrap().is_empty());
    for _ in 0..100 {
        assert!(store.add_wakeup(job(t, 1)).unwrap());
    }
    assert!(!store.add_wakeup(job(t, 1)).unwrap());
    assert!(r.shutdown());
}

#[test]
fn only_calls_of_the_current_answer_count() {
    let (_tmp, store, [p, _], _) = setup();
    let mut s = stream::Stream::new((p.project_id, Area::Main), 1, Uuid::new_v4());
    let input = json!({"id":"x"});
    let name = format!("{PREFIX}{CANCEL}");
    let call = Call {
        id: "a".into(),
        name: name.clone(),
        arguments: input.clone(),
    };
    bind(&mut s, &store, vec![call], false);
    assert_eq!(s.take_http("a", &format!("{PREFIX}{LIST}"), &input), None);
    assert_eq!(s.take_http("a", &name, &input), Some(false));
    assert_eq!(s.take_http("a", &name, &input), None);
}

/// The real CLI sets a wake-up, lists it, and gets the message as a new turn.
#[tokio::test]
#[ignore = "ZONECODE_TEST_SET names an installed set, which is copied; loopback only"]
async fn installed_cli_is_woken_up() {
    let (tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let set = PathBuf::from(std::env::var_os("ZONECODE_TEST_SET").unwrap());
    let tools = tmp.path().canonicalize().unwrap().join("tools");
    fs::create_dir(&tools).unwrap();
    for name in ["claude", "node"] {
        fs::copy(set.join(name), tools.join(name)).unwrap();
    }
    let listener = toolbar::local(&store);
    let model = thread::spawn(move || {
        let (socket, body) = read_request(&listener);
        let names: Vec<_> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["name"].as_str().unwrap().to_owned())
            .collect();
        for tool in [SCHEDULE, LIST, CANCEL] {
            assert!(names.contains(&format!("{PREFIX}{tool}")), "{names:?}");
        }
        for gone in crate::wakeup_tool::REPLACED.split(',') {
            assert!(!names.iter().any(|n| n == gone), "{names:?}");
        }
        let plan = json!({"prompt":"look again","delaySeconds":3});
        upstream(socket, 0, Some((&format!("{PREFIX}{SCHEDULE}"), plan)), "");
        let (socket, body) = read_request(&listener);
        assert!(
            body["messages"]
                .to_string()
                .contains("Wakeup scheduled: id="),
            "{}",
            body["messages"]
        );
        upstream(socket, 1, Some((&format!("{PREFIX}{LIST}"), json!({}))), "");
        let (socket, body) = read_request(&listener);
        assert!(
            body["messages"]
                .to_string()
                .contains("1 scheduled wakeup(s)"),
            "{}",
            body["messages"]
        );
        upstream(socket, 2, None, "set");
        let (socket, body) = read_request(&listener);
        let last = body["messages"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .to_string();
        assert!(
            last.contains("[Wake-up id=") && last.contains("look again"),
            "{last}"
        );
        upstream(socket, 3, None, "awake");
    });
    let mode = PolicyChange::PermissionMode(Permission::BypassPermissions);
    store.change_policy(key.0, key.1, mode).unwrap();
    let r = Runtimes::default();
    r.configure(Some(environment::Program::fixture(&tools)));
    r.open(&store, &store.recover_open().unwrap(), key.0);
    wait(&r, key, Status::Idle);
    let t = fifo::target(&r, &store, key);
    let owner = r
        .submit_text(&store, fifo::input(&store, t, "remind me"))
        .unwrap()
        .execution
        .unwrap();
    let packets = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
    assert!(packets.iter().any(|p| matches!(&p.event,
        Output::External { service, tool, .. } if service == "ZoneCode" && tool == SCHEDULE)));
    let until = Instant::now() + Duration::from_secs(20);
    while !model.is_finished() {
        assert!(Instant::now() < until, "not woken up");
        store.await_wakeup(r.fire_wakeups(&store, 0).min(Duration::from_secs(1)));
    }
    model.join().unwrap();
    assert!(store.wakeups().unwrap().is_empty());
    r.shutdown();
}
