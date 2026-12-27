//! One real process of this application against the isolated controller of `tests/remote-owner`. That side only starts,
//! asks and stops it. The connection is this process's own, over the ordinary client.
use super::*;
use crate::{
    runtime::{ControlDecision, QuestionReply, QueueTarget, TextSubmission},
    storage::{Area, CloseKind},
};
use tokio::io::{AsyncBufReadExt, BufReader};

/// The controller keeps its real times, so an answer may take as long as its question to another process.
fn pace() -> Pace {
    let ms = Duration::from_millis;
    Pace {
        limits: Limits {
            answer: ms(9000),
            greeting: ms(500),
            ..Limits::default()
        },
        look: ms(200),
        doubt: ms(1000),
        soon: ms(500),
        late: ms(2000),
        ..Pace::default()
    }
}

/// The same, so many times as fast. The other side lets the controller's count of frames run as fast.
fn hurried(fast: u32) -> Pace {
    let Pace { times, .. } = Pace::default();
    let pace = pace();
    Pace {
        attach: pace.attach / fast,
        answer: pace.answer / fast,
        glance: pace.glance / fast,
        renew: pace.renew / fast,
        lapse: pace.lapse / fast,
        ask: pace.ask / fast,
        times: Times {
            window: times.window / fast,
            pressing: times.pressing / fast,
            answer: times.answer / fast,
            longest: times.longest / fast,
        },
        ..pace
    }
}

fn port(name: &str) -> u16 {
    std::env::var(name).unwrap().parse().unwrap()
}

/// One started application and its projects, by their number.
struct Running {
    app: Desktop,
    task: JoinHandle<()>,
    /// What keeps the page of an open window up to date.
    window: Option<JoinHandle<()>>,
    projects: Vec<Uuid>,
    /// A question of the window about a project that is about to close.
    closing: HashMap<Uuid, Uuid>,
}

impl Running {
    fn start(step: &Value) -> crate::storage::Result<Self> {
        let root = std::path::Path::new(step["root"].as_str().unwrap());
        // As in the application: without the data of its own, a process never gets as far as a connection.
        let store = Store::open_profile(root)?;
        let count = step["projects"].as_u64().unwrap_or(0) as usize;
        let (runtimes, projects) = if count > 0 {
            let work = root.join("work");
            std::fs::create_dir(&work).unwrap();
            projects::workspace(&work, &store, count)
        } else {
            Default::default()
        };
        let mut office = Office::isolated_registration(port("ZONECODE_OFFICE_TEST_PORT"));
        office.hub.pace = match step["fast"].as_u64() {
            Some(fast) => hurried(fast as u32),
            None => pace(),
        };
        let state = Arc::get_mut(&mut office.session).unwrap().get_mut();
        state.machine.as_mut().unwrap().host =
            serde_json::from_value(step["host"].clone()).unwrap();
        // As after the installation: this computer knows no account yet.
        let blank = step["blank"] == true;
        if blank {
            (state.user, state.machine) = (None, None);
        }
        let app = Desktop {
            office: Arc::new(office),
            store,
            runtimes: Arc::new(runtimes),
        };
        let shown = app.clone();
        let window = async move { shown.office.follow(&shown.store, |_| true).await };
        Ok(Self {
            task: app.run(),
            window: blank.then(|| tokio::spawn(window)),
            app,
            projects,
            closing: HashMap::new(),
        })
    }

    /// What names a project on this computer. Nobody else may learn it without a grant.
    fn names(&self) -> Value {
        let store = &self.app.store;
        let rows = self.projects.iter().map(|id| {
            let parallel = store.office_conversation(*id).unwrap();
            json!({"id":id,"path":store.office_directory(*id).unwrap(),"parallel":parallel})
        });
        rows.collect()
    }

    /// What the window would see, and the proof that a second process of the same application would have to share.
    async fn seen(&self, shown: Snapshot) -> Value {
        let state = self.app.office.session.write().await;
        let host = state.machine.as_ref().and_then(|m| m.host.clone());
        let open = self.app.office.hub.board.open();
        let open = self.projects.iter().map(|id| open.contains(id));
        json!({"remote":shown.remote,"signedIn":shown.email.is_some(),"problem":shown.problem,"host":host,
            "checked":shown.checked,"presence":shown.presence,"open":open.collect::<Vec<_>>(),"deliveries":shown.deliveries})
    }

    async fn look(&self) -> Value {
        self.seen(self.app.office.snapshot().await).await
    }

    async fn act(&self, action: Action) -> Value {
        let Desktop {
            office,
            store,
            runtimes,
        } = &self.app;
        let revision = office.snapshot().await.revision;
        let shown = match action {
            Action::Retire(shown) => {
                office
                    .end_deliveries(store, runtimes, revision, &shown)
                    .await
            }
            action => office.act(store, revision, action).await,
        };
        self.seen(shown).await
    }

