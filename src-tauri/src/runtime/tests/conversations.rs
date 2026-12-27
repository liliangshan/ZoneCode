//! Disposable project roots; real process generations. No external credentials or service.
use super::{
    fifo::{input, saved, target},
    *,
};
use crate::storage::{Error, Protocol, ProviderEdit};

/// Build an external text history under a disposable HOME, never the developer's profile.
fn external_source(root: &Path, cwd: &Path, session: Uuid) -> std::path::PathBuf {
    let slug = cwd
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    let dir = root.join(".claude/projects").join(slug);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{session}.jsonl"));
    let mut data = String::new();
    for (role, text) in [
        ("user", "imported-question"),
        ("assistant", "imported-answer"),
    ] {
        let mut content = vec![
            json!({"type":"text","text":text}),
            json!({"type":"thinking","thinking":"omitted"}),
        ];
        if role == "assistant" {
            content.push(json!({"type":"tool_use","name":"Read","id":"omitted-tool","input":{"file_path":"omitted-input"}}));
        }
        let line = json!({"type":role,"sessionId":session,"version":"2.1.352","cwd":cwd,"uuid":Uuid::new_v4(),"message":{"role":role,"content":content}});
        data.push_str(&format!("{line}\n"));
    }
    for (role, block) in [
        (
            "user",
            json!({"type":"tool_result","tool_use_id":"omitted-tool","content":[{"type":"text","text":"omitted-result"}]}),
        ),
        ("assistant", json!({"type":"text","text":"after-tools"})),
    ] {
        let line = json!({"type":role,"sessionId":session,"version":"2.1.352","cwd":cwd,"message":{"role":role,"content":[block]}});
        data.push_str(&format!("{line}\n"));
    }
    fs::write(&path, data).unwrap();
    path
}

#[tokio::test]
#[ignore = "private CLI; synthetic external conversation and local loopback only"]
async fn installed_external_chat_text_resume() {
    use crate::storage::conversations::external::Source;
    let (tmp, store, [p, _], _) = setup();
    let id = p.project_id;
    let path = external_source(tmp.path(), &p.path, Uuid::new_v4());
    let original = fs::read(&path).unwrap();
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
    let r = isolated_runtime(&store);
    let version = r.program().unwrap().transcript_version();
    let row = store
        .external_chats(id, false, version.as_deref())
        .unwrap()
        .rows
        .remove(0);
    assert!(row.resume);
    let source = Source {
        key: row.key,
        revision: row.revision,
        parent: false,
    };
    let import = store
        .prepare_external(id, &source, version.as_deref(), true)
        .unwrap();
    let startup = store.recover_open().unwrap();
    r.open(&store, &startup, id);
    let main = (id, Area::Main);
    let before = target(&r, &store, main);
    let recovery = std::sync::RwLock::new(Ok(startup));
    r.restore_conversation(&store, &recovery, before, &import)
        .unwrap()
        .unwrap();
    let next = target(&r, &store, main);
    assert_ne!(before.queue_id, next.queue_id);
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    listener.set_nonblocking(false).unwrap();
    let worker = thread::spawn(move || {
        let (socket, body) = streaming::read_request(&listener);
        let text = body["messages"].to_string();
        controls::installed::upstream(socket, 0, None, "OK");
        assert!(
            text.contains("imported-question")
                && text.contains("imported-answer")
                && text.contains("after-tools")
                && text.contains("new-question")
                && !text.contains("omitted")
        );
    });
    let run = r
        .submit_text(&store, input(&store, next, "new-question"))
        .unwrap()
        .execution
        .unwrap();
    streaming::until(&r, run, |e| matches!(e, Output::Terminal { .. })).await;
    worker.join().unwrap();
    assert_eq!(original, fs::read(path).unwrap());
    r.shutdown();
}

