//! Same-area saves between revocation of the old process and launch of its successor.
use super::*;
use crate::storage::{
    AreaPreferences, CatalogAction, ModelChoices, ModelKey, ModelSettings, Permission, PolicyChange,
};
use std::cell::RefCell;

mod joint;

thread_local! {
    // Observe only the test launcher's non-sensitive options, never arguments or session IDs.
    static PLANS: RefCell<Vec<(Permission, bool)>> = const { RefCell::new(Vec::new()) };
}

fn observe(plan: &Launch<'_>) -> Result<Command, Failure> {
    PLANS.with_borrow_mut(|v| v.push((plan.permission, plan.resume)));
    slow_flush(plan)
}

fn add_model(store: &Store) {
    let provider = store.provider_rows().unwrap().remove(0);
    store
        .change_catalog(
            provider.id,
            provider.revision,
            CatalogAction::Create {
                model_id: "alternate".into(),
                enabled: true,
                settings: ModelSettings {
                    context_length: 160_000,
                    max_tokens: 8_000,
                    ..Default::default()
                },
            },
        )
        .unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Save {
    Normal,
    Image,
    Policy,
}

// The same writer, picker revision and native merge as the three desktop commands.
// Only the Webview and Tauri state injection are absent.
fn save(store: &Store, cache: &Cache, key: Key, edit: Save) -> crate::storage::Result<()> {
    let mut lock = cache.try_write().expect("cache held during handoff");
    let prepared = lock
        .as_mut()
        .unwrap()
        .areas
        .get_mut(&key)
        .unwrap()
        .as_mut()
        .unwrap();
    let row = store.provider_rows()?.remove(0);
    let model = ModelKey {
        provider_id: row.id,
        model_id: "alternate".into(),
    };
    prepared.preferences = match edit {
        Save::Normal => store.choose_models(
            key.0,
            key.1,
            &ModelChoices {
                normal: Some(model),
                task_flow: None,
                compaction: None,
            },
            row.revision,
        )?,
        Save::Image => store.choose_image(key.0, key.1, &model, row.revision)?,
        Save::Policy => store.change_policy(
            key.0,
            key.1,
            PolicyChange::PermissionMode(Permission::BypassPermissions),
        )?,
    };
    Ok(())
}

fn disk(store: &Store, key: Key) -> AreaPreferences {
    let p = store
        .list_projects()
        .unwrap()
        .into_iter()
        .find(|p| p.project_id == key.0)
        .unwrap();
    match key.1 {
        Area::Main => p.main,
        Area::Parallel => p.parallel,
    }
}

fn cached(cache: &Cache, key: Key) -> AreaPreferences {
    cache.try_read().unwrap().as_ref().unwrap().areas[&key]
        .as_ref()
        .unwrap()
        .preferences
        .clone()
}

#[derive(Clone, Copy, Debug)]
enum During {
    Save(Save),
    Sequential,
    Peer,
    Rollback,
    Unconfirmed,
    UnconfirmedTemplate,
    PendingQueue,
    CurrentQueue,
    Resume,
    WrongQueue,
    WrongCwd,
    OlderQueue,
    CachedIdentity,
    Context,
    AfterPrepare,
}

fn handoff(reset: bool, case: During) {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    let peer = (key.0, Area::Parallel);
    add_model(&store);
    if matches!(case, During::Rollback | During::UnconfirmedTemplate) {
        let mut defaults = store.workspace_defaults().unwrap();
        defaults.policy.permission_mode = Permission::AcceptEdits;
        store.save_workspace_defaults(&defaults).unwrap();
    }
    let r = controlled(observe, 5);
    let mut old = Tree::start(&r, &store, &startup, key);
    let t = fifo::target(&r, &store, key);
    let prior = startup.areas[&key].as_ref().unwrap().context.generation;
    let cache = RwLock::new(Ok(startup));
    if reset && matches!(case, During::CurrentQueue | During::PendingQueue) {
        // The reset command may have confirmed a later version than cold startup.
        let session = store.session(key.0, key.1).unwrap();
        let mut q = session.request_queue().unwrap();
        q.version += 1;
        session.save_barrier(&q).unwrap();
    }
    let op = operation(&store, key, reset);
    let (tx, events) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let late = matches!(case, During::AfterPrepare);
    let mut revisions = None;
    let (generation, result, plans) = thread::scope(|scope| {
        let job = scope.spawn(|| {
            probe(if late { Step::Prepared } else { Step::Grace }, tx, gate);
            let result = r.change_area(&store, &cache, t, op).unwrap();
            (result, PLANS.take())
        });
        reach(&events, Step::Grace);
        at_eof(&mut old);
        let generation = retained(&r, &store, &cache, t, reset, prior);
        assert!(locked(&old.slot).retiring && !job.is_finished());
        if late {
            old.leader.shutdown(std::net::Shutdown::Write).unwrap();
            reach(&events, Step::Prepared);
        }
        let before = cached(&cache, key);
        let edit = |kind| save(&store, &cache, key, kind);
        match case {
            During::Save(which) => edit(which).unwrap(),
            During::Sequential | During::AfterPrepare => {
                for which in [Save::Normal, Save::Image, Save::Policy] {
                    edit(which).unwrap();
                    assert_eq!(cached(&cache, key), disk(&store, key));
                }
            }
            During::Peer => {
                save(&store, &cache, peer, Save::Policy).unwrap();
                assert_ne!(cached(&cache, peer), before);
                assert_eq!(cached(&cache, peer), disk(&store, peer));
                assert_eq!(cached(&cache, key), before);
            }
            During::Rollback => {
                assert_eq!(
                    failing("workspace.json", Fault::Replace, || edit(Save::Policy)),
                    Error::Io
                );
                assert_eq!(disk(&store, key), before);
            }
            During::Unconfirmed | During::UnconfirmedTemplate => {
                let file = if matches!(case, During::Unconfirmed) {
                    "projects"
                } else {
                    "workspace.json"
                };
                assert_eq!(
                    failing(file, Fault::Directory, || edit(Save::Policy)),
                    Error::DurabilityUncertain
                );
                assert_ne!(disk(&store, key), before);
                assert_eq!(cached(&cache, key), before);
            }
            During::PendingQueue | During::CurrentQueue => {
                edit(Save::Normal).unwrap();
                let session = store.session(key.0, key.1).unwrap();
                let mut q = session.request_queue().unwrap();
                let floor = cache.read().unwrap().as_ref().unwrap().areas[&key]
                    .as_ref()
                    .unwrap()
                    .queue_version;
                revisions = Some((floor, q.version));
                let before = q.fingerprint().unwrap();
                q.version += 1;
                if matches!(case, During::PendingQueue) {
                    let published = std::cell::OnceCell::new();
                    assert_eq!(
                        failing("queue.json", Fault::Directory, || session.save_change(
                            &q,
                            crate::storage::Publication::Guarded {
                                before: &before,
                                published: &published,
                                defer: true
                            }
                        )),
                        Error::DurabilityUncertain
                    );
                    assert_eq!(
                        published.get(),
                        Some(&session.queue().unwrap().fingerprint().unwrap())
                    );
                    assert!(session.queue_pending().unwrap());
                } else {
                    session.save_barrier(&q).unwrap();
                }
            }
            During::Context | During::Resume => {
                edit(Save::Normal).unwrap();
                let session = store.session(key.0, key.1).unwrap();
                let mut c = session.context().unwrap();
                if matches!(case, During::Context) {
                    c.generation += 1;
                } else {
                    c.resume_id = Some(Uuid::new_v4().to_string());
                }
                session.save_context(&c).unwrap();
            }
            During::WrongQueue | During::WrongCwd | During::OlderQueue | During::CachedIdentity => {
                // No production IPC can provide a replacement identity. Simulate
                // a stale cache while the same reservation is still outstanding.
                let mut lock = cache.try_write().unwrap();
                let area = lock
                    .as_mut()
                    .unwrap()
                    .areas
                    .get_mut(&key)
                    .unwrap()
                    .as_mut()
                    .unwrap();
                match case {
                    During::WrongQueue => area.queue_id = Uuid::new_v4(),
                    During::WrongCwd => area.cwd = _tmp.path().to_owned(),
                    During::OlderQueue => area.queue_version += 1,
                    During::CachedIdentity => area.project_id = Uuid::new_v4(),
                    _ => unreachable!(),
                }
            }
        }
        if !late {
            old.leader.shutdown(std::net::Shutdown::Write).unwrap();
        }
        release.send(()).unwrap();
        let (result, plans) = job.join().unwrap();
        (generation, result, plans)
    });
    old.gone(Instant::now(), RETIRE);
    if let Some((floor, version)) = revisions {
        assert_eq!(floor, version, "reservation lost the confirmed revision");
    }
    let slot = locked(&r.registry).slots[&key].clone();
    let state = locked(&slot).state.clone();
    let starts = events.try_iter().filter(|s| *s == Step::Spawned).count();
    assert_eq!(state.generation, generation);
    assert!(!r.matches_history_view(t));
    assert_eq!(r.states().len(), 1);
    assert!(locked(&r.registry).starting.is_empty());
    eprintln!(
        "Z71 reset={reset} change={case:?} failure={:?} starts={starts} plan={plans:?} window={} threshold={}",
        state.failure, state.context_limit, state.compact_at
    );
    if matches!(
        case,
        During::Context
            | During::Resume
            | During::WrongQueue
            | During::WrongCwd
            | During::OlderQueue
            | During::CachedIdentity
            | During::Unconfirmed
            | During::UnconfirmedTemplate
            | During::PendingQueue
    ) {
        if matches!(case, During::PendingQueue) {
            assert!(
                store
                    .session(key.0, key.1)
                    .unwrap()
                    .queue_pending()
                    .unwrap()
            );
        }
        assert_eq!(state.failure, Some(Failure::Preparation));
        assert!(state.pid.is_none() && !state.execution_ready && plans.is_empty() && starts == 0);
        assert!(r.shutdown());
        return;
    }
    assert_eq!(state.failure, None);
    assert_eq!(result.unwrap().generation, generation);
    let current = wait(&r, key, Status::Idle);
    let prefs = cached(&cache, key);
    assert_eq!(prefs, disk(&store, key));
    let model = store.catalog().unwrap();
    let alt = model
        .models
        .iter()
        .find(|m| m.model_id == "alternate")
        .unwrap()
        .id;
    let sequence = matches!(case, During::Sequential | During::AfterPrepare);
    let normal = sequence || matches!(case, During::Save(Save::Normal) | During::CurrentQueue);
    let image = sequence || matches!(case, During::Save(Save::Image));
    let policy = sequence || matches!(case, During::Save(Save::Policy));
    assert_eq!(prefs.normal_model_id, normal.then_some(alt));
    assert_eq!(prefs.image_model_id, image.then_some(alt));
    let permission = if policy && !late {
        Permission::BypassPermissions
    } else {
        Permission::AcceptEdits
    };
    assert_eq!(
        prefs.policy().unwrap().permission_mode == Permission::BypassPermissions,
        policy
    );
    assert_eq!(plans, [(permission, false)]);
    assert_eq!(starts, 1);
    let limits = if normal && !late {
        (160_000, 136_800)
    } else {
        (1_000_000, 784_000)
    };
    assert_eq!((current.context_limit, current.compact_at), limits);
    let session = store.session(key.0, key.1).unwrap();
    let q = session.request_queue().unwrap();
    assert_eq!(current.conversation_id, Some(q.queue_id));
    assert_eq!(
        current.context_generation,
        session.context().unwrap().generation
    );
    assert_eq!(current.queue_version, q.version);
    assert!(q.items.is_empty() && q.submissions.is_empty());
    assert_eq!(locked(&slot).flushed, [0, 1, 0]);
    assert_eq!(locked(&old.slot).flushed[0], 0);
    assert!(r.shutdown());
    empty(&r, &store, cache.read().unwrap().as_ref().unwrap(), key);
}

#[test]
fn z71_switch_normal() {
    handoff(false, During::Save(Save::Normal));
}
#[test]
fn z71_switch_image() {
    handoff(false, During::Save(Save::Image));
}
#[test]
fn z71_switch_policy() {
    handoff(false, During::Save(Save::Policy));
}
#[test]
fn z71_reset_normal() {
    handoff(true, During::Save(Save::Normal));
}
#[test]
fn z71_reset_image() {
    handoff(true, During::Save(Save::Image));
}
#[test]
fn z71_reset_policy() {
    handoff(true, During::Save(Save::Policy));
}
#[test]
fn z71_multiple_saves_take_effect_at_preparation() {
    for reset in [false, true] {
        handoff(reset, During::Sequential);
    }
}
#[test]
fn z71_prepared_inputs_are_frozen() {
    for reset in [false, true] {
        handoff(reset, During::AfterPrepare);
    }
}
#[test]
fn z71_peer_and_rejected_save_do_not_change_the_launch() {
    for reset in [false, true] {
        handoff(reset, During::Peer);
        handoff(reset, During::Rollback);
    }
}
#[test]
fn z71_visible_but_unconfirmed_save_cannot_launch() {
    for reset in [false, true] {
        handoff(reset, During::Unconfirmed);
        handoff(reset, During::UnconfirmedTemplate);
    }
}
#[test]
fn z71_reset_cannot_lower_a_known_queue_floor() {
    for from_slot in [false, true] {
        let (_tmp, store, [p, _], mut startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(fixture, 5);
        r.ensure(&store, &startup, key, None).unwrap();
        let target = fifo::target(&r, &store, key);
        let session = store.session(key.0, key.1).unwrap();
        let before = session.context().unwrap().generation;
        let version = session.request_queue().unwrap().version;
        // Simulate a regressed physical revision without overwriting a queue file.
        if from_slot {
            locked(&locked(&r.registry).slots[&key]).state.queue_version = version + 1;
        } else {
            startup
                .areas
                .get_mut(&key)
                .unwrap()
                .as_mut()
                .unwrap()
                .queue_version = version + 1;
        }
        let cache = RwLock::new(Ok(startup));
        let change = r
            .change_area(&store, &cache, target, AreaChange::Reset(version))
            .unwrap();
        assert_eq!(change.err(), Some(Error::StaleRevision));
        assert_eq!(session.context().unwrap().generation, before);
        assert!(r.matches_history_view(target));
        assert!(r.shutdown());
    }
}

#[test]
fn z71_newer_queue_requires_directory_confirmation() {
    for reset in [false, true] {
        handoff(reset, During::CurrentQueue);
        handoff(reset, During::PendingQueue);
    }
}

#[test]
fn z71_preferences_never_replace_the_reserved_context() {
    for reset in [false, true] {
        handoff(reset, During::Context);
        handoff(reset, During::Resume);
    }
}

#[test]
fn z71_cache_cannot_redirect_a_reservation() {
    for case in [
        During::WrongQueue,
        During::WrongCwd,
        During::OlderQueue,
        During::CachedIdentity,
    ] {
        handoff(false, case);
    }
}

#[test]
fn z71_exit_during_save_handoff_never_publishes_the_old_job() {
    for reset in [false, true] {
        let (_tmp, store, [p, _], startup) = setup();
        let key = (p.project_id, Area::Main);
        let r = controlled(observe, 5);
        let mut old = Tree::start(&r, &store, &startup, key);
        let t = fifo::target(&r, &store, key);
        let (mut peer, turn) = running_peer(&r, &store, &startup, key.0);
        let cache = RwLock::new(Ok(startup));
        let owner = Ok(store.clone());
        let rx = waits(&r);
        let (tx, events) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let op = operation(&store, key, reset);
        thread::scope(|scope| {
            let job = scope.spawn(|| {
                probe(Step::Grace, tx, gate);
                let outcome = r.change_area(&store, &cache, t, op).unwrap();
                assert!(PLANS.take().is_empty());
                outcome
            });
            reach(&events, Step::Grace);
            at_eof(&mut old);
            save(&store, &cache, key, Save::Policy).unwrap();
            let before = cached(&cache, key);
            let began = Instant::now();
            let quit = scope.spawn(|| {
                r.settle_exit(&owner, &cache, |prompt| {
                    assert!(matches!(prompt, ExitPrompt::Stop(_)));
                    healthy(&peer, turn);
                    false
                })
            });
            let deadline = owners(&rx, 1);
            assert!(locked(&r.registry).starting[&key].phase == StartPhase::Draining);
            assert!(cache.try_read().is_err());
            release.send(()).unwrap();
            assert_eq!(job.join().unwrap().err(), Some(Error::ProjectBusy));
            assert!(events.try_iter().next().is_none());
            assert_eq!(quit.join().unwrap(), Ok(false));
            assert!(Instant::now() < deadline);
            eprintln!(
                "Z71 exit reset={reset} cancelled_ms={} peer_interrupt=0 starts=0",
                began.elapsed().as_millis()
            );
            old.gone(began, RETIRE);
            assert_eq!(before, cached(&cache, key));
            assert_eq!(before, disk(&store, key));
            let failed = wait(&r, key, Status::Failed);
            assert!(failed.pid.is_none() && !failed.execution_ready);
            healthy(&peer, turn);
        });
        peer.live();
        assert!(r.shutdown());
    }
}

#[test]
fn z71_initial_and_explicit_retry_require_their_confirmed_snapshot() {
    let (_tmp, store, [p, _], startup) = setup();
    let key = (p.project_id, Area::Main);
    add_model(&store);
    let mut stale = Startup::default();
    stale.areas.insert(key, startup.areas[&key].clone());
    let cache = RwLock::new(Ok(startup));
    save(&store, &cache, key, Save::Normal).unwrap();
    let r = controlled(observe, 5);
    let failed = r.ensure(&store, &stale, key, None).unwrap();
    assert_eq!(failed.failure, Some(Failure::Preparation));
    assert!(PLANS.take().is_empty());
    let mut selected = Startup::default();
    {
        let mut lock = cache.try_write().unwrap();
        let prepared = lock.as_mut().unwrap();
        prepared.retry_failed(&store, key.0, key.1).unwrap();
        selected.areas.insert(key, prepared.areas[&key].clone());
    }
    let retry = r
        .retry(&store, &selected, key.0, key.1, failed.generation)
        .unwrap();
    let live = wait(&r, key, Status::Idle);
    assert_eq!(live.generation, retry.generation);
    assert!(live.generation > failed.generation);
    assert_eq!((live.context_limit, live.compact_at), (160_000, 136_800));
    assert_eq!(PLANS.take(), [(Permission::AcceptEdits, false)]);
    assert_eq!(
        r.retry(&store, &selected, key.0, key.1, failed.generation)
            .unwrap()
            .generation,
        live.generation
    );
    assert!(PLANS.take().is_empty());
    assert_eq!(locked(&locked(&r.registry).slots[&key]).flushed, [0, 1, 0]);
    assert!(r.shutdown());
}
