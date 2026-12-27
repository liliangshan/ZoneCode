//! One bounded collector per negotiated connection. No catalog or permission lives here.
//! Each sender keeps its registration and can disappear independently of all its neighbours.
use super::{
    protocol::{fields, fresh_request},
    scheduler::{Ask, Scheduler, Turn},
    transport::Exit,
};
use crate::runtime::shared::Until;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::{Instant, sleep, timeout},
};

#[cfg(test)]
mod tests;

const MAX_BYTES: usize = 128 << 10;
const MAX_AREAS: usize = 50;
const MAX_PARTS: usize = 128;
const IN_FLIGHT: usize = 4;
const WINDOW: Duration = Duration::from_millis(15);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mount,
    Renew,
}
impl Kind {
    fn request(self) -> &'static str {
        match self {
            Self::Mount => "workspace.sync",
            Self::Renew => "workspace.heartbeat",
        }
    }
    fn answer(self) -> &'static str {
        match self {
            Self::Mount => "workspace.synced",
            Self::Renew => "workspace.renewed",
        }
    }
}

pub(super) struct Confirmed {
    pub code: String,
    pub at: Instant,
    pub until: Until,
}

struct Member {
    item: Value,
    valid: Box<dyn Fn() -> bool + Send>,
    done: oneshot::Sender<Confirmed>,
    // Mount callers already reserved a frame and two status frames. Spare turns
    // go back to the scheduler. Renewals share one reservation per part.
    opening: Option<Turn>,
    by: Instant,
    within: Duration,
}
impl Member {
    fn live(&self) -> bool {
        !self.done.is_closed() && (self.valid)()
    }
    fn id(&self) -> &str {
        self.item["requestId"].as_str().expect("local request")
    }
}

struct SyncPlan {
    kind: Kind,
    parts: Vec<Vec<Member>>,
}

// In addition to the wire bytes, reserve the largest echoed code and Go's extra
// escaping. An item is never cut in two to make it fit.
fn size(value: &Value) -> usize {
    let raw = value.to_string();
    raw.len()
        + 5 * raw.matches(['&', '<', '>']).count()
        + 3 * raw.matches(['\u{2028}', '\u{2029}']).count()
        + 80
}

impl SyncPlan {
    fn from_authorized(kind: Kind, mut members: Vec<Member>) -> Self {
        members.retain(Member::live);
        members.sort_by(|a, b| {
            a.item["bindingId"]
                .as_str()
                .cmp(&b.item["bindingId"].as_str())
        });
        Self {
            kind,
            parts: Self::pack_parts(kind, members),
        }
    }

    fn pack_parts(kind: Kind, members: Vec<Member>) -> Vec<Vec<Member>> {
        let mut parts = Vec::new();
        let mut part = Vec::new();
        // One header, including two UUIDs and the maximum epoch.
        let (mut bytes, mut areas) = (512, 0);
        let mut iter = members.into_iter().peekable();
        while let Some(first) = iter.next() {
            let mut group = vec![first];
            if kind == Kind::Renew
                && iter
                    .peek()
                    .is_some_and(|m| m.item["bindingId"] == group[0].item["bindingId"])
            {
                group.push(iter.next().unwrap());
            }
            let cost: usize = group.iter().map(|m| size(&m.item)).sum();
            let count = if kind == Kind::Mount { 2 } else { group.len() };
            if cost + 512 > MAX_BYTES
                || kind == Kind::Mount && group[0].item.to_string().len() > 24 << 10
            {
                for m in group {
                    let _ = m.done.send(Confirmed {
                        code: "FRAME_TOO_LARGE".into(),
                        at: Instant::now(),
                        until: Until::after(Duration::ZERO),
                    });
                }
                continue;
            }
            if bytes + cost > MAX_BYTES || areas + count > MAX_AREAS {
                parts.push(std::mem::take(&mut part));
                if parts.len() == MAX_PARTS {
                    break;
                }
                (bytes, areas) = (512, 0);
            }
            bytes += cost;
            areas += count;
            part.extend(group);
        }
        if !part.is_empty() {
            parts.push(part);
        }
        parts
    }
}

// Correlation exists only between the writer's final check and one matching ACK.
struct Tracked {
    header: Value,
    members: Vec<Member>,
    at: Instant,
    until: Until,
    completed: oneshot::Sender<()>,
}
type Pending = Arc<Mutex<HashMap<String, Tracked>>>;

pub(super) struct Batches {
    send: mpsc::Sender<Member>,
    receive: Mutex<Option<mpsc::Receiver<Member>>>,
    pending: Pending,
}
impl Default for Batches {
    fn default() -> Self {
        let (send, receive) = mpsc::channel(1024);
        Self {
            send,
            receive: Mutex::new(Some(receive)),
            pending: Default::default(),
        }
    }
}

impl Batches {
    pub async fn submit(
        &self,
        item: Value,
        opening: Option<Turn>,
        by: Instant,
        within: Duration,
        valid: impl Fn() -> bool + Send + 'static,
    ) -> Option<Confirmed> {
        let (done, wait) = oneshot::channel();
        self.send
            .send(Member {
                item,
                opening,
                by,
                within,
                valid: Box::new(valid),
                done,
            })
            .await
            .ok()?;
        wait.await.ok()
    }

