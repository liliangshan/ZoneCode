//! The built-in wake-up tools. Names, arguments and rules are those of the VS Code extension.
//! This module only checks and describes. The store keeps the list and the runtime sends the message.
use crate::storage::{Area, Wakeup, WakeupReceipt, local_offset};
use serde_json::{Value, json};
use std::fmt::Write;
use time::{Date, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};
use uuid::Uuid;

#[cfg(test)]
mod tests;

pub(crate) const SERVER: &str = "llsccaiWakeup";
pub(crate) const PREFIX: &str = "mcp__llsccaiWakeup__";
pub(crate) const SCHEDULE: &str = "lls-ccai-schedule-wakeup";
pub(crate) const LIST: &str = "lls-ccai-list-wakeups";
pub(crate) const CANCEL: &str = "lls-ccai-cancel-wakeup";
/// The CLI's own timers only run inside an answer, so here they would never go off.
pub(crate) const REPLACED: &str = "ScheduleWakeup,CronCreate,CronDelete,CronList";

const PROMPT_LIMIT: usize = 64 * 1024;
const REASON_LIMIT: usize = 1000;
const REPEAT_LIMIT: u64 = 1_000_000;
/// Ten years.
const SECONDS_LIMIT: f64 = 315_360_000.0;
/// What a model needs from reading the clock to the call.
const LATE_MS: i64 = 60_000;

type Result<T> = std::result::Result<T, String>;

pub(crate) fn tool(name: &str) -> Option<&str> {
    name.strip_prefix(PREFIX)
        .filter(|tool| [SCHEDULE, LIST, CANCEL].contains(tool))
}

pub(crate) fn definitions() -> Value {
    let row = |name: &str, description: &str, properties: Value, required: Value| {
        json!({"name":name,"description":description,
            "annotations":{"readOnlyHint":name==LIST,"destructiveHint":false,"idempotentHint":name!=SCHEDULE,"openWorldHint":false},
            "inputSchema":{"type":"object","additionalProperties":false,"properties":properties,"required":required}})
    };
    json!([
        row(
            SCHEDULE,
            "Schedule a wake-up. At the specified time ZoneCode sends `prompt` into this conversation as a user message, exactly as if the user had typed and sent it. Provide either `delaySeconds` (relative) or `at` (absolute ISO 8601 time). For a repeating wake-up set `repeatCount` (> 1) together with `intervalSeconds`. If a chat task is running then, the message waits in the queue. A repeating wake-up waits until its previous message has been handled. Wake-ups survive a restart, but only fire while ZoneCode is running and this conversation is open. A missed one is sent once as soon as that is the case again. End your answer after scheduling. Do not wait or poll.",
            json!({
                "prompt":{"type":"string","minLength":1,"description":"The message to send. Write it so that it can be understood without further context."},
                "delaySeconds":{"type":"number","exclusiveMinimum":0,"description":"Seconds from now until the wake-up."},
                "at":{"type":["string","null"],"description":"Absolute time in ISO 8601, such as 2026-01-31T09:00:00+08:00. Without an offset it is this computer's local time. Takes precedence over delaySeconds."},
                "repeatCount":{"type":"number","minimum":1,"description":"How often it fires in total. Defaults to 1."},
                "intervalSeconds":{"type":"number","exclusiveMinimum":0,"description":"Seconds between two rounds. Required when repeatCount is greater than 1."},
                "reason":{"type":"string","description":"Short note on why, shown in the list."}
            }),
            json!(["prompt"])
        ),
        row(
            LIST,
            "List the pending wake-ups of this project. With includeReceipts, list the rounds that were sent as well, without prompts and reasons.",
            json!({"includeReceipts":{"type":"boolean","description":"Also list the rounds that were already sent."}}),
            json!([])
        ),
        row(
            CANCEL,
            "Cancel a scheduled wake-up by the id returned from lls-ccai-schedule-wakeup. A message that is already in the chat queue stays there.",
            json!({"id":{"type":"string","minLength":1,"description":"The id of the wake-up."}}),
            json!(["id"])
        )
    ])
}

fn seconds(args: &Value, key: &str) -> Result<Option<i64>> {
    let value = &args[key];
    if value.is_null() {
        return Ok(None);
    }
    let ms = value
        .as_f64()
        .filter(|s| *s > 0.0 && *s <= SECONDS_LIMIT)
        .map(|s| (s * 1000.0) as i64)
        .filter(|ms| *ms > 0);
    ms.map(Some)
        .ok_or_else(|| format!("{key} must be a positive number of seconds, at most ten years."))
}

