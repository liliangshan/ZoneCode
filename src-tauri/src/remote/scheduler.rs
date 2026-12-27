//! Whose frame is next. The controller counts every frame of a login over 60 seconds, on whichever connection it came, and
//! ends the connection if there are too many. So all directories share one count here, and it outlives a connection. Each
//! kind of frame has a part of it that no other kind can use up. Whoever has to wait gets a turn by fixed rules.
use super::protocol::FrameBudgetSnapshot;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    convert::Infallible,
    future::pending,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    time::{Instant, sleep_until},
};
use uuid::Uuid;

/// What a frame is for, the most important first. The request decides that, never the viewer and never the outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    /// The answer to a stop or to an answered question, and the end of an opening.
    Control,
    /// Whatever opens a directory and keeps it registered.
    Registration,
    /// The answer to a change, also if the change was refused.
    Write,
    /// The answer to a look at a queue.
    Read,
    /// What an area is doing, and results.
    Sync,
}
impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Control,
        Self::Registration,
        Self::Write,
        Self::Read,
        Self::Sync,
    ];
}

/// Frames of each kind in one window.
const SHARES: [usize; 5] = [40, 60, 30, 30, 60];
/// All of them together. The controller allows 20 more, which make up for frames that were long on their way.
const TOTAL: usize = 220;
/// So many frames of `Sync` may go out at once. After that they are spread evenly, so news never waits for a whole window.
const BURST: usize = 10;
/// After so much news in a row one result gets its turn.
const STREAK: usize = 3;
/// Results that are on their way at the same time, for one directory and for all.
const EACH: usize = 2;
const ALL: usize = 8;
/// Results of one directory that were sent and never confirmed. Before any other they are sent again.
const OPEN: usize = 16;

/// Tests use shorter times.
#[derive(Clone, Copy)]
pub(super) struct Times {
    /// A little longer than that of the controller, because not every frame travels equally fast.
    pub window: Duration,
    /// A registration that ends this soon is renewed before anything else.
    pub pressing: Duration,
    /// So long the confirmation of a result may take. After that it is sent again, with pauses that double up to `longest`.
    pub answer: Duration,
    pub longest: Duration,
}
impl Default for Times {
    fn default() -> Self {
        Self {
            window: Duration::from_millis(60_500),
            pressing: Duration::from_secs(30),
            answer: Duration::from_secs(5),
            longest: Duration::from_secs(60),
        }
    }
}

/// What the controller has counted for this login.
#[derive(Clone, Copy)]
enum Count {
    /// It has not said it, or it said something impossible. Nothing may be sent then.
    Unknown,
    Known {
        limit: usize,
        /// Frames that this process knows nothing about, from before a restart. One of them leaves the window at `next`.
        /// Nobody knows when the others do, only that the last one does at `rest`.
        missing: usize,
        next: Instant,
        rest: Instant,
    },
}

/// The frames of one login in the last window.
struct FrameBudget {
    sent: VecDeque<(Instant, Kind)>,
    /// Turns that were given to somebody and not used yet.
    held: [usize; 5],
    count: Count,
}
impl FrameBudget {
    fn new() -> Self {
        Self {
            sent: VecDeque::new(),
            held: [0; 5],
            count: Count::Unknown,
        }
    }

    fn slide(&mut self, now: Instant, window: Duration) {
        while self.sent.front().is_some_and(|(at, _)| *at + window <= now) {
            self.sent.pop_front();
        }
    }

    /// Take over the controller's own count. It replaces an earlier one and is never added to it. The frames that this process
    /// has sent before asking are in it already, and no frame counts twice.
    fn restore(&mut self, snapshot: Option<FrameBudgetSnapshot>, asked: Instant, now: Instant) {
        let ms = Duration::from_millis;
        let frames = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
        self.count = snapshot.map_or(Count::Unknown, |seen| {
            let window = ms(seen.window_ms);
            let known = |at: Instant| at < asked && at + window > asked;
            let known = self.sent.iter().filter(|(at, _)| known(*at)).count();
            let rest = now + ms(seen.fully_released_in_ms);
            Count::Known {
                limit: frames(seen.limit).min(TOTAL),
                missing: frames(seen.used()).saturating_sub(known),
                // The next one that leaves may be one of those that are known here.
                next: if known == 0 {
                    now + ms(seen.next_available_in_ms)
                } else {
                    rest
                },
                rest,
            }
        });
    }

