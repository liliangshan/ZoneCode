//! Registration checks use only disposable identities. The test transport must use loopback.
use super::*;
use crate::remote::{Grant, HostProof, Route, link::Dial, protocol::Negotiated};

mod renewal;
mod waits;

impl MountRequest {
    /// What the answer in these bytes means for this request.
    pub(crate) fn answered(&self, raw: &[u8]) -> Result<String> {
        self.answer(&HostFrame::decode(raw)?).map(str::to_owned)
    }
}

impl crate::remote::Snapshot {
    /// Allow the isolated native FIFO driver to submit the current revision without serializing a session.
    pub(crate) fn revision(&self) -> Uuid {
        self.revision
    }
}

/// The steps of the connection loop, one at a time and with the bytes as they arrive.
impl Registration {
    /// Seed only the isolated controller test's already authorized project and original queue.
    pub(crate) fn fixture_report_scope(&self, target: QueueTarget) -> String {
        assert_eq!(target.project_id, self.pin.project);
        self.scope(target)
    }

    pub(crate) fn fixture_provenance(&self, area: Area) -> crate::storage::reports::Provenance {
        self.provenance(area)
    }

    pub(crate) fn attached(&self, socket: Uuid, raw: &[u8]) -> Result<()> {
        self.accept_attached(socket, &HostFrame::decode(raw)?)
    }

    pub(crate) fn status(
        &self,
        socket: Uuid,
        store: &Store,
        runtimes: &Runtimes,
        target: QueueTarget,
        capable: bool,
    ) -> Result<Value> {
        self.commit_probe(self.prepare_status(socket, store, runtimes, target, capable)?)
    }

    pub(crate) fn registered(&self, socket: Uuid, raw: &[u8]) -> Result<Area> {
        match HostFrame::decode(raw)? {
            HostFrame::Registered(ack) => {
                self.accept_registered(socket, &ack).map(|(area, _)| area)
            }
            _ => Err(Issue::Invalid),
        }
    }

    pub(crate) async fn handle(
        &self,
        socket: Uuid,
        office: &Office,
        store: &Store,
        runtimes: &Runtimes,
        raw: &[u8],
    ) -> Result<Option<Value>> {
        let frame = HostFrame::decode(raw)?;
        self.receive(socket, office, store, runtimes, frame).await
    }

    /// The desktop asks for a continuation now.
    pub(crate) fn click(
        &self,
        socket: Uuid,
        store: &Store,
        runtimes: &Runtimes,
        target: QueueTarget,
        version: u64,
    ) -> Result<(Value, ResumeIntent)> {
        let prepared = self.prepare_status(socket, store, runtimes, target, true)?;
        self.resume_probe(prepared, version, Instant::now() + RESUME_WAIT)
    }

    /// A status of made-up facts, sent at the given moment.
    fn frame(
        &self,
        target: QueueTarget,
        state: &State,
        session: Option<Uuid>,
        capable: bool,
        sent: Instant,
    ) -> Result<Value> {
        let socket = self.now().id.ok_or(Issue::Stale)?;
        let prepared = self.describe(socket, target, state, session, capable)?;
        self.compare(socket, target, Some(&prepared))?;
        self.number(prepared, (sent + FRESH).into())
    }

    fn proof_of(&self, area: Area) -> (RouteProof, ChatRoute, Until) {
        let now = self.now();
        let held = now.held(area).unwrap();
        (
            held.receipt.proof.clone(),
            held.receipt.route.clone(),
            held.until,
        )
    }

    /// Move the end of the confirmed registration of one area, as if it had been sent earlier.
    fn hold_until(&self, area: Area, until: Until) {
        let mut now = self.now();
        let held = now.areas.get_mut(&area).unwrap().held.as_mut();
        held.unwrap().until = until;
    }
}

