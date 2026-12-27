//! Clocks are injected per stream, never globally. The process fixture uses a
//! disposable store and an actual stdin pipe, not an inferred write count.
use super::*;
use crate::providers::{Answer, Call, RequestSignal};
use crate::runtime::timing::TaskClock;

fn at(clock: &mut TaskClock, base: Instant, tick: u64, wall: u64) {
    clock.sample = Some((base + Duration::from_millis(tick), wall));
}

#[test]
fn elapsed_excludes_queue_controls_manual_pause_handoff_and_downtime() {
    let base = Instant::now();
    let owner = Execution {
        project_id: Uuid::new_v4(),
        chat_area: Area::Main,
        generation: 1,
        execution_id: Uuid::new_v4(),
    };
    let queue = Uuid::new_v4();
    let item = Uuid::new_v4();
    let mut row = json!({"itemId":item,"executionId":owner.execution_id});
    let mut c = TaskClock::new(owner, queue, item, &row);
    at(&mut c, base, 30000, 1000);
    assert_eq!(c.snapshot().elapsed_ms, 0);
    c.written();
    assert_eq!(c.snapshot().last_model_response_at_ms, None);
    at(&mut c, base, 37050, 86_399_050);
    assert_eq!(c.response().unwrap().elapsed_ms, 7050);
    at(&mut c, base, 38000, 86_400_000);
    assert_eq!(
        c.response().unwrap().last_model_response_at_ms,
        Some(86_400_000)
    );
    c.wait(Some(WaitKind::Permission));
    at(&mut c, base, 68000, 500);
    c.wait(Some(WaitKind::Question));
    c.pause(true);
    c.wait(None);
    at(&mut c, base, 78000, 100);
    assert_eq!(c.snapshot().elapsed_ms, 8000);
    c.pause(false);
    at(&mut c, base, 80000, 50);
    assert_eq!(c.response().unwrap().activity_seq, 3);
    c.stop();
    at(&mut c, base, 84000, 0);
    assert_eq!(c.snapshot().elapsed_ms, 10000);
    assert!(c.response().is_none());
    c.snapshot().save(queue, &mut row);
    let next = Execution {
        execution_id: Uuid::new_v4(),
        ..owner
    };
    row["executionId"] = json!(next.execution_id);
    let mut step = TaskClock::new(next, queue, item, &row);
    at(&mut step, base, 84000, 0);
    assert_eq!(step.snapshot().last_model_response_at_ms, Some(50));
    step.written();
    at(&mut step, base, 147000, 500);
    step.stop();
    assert_eq!(step.snapshot().elapsed_ms, 73000);
    step.snapshot().save(queue, &mut row);
    let resumed = TaskClock::new(next, queue, item, &row);
    assert!(!resumed.snapshot().counting);
    assert_eq!(resumed.snapshot().elapsed_ms, 73000);
    let other = TaskClock::new(next, queue, Uuid::new_v4(), &json!({}));
    assert_eq!(other.snapshot().last_model_response_at_ms, None);
    assert_eq!(other.snapshot().elapsed_ms, 0);
}

fn bind(s: &mut stream::Stream, msg: &str, child: Option<&str>, compact: bool, tool: bool) {
    let id = Uuid::new_v4();
    let mut answer = Answer::default();
    if tool {
        answer.calls.push(Call {
            id: "c".into(),
            name: "Read".into(),
            arguments: json!({}),
        });
    }
    for signal in [
        RequestSignal::Sending,
        RequestSignal::Response(msg),
        RequestSignal::Completed(&answer),
    ] {
        s.observe_request(s.owner, id, child, compact, signal);
    }
}

