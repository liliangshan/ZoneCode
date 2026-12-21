//! A configuration rollback cannot rewind a queue or its idempotency ledger.
use super::*;

#[test]
fn restore_before_completion_does_not_requeue_after_restart() {
    let (tmp, store, [project, _], startup) = setup();
    let key = (project.project_id, Area::Main);
    let backup = tmp.path().join("before.zcbackup");
    let r = controlled(fixture, 4);
    r.open(&store, &startup, key.0);
    let t = target(&r, &store, key);
    let mut sent = input(&store, t, "A");
    let first = r.submit_text(&store, sent.clone()).unwrap();
    // Take the old configuration while A is still waiting, with B queued behind it.
    r.submit_text(&store, input(&store, t, "B")).unwrap();
    store.backup_config(&backup).unwrap();
    let plan = store.preview_restore(&backup).unwrap();
    answer(&r, first.execution.unwrap());
    let done = saved(&store, t, |q| q.results.len() == 2 && q.items.is_empty());
    assert_eq!(received(&r, &store, t), ["A", "B"]);
    let log = profile(&store, key).join("received.jsonl");
    let prior = fs::read(&log).unwrap();
    let queue = tmp
        .path()
        .join(format!("data/sessions/{}/main/queue.json", key.0));
    let original = fs::read(&queue).unwrap();
    r.shutdown();
    drop(r);
    let token = plan.token;
    store.restore_config(plan, token).unwrap();
    assert_eq!(fs::read(&queue).unwrap(), original);
    drop(store);
    let reopened = Store::open(&tmp.path().join("data")).unwrap();
    let new = controlled(fixture, 4);
    new.open(&reopened, &reopened.recover_open().unwrap(), key.0);
    let next = target(&new, &reopened, key);
    sent.generation = next.generation;
    assert_eq!(
        new.lookup_submission(&reopened, next, first.submission_id)
            .unwrap()
            .as_ref(),
        Some(&first)
    );
    assert_eq!(new.submit_text(&reopened, sent).unwrap(), first);
    let now = reopened.session(key.0, key.1).unwrap().queue().unwrap();
    assert!(now.items.is_empty() && now.head.is_none());
    assert_eq!(now.results, done.results);
    assert_eq!(now.submissions, done.submissions);
    assert_eq!(now.pending_reports, done.pending_reports);
    assert_eq!(fs::read(&queue).unwrap(), original);
    new.shutdown();
    assert_eq!(fs::read(&log).unwrap(), prior);
    println!(
        "restore after A+B: results=2 waiting=0 additional CLI writes=0; original receipt recovered"
    );
}