impl Office {
    /// Use the controller fixture's existing account and machine. Keep the production vault and
    /// every production URL unreachable, and exercise the normal authorization and refresh APIs.
    pub(crate) fn isolated_registration(port: u16) -> Self {
        let mut office = Self::new(false);
        office.service.loopback = Some(format!("http://127.0.0.1:{port}/workspace/api/v1"));
        let state = std::sync::Arc::get_mut(&mut office.session)
            .unwrap()
            .get_mut();
        state.user = Some(Account {
            route: Route::Cn,
            email: "fixture@example.invalid".into(),
            user_id: "u".into(),
            token: "extension-token".into(),
            expires_at: 4_102_444_800_000,
        });
        state.machine = Some(Machine {
            id: "a".into(),
            name: "a".into(),
            identity_version: 1,
            credential: "computer-secret".into(),
            host: None,
            different: Vec::new(),
        });
        office
    }

    /// What the real client presents while connecting. The isolated adapter opens the socket with exactly these headers,
    /// and the temporary controller has issued every value.
    pub(crate) async fn fixture_dial(&self, previous: Option<&Link>) -> (Dial, Value) {
        let dial = self.dial(previous).await.unwrap();
        let headers = dial.headers.iter();
        let headers = headers.map(|(name, v)| (name.to_string(), json!(v.to_str().unwrap())));
        let headers = Value::Object(headers.collect());
        (dial, headers)
    }

    /// What a confirmed grant leaves behind: the identity of this application and the recorded decision.
    fn seed_grant(&mut self, project: Uuid) {
        let state = Arc::get_mut(&mut self.session).unwrap().get_mut();
        state.managed.insert(project, ("binding-a".into(), 7));
        state.set_grant(project, Grant::Authorized);
        let machine = state.machine.as_mut().unwrap();
        machine.identity_version = 4;
        machine.host = Some(HostProof {
            id: "host-a".into(),
            computer_id: "a".into(),
            identity_version: 4,
            version: 1,
            credential: "host-secret".into(),
        });
    }
}

/// Generate local runtime facts and a fully pinned route without consulting any system service.
fn sample() -> (Registration, QueueTarget, State) {
    let project = Uuid::new_v4();
    let pin = Pin {
        account: "account".into(),
        identity: Identity {
            login: "login".into(),
            computer: "a".into(),
            version: 4,
            host: "host-a".into(),
        },
        project,
        path: "file:///demo".into(),
        parallel: Uuid::new_v4(),
        binding_id: "binding-a".into(),
        owner_revision: 7,
    };
    let target = QueueTarget {
        project_id: project,
        chat_area: Area::Main,
        generation: 3,
        queue_id: Uuid::new_v4(),
    };
    let state = State {
        project_id: project,
        chat_area: Area::Main,
        generation: 3,
        pid: Some(10),
        cwd: None,
        status: Status::Idle,
        failure: None,
        execution: None,
        outcome: None,
        execution_ready: true,
        recovery_pending: false,
        retired: None,
        queue_version: 42,
        activity: None,
        waiting_for: None,
        conversation_id: None,
        context_generation: 0,
        context_lost: false,
        context_tokens: None,
        context_limit: 200000,
        compact_at: 128000,
    };
    // The registration holds its rights only weakly, as in the application. A test has no owner for them.
    let session = Box::leak(Box::new(Session {
        user: Some(Account {
            route: Route::Cn,
            email: "fixture@example.invalid".into(),
            user_id: "u".into(),
            token: "fixture-token".into(),
            expires_at: 4_102_444_800_000,
        }),
        ..Session::default()
    }));
    session.set_grant(project, Grant::Authorized);
    (Registration::new(pin, session).unwrap(), target, state)
}

/// A greeting carries independent queue support and registration support.
fn greeting(remote: bool, unified: bool) -> Vec<u8> {
    serde_json::to_vec(&json!({"type":"hello","epoch":"current","connectionId":"socket-1","identityVersion":4,
        "hostId":"host-a","hostBindingV1":true,"mountV1":true,"remoteQueueV1":remote,"unifiedQueueV1":unified,
        "batchSyncV1":false,"remoteResultsV1":true,"remoteApprovalV1":false,"resumeToken":"fixture-resume-0001",
        "frameBudget":{"windowMs":60000,"limit":240,"remaining":240,"nextAvailableInMs":0,"fullyReleasedInMs":0}}))
    .unwrap()
}

