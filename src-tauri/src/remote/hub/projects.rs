//! The directories of this application on its one connection. Each has a task of its own, so a slow disk, a photo on its way
//! or a stuck request holds up neither another directory nor the connection. They begin with a connection, from a list that
//! was read for it, and they end before the next one begins.
use super::Pace;
use crate::{
    remote::{
        Action, App, Grant, Issue, Office, Result,
        link::Link,
        protocol::{HostFrame, Operation},
        registration::{Prepared, RESUME_WAIT, Registration, ResumeIntent},
        scheduler::{Ask, Scheduler, Turn, chance},
        transport::Exit,
    },
    runtime::{Outline, QueueTarget, shared::Until},
    storage::{Area, Store},
};
use futures_util::{FutureExt, StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    convert::Infallible,
    panic::AssertUnwindSafe,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{Mutex as Turns, Notify, mpsc, oneshot, watch},
    task::JoinSet,
    time::{Instant, sleep, sleep_until, timeout, timeout_at},
};
use uuid::Uuid;

/// The controller never has more unanswered requests than this, for all directories together.
const INBOX: usize = 256;
/// Requests of one directory that are worked on at the same time. A stop and the departure of a viewer always fit in.
const AT_ONCE: usize = 16;
/// So many of them may be looks at a queue. The rest is kept for changes.
const LOOKS: usize = 8;

/// The open directories by their project. It is empty without a connection.
#[derive(Default)]
pub(super) struct Board(Mutex<HashMap<Uuid, Entry>>);
struct Entry {
    /// The controller names a directory by the record of its grant.
    record: String,
    inbox: mpsc::Sender<Message>,
    registration: std::sync::Weak<Registration>,
    presence: Presence,
}

/// What the controller has confirmed of an open directory. A grant alone never shows that a phone reaches it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Presence {
    main: Reach,
    parallel: Reach,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reach {
    /// Not confirmed now. It may still wait for its turn.
    #[default]
    Waiting,
    /// A phone may use it.
    Online,
    /// The controller was told that nobody can use it now, for instance because its assistant did not start.
    Unready,
    TooLarge,
}

enum Message {
    Frame(Box<HostFrame>),
    Click(Click),
}

/// The user wants a paused queue to go on whose next task came from a phone. Nothing prolongs this wish or repeats it.
struct Click {
    target: QueueTarget,
    version: u64,
    until: Instant,
    done: oneshot::Sender<Result<()>>,
}

impl Board {
    fn lock(&self) -> MutexGuard<'_, HashMap<Uuid, Entry>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Pass a frame on to the directory that it names. Without one it is late, and nobody waits for its effect.
    pub fn deliver(&self, frame: HostFrame) {
        let board = self.lock();
        let entry = board
            .values()
            .find(|entry| frame.grant() == Some(entry.record.as_str()));
        if let Some(entry) = entry {
            // Full means that this directory has been stuck for long. Its requests end with the controller's own timeout.
            let _ = entry.inbox.try_send(Message::Frame(Box::new(frame)));
        }
    }

    /// The connection is over. Every directory notices it by the missing sender.
    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn presence(&self) -> HashMap<Uuid, Presence> {
        let board = self.lock();
        board.iter().map(|(id, e)| (*id, e.presence)).collect()
    }

    /// Returns whether that is new.
    fn note(&self, id: Uuid, area: Area, reach: Reach) -> bool {
        let mut board = self.lock();
        let Some(Entry { presence, .. }) = board.get_mut(&id) else {
            return false;
        };
        let known = match area {
            Area::Main => &mut presence.main,
            Area::Parallel => &mut presence.parallel,
        };
        std::mem::replace(known, reach) != reach
    }

    #[cfg(test)]
    pub fn open(&self) -> Vec<Uuid> {
        self.lock().keys().copied().collect()
    }
}

/// What the directories share of one connection.
#[derive(Clone)]
pub(super) struct Line {
    pub app: Arc<dyn App>,
    pub link: Arc<Link>,
    pub exit: Exit,
}
pub(super) type Tasks = JoinSet<Ended>;

/// What was open, and why it is not any more.
pub(super) struct Ended {
    id: Uuid,
    record: (String, u64),
    end: End,
}

/// Why a directory is not open any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    /// The connection is over.
    Lost,
    /// The login, the grant or the directory is not the same any more on this side.
    Changed,
    /// The controller could not open it now.
    Busy,
    /// The controller sees the grant differently.
    Doubted,
}

/// A directory that could not be opened gets longer and longer pauses. Another decision about it starts anew.
struct Rest {
    record: (String, u64),
    failures: u32,
    until: Instant,
}