fn text(args: &Value, key: &str, limit: usize) -> Result<Option<String>> {
    let value = &args[key];
    if value.is_null() {
        return Ok(None);
    }
    let text = value
        .as_str()
        .ok_or_else(|| format!("{key} must be a string."))?
        .trim();
    if text.len() > limit {
        return Err(format!("{key} is longer than {limit} bytes."));
    }
    Ok((!text.is_empty()).then(|| text.to_owned()))
}

/// Check the arguments of a schedule call.
pub(crate) fn plan(args: &Value, target: (Uuid, Area, Uuid), now: i64) -> Result<Wakeup> {
    let prompt = text(args, "prompt", PROMPT_LIMIT)?.ok_or("prompt must not be empty.")?;
    let reason = text(args, "reason", REASON_LIMIT)?;
    let delay = seconds(args, "delaySeconds")?;
    let interval = seconds(args, "intervalSeconds")?;
    let remaining = match &args["repeatCount"] {
        Value::Null => 1,
        value => value
            .as_f64()
            .filter(|n| *n >= 1.0 && *n <= REPEAT_LIMIT as f64)
            .map(|n| n as u64)
            .ok_or_else(|| format!("repeatCount must be between 1 and {REPEAT_LIMIT}."))?,
    };
    if remaining > 1 && interval.is_none() {
        return Err("intervalSeconds is required when repeatCount is greater than 1.".into());
    }
    let fire_at = match (text(args, "at", 64)?, delay) {
        (Some(at), _) => {
            let at = moment(&at)
                .ok_or("at must be an ISO 8601 time such as 2026-01-31T09:00:00+08:00.")?;
            if at < now - LATE_MS {
                return Err(format!("at is in the past. It is now {}.", show(now)));
            }
            if at > now + (SECONDS_LIMIT * 1000.0) as i64 {
                return Err("at must be within the next ten years.".into());
            }
            at.max(now)
        }
        (None, Some(delay)) => now + delay,
        (None, None) => return Err("Provide delaySeconds or at.".into()),
    };
    let (project_id, chat_area, conversation_id) = target;
    Ok(Wakeup {
        id: Uuid::new_v4(),
        project_id,
        chat_area,
        conversation_id,
        prompt,
        reason,
        created_at: now,
        fire_at,
        round: 1,
        remaining,
        interval_ms: interval.filter(|_| remaining > 1),
    })
}

/// The date and time of day, with an optional offset. None for anything else.
fn moment(value: &str) -> Option<i64> {
    let (date, rest) = value.split_once(['T', 't', ' '])?;
    let (clock, offset) = match rest.find(['Z', 'z', '+', '-']) {
        Some(at) => (rest[..at].trim_end(), Some(&rest[at..])),
        None => (rest, None),
    };
    let digits = |part: &str, len: usize| {
        (part.len() == len && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<i32>().ok())
            .flatten()
    };
    let small = |part: &str| digits(part, 2).map(|n| n as u8);
    let mut parts = date.split('-');
    let day = Date::from_calendar_date(
        digits(parts.next()?, 4)?,
        Month::try_from(small(parts.next()?)?).ok()?,
        small(parts.next()?)?,
    )
    .ok()?;
    if parts.next().is_some() {
        return None;
    }
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, "0"));
    if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut parts = clock.split(':');
    let (hour, minute) = (small(parts.next()?)?, small(parts.next()?)?);
    let second = parts.next().map_or(Some(0), small)?;
    if parts.next().is_some() {
        return None;
    }
    let naive = PrimitiveDateTime::new(day, Time::from_hms(hour, minute, second).ok()?)
        .assume_utc()
        .unix_timestamp();
    let offset = match offset {
        Some("Z" | "z") => 0,
        Some(offset) => {
            let (hours, minutes) = match offset[1..].split_once(':') {
                Some(pair) => pair,
                None if offset.len() == 5 => (offset.get(1..3)?, offset.get(3..)?),
                None => (&offset[1..], "00"),
            };
            let (hours, minutes) = (small(hours)?, small(minutes)?);
            if hours > 14 || minutes > 59 {
                return None;
            }
            let total = i64::from(hours) * 3600 + i64::from(minutes) * 60;
            if offset.starts_with('-') {
                -total
            } else {
                total
            }
        }
        // Twice, because the first guess can fall on the other side of a clock change.
        None => local_offset(naive - local_offset(naive)),
    };
    Some((naive - offset) * 1000)
}