/// A connection for the login and application of this registration.
pub(in crate::remote) fn link(
    registration: &Registration,
    remote: bool,
    unified: bool,
) -> Arc<Link> {
    let mut raw: Value = serde_json::from_slice(&greeting(remote, unified)).unwrap();
    raw["desktopWaitV1"] = json!(true);
    raw["remoteApprovalV1"] = json!(true);
    raw["remoteQuestionsV1"] = json!(true);
    raw["remoteModelsV1"] = json!(true);
    raw["areaChangeV1"] = json!(true);
    let greeting = Negotiated::from_hello(raw.to_string().as_bytes()).unwrap();
    Arc::new(Link::new(registration.pin.identity.clone(), greeting))
}

/// Mirror the exact answers of the controller, not the internal state. Used solely to vary one field at a time.
pub(in crate::remote) fn answer(request: &Value, code: &str) -> Vec<u8> {
    let kind = match request["type"].as_str() {
        Some("workspace.attach") => "workspace.attached",
        Some("workspace.detach") => "workspace.detached",
        _ => panic!("not a mount request: {request}"),
    };
    let mut reply = json!({"type":kind,"code":code});
    for key in PROOF.iter().chain(&["requestId"]) {
        reply[*key] = request[*key].clone();
    }
    reply.to_string().into_bytes()
}
pub(in crate::remote) const PROOF: [&str; 4] = ["epoch", "bindingId", "ownerRevision", "mountId"];

pub(in crate::remote) const ROUTE: [&str; 6] = [
    "computerId",
    "workspacePath",
    "chatArea",
    "conversationId",
    "target",
    "targetVersion",
];

pub(in crate::remote) fn receipt(frame: &Value) -> Value {
    let mut reply = json!({"type":"queue.registered"});
    for key in PROOF.iter().chain(&ROUTE).chain(&["requestId", "seq"]) {
        reply[*key] = frame[*key].clone();
    }
    reply
}

/// How the controller lists a directory that is granted to this application and open there.
pub(in crate::remote) fn listed(
    store: &Store,
    project: Uuid,
    binding: &str,
    revision: u64,
) -> [Value; 2] {
    let path = store.office_directory(project).unwrap();
    let parallel = store.office_conversation(project).unwrap();
    [Binding::main(project), Binding::parallel(project, parallel)].map(|b| {
        json!({
        "computerId":"a","computerName":"a","workspacePath":path,"chatArea":b.area,
        "target":b.target,"targetVersion":b.version,"conversationId":b.conversation,
        "directoryBinding":true,"online":true,"statusEpoch":"current",
        "owner":{"hostId":"host-a","bindingId":binding,"revision":revision}})
    })
}

pub(in crate::remote) fn presence() -> Value {
    json!({"items":[{"id":"a","identityVersion":4,"name":"a","online":false}],"nextAfter":""})
}

/// A model that no test ever asks. Without one no task is prepared.
pub(in crate::remote) fn offer_model(store: &Store) {
    let provider = Uuid::new_v4();
    let edit = crate::storage::ProviderEdit {
        id: provider,
        name: "Local".into(),
        protocol: crate::storage::Protocol::Anthropic,
        models: vec!["fixture".into()],
        base_url: Some("http://127.0.0.1:1".into()),
        enabled: Some(true),
        revision: None,
    };
    let rows = store.write_provider(edit, true, None).unwrap();
    store
        .choose_default(provider, "fixture", rows[0].revision)
        .unwrap();
}

/// The mount needs the answer to its own request.
fn open(registration: &Registration, link: &Arc<Link>) -> Uuid {
    let socket = registration.begin(link).unwrap();
    let request = registration.attach(socket).unwrap();
    registration
        .attached(socket, &answer(&request, ""))
        .unwrap();
    socket
}

