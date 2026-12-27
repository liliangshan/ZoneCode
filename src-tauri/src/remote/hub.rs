//! The one connection of this application to its controller. A single loop owns it from the first attempt to the last
//! goodbye. There is never a second attempt or a second timer, and nothing that an earlier connection still had to say can
//! arrive: it ends together with its socket. Windows only look at [`Remote`] and leave a wish. What happens in the open
//! directories is left to `projects`.
mod projects;
use super::{
    Action, App, Epoch, Issue, Office, Snapshot,
    link::{Identity, Link},
    protocol::{FrameBudgetSnapshot, HostFrame},
    registration::credentials,
    scheduler::{Scheduler, Times, chance},
    transport::{Incoming, Limits, Loss, Socket, connect_once},
};
use crate::storage::Store;
use futures_util::FutureExt;
pub use projects::Presence;
use projects::{Board, Line, Tasks, keep_open};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    convert::Infallible,
    pin::pin,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::{
    sync::{Mutex, Notify, watch},
    time::{Instant, sleep, sleep_until, timeout},
};
use uuid::Uuid;

/// What the window shows about this connection. The controller's lists never change it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Remote {
    /// Nobody is signed in, or this computer was never registered.
    #[default]
    Disconnected,
    Connecting,
    Online,
    /// Lost, or not reached yet. The next attempt comes by itself.
    Recovering,
    /// The user ended it, and only the user starts it again.
    Paused,
    /// Another running ZoneCode answered for this application.
    InUse,
    /// The proof of this application is gone. Signing in again replaces it.
    Unproven,
    /// The controller does not know this protocol yet.
    Unsupported,
    /// The controller needs a newer ZoneCode.
    Outdated,
    /// The controller refused for another reason.
    Refused,
    /// This start may not use the account at all.
    Unavailable,
}
impl Remote {
    fn trying(self) -> bool {
        matches!(self, Self::Connecting | Self::Online | Self::Recovering)
    }
}

/// Waiting times. Tests use shorter ones.
#[derive(Clone, Copy)]
struct Pace {
    limits: Limits,
    /// How often the loop checks the login and whether the computer slept.
    look: Duration,
    /// How long a connection in doubt may take to answer.
    doubt: Duration,
    /// The first and the longest wait between two attempts.
    soon: Duration,
    late: Duration,
    /// A returning network never brings two attempts closer together than this. It may come and go many times, and the
    /// controller counts the attempts of all devices of an account together.
    apart: Duration,
    /// The controller counts attempts and frames for one minute.
    cool: Duration,
    /// Nothing changes by trying again, except a new version of the controller.
    seldom: Duration,
    /// A connection that lasted this long worked. The next loss starts with the shortest wait again.
    steady: Duration,
    goodbye: Duration,
    /// The controller asks its database before it opens a directory.
    attach: Duration,
    /// How long the answer to a status may take before the next one is sent anyway.
    answer: Duration,
    /// How often an open area is looked at. It only reads memory.
    glance: Duration,
    /// The controller keeps the registration of an area for `lapse`. It is renewed after `renew` if there is enough room, and
    /// at the latest when `Times::pressing` is left. So one or two answers may get lost.
    renew: Duration,
    lapse: Duration,
    /// Between two questions for the controller's own count of frames.
    ask: Duration,
    times: Times,
}
impl Default for Pace {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            look: Duration::from_secs(5),
            doubt: Duration::from_secs(5),
            soon: Duration::from_secs(1),
            late: Duration::from_secs(30),
            apart: Duration::from_secs(5),
            cool: Duration::from_secs(60),
            seldom: Duration::from_secs(30 * 60),
            steady: Duration::from_secs(30),
            goodbye: Duration::from_secs(1),
            attach: Duration::from_secs(30),
            answer: Duration::from_secs(10),
            glance: Duration::from_secs(1),
            renew: Duration::from_secs(30),
            lapse: Duration::from_secs(90),
            ask: Duration::from_secs(6),
            times: Times::default(),
        }
    }
}
impl Pace {
    /// 1, 2, 4, 8, 16 and then always 30 seconds, each up to a quarter shorter or longer. Computers that lost the same
    /// controller together do not come back together. `chance` lies between 0 and 1.
    fn wait(&self, failures: u32, chance: f64) -> Duration {
        let doubled = self.soon.saturating_mul(1 << failures.min(16));
        doubled.min(self.late).mul_f64(0.75 + chance / 2.0)
    }
}