impl super::RemoteHub {
    fn begin_area_change(
        &self,
        target: QueueTarget,
        id: Uuid,
    ) -> Result<Option<Arc<Registration>>> {
        let reg = self
            .board
            .lock()
            .get(&target.project_id)
            .and_then(|entry| entry.registration.upgrade());
        if let Some(r) = &reg {
            if !r.begin_area_change(target, id) {
                return Err(Issue::Conflict);
            }
            self.board
                .note(target.project_id, target.chat_area, Reach::Waiting);
            self.news();
        }
        Ok(reg)
    }
    fn finish_area_change(&self, reg: Option<&Registration>, area: Area, id: Uuid) {
        if let Some(reg) = reg {
            reg.finish_area_change(area, id);
        }
        self.changed();
    }
}

impl Office {
    /// No network wait or cross-machine lock around the native selection.
    pub fn with_area_change<T>(
        &self,
        target: QueueTarget,
        change: impl FnOnce() -> T,
    ) -> Option<T> {
        let id = Uuid::new_v4();
        let reg = self.hub.begin_area_change(target, id).ok()?;
        let result = change();
        self.hub
            .finish_area_change(reg.as_deref(), target.chat_area, id);
        Some(result)
    }

    /// Let a paused queue go on whose next task came from a phone. That needs a fresh answer of the controller, so it only
    /// works while the directory is open there. When the time is over, the user has to ask again.
    pub async fn go_on(&self, target: QueueTarget, version: u64) -> Result<()> {
        let until = Instant::now() + RESUME_WAIT;
        let (done, answer) = oneshot::channel();
        let click = Click {
            target,
            version,
            until,
            done,
        };
        let inbox = {
            let board = self.hub.board.lock();
            board.get(&target.project_id).map(|e| e.inbox.clone())
        };
        let sent = inbox.is_some_and(|inbox| inbox.try_send(Message::Click(click)).is_ok());
        if !sent {
            return Err(Issue::Offline);
        }
        match timeout_at(until, answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(Issue::Offline), // The directory was closed.
            Err(_) => Err(Issue::Unconfirmed),
        }
    }

    /// Read the lists of the account once for all directories. They tell which ones belong to this application, but never
    /// which connection serves them.
    async fn survey(&self, store: &Store) -> bool {
        let _only = self.hub.surveying.lock().await;
        let revision = self.session.read().await.revision;
        let seen = self.decide(store, revision, Action::Refresh {}).await;
        // The window did not ask for this, but it shows the same view.
        self.hub.news();
        seen.problem.is_none()
    }

    /// The directories that may be open now, each with the record of its grant: granted to this application, and open on this
    /// computer.
    async fn openable(&self, store: &Store) -> Vec<(Uuid, (String, u64))> {
        let state = self.session.read().await;
        let granted = state.allowed.iter();
        let mut rows: Vec<_> = granted
            .filter_map(|(id, allowed)| Some((*id, allowed.record.clone()?)))
            .collect();
        drop(state);
        rows.retain(|(id, _)| store.office_directory(*id).is_ok());
        rows.sort();
        rows
    }

    /// The controller does not agree with this grant any more, so what it allowed ends now. Returns whether the list has to
    /// tell what is true. It does not if the user has just withdrawn the grant here: that decision reads the list itself, and
    /// nothing may overtake it.
    async fn doubt(&self, id: Uuid, record: &(String, u64)) -> bool {
        let mut state = self.session.write().await;
        let allowed = state.allowed.get(&id);
        let ours = allowed.is_some_and(|allowed| allowed.record.as_ref() == Some(record));
        if ours {
            state.set_grant(id, Grant::Unknown);
        }
        ours
    }
}

