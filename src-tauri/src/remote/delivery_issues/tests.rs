//! Results that wait, as the window explains them. The accounts, computers and directories are invented and nothing here has
//! a network, but the queues are those of the real runtime.
use super::*;
use crate::{
    remote::{Machine, Route, registration::tests::offer_model},
    storage::{
        CloseDecision, CloseIntent, CloseKind, ProjectAction,
        tests::{Fault, inject},
    },
};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::{sync::watch, time::timeout};

const BOTH: [Area; 2] = [Area::Main, Area::Parallel];

fn account(user: &str) -> Account {
    Account {
        route: Route::Cn,
        email: "fixture@example.invalid".into(),
        user_id: user.into(),
        token: "test-session".into(),
        expires_at: 4_102_444_800_000,
    }
}

fn machine(id: &str, version: u64) -> Machine {
    Machine {
        id: id.into(),
        name: id.into(),
        identity_version: version,
        credential: "test-machine".into(),
        host: None,
        different: Vec::new(),
    }
}

/// One open directory that this application may work with, and a CLI in both chats.
struct Fixture {
    office: Office,
    store: Store,
    runtimes: Runtimes,
    project: Uuid,
    root: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(&root.path().join("data")).unwrap();
        offer_model(&store);
        let folder = root.path().join("demo");
        std::fs::create_dir(&folder).unwrap();
        let project = store.register(&folder).unwrap().project_id;
        store.office_conversation(project).unwrap();
        let mut office = Office::new(false);
        let state = Arc::get_mut(&mut office.session).unwrap().get_mut();
        state.user = Some(account("u"));
        state.machine = Some(machine("a", 4));
        state.checked = true;
        state.set_grant(project, Grant::Authorized);
        Self {
            runtimes: Runtimes::control_fixtures(&store, &[project]),
            office,
            store,
            project,
            root,
        }
    }

    /// Where a message to this chat is authorized now.
    async fn route(&self, area: Area) -> Provenance {
        let state = self.office.session.read().await;
        let place = self.store.office_chats(self.project).unwrap();
        let now = Evidence::of(&state, self.project, area, Some(&place));
        now.route.unwrap()
    }

    /// So many messages from there are done. Their results have not reached the phone.
    fn finish(&self, area: Area, from: &Provenance, count: usize) {
        let target = self.runtimes.control_target((self.project, area));
        let scope = from.scope(self.project, area, target.queue_id);
        self.store.fixture_from(target, &scope, Some(from), count);
    }

    /// Other facts from now on. The window sees another view then.
    async fn change(&self, change: impl FnOnce(&mut Session)) {
        let mut state = self.office.session.write().await;
        change(&mut state);
        state.revise();
    }

    async fn view(&self) -> Value {
        self.office.outbox.read(&self.store);
        json!(self.office.snapshot().await)
    }

    async fn shown(&self) -> Value {
        self.view().await["deliveries"][self.project.to_string()].take()
    }

    /// The only issue that the window shows, with the names of its records.
    async fn issue(&self) -> (Value, Vec<String>) {
        let mut shown = self.shown().await;
        let issues = shown["issues"].as_array_mut().unwrap();
        assert_eq!(issues.len(), 1, "{issues:?}");
        let issue = issues.remove(0);
        let records = issue["records"].as_array().unwrap().iter();
        let names = records.map(|row| row["id"].as_str().unwrap().to_owned());
        let names = names.collect();
        (issue, names)
    }

    /// The user has looked at the present view and confirms it.
    async fn end(&self, area: Area, cause: Cause, records: &[String]) -> Value {
        let revision = self.office.snapshot().await.revision;
        self.end_as(revision, area, cause, records).await
    }

    async fn end_as(&self, seen: Uuid, area: Area, cause: Cause, records: &[String]) -> Value {
        let decision = Decision {
            project_id: self.project,
            chat_area: area,
            cause,
            records: records.to_vec(),
        };
        let (store, runtimes) = (&self.store, &self.runtimes);
        let ended = self.office.end_deliveries(store, runtimes, seen, &decision);
        json!(ended.await)["problem"].take()
    }

    fn queue(&self, area: Area) -> crate::storage::Queue {
        let session = self.store.session(self.project, area).unwrap();
        session.queue().unwrap()
    }

    fn waiting(&self) -> [usize; 2] {
        BOTH.map(|area| self.queue(area).pending_reports.len())
    }

    /// Both queues as they are on the disk.
    fn files(&self) -> [Vec<u8>; 2] {
        let chats = self.root.path().join("data/sessions");
        let chats = chats.join(self.project.to_string());
        BOTH.map(|area| std::fs::read(chats.join(area.name()).join("queue.json")).unwrap())
    }
}