/// What the loop shares with the rest of the application. Each signal is kept until the loop looks, and several of one kind
/// count once.
pub(super) struct RemoteHub {
    seen: watch::Sender<Remote>,
    /// The account, the computer, a grant or the user's choice may be another one.
    changed: watch::Sender<()>,
    /// The network may be back.
    network: Notify,
    /// The user wants another attempt now.
    again: Notify,
    closing: watch::Sender<bool>,
    /// Held by the loop for as long as it runs.
    alive: Mutex<()>,
    /// Held while the loop reads the lists of the account for itself.
    surveying: Mutex<()>,
    board: Board,
    /// It stays when a connection ends, because the controller goes on counting.
    plan: Arc<Scheduler>,
    pace: Pace,
    #[cfg(test)]
    skew: std::sync::atomic::AtomicU64,
}
impl RemoteHub {
    pub fn new(disabled: bool) -> Self {
        let remote = if disabled {
            Remote::Unavailable
        } else {
            Remote::default()
        };
        Self {
            seen: watch::Sender::new(remote),
            changed: watch::Sender::new(()),
            network: Notify::new(),
            again: Notify::new(),
            closing: watch::Sender::new(false),
            alive: Mutex::new(()),
            surveying: Mutex::new(()),
            board: Board::default(),
            plan: Arc::default(),
            pace: Pace::default(),
            #[cfg(test)]
            skew: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub fn now(&self) -> Remote {
        *self.seen.borrow()
    }

    /// The loop reads the lists of the account right now, and the windows will hear what it finds.
    pub fn surveying(&self) -> bool {
        self.surveying.try_lock().is_err()
    }

    /// Something about the account changed. The loop finds out itself whether it matters.
    pub fn changed(&self) {
        self.changed.send_replace(());
    }

    fn show(&self, remote: Remote) {
        self.seen
            .send_if_modified(|seen| std::mem::replace(seen, remote) != remote);
    }

    /// Something else changed that a window shows. Several changes before it looks are one.
    pub fn news(&self) {
        self.seen.send_modify(|_| {});
    }

    pub fn presence(&self) -> HashMap<Uuid, Presence> {
        self.board.presence()
    }

    fn calendar(&self) -> SystemTime {
        #[cfg(test)]
        {
            let skew = self.skew.load(std::sync::atomic::Ordering::Relaxed);
            SystemTime::now() + Duration::from_millis(skew)
        }
        #[cfg(not(test))]
        SystemTime::now()
    }

    /// A busy executor can poll a timer several seconds late without the computer
    /// having slept. Count only calendar time not accounted for by the timer.
    async fn slept(&self) {
        let look = self.pace.look;
        loop {
            let start = Instant::now();
            let before = self.calendar();
            sleep(look).await;
            let wall = self.calendar().duration_since(before).unwrap_or_default();
            // Keep the original three periods of slack beyond a normal tick. A forward
            // clock correction still costs one probe; a backward correction costs none.
            if wall.saturating_sub(start.elapsed()) > look * 3 {
                return;
            }
        }
    }

    /// Resolves when an open connection is in doubt, or a new one may succeed sooner than planned.
    async fn stirred(&self) {
        tokio::select! {
            () = self.network.notified() => {}
            () = self.slept() => {}
        }
    }
}

/// What this application should do about its connection now.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wish {
    /// Nothing, and this is what the window shows.
    Rest(Remote),
    /// Nothing any more. This login has run out.
    End(String),
    /// Get a proof of this application first. It names the login, so another one is another wish.
    Prove(String),
    Connect(Identity),
}

/// How the loop goes on.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// The wish has changed, or something was done about it. Look again.
    Look,
    /// Something temporary. Each further failure waits longer.
    Retry,
    /// Too many attempts or frames. Waiting is the only cure, so a returning network changes nothing.
    Cool,
    /// Trying again proves nothing new. Only the user, another account or, if there is one, the time limit ends this.
    Rest(Remote, Option<Duration>),
    /// The controller does not accept the login any more.
    Expired,
    /// The controller does not accept the computer any more. Its list tells whether the record still exists.
    Unknown,
    /// The controller does not accept the application any more.
    Unproven,
}