/// Neither the connection nor its capabilities attest to directory ownership. A disabled area must not retain an
/// earlier receipt.
#[test]
fn mount_and_capability_matrix() {
    let (registration, target, mut state) = sample();
    let session = Some(Uuid::new_v4());
    for flags in 0..8 {
        let link = link(&registration, flags & 1 != 0, flags & 2 != 0);
        let socket = registration.begin(&link).unwrap();
        let capable = flags & 4 != 0;
        let status = |r: &Registration| r.frame(target, &state, session, capable, Instant::now());
        assert!(status(&registration).is_err());
        let request = registration.attach(socket).unwrap();
        assert!(status(&registration).is_err());
        registration
            .attached(socket, &answer(&request, ""))
            .unwrap();
        let frame = status(&registration).unwrap();
        assert_eq!(frame["remoteQueueV1"], flags == 7);
        assert_eq!(frame.get("requestId").is_some(), flags == 7);
        assert_eq!(frame.get("queueVersion").is_some(), flags == 7);
        assert_eq!(frame["ready"], true);
        assert_eq!(frame["isRunning"], false);
        assert_eq!(
            registration
                .registered(socket, receipt(&frame).to_string().as_bytes())
                .is_ok(),
            flags == 7
        );
    }
    let socket = registration.now().id.unwrap();
    assert!(registration.confirmed(socket, target, 42));
    for status in [Status::Starting, Status::Failed, Status::Missing] {
        state.status = status;
        let frame = registration
            .frame(target, &state, None, true, Instant::now())
            .unwrap();
        assert_eq!(frame["ready"], false);
        assert_eq!(frame["isRunning"], false);
        assert_eq!(frame["remoteQueueV1"], false);
        assert!(frame.get("sessionId").is_none());
        assert!(!registration.confirmed(socket, target, 42));
    }
}

/// D04, desktop side. Closing A and opening it again on the same connection must end everything of the first opening,
/// continue the numbers of the connection and leave B alone.
#[test]
fn reopening_one_project_keeps_the_connection_and_ends_the_old_mount() {
    let (mut a, target, state) = sample();
    let (mut b, other, other_state) = sample();
    b.pin.identity = a.pin.identity.clone();
    b.pin.binding_id = "binding-b".into();
    let session = Some(Uuid::new_v4());
    let link = link(&a, true, true);
    let first = open(&a, &link);
    let kept = open(&b, &link);
    let now = Instant::now;
    let old = a.frame(target, &state, session, true, now()).unwrap();
    assert_eq!(a.registered(first, &wire(&old)), Ok(Area::Main));
    let mut last = 0;
    for _ in 0..16 {
        let frame = b.frame(other, &other_state, session, true, now()).unwrap();
        assert_eq!(b.registered(kept, &wire(&frame)), Ok(Area::Main));
        last = frame["seq"].as_u64().unwrap();
    }
    assert_eq!((old["seq"].as_u64(), last), (Some(1), 17));
    // The request is taken before the local rights end. It names exactly the opening it closes.
    let detach = a.detach(first).unwrap();
    assert!(PROOF.iter().all(|key| detach.frame()[*key] == old[*key]));
    a.disconnect(first);
    assert!(!a.is_open(first) && a.now().areas.is_empty());
    // Only the goodbye can still be said, until the next opening takes the place of this one.
    let late = a.detach(first).unwrap();
    assert!(PROOF.iter().all(|key| late.frame()[*key] == old[*key]));
    assert_ne!(late.frame()["requestId"], detach.frame()["requestId"]);
    let second = a.begin(&link).unwrap();
    assert_ne!(first, second);
    assert_eq!(a.detach(first).err(), Some(Issue::Stale));
    let attach = a.attach(second).unwrap();
    assert_eq!(
        (&old["mountId"], &attach["mountId"]),
        (&json!("1"), &json!("2"))
    );
    // Late answers of the first opening, and one that only pretends to be the new one.
    let done = answer(detach.frame(), "");
    assert_eq!(detach.answered(&done).as_deref(), Ok(""));
    assert_eq!(a.attached(second, &done), Err(Issue::Invalid));
    let mut early = attach.clone();
    early["mountId"] = json!("1");
    assert_eq!(a.attached(second, &answer(&early, "")), Err(Issue::Stale));
    early["mountId"] = json!("2");
    early["requestId"] = json!(fresh_request());
    assert_eq!(a.attached(second, &answer(&early, "")), Err(Issue::Stale));
    assert_eq!(a.attached(first, &answer(&attach, "")), Err(Issue::Stale));
    assert!(a.frame(target, &state, session, true, now()).is_err());
    // A lost answer is repeated for the same request, with the same number.
    assert_eq!(a.attach(second).unwrap(), attach);
    assert_eq!(a.attached(second, &answer(&attach, "")), Ok(()));
    assert_eq!(a.attached(second, &answer(&attach, "")), Err(Issue::Stale));
    let next = a.frame(target, &state, session, true, now()).unwrap();
    assert_eq!(next["seq"], last + 1);
    assert_eq!(a.registered(second, &wire(&old)), Err(Issue::Stale));
    assert_eq!(a.registered(second, &wire(&next)), Ok(Area::Main));
    assert!(a.confirmed(second, target, 42) && !a.confirmed(first, target, 42));
    assert!(b.confirmed(kept, other, 42));
    // A new connection starts its own numbers. The project cannot be opened on a connection of another login.
    let renewed = super::tests::link(&a, true, true);
    let third = open(&a, &renewed);
    let fresh = a.frame(target, &state, session, true, now()).unwrap();
    assert_eq!((&fresh["seq"], &fresh["mountId"]), (&json!(1), &json!("1")));
    assert_ne!(third, second);
    a.pin.identity.login = "another".into();
    assert_eq!(a.begin(&renewed), Err(Issue::Stale));
    assert!(a.now().id.is_none());
}