/// Only proof makes a result undeliverable: the computer is registered under a new identity, the controller has given the
/// directory away, or the chat is another one. Whatever is only unknown at the moment waits, and nothing of all this
/// changes a record.
#[tokio::test]
async fn only_proof_makes_a_result_undeliverable() {
    use Cause::*;
    let f = Fixture::new();
    for area in BOTH {
        f.finish(area, &f.route(area).await, 2);
    }
    let files = f.files();
    let project = f.project;
    type Change = Box<dyn FnOnce(&mut Session)>;
    let grant = move |grant: Grant, checked: bool, moved: bool| -> Change {
        Box::new(move |state| {
            state.set_grant(project, grant);
            state.checked = checked;
            state.moved.extend(moved.then_some(project));
        })
    };
    let computer = |next: Option<Machine>, checked: bool, replaced: bool| -> Change {
        Box::new(move |state| {
            (state.machine, state.checked, state.replaced) = (next, checked, replaced)
        })
    };
    let user = |next: Option<Account>| -> Change { Box::new(move |state| state.user = next) };
    let mut expired = account("u");
    expired.expires_at = 1;
    let cases: Vec<(&str, Change, [Cause; 2])> = vec![
        (
            "as before",
            grant(Grant::Authorized, true, false),
            [Granted; 2],
        ),
        (
            "the list failed",
            grant(Grant::Authorized, false, false),
            [Granted; 2],
        ),
        (
            "one chat",
            grant(Grant::MainOnly, true, false),
            [Granted, Revoked],
        ),
        (
            "one chat, unsure",
            grant(Grant::MainOnly, false, false),
            [Granted, Unverified],
        ),
        (
            "withdrawn",
            grant(Grant::Unauthorized, true, false),
            [Revoked; 2],
        ),
        (
            "withdrawn, unsure",
            grant(Grant::Unauthorized, false, false),
            [Unverified; 2],
        ),
        (
            "not read",
            grant(Grant::Unknown, true, false),
            [Unverified; 2],
        ),
        (
            "contradiction",
            grant(Grant::Conflict, true, false),
            [Unclear; 2],
        ),
        ("given away", grant(Grant::Conflict, true, true), [Moved; 2]),
        (
            "given away, unsure",
            grant(Grant::Conflict, false, true),
            [Unverified; 2],
        ),
        (
            "new identity",
            computer(Some(machine("a", 5)), true, false),
            [Identity; 2],
        ),
        (
            "new computer",
            computer(Some(machine("b", 1)), true, false),
            [Identity; 2],
        ),
        (
            "new computer, unsure",
            computer(Some(machine("b", 1)), false, false),
            [Unverified; 2],
        ),
        (
            "restored copy",
            computer(Some(machine("a", 3)), true, false),
            [Unverified; 2],
        ),
        (
            "computer removed",
            computer(None, true, true),
            [Identity; 2],
        ),
        (
            "computer removed, unsure",
            computer(None, false, true),
            [Unregistered; 2],
        ),
        (
            "no computer",
            computer(None, true, false),
            [Unregistered; 2],
        ),
        (
            "another account",
            user(Some(account("v"))),
            [OtherAccount; 2],
        ),
        ("signed out", user(None), [SignedOut; 2]),
        ("login over", user(Some(expired)), [SignedOut; 2]),
        (
            "vault locked",
            Box::new(|state| (state.user, state.locked) = (None, true)),
            [Unverified; 2],
        ),
    ];
    for (name, change, causes) in cases {
        f.change(|state| {
            state.user = Some(account("u"));
            state.machine = Some(machine("a", 4));
            (state.checked, state.replaced, state.locked) = (true, false, false);
            state.moved.clear();
            state.set_grant(project, Grant::Authorized);
            change(state);
        })
        .await;
        let shown = f.shown().await;
        let granted = causes.iter().filter(|cause| **cause == Granted).count();
        assert_eq!(shown["waiting"], 2 * granted, "{name}");
        let expected = BOTH
            .iter()
            .zip(causes)
            .filter(|(_, cause)| *cause != Granted);
        let issues = shown["issues"].as_array().unwrap();
        assert_eq!(issues.len(), expected.clone().count(), "{name}");
        for (issue, (area, cause)) in issues.iter().zip(expected) {
            assert_eq!(issue["chatArea"], json!(area), "{name}");
            assert_eq!(issue["cause"], json!(cause), "{name}");
            assert_eq!(issue["count"], 2, "{name}");
            let standing = match cause {
                Granted => unreachable!(),
                Unverified | Unregistered => "temporarilyUnavailable",
                SignedOut | OtherAccount | Unproven | Unclear | Revoked => "needsReview",
                Moved | Identity | Target => "undeliverable",
            };
            assert_eq!(issue["standing"], standing, "{name}");
            // Nothing is offered for a result that is only late. Another account learns no more than how many there are.
            let rows = issue["records"].as_array().unwrap();
            let offered = if standing == "temporarilyUnavailable" {
                0
            } else {
                2
            };
            assert_eq!(rows.len(), offered, "{name}");
            let own = !matches!(cause, SignedOut | OtherAccount);
            for row in rows {
                assert_eq!(
                    row.as_object().unwrap().len(),
                    if own { 4 } else { 1 },
                    "{name}"
                );
            }
        }
        let text = shown.to_string();
        for area in BOTH {
            for report in &f.queue(area).pending_reports {
                let visible = text.contains(report["executionId"].as_str().unwrap());
                let cause = causes[usize::from(area == Area::Parallel)];
                let own = !matches!(cause, SignedOut | OtherAccount);
                assert_eq!(visible, own && cause.may_end(), "{name}");
            }
        }
        // The route itself is never part of the view.
        assert!(
            !text.contains("file:") && !text.contains("office.machine"),
            "{name}"
        );
    }
    assert_eq!(f.files(), files);
}