impl Office {
    /// Keep the connection for as long as the application runs. Only the first call does so; a second one returns at once.
    /// Without a login nothing is sent.
    pub async fn run_hub(app: Arc<dyn App>) {
        let office = app.office();
        if office.disabled {
            return;
        }
        let Ok(_alive) = office.hub.alive.try_lock() else {
            return;
        };
        office.keep_connected(&app).await;
        office.hub.show(Remote::Disconnected);
    }

    /// End the connection with the application. A request that is still unanswered does not hold up the end.
    pub async fn close_hub(&self) {
        self.hub.closing.send_replace(true);
        let _ = timeout(self.hub.pace.goodbye * 2, self.hub.alive.lock()).await;
    }

    /// Follow the connection. The current state is there at once, and none of the later ones is lost for good.
    fn watch(&self) -> watch::Receiver<Remote> {
        self.hub.seen.subscribe()
    }

    /// Give a window the whole view now and after every change, until `show` tells that nobody looks any more. This neither
    /// opens a connection nor asks the controller for anything.
    pub async fn follow(&self, store: &Store, show: impl Fn(Snapshot) -> bool) {
        // Following starts before the first look, so no change is lost in between.
        let mut seen = self.watch();
        let mut results = store.report_changes();
        let mut changed = self.hub.changed.subscribe();
        loop {
            self.outbox.read(store);
            if !show(self.snapshot().await) {
                return;
            }
            // Many results that arrive together are one piece of news.
            sleep(self.hub.pace.glance / 10).await;
            tokio::select! {
                _ = seen.changed() => {}
                _ = results.changed() => {}
                _ = changed.changed() => {}
            }
        }
    }

    /// A directory was opened, closed or removed on this computer, or that was called off. The connection looks at once
    /// what it may still offer.
    pub fn recheck(&self) {
        self.hub.changed();
    }

    /// The network may be back. This neither overrides a pause nor opens a second connection.
    pub(super) fn wake(&self) {
        self.hub.network.notify_one();
    }

    /// Save the user's choice first, so that no restart can undo it, and then follow it.
    pub(super) async fn hold(&self, store: &Store, revision: Uuid, pause: bool) -> Snapshot {
        let state = self.session.write().await;
        if self.disabled {
            return self.view(&state, Some(Issue::Disabled));
        }
        let owner = state.connection_key();
        let Some(owner) = owner.filter(|_| state.revision == revision) else {
            return self.view(&state, Some(state.outdated()));
        };
        drop(state);
        if store.pause_office(&owner, pause).is_err() {
            let state = self.session.write().await;
            return self.view(&state, Some(Issue::Storage));
        }
        if pause {
            self.hub.changed();
        } else {
            self.hub.again.notify_one();
        }
        // The reply is the user's evidence, so it waits until the loop has followed the choice.
        let mut seen = self.watch();
        let followed = seen.wait_for(|remote| remote.trying() != pause);
        let _ = timeout(self.hub.pace.goodbye * 2, followed).await;
        self.snapshot().await
    }

    async fn wish(&self, store: &Store) -> Wish {
        let state = self.session.read().await;
        let owner = state.connection_key();
        let identity = Identity::read(&state);
        let login = state.user.as_ref().map(|u| (u.login(), u.expired()));
        drop(state);
        let login = match login {
            Some((login, true)) => return Wish::End(login),
            Some((login, false)) => login,
            None => return Wish::Rest(Remote::Disconnected),
        };
        let Some(owner) = owner else {
            return Wish::Rest(Remote::Disconnected);
        };
        // If the choice cannot be read, it may have been a pause.
        if store.office_paused(&owner).unwrap_or(true) {
            return Wish::Rest(Remote::Paused);
        }
        match identity {
            Ok(identity) => Wish::Connect(identity),
            Err(Issue::Enroll) => Wish::Prove(login),
            Err(_) => Wish::Rest(Remote::Disconnected),
        }
    }