    /// Something that the user or a task does with one project.
    async fn work(&mut self, kind: &str, step: &Value) -> Value {
        let id = self.projects[step["project"].as_u64().unwrap() as usize];
        let area = if step["parallel"] == true {
            Area::Parallel
        } else {
            Area::Main
        };
        let Desktop {
            store, runtimes, ..
        } = &self.app;
        match kind {
            "authorize" => {
                let name = "a".into();
                let project_id = id;
                return self.act(Action::Authorize { project_id, name }).await;
            }
            "revoke" => return self.act(Action::Revoke { project_id: id }).await,
            "close" => {
                let plan = runtimes.begin_close(store, id, CloseKind::Close).unwrap();
                self.closing.insert(id, plan.intent.token);
            }
            "reopen" => {
                let token = self.closing.remove(&id).unwrap();
                runtimes.cancel_close(store, id, token).unwrap();
            }
            "switch" | "move-original" | "reset" | "reject-busy-slot" => {
                let target = runtimes.control_target((id, area));
                let prior = store.office_slot(id, area).unwrap();
                let mut startup = store.recover_open().unwrap();
                let selected = match kind {
                    "move-original" => Some(
                        store
                            .conversations(id)
                            .unwrap()
                            .into_iter()
                            .find(|row| row.owner.is_none())
                            .unwrap()
                            .id,
                    ),
                    "reject-busy-slot" => {
                        Some(runtimes.control_target((id, Area::Parallel)).queue_id)
                    }
                    _ => None,
                };
                let result = self
                    .app
                    .office
                    .with_area_change(target, || {
                        if kind == "reset" {
                            let version = store.session(id, area).unwrap().queue().unwrap().version;
                            runtimes.reset_context(store, &mut startup, target, version)
                        } else {
                            runtimes.change_conversation(store, &mut startup, target, selected)
                        }
                    })
                    .unwrap();
                let next = runtimes.control_target((id, area));
                if kind == "reject-busy-slot" {
                    assert!(result.is_err());
                    assert_eq!(store.office_slot(id, area).unwrap(), prior);
                    assert_eq!(target.queue_id, next.queue_id);
                } else {
                    result.unwrap();
                    assert_eq!(store.office_slot(id, area).unwrap().0, prior.0 + 1);
                    if let Some(wanted) = selected {
                        assert_eq!(wanted, next.queue_id);
                    }
                }
            }
            "continue" => {
                let target = runtimes.control_target((id, area));
                let version = store.session(id, area).unwrap().queue().unwrap().version;
                assert!(runtimes.waits_for_phone(store, target, version));
                let result = self.app.office.go_on(target, version).await;
                return json!({"problem":result.err()});
            }
            // Tasks of this project have ended while nobody could be told.
            "seed" => {
                let reg = self.app.office.registration(store, id).await.unwrap();
                let each = step["count"].as_u64().unwrap() as usize / 2;
                for area in [Area::Main, Area::Parallel] {
                    let target = runtimes.control_target((id, area));
                    let from = reg.fixture_provenance(area);
                    let scope = from.scope(id, area, target.queue_id);
                    store.fixture_from(target, &scope, Some(&from), each);
                }
            }
            "document" => {
                let folder = store.office_root(id).unwrap().0;
                std::fs::write(folder.join("document-on-input"), []).unwrap();
                std::fs::write(folder.join("permission-on-input"), []).unwrap();
            }
            "bind-document" => {
                let owner = runtimes
                    .states()
                    .into_iter()
                    .find(|s| s.project_id == id && s.chat_area == area)
                    .unwrap()
                    .execution
                    .unwrap();
                runtimes.control_document(store, owner, false);
            }
            "permission" => {
                let folder = store.office_root(id).unwrap().0;
                std::fs::write(folder.join("permission-on-input"), []).unwrap();
            }
            "observe" => {
                let folder = store.office_root(id).unwrap().0;
                std::fs::create_dir(folder.join("probe-inputs")).unwrap();
            }
            // One private turn stays open on the desktop throughout both phone submissions.
            "private" => {
                assert!(self.app.office.registration(store, id).await.is_err());
                let target = runtimes.control_target((id, area));
                let provider = store.provider_rows().unwrap().remove(0);
                let input = TextSubmission {
                    project_id: id,
                    chat_area: area,
                    generation: target.generation,
                    queue_id: target.queue_id,
                    submission_id: Uuid::new_v4(),
                    draft_revision: 1,
                    provider_id: provider.id,
                    revision: provider.revision,
                    model_id: "fixture".into(),
                    workflow: false,
                    text: "private-C".into(),
                    attachments: vec![],
                };
                let receipt = runtimes.submit_confirmed(store, input).await.unwrap();
                return json!({"runId":receipt.execution.unwrap().execution_id});
            }
            "answer" | "reply" => {
                let owner = runtimes
                    .states()
                    .into_iter()
                    .find(|s| s.project_id == id && s.chat_area == area)
                    .and_then(|s| s.execution)
                    .unwrap();
                assert_eq!(step["runId"], json!(owner.execution_id));
                if kind == "reply" {
                    let folder = store.office_root(id).unwrap().0;
                    std::fs::write(folder.join("answer-with-text"), []).unwrap();
                    std::fs::write(folder.join("finish-on-answer"), []).unwrap();
                    runtimes.control_reply(owner);
                }
                let decision = ControlDecision::Respond {
                    replies: vec![QuestionReply {
                        index: 0,
                        choices: vec![0],
                        custom: String::new(),
                    }],
                };
                assert!(runtimes.answer_execution(owner, "q", decision));
            }
            "inspect" => {
                let folder = store.office_root(id).unwrap().0.join("probe-inputs");
                let file = folder.join(if area == Area::Main {
                    "main"
                } else {
                    "parallel"
                });
                let raw = std::fs::read_to_string(file)
                    .or_else(|e| match e.kind() {
                        std::io::ErrorKind::NotFound => Ok(String::new()),
                        _ => Err(e),
                    })
                    .unwrap();
                let received: Vec<Value> = raw
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                let queue = store.session(id, area).unwrap().queue().unwrap();
                let state = runtimes
                    .states()
                    .into_iter()
                    .find(|s| s.project_id == id && s.chat_area == area)
                    .unwrap();
                let history: Vec<_> = store
                    .history(id, area)
                    .unwrap()
                    .into_iter()
                    .filter(|m| m.role == "user")
                    .flat_map(|m| m.segments)
                    .filter(|s| s.kind == "text")
                    .map(|s| s.text)
                    .collect();
                let target = QueueTarget {
                    project_id: id,
                    chat_area: area,
                    generation: state.generation,
                    queue_id: queue.queue_id,
                };
                let counts = runtimes.control_counts(target, None);
                let performed = store
                    .office_root(id)
                    .unwrap()
                    .0
                    .join("approved-marker")
                    .try_exists()
                    .unwrap();
                return json!({"performed":performed,"responses":counts[2],"waiting":state.waiting_for,
                    "received":received,"history":history,"results":queue.results.len(),
                    "idle":state.status == crate::runtime::Status::Idle,
                    "lastResult":queue.results.last().map(|row| &row["executionId"]),
                    "runId":state.execution.map(|e| e.execution_id)});
            }
            "finish" => {
                let folder = &store.office_root(id).unwrap().0;
                std::fs::write(folder.join("finish-on-answer"), []).unwrap();
            }
            _ => panic!("unexpected step"),
        }
        json!({})
    }

