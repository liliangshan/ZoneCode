//! Disposable project roots; real process generations. No external credentials or service.
use super::{
    fifo::{input, saved, target},
    *,
};
use crate::storage::{Error, Protocol, ProviderEdit};

#[test]
fn exclusive_conversations_survive_restart() {
    let (tmp, store, [p, other], mut startup) = setup();
    let id = p.project_id;
    let main = (id, Area::Main);
    let parallel = (id, Area::Parallel);
    let r = controlled(fixture, 8);
    r.open(&store, &startup, id);
    let a = target(&r, &store, main);
    let b = target(&r, &store, parallel);
    let pid = wait(&r, parallel, Status::Idle).pid;
    let old = store.session(id, main.1).unwrap();
    old.save_draft(0, "first unsent".into(), vec![]).unwrap();
    r.submit_text(&store, input(&store, a, "first conversation"))
        .unwrap();
    saved(&store, a, |q| q.results.len() == 1);
    let rows = store.conversations(id).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter().find(|c| c.id == a.queue_id).unwrap().summary,
        "first conversation"
    );
    let foreign = store.conversations(other.project_id).unwrap()[0].id;
    assert!(matches!(
        r.change_conversation(&store, &mut startup, a, Some(foreign)),
        Err(Error::InvalidReference)
    ));
    assert!(matches!(
        r.change_conversation(&store, &mut startup, a, Some(b.queue_id)),
        Err(Error::InUse)
    ));
    let fresh = r
        .change_conversation(&store, &mut startup, a, None)
        .unwrap();
    let c = target(&r, &store, main);
    assert_eq!(fresh.conversation_id, Some(c.queue_id));
    assert_ne!(a.queue_id, c.queue_id);
    assert_eq!(wait(&r, parallel, Status::Idle).pid, pid);
    assert!(matches!(old.queue(), Err(Error::StaleRevision)));
    assert!(matches!(
        r.change_conversation(&store, &mut startup, a, None),
        Err(Error::StaleRevision)
    ));
    assert!(r.submit_text(&store, input(&store, a, "late")).is_err());
    let blank = startup.view(&store, id, main.1).unwrap();
    assert!(blank.draft.text.is_empty() && blank.messages.is_empty());
    r.change_conversation(&store, &mut startup, b, Some(a.queue_id))
        .unwrap();
    let moved = target(&r, &store, parallel);
    assert_eq!(moved.queue_id, a.queue_id);
    assert!(matches!(
        r.change_conversation(&store, &mut startup, c, Some(a.queue_id)),
        Err(Error::InUse)
    ));
    let view = startup.view(&store, id, parallel.1).unwrap();
    assert_eq!(view.draft.text, "first unsent");
    assert_eq!(view.messages[0].segments[0].text, "first conversation");
    r.submit_text(&store, input(&store, moved, "second turn"))
        .unwrap();
    saved(&store, moved, |q| q.results.len() == 2);
    r.shutdown();
    drop(r);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    let startup = store.recover_open().unwrap();
    assert_eq!(
        startup.view(&store, id, main.1).unwrap().queue.queue_id,
        c.queue_id
    );
    let restored = startup.view(&store, id, parallel.1).unwrap();
    assert_eq!(restored.queue.queue_id, a.queue_id);
    assert!(
        restored
            .messages
            .iter()
            .any(|m| m.segments.iter().any(|s| s.text == "second turn"))
    );
    assert_eq!(store.conversations(id).unwrap().len(), 3);
}