/// Keep every directory open that may be, and no other. This ends only by being dropped, together with the connection.
pub(super) async fn keep_open(line: Line, tasks: &mut Tasks) -> Infallible {
    let (office, store) = (line.app.office(), line.app.store());
    let (hub, pace) = (&office.hub, &office.hub.pace);
    let mut changed = hub.changed.subscribe();
    let (mut surveyed, mut attempts) = (false, 0);
    let mut resting: HashMap<Uuid, Rest> = HashMap::new();
    loop {
        changed.borrow_and_update();
        let mut next = Instant::now() + pace.look;
        // Without a directory there is nothing to look up.
        let usable = || {
            let projects = store.list_projects().unwrap_or_default();
            let mut ids = projects.iter().map(|project| project.project_id);
            ids.any(|id| store.office_directory(id).is_ok())
        };
        if !surveyed && usable() {
            surveyed = office.survey(store).await;
            attempts = if surveyed { 0 } else { attempts + 1 };
            if !surveyed {
                next = Instant::now() + pace.wait(attempts - 1, chance());
            }
        }
        if surveyed {
            for (id, record) in office.openable(store).await {
                if hub.board.lock().contains_key(&id) {
                    continue;
                }
                let rest = resting.get(&id).filter(|rest| rest.record == record);
                match rest {
                    Some(rest) if rest.until > Instant::now() => next = next.min(rest.until),
                    _ => line.open(id, tasks).await,
                }
            }
        }
        tokio::select! {
            Some(ended) = tasks.join_next(), if !tasks.is_empty() => {
                let Ok(Ended { id, record, end }) = ended else {
                    continue;
                };
                hub.board.lock().remove(&id);
                hub.news();
                if end == End::Doubted && office.doubt(id, &record).await {
                    surveyed = false;
                }
                let failed = matches!(end, End::Busy | End::Doubted);
                let earlier = resting.get(&id).filter(|rest| failed && rest.record == record);
                let failures = earlier.map_or(0, |rest| rest.failures + 1);
                let until = Instant::now() + pace.wait(failures, chance());
                resting.insert(id, Rest { record, failures, until });
            }
            _ = changed.changed() => {}
            () = sleep_until(next) => {}
        }
    }
}

impl Line {
    /// Begin to open a directory. `None` if it has just been withdrawn or closed here, or if the login has changed.
    pub async fn project(&self, id: Uuid) -> Option<Project> {
        let reg = self.app.office().registration(self.app.store(), id).await;
        let reg = Arc::new(reg.ok()?);
        Some(Project {
            line: self.clone(),
            socket: reg.begin(&self.link).ok()?,
            reg,
            lanes: [Area::Main, Area::Parallel].map(Lane::new),
            settled: Notify::new(),
        })
    }

    pub async fn open(&self, id: Uuid, tasks: &mut Tasks) {
        let Some(project) = self.project(id).await else {
            return;
        };
        let hub = &self.app.office().hub;
        let (inbox, mut messages) = mpsc::channel(INBOX);
        let record = project.reg.record();
        let entry = Entry {
            record: record.0.clone(),
            registration: Arc::downgrade(&project.reg),
            inbox,
            presence: Presence::default(),
        };
        hub.board.lock().insert(id, entry);
        hub.news();
        let changed = hub.changed.subscribe();
        tasks.spawn(async move {
            let run = AssertUnwindSafe(project.run(&mut messages, changed)).catch_unwind();
            let end = run.await.unwrap_or(End::Busy);
            Ended { id, record, end }
        });
    }

    fn pace(&self) -> &Pace {
        &self.app.office().hub.pace
    }

    /// Who decides whose frame is next.
    pub fn plan(&self) -> &Arc<Scheduler> {
        &self.app.office().hub.plan
    }
}

/// One open directory.
pub(super) struct Project {
    line: Line,
    pub reg: Arc<Registration>,
    pub socket: Uuid,
    lanes: [Lane; 2],
    /// The controller has stored a result.
    settled: Notify,
}
impl Drop for Project {
    /// However this ends, no message stays reserved for a viewer that is gone, and others may use the room.
    fn drop(&mut self) {
        self.release();
        self.line.plan().leave(self.reg.project());
    }
}

/// One area of it. There is never more than one unanswered status, so a slow controller gets the latest state next and not
/// every state in between.
pub(super) struct Lane {
    area: Area,
    /// Held from a status until its answer.
    speaking: Turns<()>,
    /// The number of the last status that the controller has confirmed.
    heard: watch::Sender<u64>,
    /// Something was done here. Its effect does not have to wait for the next look.
    stir: Notify,
    known: Mutex<Known>,
}

