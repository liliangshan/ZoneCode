use super::*;
use crate::storage::{Event, Project, write};

fn fixture() -> (tempfile::TempDir, Store, [Project; 2]) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("app")).unwrap();
    let projects = ["one", "two"].map(|k| {
        let path = tmp.path().join(k).join("same");
        fs::create_dir_all(&path).unwrap();
        store.register(&path).unwrap()
    });
    (tmp, store, projects)
}

// Use real private files and production sealing, with deterministic completion times.
fn seed(store: &Store, project: Uuid, area: Area, range: std::ops::Range<usize>) {
    let session = store.session(project, area).unwrap();
    let mut q = session.queue().unwrap();
    let mut n = 0;
    for i in range {
        let item = Uuid::new_v4();
        let exec = Uuid::new_v4();
        let sub = Uuid::new_v4();
        let exec_info =
            json!({"projectId":project,"chatArea":area,"generation":1,"executionId":exec});
        let original = format!("同一标题\n{project}-{i}");
        q.items = vec![json!({"itemId":item,"submissionId":sub,"text":original,"attachments":[]})];
        q.submissions.push(json!({"projectId":project,"chatArea":area,"queueId":q.queue_id,"itemId":item,"submissionId":sub,"execution":exec_info,"displayAnchor":exec,"displayBatchId":item,"displayMember":true,"displaySource":"local"}));
        q.results.push(
            json!({"status":"succeeded","executionId":exec,"itemId":item,"completedAtMs":1000+i/5}),
        );
        let req = Uuid::new_v4();
        let answer = format!("{}甲", "答".repeat(180));
        let event = |sequence, role: &str, message_id, text, result_id, request_trace| Event {
            sequence,
            created_at: 1000,
            role: role.into(),
            message_id,
            text,
            segment_id: None,
            result_id,
            request_trace,
            attachments: vec![],
            image_result: None,
            usage: None,
        };
        let trace = json!({"format":1,"executionId":exec,"task":{"queueId":q.queue_id,"itemId":item,"anchorId":exec,"viewRevision":1999999,"tools":[],"compaction":false,"truncated":false},"requests":[{"executionId":exec,"modelRequestId":req,"ordinal":0,"origin":"main","state":"completed","usageRevision":0}],"spans":[{"segment":0,"modelRequestId":req,"end":answer.len()}],"finalSegments":[0]});
        session
            .append(&[
                event(
                    n + 1,
                    "user",
                    format!("cli-user-{exec}"),
                    original,
                    None,
                    None,
                ),
                event(
                    n + 2,
                    "assistant",
                    format!("cli-reply-{exec}"),
                    answer,
                    Some(exec.to_string()),
                    Some(trace),
                ),
            ])
            .unwrap();
        n += 2;
        seal(&session, &mut q, project, area, exec);
        assert_eq!(q.results.last().unwrap()["taskDetail"]["format"], 1);
    }
    q.items.clear();
    q.version += 1;
    write(
        &store
            .conversation_dir(project, Location::Original(area))
            .unwrap()
            .join("queue.json"),
        &q,
    )
    .unwrap();
}
fn entry(store: &Store, project: Uuid) -> Target {
    let snapshot_id = Uuid::new_v4();
    let page = store.list_task_history(project, snapshot_id, None).unwrap();
    Target::History {
        snapshot_id,
        entry_id: page.rows[0].entry_id,
    }
}
#[test]
fn ended_delivery_is_local_history_not_an_ack_or_a_new_task() {
    let (_tmp, store, [project, _]) = fixture();
    let project = project.project_id;
    seed(&store, project, Area::Main, 0..2);
    let session = store.session(project, Area::Main).unwrap();
    let mut q = session.queue().unwrap();
    let scope = "a".repeat(64);
    q.submissions[0]["displaySource"] = json!("shared");
    q.submissions[0]["sharedScope"] = json!(scope);
    q.results[0]["sharedScope"] = json!(scope);
    q.results[0]["createdAt"] = json!(1000);
    let run = &q.results[0]["executionId"];
    let report = json!({"projectId": project, "chatArea":"main", "queueId":q.queue_id, "itemId":q.results[0]["itemId"],
        "executionId":run, "runId":run, "status":"succeeded", "occurredAt":1000, "sharedScope":scope});
    q.pending_reports.push(report.clone());
    let file = store
        .conversation_dir(project, Location::Original(Area::Main))
        .unwrap()
        .join("queue.json");
    write(&file, &q).unwrap();
    let history = || {
        store
            .list_task_history(project, Uuid::new_v4(), None)
            .unwrap()
    };
    assert!(history().rows.iter().all(|r| r.ended_reason.is_none()));
    session.retire_report(&report, "moved", None).unwrap();
    let bytes = fs::read(&file).unwrap();
    let page = history();
    let row = page.rows.iter().find(|r| r.ended_reason.is_some()).unwrap();
    assert_eq!(row.ended_reason, Some("moved"));
    assert_eq!(row.outcome, "succeeded");
    assert_eq!(
        page.rows
            .iter()
            .filter(|r| r.ended_reason.is_some())
            .count(),
        1
    );
    let serialized = json!(page).to_string();
    assert!(!serialized.contains(&scope) && !serialized.contains("sharedProvenance"));
    assert_eq!(fs::read(file).unwrap(), bytes);
    let after = session.queue().unwrap();
    assert!(after.pending_reports.is_empty() && after.items.is_empty());
    assert_eq!(after.version, q.version);
    assert_eq!(after.results.len(), 2);
    assert_eq!(
        ended_reason(&json!({"undelivered":{"reason":"untrusted"}})),
        Some("unknown")
    );
}

