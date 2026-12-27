//! Application proofs, device answers and changes of hands against a scripted loopback controller. The other computers,
//! applications and tasks are made up; no real binding exists.
use super::*;

/// A signed-in desktop with one open project. Its computer and application proof can be left out.
struct Lab {
    _dir: tempfile::TempDir,
    store: Store,
    id: Uuid,
    path: String,
    office: Office,
}

fn proof(secret: &str) -> HostProof {
    HostProof {
        id: format!("{secret}-id"),
        computer_id: "device".into(),
        identity_version: 1,
        version: 1,
        credential: secret.into(),
    }
}

impl Lab {
    fn new(computer: bool, host: Option<&str>) -> Self {
        let (dir, store, id) = workspace();
        let path = store.office_directory(id).unwrap();
        let office = Office::new(false);
        let user = Account {
            route: Route::Cn,
            email: MAIL.into(),
            user_id: "account".into(),
            token: "test-session".into(),
            expires_at: 4_102_444_800_000,
        };
        let mut state = office.session.try_write().unwrap();
        if computer {
            let mut machine = Machine {
                id: "device".into(),
                name: "Desk".into(),
                identity_version: 1,
                credential: "test-machine".into(),
                host: None,
                different: Vec::new(),
            };
            office
                .vault
                .write(&user.machine_key(), Some(&machine))
                .unwrap();
            machine.host = host.map(proof);
            let saved = machine.host.as_ref();
            office.vault.write(&user.host_key(), saved).unwrap();
            state.machine = Some(machine);
        }
        state.user = Some(user);
        drop(state);
        Self {
            _dir: dir,
            store,
            id,
            path,
            office,
        }
    }
    async fn send(&self, action: Action) -> Snapshot {
        send(&self.office, &self.store, action).await
    }
    async fn play(&mut self, script: Vec<(&'static str, u16, Value)>) -> JoinHandle<Vec<Seen>> {
        controller(&mut self.office, script).await
    }
    /// Both areas of one registration. `target` is ours or belongs to somebody else.
    fn rows(&self, computer: &str, name: &str, ours: bool, owner: Option<&str>) -> Vec<Value> {
        let conversation = self.store.office_conversation(self.id).unwrap();
        [Binding::main(self.id), Binding::parallel(self.id, conversation)]
            .into_iter()
            .map(|b| {
                let target = if ours { b.target } else { "vscode".into() };
                let mut row = json!({"computerId":computer,"computerName":name,"online":false,"statusEpoch":"",
                    "workspacePath":self.path,"directoryBinding":true,"chatArea":b.area,"conversationId":b.conversation,
                    "target":target,"targetVersion":1});
                if let Some(host) = owner {
                    row["owner"] = json!({"hostId":host,"product":"zonecode","bindingId":"binding","revision":3});
                }
                row
            })
            .collect()
    }
    fn authorize(&self) -> Action {
        Action::Authorize {
            project_id: self.id,
            name: "Desk".into(),
        }
    }
    fn inspect(&self) -> Action {
        Action::Inspect {
            project_id: self.id,
            name: "Desk".into(),
        }
    }
    fn take(&self, step: Step) -> Action {
        Action::Takeover {
            project_id: self.id,
            step,
        }
    }
    fn revoke(&self) -> Action {
        Action::Revoke {
            project_id: self.id,
        }
    }
    /// The two areas every change of hands has to name.
    fn targets(&self) -> Value {
        let conversation = self.store.office_conversation(self.id).unwrap();
        json!([Binding::main(self.id), Binding::parallel(self.id, conversation)]
            .map(|b| json!({"chatArea":b.area,"conversationId":b.conversation,"target":b.target,"targetVersion":1})))
    }
    fn vault(&self) -> (Value, Option<Value>) {
        let state = self.office.session.try_write().unwrap();
        let user = state.user.as_ref().unwrap();
        let read = |key: String| self.office.vault.read::<Value>(&key).unwrap();
        (
            read(user.machine_key()).unwrap_or_default(),
            read(user.host_key()),
        )
    }
}

fn answer(computer: &str, same: bool) -> Action {
    Action::Answer {
        computer_id: computer.into(),
        same,
    }
}

fn relate(password: &str) -> Action {
    Action::Relate {
        password: password.into(),
    }
}

fn list(rows: Vec<Value>) -> Value {
    json!({"items":rows,"nextAfter":""})
}

/// This computer, and one row for every computer that was declared to be another machine. Only `pair` can prove itself.
fn computers(different: &[&str]) -> Value {
    let mut rows = vec![
        json!({"id":"device","name":"Desk","identityVersion":1,"online":false,"differentFrom":different,"products":["zonecode"]}),
    ];
    for id in different {
        let products: &[&str] = if *id == "pair" { &["vscode"] } else { &[] };
        rows.push(json!({"id":id,"name":format!("Computer {id}"),"identityVersion":1,"online":true,"differentFrom":["device"],"products":products}));
    }
    list(rows)
}

fn issued(secret: &str) -> Value {
    json!({"id":format!("{secret}-id"),"credential":secret,"version":1,"identityVersion":1,"product":"zonecode"})
}

fn refusal(code: &str) -> Value {
    json!({"code":code,"requestId":"trace"})
}

fn holder(id: &str, relation: &str, pair: bool) -> Value {
    json!({"computerId":id,"computer":format!("Computer {id}"),"online":true,"workspacePath":"file:///demo/other",
        "relation":relation,"revision":0,"canPair":pair,"product":if pair {"vscode"} else {""},"managed":false})
}

/// One answer about a directory. The permissions follow from the mode, as they do in the controller.
fn directory(mode: &str, recovery: bool, holders: Vec<Value>) -> Value {
    let actions: &[&str] = match mode {
        "authorize" => &["authorize"],
        "owned" => &["authorize", "revoke"],
        "transfer" => &["transfer"],
        "pair" => &["pair"],
        _ if recovery => &["recover"],
        _ => &[],
    };
    json!({"mode":mode,"code":"","actions":actions,"recoveryAvailable":recovery,"holders":holders,"minimumVersion":"3.2.167",
        "group":{"id":"group","revision":2,"computers":[],"review":[]},"spellings":[],"outstanding":[],"outstandingRevision":"",
        "confirmation":format!("proof of {mode}"),"confirmationExpiresAt":1})
}

/// The recorded owner is another application, and it may still be working.
fn busy(holders: Vec<Value>, states: &[&str]) -> Value {
    let mut view = directory("transfer", false, holders);
    view["owner"] = json!({"bindingId":"binding","state":"active","revision":7,"product":"vscode","current":false});
    view["actions"] = json!(["force"]);
    view["outstanding"] = tasks(states);
    view
}

fn tasks(states: &[&str]) -> Value {
    json!(states.iter().map(|s| json!({"computerId":"old","computer":"Computer old","workspacePath":"file:///demo",
        "chatArea":"main","id":"task","state":s})).collect::<Vec<_>>())
}

fn frozen(revision: &str, states: &[&str]) -> Value {
    let code = if states.is_empty() {
        ""
    } else {
        "REVIEW_REQUIRED"
    };
    json!({"operationId":"any","state":"frozen","code":code,"expiresAt":4_102_444_800_000_u64,
        "holders":[],"directories":[],"outstanding":tasks(states),"outstandingRevision":revision})
}

fn state(name: &str) -> Value {
    json!({"operationId":"any","state":name,"directories":[]})
}

fn review(snapshot: &Snapshot) -> Value {
    serde_json::to_value(snapshot).unwrap()["review"].clone()
}

/// The application enrolls once, next to the first confirmed grant, and records both areas in one step. Its proof has
/// its own vault entry and is ignored for any other computer identity.
#[tokio::test]
async fn application_enrolls_with_the_first_grant() {
    let mut lab = Lab::new(false, None);
    let id = lab.id;
    let own = lab.rows("device", "Desk", true, Some("host-secret-id"));
    let server = lab
        .play(vec![
            ("GET workspaces", 200, list(vec![])),
            ("GET workspaces", 200, list(vec![])),
            ("POST computers", 200, json!({"name":"Desk","id":"device","credential":"test-machine","identityVersion":1})),
            ("POST computers/device/host/challenge", 200, json!({"challenge":"once","expiresAt":1})),
            ("POST computers/device/host/enroll", 200, issued("host-secret")),
            (LOOK, 200, directory("authorize", false, vec![])),
            (GRANT, 200, state("committed")),
            ("GET workspaces", 200, list(own)),
        ])
        .await;
    lab.send(Action::Refresh {}).await;
    let granted = lab.send(lab.authorize()).await;
    assert_eq!(granted.problem, None);
    assert_eq!(granted.grants[&id], Grant::Authorized);
    let seen = server.await.unwrap();
    assert_eq!(seen[3].body, json!({"product":"zonecode"}));
    assert_eq!(seen[4].body, json!({"challenge":"once"}));
    assert!(seen[4].host.is_none());
    assert!(
        seen[5..7]
            .iter()
            .all(|s| s.host.as_deref() == Some("host-secret"))
    );
    let mut grant = seen[6].body.clone();
    assert!(Uuid::parse_str(grant["operationId"].take().as_str().unwrap()).is_ok());
    assert_eq!(grant["root"]["workspacePath"], lab.path);
    assert_eq!(grant["root"].take(), seen[5].body["root"]);
    // Nobody held the directory, so there is no record to name.
    assert_eq!(
        grant,
        json!({"operationId":null,"root":null,"targets":lab.targets(),"groupId":"group","groupRevision":2,
            "bindingId":"","ownerRevision":0,"confirmation":"proof of authorize"})
    );
    let (machine, host) = lab.vault();
    assert!(!machine.to_string().contains("host-secret"));
    let host = host.unwrap();
    assert_eq!(host["computerId"], "device");

    // After a restart the proof is used only with the computer identity it was issued for.
    let user = lab.office.session.write().await.user.clone().unwrap();
    lab.office.vault.write(ACCOUNT, Some(&user)).unwrap();
    for (field, value, kept) in [
        ("version", json!(1), true),
        ("identityVersion", json!(2), false),
        ("computerId", json!("other"), false),
    ] {
        let mut saved = host.clone();
        saved[field] = value;
        let key = user.host_key();
        lab.office.vault.write(&key, Some(&saved)).unwrap();
        let mut restored = Session::default();
        Office::load(&lab.office.vault, &mut restored).unwrap();
        let machine = restored.machine.as_ref().unwrap();
        assert_eq!(machine.host.is_some(), kept, "{field}");
    }
}

/// A withdrawn proof is dropped and replaced once inside the same confirmed action.
#[tokio::test]
async fn withdrawn_proof_is_replaced_once() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let own = lab.rows("device", "Desk", true, Some("host-secret-next-id"));
    let read = || look(Value::Null, &[], &[]).split_off(1);
    let server = lab
        .play(
            [
                read(),
                read(),
                vec![
                    (LOOK, 403, refusal("HOST_PROOF_REQUIRED")),
                    (
                        "POST computers/device/host/challenge",
                        200,
                        json!({"challenge":"once","expiresAt":1}),
                    ),
                    (
                        "POST computers/device/host/enroll",
                        200,
                        issued("host-secret-next"),
                    ),
                    (LOOK, 200, directory("authorize", false, vec![])),
                    (GRANT, 200, state("committed")),
                    ("GET workspaces", 200, list(own)),
                ],
            ]
            .concat(),
        )
        .await;
    lab.send(Action::Refresh {}).await;
    let granted = lab.send(lab.authorize()).await;
    assert_eq!(granted.problem, None);
    assert_eq!(granted.grants[&id], Grant::Authorized);
    let hosts: Vec<_> = server.await.unwrap();
    let hosts: Vec<_> = hosts[4..].iter().map(|s| s.host.as_deref()).collect();
    let next = Some("host-secret-next");
    assert_eq!(hosts, [Some("host-secret"), None, None, next, next, None]);
    assert_eq!(lab.vault().1.unwrap()["credential"], "host-secret-next");
}