/// What the controller knows about an area.
struct Known {
    /// Missing if it knows nothing yet, or if an answer got lost.
    outline: Option<Outline>,
    /// The registration counts from here. The controller keeps it for a while.
    since: Instant,
    /// Its renewal is due by the calendar, which goes on while the computer sleeps.
    fresh: Until,
}
impl Lane {
    fn new(area: Area) -> Self {
        Self {
            area,
            speaking: Turns::default(),
            heard: watch::Sender::new(0),
            stir: Notify::new(),
            known: Mutex::new(Known {
                outline: None,
                since: Instant::now(),
                fresh: Until::after(Duration::from_secs(3600)),
            }),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn answered(&self, number: u64, within: Duration) -> bool {
        let mut heard = self.heard.subscribe();
        let answer = heard.wait_for(|last| *last == number);
        timeout(within, answer)
            .await
            .is_ok_and(|heard| heard.is_ok())
    }

    /// Until the next look, or until something was done here.
    async fn pause(&self, glance: Duration) {
        tokio::select! {
            () = sleep(glance) => {}
            () = self.stir.notified() => {}
        }
    }
}

impl Project {
    async fn run(
        &self,
        messages: &mut mpsc::Receiver<Message>,
        changed: watch::Receiver<()>,
    ) -> End {
        let end = tokio::select! {
            end = self.serve(messages) => end,
            () = self.changed(changed) => End::Changed,
        };
        if matches!(end, End::Changed | End::Doubted) {
            self.line.plan().forget(self.reg.project());
        }
        self.close(end).await;
        end
    }

    /// What was allowed here ends first. Only then the controller hears about it.
    pub async fn close(&self, end: End) {
        // There is no goodbye if the controller has closed this itself.
        let goodbye = self.reg.detach(self.socket);
        self.release();
        if let Ok(goodbye) = goodbye
            && end != End::Lost
        {
            let frame = goodbye.frame().clone();
            let say = async {
                let turn = self.line.plan().turn(Ask::Control).await;
                self.line.exit.say(turn, move || Some(frame)).await
            };
            let _ = timeout(self.line.pace().goodbye, say).await;
        }
    }

    fn release(&self) {
        let (reg, app) = (&self.reg, &self.line.app);
        let _ = reg.release_viewers(app.store(), app.runtimes(), self.socket);
    }

    pub fn lane(&self, area: Area) -> &Lane {
        let [main, parallel] = &self.lanes;
        if area == Area::Main { main } else { parallel }
    }

    /// Resolves when this is not any more what was opened: withdrawn, closed or moved on this computer, or another login.
    async fn changed(&self, mut changed: watch::Receiver<()>) {
        let app = &self.line.app;
        loop {
            changed.borrow_and_update();
            let state = app.office().session.read().await;
            if self.reg.original(app.store(), &state).is_err() {
                return;
            }
            drop(state);
            tokio::select! {
                _ = changed.changed() => {}
                () = sleep(self.line.pace().look) => {}
            }
        }
    }

    async fn serve(&self, messages: &mut mpsc::Receiver<Message>) -> End {
        let mut opening = match self.attach(messages).await {
            Ok(opening) => opening,
            Err(end) => return end,
        };
        let [main, parallel] = &self.lanes;
        for lane in &self.lanes {
            lane.known().since = Instant::now();
        }
        let first = opening.part();
        tokio::select! {
            end = self.listen(messages) => end,
            never = self.register(main, first) => match never {},
            never = self.register(parallel, opening) => match never {},
            never = self.report() => match never {},
            never = self.approvals() => match never {},
            never = self.lapse() => match never {},
        }
    }

    /// Show the window how far an area has come.
    fn reached(&self, area: Area, reach: Reach) {
        let hub = &self.line.app.office().hub;
        if hub.board.note(self.reg.project(), area, reach) {
            hub.news();
        }
    }

    /// The controller forgets an area that is not renewed in time, for instance while the user still thinks about closing
    /// the directory. From then on it is not online here either.
    async fn lapse(&self) -> Infallible {
        let pace = self.line.pace();
        loop {
            sleep(pace.glance).await;
            for lane in &self.lanes {
                if lane.known().since.elapsed() > pace.lapse {
                    self.reached(lane.area, Reach::Waiting);
                }
            }
        }
    }

    /// Ask the controller to open both areas. It answers once, however long its database takes. Returns the turns for the
    /// first word about each area. If there are too many directories to keep them all registered, this one waits here.
    async fn attach(
        &self,
        messages: &mut mpsc::Receiver<Message>,
    ) -> std::result::Result<Turn, End> {
        let mut opening = self
            .line
            .plan()
            .turn(Ask::Opening(self.reg.project()))
            .await;
        let request = self.reg.attach(self.socket).map_err(|_| End::Changed)?;
        if self.line.link.greeting().batch_sync {
            return self.batch_attach(messages, opening, request).await;
        }
        let said = self.line.exit.say(opening.part(), move || Some(request));
        if !said.await {
            return Err(End::Lost);
        }
        let answered = async {
            while let Some(message) = messages.recv().await {
                // Nothing else can be meant for a directory that is not open yet.
                let Message::Frame(frame) = message else {
                    continue;
                };
                match self.reg.accept_attached(self.socket, &frame) {
                    Ok(()) => return Ok(()),
                    Err(Issue::Offline) => return Err(End::Busy),
                    Err(Issue::Conflict) => return Err(End::Doubted),
                    Err(_) => {}
                }
            }
            Err(End::Lost)
        };
        let answer = timeout(self.line.pace().attach, answered).await;
        answer.unwrap_or(Err(End::Busy)).map(|()| opening)
    }

    async fn batch_attach(
        &self,
        messages: &mut mpsc::Receiver<Message>,
        mut opening: Turn,
        mut item: Value,
    ) -> std::result::Result<Turn, End> {
        let request = item["requestId"].as_str().ok_or(End::Busy)?.to_owned();
        let fields = item.as_object_mut().ok_or(End::Busy)?;
        fields.remove("type");
        fields.remove("epoch");
        let reg = Arc::downgrade(&self.reg);
        let socket = self.socket;
        let valid = move || reg.upgrade().is_some_and(|r| r.pending_attach(socket));
        let within = self.line.pace().attach;
        let ask = self.line.link.batches.submit(
            item,
            Some(opening.part()),
            Instant::now(),
            within,
            valid,
        );
        tokio::pin!(ask);
        loop {
            tokio::select! {
                biased;
                message=messages.recv()=>match message {
                    None=>return Err(End::Lost),
                    Some(Message::Frame(frame))=>if let HostFrame::Revoked(notice)=*frame && self.reg.opening_revoked(socket,&notice) {return Err(End::Doubted);},
                    Some(Message::Click(_))=>{},
                },
                result=&mut ask=>{
                    let ack=result.ok_or(End::Busy)?;
                    if ack.code=="FRAME_TOO_LARGE" {
                        for lane in &self.lanes { self.reached(lane.area,Reach::TooLarge); }
                        drop(opening);
                        while let Some(message)=messages.recv().await {
                            if let Message::Frame(frame)=message && let HostFrame::Revoked(notice)=*frame && self.reg.opening_revoked(socket,&notice) {return Err(End::Doubted);}
                        }
                        return Err(End::Lost);
                    }
                    let app=&self.line.app;
                    let session=app.office().session.read().await;
                    self.reg.original(app.store(),&session).map_err(|_|End::Changed)?;
                    if ack.at.elapsed()>=within || ack.until.past() {return Err(End::Busy);}
                    return self.reg.accept_sync(socket,request,ack.code).map(|()|opening).map_err(|issue|match issue {
                        Issue::Conflict=>End::Doubted, Issue::Offline=>End::Busy, _=>End::Changed,
                    });
                }
            }
        }
    }

    /// Take the frames in their order and work on several of them side by side.
    async fn listen(&self, messages: &mut mpsc::Receiver<Message>) -> End {
        let mut work: FuturesUnordered<BoxFuture<(bool, Option<End>)>> = FuturesUnordered::new();
        let mut looks = 0;
        loop {
            tokio::select! {
                message = messages.recv() => match message {
                    None => return End::Lost,
                    Some(Message::Click(click)) => {
                        work.push(self.click(click).map(|end| (false, end)).boxed());
                    }
                    Some(Message::Frame(frame)) => match *frame {
                        HostFrame::Registered(ack) => {
                            // One that answers nothing changes nothing.
                            if let Ok((area, number)) = self.reg.accept_registered(self.socket, &ack) {
                                self.lane(area).heard.send_replace(number);
                            }
                        }
                        frame => {
                            let look = matches!(frame.ask(), Some(Ask::Read(_)));
                            let full = work.len() >= AT_ONCE || look && looks >= LOOKS;
                            if let HostFrame::Operation(f) = &frame && full && !f.urgent() {
                                if let Some(refusal) = self.refuse(f) {
                                    work.push(refusal.map(|()| (false, None)).boxed());
                                }
                                continue;
                            }
                            looks += usize::from(look);
                            work.push(self.answer(frame).map(move |end| (look, end)).boxed());
                        }
                    },
                },
                Some((look, ended)) = work.next() => {
                    looks -= usize::from(look);
                    if let Some(end) = ended {
                        return end;
                    }
                    // A ready reply or saved-report ACK can include synchronous disk I/O.
                    // Poll both registration timers again before consuming another ready
                    // completion. The outer select shares this task with both areas.
                    tokio::task::yield_now().await;
                }
            }
        }
    }

    /// Say that there is too much to do. If not even this fits in now, the viewer finds out when its time is over.
    fn refuse<'a>(&'a self, f: &Operation) -> Option<impl Future<Output = ()> + use<'a>> {
        let refusal = f.busy()?;
        let turn = self.line.plan().now(f.ask()?)?;
        Some(self.reply(turn, refusal))
    }

