//! Running services, kept between calls. One instance belongs to one conversation in one area
//! and to one saved configuration. A room admits one caller at a time, so calls to the same
//! instance run in order and callers that arrive during a start share it.
use super::{client::Client, launch::Runner, receipts::Conversation, snapshot::Snapshot};
use crate::storage::Area;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
    },
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::{Mutex as Room, Notify, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore, watch};
use uuid::Uuid;

/// Counted from the end of the last call.
pub(super) const IDLE: Duration = Duration::from_secs(30 * 60);
/// After this much rest, for example a night's sleep, ask before relying on an instance.
const REST: Duration = Duration::from_secs(60);
const PING: Duration = Duration::from_secs(5);
/// An npx service takes about 200 MB. Remote services need no process and do not count.
pub(super) const LOCAL: usize = 6;
const STARTING: usize = 2;
const RETRY: Duration = Duration::from_secs(5);
const CLOSED: &str = "The user closed this service.";
const GRACE: Duration = Duration::from_secs(2);
/// Quitting has a time limit of its own, see Manager::shutdown.
const QUIT: Duration = Duration::from_secs(1);

pub(super) fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub project: Uuid,
    pub area: Area,
    pub conversation: Conversation,
    pub label: String,
    /// Digest of the saved text. Any edit gives a new instance.
    pub content: [u8; 32],
}

pub(super) fn content_digest(content: &str) -> [u8; 32] {
    Sha256::digest(content.as_bytes()).into()
}

/// The steady clock pauses while the computer sleeps, the other one can be changed by the
/// user. Taking the later of both never keeps an instance for too long.
#[derive(Clone, Copy)]
pub(super) struct Moment(Instant, SystemTime);

impl Moment {
    fn now() -> Self {
        Self(Instant::now(), SystemTime::now())
    }

    pub(super) fn elapsed(self) -> Duration {
        self.0.elapsed().max(self.1.elapsed().unwrap_or_default())
    }
}

/// Counts work that has to end before the app may quit.
pub(super) struct Ticket(Arc<Pool>);
impl Drop for Ticket {
    fn drop(&mut self) {
        *locked(&self.0.busy) -= 1;
        self.0.quiet.notify_all();
    }
}

pub(super) struct Running {
    pub client: Client,
    /// The tools this very process offers.
    pub offers: Snapshot,
    used: Moment,
    /// Held until the process is gone. None for a remote service.
    seat: Option<OwnedSemaphorePermit>,
    ticket: Ticket,
}

#[derive(Default)]
pub(super) struct Content {
    pub running: Option<Running>,
    /// Why the last start failed, for callers that were already waiting for it.
    failure: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// All places are taken by instances in use.
    Waiting,
    Starting,
    Busy,
    Idle,
}

/// Readable while a call holds the room.
#[derive(Clone, Copy)]
struct View {
    phase: Phase,
    group: Option<u32>,
    used: Moment,
}

/// One instance as the tool list shows it.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub label: String,
    pub area: Area,
    pub phase: Phase,
    /// Seconds since the last call ended. Only while idle.
    pub idle: Option<u64>,
    pub local: bool,
    /// Bytes used by the whole process group. None if it cannot be measured.
    pub memory: Option<u64>,
}

pub(super) struct Slot {
    room: Arc<Room<Content>>,
    local: bool,
    /// None while there is no process.
    view: Mutex<Option<View>>,
    /// The user closed it. Ends a start and a call at once.
    pub ended: watch::Sender<bool>,
    /// Finished starts, good or bad.
    attempts: AtomicU64,
    /// Calls that want this instance. A start that nobody waits for any more is given up.
    wanted: watch::Sender<usize>,
    /// Replaced or closed: end the instance as soon as its current call has ended.
    retired: AtomicBool,
}

impl Slot {
    fn show(&self, phase: Phase, group: Option<u32>) {
        *locked(&self.view) = Some(View {
            phase,
            group,
            used: Moment::now(),
        });
    }

    fn turn(&self, phase: Phase) {
        if let Some(view) = &mut *locked(&self.view) {
            view.phase = phase;
            view.used = Moment::now();
        }
    }

    fn hide(&self) {
        *locked(&self.view) = None;
    }
}