    /// The tasks that each CLI has received, the results that the controller has not saved yet, and those which it will
    /// never get, because the user has ended their delivery.
    fn tasks(&self) -> Value {
        let app = &self.app;
        let rows = self.projects.iter().map(|id| {
            [Area::Main, Area::Parallel].map(|area| {
                let queue = app.store.session(*id, area).unwrap().queue().unwrap();
                let target = QueueTarget {
                    project_id: *id,
                    chat_area: area,
                    generation: 0,
                    queue_id: queue.queue_id,
                };
                let inputs = app.runtimes.control_counts(target, None)[0];
                let unsaved = queue.pending_reports.len();
                let ended = |row: &&Value| row["undelivered"].is_object();
                let ended = queue.results.iter().filter(ended).count();
                json!({"inputs":inputs,"unsaved":unsaved,"ended":ended})
            })
        });
        json!({"tasks":rows.collect::<Vec<_>>()})
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires npm run test:connection with the local controller module"]
async fn controller_connection() {
    let pipe = TcpStream::connect(("127.0.0.1", port("ZONECODE_FRAME_PORT")));
    let (read, mut write) = pipe.await.unwrap().into_split();
    let mut steps = BufReader::new(read).lines();
    let mut running: Option<Running> = None;
    while let Some(line) = steps.next_line().await.unwrap() {
        let step: Value = serde_json::from_str(&line).unwrap();
        let kind = step["do"].as_str().unwrap();
        let answer = match (kind, &mut running) {
            ("start", None) => match Running::start(&step) {
                Err(error) => json!({"locked":error == crate::storage::Error::InUse}),
                Ok(started) => json!({"projects":running.insert(started).names()}),
            },
            ("until", Some(this)) => {
                let mut changes = this.app.office.watch();
                let wanted =
                    changes.wait_for(|r| step["remote"] == serde_json::to_value(r).unwrap());
                let found = timeout(LIMIT * 4, wanted).await.is_ok();
                let mut answer = this.look().await;
                answer["found"] = json!(found);
                answer
            }
            ("look", Some(this)) => this.look().await,
            ("act", Some(this)) => {
                let action = serde_json::from_value(step["action"].clone()).unwrap();
                this.act(action).await
            }
            ("tasks", Some(this)) => this.tasks(),
            ("quit", _) => {
                if let Some(this) = running.take() {
                    this.app.office.close_hub().await;
                    timeout(LIMIT, this.task).await.unwrap().unwrap();
                    if let Some(window) = this.window {
                        window.abort();
                    }
                    this.app.runtimes.shutdown();
                }
                json!({})
            }
            (kind, Some(this)) => this.work(kind, &step).await,
            _ => panic!("unexpected step"),
        };
        write
            .write_all(format!("{answer}\n").as_bytes())
            .await
            .unwrap();
    }
    assert!(running.is_none(), "ended without a goodbye");
}