    /// Frames in the controller's window that are missing here.
    fn missing(&self, now: Instant) -> usize {
        match self.count {
            Count::Unknown => TOTAL,
            Count::Known { rest, .. } if now >= rest => 0,
            Count::Known { missing, next, .. } => missing.saturating_sub(usize::from(now >= next)),
        }
    }

    /// Used and promised frames of each kind.
    fn taken(&self) -> [usize; 5] {
        let mut taken = self.held;
        for (_, kind) in &self.sent {
            taken[*kind as usize] += 1;
        }
        taken
    }

    /// Frames of a kind that may be sent now. If the controller has counted others as well, there are fewer for everybody,
    /// and the more important kinds keep their part of what is left.
    fn free(&self, kind: Kind, now: Instant) -> usize {
        let Count::Known { limit, .. } = self.count else {
            return 0;
        };
        let room = limit.saturating_sub(self.missing(now));
        let taken = self.taken();
        let own = kind as usize;
        let ahead: usize = (0..own)
            .map(|k| (SHARES[k] * room / TOTAL).saturating_sub(taken[k]))
            .sum();
        let left = room.saturating_sub(taken.iter().sum::<usize>() + ahead);
        left.min(SHARES[own].saturating_sub(taken[own]))
    }

    /// When a frame leaves the window next, on either side.
    fn next(&self, now: Instant, window: Duration) -> Option<Instant> {
        let own = self.sent.front().map(|(at, _)| *at + window);
        let peer = match self.count {
            Count::Unknown => [None; 2],
            Count::Known { next, rest, .. } => [Some(next), Some(rest)],
        };
        let times = peer.into_iter().chain([own]).flatten();
        times.filter(|at| *at > now).min()
    }
}

/// Results that were sent and are not confirmed yet. The record on the disk decides what is still missing; this only knows
/// when it may be sent. It outlives a connection, so a new one does not begin with everything at once.
#[derive(Default)]
struct ReportWindow(HashMap<Uuid, Try>);
struct Try {
    project: Uuid,
    count: u32,
    /// Until then it takes a place, because the confirmation may still come.
    air: Instant,
    again: Instant,
}
impl ReportWindow {
    fn in_air(&self, now: Instant, project: Option<Uuid>) -> usize {
        let mine = |t: &&Try| t.air > now && project.is_none_or(|id| id == t.project);
        self.0.values().filter(mine).count()
    }

    /// When this result may be sent.
    fn due(&self, project: Uuid, run: Uuid, now: Instant) -> Instant {
        if let Some(tried) = self.0.get(&run) {
            return tried.again;
        }
        let open = self.0.values().filter(|t| t.project == project);
        let again: Vec<_> = open.map(|t| t.again).collect();
        match again.iter().min() {
            Some(first) if again.len() >= OPEN => (*first).max(now + Duration::from_millis(1)),
            _ => now,
        }
    }

    fn sent(&mut self, project: Uuid, run: Uuid, now: Instant, times: &Times) {
        let count = self.0.get(&run).map_or(0, |t| t.count);
        let pause = times.answer.saturating_mul(1 << count.min(16));
        let tried = Try {
            project,
            count: count + 1,
            air: now + times.answer,
            again: now + pause.min(times.longest).mul_f64(1.0 + chance() / 4.0),
        };
        self.0.insert(run, tried);
    }
}

/// A number between 0 and 1.
pub(super) fn chance() -> f64 {
    let bytes = Uuid::new_v4().into_bytes();
    f64::from(u16::from_le_bytes([bytes[0], bytes[1]])) / f64::from(u16::MAX)
}