struct Interest(Arc<Slot>);
impl Drop for Interest {
    fn drop(&mut self) {
        self.0.wanted.send_modify(|n| *n -= 1);
    }
}

pub(super) struct Lease {
    pub slot: Arc<Slot>,
    pub content: OwnedMutexGuard<Content>,
    /// Set when the instance cannot be trusted with another call.
    pub broken: bool,
}

/// What a start needs, independent of the call that caused it.
pub(super) struct Plan {
    pub local: Option<Runner>,
    pub start: Box<dyn FnOnce() -> Result<Client, String> + Send>,
    pub label: String,
}

pub(super) struct Pool {
    slots: Mutex<HashMap<Key, Arc<Slot>>>,
    /// Replaced, but still in a call.
    ending: Mutex<Vec<(Key, Weak<Slot>)>>,
    seats: Arc<Semaphore>,
    starting: Semaphore,
    /// An instance became idle, so its seat could be given to someone else.
    freed: Notify,
    busy: Mutex<usize>,
    quiet: Condvar,
    pub stop: watch::Sender<bool>,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            slots: Mutex::default(),
            ending: Mutex::default(),
            seats: Arc::new(Semaphore::new(LOCAL)),
            starting: Semaphore::new(STARTING),
            freed: Notify::new(),
            busy: Mutex::default(),
            quiet: Condvar::new(),
            stop: watch::channel(false).0,
        }
    }
}

impl Pool {
    pub(super) fn ticket(self: &Arc<Self>) -> Ticket {
        *locked(&self.busy) += 1;
        Ticket(self.clone())
    }

    pub(super) fn busy(&self) -> usize {
        *locked(&self.busy)
    }

    pub(super) fn wait_quiet(&self, limit: Duration) {
        let _ = self
            .quiet
            .wait_timeout_while(locked(&self.busy), limit, |n| *n > 0);
    }

    fn stopping(&self) -> bool {
        *self.stop.borrow()
    }

    /// Wait for the instance and start it if there is none. The wait ends with the caller;
    /// a start goes on for the others.
    pub(super) async fn lease(self: &Arc<Self>, key: Key, plan: Plan) -> Result<Lease, String> {
        let slot = {
            let mut slots = locked(&self.slots);
            let slot = slots.entry(key).or_insert_with(|| {
                Arc::new(Slot {
                    room: Arc::default(),
                    local: plan.local.is_some(),
                    view: Mutex::default(),
                    ended: watch::channel(false).0,
                    attempts: AtomicU64::new(0),
                    wanted: watch::channel(0).0,
                    retired: AtomicBool::new(false),
                })
            });
            // Under the map's lock, so an unused slot is never removed in between.
            slot.wanted.send_modify(|n| *n += 1);
            slot.clone()
        };
        let _interest = Interest(slot.clone());
        let seen = slot.attempts.load(SeqCst);
        let mut ended = slot.ended.subscribe();
        let mut content = tokio::select! {
            biased;
            _ = ended.wait_for(|ended| *ended) => return Err(CLOSED.into()),
            content = slot.room.clone().lock_owned() => content,
        };
        if let Some(running) = &mut content.running
            && !usable(running, &plan.label).await
        {
            self.drop_instance(&slot, &mut content);
        }
        if content.running.is_none() {
            if slot.attempts.load(SeqCst) != seen
                && let Some(reason) = &content.failure
            {
                return Err(reason.clone());
            }
            let (send, started) = tokio::sync::oneshot::channel();
            let (pool, owner, ticket) = (self.clone(), slot.clone(), self.ticket());
            tokio::spawn(async move {
                let (mut wanted, mut stop) = (owner.wanted.subscribe(), pool.stop.subscribe());
                let mut ended = owner.ended.subscribe();
                let result = tokio::select! {
                    biased;
                    _ = stop.wait_for(|stop| *stop) => return owner.hide(),
                    _ = wanted.wait_for(|n| *n == 0) => return owner.hide(),
                    _ = ended.wait_for(|ended| *ended) => Err(CLOSED.into()),
                    result = pool.start(plan, &owner) => result,
                };
                owner.attempts.fetch_add(1, SeqCst);
                content.failure = None;
                match result {
                    Ok((client, offers, seat)) => {
                        owner.show(Phase::Idle, client.group());
                        content.running = Some(Running {
                            client,
                            offers,
                            used: Moment::now(),
                            seat,
                            ticket,
                        });
                    }
                    Err(reason) => {
                        owner.hide();
                        content.failure = Some(reason);
                    }
                }
                // Without a receiver the room opens for the next caller.
                let _ = send.send(content);
            });
            content = started.await.map_err(|_| "The app is closing.")?;
        }
        if content.running.is_none() {
            return Err(content
                .failure
                .clone()
                .unwrap_or_else(|| "The service could not be started.".into()));
        }
        slot.turn(Phase::Busy);
        Ok(Lease {
            slot,
            content,
            broken: false,
        })
    }