#[test]
fn titles_follow_the_conversation_without_changing_the_queue_or_transcript() {
    let (tmp, store, [p, _], mut startup) = setup();
    let id = p.project_id;
    let main = (id, Area::Main);
    let parallel = (id, Area::Parallel);
    let r = controlled(fixture, 8);
    r.open(&store, &startup, id);
    let a = target(&r, &store, main);
    let b = target(&r, &store, parallel);
    r.submit_text(&store, input(&store, a, "First line\nSecond line"))
        .unwrap();
    saved(&store, a, |q| q.results.len() == 1);
    let session = store.session(id, Area::Main).unwrap();
    let before = session.queue().unwrap().fingerprint().unwrap();
    let transcript = tmp
        .path()
        .join("data/sessions")
        .join(id.to_string())
        .join("main/messages.jsonl");
    let bytes = fs::read(&transcript).unwrap();
    let title = |store: &Store, owner| {
        store
            .conversation_rows(id, true)
            .unwrap()
            .into_iter()
            .find(|row| row.owner == Some(owner))
            .unwrap()
            .summary
    };
    assert_eq!(title(&store, Area::Main), "First line");
    for invalid in ["a\nb".to_owned(), "a".repeat(121), "🙂".repeat(61)] {
        assert_eq!(
            r.rename_conversation(&store, a, &invalid),
            Err(Error::InvalidName)
        );
    }
    assert_eq!(
        r.rename_conversation(&store, a, "  标题 🙂  ").unwrap(),
        "标题 🙂"
    );
    assert_eq!(title(&store, Area::Parallel), "");
    assert_eq!(session.queue().unwrap().fingerprint().unwrap(), before);
    assert_eq!(fs::read(&transcript).unwrap(), bytes);
    assert_eq!(target(&r, &store, main).generation, a.generation);
    assert_eq!(
        r.rename_conversation(
            &store,
            QueueTarget {
                generation: a.generation + 1,
                ..a
            },
            "stale"
        ),
        Err(Error::StaleRevision)
    );
    r.change_conversation(&store, &mut startup, a, None)
        .unwrap();
    assert_eq!(title(&store, Area::Main), "");
    assert_eq!(
        r.rename_conversation(&store, a, "late"),
        Err(Error::StaleRevision)
    );
    r.change_conversation(&store, &mut startup, b, Some(a.queue_id))
        .unwrap();
    assert_eq!(title(&store, Area::Parallel), "标题 🙂");
    assert_eq!(store.conversation_rows(id, true).unwrap().len(), 2);
    assert_eq!(store.conversations(id).unwrap().len(), 3);
    assert!(r.shutdown());
    drop(r);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    assert_eq!(title(&store, Area::Parallel), "标题 🙂");
    assert_eq!(
        store.save_conversation_title(id, Area::Main, a.queue_id, "wrong"),
        Err(Error::StaleRevision)
    );
    assert_eq!(
        store
            .save_conversation_title(id, Area::Parallel, a.queue_id, " ")
            .unwrap(),
        "First line"
    );
    assert_eq!(title(&store, Area::Parallel), "First line");
    assert_eq!(fs::read(&transcript).unwrap(), bytes);
}

#[test]
fn optional_title_rejects_invalid_lines_and_never_overwrites_an_unknown_schema() {
    let (tmp, store, [p, _], _startup) = setup();
    let id = p.project_id;
    let area = Area::Main;
    let queue = store.session(id, area).unwrap().queue().unwrap();
    let save = |text| store.save_conversation_title(id, area, queue.queue_id, text);
    let path = tmp
        .path()
        .join("data/sessions")
        .join(id.to_string())
        .join("main/title.json");
    for invalid in ["\u{2028}title", "title\u{2029}", "title\t"] {
        assert_eq!(save(invalid), Err(Error::InvalidName));
    }
    assert!(!path.exists());
    let newer = br#"{"schemaVersion":9999,"text":"future title"}"#;
    fs::write(&path, newer).unwrap();
    let list = store.conversation_rows(id, true).unwrap();
    assert_eq!(list.len(), 2);
    assert!(list.iter().all(|row| row.summary.is_empty()));
    assert_eq!(save("replacement"), Err(Error::UnsupportedVersion));
    assert_eq!(fs::read(path).unwrap(), newer);
}