/// Local time with its offset, so that it can be read back as it is.
pub(crate) fn show(ms: i64) -> String {
    let at = ms.div_euclid(1000);
    let offset = UtcOffset::from_whole_seconds(local_offset(at) as i32).unwrap_or(UtcOffset::UTC);
    let Ok(at) = OffsetDateTime::from_unix_timestamp(at) else {
        return ms.to_string();
    };
    let at = at.to_offset(offset);
    let minutes = offset.whole_minutes();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        if minutes < 0 { '-' } else { '+' },
        minutes.abs() / 60,
        minutes.abs() % 60,
    )
}

pub(crate) fn scheduled(job: &Wakeup, now: i64) -> String {
    let mut text = format!(
        "Wakeup scheduled: id={}, fireAt={}, in {}s.",
        job.id,
        show(job.fire_at),
        (job.fire_at - now + 999) / 1000
    );
    if let Some(ms) = job.interval_ms {
        let _ = write!(
            text,
            " Repeats {} times every {}s.",
            job.remaining,
            ms as f64 / 1000.0
        );
    }
    let _ = write!(
        text,
        " Cancel with {PREFIX}{CANCEL} {{\"id\":\"{}\"}}.",
        job.id
    );
    text
}

pub(crate) fn listed(
    mut jobs: Vec<Wakeup>,
    receipts: Option<Vec<WakeupReceipt>>,
    here: Uuid,
    now: i64,
) -> String {
    jobs.sort_by_key(|job| job.fire_at);
    let mut text = if jobs.is_empty() {
        "No scheduled wakeups.".to_owned()
    } else {
        format!("{} scheduled wakeup(s), now {}:", jobs.len(), show(now))
    };
    for job in &jobs {
        let _ = write!(
            text,
            "\n- id={} fireAt={} round={}",
            job.id,
            show(job.fire_at),
            job.round
        );
        if let Some(ms) = job.interval_ms {
            let _ = write!(
                text,
                " remaining={} every {}s",
                job.remaining,
                ms as f64 / 1000.0
            );
        }
        if job.conversation_id != here {
            text.push_str(" (another conversation, sent when it is open)");
        } else if job.fire_at < now {
            text.push_str(" (due, waiting for the chat)");
        }
        if receipts.is_none() {
            let mut prompt: String = job.prompt.chars().take(80).collect();
            if prompt.len() < job.prompt.len() {
                prompt.push('…');
            }
            let _ = write!(text, " prompt={prompt:?}");
            if let Some(reason) = &job.reason {
                let _ = write!(text, " reason={reason:?}");
            }
        }
    }
    for row in receipts.iter().flatten() {
        let _ = write!(
            text,
            "\n- sent: id={} round={} fireAt={} sentAt={}",
            row.id,
            row.round,
            show(row.fire_at),
            show(row.sent_at)
        );
    }
    text
}

/// English, simplified and traditional Chinese, Japanese, Korean, French and German, as in the tray menu.
/// The heading, "one time", "round N, M left" and the note on stopping it.
const COPY: [[&str; 4]; 7] = [
    [
        "Wake-up",
        "one time",
        "round {n}, {m} left",
        "To stop it, call",
    ],
    [
        "定时唤醒",
        "一次性触发",
        "第 {n} 次触发，剩余 {m} 次",
        "如需停止，调用",
    ],
    [
        "定時喚醒",
        "一次性觸發",
        "第 {n} 次觸發，剩餘 {m} 次",
        "如需停止，呼叫",
    ],
    [
        "ウェイクアップ",
        "1 回のみ",
        "{n} 回目、残り {m} 回",
        "停止するには次を呼び出す：",
    ],
    [
        "예약 알림",
        "1회",
        "{n}번째, {m}번 남음",
        "중지하려면 호출:",
    ],
    [
        "Réveil",
        "une seule fois",
        "passage {n}, {m} restants",
        "Pour l’arrêter, appeler",
    ],
    [
        "Wecker",
        "einmalig",
        "Runde {n}, noch {m}",
        "Zum Beenden aufrufen:",
    ],
];

/// The user message. It names its origin, so that nobody takes it for something the user typed.
pub(crate) fn message(job: &Wakeup, language: usize) -> String {
    let [title, once, rounds, stop] = COPY[language.min(COPY.len() - 1)];
    let left = job.remaining - 1;
    if job.round == 1 && left == 0 {
        return format!("[{title} id={}｜{once}]\n\n{}", job.id, job.prompt);
    }
    let round = rounds
        .replace("{n}", &job.round.to_string())
        .replace("{m}", &left.to_string());
    let mut text = format!("[{title} id={}｜{round}]\n", job.id);
    if left > 0 {
        let _ = writeln!(text, "{stop} {PREFIX}{CANCEL} {{\"id\":\"{}\"}}", job.id);
    }
    text.push('\n');
    text.push_str(&job.prompt);
    text
}