#[test]
fn same_name_two_chats_snapshot_pagination_and_expiry() {
    let (_tmp, store, [a, b]) = fixture();
    let project = a.project_id;
    let other = b.project_id;
    assert_eq!(a.display_name, b.display_name);
    for id in [project, other] {
        seed(&store, id, Area::Main, 0..11);
        seed(&store, id, Area::Parallel, 11..21);
    }
    let query = Uuid::new_v4();
    for (id, foreign) in [(project, other), (other, project)] {
        let mut cursor = None;
        let mut seen = HashSet::new();
        let mut chats = HashSet::new();
        let mut prior = u64::MAX;
        for count in [10, 10, 1] {
            let page = store.list_task_history(id, query, cursor).unwrap();
            assert_eq!(page.rows.len(), count);
            for row in page.rows {
                assert!(prior >= row.completed_at_ms);
                prior = row.completed_at_ms;
                assert_eq!(row.title, "同一标题");
                chats.insert(row.conversation);
                let target = Target::History {
                    snapshot_id: query,
                    entry_id: row.entry_id,
                };
                assert!(
                    store
                        .read_task_detail(foreign, Uuid::new_v4(), target)
                        .is_err()
                );
                let result = store.read_task_detail(id, Uuid::new_v4(), target).unwrap();
                let text = result.detail.unwrap().original;
                assert!(text.contains(&id.to_string()));
                assert!(seen.insert(text));
            }
            cursor = page.next_cursor;
            if cursor.is_some() {
                assert!(store.list_task_history(foreign, query, cursor).is_err());
                assert!(store.list_task_history(id, Uuid::new_v4(), cursor).is_err());
            }
        }
        assert!(cursor.is_none());
        assert_eq!((seen.len(), chats.len()), (21, 2));
        println!("two conversations, 10 + 10 + 1, 21 distinct verified bodies");
    }
    let mut index = store.task_history.lock().unwrap();
    let snapshot = index.snapshots.get_mut(&(project, query)).unwrap();
    snapshot.created -= TTL;
    let cursor = *snapshot.cursors.keys().next().unwrap();
    drop(index);
    assert!(
        store
            .list_task_history(project, query, Some(cursor))
            .is_err()
    );
}