    /// The loop itself: look what is wanted, do it, and wait for whatever may change the answer.
    async fn keep_connected(&self, app: &Arc<dyn App>) {
        let (hub, store) = (&self.hub, app.store());
        let mut previous = None;
        let mut failures = 0;
        while !*hub.closing.borrow() {
            let mut wish = self.wish(store).await;
            let next = match &wish {
                Wish::Rest(remote) => Next::Rest(*remote, None),
                Wish::End(_) => Next::Expired,
                Wish::Prove(_) => {
                    hub.show(Remote::Connecting);
                    self.prove().await
                }
                Wish::Connect(_) => {
                    let first = failures == 0 && previous.is_none();
                    hub.show(if first {
                        Remote::Connecting
                    } else {
                        Remote::Recovering
                    });
                    self.attempt(app, &wish, &mut previous, &mut failures).await
                }
            };
            let limit = match next {
                Next::Look => continue,
                Next::Expired => {
                    self.end_login(&wish).await;
                    continue;
                }
                Next::Unknown => {
                    let revision = self.session.read().await.revision;
                    self.decide(store, revision, Action::Refresh {}).await;
                    if self.wish(store).await != wish {
                        continue; // The record is gone, or the account is another one now.
                    }
                    hub.show(Remote::Refused);
                    Some(hub.pace.seldom)
                }
                Next::Rest(remote, limit) => {
                    // Whatever comes later is a new connection. It continues nothing.
                    (previous, failures) = (None, 0);
                    hub.show(remote);
                    limit
                }
                Next::Cool => {
                    hub.show(Remote::Recovering);
                    Some(hub.pace.cool.mul_f64(1.0 + chance() / 4.0))
                }
                Next::Retry | Next::Unproven => {
                    if next == Next::Unproven {
                        self.forget_host(&wish).await;
                        wish = self.wish(store).await; // The new proof takes its turn as well.
                    }
                    hub.show(Remote::Recovering);
                    failures += 1;
                    Some(hub.pace.wait(failures - 1, chance()))
                }
            };
            let network = matches!(next, Next::Retry | Next::Unproven);
            let apart = Instant::now() + hub.pace.apart;
            let returned = async {
                hub.stirred().await;
                sleep_until(apart).await;
            };
            tokio::select! {
                () = self.unwanted(store, &wish) => {}
                () = hub.again.notified() => {}
                () = returned, if network => {}
                () = sleep(limit.unwrap_or_default()), if limit.is_some() => {}
            }
        }
    }

    /// Resolves once the application ends or `wish` is not what this application should do any more.
    async fn unwanted(&self, store: &Store, wish: &Wish) {
        let mut closing = self.hub.closing.subscribe();
        // Following starts before the first look, so no change is lost in between.
        let mut changed = self.hub.changed.subscribe();
        while self.wish(store).await == *wish {
            tokio::select! {
                _ = closing.wait_for(|end| *end) => return,
                _ = changed.changed() => {}
                () = sleep(self.hub.pace.look) => {} // A login also ends by itself.
            }
        }
    }

    /// One connection, from the first step to the last.
    async fn attempt(
        &self,
        app: &Arc<dyn App>,
        wish: &Wish,
        previous: &mut Option<Arc<Link>>,
        failures: &mut u32,
    ) -> Next {
        // All signals so far asked for this attempt. Later ones are about the connection that it opens.
        for signal in [&self.hub.network, &self.hub.again] {
            let _ = signal.notified().now_or_never();
        }
        let open = tokio::select! {
            open = self.open(previous.as_deref()) => open,
            () = self.unwanted(app.store(), wish) => return Next::Look,
        };
        let (link, mut socket) = match open {
            Ok(open) => open,
            Err(next) => return next,
        };
        let since = Instant::now();
        let count = link.greeting().budget;
        self.hub
            .plan
            .resume(link.login(), count, self.hub.pace.times);
        if link.greeting().batch_sync {
            self.hub.plan.batch_sync();
        }
        let mut tasks = Tasks::new();
        let loss = self.serve(app, wish, &link, &mut socket, &mut tasks).await;
        // Whatever was allowed through this connection ends now. The directories only have to tidy up after their viewers.
        link.end();
        self.hub.board.clear();
        self.hub.news();
        let tidied = async { while tasks.join_next().await.is_some() {} };
        let _ = timeout(self.hub.pace.goodbye, tidied).await;
        let Some(loss) = loss else {
            socket.close(self.hub.pace.goodbye).await;
            return Next::Look;
        };
        // Its latest token shows the controller that the next attempt comes from the same process.
        *previous = Some(link);
        if since.elapsed() >= self.hub.pace.steady {
            *failures = 0;
        }
        self.judge(&loss)
    }