    pub fn clear(&self) {
        self.pending.lock().unwrap().clear();
    }

    /// Never hold a collector lock while waiting for a turn or a socket. Expiry
    /// of one part only drops the senders for that part. The projects retry.
    pub async fn run(&self, epoch: &str, plan: &Arc<Scheduler>, exit: Exit) -> Infallible {
        let mut receive = self
            .receive
            .lock()
            .unwrap()
            .take()
            .expect("one collector per connection");
        let mut work = futures_util::stream::FuturesUnordered::new();
        loop {
            let first = tokio::select! {
                Some(member) = receive.recv(), if work.len()<IN_FLIGHT => member,
                Some(()) = work.next(), if !work.is_empty() => continue,
            };
            sleep(WINDOW).await;
            let mut group = vec![first];
            while group.len() < 1024
                && let Ok(member) = receive.try_recv()
            {
                group.push(member);
            }
            let (mounts, renewals) = group.into_iter().partition(|m| m.opening.is_some());
            for group in [
                SyncPlan::from_authorized(Kind::Renew, renewals),
                SyncPlan::from_authorized(Kind::Mount, mounts),
            ] {
                let sync_id = fresh_request();
                let total = group.parts.len();
                for (index, part) in group.parts.into_iter().enumerate() {
                    while work.len() >= IN_FLIGHT {
                        work.next().await;
                    }
                    let header = json!({"type":group.kind.request(),"syncId":sync_id,"epoch":epoch,"requestId":fresh_request(),"part":index+1,"parts":total});
                    work.push(self.track_part(plan, &exit, header, part));
                }
            }
        }
    }

    async fn track_part(
        &self,
        plan: &Arc<Scheduler>,
        exit: &Exit,
        mut header: Value,
        mut members: Vec<Member>,
    ) {
        let id = header["requestId"].as_str().unwrap().to_owned();
        let by = members.iter().map(|m| m.by).min().unwrap();
        let within = members[0].within;
        let turn = match members[0].opening.take() {
            Some(turn) => {
                for m in &mut members {
                    m.opening = None;
                }
                turn
            }
            None => plan.turn(Ask::Registration(by)).await,
        };
        let pending = self.pending.clone();
        let (completed, wait) = oneshot::channel();
        let (sent, written) = oneshot::channel();
        let key = id.clone();
        let decide = move || {
            members.retain(Member::live);
            if members.is_empty() || sent.is_closed() {
                return None;
            }
            let mut frame = header.clone();
            frame["items"] = Value::Array(members.iter().map(|m| m.item.clone()).collect());
            if frame.to_string().len() > MAX_BYTES {
                return None;
            }
            header["type"] = json!(if frame["type"] == Kind::Mount.request() {
                Kind::Mount.answer()
            } else {
                Kind::Renew.answer()
            });
            let at = Instant::now();
            let until = Until::after(super::registration::FRESH);
            let mut active = pending.lock().ok()?;
            sent.send(()).ok()?;
            active.insert(
                key,
                Tracked {
                    header,
                    members,
                    at,
                    until,
                    completed,
                },
            );
            Some(frame)
        };
        if exit.say(turn, decide).await && written.await.is_ok() {
            let _ = timeout(within, wait).await;
            self.pending.lock().unwrap().remove(&id);
        }
    }

    /// Compare the exact object that left this socket, not just its binding or
    /// position. A duplicate, missing or altered row cannot confirm that member.
    pub fn apply_part_ack(&self, raw: &[u8]) -> bool {
        if raw.len() > MAX_BYTES || self.pending.lock().unwrap().is_empty() {
            return false;
        }
        let Ok(mut header) = fields(raw) else {
            return false;
        };
        if !matches!(
            header.get("type").and_then(Value::as_str),
            Some("workspace.synced" | "workspace.renewed")
        ) {
            return false;
        }
        let Some(Value::Array(items)) = header.remove("items") else {
            return true;
        };
        let Some(id) = header.get("requestId").and_then(Value::as_str) else {
            return true;
        };
        let tracked = {
            let mut pending = self.pending.lock().unwrap();
            let Some(t) = pending.get(id) else {
                return true;
            };
            if t.header.as_object() != Some(&header) || items.len() > t.members.len() {
                return true;
            }
            pending.remove(id).unwrap()
        };
        if tracked.until.past() {
            return true;
        }
        for m in tracked.members {
            let mut rows = items.iter().filter(|row| row["requestId"] == m.id());
            let Some(Value::Object(row)) = rows.next() else {
                continue;
            };
            if rows.next().is_some() || !m.live() || tracked.at.elapsed() >= m.within {
                continue;
            }
            let mut row = row.clone();
            let Some(Value::String(code)) = row.remove("code") else {
                continue;
            };
            if code.len() > 64 || m.item.as_object() != Some(&row) {
                continue;
            }
            let _ = m.done.send(Confirmed {
                code,
                at: tracked.at,
                until: tracked.until,
            });
        }
        let _ = tracked.completed.send(());
        true
    }
}