    pub async fn reply(&self, turn: Turn, frame: Value) {
        let (reg, socket) = (self.reg.clone(), self.socket);
        let decide = move || reg.may_speak(socket).then_some(frame);
        self.line.exit.say(turn, decide).await;
    }

    /// Work on one frame, from its arrival to its answer.
    async fn answer(&self, frame: HostFrame) -> Option<End> {
        let (app, plan, pace) = (&self.line.app, self.line.plan(), self.line.pace());
        let about_grant = matches!(frame, HostFrame::Revoked(_) | HostFrame::Refused(_));
        let ask = frame.ask();
        let saved = frame.saved();
        let (mut lane, mut place, mut asked) = (None, None, None);
        let mut decision_lane = None;
        if let HostFrame::Operation(f) = &frame {
            let here = self.lane(f.route.chat_area);
            // Reserve the original request's reply class before any side effect, including
            // an interrupt or an answer to a question. Waiting must not extend its deadline.
            if let Some(ask) = ask {
                let until = Instant::from(f.until()?);
                place = Some(timeout_at(until, plan.turn(ask)).await.ok()?);
                // Only an approval must hold back the area's next status until its reply.
                if f.kind == crate::remote::protocol::OperationKind::Approval {
                    decision_lane = Some(timeout_at(until, here.speaking.lock()).await.ok()?);
                }
            }
            lane = Some(here);
            // The viewer compares the numbers, so the new status has to be on its way before the answer. If an earlier one
            // is still not answered after a moment, or if there is no room for it, the viewer gets only the list.
            if f.body.refresh_status
                && let Some(turn) = plan.now(Ask::News(self.reg.project()))
                && let Ok(speaking) = timeout(pace.glance, here.speaking.lock()).await
                && let Some(said) = self.speak(here, turn, true).await
            {
                asked = Some((said, speaking));
            }
        }
        let work = self.reg.receive(
            self.socket,
            app.office(),
            app.store(),
            app.runtimes(),
            frame,
        );
        match (work.await, ask) {
            (Ok(Some(reply)), Some(ask)) => {
                if place.is_none() {
                    place = timeout(pace.answer, plan.turn(ask)).await.ok();
                }
                if let Some(turn) = place {
                    self.reply(turn, reply).await;
                }
            }
            (Ok(None), _) => {
                if let Some(run) = saved {
                    plan.settled(run);
                    // The next one may have waited for this place, and the disk tells only about new results.
                    self.settled.notify_one();
                    app.office().hub.news();
                }
            }
            _ => {}
        }
        drop(decision_lane);
        if let Some(lane) = lane {
            lane.stir.notify_one();
            if let Some((said, _speaking)) = asked {
                self.confirm(lane, said).await;
            }
        }
        (!self.reg.is_open(self.socket)).then_some(if about_grant {
            End::Doubted
        } else {
            End::Changed
        })
    }