#[test]
fn wrong_tail_replaced_result_legacy_links_and_index_failure_are_read_only() {
    let (tmp, store, [mut p, _]) = fixture();
    let project = p.project_id;
    seed(&store, project, Area::Main, 0..2);
    let target = entry(&store, project);
    let dir = store
        .conversation_dir(project, Location::Original(Area::Main))
        .unwrap();
    let path = dir.join("messages.jsonl");
    let queue = dir.join("queue.json");
    let bytes = fs::read_to_string(&path).unwrap();
    let saved = fs::read(&queue).unwrap();
    let read = |t| {
        store
            .read_task_detail(project, Uuid::new_v4(), t)
            .map(|r| json!(r))
    };
    assert!(
        read(target).unwrap()["detail"]["answer"]
            .as_str()
            .unwrap()
            .ends_with('甲')
    );
    fs::write(&path, bytes.replace('甲', "乙")).unwrap();
    assert_eq!(read(target).unwrap()["state"], "invalid");
    fs::write(&path, bytes.replace("\"format\":1", "\"format\":2")).unwrap();
    assert_eq!(read(target).unwrap()["state"], "invalid");
    fs::remove_file(&path).unwrap();
    assert_eq!(read(target).unwrap()["state"], "missing");
    let extra = tmp.path().join("outside");
    fs::write(&extra, &bytes).unwrap();
    fs::hard_link(&extra, &path).unwrap();
    #[cfg(unix)]
    assert_eq!(read(target).unwrap()["state"], "invalid");
    fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&extra, &path).unwrap();
        assert_eq!(read(target).unwrap()["state"], "invalid");
        fs::remove_file(&path).unwrap();
    }
    fs::write(&path, &bytes).unwrap();
    let mut q: Queue = serde_json::from_slice(&saved).unwrap();
    let meta = q.results[0]["taskDetail"].take();
    q.results[0]["taskDetail"] = q.results[1]["taskDetail"].take();
    q.results[1]["taskDetail"] = meta;
    write(&queue, &q).unwrap();
    assert!(read(target).is_err());
    assert_eq!(read(entry(&store, project)).unwrap()["state"], "invalid");
    for r in &mut q.results {
        r.as_object_mut().unwrap().remove("taskDetail");
    }
    write(&queue, &q).unwrap();
    let old = fs::read(&queue).unwrap();
    assert_eq!(
        read(entry(&store, project)).unwrap()["state"],
        "unavailable"
    );
    assert_eq!(fs::read(&queue).unwrap(), old);
    fs::write(&queue, b"bad").unwrap();
    assert!(
        store
            .list_task_history(project, Uuid::new_v4(), None)
            .is_err()
    );
    assert_eq!(fs::read(&queue).unwrap(), b"bad");
    fs::write(&queue, &saved).unwrap();
    let project_path = store.root.join(format!("projects/{project}.json"));
    p.state = ProjectState::Archived;
    write(&project_path, &p).unwrap();
    assert_eq!(read(entry(&store, project)).unwrap()["state"], "ready");
    p.removed = true;
    write(&project_path, &p).unwrap();
    assert!(
        store
            .list_task_history(project, Uuid::new_v4(), None)
            .is_err()
    );
    assert!(read(target).is_err());
    assert_eq!(fs::read(&queue).unwrap(), saved);
    assert_eq!(fs::read_to_string(path).unwrap(), bytes);
}

#[test]
fn unverified_work_is_not_an_entry() {
    let (_tmp, store, [p, _]) = fixture();
    let project = p.project_id;
    seed(&store, project, Area::Main, 0..1);
    let loc = Location::Original(Area::Main);
    let source = store.conversation_queue(project, loc).unwrap();
    let indexed = |q: &Queue| entries(project, loc, q, || Ok(())).unwrap().len();
    for key in ["executionId", "queueId", "itemId", "projectId"] {
        let mut q = source.clone();
        q.results[0][key] = json!(Uuid::new_v4());
        assert_eq!(indexed(&q), 0);
    }
    let mut q = source.clone();
    q.submissions[0]["execution"]["chatArea"] = json!("parallel");
    assert_eq!(indexed(&q), 0);
    let mut q = source.clone();
    q.submissions[0]["displayMember"] = json!(false);
    assert_eq!(indexed(&q), 0);
    let mut q = source.clone();
    q.items.push(q.results[0].clone());
    assert_eq!(indexed(&q), 0);
    let mut q = source.clone();
    q.results[0]["status"] = json!("unknown");
    assert_eq!(indexed(&q), 0);
    q.results[0]["reviewed"] = json!(true);
    assert_eq!(indexed(&q), 1);
    let path = store
        .conversation_dir(project, loc)
        .unwrap()
        .join("queue.json");
    write(&path, &q).unwrap();
    let d = store
        .read_task_detail(project, Uuid::new_v4(), entry(&store, project))
        .unwrap();
    assert!(d.detail.is_none());
    assert_eq!(d.state, "skipped");
}