/// What somebody wants to say.
#[derive(Clone, Copy, Debug)]
pub(super) enum Ask {
    Control,
    /// Register an area, before this moment.
    Registration(Instant),
    /// Open a directory: one frame for that and one for each of its areas.
    Opening(Uuid),
    Write,
    /// Viewers take turns.
    Read(u64),
    /// Directories take turns.
    News(Uuid),
    Result(Uuid),
}
impl Ask {
    /// Viewers are told apart by this number, not by their name.
    pub fn read(viewer: &str) -> Self {
        Self::Read(key(&viewer))
    }

    pub fn kind(self) -> Kind {
        match self {
            Self::Control => Kind::Control,
            Self::Registration(_) | Self::Opening(_) => Kind::Registration,
            Self::Write => Kind::Write,
            Self::Read(_) => Kind::Read,
            Self::News(_) | Self::Result(_) => Kind::Sync,
        }
    }

    fn size(self) -> usize {
        if matches!(self, Self::Opening(_)) {
            3
        } else {
            1
        }
    }

    /// Those who take turns.
    fn whom(self) -> u64 {
        match self {
            Self::Read(viewer) => viewer,
            Self::News(id) | Self::Result(id) => key(&(id, matches!(self, Self::Result(_)))),
            _ => 0,
        }
    }
}

fn key(of: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish()
}

struct Waiter {
    ask: Ask,
    number: u64,
    grant: oneshot::Sender<Turn>,
}

struct State {
    times: Times,
    login: String,
    /// Another one for every connection. A turn of an earlier one is worth nothing any more.
    round: u64,
    budget: FrameBudget,
    window: ReportWindow,
    /// Results that have got their turn and are not written yet.
    results: Vec<Uuid>,
    /// The directories that are open or being opened. Each area of them has to be registered again in time.
    open: HashSet<Uuid>,
    batch: bool,
    waiting: Vec<Waiter>,
    number: u64,
    served: HashMap<u64, u64>,
    /// The last frame of `Sync`, and how much news has gone out since the last result.
    last: Option<Instant>,
    streak: usize,
}
impl State {
    /// So many frames have to be free for this. Every open area can still be renewed at once afterwards, whatever happens.
    /// So nothing is opened that could not be kept.
    fn needs(&self, ask: Ask, now: Instant) -> usize {
        // Reserve space for renewals, not one permanent slot per area when a
        // connection can combine them. Initial complete statuses still cost one each.
        let areas = if self.batch {
            self.open.len().div_ceil(25) * 2
        } else {
            self.open.len() * 2
        };
        match ask {
            Ask::Opening(_) => ask.size() + areas + 2,
            Ask::Registration(by) if by > now + self.times.pressing => 1 + areas,
            _ => 1,
        }
    }

    /// Whether this may be said now. If several may, `rank` tells who is first.
    fn allows(&self, ask: Ask, now: Instant) -> bool {
        let spread = || {
            let few = self.budget.taken()[Kind::Sync as usize] < BURST;
            few || self.gap().is_none_or(|end| end <= now)
        };
        self.budget.free(ask.kind(), now) >= self.needs(ask, now)
            && match ask {
                // An opening needs more room than a renewal. If all of them came as early as they can, it would never get it.
                Ask::Registration(by) => {
                    let opening = |w: &Waiter| matches!(w.ask, Ask::Opening(_));
                    by <= now + self.times.pressing || !self.waiting.iter().any(opening)
                }
                Ask::News(_) => spread(),
                Ask::Result(id) => spread() && self.has_place(id, now),
                _ => true,
            }
    }

    /// When the next frame of `Sync` may follow the last one, if many went out before.
    fn gap(&self) -> Option<Instant> {
        let later = SHARES[Kind::Sync as usize] - BURST;
        self.last
            .map(|last| last + self.times.window / later as u32)
    }

