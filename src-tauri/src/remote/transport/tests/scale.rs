//! R7-02: synthetic producers and peer, real rolling budget, batcher and five writer lanes.
//! No provider, process or socket. A stop measures a control reply, not a CLI interrupt.
use super::*;
use crate::remote::{protocol::fresh_request, sync::Batches};
use std::{collections::HashMap, sync::Mutex};
use tokio::{sync::oneshot, task::JoinSet, time::sleep};

const MS: Duration = Duration::from_millis(1);
const WINDOW: Duration = Duration::from_secs(60);
const WAY: Duration = Duration::from_millis(40);
const AREAS: [&str; 2] = ["main", "parallel"];

#[derive(Default)]
struct Observed {
    frames: Vec<Instant>,
    queue: usize,
    areas: HashMap<(String, String), Instant>,
    gap: Duration,
    stops: Vec<Duration>,
    // The peer learns a report only by decoding a frame the writer actually emitted.
    ledger: HashMap<Uuid, (Uuid, usize)>,
    attempts: HashMap<Uuid, oneshot::Sender<()>>,
    timeouts: usize,
    transfers: usize,
    delay: Duration,
    links: usize,
}

type Record = Arc<Mutex<Observed>>;

impl Observed {
    fn register(&mut self, item: &Value, opening: bool) {
        let key = (item["bindingId"].to_string(), item["chatArea"].to_string());
        let now = Instant::now();
        let last = self.areas.insert(key, now);
        assert_eq!(last.is_none(), opening);
        if let Some(last) = last {
            self.gap = self.gap.max(now - last);
        }
    }

    fn budget(&self) -> FrameBudgetSnapshot {
        let now = Instant::now();
        let mut live = self.frames.iter().filter(|at| **at + WINDOW > now);
        let left =
            |at: Option<&Instant>| at.map_or(0, |at| (*at + WINDOW - now).as_millis() as u64);
        FrameBudgetSnapshot {
            window_ms: 60_000,
            limit: 240,
            remaining: 240 - live.clone().count() as u64,
            next_available_in_ms: left(live.next()),
            fully_released_in_ms: left(self.frames.last().filter(|at| **at + WINDOW > now)),
        }
    }

    fn begin(&mut self) -> (Instant, usize) {
        self.gap = Duration::ZERO;
        self.queue = 0;
        self.stops.clear();
        self.timeouts = 0;
        (Instant::now(), self.frames.len())
    }

    fn report(&mut self, n: usize, case: &str, (at, start): (Instant, usize)) {
        assert_eq!(self.areas.len(), 2 * n);
        let times = &self.frames[start..];
        let peak = times
            .iter()
            .enumerate()
            .map(|(i, t)| times.partition_point(|u| *u < *t + WINDOW) - i)
            .max()
            .unwrap();
        let age = self.areas.values().map(Instant::elapsed).max().unwrap();
        self.stops.sort();
        let pct = |p: usize| {
            let rank = (self.stops.len() * p).div_ceil(100);
            rank.checked_sub(1).map(|i| self.stops[i].as_millis())
        };
        let late = self
            .stops
            .iter()
            .filter(|d| **d >= Duration::from_secs(15))
            .count();
        let expected = match case {
            "cold" | "idle" => 0,
            "overload" => 60,
            _ => 20,
        };
        assert_eq!(self.stops.len(), expected);
        if case == "overload" {
            assert!(late > 0);
        } else {
            assert_eq!(late, 0);
        }
        assert_eq!(self.timeouts, if case == "backlog" { 23 } else { 0 });
        println!(
            "R72 {}",
            json!({"projects":n,"case":case,"links":self.links,"areas":self.areas.len(),
            "ms":at.elapsed().as_millis(),"frames":times.len(),"peak60":peak,"queue":self.queue,
            "timeout":self.timeouts,"gap":self.gap.as_millis(),"oldest":age.as_millis(),
            "late":late,"stops":self.stops.len(),"p95":pct(95),"max":pct(100),"reports":self.ledger.len(),"attempts":self.transfers})
        );
        assert!(peak <= 220 && self.queue <= 5 * WAITING);
        assert!(age < WINDOW + WINDOW / 2 && self.gap < WINDOW + WINDOW / 2);
    }
}