#[test]
fn external_chat_titles_scope_and_text_only() {
    use crate::storage::conversations::external::Source;
    use std::io::Write;
    let (tmp, store, [p, _], startup) = setup();
    let id = p.project_id;
    let sid = Uuid::new_v4();
    let version = Some("2.1.352");
    let path = external_source(tmp.path(), &p.path, sid);
    let mut out = fs::OpenOptions::new().append(true).open(&path).unwrap();
    let scan = || store.external_chats(id, false, version).unwrap();
    let row = || scan().rows.remove(0);
    assert_eq!(row().title, "imported-question");
    for title in ["initial", "  AI\ntitle  ", " "] {
        writeln!(
            out,
            "{}",
            json!({"type":"ai-title","sessionId":sid,"aiTitle":title})
        )
        .unwrap();
    }
    writeln!(
        out,
        "{}",
        json!({"type":"custom-title","sessionId":Uuid::new_v4(),"customTitle":"wrong"})
    )
    .unwrap();
    assert_eq!(row().title, "AI title");
    for title in ["manual", "final"] {
        writeln!(
            out,
            "{}",
            json!({"type":"custom-title","sessionId":sid,"customTitle":title})
        )
        .unwrap();
    }
    writeln!(
        out,
        "{}",
        json!({"type":"ai-title","sessionId":sid,"aiTitle":"late"})
    )
    .unwrap();
    let message = |cwd: &Path| json!({"type":"assistant","sessionId":sid,"cwd":cwd,"version":"2.1.352","message":{"role":"assistant","content":[{"type":"text","text":"<system-reminder>omitted"},{"type":"text","text":"kept"}]}});
    writeln!(out, "{}", message(&p.path.join("sub/project"))).unwrap();
    let ready = row();
    assert_eq!(ready.title, "final");
    assert_eq!(ready.count, 4);
    assert!(!ready.resume && !ready.partial);
    let source = Source {
        parent: false,
        key: ready.key,
        revision: ready.revision,
    };
    let preview = store.preview_external(id, &source, version).unwrap();
    let sample = serde_json::to_string(&preview).unwrap();
    assert!(sample.contains("kept") && !sample.contains("omitted"));
    assert!(store.prepare_external(id, &source, version, true).is_err());
    let import = store.prepare_external(id, &source, version, false).unwrap();
    let prior = startup.areas[&(id, Area::Main)].as_ref().unwrap();
    store
        .select_conversation(prior, None, Some(&import))
        .unwrap();
    assert!(
        store
            .conversations(id)
            .unwrap()
            .iter()
            .any(|r| r.summary == "final")
    );
    writeln!(out, "{}", message(&p.path.join("sub/../../outside"))).unwrap();
    assert_eq!(scan().skipped.unrelated, 1);
    drop(out);
    fs::write(&path, message(&p.path.join("only-child")).to_string()).unwrap();
    assert_eq!(scan().skipped.unrelated, 1);
}

#[test]
fn external_chat_streams_large_tool_logs_and_can_cancel() {
    use crate::storage::conversations::external::Source;
    use std::io::Write;
    let (tmp, store, [p, _], startup) = setup();
    let id = p.project_id;
    let sid = Uuid::new_v4();
    let path = external_source(tmp.path(), &p.path, sid);
    let mut out = fs::OpenOptions::new().append(true).open(&path).unwrap();
    let line = |part| {
        json!({"type":"assistant","sessionId":sid,"cwd":p.path,"version":"2.1.352","message":{"role":"assistant","content":[part]}}).to_string()
    };
    let tool = line(json!({"type":"tool_use","input":{"body":"x".repeat(1024 * 1024)}}));
    for _ in 0..65 {
        writeln!(out, "{tool}").unwrap();
    }
    let text = line(json!({"type":"text","text":"y".repeat(1024 * 1024)}));
    for _ in 0..9 {
        writeln!(out, "{text}").unwrap();
    }
    writeln!(
        out,
        "{}",
        json!({"type":"ai-title","sessionId":sid,"aiTitle":"last title"})
    )
    .unwrap();
    external_source(tmp.path(), &p.path, Uuid::new_v4());
    let mut early = false;
    let result = store.scan_external_chats(id, false, None, |update| {
        assert_eq!(update.total, 2);
        early |= update.done == 1 && update.row.is_some();
        update.percent == 0
    });
    assert!(early && matches!(result, Err(Error::StaleRevision)));
    let mut streamed = vec![];
    let list = store
        .scan_external_chats(id, false, None, |update| {
            if let Some(row) = update.row {
                streamed.push(row.title);
            }
            true
        })
        .unwrap();
    assert_eq!(streamed, ["imported-question", "last title"]);
    let large = list
        .rows
        .into_iter()
        .find(|r| r.title == "last title")
        .unwrap();
    assert_eq!(large.count, 12);
    assert!(!large.partial && !large.resume);
    let source = Source {
        parent: false,
        key: large.key,
        revision: large.revision,
    };
    let preview = store.preview_external(id, &source, None).unwrap();
    assert_eq!(preview.messages.len(), 6);
    assert!(serde_json::to_string(&preview).unwrap().len() < 4096);
    let import = store.prepare_external(id, &source, None, false).unwrap();
    let prior = startup.areas[&(id, Area::Main)].as_ref().unwrap();
    store
        .select_conversation(prior, None, Some(&import))
        .unwrap();
    let history = store.history(id, Area::Main).unwrap();
    assert_eq!(history.len(), 12);
    assert!(history.iter().all(|row| row.id.starts_with("restored-")));
    assert_eq!(history.last().unwrap().segments[0].text.len(), 1024 * 1024);
    for _ in 0..7 {
        writeln!(out, "{text}").unwrap();
    }
    assert_eq!(
        store
            .external_chats(id, false, None)
            .unwrap()
            .skipped
            .limited,
        1
    );
}