fn wire(status: &Value) -> Vec<u8> {
    receipt(status).to_string().into_bytes()
}

/// A refused attach ends the opening. Whether it is worth trying again depends on the reason alone.
#[test]
fn refused_mounts_are_not_used() {
    for (code, issue) in [
        ("BUSY", Issue::Offline),
        ("INTERNAL_ERROR", Issue::Offline),
        ("DIRECTORY_OWNED", Issue::Conflict),
        ("STALE_OWNER", Issue::Conflict),
        ("BIND_CONFIRM_REQUIRED", Issue::Conflict),
        ("something new", Issue::Conflict),
    ] {
        let (registration, target, state) = sample();
        let link = link(&registration, true, true);
        let socket = registration.begin(&link).unwrap();
        let request = registration.attach(socket).unwrap();
        assert_eq!(
            registration.attached(socket, &answer(&request, code)),
            Err(issue),
            "{code}"
        );
        assert!(registration.now().id.is_none());
        assert!(
            registration
                .frame(target, &state, Some(Uuid::new_v4()), true, Instant::now())
                .is_err()
        );
        let socket = registration.begin(&link).unwrap();
        assert_eq!(registration.attach(socket).unwrap()["mountId"], "2");
    }
}

/// A valid transport receipt cannot outlive a logout, a changed grant or a timed-out click.
/// Stop before HTTP or the FIFO even if the new session names the very same project.
#[tokio::test]
async fn pending_click_is_bound_to_login_grant_and_deadline() {
    let root = tempfile::tempdir().unwrap();
    let store = Store::open(&root.path().join("data")).unwrap();
    let folder = root.path().join("fixture");
    std::fs::create_dir(&folder).unwrap();
    let id = store.register(&folder).unwrap().project_id;
    let runtime = Runtimes::default();
    for case in [
        "logout",
        "changed-user",
        "revoked",
        "rebound",
        "regranted",
        "reinstalled",
        "expired-click",
    ] {
        let mut office = Office::isolated_registration(0);
        office.seed_grant(id);
        let reg = office.registration(&store, id).await.unwrap();
        let link = link(&reg, true, true);
        let socket = open(&reg, &link);
        let (_, mut target, mut facts) = sample();
        target.project_id = id;
        facts.project_id = id;
        let frame = reg
            .frame(target, &facts, Some(Uuid::new_v4()), true, Instant::now())
            .unwrap();
        let mut intent = ResumeIntent {
            socket,
            request_id: frame["requestId"].as_str().unwrap().into(),
            target,
            version: facts.queue_version,
            deadline: Instant::now() + RESUME_WAIT,
        };
        let state = std::sync::Arc::get_mut(&mut office.session)
            .unwrap()
            .get_mut();
        let expected = match case {
            "logout" => {
                state.clear();
                Issue::Expired
            }
            "changed-user" => {
                state.user.as_mut().unwrap().user_id = "another".into();
                Issue::Conflict
            }
            "revoked" => {
                state.set_grant(id, Grant::Unauthorized);
                Issue::Conflict
            }
            "rebound" => {
                state.fence();
                Issue::Conflict
            }
            "regranted" => {
                state.managed.get_mut(&id).unwrap().1 += 1;
                state.align(id);
                Issue::Conflict
            }
            "reinstalled" => {
                let machine = state.machine.as_mut().unwrap();
                machine.host.as_mut().unwrap().id = "host-b".into();
                Issue::Conflict
            }
            "expired-click" => {
                intent.deadline = Instant::now();
                Issue::Stale
            }
            _ => unreachable!(),
        };
        reg.registered(socket, &serde_json::to_vec(&receipt(&frame)).unwrap())
            .unwrap();
        assert_eq!(
            reg.continue_desktop(intent, &office, &store, &runtime)
                .await,
            Err(expected),
            "{case}"
        );
        assert!(runtime.states().is_empty());
    }
}