/// Another valid registration of this product is replaced only by a password the user has just typed.
#[tokio::test]
async fn lost_proof_needs_a_new_sign_in() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let server = lab
        .play(vec![
            ("GET workspaces", 200, list(vec![])),
            ("GET computers", 200, computers(&[])),
            ("GET workspaces", 200, list(vec![])),
            ("GET computers", 200, computers(&[])),
            (LOOK, 403, refusal("HOST_PROOF_REQUIRED")),
            (
                "POST computers/device/host/challenge",
                200,
                json!({"challenge":"once","expiresAt":1}),
            ),
            (
                "POST computers/device/host/enroll",
                409,
                refusal("HOST_EXISTS"),
            ),
            ("POST auth/logout", 200, json!({"ok":true})),
            ("POST auth/login", 200, login_receipt()),
            (
                "POST computers/device/host/challenge",
                200,
                json!({"challenge":"again","expiresAt":1}),
            ),
            (
                "POST computers/device/host/enroll",
                200,
                issued("host-secret-next"),
            ),
        ])
        .await;
    lab.send(Action::Refresh {}).await;
    let refused = lab.send(lab.authorize()).await;
    assert_eq!(refused.problem, Some(Issue::Enroll));
    assert_ne!(refused.grants[&id], Grant::Authorized);
    assert_eq!(lab.vault().1, None);
    lab.send(Action::Logout {}).await;
    let signed = lab.send(login()).await;
    assert_eq!(signed.problem, None);
    assert_eq!(signed.computer.as_deref(), Some("Desk"));
    let seen = server.await.unwrap();
    assert!(seen[6].body.get("password").is_none());
    assert_eq!(
        seen[10].body,
        json!({"challenge":"again","password":"mock-only"})
    );
    assert_eq!(lab.vault().1.unwrap()["credential"], "host-secret-next");
}

const LOOK: &str = "POST computers/device/host/directory";
const GRANT: &str = "POST computers/device/host/authorize";
const STATUS: &str = "GET computers/device/host/operations/*";

/// Look at one directory: the explanation, and the list that is read again together with it.
fn look(view: Value, rows: &[Value], different: &[&str]) -> Vec<(&'static str, u16, Value)> {
    vec![
        (LOOK, 200, view),
        ("GET workspaces", 200, list(rows.to_vec())),
        ("GET computers", 200, computers(different)),
    ]
}

fn sent<'a>(seen: &'a [Seen], step: &str) -> Vec<&'a Seen> {
    let step = format!("computers/device/host/{step}");
    seen.iter().filter(|s| s.path.starts_with(&step)).collect()
}

/// The controller checks removed grants and other spellings which the list does not show. Its reason is fetched at
/// once and stays visible, although the list still looks empty.
#[tokio::test]
async fn refusal_outranks_an_empty_list() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let empty = vec![
        ("GET workspaces", 200, list(vec![])),
        ("GET computers", 200, computers(&[])),
    ];
    let question = directory(
        "needsReview",
        false,
        vec![holder("old", "undecided", false)],
    );
    let server = lab
        .play(
            [
                empty.clone(),
                empty.clone(),
                look(question, &[], &[]),
                empty,
                // The user looks again after the other computer has settled its work.
                look(directory("authorize", false, vec![]), &[], &[]),
            ]
            .concat(),
        )
        .await;
    lab.send(Action::Refresh {}).await;
    let refused = lab.send(lab.authorize()).await;
    assert_eq!(refused.problem, Some(Issue::Conflict));
    for snapshot in [refused, lab.send(Action::Refresh {}).await] {
        assert_eq!(snapshot.grants[&id], Grant::Conflict);
        let review = review(&snapshot);
        assert_eq!(review["mode"], "needsReview");
        assert_eq!(review["holders"][0]["computer"], "Computer old");
    }
    let settled = lab.send(lab.inspect()).await;
    assert_eq!(settled.problem, None);
    assert_eq!(settled.grants[&id], Grant::Unauthorized);
    assert!(settled.review.is_none());
    let seen = server.await.unwrap();
    let looks = sent(&seen, "directory");
    assert_eq!(looks.len(), 2);
    assert_eq!(looks[1].body["root"]["workspacePath"], lab.path);
}