/// The chat or the directory is another one now. If the directory cannot be reached at the moment, nobody knows that yet.
#[tokio::test]
async fn another_chat_never_takes_the_place_of_the_first() {
    let edits: [fn(&mut Provenance); 2] = [
        |from| from.path = "file:///moved/demo".into(),
        |from| from.conversation = "another".into(),
    ];
    for edit in edits {
        let f = Fixture::new();
        let mut from = f.route(Area::Main).await;
        edit(&mut from);
        f.finish(Area::Main, &from, 1);
        let (issue, names) = f.issue().await;
        assert_eq!(issue["cause"], "target");
        let [here, away] = ["demo", "away"].map(|name| f.root.path().join(name));
        std::fs::rename(&here, &away).unwrap();
        assert_eq!(f.issue().await.0["cause"], "unverified");
        assert_eq!(f.end(Area::Main, Cause::Target, &names).await, "stale");
        std::fs::rename(&away, &here).unwrap();
        assert_eq!(f.end(Area::Main, Cause::Target, &names).await, Value::Null);
        assert_eq!(f.waiting(), [0, 0]);
    }
}

/// A record of an earlier version has only a digest. Either that is exactly the present route, or nobody can say whose
/// result it is. Then the user decides, and the window shows no more than that there is one.
#[tokio::test]
async fn an_older_record_is_never_ascribed_to_anybody() {
    let f = Fixture::new();
    let from = f.route(Area::Main).await;
    let target = |area| f.runtimes.control_target((f.project, area));
    let main = target(Area::Main);
    let known = from.scope(f.project, Area::Main, main.queue_id);
    f.store.fixture_results(main, &known, 1);
    let unknown = crate::storage::digest(b"an earlier route");
    f.store.fixture_results(target(Area::Parallel), &unknown, 1);
    let shown = f.shown().await;
    assert_eq!(shown["waiting"], 1);
    let (issue, names) = f.issue().await;
    assert_eq!(
        (&issue["cause"], &issue["chatArea"]),
        (&json!("unproven"), &json!("parallel"))
    );
    assert_eq!(issue["records"], json!([{ "id": names[0] }]));
    f.change(|state| state.set_grant(f.project, Grant::Unauthorized))
        .await;
    let shown = f.shown().await;
    assert_eq!(shown["issues"][0]["cause"], "revoked");
    assert_eq!(shown["issues"][1]["cause"], "unproven");
    let parallel = Area::Parallel;
    assert_eq!(f.end(parallel, Cause::Unproven, &names).await, Value::Null);
    assert_eq!(f.waiting(), [1, 0]);
}