#[derive(Clone)]
struct Channel {
    tx: Exit,
    plan: Arc<Scheduler>,
    log: Record,
    batches: Arc<Batches>,
}

impl Channel {
    fn open(plan: &Arc<Scheduler>, log: &Record, workers: &mut JoinSet<()>) -> Self {
        let (tx, mut rx) = lines();
        let epoch = {
            let mut seen = log.lock().unwrap();
            plan.resume("fixture", Some(seen.budget()), Times::default());
            seen.areas.clear();
            seen.links += 1;
            format!("epoch-{}", seen.links)
        };
        plan.batch_sync();
        let c = Self {
            tx,
            plan: plan.clone(),
            log: log.clone(),
            batches: Arc::default(),
        };
        let batch = c.clone();
        workers
            .spawn(async move { match batch.batches.run(&epoch, &batch.plan, batch.tx).await {} });
        let w = c.clone();
        workers.spawn(async move {
            while let Some(decide) = rx.next().await {
                let delay = {
                    let mut seen = w.log.lock().unwrap();
                    // No await since dequeue: include the just-selected entry, not the frame on the wire.
                    seen.queue = seen
                        .queue
                        .max(1 + rx.0.iter().map(mpsc::Receiver::len).sum::<usize>());
                    seen.delay
                };
                let Some(mut frame) = decide() else { continue };
                let now = Instant::now();
                {
                    let mut seen = w.log.lock().unwrap();
                    seen.frames.push(now);
                    assert!(seen.budget().used() <= 220);
                    if frame["type"] == "workspace.status" {
                        seen.register(&frame, frame["initial"] == true);
                    }
                }
                sleep(delay).await;
                if frame["type"] == "queue.ended" {
                    let run = serde_json::from_value::<Uuid>(frame["runId"].clone()).unwrap();
                    let id = serde_json::from_value::<Uuid>(frame["bindingId"].clone()).unwrap();
                    let slot = frame["slot"].as_u64().unwrap() as usize;
                    let mut seen = w.log.lock().unwrap();
                    let ack = seen.attempts.remove(&run).unwrap();
                    seen.transfers += 1;
                    let previous = seen.ledger.insert(run, (id, slot));
                    if let Some(old) = previous {
                        assert_eq!(old, (id, slot));
                    }
                    // Drop only the first receipt, never the data. Keep the channel open until timeout.
                    let lose = previous.is_none() && slot % 13 == 4;
                    tokio::spawn(async move {
                        sleep(if lose {
                            Times::default().answer + WAY
                        } else {
                            2 * WAY
                        })
                        .await;
                        if !lose {
                            let _ = ack.send(());
                        }
                    });
                }
                let mount = frame["type"] == "workspace.sync";
                if mount || frame["type"] == "workspace.heartbeat" {
                    frame["type"] = json!(if mount {
                        "workspace.synced"
                    } else {
                        "workspace.renewed"
                    });
                    for row in frame["items"].as_array_mut().unwrap() {
                        if !mount {
                            w.log.lock().unwrap().register(row, false);
                        }
                        row["code"] = json!("");
                    }
                    let b = w.batches.clone();
                    tokio::spawn(async move {
                        sleep(2 * WAY).await;
                        assert!(b.apply_part_ack(frame.to_string().as_bytes()));
                    });
                }
            }
        });
        c
    }

    // Dispatch is timed at the writer, not at admission. The peer takes another RTT to answer.
    async fn send(&self, turn: Turn, value: Value) {
        let (tx, rx) = oneshot::channel();
        assert!(
            self.tx
                .say(turn, move || {
                    tx.send(()).ok()?;
                    Some(value)
                })
                .await
        );
        rx.await.unwrap();
        let delay = self.log.lock().unwrap().delay;
        sleep(delay + 2 * WAY).await;
    }