    fn has_place(&self, project: Uuid, now: Instant) -> bool {
        let mine = self.results.iter().filter(|id| **id == project).count();
        self.window.in_air(now, Some(project)) + mine < EACH
            && self.window.in_air(now, None) + self.results.len() < ALL
    }

    /// A result has left, or it will not be sent.
    fn landed(&mut self, project: Uuid) {
        if let Some(index) = self.results.iter().position(|id| *id == project) {
            self.results.swap_remove(index);
        }
    }

    /// Who comes first among those that are allowed to. A registration goes by its end, and an opening comes after all.
    fn rank(&self, waiter: &Waiter) -> impl Ord + use<> {
        let stage = match waiter.ask {
            Ask::Opening(_) => 1,
            Ask::News(_) => usize::from(self.streak >= STREAK) * 2,
            Ask::Result(_) => 1,
            _ => 0,
        };
        let by = match waiter.ask {
            Ask::Registration(by) => Some(by),
            _ => None,
        };
        let whom = waiter.ask.whom();
        let served = self.served.get(&whom).copied().unwrap_or(0);
        (stage, by, served, waiter.number)
    }

    fn give(&mut self, plan: &Arc<Scheduler>, ask: Ask, now: Instant) -> Turn {
        self.budget.held[ask.kind() as usize] += ask.size();
        if self.served.len() > 1024 {
            self.served.clear();
        }
        self.number += 1;
        self.served.insert(ask.whom(), self.number);
        match ask {
            Ask::Opening(id) => drop(self.open.insert(id)),
            Ask::News(_) => (self.last, self.streak) = (Some(now), self.streak + 1),
            Ask::Result(id) => {
                self.results.push(id);
                (self.last, self.streak) = (Some(now), 0);
            }
            _ => {}
        }
        Turn {
            plan: plan.clone(),
            round: self.round,
            kind: ask.kind(),
            size: ask.size(),
            result: match ask {
                Ask::Result(id) => Some((id, None)),
                _ => None,
            },
        }
    }

    /// Give out every turn that is possible now. The caller passes them on once nothing is locked any more.
    fn pump(&mut self, plan: &Arc<Scheduler>, now: Instant) -> Vec<(oneshot::Sender<Turn>, Turn)> {
        self.budget.slide(now, self.times.window);
        self.waiting.retain(|waiter| !waiter.grant.is_closed());
        let mut given = Vec::new();
        for kind in Kind::ALL {
            loop {
                let waiting = self.waiting.iter().enumerate();
                let next = waiting
                    .filter(|(_, w)| w.ask.kind() == kind && self.allows(w.ask, now))
                    .min_by_key(|(_, w)| self.rank(w));
                let Some((index, _)) = next else {
                    break;
                };
                let Waiter { ask, grant, .. } = self.waiting.swap_remove(index);
                given.push((grant, self.give(plan, ask, now)));
            }
        }
        given
    }

    /// When somebody who waits may be allowed to go on, if nothing else happens before.
    fn next(&self, now: Instant) -> Option<Instant> {
        let asks = self.waiting.iter().filter_map(|waiter| match waiter.ask {
            Ask::Registration(by) => by.checked_sub(self.times.pressing),
            Ask::News(_) => self.gap(),
            Ask::Result(_) => {
                let places = self.window.0.values().map(|t| t.air);
                places.chain(self.gap()).filter(|at| *at > now).min()
            }
            _ => None,
        });
        let any = !self.waiting.is_empty();
        let window = any.then(|| self.budget.next(now, self.times.window));
        let times = asks.chain(window.flatten());
        times.filter(|at| *at > now).min()
    }