    /// Keep one area registered: say what it is doing, and say it again when that changes or before the registration runs
    /// out. None of this starts or continues any work.
    async fn register(&self, lane: &Lane, first: Turn) -> Infallible {
        let mut first = Some(first);
        loop {
            // Either of both may have to wait for long.
            let turn = match first.take() {
                Some(turn) => turn,
                None => tokio::select! {
                    by = self.renewal(lane) => {
                        if self.line.link.greeting().batch_sync && self.renew_unchanged(lane,by).await { continue; }
                        self.line.plan().turn(Ask::Registration(by)).await
                    },
                    turn = self.news(lane) => turn,
                },
            };
            let app = &self.line.app;
            if self
                .reg
                .sync_area(self.socket, app.office(), app.store(), lane.area)
                .await
                .is_err()
            {
                self.reached(lane.area, Reach::Waiting);
                drop(turn);
                lane.pause(self.line.pace().look).await;
                continue;
            }
            let speaking = lane.speaking.lock().await;
            // Somebody else may have said it meanwhile.
            if (self.is_news(lane) || self.left(lane).is_none())
                && let Some(said) = self.speak(lane, turn, false).await
            {
                self.confirm(lane, said).await;
            }
            drop(speaking);
            // If something is changing right now, or if the answer got lost, it is looked at again soon.
            lane.pause(self.line.pace().glance).await;
        }
    }

    /// This area is not any more as the controller knows it.
    fn is_news(&self, lane: &Lane) -> bool {
        let now = self.line.app.runtimes();
        let now = now.outline(self.reg.project(), lane.area);
        (now.is_some() && now != lane.known().outline)
            || (now.is_some() && self.reg.needs_status(lane.area))
    }