/// One confirmation ends the deliveries that the window has shown, for the reason that it has shown, and once. Everything
/// else stays: other results, the other chat, the results themselves and the state of the queue.
#[tokio::test]
async fn only_what_the_user_has_seen_ends() {
    let f = Fixture::new();
    for area in BOTH {
        f.finish(area, &f.route(area).await, 3);
    }
    let (main, parallel) = (Area::Main, Area::Parallel);
    let names = |area: Area| {
        let queue = f.queue(area);
        let rows = queue.pending_reports.iter();
        rows.map(Report::name).collect::<Vec<_>>()
    };
    let (all, aside) = (names(main), names(parallel));
    let files = f.files();

    // They can still be delivered, so there is nothing to confirm.
    for cause in [Cause::Granted, Cause::Moved] {
        assert_eq!(f.end(main, cause, &all[..1]).await, "stale");
    }
    f.change(|state| {
        state.set_grant(f.project, Grant::Conflict);
        state.moved.insert(f.project);
    })
    .await;
    let seen = f.office.snapshot().await.revision;
    let one = &all[1..2];
    for (area, cause, records, problem) in [
        (main, Cause::Unclear, one, "stale"),
        (parallel, Cause::Moved, one, "stale"),
        (main, Cause::Moved, &aside[..1], "stale"),
        (main, Cause::Moved, &["0".repeat(64)][..], "stale"),
        (main, Cause::Moved, &[][..], "invalid"),
        (
            main,
            Cause::Moved,
            &vec![all[1].clone(); LISTED + 1][..],
            "invalid",
        ),
    ] {
        assert_eq!(f.end(area, cause, records).await, problem);
    }
    assert_eq!(
        f.end_as(Uuid::new_v4(), main, Cause::Moved, one).await,
        "stale"
    );
    assert_eq!(f.files(), files, "nothing has been confirmed yet");

    let before = f.queue(main);
    assert_eq!(f.end_as(seen, main, Cause::Moved, one).await, Value::Null);
    let after = f.queue(main);
    assert_eq!(names(main), [all[0].clone(), all[2].clone()]);
    assert_eq!(names(parallel), aside);
    assert_eq!(after.results.len(), 3);
    for (n, (old, new)) in before.results.iter().zip(&after.results).enumerate() {
        let mut same = old.clone();
        if n == 1 {
            assert_eq!(new["undelivered"]["reason"], "moved");
            same["undelivered"] = new["undelivered"].clone();
        }
        assert_eq!(*new, same);
    }
    let rest = |q: &crate::storage::Queue| (q.version, q.paused.clone(), q.head, q.items.len());
    assert_eq!(rest(&before), rest(&after));

    // The same click once more ends nothing else, and neither does one that names it together with others.
    let files = f.files();
    for records in [one, &[all[1].clone(), all[0].clone()]] {
        assert_eq!(f.end(main, Cause::Moved, records).await, "stale");
    }
    assert_eq!(f.files(), files);

    // The directory is granted again, so the rest goes to the phone.
    f.change(|state| {
        state.moved.clear();
        state.set_grant(f.project, Grant::Authorized);
    })
    .await;
    assert_eq!(f.end(main, Cause::Moved, &all[..1]).await, "stale");
    assert_eq!(f.waiting(), [2, 3]);
    assert_eq!(f.shown().await, json!({"waiting": 5, "issues": []}));
}