fn plan(code: &str) -> Value {
    json!({"code":code,"group":{"id":"device","revision":2},"other":{"id":"old","revision":5},"conflicts":[],"legacy":[],
        "affected":[{"computer":"Computer old","workspacePath":"file:///demo/shared","computerId":"old","state":"active"}]})
}

/// An answer about another computer lists what it affects, needs the password, and is looked up when its reply is lost.
#[tokio::test]
async fn device_answer_is_confirmed_and_never_repeated() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let foreign = lab.rows("old", "Computer old", false, None);
    let waiting = || {
        let holders = vec![holder("old", "undecided", false)];
        look(directory("upgradeRequired", true, holders), &foreign, &[])
    };
    let free = directory("authorize", false, vec![holder("old", "different", false)]);
    let correct = "POST computers/device/host/devices/correct";
    let server = lab
        .play(
            [
                waiting().split_off(1),
                waiting(),
                vec![
                    ("POST computers/device/host/devices/preview", 200, plan("")),
                    (correct, 403, refusal("ACCOUNT_VERIFY_FAILED")),
                    // The relation was changed elsewhere. The page is read again and needs a new answer.
                    (correct, 409, refusal("STALE_DEVICE_GROUP")),
                ],
                waiting(),
                vec![
                    ("POST computers/device/host/devices/preview", 200, plan("")),
                    (correct, 503, json!({})),
                    (STATUS, 200, state("committed")),
                ],
                look(free, &foreign, &["old"]),
            ]
            .concat(),
        )
        .await;
    let before = lab.send(Action::Refresh {}).await;
    assert_eq!(before.grants[&id], Grant::Conflict);
    assert_eq!(before.registered_computers[&id], "Computer old");
    let early = lab.send(answer("old", false)).await;
    assert_eq!(early.problem, Some(Issue::Stale));
    let shown = lab.send(lab.inspect()).await;
    assert_eq!(shown.problem, None);
    let facts = review(&shown);
    assert_eq!(facts["minimumVersion"], "3.2.167");
    assert_eq!(facts["holders"][0]["workspacePath"], "file:///demo/other");
    // An application without a proof cannot confirm that both are one computer, and nobody can answer for a stranger.
    for (computer, same) in [("old", true), ("stranger", false)] {
        let refused = lab.send(answer(computer, same)).await;
        assert_eq!(refused.problem, Some(Issue::Stale));
    }
    let early = lab.send(relate("mock-only")).await;
    assert_eq!(early.problem, Some(Issue::Stale));
    let answered = lab.send(answer("old", false)).await;
    assert_eq!(answered.problem, None);
    // The revisions stay native. The page shows whom the answer is about and what else it changes.
    let question = json!({"computerId":"old","computer":"Computer old","same":false,
        "affected":[{"computer":"Computer old","workspacePath":"file:///demo/shared"}],"shared":[]});
    assert_eq!(serde_json::to_value(&answered.answer).unwrap(), question);
    let wrong = lab.send(relate("wrong")).await;
    assert_eq!(wrong.problem, Some(Issue::Verify));
    assert_eq!(serde_json::to_value(&wrong.answer).unwrap(), question);
    let changed = lab.send(relate("mock-only")).await;
    assert_eq!(changed.problem, Some(Issue::Changed));
    assert!(changed.answer.is_none() && changed.review.is_some());
    assert_eq!(lab.send(answer("old", false)).await.problem, None);
    let settled = lab.send(relate("mock-only")).await;
    assert_eq!(settled.problem, None);
    assert_eq!(settled.grants[&id], Grant::Unauthorized);
    assert!(settled.review.is_none() && settled.answer.is_none());
    assert!(settled.registered_computers.is_empty());
    assert_eq!(settled.different_computers.len(), 1);

    let seen = server.await.unwrap();
    let managed = sent(&seen, "");
    assert!(
        managed
            .iter()
            .all(|s| s.host.as_deref() == Some("host-secret"))
    );
    let sent = sent(&seen, "devices/correct");
    let last = &sent[2].body;
    assert_eq!(
        (&last["same"], &last["revision"], &last["otherRevision"]),
        (&json!(false), &json!(2), &json!(5))
    );
    assert_eq!(last["otherId"], "old");
    let operation = last["operationId"].as_str().unwrap();
    assert!(managed.iter().any(|s| s.path.ends_with(operation)));
    assert!(sent[0].body["operationId"] != last["operationId"]);
}

/// An earlier "another computer" can be taken back without a conflict on screen, once an application there proves
/// itself and no directory is held on both sides. Whatever both use is then listed as a conflict again.
#[tokio::test]
async fn different_computer_can_be_corrected() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let rows = [
        lab.rows("device", "Desk", true, None),
        lab.rows("pair", "Computer pair", false, None),
    ]
    .concat();
    let read = |different: &[&str]| look(Value::Null, &rows, different).split_off(1);
    let preview = "POST computers/device/host/devices/preview";
    let folder = |computer: &str, name: &str| json!({"computer":computer,"workspacePath":format!("file:///demo/{name}"),"computerId":"any","state":"active"});
    let mut both = plan("DIRECTORY_OWNED");
    both["legacy"] = json!([folder("Computer pair", "one")]);
    both["conflicts"] = json!([
        [folder("Desk", "two"), folder("Computer pair", "two")],
        [folder("Computer pair", "three"), folder("Desk", "three")]
    ]);
    let server = lab
        .play(
            [
                read(&["away", "pair"]),
                // That application lost its proof meanwhile, or it left work behind that has to be settled first.
                vec![(preview, 200, plan("EXTENSION_UPGRADE_REQUIRED"))],
                read(&["away", "pair"]),
                vec![(preview, 200, plan("REVIEW_REQUIRED"))],
                read(&["away", "pair"]),
                // Both sides hold directories only one of them can keep, with and without a record.
                vec![(preview, 200, both)],
                vec![
                    (preview, 200, plan("")),
                    (
                        "POST computers/device/host/devices/link",
                        200,
                        state("committed"),
                    ),
                ],
                read(&["away"]),
            ]
            .concat(),
        )
        .await;
    let listed = lab.send(Action::Refresh {}).await;
    assert_eq!(listed.grants[&id], Grant::Authorized);
    assert_eq!(
        serde_json::to_value(&listed.different_computers).unwrap(),
        json!([{"computerId":"away","computer":"Computer away","canPair":false},
            {"computerId":"pair","computer":"Computer pair","canPair":true}])
    );
    for (computer, same) in [("away", true), ("pair", false), ("device", true)] {
        let refused = lab.send(answer(computer, same)).await;
        assert_eq!(refused.problem, Some(Issue::Stale));
    }
    let changed = lab.send(answer("pair", true)).await;
    assert_eq!(changed.problem, Some(Issue::Changed));
    let blocked = lab.send(answer("pair", true)).await;
    assert_eq!(blocked.problem, Some(Issue::Conflict));
    assert!(changed.answer.is_none() && blocked.answer.is_none());
    lab.send(Action::Refresh {}).await;
    // The page names each of them as the other computer registered it. The answer cannot be saved, whatever is typed.
    let shared = lab.send(answer("pair", true)).await;
    assert_eq!(shared.problem, None);
    assert_eq!(
        serde_json::to_value(&shared.answer).unwrap()["shared"],
        json!(["one", "two", "three"].map(
            |name| json!({"computer":"Computer pair","workspacePath":format!("file:///demo/{name}")})
        ))
    );
    let early = lab.send(relate("mock-only")).await;
    assert_eq!(early.problem, Some(Issue::Stale));
    let asked = lab.send(answer("pair", true)).await;
    assert_eq!(asked.problem, None);
    let linked = lab.send(relate("mock-only")).await;
    assert_eq!(linked.problem, None);
    assert_eq!(linked.grants[&id], Grant::Conflict);
    assert_eq!(linked.different_computers.len(), 1);
    assert!(linked.answer.is_none());
    let seen = server.await.unwrap();
    assert_eq!(sent(&seen, "devices/link")[0].body["same"], true);
}