    async fn project(self, id: Uuid, samples: Arc<Vec<Value>>, ready: oneshot::Sender<()>) {
        let mut turns = self.plan.turn(Ask::Opening(id)).await;
        let mut mount = samples[0]["items"][0].clone();
        mount["bindingId"] = json!(id);
        mount["requestId"] = json!(fresh_request());
        mount["workspacePath"] = json!(format!("file:///fixture/{id}"));
        let mut rows = AREAS.map(|area| {
            let mut row = samples[1]["items"][0].clone();
            row["bindingId"] = json!(id);
            row["workspacePath"] = mount["workspacePath"].clone();
            row["chatArea"] = json!(area);
            let target = &mount["targets"][usize::from(area == "parallel")];
            row["target"] = target["target"].clone();
            row["conversationId"] = target["conversationId"].clone();
            row
        });
        let ack = self
            .batches
            .submit(
                mount,
                Some(turns.part()),
                Instant::now(),
                Duration::from_secs(30),
                || true,
            )
            .await
            .unwrap();
        assert!(ack.code.is_empty());
        let status = |row: &Value| json!({"type":"workspace.status","initial":true,"bindingId":id,"chatArea":row["chatArea"]});
        tokio::join!(
            self.send(turns.part(), status(&rows[0])),
            self.send(turns, status(&rows[1]))
        );
        ready.send(()).unwrap();
        loop {
            let by = Instant::now() + WINDOW + WINDOW / 2;
            sleep(WINDOW / 2).await;
            for row in &mut rows {
                row["requestId"] = json!(fresh_request());
            }
            let beat = |row: Value| self.batches.submit(row, None, by, 2 * LIMIT, || true);
            let (a, b) = tokio::join!(beat(rows[0].clone()), beat(rows[1].clone()));
            assert!(a.unwrap().code.is_empty() && b.unwrap().code.is_empty());
        }
    }

    async fn mount(&self, ids: &[Uuid], workers: &mut JoinSet<()>) {
        let rows: Arc<Vec<Value>> = Arc::new(
            serde_json::from_str(include_str!(
                "../../../../../tests/remote-owner/mount-batch-v1.json"
            ))
            .unwrap(),
        );
        let mut acks = Vec::new();
        for id in ids {
            let (tx, rx) = oneshot::channel();
            workers.spawn(self.clone().project(*id, rows.clone(), tx));
            acks.push(rx);
        }
        for ack in acks {
            ack.await.unwrap();
        }
    }

    async fn controls(&self) {
        for _ in 0..20 {
            sleep(800 * MS).await;
            let start = Instant::now();
            self.send(
                self.plan.turn(Ask::Control).await,
                json!({"type":"queue.reply","op":"stop"}),
            )
            .await;
            self.log.lock().unwrap().stops.push(start.elapsed());
        }
    }

    async fn changes(&self, ids: &[Uuid], slow: bool) {
        let mut tasks = JoinSet::new();
        for (i, id) in ids.iter().enumerate() {
            for area in AREAS {
                let c = self.clone();
                let id = *id;
                tasks.spawn(async move {
                    let times = if slow && i == 0 && area == "main" {
                        24
                    } else {
                        1
                    };
                    for _ in 0..times {
                        let turn = c.plan.turn(Ask::News(id)).await;
                        c.send(
                            turn,
                            json!({"type":"workspace.status","bindingId":id,"chatArea":area}),
                        )
                        .await;
                    }
                });
            }
        }
        while let Some(done) = tasks.join_next().await {
            done.unwrap();
        }
    }