/// A malformed, duplicated, replaced, expired or previous-socket response never releases work.
#[test]
fn receipts_are_exact_single_use_and_bounded() {
    let (registration, target, state) = sample();
    let link = link(&registration, true, true);
    let socket = open(&registration, &link);
    let session = Some(Uuid::new_v4());
    let first = registration
        .frame(target, &state, session, true, Instant::now())
        .unwrap();
    let frame = registration
        .frame(target, &state, session, true, Instant::now())
        .unwrap();
    let valid = receipt(&frame);
    assert!(registration.registered(socket, &wire(&first)).is_err());
    for key in valid.as_object().unwrap().keys() {
        let mut wrong = valid.clone();
        wrong[key] = match key.as_str() {
            "targetVersion" => json!(2),
            "ownerRevision" => json!(6),
            "seq" => json!(9000),
            "mountId" => json!("9"),
            "chatArea" => json!("parallel"),
            _ => json!("other"),
        };
        assert!(
            registration
                .registered(socket, wrong.to_string().as_bytes())
                .is_err()
        );
        wrong.as_object_mut().unwrap().remove(key);
        assert!(
            registration
                .registered(socket, wrong.to_string().as_bytes())
                .is_err()
        );
        assert!(!registration.confirmed(socket, target, 42));
    }
    let raw = serde_json::to_vec(&valid).unwrap();
    assert_eq!(registration.registered(socket, &raw), Ok(Area::Main));
    assert!(registration.registered(socket, &raw).is_err());
    assert!(registration.confirmed(socket, target, 42));
    assert!(!registration.confirmed(socket, target, 43));
    for wrong in [
        QueueTarget {
            generation: 4,
            ..target
        },
        QueueTarget {
            project_id: Uuid::new_v4(),
            ..target
        },
        QueueTarget {
            queue_id: Uuid::new_v4(),
            ..target
        },
        QueueTarget {
            chat_area: Area::Parallel,
            ..target
        },
    ] {
        assert!(!registration.confirmed(socket, wrong, 42));
    }
    registration.hold_until(Area::Main, Instant::now().into());
    assert!(!registration.confirmed(socket, target, 42));
    let late = registration
        .frame(target, &state, session, true, Instant::now() - FRESH)
        .unwrap();
    assert!(registration.registered(socket, &wire(&late)).is_err());
    let other = open(&registration, &link);
    registration.disconnect(socket);
    let new = registration
        .frame(target, &state, session, true, Instant::now())
        .unwrap();
    assert_eq!(new["seq"], 4);
    assert!(registration.registered(socket, &wire(&new)).is_err());
    assert!(registration.registered(other, &raw).is_err());
    assert_eq!(registration.registered(other, &wire(&new)), Ok(Area::Main));
    registration.disconnect(other);
    assert!(!registration.confirmed(other, target, 42));
}