/// The takeover without the old application: one identifier for every step, a list that has to be accepted exactly, and
/// a lookup instead of a repetition whenever a reply is lost.
#[tokio::test]
async fn recovery_is_looked_up_instead_of_repeated() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let foreign = lab.rows("old", "Computer old", false, None);
    let own = lab.rows("device", "Desk", true, Some("host-secret-id"));
    let different = ["away", "pair"];
    let occupied = || {
        let holders = vec![
            holder("old", "undecided", false),
            holder("away", "different", false),
            holder("pair", "different", true),
        ];
        look(
            directory("upgradeRequired", true, holders),
            &foreign,
            &different,
        )
    };
    let (start, commit) = (
        "POST computers/device/host/recovery/begin",
        "POST computers/device/host/recovery/confirm",
    );
    let server = lab
        .play(
            [
                occupied().split_off(1),
                occupied(),
                vec![
                    (start, 403, refusal("ACCOUNT_VERIFY_FAILED")),
                    (start, 503, json!({})),
                    (STATUS, 200, frozen("one", &["unverified"])),
                    (commit, 409, refusal("REVIEW_REQUIRED")),
                    (STATUS, 200, frozen("two", &["unverified", "running"])),
                ],
                occupied(),
                vec![(commit, 503, json!({})), (STATUS, 200, state("committed"))],
                look(Value::Null, &own, &different).split_off(1),
            ]
            .concat(),
        )
        .await;
    let begin = |password: &str| {
        lab.take(Step::Begin {
            password: password.into(),
        })
    };
    let confirm = |accept: &str| {
        lab.take(Step::Confirm {
            accept: accept.into(),
        })
    };
    let recovery = |snapshot: &Snapshot| review(snapshot)["takeover"].clone();
    lab.send(Action::Refresh {}).await;
    let early = lab.send(begin("mock-only")).await;
    assert_eq!(early.problem, Some(Issue::Stale));
    lab.send(lab.inspect()).await;
    let wrong = lab.send(begin("wrong")).await;
    assert_eq!(wrong.problem, Some(Issue::Verify));
    assert!(recovery(&wrong).is_null());
    let lost = lab.send(begin("mock-only")).await;
    assert_eq!(lost.problem, Some(Issue::Unconfirmed));
    assert_eq!(recovery(&lost)["stage"], "unknown");
    let cancel = lab.take(Step::Cancel {});
    for early in [begin("mock-only"), confirm("one"), cancel] {
        assert_eq!(lab.send(early).await.problem, Some(Issue::Stale));
    }
    let found = lab.send(lab.take(Step::Check {})).await;
    assert_eq!(found.problem, None);
    assert_eq!(
        recovery(&found),
        json!({"stage":"frozen","ready":true,"expiresAt":4_102_444_800_000_u64,"revision":"one",
            "tasks":[{"computer":"Computer old","chatArea":"main","state":"unverified"}]})
    );
    for wrong in ["", "two"] {
        assert_eq!(lab.send(confirm(wrong)).await.problem, Some(Issue::Stale));
    }
    let changed = lab.send(confirm("one")).await;
    assert_eq!(changed.problem, Some(Issue::Changed));
    assert_eq!(changed.grants[&id], Grant::Conflict);
    assert_eq!(recovery(&changed)["revision"], "two");
    assert_eq!(recovery(&changed)["tasks"].as_array().unwrap().len(), 2);
    let lost = lab.send(confirm("two")).await;
    assert_eq!(lost.problem, Some(Issue::Unconfirmed));
    let done = lab.send(lab.take(Step::Check {})).await;
    assert_eq!(done.problem, None);
    assert_eq!(done.grants[&id], Grant::Authorized);
    assert!(done.review.is_none());

    let seen = server.await.unwrap();
    let request = &sent(&seen, "recovery/begin")[1].body;
    let operation = request["operationId"].as_str().unwrap();
    assert_eq!(request["computers"], json!(["old"]));
    assert_eq!(request["root"]["workspacePath"], lab.path);
    assert_eq!(request["targets"], lab.targets());
    let lookups = sent(&seen, "operations/");
    assert_eq!(lookups.len(), 3);
    assert!(lookups.iter().all(|s| s.path.ends_with(operation)));
    let commits = sent(&seen, "recovery/confirm");
    for (commit, accept) in commits.iter().zip(["one", "two"]) {
        assert_eq!(
            commit.body,
            json!({"operationId":operation,"accept":accept})
        );
    }
}

/// Cancelling, a request that never arrived and a lapsed suspension all leave the directory with the old application.
#[tokio::test]
async fn undecided_recovery_keeps_the_old_application() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let foreign = lab.rows("old", "Computer old", false, None);
    let occupied = || {
        let holders = vec![holder("old", "undecided", false)];
        look(directory("upgradeRequired", true, holders), &foreign, &[])
    };
    let start = "POST computers/device/host/recovery/begin";
    let held = || frozen("one", &["unverified"]);
    // The old application was updated meanwhile, so the controller would refuse this takeover.
    let mut blocked = held();
    blocked["code"] = json!("PAIRING_AVAILABLE");
    let server = lab
        .play(
            [
                occupied().split_off(1),
                occupied(),
                vec![(start, 200, blocked)],
                occupied().split_off(1),
                vec![
                    (
                        "POST computers/device/host/recovery/cancel",
                        200,
                        state("cancelled"),
                    ),
                    (start, 503, json!({})),
                    (STATUS, 404, refusal("NOT_FOUND")),
                    (start, 200, held()),
                    (
                        "POST computers/device/host/recovery/confirm",
                        409,
                        refusal("RECOVERY_EXPIRED"),
                    ),
                    (STATUS, 200, state("expired")),
                ],
                occupied(),
            ]
            .concat(),
        )
        .await;
    let begin = || {
        lab.take(Step::Begin {
            password: "mock-only".into(),
        })
    };
    lab.send(Action::Refresh {}).await;
    lab.send(lab.inspect()).await;
    let held = lab.send(begin()).await;
    let takeover = &review(&held)["takeover"];
    assert_eq!(
        (&takeover["stage"], &takeover["ready"]),
        (&json!("frozen"), &json!(false))
    );
    let polled = lab.send(Action::Refresh {}).await;
    assert_eq!(review(&polled), review(&held)); // Polling must not take an open decision off the screen.
    let accept = || Step::Confirm {
        accept: "one".into(),
    };
    let refused = lab.send(lab.take(accept())).await; // Nothing is sent. Only cancelling is left.
    assert_eq!(refused.problem, Some(Issue::Stale));
    let cancelled = lab.send(lab.take(Step::Cancel {})).await;
    assert_eq!(lab.send(begin()).await.problem, Some(Issue::Unconfirmed));
    let absent = lab.send(lab.take(Step::Check {})).await;
    for snapshot in [cancelled, absent] {
        assert_eq!(snapshot.problem, None);
        assert_eq!(snapshot.grants[&id], Grant::Conflict);
        let review = review(&snapshot);
        assert!(review["takeover"].is_null() && review["recoveryAvailable"] == true);
    }
    lab.send(begin()).await;
    let lapsed = lab.send(lab.take(accept())).await;
    assert_eq!(lapsed.problem, Some(Issue::Changed));
    assert_eq!(lapsed.grants[&id], Grant::Conflict);
    assert!(review(&lapsed)["takeover"].is_null());
    let seen = server.await.unwrap();
    let begun: Vec<_> = sent(&seen, "recovery/begin")
        .iter()
        .map(|s| s.body["operationId"].clone())
        .collect();
    let cancelled = &sent(&seen, "recovery/cancel")[0].body["operationId"];
    assert_eq!(&begun[0], cancelled);
    assert!(begun[0] != begun[1] && begun[1] != begun[2]);
}