    /// How long the registration of an area does without a renewal. `None` if one is due.
    fn left(&self, lane: &Lane) -> Option<Duration> {
        let known = lane.known();
        let left = (known.since + self.line.pace().renew).checked_duration_since(Instant::now());
        left.filter(|left| !left.is_zero() && !known.fresh.past())
    }

    /// A turn as soon as there is something new.
    async fn news(&self, lane: &Lane) -> Turn {
        while !self.is_news(lane) {
            lane.pause(self.line.pace().glance).await;
        }
        let ask = Ask::News(self.reg.project());
        self.line.plan().turn(ask).await
    }

    /// A turn in time before the registration of an area runs out.
    async fn renewal(&self, lane: &Lane) -> Instant {
        let pace = self.line.pace();
        while let Some(left) = self.left(lane) {
            sleep(left.min(pace.look)).await;
        }
        {
            let known = lane.known();
            if known.fresh.past() {
                Instant::now() // The computer has slept, so nobody knows how much time is left.
            } else {
                known.since + pace.lapse
            }
        }
    }

    /// Only a readable, unchanged, still confirmed area may use a short heartbeat.
    /// A missed answer falls back to a fresh full status of this area alone.
    async fn renew_unchanged(&self, lane: &Lane, by: Instant) -> bool {
        let _guard = lane.speaking.lock().await;
        if self.left(lane).is_some() {
            return true;
        }
        let Some((outline, prepared)) = self.look(lane.area) else {
            return false;
        };
        if lane.known().outline != Some(outline) || !prepared.shared() {
            return false;
        }
        let app = self.line.app.clone();
        let pace = self.line.pace();
        let renewal = self.line.link.batches.renew(
            app,
            &self.reg,
            self.socket,
            (outline, prepared),
            by,
            pace.answer,
        );
        tokio::pin!(renewal);
        loop {
            tokio::select! {
                result=&mut renewal=>{
                    if let Some(done)=result {
                        *lane.known()=Known{outline:Some(outline),since:done.at,fresh:done.fresh};
                        self.reached(lane.area,Reach::Online);
                        return true;
                    }
                    lane.known().outline=None;
                    self.reached(lane.area,Reach::Waiting);
                    return false;
                }
                ()=lane.pause(pace.glance)=>if self.is_news(lane) {return false;},
            }
        }
    }

    /// Wait for the answer to a status, and remember what the controller knows now.
    async fn confirm(&self, lane: &Lane, said: Said) {
        let pace = self.line.pace();
        let confirmed = match said.number {
            Some(number) => lane.answered(number, pace.answer).await,
            None => true,
        };
        let reach = match said.number {
            _ if !confirmed => Reach::Waiting,
            Some(_) => Reach::Online,
            None => Reach::Unready,
        };
        self.reached(lane.area, reach);
        let mut known = lane.known();
        if confirmed {
            *known = Known {
                outline: Some(said.outline),
                since: said.at,
                fresh: Until::after(pace.renew),
            };
        } else {
            known.outline = None;
        }
    }

    /// A decision is never merged with replaceable progress. A local answer,
    /// cancellation or policy change also withdraws a previously issued card.
    async fn approvals(&self) -> Infallible {
        if !self.line.link.greeting().remote_approval {
            return std::future::pending().await;
        }
        let app = &self.line.app;
        let mut heard = self.lanes.each_ref().map(|l| l.heard.subscribe());
        loop {
            let [main, parallel] = &mut heard;
            tokio::select! {_ = main.changed()=>{}, _ = parallel.changed()=>{}, _ = sleep(self.line.pace().glance.max(Duration::from_millis(100)))=>{}}
            for area in [Area::Main, Area::Parallel] {
                let frame = self
                    .reg
                    .withdrawn_approval(self.socket, app.store(), app.runtimes(), area)
                    .or_else(|| {
                        self.reg
                            .issue_approval(self.socket, app.store(), app.runtimes(), area)
                    });
                if let Some(frame) = frame {
                    let turn = self.line.plan().turn(Ask::Control).await;
                    self.reply(turn, frame).await;
                }
            }
        }
    }