#[test]
fn running_or_queued_conversation_is_not_displaced() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let id = p.project_id;
    let r = controlled(fixture, 8);
    r.open(&store, &startup, id);
    let a = target(&r, &store, (id, Area::Main));
    let b = target(&r, &store, (id, Area::Parallel));
    let version = store
        .session(id, Area::Main)
        .unwrap()
        .queue()
        .unwrap()
        .version;
    r.change_queue(&store, a, QueueAction::Pause { version })
        .unwrap();
    r.submit_text(&store, input(&store, a, "queued")).unwrap();
    r.submit_text(&store, input(&store, b, "hold")).unwrap();
    for t in [a, b] {
        assert!(matches!(
            r.change_conversation(&store, &mut startup, t, None),
            Err(Error::ProjectBusy)
        ));
    }
    assert_eq!(store.conversations(id).unwrap().len(), 2);
    r.shutdown();
}

#[tokio::test]
#[ignore = "requires pinned private CLI, loopback model only"]
async fn installed_conversation_handoff() {
    verify_handoff(false).await;
}

#[tokio::test]
#[ignore = "downloads public tools to a disposable profile; model traffic stays on loopback"]
async fn updated_conversation_handoff() {
    verify_handoff(true).await;
}

async fn verify_handoff(update: bool) {
    let (_tmp, store, [p, _], _) = setup();
    let id = p.project_id;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let row = store.provider_rows().unwrap().remove(0);
    store
        .write_provider(
            ProviderEdit {
                id: row.id,
                name: row.name,
                models: row.models,
                protocol: Protocol::Anthropic,
                base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
                enabled: Some(true),
                revision: Some(row.revision),
            },
            false,
            None,
        )
        .unwrap();
    let worker = thread::spawn(move || {
        for i in 0..3 {
            let (socket, body) = streaming::read_request(&listener);
            let text = body["messages"].to_string();
            assert_eq!(text.contains("first-saved-answer"), i == 2);
            assert_eq!(text.contains("separate-turn"), i == 1);
            controls::installed::upstream(
                socket,
                i,
                None,
                if i == 0 { "first-saved-answer" } else { "OK" },
            );
        }
    });
    let mut startup = store.recover_open().unwrap();
    let r = Runtimes::default();
    r.configure(environment::stage_fixture(&store).unwrap().program);
    r.open(&store, &startup, id);
    let a = target(&r, &store, (id, Area::Main));
    let b = target(&r, &store, (id, Area::Parallel));
    let pids = || {
        r.states()
            .iter()
            .map(|s| (s.chat_area, s.pid))
            .collect::<HashMap<_, _>>()
    };
    let baseline = pids();
    let send = |t, text| {
        r.submit_text(&store, input(&store, t, text))
            .unwrap()
            .execution
            .unwrap()
    };
    for (i, text) in ["first-turn", "separate-turn", "continue-original"]
        .into_iter()
        .enumerate()
    {
        let t = match i {
            0 => a,
            1 => {
                if update {
                    let worker = store.clone();
                    let plan = tokio::task::spawn_blocking(move || {
                        environment::update_tools(
                            &worker,
                            &[],
                            environment::Region::International,
                            &|_| {},
                        )
                    })
                    .await
                    .unwrap()
                    .unwrap()
                    .0;
                    println!("switching to {}", plan.tools[0].package.version);
                    r.configure(plan.program);
                    assert_eq!(baseline, pids());
                }
                r.change_conversation(&store, &mut startup, a, None)
                    .unwrap();
                target(&r, &store, (id, Area::Main))
            }
            _ => {
                r.change_conversation(&store, &mut startup, b, Some(a.queue_id))
                    .unwrap();
                target(&r, &store, (id, Area::Parallel))
            }
        };
        let owner = send(t, text);
        let events = streaming::until(&r, owner, |e| matches!(e, Output::Terminal { .. })).await;
        assert!(matches!(
            events.last().unwrap().event,
            Output::Terminal {
                outcome: TurnOutcome::Succeeded
            }
        ));
    }
    worker.join().unwrap();
    r.shutdown();
}