/// Another application recovered this computer record, which ends its credential for good. The next confirmed action
/// registers the computer again under a new name. Until then nothing is claimed with the old identity.
#[tokio::test]
async fn replaced_computer_registers_again() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let own = lab.rows("device", "Desk", true, None);
    let mut taken = computers(&[]);
    taken["items"][0]["identityVersion"] = json!(2);
    let next =
        json!({"name":"Desk 2","id":"fresh","credential":"test-machine","identityVersion":1});
    let mut listed = computers(&[]);
    listed["items"][0]["id"] = json!("fresh");
    let holders = vec![holder("device", "undecided", false)];
    let server = lab
        .play(vec![
            ("GET workspaces", 200, list(own.clone())),
            ("GET computers", 200, taken),
            ("GET workspaces", 200, list(own.clone())),
            ("POST computers", 409, refusal("NAME_EXISTS")),
            ("POST computers", 200, next),
            (
                "POST computers/fresh/host/challenge",
                200,
                json!({"challenge":"once","expiresAt":1}),
            ),
            (
                "POST computers/fresh/host/enroll",
                200,
                issued("host-secret-next"),
            ),
            (
                "POST computers/fresh/host/directory",
                200,
                directory("upgradeRequired", true, holders),
            ),
            ("GET workspaces", 200, list(own)),
            ("GET computers", 200, listed),
        ])
        .await;
    let found = lab.send(Action::Refresh {}).await;
    assert_eq!(found.problem, Some(Issue::Changed));
    let polled = lab.send(Action::Refresh {}).await;
    assert_eq!(polled.problem, None);
    for snapshot in [found, polled] {
        assert!(snapshot.replaced && snapshot.computer.is_none());
        assert_eq!(snapshot.grants[&id], Grant::Conflict); // The rows belong to the other application now.
        assert!(snapshot.checked);
    }
    let named = lab.send(lab.inspect()).await;
    assert_eq!(named.problem, Some(Issue::Name));
    assert!(named.replaced);
    let (saved, _) = lab.vault();
    assert_eq!(saved["id"], "device"); // Kept until a successor exists.
    let again = Action::Inspect {
        project_id: id,
        name: "Desk 2".into(),
    };
    let registered = lab.send(again).await;
    assert_eq!(registered.problem, None);
    assert_eq!(registered.computer.as_deref(), Some("Desk"));
    assert!(!registered.replaced);
    assert_eq!(review(&registered)["holders"][0]["computerId"], "device");
    let (saved, host) = lab.vault();
    assert_eq!(
        (&saved["id"], &host.unwrap()["computerId"]),
        (&json!("fresh"), &json!("fresh"))
    );

    let seen = server.await.unwrap();
    // Not a repetition of the first registration, which had used the same name.
    let first = digest(
        format!(
            "{}:Desk",
            lab.office
                .session
                .write()
                .await
                .user
                .as_ref()
                .unwrap()
                .machine_key()
        )
        .as_bytes(),
    );
    assert_ne!(seen[3].body["requestID"], first);
}

/// A taken name changes nothing and keeps the question open, also for an ordinary first grant.
#[tokio::test]
async fn taken_name_keeps_the_grant_open() {
    let mut lab = Lab::new(false, None);
    let id = lab.id;
    let server = lab
        .play(vec![
            ("GET workspaces", 200, list(vec![])),
            ("GET workspaces", 200, list(vec![])),
            ("POST computers", 409, refusal("NAME_EXISTS")),
            ("GET workspaces", 200, list(vec![])),
            ("POST computers", 409, refusal("ALREADY_CREATED_RECOVER")),
        ])
        .await;
    lab.send(Action::Refresh {}).await;
    for _ in 0..2 {
        let refused = lab.send(lab.authorize()).await;
        assert_eq!(refused.problem, Some(Issue::Name));
        assert_eq!(refused.grants[&id], Grant::Unauthorized);
        assert!(refused.computer.is_none() && !refused.replaced);
    }
    server.await.unwrap();
}

/// Another computer's name was accepted by the controller, which measures it after composing its characters.
#[test]
fn names_are_measured_like_on_the_controller() {
    for accepted in ["e\u{301}".repeat(64), "\u{fb03}".repeat(21)] {
        assert!(valid_name(&accepted));
        assert!(Other::new("away", &accepted, false).is_ok());
    }
    for refused in [
        "",
        "\u{3000} ",
        "two\nlines",
        &"a".repeat(65),
        &"e\u{301}".repeat(65),
        &"\u{fb03}".repeat(22),
    ] {
        assert!(!valid_name(refused));
    }
}

/// An older controller explains nothing, and an unreadable answer must not reach the page.
#[tokio::test]
async fn unknown_answers_stop_the_review() {
    let mut lab = Lab::new(true, None);
    let id = lab.id;
    let foreign = lab.rows("old", "Computer old", false, None);
    let mut multiline = holder("old", "undecided", false);
    multiline["computer"] = json!("two\nlines");
    let challenge = "POST computers/device/host/challenge";
    let view = "POST computers/device/host/directory";
    let server = lab
        .play(vec![
            ("GET workspaces", 200, list(foreign)),
            ("GET computers", 200, computers(&[])),
            (challenge, 404, refusal("NOT_FOUND")),
            (challenge, 200, json!({"challenge":"once","expiresAt":1})),
            (
                "POST computers/device/host/enroll",
                200,
                issued("host-secret"),
            ),
            (view, 200, directory("takeEverything", true, vec![])),
            (view, 200, directory("pair", false, vec![multiline])),
            (view, 429, refusal("RATE_LIMITED")),
        ])
        .await;
    lab.send(Action::Refresh {}).await;
    for problem in [
        Issue::Unsupported,
        Issue::Invalid,
        Issue::Invalid,
        Issue::Rejected,
    ] {
        let result = lab.send(lab.inspect()).await;
        assert_eq!(result.problem, Some(problem));
        assert_eq!(result.grants[&id], Grant::Conflict);
        assert!(result.review.is_none());
    }
    server.await.unwrap();
}