    /// Tell the controller about finished tasks until it has saved each result. The record on the disk decides what is still
    /// missing, so a result from before this connection counts as well.
    async fn report(&self) -> Infallible {
        let app = &self.line.app;
        let (office, store, runtimes) = (app.office(), app.store(), app.runtimes());
        let (plan, project) = (self.line.plan(), self.reg.project());
        let mut heard = self.lanes.each_ref().map(|lane| lane.heard.subscribe());
        loop {
            let [main, parallel] = &mut heard;
            let when = |run| plan.due(project, run);
            let due = tokio::select! {
                // An area has just been registered, perhaps for the first time. Its results may be sent from now on.
                _ = main.changed() => continue,
                _ = parallel.changed() => continue,
                () = self.settled.notified() => continue,
                due = self.reg.due_report(self.socket, office, store, runtimes, when) => due,
            };
            let Ok(due) = due else {
                // The next registration or the end of this opening comes by itself.
                sleep(self.line.pace().glance).await;
                continue;
            };
            let turn = plan.turn(Ask::Result(project)).await.about(due.run());
            let (reg, socket) = (self.reg.clone(), self.socket);
            let commit = move || Some((reg.commit_report(socket, due).ok()?, ()));
            if self.decide(turn, commit).await.is_none() {
                sleep(self.line.pace().glance).await;
            }
        }
    }

    /// Say what one area is doing. The writer looks at it once more, right before it writes. If anything has changed since,
    /// nothing is said.
    pub async fn speak(&self, lane: &Lane, turn: Turn, refresh: bool) -> Option<Said> {
        let (outline, prepared) = self.look(lane.area)?;
        let reg = self.reg.clone();
        let commit = move || {
            let mut frame = reg.commit_probe(prepared).ok()?;
            if refresh {
                frame["refreshStatus"] = true.into();
            }
            let number = frame["requestId"]
                .is_string()
                .then(|| frame["seq"].as_u64());
            Some((frame, (number.flatten(), Instant::now())))
        };
        let (number, at) = self.say(turn, outline, commit).await?;
        Some(Said {
            outline,
            number,
            at,
        })
    }

    fn look(&self, area: Area) -> Option<(Outline, Prepared)> {
        let (store, runtimes) = (self.line.app.store(), self.line.app.runtimes());
        let outline = runtimes.outline(self.reg.project(), area)?;
        let prepared = self
            .reg
            .prepare_status(self.socket, store, runtimes, outline.target, true);
        Some((outline, prepared.ok()?))
    }

    /// Give a status to the writer, for as long as the area is as it was described.
    async fn say<T: Send + 'static>(
        &self,
        turn: Turn,
        outline: Outline,
        commit: impl FnOnce() -> Option<(Value, T)> + Send + 'static,
    ) -> Option<T> {
        let app = self.line.app.clone();
        let decide = move || {
            let still = app.runtimes().matches_outline(&outline);
            still.then(commit).flatten()
        };
        self.decide(turn, decide).await
    }

    /// Give something to the writer and wait until it has decided.
    async fn decide<T: Send + 'static>(
        &self,
        turn: Turn,
        decide: impl FnOnce() -> Option<(Value, T)> + Send + 'static,
    ) -> Option<T> {
        let (decided, done) = oneshot::channel();
        let decide = move || {
            let (frame, rest) = decide()?;
            decided.send(rest).ok()?;
            Some(frame)
        };
        self.line.exit.say(turn, decide).await;
        done.await.ok()
    }

    /// The desktop continues a queue of this directory. Only the answer to this very click lets it go on, and only once.
    async fn click(&self, click: Click) -> Option<End> {
        let Click {
            target,
            version,
            until,
            done,
        } = click;
        let app = &self.line.app;
        let (office, store, runtimes) = (app.office(), app.store(), app.runtimes());
        let lane = self.lane(target.chat_area);
        let work = async {
            let turn = self.line.plan().turn(Ask::Registration(until)).await;
            let _speaking = lane.speaking.lock().await;
            let (outline, prepared) = self.look(lane.area).ok_or(Issue::Stale)?;
            if outline.target != target {
                return Err(Issue::Stale);
            }
            let reg = self.reg.clone();
            let commit = move || {
                let (frame, intent) = reg.resume_probe(prepared, version, until.into()).ok()?;
                let number = frame["seq"].as_u64()?;
                Some((frame, (number, intent)))
            };
            let sent: Option<(u64, ResumeIntent)> = self.say(turn, outline, commit).await;
            let (number, intent) = sent.ok_or(Issue::Stale)?;
            if !lane.answered(number, RESUME_WAIT).await {
                return Err(Issue::Unconfirmed);
            }
            self.reg
                .continue_desktop(intent, office, store, runtimes)
                .await
        };
        let result = timeout_at(until, work).await;
        let _ = done.send(result.unwrap_or(Err(Issue::Unconfirmed)));
        lane.stir.notify_one();
        (!self.reg.is_open(self.socket)).then_some(End::Changed)
    }
}

/// A status that is on its way.
pub(super) struct Said {
    outline: Outline,
    /// `None` if the controller does not answer it, because a phone cannot use the area now.
    pub number: Option<u64>,
    at: Instant,
}