    async fn start(
        self: &Arc<Self>,
        plan: Plan,
        slot: &Slot,
    ) -> Result<(Client, Snapshot, Option<OwnedSemaphorePermit>), String> {
        let (seat, _turn) = if plan.local.is_some() {
            slot.show(Phase::Waiting, None);
            let seat = self.seat().await;
            (Some(seat), self.starting.acquire().await.ok())
        } else {
            (None, None)
        };
        slot.show(Phase::Starting, None);
        let download = plan.local.as_ref().is_some_and(Runner::may_download);
        let mut client = (plan.start)()?;
        let offers = super::manager::open(&mut client, &plan.label, download).await?;
        Ok((client, offers, seat))
    }

    /// A free place, or the one of the instance that has been idle longest, or wait.
    async fn seat(self: &Arc<Self>) -> OwnedSemaphorePermit {
        loop {
            let mut freed = std::pin::pin!(self.freed.notified());
            freed.as_mut().enable();
            if let Ok(seat) = self.seats.clone().try_acquire_owned() {
                return seat;
            }
            self.evict();
            tokio::select! {
                Ok(seat) = self.seats.clone().acquire_owned() => return seat,
                () = &mut freed => {}
                // An earlier caller may have got the place made above. Try again.
                () = tokio::time::sleep(RETRY) => {}
            }
        }
    }

    fn evict(&self) {
        let slots: Vec<_> = locked(&self.slots).values().cloned().collect();
        let oldest = slots
            .into_iter()
            .filter_map(|slot| Some((slot.room.clone().try_lock_owned().ok()?, slot)))
            .filter_map(|(content, slot)| {
                let running = content.running.as_ref()?;
                running.seat.as_ref()?;
                Some((running.used.elapsed(), content, slot))
            })
            .max_by_key(|(idle, ..)| *idle);
        if let Some((_, mut content, slot)) = oldest {
            self.drop_instance(&slot, &mut content);
        }
    }

    /// Give the instance back after a call.
    pub(super) fn release(self: &Arc<Self>, mut lease: Lease) {
        if (lease.broken || lease.slot.retired.load(SeqCst) || self.stopping())
            && lease.content.running.is_some()
        {
            self.drop_instance(&lease.slot, &mut lease.content);
        }
        if let Some(running) = &mut lease.content.running {
            lease.slot.turn(Phase::Idle);
            running.used = Moment::now();
        }
        drop(lease);
        self.freed.notify_waiters();
    }

    fn drop_instance(&self, slot: &Slot, content: &mut Content) {
        slot.hide();
        if let Some(running) = content.running.take() {
            self.dispose(running);
        }
    }

    /// Close in the background. The place stays taken until the process is gone.
    fn dispose(&self, running: Running) {
        let grace = if self.stopping() { QUIT } else { GRACE };
        let Running {
            client,
            seat,
            ticket,
            ..
        } = running;
        tokio::spawn(async move {
            let _ = client.close_within(grace).await;
            drop((seat, ticket));
        });
    }

    /// Close everything that matches: now if it is idle, otherwise after its current call.
    /// Later calls get a new instance.
    pub(super) fn retire(self: &Arc<Self>, matches: impl Fn(&Key) -> bool) {
        let gone: Vec<_> = locked(&self.slots)
            .extract_if(|key, _| matches(key))
            .collect();
        for (key, slot) in gone {
            slot.retired.store(true, SeqCst);
            if let Ok(mut content) = slot.room.clone().try_lock_owned() {
                self.drop_instance(&slot, &mut content);
            } else {
                locked(&self.ending).push((key, Arc::downgrade(&slot)));
            }
        }
    }