/// Meet an extension that is upgraded and one that can no longer be started, on the actual Go routes. The controller
/// test plays both of them, and checks its own state, whenever a step is requested here.
#[tokio::test]
#[ignore = "requires npm run test:office with the local controller module"]
async fn isolated_ownership_controller() {
    let env = |name: &str| std::env::var(name).unwrap();
    let port = |name: &str| env(name).parse::<u16>().unwrap();
    let steps = port("ZONECODE_OFFICE_TEST_STEPS");
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let step = async |name: &str| {
        let url = format!("http://127.0.0.1:{steps}/{name}");
        assert_eq!(client.get(url).send().await.unwrap().status(), 200);
    };
    let root = std::path::PathBuf::from(env("ZONECODE_OFFICE_TEST_ROOT"));
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(&data.path().join("data")).unwrap();
    let [shared, abandoned] =
        ["shared #1", "abandoned"].map(|n| store.register(&root.join(n)).unwrap().project_id);
    let connect = |vault: Vault| {
        let mut office = Office::new(false);
        office.vault = vault;
        let port = port("ZONECODE_OFFICE_TEST_PORT");
        office.service.loopback = Some(format!("http://127.0.0.1:{port}/workspace/api/v1"));
        Office::load(&office.vault, &mut office.session.try_write().unwrap()).unwrap();
        office
    };
    const PASSWORD: &str = "synthetic-lab-password";
    let inspect = |project_id| Action::Inspect {
        project_id,
        name: "Native desk".into(),
    };
    let take = |project_id, step| Action::Takeover { project_id, step };
    let begin = |project_id, password: &str| {
        let password = password.into();
        take(project_id, Step::Begin { password })
    };
    // Accept exactly the list that is on screen.
    let accept = |project_id, held: &Value| {
        let accept = held["revision"].as_str().unwrap().into();
        take(project_id, Step::Confirm { accept })
    };
    let revoke = |project_id| Action::Revoke { project_id };
    let office = connect(Vault::default());
    let act = async |action: Action| {
        let result = send(&office, &store, action).await;
        assert_eq!(result.problem, None);
        result
    };
    let refused = async |action: Action, issue: Issue| {
        assert_eq!(send(&office, &store, action).await.problem, Some(issue));
    };
    act(Action::Login {
        route: Route::Global,
        email: MAIL.into(),
        password: PASSWORD.into(),
    })
    .await;
    let listed = act(Action::Refresh {}).await;
    for (project, name) in [(shared, "Editor"), (abandoned, "Studio")] {
        assert_eq!(listed.grants[&project], Grant::Conflict);
        assert_eq!(listed.registered_computers[&project], name);
    }

    // The old extension cannot prove itself. Upgrading comes first; the takeover only suspends until it is confirmed.
    let shown = act(inspect(shared)).await;
    assert_eq!(shown.computer.as_deref(), Some("Native desk"));
    let facts = review(&shown);
    assert_eq!(facts["mode"], "upgradeRequired");
    assert_eq!(facts["recoveryAvailable"], true);
    assert!(facts["minimumVersion"].is_string());
    let editor = facts["holders"][0].clone();
    assert_eq!(
        (&editor["computer"], &editor["canPair"], &editor["relation"]),
        (&json!("Editor"), &json!(false), &json!("undecided"))
    );
    let editor = editor["computerId"].as_str().unwrap();
    refused(answer(editor, true), Issue::Stale).await;
    refused(begin(shared, "wrong password"), Issue::Verify).await;
    let held = review(&act(begin(shared, PASSWORD)).await)["takeover"].clone();
    assert_eq!(held["stage"], "frozen");
    assert_eq!(
        held["tasks"],
        json!([{"computer":"Editor","chatArea":"main","state":"unverified"}])
    );
    step("suspended").await;
    let cancelled = act(take(shared, Step::Cancel {})).await;
    assert_eq!(cancelled.grants[&shared], Grant::Conflict);
    step("resumed").await;

    // Once it is upgraded, both products prove themselves and the user confirms one computer.
    step("upgrade").await;
    let facts = review(&act(inspect(shared)).await);
    assert_eq!(
        (&facts["mode"], &facts["recoveryAvailable"]),
        (&json!("pair"), &json!(false))
    );
    assert_eq!(
        (
            &facts["holders"][0]["canPair"],
            &facts["holders"][0]["product"]
        ),
        (&json!(true), &json!("vscode"))
    );
    refused(begin(shared, PASSWORD), Issue::Stale).await;
    act(answer(editor, true)).await;
    let linked = act(relate(PASSWORD)).await;
    assert_eq!(linked.grants[&shared], Grant::Conflict);
    assert_eq!(review(&linked)["holders"][0]["relation"], "same");
    step("linked").await;

    // The answer was wrong: these are two machines with the same path. Each may use its own directory.
    act(answer(editor, false)).await;
    let parted = act(relate(PASSWORD)).await;
    assert_eq!(parted.grants[&shared], Grant::Unauthorized);
    assert!(parted.review.is_none());
    let authorize = Action::Authorize {
        project_id: shared,
        name: "Native desk".into(),
    };
    assert_eq!(act(authorize).await.grants[&shared], Grant::Authorized);
    step("separate").await;

    // That answer can be taken back too, as soon as only one of the two applications holds the directory.
    assert_eq!(parted.different_computers.len(), 1);
    let both = act(answer(editor, true)).await;
    let named = serde_json::to_value(&both.answer).unwrap()["shared"].clone();
    assert_eq!(named.as_array().unwrap().len(), 1);
    assert_eq!(named[0]["computer"], "Editor");
    refused(relate(PASSWORD), Issue::Stale).await;
    let released = act(revoke(shared)).await;
    assert_eq!(released.grants[&shared], Grant::Unauthorized);
    act(answer(editor, true)).await;
    let joined = act(relate(PASSWORD)).await;
    assert_eq!(joined.grants[&shared], Grant::Conflict);
    step("linked").await;

    // The extension received a prompt after the page was read. It keeps the directory, and the page says why.
    let facts = review(&act(inspect(shared)).await);
    assert_eq!(
        (&facts["mode"], &facts["actions"]),
        (&json!("transfer"), &json!(["transfer"]))
    );
    step("busy").await;
    refused(take(shared, Step::Switch {}), Issue::Changed).await;
    let facts = review(&office.snapshot().await);
    assert_eq!(facts["actions"], json!(["force"]));
    let running = json!([{"computer":"Editor","chatArea":"main","state":"running"}]);
    assert_eq!(facts["tasks"], running);
    let held = review(&act(begin(shared, PASSWORD)).await)["takeover"].clone();
    assert_eq!((&held["tasks"], &held["ready"]), (&running, &json!(true)));
    act(take(shared, Step::Cancel {})).await;
    step("finished").await;
    act(inspect(shared)).await;
    let switched = act(take(shared, Step::Switch {})).await;
    assert_eq!(switched.grants[&shared], Grant::Authorized);
    step("switched").await;

    // The extension takes it back the same way. The desktop learns that from its next read and cannot simply go on.
    step("returned").await;
    let lost = act(Action::Refresh {}).await;
    assert_eq!(lost.grants[&shared], Grant::Conflict);
    refused(revoke(shared), Issue::Stale).await;
    // Then the extension stops for good with a prompt it has accepted. Only the separate decision ends that.
    step("gone").await;
    let facts = review(&act(inspect(shared)).await);
    assert_eq!(facts["actions"], json!(["force"]));
    refused(take(shared, Step::Switch {}), Issue::Stale).await;
    let held = review(&act(begin(shared, PASSWORD)).await)["takeover"].clone();
    assert_eq!(
        held["tasks"],
        json!([{"computer":"Editor","chatArea":"main","state":"inflight"}])
    );
    let forced = act(accept(shared, &held)).await;
    assert_eq!(forced.grants[&shared], Grant::Authorized);
    assert!(forced.review.is_none());
    step("forced").await;

    // The other extension is gone as well, and it never could prove itself.
    act(inspect(abandoned)).await;
    let held = review(&act(begin(abandoned, PASSWORD)).await)["takeover"].clone();
    let taken = act(accept(abandoned, &held)).await;
    assert_eq!(taken.grants[&abandoned], Grant::Authorized);
    assert!(taken.review.is_none());
    step("taken").await;

    // After a restart the same application still owns both directories. Without its proof it owns neither.
    let user = office.session.write().await.user.clone().unwrap();
    let saved = office.vault.read::<HostProof>(&user.host_key()).unwrap();
    office
        .vault
        .write::<HostProof>(&user.host_key(), None)
        .unwrap();
    let office = connect(office.vault);
    let bare = send(&office, &store, Action::Refresh {}).await;
    assert_eq!(
        (bare.grants[&shared], bare.grants[&abandoned]),
        (Grant::Conflict, Grant::Conflict)
    );
    office
        .vault
        .write(&user.host_key(), saved.as_ref())
        .unwrap();
    let office = connect(office.vault);
    let restored = send(&office, &store, Action::Refresh {}).await;
    for project in [shared, abandoned] {
        assert_eq!(restored.grants[&project], Grant::Authorized);
        let revoked = send(&office, &store, revoke(project)).await;
        assert_eq!(revoked.problem, None);
        assert_eq!(revoked.grants[&project], Grant::Unauthorized);
    }
    // The extension uses the directory again. An older one takes this computer's record over, which it may do while no
    // connection is open. The computer registers again under another name, and its relation is a new question.
    step("recovered").await;
    let lost = send(&office, &store, Action::Refresh {}).await;
    assert_eq!(lost.problem, Some(Issue::Changed));
    assert!(lost.replaced && lost.computer.is_none());
    let named = send(&office, &store, inspect(shared)).await;
    assert_eq!(named.problem, Some(Issue::Name));
    let again = |kind: fn(Uuid, String) -> Action| kind(shared, "Native desk 2".into());
    let look = again(|project_id, name| Action::Inspect { project_id, name });
    let found = send(&office, &store, look).await;
    assert_eq!(found.problem, None);
    assert_eq!(found.computer.as_deref(), Some("Native desk 2"));
    assert_eq!(review(&found)["mode"], "pair");
    assert_eq!(
        send(&office, &store, answer(editor, false)).await.problem,
        None
    );
    let parted = send(&office, &store, relate(PASSWORD)).await;
    assert_eq!(parted.grants[&shared], Grant::Unauthorized);
    let grant = again(|project_id, name| Action::Authorize { project_id, name });
    let granted = send(&office, &store, grant).await;
    assert_eq!(granted.grants[&shared], Grant::Authorized);
    step("again").await;
    let out = send(&office, &store, Action::Logout {}).await;
    assert!(out.problem.is_none() && out.email.is_none());
}