    /// Dial, greet and check, without any lasting effect here before the greeting was accepted.
    async fn open(
        &self,
        previous: Option<&Link>,
    ) -> std::result::Result<(Arc<Link>, Socket), Next> {
        let here = |issue| match issue {
            Issue::Unsupported => Next::Rest(Remote::Unsupported, Some(self.hub.pace.seldom)),
            Issue::Invalid => Next::Rest(Remote::Refused, Some(self.hub.pace.seldom)),
            // The account changed meanwhile. The wait that follows notices it at once.
            _ => Next::Retry,
        };
        let limits = self.hub.pace.limits;
        let mut dial = self.dial(previous).await.map_err(here)?;
        let endpoint = self.service.endpoint(dial.route).ok_or(Next::Retry)?;
        let headers = std::mem::take(&mut dial.headers);
        let mut socket = connect_once(&endpoint, headers, limits)
            .await
            .map_err(|loss| self.judge(&loss))?;
        let greeting = match timeout(limits.greeting, socket.next()).await {
            Ok(Incoming::Frame(raw)) => raw,
            Ok(Incoming::Lost(loss)) => return Err(self.judge(&loss)),
            _ => return Err(Next::Retry),
        };
        if let Ok(HostFrame::Refused(refused)) = HostFrame::decode(greeting.as_bytes()) {
            return Err(self.judge(&Loss::code(refused.code)));
        }
        let link = self
            .greeted(&dial, greeting.as_bytes())
            .await
            .map_err(here)?;
        Ok((link, socket))
    }

