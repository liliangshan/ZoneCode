//! Run real, disposable CLI children. Inspect committed resources and stdin, never a simulated UI receipt.
use super::{
    fifo::{input, saved, target},
    *,
};
use crate::storage::Error;
use QueueAction::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};

/// Produce two distinguishable, valid one-pixel rasters without depending on an external image file.
pub(super) fn pixel(value: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_color(png::ColorType::Grayscale);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[value]).unwrap();
        writer.finish().unwrap();
    }
    bytes
}

/// Exercise the actual untagged IPC upload form rather than manufacturing stored resource metadata.
fn upload(name: &str, bytes: &[u8]) -> FileInput {
    serde_json::from_value(json!({"name": name, "base64": STANDARD.encode(bytes)})).unwrap()
}

/// Read only this child's captured input frames; an untouched pipe has no capture file.
fn received(store: &Store, key: Key) -> Vec<Value> {
    fs::read_to_string(profile(store, key).join("received.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Failed replacement cannot change revision, text, image or preview. A valid replacement keeps file order.
#[test]
fn z09_compaction_edit_payload() {
    compaction_cases(&["edit", "cancel", "remove", "restart", "twice"]);
}
#[test]
fn z10_compaction_edit_interruption_and_gap() {
    compaction_cases(&["edited-gap"]);
}
#[test]
fn z18_compaction_sync_preserves_attachment() {
    compaction_cases(&["barrier"]);
}
fn compaction_cases(modes: &[&str]) {
    use crate::storage::{PolicyChange, task_history::Target};
    for &mode in modes {
        let (_tmp, store, [project, _], _) = setup();
        let key = (project.project_id, Area::Main);
        store
            .change_policy(key.0, key.1, PolicyChange::AutoCompact(true))
            .unwrap();
        let mut startup = store.recover_open().unwrap();
        let mut r = controlled(fixture, 5);
        r.open(&store, &startup, key.0);
        let mut t = target(&r, &store, key);
        fs::write(profile(&store, key).join("hold-compact"), []).unwrap();
        fs::write(profile(&store, key).join("auto-boundary"), []).unwrap();
        let slot = locked(&r.registry).slots[&key].clone();
        locked(&slot).state.context_tokens = Some(1_000_000);
        let mut request = input(&store, t, "original-A");
        request.attachments = vec![upload("old.png", &pixel(4))];
        let item_id = r.submit_text(&store, request).unwrap().item_id;
        let session = store.session(key.0, key.1).unwrap();
        let mut n = if mode == "twice" { 2 } else { 1 };
        for k in 0..n {
            let q = saved(&store, t, |q| q.items[0]["phase"] == "written");
            assert_eq!(q.items[0]["autoCompacting"], true);
            let end = Instant::now() + Duration::from_secs(3);
            // The fixture logs stdin before emitting compact_boundary. Wait for
            // the matching stdout event before injecting the terminal; otherwise
            // this test can finish a boundary-less turn and trigger another /compact.
            while !locked(&slot).stream.as_ref().is_some_and(|s| {
                q.items[0]["executionId"] == json!(s.owner.execution_id)
                    && s.events
                        .iter()
                        .any(|p| matches!(p.event, Output::Compacted { .. }))
            }) {
                assert!(
                    Instant::now() < end,
                    "missing compaction boundary: {mode} turn {k}"
                );
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(received(&store, key).len(), k + 1);
            if mode == "barrier" {
                use crate::storage::tests::{Fault, inject};
                inject("main/queue.json", Fault::QueueSyncTwice, || {
                    let mut a = locked(&slot);
                    let result = json!({"type":"result","session_id":a.process.as_ref().unwrap().session,"executionId":a.current,"uuid":Uuid::new_v4(),"is_error":false,"subtype":"success"});
                    a.apply(&result).unwrap();
                });
                assert_ne!(
                    r.retry(&store, &startup, key.0, key.1, t.generation)
                        .unwrap()
                        .generation,
                    t.generation
                );
                t = target(&r, &store, key);
                let held = session.queue().unwrap();
                assert_eq!(held.paused.as_deref(), Some("manual"));
                assert_eq!(held.items[0]["attachments"], q.items[0]["attachments"]);
                assert_eq!(held.submissions[0]["attempts"][0]["compaction"], true);
                assert_eq!(received(&store, key).len(), 1);
                println!(
                    "z18 maintenance held image_manifest_unchanged=true users=1 retry_delta=0"
                );
                break;
            }
            r.change_queue(&store, t, Pause { version: q.version })
                .unwrap();
            {
                let mut a = locked(&slot);
                let result = json!({"type":"result","session_id":a.process.as_ref().unwrap().session,"executionId":a.current,"uuid":Uuid::new_v4(),"is_error":false,"subtype":"success"});
                a.apply(&result).unwrap();
                if k + 1 < n {
                    a.state.context_tokens = Some(1_000_000);
                }
            }
            let saved = session.queue().unwrap();
            assert!(saved.head.is_none());
            assert!(
                !store
                    .history(key.0, key.1)
                    .unwrap()
                    .iter()
                    .any(|m| m.role == "user"),
                "maintenance froze A"
            );
            if k + 1 < n {
                r.change_queue(
                    &store,
                    t,
                    Resume {
                        version: saved.version,
                    },
                )
                .unwrap();
            }
        }
        if mode == "restart" {
            r.shutdown();
            startup = store.recover_open().unwrap();
            r = controlled(fixture, 5);
            r.open(&store, &startup, key.0);
            t = target(&r, &store, key);
        }
        let revision = || {
            session.queue().unwrap().items[0]["revision"]
                .as_u64()
                .unwrap()
        };
        let edit = |change| r.change_queue(&store, t, change);
        if mode == "remove" {
            edit(Remove {
                item_id,
                revision: revision(),
            })
            .unwrap();
            assert_eq!(received(&store, key).len(), n);
            assert!(session.queue().unwrap().results.is_empty());
            assert_eq!(
                json!(
                    store
                        .list_task_history(key.0, Uuid::new_v4(), None)
                        .unwrap()
                )["rows"],
                json!([])
            );
            r.shutdown();
            continue;
        }
        let editor_id = Uuid::new_v4();
        let stale = revision();
        edit(Begin {
            item_id,
            revision: stale,
            editor_id,
        })
        .unwrap();
        let replace = |revision| Save {
            item_id,
            revision,
            editor_id,
            text: "edited-B".into(),
            attachments: vec![upload("new.png", &pixel(9))],
        };
        assert!(edit(replace(stale)).is_err());
        let before = session.queue().unwrap();
        crate::storage::tests::failing("queue.json", crate::storage::tests::Fault::Replace, || {
            edit(replace(revision()))
        });
        assert_eq!(session.queue().unwrap().items, before.items);
        assert_eq!(received(&store, key).len(), n);
        let (text, name, old, v) = if mode == "cancel" {
            edit(Cancel {
                item_id,
                revision: revision(),
                editor_id,
            })
            .unwrap();
            ("original-A", "old.png", "edited-B", 4)
        } else {
            edit(replace(revision())).unwrap();
            ("edited-B", "new.png", "original-A", 9)
        };
        if mode == "edited-gap" {
            // Crash during a second maintenance turn after editing. Only the
            // later real payload may carry B's image or create its user row.
            locked(&slot).state.context_tokens = Some(1_000_000);
            edit(Resume {
                version: session.queue().unwrap().version,
            })
            .unwrap();
            let q = saved(&store, t, |q| q.items[0]["phase"] == "written");
            assert_eq!(q.items[0]["autoCompacting"], true);
            let execution_id = serde_json::from_value(q.items[0]["executionId"].clone()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            while received(&store, key).len() < 2 {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
            n += 1;
            r.shutdown();
            startup = store.recover_open().unwrap();
            r = controlled(fixture, 5);
            r.open(&store, &startup, key.0);
            t = target(&r, &store, key);
            let held = session.queue().unwrap();
            assert_eq!(held.items[0]["state"], "unknown");
            r.change_queue(
                &store,
                t,
                RetryStep {
                    version: held.version,
                    execution_id,
                },
            )
            .unwrap();
            assert_eq!(received(&store, key).len(), n);
        }
        r.change_queue(
            &store,
            t,
            Resume {
                version: session.queue().unwrap().version,
            },
        )
        .unwrap();
        let q = saved(&store, t, |q| q.results.len() == 1);
        let frames = received(&store, key);
        assert_eq!(frames.len(), n + 1);
        assert!(
            frames[..n]
                .iter()
                .all(|f| f["text"] == "/compact" && f["content"].as_array().unwrap().len() == 1)
        );
        assert_eq!(frames[n]["text"], text);
        assert_eq!(
            frames[n]["content"][0]["source"]["data"],
            STANDARD.encode(pixel(v))
        );
        let history = store.history(key.0, key.1).unwrap();
        let users: Vec<_> = history.iter().filter(|m| m.role == "user").collect();
        assert_eq!(users.len(), 1);
        assert_eq!(users[0].segments[0].text, format!("{text}\n{name}"));
        let md = history_markdown(&store, &startup, key.0, key.1, &labels()).unwrap();
        assert!(
            md.contains(text) && md.contains(name) && !md.contains(old) && !md.contains("/compact")
        );
        let batch = json!(startup.view(&store, key.0, key.1).unwrap().queue)["batch"].clone();
        assert_eq!(batch["rows"][0]["title"], text);
        assert_eq!(batch["completed"], 1);
        let query = Uuid::new_v4();
        let page = json!(store.list_task_history(key.0, query, None).unwrap());
        let target = Target::History {
            snapshot_id: query,
            entry_id: serde_json::from_value(page["rows"][0]["entryId"].clone()).unwrap(),
        };
        let body = json!(
            store
                .read_task_detail(key.0, Uuid::new_v4(), target)
                .unwrap()
        );
        if mode == "edited-gap" {
            assert_eq!(body["detail"]["missingReplies"], true);
        }
        assert_eq!(body["detail"]["original"], text);
        assert_eq!(body["detail"]["attachments"], json!([name]));
        assert_eq!(q.submissions.len(), 1);
        assert_eq!(q.version, session.queue().unwrap().version);
        assert_eq!(frames, received(&store, key));
        println!("maintenance={n} mode={mode} real payload=1 result=1 reads delta=0");
        r.shutdown();
    }
}

#[test]
fn replacement_and_image_only_frames() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let key = (p.project_id, Area::Main);
    let t = target(&r, &store, key);
    let other = target(&r, &store, (key.0, Area::Parallel));
    let session = store.session(key.0, key.1).unwrap();
    let edit = |op| r.change_queue(&store, t, op);
    edit(Pause {
        version: session.queue().unwrap().version,
    })
    .unwrap();
    let mut request = input(&store, t, "old");
    request.attachments = vec![upload("old.png", &pixel(4)), upload("keep.png", &pixel(9))];
    let receipt = r.submit_text(&store, request.clone()).unwrap();
    assert_eq!(receipt.kind, ReceiptKind::Saved);
    assert_eq!(r.submit_text(&store, request.clone()).unwrap(), receipt);
    request.attachments.reverse();
    assert!(r.submit_text(&store, request).is_err());
    let item_id = receipt.item_id;
    let editor_id = Uuid::new_v4();
    edit(Begin {
        item_id,
        revision: 1,
        editor_id,
    })
    .unwrap();
    let old = session.queue().unwrap();
    let files = crate::runtime::attachments::manifest(&old.items[0]).unwrap();
    let preview = |area, rev| r.preview_attachment(&store, area, item_id, rev, files[0].id);
    assert!(preview(other, 2).is_err());
    assert!(preview(t, 1).is_err());
    let expected = format!("data:image/png;base64,{}", STANDARD.encode(pixel(4)));
    assert_eq!(preview(t, 2).unwrap(), expected);
    let replace = |attachments| {
        edit(Save {
            item_id,
            revision: 2,
            editor_id,
            text: String::new(),
            attachments,
        })
    };
    assert_eq!(
        replace(vec![
            upload("new.png", &pixel(12)),
            upload("broken.png", b"bad")
        ]),
        Err(Error::Attachment)
    );
    assert_eq!(
        replace(vec![FileInput::Retain {
            resource_id: Uuid::new_v4()
        }]),
        Err(Error::Attachment)
    );
    use crate::storage::tests::{Fault, failing};
    // Check the old revision both before resource publication and after it but before queue replacement.
    for (file, step) in [("attachments", Fault::Full), ("queue.json", Fault::Replace)] {
        failing(file, step, || replace(vec![upload("new.png", &pixel(12))]));
        assert_eq!(session.queue().unwrap().items, old.items);
        assert_eq!(preview(t, 2).unwrap(), expected);
    }
    assert_eq!(session.queue().unwrap().items, old.items);
    assert_eq!(session.queue().unwrap().version, old.version);
    assert_eq!(preview(t, 2).unwrap(), expected);
    let keep = serde_json::from_value(json!({"resourceId":files[1].id})).unwrap();
    replace(vec![keep, upload("new.png", &pixel(12))]).unwrap();
    assert!(preview(t, 2).is_err());
    assert_eq!(session.attachment(&files[0]).unwrap(), pixel(4));
    let mut next = input(&store, t, "caption");
    next.attachments = vec![
        upload("test.md", b"file body"),
        upload("third.png", &pixel(33)),
    ];
    r.submit_text(&store, next).unwrap();
    let mut pure = input(&store, t, "");
    pure.attachments = vec![upload("single.png", &pixel(5))];
    r.submit_text(&store, pure).unwrap();
    edit(Resume {
        version: session.queue().unwrap().version,
    })
    .unwrap();
    let q = saved(&store, t, |q| q.results.len() == 3);
    assert!(q.items.is_empty());
    let batch = &json!(startup.view(&store, key.0, key.1).unwrap().queue)["batch"];
    assert_eq!(batch["total"], 3);
    assert_eq!(batch["completed"], 3);
    assert_eq!(batch["rows"][0]["title"], "keep.png");
    assert_eq!(batch["rows"][0]["attachmentCount"], 2);
    assert_eq!(batch["rows"][2]["title"], "single.png");
    assert!(!batch.to_string().contains("file body"));
    let frames = received(&store, key);
    assert_eq!(frames.len(), 3);
    let image = |n| json!({"type":"image","source":{"type":"base64","media_type":"image/png","data":STANDARD.encode(pixel(n))}});
    assert_eq!(frames[0]["content"], json!([image(9), image(12)]));
    assert_eq!(
        frames[1]["content"],
        json!([{"type":"text","text":"File: test.md\nfile body"},image(33),{"type":"text","text":"caption"}])
    );
    assert_eq!(frames[2]["content"], json!([image(5)]));
    let md = history_markdown(&store, &startup, key.0, key.1, &labels()).unwrap();
    assert!(md.contains("keep.png\nnew.png") && md.contains("single.png"));
    assert!(!md.contains("old.png") && !md.contains("file body") && !md.contains("base64"));
}

/// A same-length disk change defeats size-only checks. The head and its successors stay unsent until repair.
#[test]
fn corrupted_image_holds_caption_and_successor() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let key = (p.project_id, Area::Main);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let edit = |op| r.change_queue(&store, t, op);
    edit(Pause {
        version: session.queue().unwrap().version,
    })
    .unwrap();
    let mut request = input(&store, t, "must not send alone");
    request.attachments = vec![upload("a.png", &pixel(7)), upload("b.png", &pixel(8))];
    let item_id = r.submit_text(&store, request).unwrap().item_id;
    r.submit_text(&store, input(&store, t, "after")).unwrap();
    let q = session.queue().unwrap();
    let files = crate::runtime::attachments::manifest(&q.items[0]).unwrap();
    let mut bytes = session.attachment(&files[1]).unwrap();
    bytes[12] ^= 1;
    fs::write(
        profile(&store, key)
            .parent()
            .unwrap()
            .join("attachments")
            .join(files[1].id.to_string()),
        bytes,
    )
    .unwrap();
    edit(Resume { version: q.version }).unwrap();
    let held = session.queue().unwrap();
    assert!(held.head.is_none() && held.results.is_empty());
    assert_eq!(held.paused.as_deref(), Some("attachment"));
    let summary = json!(startup.view(&store, key.0, key.1).unwrap().queue);
    assert_eq!(summary["batch"]["phase"], "paused");
    assert_eq!(summary["batch"]["total"], 2);
    assert_eq!(summary["batch"]["rows"][0]["attachmentCount"], 2);
    assert!(!summary["batch"].to_string().contains("resourceId"));
    assert_eq!(held.items[0]["failureReason"], "attachment");
    assert_eq!(held.items[0]["state"], "waiting");
    assert!(
        edit(Resume {
            version: held.version
        })
        .is_err()
    );
    assert!(
        r.preview_attachment(&store, t, item_id, 1, files[1].id)
            .is_err()
    );
    let editor_id = Uuid::new_v4();
    edit(Begin {
        item_id,
        revision: 1,
        editor_id,
    })
    .unwrap();
    edit(Save {
        item_id,
        revision: 2,
        editor_id,
        text: "repaired".into(),
        attachments: vec![
            FileInput::Retain {
                resource_id: files[0].id,
            },
            upload("c.png", &pixel(22)),
        ],
    })
    .unwrap();
    let repaired = session.queue().unwrap();
    assert_eq!(repaired.paused.as_deref(), Some("manual"));
    assert!(repaired.items[0]["failureReason"].is_null() && received(&store, key).is_empty());
    edit(Resume {
        version: repaired.version,
    })
    .unwrap();
    saved(&store, t, |q| q.results.len() == 2);
    let frames = received(&store, key);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["text"], "repaired");
    assert_eq!(
        frames[0]["content"][1]["source"]["data"],
        STANDARD.encode(pixel(22))
    );
    assert_eq!(frames[1]["text"], "after");
}

/// Invalid upload batches get neither a saved receipt nor permission to clear the prior draft.
#[test]
fn reject_bad_batch_and_foreign_draft_reference() {
    let (_tmp, store, [p, _], startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let key = (p.project_id, Area::Main);
    let t = target(&r, &store, key);
    let session = store.session(key.0, key.1).unwrap();
    let other = store.session(key.0, Area::Parallel).unwrap();
    let old = other
        .store_attachment("private.png".into(), &pixel(5))
        .unwrap();
    other
        .save_draft(0, "parallel draft".into(), vec![old.clone()])
        .unwrap();
    session.save_draft(0, "own draft".into(), vec![]).unwrap();
    for bad in [
        vec![upload("a.png", &pixel(1)), upload("b.png", b"bad")],
        vec![upload("../fake.txt", b"secret")],
        vec![upload(
            "fake.jpg",
            b"\xff\xd8\xffinvalid-image-buffer\xff\xd9",
        )],
        vec![upload("fake.gif", b"GIF89a-not-a-frame;")],
        vec![upload("fake.webp", b"RIFF\x0c\0\0\0WEBPVP8 fake")],
        vec![upload("binary", b"a\0b")],
        vec![upload("file", b"1"); 6],
        vec![FileInput::Retain {
            resource_id: old.id,
        }],
    ] {
        let mut request = input(&store, t, "caption");
        request.attachments = bad;
        let id = request.submission_id;
        assert_eq!(r.submit_text(&store, request), Err(Error::Attachment));
        assert!(r.lookup_submission(&store, t, id).unwrap().is_none());
    }
    assert_eq!(session.draft().unwrap().text, "own draft");
    assert!(session.queue().unwrap().items.is_empty() && received(&store, key).is_empty());
}

/// Run the production launcher against an ephemeral local model only. Check what passed the relay,
/// not merely the bytes given to the child process. No user profile, model key or external API is used.
#[test]
#[ignore = "requires installed CLI; sends synthetic pixels to a disposable loopback host only"]
fn installed_cli_images() {
    use super::streaming::{event, read_request};
    use crate::storage::{Protocol, ProviderEdit};
    use std::{io::Write, net::TcpListener};
    let (_tmp, store, [p, _], _) = setup();
    let key = (p.project_id, Area::Main);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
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
        for n in 0..2 {
            let (mut socket, body) = read_request(&listener);
            let parts = body["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_array()
                .unwrap();
            let images = parts
                .iter()
                .filter(|part| part["type"] == "image")
                .map(|part| part["source"]["data"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            if n == 0 {
                assert_eq!(
                    images,
                    [STANDARD.encode(pixel(10)), STANDARD.encode(pixel(20))]
                );
                assert!(!parts.iter().any(|p| p["text"] == "attachment"));
            } else {
                assert_eq!(images, [STANDARD.encode(pixel(30))]);
                assert!(
                    parts
                        .iter()
                        .any(|p| p["text"] == "File: note.md\nfixture text")
                );
                assert!(parts.iter().any(|p| {
                    p["text"]
                        .as_str()
                        .is_some_and(|s| s.trim_end() == "caption")
                }));
            }
            println!(
                "loopback request {}: {} image(s), original bytes, ordered",
                n + 1,
                images.len()
            );
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").unwrap();
            event(
                &mut socket,
                json!({"type":"message_start","message":{"id":format!("msg_{n}"),"type":"message","model":"fixture","role":"assistant","content":[],"usage":{"input_tokens":11,"output_tokens":0},"stop_reason":null}}),
            );
            event(
                &mut socket,
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            );
            event(
                &mut socket,
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"local result"}}),
            );
            event(&mut socket, json!({"type":"content_block_stop","index":0}));
            event(
                &mut socket,
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":4}}),
            );
            event(&mut socket, json!({"type":"message_stop"}));
        }
    });
    let installation = environment::stage_fixture(&store).unwrap();
    println!("Private CLI: {}", installation.tools[0].package.version);
    let r = Runtimes::default();
    r.configure(installation.program);
    let startup = store.recover_open().unwrap();
    r.open(&store, &startup, key.0);
    let state = wait(&r, key, Status::Idle);
    assert!(state.execution_ready);
    let session = store.session(key.0, key.1).unwrap();
    let t = QueueTarget {
        project_id: key.0,
        chat_area: key.1,
        generation: state.generation,
        queue_id: session.queue().unwrap().queue_id,
    };
    for (n, (text, files)) in [
        (
            "",
            vec![
                upload("first.png", &pixel(10)),
                upload("second.png", &pixel(20)),
            ],
        ),
        (
            "caption",
            vec![
                upload("note.md", b"fixture text"),
                upload("third.png", &pixel(30)),
            ],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut turn = input(&store, t, text);
        turn.attachments = files;
        r.submit_text(&store, turn).unwrap();
        let queue = saved(&store, t, |q| q.results.len() > n || q.paused.is_some());
        assert_eq!(
            queue.results.get(n).map(|result| &result["status"]),
            Some(&json!("succeeded"))
        );
    }
    worker.join().unwrap();
}

/// Use fixed, non-secret display labels for export tests; provider names and IDs are not labels.
fn labels() -> [String; 6] {
    ["用户", "助手", "完成", "失败", "取消", "未知"].map(str::to_owned)
}

/// Reset refuses pending work, rotates only the original session and leaves both transcripts and drafts alone.
#[test]
fn reset_and_export_are_scoped() {
    let (_tmp, store, [p, _], mut startup) = setup();
    let r = controlled(fixture, 4);
    r.open(&store, &startup, p.project_id);
    let key = (p.project_id, Area::Main);
    let t = target(&r, &store, key);
    let other = target(&r, &store, (p.project_id, Area::Parallel));
    let session = store.session(key.0, key.1).unwrap();
    let parallel = store.session(key.0, Area::Parallel).unwrap();
    let prior = session.context().unwrap();
    let parallel_context = parallel.context().unwrap();
    let version = session.queue().unwrap().version;
    let file = parallel
        .store_attachment("secret.png".into(), &pixel(10))
        .unwrap();
    parallel
        .save_draft(0, "other draft".into(), vec![file.clone()])
        .unwrap();
    session.save_draft(0, "keep draft".into(), vec![]).unwrap();
    r.change_queue(&store, t, Pause { version }).unwrap();
    r.submit_text(
        &store,
        input(
            &store,
            t,
            "find this\nAuthorization: Bearer never-export\n![x](https://example.invalid/x)",
        ),
    )
    .unwrap();
    let v = session.queue().unwrap().version;
    assert!(matches!(
        r.reset_context(&store, &mut startup, t, v),
        Err(Error::ProjectBusy)
    ));
    assert_eq!(session.context().unwrap().generation, prior.generation);
    r.change_queue(&store, t, Resume { version: v }).unwrap();
    let done = saved(&store, t, |q| q.results.len() == 1);
    r.change_queue(
        &store,
        other,
        Pause {
            version: parallel.queue().unwrap().version,
        },
    )
    .unwrap();
    r.submit_text(&store, input(&store, other, "parallel pending"))
        .unwrap();
    let export = |s: &Startup| history_markdown(&store, s, key.0, key.1, &labels()).unwrap();
    let md = export(&startup);
    assert!(
        md.contains("## 用户\n\nfind this") && md.contains("[redacted]") && md.contains("\\![x]")
    );
    assert!(!md.contains("never-export") && !md.contains("draft") && !md.contains("parallel"));
    let destination = _tmp.path().join("transcript.md");
    fs::write(&destination, "original").unwrap();
    assert!(save_markdown(&destination, "").is_err());
    assert!(save_markdown(&_tmp.path().join("bad.json"), &md).is_err());
    assert_eq!(fs::read_to_string(&destination).unwrap(), "original");
    save_markdown(&destination, &md).unwrap();
    assert_eq!(fs::read_to_string(&destination).unwrap(), md);
    assert!(r.reset_context(&store, &mut startup, t, version).is_err());
    use crate::storage::tests::{Fault, failing};
    failing("context.json", Fault::Replace, || {
        r.reset_context(&store, &mut startup, t, done.version)
    });
    assert_eq!(session.context().unwrap().generation, prior.generation);
    assert_eq!(wait(&r, key, Status::Idle).generation, t.generation);
    let next = r
        .reset_context(&store, &mut startup, t, done.version)
        .unwrap();
    let fresh = target(&r, &store, key);
    assert!(next.generation > t.generation && fresh.generation == next.generation);
    assert_eq!(session.context().unwrap().generation, prior.generation + 1);
    assert!(session.context().unwrap().resume_id.is_none());
    assert_eq!(export(&startup), md);
    assert_eq!(session.draft().unwrap().text, "keep draft");
    assert_eq!(
        parallel.context().unwrap().generation,
        parallel_context.generation
    );
    assert_eq!(parallel.draft().unwrap().text, "other draft");
    assert_eq!(
        parallel
            .attachment(&parallel.draft().unwrap().attachments[0])
            .unwrap(),
        pixel(10)
    );
    assert_eq!(
        parallel.queue().unwrap().items[0]["text"],
        "parallel pending"
    );
    assert_eq!(
        target(&r, &store, (key.0, Area::Parallel)).generation,
        other.generation
    );
    assert!(r.submit_text(&store, input(&store, t, "stale")).is_err());
    r.submit_text(&store, input(&store, fresh, "new context"))
        .unwrap();
    saved(&store, fresh, |q| q.results.len() == 2);
    let frames = received(&store, key);
    assert_eq!(frames.len(), 2);
    assert_ne!(frames[0]["session"], frames[1]["session"]);
    assert_eq!(frames[1]["text"], "new context");
    assert!(export(&startup).contains("new context"));
}