/// Switching from an application on this computer needs no password, but also nothing left behind. A refused switch
/// shows what is unfinished, and forcing it starts over with the password.
#[tokio::test]
async fn switch_is_refused_while_work_is_unfinished() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let foreign = lab.rows("pair", "Computer pair", false, None);
    let own = lab.rows("device", "Desk", true, Some("host-secret-id"));
    let pair = || vec![holder("pair", "same", true)];
    let (switch, force) = (
        "POST computers/device/host/transfer",
        "POST computers/device/host/transfer/force",
    );
    let working = || look(busy(pair(), &["running", "inflight"]), &foreign, &[]);
    let server = lab
        .play(
            [
                working().split_off(1),
                look(directory("transfer", false, pair()), &foreign, &[]),
                vec![(switch, 409, refusal("REVIEW_REQUIRED"))],
                working(),
                vec![
                    (force, 403, refusal("ACCOUNT_VERIFY_FAILED")),
                    (force, 200, frozen("one", &["running"])),
                    (
                        "POST computers/device/host/recovery/cancel",
                        200,
                        state("cancelled"),
                    ),
                    // The other application has finished meanwhile. Nothing is left to accept.
                    (force, 200, frozen("none", &[])),
                    (
                        "POST computers/device/host/recovery/confirm",
                        200,
                        state("committed"),
                    ),
                ],
                look(Value::Null, &own, &[]).split_off(1),
            ]
            .concat(),
        )
        .await;
    let begin = |password: &str| {
        lab.take(Step::Begin {
            password: password.into(),
        })
    };
    let confirm = |accept: &str| {
        lab.take(Step::Confirm {
            accept: accept.into(),
        })
    };
    lab.send(Action::Refresh {}).await;
    let ready = lab.send(lab.inspect()).await;
    let facts = review(&ready);
    assert_eq!(
        (&facts["mode"], &facts["actions"]),
        (&json!("transfer"), &json!(["transfer"]))
    );
    // Neither the proof nor a revision reaches the page, and nothing can be accepted before it was listed.
    assert!(!facts.to_string().contains("proof of") && !facts.to_string().contains("group"));
    for early in [begin("mock-only"), confirm("one"), lab.take(Step::Check {})] {
        assert_eq!(lab.send(early).await.problem, Some(Issue::Stale));
    }
    let refused = lab.send(lab.take(Step::Switch {})).await;
    assert_eq!(refused.problem, Some(Issue::Changed));
    assert_eq!(refused.grants[&id], Grant::Conflict);
    let facts = review(&refused);
    assert_eq!(facts["actions"], json!(["force"]));
    assert_eq!(
        facts["tasks"][1],
        json!({"computer":"Computer old","chatArea":"main","state":"inflight"})
    );
    assert!(facts["takeover"].is_null());
    assert_eq!(
        lab.send(lab.take(Step::Switch {})).await.problem,
        Some(Issue::Stale)
    );
    assert_eq!(lab.send(begin("wrong")).await.problem, Some(Issue::Verify));
    let held = lab.send(begin("mock-only")).await;
    assert_eq!(review(&held)["takeover"]["ready"], true);
    assert_eq!(lab.send(lab.take(Step::Cancel {})).await.problem, None);
    let empty = lab.send(begin("mock-only")).await;
    assert_eq!(review(&empty)["takeover"]["tasks"], json!([]));
    let done = lab.send(confirm("none")).await;
    assert_eq!((done.problem, done.grants[&id]), (None, Grant::Authorized));
    assert!(done.review.is_none());

    let seen = server.await.unwrap();
    let requests = sent(&seen, "transfer");
    assert_eq!(requests.len(), 4);
    assert!(
        requests
            .iter()
            .all(|r| r.body["targets"] == lab.targets()
                && r.body["root"]["workspacePath"] == lab.path)
    );
    let named = |body: &Value| {
        json!([
            body["bindingId"],
            body["ownerRevision"],
            body["groupRevision"],
            body["confirmation"]
        ])
    };
    assert_eq!(
        named(&requests[0].body),
        json!(["", 0, 2, "proof of transfer"])
    );
    assert!(requests[0].body.get("password").is_none());
    for forced in &requests[1..] {
        assert_eq!(
            named(&forced.body),
            json!(["binding", 7, 2, "proof of transfer"])
        );
        assert!(forced.body.get("computers").is_none());
    }
    let operations: std::collections::HashSet<_> = requests
        .iter()
        .map(|r| r.body["operationId"].as_str().unwrap())
        .collect();
    assert_eq!(operations.len(), 4); // A new decision is a new operation.
}