    /// Hold an open connection and the directories on it. It is of use, and shown so, as soon as the controller takes frames
    /// from this login. Returns why it was lost, or `None` if it is no longer wanted.
    async fn serve(
        &self,
        app: &Arc<dyn App>,
        wish: &Wish,
        link: &Arc<Link>,
        socket: &mut Socket,
        tasks: &mut Tasks,
    ) -> Option<Loss> {
        let line = Line {
            app: app.clone(),
            link: link.clone(),
            exit: socket.exit(),
        };
        let plan = self.hub.plan.clone();
        let mut online = plan.is_ready();
        self.hub.show(if online {
            Remote::Online
        } else {
            Remote::Recovering
        });
        let mut ready = pin!(plan.ready());
        let mut turns = pin!(plan.run());
        let mut doubts = pin!(self.consult());
        let mut batches = pin!(
            link.batches
                .run(&link.greeting().epoch, &plan, socket.exit())
        );
        let mut projects = pin!(keep_open(line, tasks));
        let mut question = 0_u32;
        let mut doubt = None;
        let mut unwanted = pin!(self.unwanted(app.store(), wish));
        let mut stirred = pin!(self.hub.stirred());
        loop {
            let silent = async {
                match doubt {
                    Some(until) => sleep_until(until).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                incoming = socket.next() => match incoming {
                    Incoming::Lost(loss) => return Some(loss),
                    Incoming::Answer(number) if number == question => doubt = None,
                    Incoming::Answer(_) => {}
                    // The controller explains why before it closes. There is nothing left to wait for.
                    Incoming::Frame(raw) => if let Some(code) = self.route_frame(link, raw.as_bytes()) {
                        return Some(Loss::code(code));
                    },
                },
                never = &mut projects => match never {},
                never = &mut batches, if link.greeting().batch_sync => match never {},
                never = &mut turns => match never {},
                never = &mut doubts => match never {},
                () = &mut ready, if !online => {
                    online = true;
                    self.hub.show(Remote::Online);
                }
                () = silent => return Some(Loss::Silent),
                () = &mut stirred, if doubt.is_none() => {
                    question = question.wrapping_add(1);
                    socket.ask(question);
                    doubt = Some(Instant::now() + self.hub.pace.doubt);
                    stirred.set(self.hub.stirred());
                }
                () = &mut unwanted => return None,
            }
        }
    }

    /// Ask the controller for its own count whenever nothing else can tell how much may be sent. That opens no connection and
    /// uses up no frame, but it has a small limit of its own, so there are pauses.
    async fn consult(&self) -> Infallible {
        let (plan, pace) = (&self.hub.plan, &self.hub.pace);
        let mut failures = 0;
        loop {
            plan.doubtful().await;
            let asked = Instant::now();
            let pause = if let Ok(count) = self.frame_budget().await {
                plan.correct(count, asked);
                failures = 0;
                pace.ask
            } else {
                failures += 1;
                pace.ask.max(pace.wait(failures - 1, chance()))
            };
            sleep(pause).await;
        }
    }

    async fn frame_budget(&self) -> super::Result<FrameBudgetSnapshot> {
        #[derive(Deserialize)]
        struct Answer {
            #[serde(rename = "frameBudget")]
            count: Value,
        }
        let state = self.session.read().await;
        let (user, device) = credentials(&state)?;
        let (user, device) = (user.clone(), device.clone());
        drop(state);
        let answer = self.service.manage(&user, &device, "frame-budget", None);
        let Answer { count } = answer.await?;
        FrameBudgetSnapshot::read(count).ok_or(Issue::Invalid)
    }

    /// One message for this application. What concerns the connection is used here, and everything else belongs to one
    /// directory. Returns the code if the controller refuses the whole connection.
    fn route_frame(&self, link: &Link, raw: &[u8]) -> Option<String> {
        if link.greeting().batch_sync && link.batches.apply_part_ack(raw) {
            return None;
        }
        match HostFrame::decode(raw).ok()? {
            HostFrame::Renewed(renewal) => {
                let _ = link.renew(renewal); // One for another connection changes nothing.
            }
            HostFrame::Refused(refused) if refused.connection => return Some(refused.code),
            frame => self.hub.board.deliver(frame),
        }
        None
    }

    /// What a refused attempt or a lost connection means for the next one. The code decides; the status has to do if the
    /// code did not arrive.
    fn judge(&self, loss: &Loss) -> Next {
        let Loss::Refused { status, code } = loss else {
            return Next::Retry;
        };
        match (code.as_str(), status) {
            ("UNAUTHORIZED", _) => Next::Expired,
            ("COMPUTER_AUTH_REQUIRED", _) => Next::Unknown,
            ("HOST_PROOF_REQUIRED", _) => Next::Unproven,
            ("INSTANCE_IN_USE", _) => Next::Rest(Remote::InUse, None),
            ("HOST_PROTOCOL_REQUIRED", _) => Next::Rest(Remote::Outdated, None),
            ("RATE_LIMITED" | "CONNECTION_LIMIT", _) => Next::Cool,
            ("PROBE_INDETERMINATE" | "INTERNAL_ERROR" | "OFFLINE" | "BUSY", _) => Next::Retry,
            (_, 401) => Next::Expired,
            (_, 409) => Next::Rest(Remote::InUse, None),
            (_, 426) => Next::Rest(Remote::Outdated, None),
            (_, 429) => Next::Cool,
            // A login page of the network answers with a redirect, which is never followed. A refused proof always comes
            // with a code. If the network cut that off, the next answer explains more.
            (_, 300..=399 | 408 | 500..=599) | ("", 403) => Next::Retry,
            _ => Next::Rest(Remote::Refused, Some(self.hub.pace.seldom)),
        }
    }

    /// Register this application on the computer that the user registered earlier. It grants no directory. Only a password
    /// that the user has just typed may replace an existing registration, so this never does.
    async fn prove(&self) -> Next {
        let epoch = Epoch::lasting(&*self.session.read().await);
        match self.enroll_host(&epoch, None).await {
            Ok(device) if device.host.is_some() => Next::Look,
            Ok(_) => Next::Rest(Remote::Unsupported, Some(self.hub.pace.seldom)),
            Err(Issue::Enroll) => Next::Rest(Remote::Unproven, None),
            Err(Issue::Expired) => Next::Expired,
            // Something else answers under this address, or it refuses for a reason that stays.
            Err(Issue::Rejected | Issue::Invalid) => {
                Next::Rest(Remote::Refused, Some(self.hub.pace.seldom))
            }
            Err(_) => Next::Retry,
        }
    }

    /// The login that `wish` was about is over. Another one that has replaced it meanwhile stays.
    async fn end_login(&self, wish: &Wish) {
        let refused = match wish {
            Wish::Connect(identity) => &identity.login,
            Wish::Prove(login) | Wish::End(login) => login,
            Wish::Rest(_) => return,
        };
        let mut state = self.session.write().await;
        if state.user.as_ref().is_some_and(|u| u.login() == *refused) {
            self.lapse(&mut state);
        }
    }

    /// Forget a proof that the controller refused, unless it was replaced meanwhile.
    async fn forget_host(&self, wish: &Wish) {
        let state = self.session.read().await;
        let Wish::Connect(refused) = wish else {
            return;
        };
        if Identity::read(&state).as_ref() != Ok(refused) {
            return;
        }
        let (epoch, user) = (Epoch::lasting(&state), state.user.clone());
        drop(state);
        if let Some(user) = user {
            let _ = self.drop_host(&epoch, &user).await;
        }
    }
}

#[cfg(test)]
mod tests;