    /// When the controller should be asked for its count: at once if it is not known, and otherwise when the next frame has
    /// left it, if somebody only waits because of frames that are not known here.
    fn doubt(&self, now: Instant) -> Option<Instant> {
        let Count::Known { next, .. } = self.budget.count else {
            return Some(now);
        };
        let taken = self.budget.taken();
        let held_up = |w: &Waiter| {
            let (kind, needs) = (w.ask.kind(), self.needs(w.ask, now));
            let share = SHARES[kind as usize].saturating_sub(taken[kind as usize]);
            self.budget.free(kind, now) < needs && needs <= share
        };
        let missing = self.budget.missing(now) > 0;
        (missing && self.waiting.iter().any(held_up)).then(|| next.max(now))
    }

    fn is_ready(&self, now: Instant) -> bool {
        [Kind::Control, Kind::Registration]
            .iter()
            .all(|kind| self.budget.free(*kind, now) > 0)
    }
}

/// The one place that decides about turns. It stays when a connection ends, because the controller goes on counting.
pub(super) struct Scheduler {
    state: Mutex<State>,
    /// Somebody waits, a turn was used or given back, or the count is another one.
    stirred: watch::Sender<()>,
}
impl Default for Scheduler {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                times: Times::default(),
                login: String::new(),
                round: 0,
                budget: FrameBudget::new(),
                window: ReportWindow::default(),
                results: Vec::new(),
                open: HashSet::new(),
                batch: false,
                waiting: Vec::new(),
                number: 0,
                served: HashMap::new(),
                last: None,
                streak: 0,
            }),
            stirred: watch::Sender::new(()),
        }
    }
}
impl Scheduler {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stir(&self) {
        self.stirred.send_replace(());
    }

    /// A connection begins, with the count of the controller from its greeting. The frames that the same login has sent
    /// before still count, and an unconfirmed result keeps its pause. Another login starts anew.
    pub fn resume(&self, login: &str, count: Option<FrameBudgetSnapshot>, times: Times) {
        let now = Instant::now();
        let mut state = self.lock();
        if state.login != login {
            state.login = login.into();
            (state.budget, state.window) = (FrameBudget::new(), ReportWindow::default());
        }
        state.times = times;
        state.round += 1;
        state.budget.held = [0; 5];
        state.budget.slide(now, times.window);
        state.budget.restore(count, now, now);
        for tried in state.window.0.values_mut() {
            tried.air = now;
        }
        let forgotten = times.longest * 10;
        state.window.0.retain(|_, t| t.again + forgotten > now);
        state.results.clear();
        state.open.clear();
        state.batch = false;
        state.waiting.clear();
        drop(state);
        self.stir();
    }

    /// The controller was asked for its count at `asked`. Frames since then may be missing in it.
    pub fn correct(&self, count: FrameBudgetSnapshot, asked: Instant) {
        self.lock()
            .budget
            .restore(Some(count), asked, Instant::now());
        self.stir();
    }

    pub fn batch_sync(&self) {
        self.lock().batch = true;
    }

    /// Wait for a turn. It is safe to stop waiting at any time.
    pub async fn turn(&self, ask: Ask) -> Turn {
        let (grant, turn) = oneshot::channel();
        {
            let mut state = self.lock();
            state.number += 1;
            let number = state.number;
            state.waiting.push(Waiter { ask, number, grant });
        }
        self.stir();
        match turn.await {
            Ok(turn) => turn,
            Err(_) => pending().await, // The connection is over, and so is whoever asked.
        }
    }

    /// A turn right now, if there is one and nobody waits for the same kind.
    pub fn now(self: &Arc<Self>, ask: Ask) -> Option<Turn> {
        let now = Instant::now();
        let mut state = self.lock();
        let window = state.times.window;
        state.budget.slide(now, window);
        let first = !state
            .waiting
            .iter()
            .any(|w| w.ask.kind() == ask.kind() && !w.grant.is_closed());
        (first && state.allows(ask, now)).then(|| state.give(self, ask, now))
    }