#[test]
fn external_chat_scope_stale_tail_and_atomic_restore() {
    use crate::storage::{
        conversations::external::Source,
        tests::{Fault, failing},
    };
    let (tmp, store, [p, other], startup) = setup();
    let id = p.project_id;
    let version = Some("2.1.352");
    let sid = Uuid::new_v4();
    external_source(tmp.path(), p.path.parent().unwrap(), sid);
    assert!(
        store
            .external_chats(id, false, version)
            .unwrap()
            .rows
            .is_empty()
    );
    let parent = store
        .external_chats(id, true, version)
        .unwrap()
        .rows
        .remove(0);
    assert!(!parent.resume);
    let path = external_source(tmp.path(), &p.path, sid);
    let foreign = external_source(tmp.path(), &other.path, Uuid::new_v4());
    fs::copy(&foreign, path.with_file_name(foreign.file_name().unwrap())).unwrap();
    let oversized = path.with_file_name(format!("{}.jsonl", Uuid::new_v4()));
    fs::File::create(oversized)
        .unwrap()
        .set_len(65 * 1024 * 1024)
        .unwrap();
    let list = store.external_chats(id, false, version).unwrap();
    assert_eq!(
        (
            list.skipped.unrelated,
            list.skipped.limited,
            list.rows.len()
        ),
        (1, 1, 1)
    );
    let mut row = list.rows.into_iter().next().unwrap();
    assert_ne!(row.key, parent.key);
    assert!(row.resume);
    let mut source = Source {
        parent: false,
        key: row.key,
        revision: row.revision,
    };
    assert!(
        store
            .preview_external(other.project_id, &source, version)
            .is_err()
    );
    assert!(
        !store
            .preview_external(id, &source, Some("other"))
            .unwrap()
            .row
            .resume
    );
    let mut data = fs::read(&path).unwrap();
    data.extend(b"{broken");
    fs::write(&path, &data).unwrap();
    assert!(store.prepare_external(id, &source, version, true).is_err());
    row = store
        .external_chats(id, false, version)
        .unwrap()
        .rows
        .remove(0);
    assert!(row.partial && !row.resume);
    source.revision = row.revision;
    let import = store.prepare_external(id, &source, version, false).unwrap();
    let prior = startup.areas[&(id, Area::Parallel)].as_ref().unwrap();
    let original = store.session(id, Area::Parallel).unwrap();
    original.save_draft(0, "draft".into(), vec![]).unwrap();
    let main = store
        .session(id, Area::Main)
        .unwrap()
        .queue()
        .unwrap()
        .queue_id;
    failing("conversations.json", Fault::Replace, || {
        store.select_conversation(prior, None, Some(&import))
    });
    assert_eq!(store.conversations(id).unwrap().len(), 2);
    assert_eq!(original.draft().unwrap().text, "draft");
    let (next, uncertain) = store
        .select_conversation(prior, None, Some(&import))
        .unwrap();
    assert!(!uncertain && next.context.resume_id.is_none());
    let history = store.history(id, Area::Parallel).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[1].segments[0].text, "imported-answer");
    assert_eq!(history[2].segments[0].text, "after-tools");
    assert!(!serde_json::to_string(&history).unwrap().contains("omitted"));
    assert!(
        store
            .select_conversation(&next, None, Some(&import))
            .is_err()
    );
    assert_eq!(store.conversations(id).unwrap().len(), 3);
    assert_eq!(
        store
            .session(id, Area::Main)
            .unwrap()
            .queue()
            .unwrap()
            .queue_id,
        main
    );
    store
        .choose_conversation(&next, Some(prior.queue_id))
        .unwrap();
    assert_eq!(original.draft().unwrap().text, "draft");
    assert_eq!(fs::read(&path).unwrap(), data);
    drop(original);
    drop(store);
    let store = Store::open(&tmp.path().join("data")).unwrap();
    assert!(store.external_chats(id, false, version).unwrap().rows[0].imported);
    fs::remove_file(path).unwrap();
    assert!(store.prepare_external(id, &source, version, false).is_err());
}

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