/// Putting a status together costs nothing: it takes no number and leaves the last confirmation in force. Both change with
/// the writer's turn, so the numbers on the wire are in order whoever was ready first.
#[test]
fn a_status_gets_its_number_when_it_is_written() {
    let (a, target, state) = sample();
    let (mut b, other, other_state) = sample();
    b.pin.identity = a.pin.identity.clone();
    let session = Some(Uuid::new_v4());
    let link = link(&a, true, true);
    let [first, second] = [open(&a, &link), open(&b, &link)];
    let ready = |version| {
        let state = State {
            queue_version: version,
            ..state.clone()
        };
        a.describe(first, target, &state, session, true).unwrap()
    };
    let known = a.commit_probe(ready(42)).unwrap();
    assert_eq!(a.registered(first, &wire(&known)), Ok(Area::Main));
    let (early, dropped, late) = (ready(43), ready(44), ready(45));
    let sibling = b.describe(second, other, &other_state, session, true);
    drop(dropped);
    assert!(a.confirmed(first, target, 42));
    let numbers: Vec<_> = [
        a.commit_probe(late),
        b.commit_probe(sibling.unwrap()),
        a.commit_probe(early),
    ]
    .into_iter()
    .map(|frame| frame.unwrap())
    .collect();
    let seq = |frame: &Value| frame["seq"].as_u64().unwrap();
    assert_eq!(numbers.iter().map(seq).collect::<Vec<_>>(), [2, 3, 4]);
    // The last confirmation holds until the answer to the last status. The answer to an earlier one is late.
    assert!(a.confirmed(first, target, 42));
    assert_eq!(a.registered(first, &wire(&numbers[0])), Err(Issue::Stale));
    assert!(a.confirmed(first, target, 42));
    assert_eq!(a.registered(first, &wire(&numbers[2])), Ok(Area::Main));
    assert!(a.confirmed(first, target, 43) && !a.confirmed(first, target, 42));
    // One that was ready before the opening ended is not written any more, and leaves no gap for the others.
    let late = ready(46);
    a.disconnect(first);
    assert_eq!(a.commit_probe(late).err(), Some(Issue::Stale));
    let next = b.describe(second, other, &other_state, session, true);
    assert_eq!(b.commit_probe(next.unwrap()).unwrap()["seq"], 5);
}

/// What one area does not allow any more ends at once and not with the next answer. That is true if a phone cannot use it
/// now, and if another conversation has taken its place. The other area goes on, and no late answer brings anything back.
#[test]
fn one_area_ends_without_the_other() {
    let session = Some(Uuid::new_v4());
    for replaced in [false, true] {
        let (reg, main, state) = sample();
        let socket = open(&reg, &link(&reg, true, true));
        let parallel = QueueTarget {
            chat_area: Area::Parallel,
            queue_id: Uuid::new_v4(),
            ..main
        };
        let sibling = State {
            chat_area: Area::Parallel,
            ..state.clone()
        };
        let say = |target: QueueTarget, state: &State| {
            let sent = Instant::now();
            reg.frame(target, state, session, true, sent).unwrap()
        };
        for (target, state) in [(main, &state), (parallel, &sibling)] {
            let frame = say(target, state);
            assert_eq!(reg.registered(socket, &wire(&frame)), Ok(target.chat_area));
        }
        let until = |area| {
            let now = reg.now();
            now.held(area).map(|held| held.until.past())
        };
        let pending = say(main, &state);
        let (next, facts) = if replaced {
            let next = QueueTarget {
                generation: main.generation + 1,
                ..main
            };
            let state = State {
                generation: next.generation,
                ..state.clone()
            };
            (next, state)
        } else {
            let state = State {
                execution_ready: false,
                ..state.clone()
            };
            (main, state)
        };
        let status = say(next, &facts);
        assert_eq!(status["remoteQueueV1"], replaced);
        assert_eq!(
            (until(Area::Main), until(Area::Parallel)),
            (Some(true), Some(false))
        );
        assert!(!reg.confirmed(socket, main, 42) && reg.confirmed(socket, parallel, 42));
        assert_eq!(reg.registered(socket, &wire(&pending)), Err(Issue::Stale));
        assert!(!reg.confirmed(socket, main, 42));
        let answered = reg.registered(socket, &wire(&status));
        assert_eq!(answered.is_ok(), replaced);
        assert_eq!(reg.confirmed(socket, next, 42), replaced);
        assert!(reg.confirmed(socket, parallel, 42) && reg.is_open(socket));
    }
}