/// While the disk refuses the change, the result keeps waiting and the window says so. The next try ends it.
#[test]
fn a_decision_that_cannot_be_saved_ends_nothing() {
    // An injected fault is only seen on its own thread.
    let mut one = tokio::runtime::Builder::new_current_thread();
    let thread = one.enable_all().build().unwrap();
    let f = Fixture::new();
    let route = thread.block_on(f.route(Area::Main));
    f.finish(Area::Main, &route, 2);
    thread.block_on(f.change(|state| (state.machine, state.replaced) = (None, true)));
    let (issue, names) = thread.block_on(f.issue());
    assert_eq!(issue["cause"], "identity");
    let end = || thread.block_on(f.end(Area::Main, Cause::Identity, &names));
    let files = f.files();
    for (fault, waiting) in [(Fault::Full, 2), (Fault::Replace, 2)] {
        inject("main/queue.json", fault, || assert_eq!(end(), "storage"));
        assert_eq!((f.waiting(), f.files()), ([waiting, 0], files.clone()));
        let again = thread.block_on(f.issue());
        assert_eq!(again, (issue.clone(), names.clone()));
    }
    assert_eq!(end(), Value::Null);
    assert_eq!(f.waiting(), [0, 0]);
    assert_eq!(end(), "stale");
}

/// The window lists a part of a long backlog. One confirmation never reaches beyond that part.
#[tokio::test]
async fn a_long_backlog_ends_in_portions() {
    let f = Fixture::new();
    f.finish(Area::Main, &f.route(Area::Main).await, LISTED + 5);
    f.change(|state| state.user = Some(account("v"))).await;
    let (issue, first) = f.issue().await;
    assert_eq!((&issue["count"], first.len()), (&json!(LISTED + 5), LISTED));
    let cause = Cause::OtherAccount;
    assert_eq!(f.end(Area::Main, cause, &first).await, Value::Null);
    let (issue, second) = f.issue().await;
    assert_eq!((&issue["count"], second.len()), (&json!(5), 5));
    assert_eq!(f.end(Area::Main, cause, &second).await, Value::Null);
    assert_eq!(f.shown().await, Value::Null);
    // The history of this computer still tells which results never got to the phone.
    let results = f.queue(Area::Main).results;
    let ended = |row: &Value| row["undelivered"]["reason"] == "otherAccount";
    assert_eq!(results.iter().filter(|row| ended(row)).count(), LISTED + 5);
}