    /// Give out turns for as long as the connection lasts.
    pub async fn run(self: &Arc<Self>) -> Infallible {
        let mut stirred = self.stirred.subscribe();
        loop {
            stirred.borrow_and_update();
            let (given, next) = {
                let now = Instant::now();
                let mut state = self.lock();
                (state.pump(self, now), state.next(now))
            };
            for (grant, turn) in given {
                let _ = grant.send(turn); // Whoever does not want it any more gives it back.
            }
            tokio::select! {
                _ = stirred.changed() => {}
                () = sleep_until(next.unwrap_or_else(Instant::now)), if next.is_some() => {}
            }
        }
    }

    /// Resolves when `at` finds a moment that has come. What it depends on is looked at again whenever something happens or a
    /// frame leaves the window.
    async fn until(&self, at: impl Fn(&State, Instant) -> Option<Instant>) {
        let mut stirred = self.stirred.subscribe();
        loop {
            stirred.borrow_and_update();
            let now = Instant::now();
            let next = {
                let mut state = self.lock();
                let window = state.times.window;
                state.budget.slide(now, window);
                let found = at(&state, now);
                if found.is_some_and(|found| found <= now) {
                    return;
                }
                let next = state.budget.next(now, window);
                found.into_iter().chain(next).min()
            };
            tokio::select! {
                _ = stirred.changed() => {}
                () = sleep_until(next.unwrap_or(now)), if next.is_some() => {}
            }
        }
    }

    /// Whether the controller lets this login say anything now.
    pub fn is_ready(&self) -> bool {
        self.lock().is_ready(Instant::now())
    }

    pub async fn ready(&self) {
        self.until(|state, now| state.is_ready(now).then_some(now))
            .await;
    }

    /// Resolves when only the controller can say how much may be sent.
    pub async fn doubtful(&self) {
        self.until(State::doubt).await;
    }

    /// When a result of this directory may be sent. A new one has to wait if too many others were never confirmed.
    pub fn due(&self, project: Uuid, run: Uuid) -> Instant {
        self.lock().window.due(project, run, Instant::now())
    }

    /// The controller has stored this result.
    pub fn settled(&self, run: Uuid) {
        self.lock().window.0.remove(&run);
        self.stir();
    }

    /// This directory is not open any more, and its areas need no registration.
    pub fn leave(&self, project: Uuid) {
        self.lock().open.remove(&project);
        self.stir();
    }

    /// Its results start anew if it is ever opened again.
    pub fn forget(&self, project: Uuid) {
        self.lock().window.0.retain(|_, t| t.project != project);
    }
}

/// The right to write one frame. It counts from the moment when it is used, even if the network then fails. Unused, it goes
/// back to the others.
pub(super) struct Turn {
    plan: Arc<Scheduler>,
    round: u64,
    kind: Kind,
    /// Frames that it stands for.
    size: usize,
    /// The directory of a result, and which one it is.
    result: Option<(Uuid, Option<Uuid>)>,
}
impl Turn {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Take one frame off an opening.
    pub fn part(&mut self) -> Self {
        self.size -= 1;
        Self {
            plan: self.plan.clone(),
            size: 1,
            ..*self
        }
    }

    /// Which result will be sent.
    pub fn about(mut self, run: Uuid) -> Self {
        if let Some((_, about)) = &mut self.result {
            *about = Some(run);
        }
        self
    }

    /// Right before the frame is written.
    pub fn spend(mut self) {
        let now = Instant::now();
        let mut state = self.plan.lock();
        if state.round == self.round {
            state.budget.held[self.kind as usize] -= 1;
            state.budget.sent.push_back((now, self.kind));
            if let Some((project, run)) = self.result {
                state.landed(project);
                if let Some(run) = run {
                    let times = state.times;
                    state.window.sent(project, run, now, &times);
                }
            }
        }
        drop(state);
        (self.size, self.result) = (self.size - 1, None);
    }
}
impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = self.plan.lock();
        if state.round == self.round {
            state.budget.held[self.kind as usize] -= self.size;
            if let Some((project, _)) = self.result {
                state.landed(project);
            }
        }
        drop(state);
        self.plan.stir();
    }
}

#[cfg(test)]
mod tests;