    /// Close what has been idle for too long or has ended by itself, and forget empty slots.
    pub(super) fn sweep(self: &Arc<Self>) {
        let mut slots = locked(&self.slots);
        slots.retain(|_, slot| {
            // Someone has it or waits for it, so it is not idle.
            let Ok(mut content) = slot.room.clone().try_lock_owned() else {
                return true;
            };
            if content
                .running
                .as_ref()
                .is_some_and(|running| running.used.elapsed() >= IDLE || running.client.ended())
            {
                self.drop_instance(slot, &mut content);
            }
            content.running.is_some() || *slot.wanted.borrow() > 0
        });
    }

    fn known(&self) -> Vec<(Key, Arc<Slot>)> {
        let mut all: Vec<_> = locked(&self.slots)
            .iter()
            .map(|(key, slot)| (key.clone(), slot.clone()))
            .collect();
        let mut ending = locked(&self.ending);
        ending.retain(|(_, slot)| slot.strong_count() > 0);
        all.extend(
            ending
                .iter()
                .filter_map(|(key, slot)| Some((key.clone(), slot.upgrade()?))),
        );
        all
    }

    pub(super) fn waiting(&self, key: &Key) -> bool {
        let slots = locked(&self.slots);
        let view = slots.get(key).and_then(|slot| *locked(&slot.view));
        view.is_some_and(|view| view.phase == Phase::Waiting)
    }

    /// What exists right now. Looking starts nothing and does not count as use.
    pub(super) fn instances(&self, project: Uuid) -> Vec<Instance> {
        let mut rows: Vec<_> = self
            .known()
            .into_iter()
            .filter(|(key, _)| key.project == project)
            .filter_map(|(key, slot)| {
                let view = (*locked(&slot.view))?;
                Some(Instance {
                    label: key.label,
                    area: key.area,
                    phase: view.phase,
                    idle: (view.phase == Phase::Idle).then(|| view.used.elapsed().as_secs()),
                    local: slot.local,
                    memory: view.group.and_then(crate::runtime::group_memory),
                })
            })
            .collect();
        rows.sort_by(|a, b| (&a.label, a.area as u8).cmp(&(&b.label, b.area as u8)));
        rows
    }

    /// The user's own decision. False if a call is running and `force` is not set: its
    /// result would be unknown, so the user has to confirm that first.
    pub(super) fn close(
        self: &Arc<Self>,
        project: Uuid,
        area: Area,
        label: &str,
        force: bool,
    ) -> bool {
        let this =
            |key: &Key| (key.project, key.area, key.label.as_str()) == (project, area, label);
        let slots: Vec<_> = self
            .known()
            .into_iter()
            .filter(|(key, _)| this(key))
            .map(|(_, slot)| slot)
            .collect();
        let busy = slots
            .iter()
            .any(|slot| locked(&slot.view).is_some_and(|view| view.phase == Phase::Busy));
        if busy && !force {
            return false;
        }
        self.retire(this);
        for slot in slots {
            slot.ended.send_replace(true);
        }
        true
    }

    #[cfg(test)]
    pub(super) fn age(&self, by: Duration) {
        for slot in locked(&self.slots).values() {
            if let Ok(mut content) = slot.room.try_lock()
                && let Some(running) = &mut content.running
            {
                running.used.1 -= by;
                if let Some(view) = &mut *locked(&slot.view) {
                    view.used.1 -= by;
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        locked(&self.slots)
            .values()
            .filter(|slot| {
                slot.room
                    .try_lock()
                    .map_or(true, |content| content.running.is_some())
            })
            .count()
    }
}

/// Decided before a business request is sent, so starting again is harmless.
async fn usable(running: &mut Running, label: &str) -> bool {
    let idle = running.used.elapsed();
    if idle >= IDLE || running.client.ended() {
        return false;
    }
    // A service without ping answers with an error, which proves the same.
    if idle > REST
        && running
            .client
            .request("ping", serde_json::json!({}), PING)
            .await
            .is_err()
    {
        return false;
    }
    if running.client.take_tools_changed() {
        match Snapshot::capture(&running.client, label, PING).await {
            Ok(offers) => running.offers = offers,
            Err(_) => return false,
        }
    }
    true
}