#[test]
fn request_times_are_cumulative_and_frozen_at_completion() {
    let mut s = stream::Stream::new((Uuid::new_v4(), Area::Main), 2, Uuid::new_v4());
    let base = Instant::now();
    let mut clock = TaskClock::new(s.owner, Uuid::new_v4(), Uuid::new_v4(), &json!({}));
    at(&mut clock, base, 0, 1000);
    clock.written();
    at(&mut clock, base, 2000, 3000);
    s.clock = Some(clock);
    bind(&mut s, "first", None, false, true);
    // A wall clock change must not affect the task's elapsed time.
    at(s.clock.as_mut().unwrap(), base, 5000, 100);
    bind(&mut s, "second", None, false, false);
    at(s.clock.as_mut().unwrap(), base, 8000, 3100);
    let late = s
        .trace
        .sdk_usage(
            "first",
            crate::providers::Usage {
                output: Some(42),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(late.elapsed_ms, Some(2000));
    let saved = s.trace.saved(&s.events, vec![], "").unwrap();
    let id = format!("cli-reply-{}", s.owner.execution_id);
    let restored =
        crate::runtime::presentation::SavedTrace::restore(json!(saved), &id, "", true).unwrap();
    assert_eq!(restored.requests[0].elapsed_ms, Some(2000));
    assert_eq!(restored.requests[1].elapsed_ms, Some(5000));
}

#[test]
fn effective_output_only_and_same_second_coalescing() {
    let mut s = stream::Stream::new((Uuid::new_v4(), Area::Main), 2, Uuid::new_v4());
    let base = Instant::now();
    s.clock = Some(TaskClock::new(
        s.owner,
        Uuid::new_v4(),
        Uuid::new_v4(),
        &json!({}),
    ));
    let clock = s.clock.as_mut().unwrap();
    at(clock, base, 0, 32_880_000);
    clock.written();
    let snapshot = |s: &stream::Stream| s.clock.as_ref().unwrap().snapshot();
    let start = |s: &mut stream::Stream, msg: &str| {
        s.ingest(&json!({"type":"message_start","message":{"id":msg}}), false)
            .unwrap()
    };
    let text = |s: &mut stream::Stream, delta: &str| {
        s.ingest(&json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":delta}}),false).unwrap()
    };
    bind(&mut s, "compact", None, true, false);
    start(&mut s, "compact");
    text(&mut s, "summary");
    bind(&mut s, "child", Some("agent"), false, false);
    start(&mut s, "child");
    text(&mut s, "child");
    bind(&mut s, "one", None, false, false);
    start(&mut s, "one");
    text(&mut s, "");
    s.ingest(&json!({"type":"content_block_delta","index":1,"delta":{"type":"thinking_delta","thinking":"not a summary"}}),false).unwrap();
    s.ingest(&json!({"type":"assistant","isApiErrorMessage":true,"message":{"id":"one","content":[{"type":"text","text":"synthetic error"}]}}), false).unwrap();
    assert_eq!(snapshot(&s).activity_seq, 0);
    for i in 0..=100 {
        at(s.clock.as_mut().unwrap(), base, 7050 + i, 32_887_050 + i);
        text(&mut s, "x");
    }
    assert_eq!(s.events.iter().filter(|p| p.activity.is_some()).count(), 1);
    assert_eq!(snapshot(&s).last_model_response_at_ms, Some(32_887_150));
    at(s.clock.as_mut().unwrap(), base, 37000, 32_917_000);
    s.ingest(&json!({"type":"assistant","message":{"id":"one","usage":{"input_tokens":42},"content":[{"type":"text","text":"x".repeat(101)}]}}),false).unwrap();
    s.ingest(&json!({"type":"system","subtype":"init"}), false)
        .unwrap();
    assert_eq!(snapshot(&s).activity_seq, 101);
    assert_eq!(snapshot(&s).elapsed_ms, 37000);
    bind(&mut s, "two", None, false, true);
    start(&mut s, "two");
    at(s.clock.as_mut().unwrap(), base, 38000, 32_918_000);
    let tool = json!({"type":"assistant","message":{"id":"two","content":[{"type":"tool_use","id":"c","name":"Read","input":{}}]}});
    s.ingest(&tool, false).unwrap();
    at(s.clock.as_mut().unwrap(), base, 41000, 32_921_000);
    s.ingest(&tool, false).unwrap();
    s.ingest(&json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c","content":"ok"}]}}),false).unwrap();
    s.ingest(&json!({"type":"assistant","message":{"id":"one","content":[{"type":"text","text":format!("{}late","x".repeat(101))}]}}),false).unwrap();
    assert_eq!(snapshot(&s).activity_seq, 102);
    assert_eq!(snapshot(&s).last_model_response_at_ms, Some(32_918_000));
    s.relay_issue = Some("ZC_HTTP_400".into());
    text(&mut s, "SDK error");
    assert_eq!(snapshot(&s).activity_seq, 102);
}

/// Sample only the streaming interval. Admission and normal checkpoints are
/// deliberately outside the interval; no wall-time threshold is used here.
#[test]
fn streaming_burst_does_not_replace_queue_or_write_input() {
    let (_tmp, store, [project, _], startup) = setup();
    let key = (project.project_id, Area::Main);
    let r = controlled(fixture, 8);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let run = r
        .submit_text(&store, input(&store, t, "A"))
        .unwrap()
        .execution
        .unwrap();
    saved(&store, t, |q| {
        q.items[0]["phase"] == "written" && q.submissions[0]["controls"].is_array()
    });
    for i in 1..55 {
        r.submit_text(&store, input(&store, t, &format!("tail-{i}")))
            .unwrap();
    }
    let file = profile(&store, key).parent().unwrap().join("queue.json");
    let session = store.session(key.0, key.1).unwrap();
    let before = session.queue().unwrap();
    assert_eq!(before.items.len(), 55);
    let snapshot = || {
        (
            fs::read(&file).unwrap(),
            fs::metadata(&file).unwrap().modified().unwrap(),
        )
    };
    let disk = snapshot();
    let slot = locked(&r.registry).slots[&key].clone();
    let counts = locked(&slot).flushed;
    assert_eq!(counts[0], 1);
    {
        let mut area = locked(&slot);
        let s = area.stream.as_mut().unwrap();
        assert_eq!(s.owner, run);
        let offset = s.events.len();
        for i in 0..1000 {
            s.push(Output::Text {
                segment: 0,
                delta: "x".into(),
            });
            if i % 20 == 0 {
                let segment = 1 + i / 20;
                let id = format!("read-{segment}");
                s.push(Output::Tool {
                    segment,
                    id: id.clone(),
                    name: "Read".into(),
                    input: None,
                });
                s.push(Output::ToolResult {
                    segment,
                    id,
                    failed: false,
                    content: Value::Null,
                });
            }
        }
        assert_eq!(s.events.len() - offset, 1100);
    }
    assert_eq!(session.queue().unwrap().version, before.version);
    assert_eq!(snapshot(), disk);
    assert_eq!(counts, locked(&slot).flushed);
    assert_eq!(received(&r, &store, t).len(), 1);
    println!(
        "burst rows=55 text=1000 tools=50 version_delta=0 queue_file_unchanged=true stdin_delta=0"
    );
    r.shutdown();
}

#[test]
fn runtime_activity_is_read_only_and_controls_stop_the_clock() {
    let (_dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 8);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let run = r
        .submit_text(&store, input(&store, t, "A"))
        .unwrap()
        .execution
        .unwrap();
    let q = saved(&store, t, |q| {
        q.items[0]["phase"] == "written" && q.submissions[0]["controls"].is_array()
    });
    let path = profile(&store, key).parent().unwrap().join("queue.json");
    let before = fs::read(&path).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let state = || {
        r.states()
            .into_iter()
            .find(|s| s.execution == Some(run))
            .unwrap()
    };
    assert_eq!(
        state().activity.unwrap().waiting_for,
        Some(WaitKind::Question)
    );
    assert!(!state().activity.unwrap().counting);
    {
        let slot = locked(&r.registry).slots[&key].clone();
        let mut instance = locked(&slot);
        let stream = instance.stream.as_mut().unwrap();
        bind(stream, "real", None, false, false);
        at(
            stream.clock.as_mut().unwrap(),
            Instant::now(),
            10,
            32_887_050,
        );
        stream.ingest(&json!({"type":"assistant","message":{"id":"real","content":[{"type":"text","text":"check"}]}}),false).unwrap();
    }
    let view = startup.view(&store, key.0, key.1).unwrap();
    let submitted = view.queue.items[0].submitted_at_ms.unwrap();
    assert_eq!(q.items[0]["submittedAtMs"], submitted);
    let a = state().activity.unwrap();
    assert_eq!(a.last_model_response_at_ms, Some(32_887_050));
    assert_eq!(r.queue_activity(key.0, key.1, &view.queue), Some(a));
    assert!(
        r.queue_activity(key.0, Area::Parallel, &view.queue)
            .is_none()
    );
    assert!(
        r.observe_view(run)
            .unwrap()
            .0
            .iter()
            .any(|p| p.activity == Some(a))
    );
    for _ in 0..100 {
        assert_eq!(state().queue_version, q.version);
    }
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
    assert_eq!(received(&r, &store, t), ["A"]);
    answer(&r, run);
    let done = saved(&store, t, |q| !q.results.is_empty());
    assert_eq!(done.results[0]["lastModelResponseAtMs"], 32_887_050);
    assert!(done.results[0]["elapsedMs"].is_u64());
    assert!(done.results[0]["completedAtMs"].is_u64());
    assert!(state().activity.is_none());
    // The injected wall time differs from both submission and the queue's own commit.
    let history = startup.view(&store, key.0, key.1).unwrap().messages;
    let time = |role| history.iter().find(|m| m.role == role).unwrap().created_at;
    assert_eq!(time("user"), submitted);
    assert_eq!(time("assistant"), 32_887_050);
    assert!(r.observe(run).unwrap().0.iter().any(|p| matches!(
        p.event,
        Output::TaskState {
            completed_at_ms: Some(32_887_050),
            ..
        }
    )));
    r.shutdown();
}

/// D17. An area stays locked while it writes to the disk. Whoever looks at it waits for that, but nobody else does. A stop
/// from a phone, for example, is only allowed while the registry is free.
#[test]
fn looking_at_a_busy_area_holds_up_nobody_else() {
    let (_dir, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let r = controlled(fixture, 8);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    r.submit_text(&store, input(&store, t, "A")).unwrap();
    saved(&store, t, |q| q.items[0]["phase"] == "written");
    let view = || startup.view(&store, key.0, key.1).unwrap().queue;
    let slot = locked(&r.registry).slots[&key].clone();
    let looks: [&(dyn Fn() + Sync); 3] = [
        &|| assert!(r.matches_history_view(t)),
        &|| assert!(r.queue_activity(key.0, key.1, &view()).is_some()),
        &|| r.overlay_flow_delay(key.0, key.1, &mut view()),
    ];
    for look in looks {
        let busy = locked(&slot);
        thread::scope(|scope| {
            let look = scope.spawn(look);
            thread::sleep(Duration::from_millis(50));
            let free = (0..20).filter(|_| {
                thread::sleep(Duration::from_millis(1));
                r.registry.try_lock().is_ok()
            });
            assert!(free.count() > 10 && !look.is_finished());
            drop(busy);
            look.join().unwrap();
        });
    }
    // If it is closed meanwhile, it is not what the caller asked about any more.
    let busy = locked(&slot);
    thread::scope(|scope| {
        let look = scope.spawn(|| r.matches_history_view(t));
        thread::sleep(Duration::from_millis(50));
        locked(&r.registry).slots.remove(&key);
        drop(busy);
        assert!(!look.join().unwrap());
    });
    locked(&r.registry).slots.insert(key, slot);
    assert!(r.matches_history_view(t));
}