/// A folder may be gone for good. The records about its tasks are not in there, so they end all the same, before and after
/// the restart that starts no assistant for it.
#[tokio::test]
async fn a_missing_folder_does_not_hold_its_results() {
    let mut f = Fixture::new();
    for area in BOTH {
        f.finish(area, &f.route(area).await, 1);
    }
    let folder = f.root.path().join("demo");
    std::fs::rename(&folder, f.root.path().join("gone")).unwrap();
    // On its own that proves nothing, because the disk may come back.
    for issue in f.shown().await["issues"].as_array().unwrap() {
        assert_eq!(issue["cause"], "unverified");
        assert_eq!(issue["records"], json!([]));
    }

    f.change(|state| state.user = Some(account("v"))).await;
    let shown = f.shown().await;
    let name = |n: usize| {
        let id = &shown["issues"][n]["records"][0]["id"];
        [id.as_str().unwrap().to_owned()]
    };
    let cause = Cause::OtherAccount;
    assert_eq!(f.end(Area::Main, cause, &name(0)).await, Value::Null);
    assert_eq!(f.waiting(), [0, 1]);
    f.runtimes = Runtimes::control_fixtures(&f.store, &[f.project]);
    let failed = f.runtimes.states();
    assert!(failed.iter().all(|state| state.failure.is_some()));
    assert_eq!(f.end(Area::Parallel, cause, &name(1)).await, Value::Null);
    assert_eq!(f.waiting(), [0, 0]);
    assert_eq!(f.shown().await, Value::Null);
}

/// Nothing ends while its project is being closed. If the user goes back, the same decision is possible again.
#[tokio::test]
async fn closing_comes_first() {
    let f = Fixture::new();
    f.finish(Area::Main, &f.route(Area::Main).await, 1);
    f.change(|state| state.set_grant(f.project, Grant::Unauthorized))
        .await;
    let (_, names) = f.issue().await;
    let end = || f.end(Area::Main, Cause::Revoked, &names);
    let kind = CloseKind::Archive;
    let plan = f.runtimes.begin_close(&f.store, f.project, kind).unwrap();
    assert_eq!(end().await, "stale");
    assert_eq!(f.waiting(), [1, 0]);
    let token = plan.intent.token;
    f.runtimes.cancel_close(&f.store, f.project, token).unwrap();
    // A decision may have found its area just before the close began. Then the mark on the project stops it.
    let token = Uuid::new_v4();
    let intent = CloseIntent { token, kind };
    f.store.gate(f.project, intent).unwrap();
    let chat = (f.project, Area::Main);
    let agree = |_: &Report| Some("revoked".to_owned());
    let late = f
        .runtimes
        .review_undeliverable(&f.store, chat, &names[0], agree);
    assert_eq!(late.unwrap_err(), Error::ProjectBusy);
    assert_eq!(f.waiting(), [1, 0]);
    let back = CloseDecision::Cancel;
    f.store.release_gate(f.project, intent, back).unwrap();
    assert_eq!(end().await, Value::Null);
    assert_eq!(f.waiting(), [0, 0]);
}

/// A window follows what happens on this computer even while nobody is signed in and no connection tells it anything. A
/// closed project takes its results along, and they are back when it is opened again.
#[tokio::test]
async fn a_window_follows_projects_without_a_connection() {
    use ProjectAction::{Close, Reopen};
    use ProjectState::{Closed, Open};
    let f = Fixture::new();
    f.finish(Area::Main, &f.route(Area::Main).await, 2);
    f.change(|state| state.user = None).await;
    let project = f.project.to_string();
    let (window, mut seen) = watch::channel(Value::Null);
    let show = |view: Snapshot| window.send(json!(view)).is_ok();
    let steps = async {
        for (change, count) in [
            (None, json!(2)),
            (Some((Open, Close)), Value::Null),
            (Some((Closed, Reopen)), json!(2)),
        ] {
            if let Some((state, action)) = change {
                f.store.change_project(f.project, state, &action).unwrap();
                f.office.recheck();
            }
            let right = |view: &Value| {
                let count_now = &view["deliveries"][&project]["issues"][0]["count"];
                view.is_object() && *count_now == count
            };
            let found = timeout(Duration::from_secs(5), seen.wait_for(right)).await;
            found.expect("the window follows").unwrap();
        }
        drop(seen);
        f.office.recheck();
    };
    tokio::join!(f.office.follow(&f.store, show), steps);
}