/// A lost reply of a switch is only looked up. While the controller is still deciding there is nothing to accept, and a
/// refusal that was lost shows the current facts instead of a repeated request.
#[tokio::test]
async fn lost_switch_is_looked_up() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let foreign = lab.rows("pair", "Computer pair", false, None);
    let own = lab.rows("device", "Desk", true, Some("host-secret-id"));
    let free = || {
        look(
            directory("transfer", false, vec![holder("pair", "same", true)]),
            &foreign,
            &[],
        )
    };
    let switch = "POST computers/device/host/transfer";
    let server = lab
        .play(
            [
                free().split_off(1),
                free(),
                vec![
                    (switch, 503, json!({})),
                    (STATUS, 200, frozen("one", &["running"])),
                    (STATUS, 200, state("cancelled")),
                ],
                free(),
                vec![(switch, 503, json!({})), (STATUS, 200, state("committed"))],
                look(Value::Null, &own, &[]).split_off(1),
            ]
            .concat(),
        )
        .await;
    lab.send(Action::Refresh {}).await;
    lab.send(lab.inspect()).await;
    let lost = lab.send(lab.take(Step::Switch {})).await;
    let deciding = lab.send(lab.take(Step::Check {})).await;
    for snapshot in [&lost, &deciding] {
        assert_eq!(snapshot.problem, Some(Issue::Unconfirmed));
        let takeover = review(snapshot)["takeover"].clone();
        assert_eq!(
            (&takeover["stage"], &takeover["tasks"]),
            (&json!("unknown"), &json!([]))
        );
    }
    // No password was entered for this operation, so its list must not be offered for acceptance.
    let confirm = lab.take(Step::Confirm {
        accept: "one".into(),
    });
    for early in [
        confirm,
        lab.take(Step::Cancel {}),
        lab.take(Step::Switch {}),
    ] {
        assert_eq!(lab.send(early).await.problem, Some(Issue::Stale));
    }
    let refused = lab.send(lab.take(Step::Check {})).await;
    assert_eq!(
        (refused.problem, refused.grants[&id]),
        (None, Grant::Conflict)
    );
    assert!(review(&refused)["takeover"].is_null());
    lab.send(lab.take(Step::Switch {})).await;
    let done = lab.send(lab.take(Step::Check {})).await;
    assert_eq!((done.problem, done.grants[&id]), (None, Grant::Authorized));
    let seen = server.await.unwrap();
    let switches: Vec<_> = sent(&seen, "transfer")
        .iter()
        .map(|s| s.body["operationId"].as_str().unwrap().to_owned())
        .collect();
    let lookups = sent(&seen, "operations/");
    assert!(switches.len() == 2 && lookups.len() == 3);
    assert!(
        lookups[..2].iter().all(|s| s.path.ends_with(&switches[0]))
            && lookups[2].path.ends_with(&switches[1])
    );
}

/// A managed directory is withdrawn by its record and revision. A record that has changed since is left alone, and so is
/// the one of another computer with the same path. Nothing counts as withdrawn until the list shows it.
#[tokio::test]
async fn withdrawal_names_the_revision() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let mut other = lab.rows("old", "Computer old", true, Some("host-other-id"));
    for row in &mut other {
        row["owner"]["bindingId"] = json!("theirs");
        row["owner"]["revision"] = json!(9);
    }
    let own = [
        other.clone(),
        lab.rows("device", "Desk", true, Some("host-secret-id")),
    ]
    .concat();
    let read = |rows: &[Value]| look(Value::Null, rows, &["old"]).split_off(1);
    let revoke = "POST computers/device/host/revoke";
    let server = lab
        .play(
            [
                read(&own),
                read(&own),
                vec![(revoke, 409, refusal("STALE_OWNER"))],
                read(&own),
                read(&own),
                vec![
                    (revoke, 503, json!({})),
                    (STATUS, 404, refusal("NOT_FOUND")),
                ],
                read(&own),
                read(&own),
                vec![(revoke, 200, state("frozen"))],
                read(&own),
                read(&own),
                vec![
                    (revoke, 200, state("committed")),
                    ("GET workspaces", 200, list(own.clone())),
                ],
                read(&own),
                read(&own),
                vec![
                    (revoke, 503, json!({})),
                    (STATUS, 200, state("committed")),
                    ("GET workspaces", 200, list(other)),
                ],
            ]
            .concat(),
        )
        .await;
    lab.send(Action::Refresh {}).await;
    let changed = lab.send(lab.revoke()).await;
    assert_eq!(
        (changed.problem, changed.grants[&id]),
        (Some(Issue::Changed), Grant::Authorized)
    );
    // It may still arrive, so the next step is a look at the list and not another request.
    let lost = lab.send(lab.revoke()).await;
    assert_eq!(
        (lost.problem, lost.grants[&id]),
        (Some(Issue::Unconfirmed), Grant::Unknown)
    );
    assert_eq!(lab.send(lab.revoke()).await.problem, Some(Issue::Stale));
    lab.send(Action::Refresh {}).await;
    // Neither an answer in another state nor a commit that the list does not show counts as done.
    for problem in [Issue::Invalid, Issue::Unconfirmed] {
        let odd = lab.send(lab.revoke()).await;
        assert_eq!(
            (odd.problem, odd.grants[&id]),
            (Some(problem), Grant::Unknown)
        );
        lab.send(Action::Refresh {}).await;
    }
    let done = lab.send(lab.revoke()).await;
    assert_eq!(
        (done.problem, done.grants[&id]),
        (None, Grant::Unauthorized)
    );
    let seen = server.await.unwrap();
    for request in sent(&seen, "revoke") {
        assert_eq!(
            (&request.body["bindingId"], &request.body["ownerRevision"]),
            (&json!("binding"), &json!(3))
        );
        assert_eq!(request.body.as_object().unwrap().len(), 3);
    }
}

/// The list names another application as soon as the controller has recorded it, and forgets it with the conflict. The
/// name of a computer alone does not say who works in the directory.
#[tokio::test]
async fn a_recorded_holder_is_named() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id.to_string();
    let unknown = lab.rows("pair", "Computer pair", false, None);
    let mut recorded = lab.rows("pair", "Computer pair", false, Some("host-other-id"));
    for row in &mut recorded {
        row["owner"]["product"] = json!("vscode");
    }
    let read = |rows: &[Value]| look(Value::Null, rows, &[]).split_off(1);
    let server = lab
        .play([read(&unknown), read(&recorded), read(&[])].concat())
        .await;
    let name = json!({"computer":"Computer pair","product":"vscode"});
    let mut revision = None;
    for (grant, computer, held) in [
        ("conflict", json!("Computer pair"), Value::Null),
        ("conflict", json!("Computer pair"), name),
        ("unauthorized", Value::Null, Value::Null),
    ] {
        let seen = json!(lab.send(Action::Refresh {}).await);
        assert_eq!(seen["grants"][&id], grant);
        assert_eq!(seen["registeredComputers"][&id], computer);
        assert_eq!(seen["held"][&id], held);
        // Each of them is another view, so a decision about the earlier one is refused.
        assert_ne!(
            revision.replace(seen["revision"].clone()),
            Some(seen["revision"].clone())
        );
    }
    server.await.unwrap();
}

/// An earlier registration of this same computer can be replaced from the page that explains it. Another application that
/// appears in between turns the confirmed grant into a question.
#[tokio::test]
async fn outdated_registration_is_replaced() {
    let mut lab = Lab::new(true, Some("host-secret"));
    let id = lab.id;
    let old = lab.rows("device", "Desk", false, None);
    let own = lab.rows("device", "Desk", true, Some("host-secret-id"));
    let read = |rows: &[Value]| look(Value::Null, rows, &[]).split_off(1);
    let owned = || directory("owned", false, vec![]);
    let taken = directory("transfer", false, vec![holder("pair", "same", true)]);
    let server = lab
        .play(
            [
                read(&old),
                look(owned(), &old, &[]),
                read(&old),
                vec![(LOOK, 200, owned()), (GRANT, 409, refusal("STALE_OWNER"))],
                look(taken, &old, &[]),
                look(owned(), &old, &[]),
                read(&old),
                vec![
                    (LOOK, 200, owned()),
                    (GRANT, 200, state("committed")),
                    ("GET workspaces", 200, list(own)),
                ],
            ]
            .concat(),
        )
        .await;
    lab.send(Action::Refresh {}).await;
    let early = lab.send(lab.authorize()).await;
    assert_eq!(early.problem, Some(Issue::Stale)); // The page has not explained the conflict yet.
    lab.send(lab.inspect()).await;
    let refused = lab.send(lab.authorize()).await;
    assert_eq!(
        (refused.problem, refused.grants[&id]),
        (Some(Issue::Conflict), Grant::Conflict)
    );
    assert_eq!(review(&refused)["mode"], "transfer");
    assert_eq!(lab.send(lab.authorize()).await.problem, Some(Issue::Stale));
    lab.send(lab.inspect()).await;
    let done = lab.send(lab.authorize()).await;
    assert_eq!((done.problem, done.grants[&id]), (None, Grant::Authorized));
    server.await.unwrap();
}