    async fn drain(&self, ids: &[Uuid]) {
        let mut tasks = JoinSet::new();
        let mut expected = HashMap::new();
        for i in 0..300 {
            let c = self.clone();
            let id = ids[i % ids.len()];
            let run = Uuid::new_v4();
            assert!(expected.insert(run, (id, i)).is_none());
            tasks.spawn(async move {
                loop {
                    let due = c.plan.due(id, run);
                    if due > Instant::now() {
                        tokio::time::sleep_until(due).await;
                    }
                    let turn = c.plan.turn(Ask::Result(id)).await.about(run);
                    let (tx, rx) = oneshot::channel();
                    let (ack, saved) = oneshot::channel();
                    assert!(c.log.lock().unwrap().attempts.insert(run, ack).is_none());
                    assert!(
                        c.tx.say(turn, move || {
                            tx.send(Instant::now()).ok()?;
                            Some(json!({"type":"queue.ended","runId":run,"bindingId":id,"slot":i}))
                        })
                        .await
                    );
                    let sent = rx.await.unwrap();
                    if let Ok(result) =
                        tokio::time::timeout_at(sent + Times::default().answer, saved).await
                    {
                        result.unwrap();
                        c.plan.settled(run);
                        break;
                    }
                    c.log.lock().unwrap().timeouts += 1;
                }
            });
        }
        while let Some(done) = tasks.join_next().await {
            done.unwrap();
        }
        let seen = self.log.lock().unwrap();
        assert_eq!(seen.ledger, expected);
        assert_eq!((seen.timeouts, seen.transfers), (23, 323));
    }
}

async fn exercise(n: usize) {
    let ids: Vec<_> = (0..n).map(|_| Uuid::new_v4()).collect();
    let plan = Arc::new(Scheduler::default());
    let log: Record = Arc::default();
    log.lock().unwrap().delay = MS;
    let driver = plan.clone();
    let scheduler = tokio::spawn(async move { driver.run().await });
    let mut workers = JoinSet::new();
    let mut c = Channel::open(&plan, &log, &mut workers);
    let start = || log.lock().unwrap().begin();
    let end = |case: &str, at| log.lock().unwrap().report(n, case, at);
    let at = start();
    c.mount(&ids, &mut workers).await;
    end("cold", at);
    // Normal phases are independent. Keep the same login and let earlier turns age out
    // rather than resetting any counters. Measure deliberate saturation separately.
    let cooldown = Times::default().window + LIMIT;
    sleep(cooldown).await;
    let at = start();
    sleep(10 * WINDOW).await;
    end("idle", at);
    let at = start();
    c.controls().await;
    end("baseline", at);
    for slow in [false, true] {
        sleep(cooldown).await;
        let at = start();
        if slow {
            log.lock().unwrap().delay = 180 * MS;
        }
        tokio::join!(c.changes(&ids, slow), c.controls());
        log.lock().unwrap().delay = MS;
        sleep(WINDOW / 2 + LIMIT).await;
        end(if slow { "slow" } else { "burst" }, at);
    }
    // Break a busy connection; the hello must not give it a new rolling allowance.
    c.changes(&ids, false).await;
    let at = start();
    workers.shutdown().await;
    sleep(2000 * MS).await;
    c = Channel::open(&plan, &log, &mut workers);
    c.mount(&ids, &mut workers).await;
    println!("R72 restored {n} {}", at.0.elapsed().as_millis());
    c.controls().await;
    sleep(WINDOW / 2 + LIMIT).await;
    end("reconnect", at);
    sleep(cooldown).await;
    let at = start();
    tokio::join!(c.drain(&ids), c.controls());
    end("backlog", at);
    sleep(cooldown).await;
    let at = start();
    for _ in 0..3 {
        c.controls().await;
    }
    end("overload", at);
    workers.shutdown().await;
    scheduler.abort();
}

async fn checked(n: usize) {
    timeout(120 * WINDOW, exercise(n))
        .await
        .expect("load did not settle");
}

#[tokio::test(start_paused = true)]
async fn dual_area_scale_1() {
    checked(1).await;
}
#[tokio::test(start_paused = true)]
async fn dual_area_scale_10() {
    checked(10).await;
}
#[tokio::test(start_paused = true)]
async fn dual_area_scale_50() {
    checked(50).await;
}
#[tokio::test(start_paused = true)]
async fn dual_area_scale_100() {
    checked(100).await;
}
