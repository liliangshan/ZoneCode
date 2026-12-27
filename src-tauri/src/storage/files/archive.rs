//! `.LLSOAI/zonecode/` in an open project: the latest request of each chat, a copy from before each
//! compaction, and every failed request. The files stay on this computer. Credentials are taken out first.
use super::{Folder, Issue, Result, Store, clock, private::NAME, redact};
use serde_json::{Value, json};
use std::io::Write;
use time::{Date, Month, PrimitiveDateTime};
use uuid::Uuid;

const BASE: &str = "zonecode";
const STAGE: &str = ".zonecode-archive-";
/// Days kept, including today.
const DAYS: i32 = 7;
/// Failures kept for one chat and day.
const FAILURES: usize = 50;
const NOBODY: &str = "no-session";

pub(crate) enum Record {
    /// Replaces the one of the same day.
    Latest(Value),
    /// The request that asks for a summary still has the whole conversation.
    Compact(Value),
    /// The details are a file of their own, small enough to hand to the chat.
    Failed {
        /// An HTTP status or a word such as `network`.
        label: String,
        detail: Value,
        request: Option<Value>,
    },
}

/// Whether this names something inside the archive. The user can look at the names, but not open a file.
pub(super) fn holds(names: &[&str]) -> bool {
    names
        .windows(2)
        .any(|pair| super::private::named(pair[0]) && pair[1].eq_ignore_ascii_case(BASE))
}

fn day(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// Only names that `day` creates.
fn parse(name: &str) -> Option<Date> {
    let mut parts = name.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = Month::try_from(parts.next()?.parse::<u8>().ok()?).ok()?;
    let date = Date::from_calendar_date(year, month, parts.next()?.parse().ok()?).ok()?;
    (day(date) == name).then_some(date)
}

fn clock_name(now: PrimitiveDateTime) -> String {
    let (hour, minute, second, milli) = now.time().as_hms_milli();
    format!("{hour:02}-{minute:02}-{second:02}-{milli:03}")
}

/// A name that this module gives to a file, so that nothing else is ever deleted.
fn own(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        // Finder leaves its own file in a folder that was shown there.
        return name.starts_with(STAGE) || name == ".DS_Store";
    };
    let time = stem.strip_prefix("compact-").unwrap_or(stem).as_bytes();
    stem == "latest"
        || time.len() >= 12
            && time[..12].iter().enumerate().all(|(i, c)| match i {
                2 | 5 | 8 => *c == b'-',
                _ => c.is_ascii_digit(),
            })
}

/// Complete before it gets its name. A copy is not worth waiting for the disk, so it is not flushed.
fn put(dir: &Folder, name: &str, data: &[u8]) -> Result<()> {
    // Never replace something that is not a plain file.
    dir.file(name)?;
    let stage = format!("{STAGE}{}", Uuid::new_v4());
    let mut file = dir.create(&stage)?;
    let written = file.write_all(data);
    drop(file);
    if written.is_err() || dir.replace(&stage, name).is_err() {
        let _ = dir.discard(&stage);
        return Err(Issue::Unavailable);
    }
    Ok(())
}

fn bytes(mut value: Value) -> Vec<u8> {
    redact::json(&mut value);
    let mut data = if value.get("input").is_some() && value.get("model").is_some() {
        serde_json::to_vec_pretty(&crate::providers::ModelFirst(&value))
    } else {
        serde_json::to_vec_pretty(&value)
    }
    .unwrap_or_default();
    data.push(b'\n');
    data
}

/// Delete the days before `first`, but only what this module wrote. Anything else keeps its folders.
fn prune(root: &std::path::Path, first: Date) -> Result<()> {
    for kind in ["chat", "error"] {
        let Ok(kinds) = Folder::open(root, &[NAME, BASE, kind]) else {
            continue;
        };
        let old = |name: &str| parse(name).is_some_and(|date| date < first);
        for date in kinds
            .entries()?
            .iter()
            .filter(|e| e.directory && old(&e.name))
        {
            let days = Folder::open(root, &[NAME, BASE, kind, &date.name])?;
            for chat in &days.entries()? {
                if !chat.directory {
                    if own(&chat.name) {
                        days.discard(&chat.name)?;
                    }
                    continue;
                }
                if chat.name != NOBODY && Uuid::try_parse(&chat.name).is_err() {
                    continue;
                }
                let chats = Folder::open(root, &[NAME, BASE, kind, &date.name, &chat.name])?;
                for file in chats
                    .entries()?
                    .iter()
                    .filter(|e| !e.directory && own(&e.name))
                {
                    chats.discard(&file.name)?;
                }
                drop(chats);
                let _ = days.remove_child(&chat.name);
            }
            drop(days);
            let _ = kinds.remove_child(&date.name);
        }
    }
    Ok(())
}

/// Make room for one more failure by deleting the oldest. A name starts with its time.
fn trim(dir: &Folder) -> Result<()> {
    let mut names: Vec<_> = dir.entries()?.into_iter().map(|entry| entry.name).collect();
    names.retain(|name| own(name) && !name.ends_with(".request.json") && name.ends_with(".json"));
    names.sort();
    let extra = (names.len() + 1).saturating_sub(FAILURES);
    for name in &names[..extra] {
        let request = name.replace(".json", ".request.json");
        if dir.file(&request)?.is_some() {
            dir.discard(&request)?;
        }
        dir.discard(name)?;
    }
    Ok(())
}

impl Store {
    /// Keep a copy for the user. It never decides whether a request goes out or how it ends.
    pub(crate) fn archive(&self, id: Uuid, session: Option<Uuid>, record: Record) -> Result<()> {
        self.archive_at(id, session, record, clock::now())
    }

    pub(super) fn archive_at(
        &self,
        id: Uuid,
        session: Option<Uuid>,
        record: Record,
        now: PrimitiveDateTime,
    ) -> Result<()> {
        let time = clock_name(now);
        let (kind, files) = match record {
            Record::Latest(request) => ("chat", vec![("latest.json".to_owned(), bytes(request))]),
            Record::Compact(request) => (
                "chat",
                vec![(format!("compact-{time}.json"), bytes(request))],
            ),
            Record::Failed {
                label,
                mut detail,
                request,
            } => {
                // Two failures in the same millisecond are still two failures.
                let tag = &Uuid::new_v4().simple().to_string()[..4];
                let stem = format!("{time}-{label}-{tag}");
                let clock = time[..8].replace('-', ":");
                detail["time"] = format!("{} {clock}.{}", day(now.date()), &time[9..]).into();
                detail["request"] = Value::Null;
                let mut files = Vec::new();
                if let Some(request) = request {
                    let name = format!("{stem}.request.json");
                    detail["request"] = json!(name);
                    files.push((name, bytes(request)));
                }
                files.push((format!("{stem}.json"), bytes(detail)));
                ("error", files)
            }
        };
        let date = day(now.date());
        let chat = session.map_or(NOBODY.to_owned(), |id| id.to_string());
        self.inspect(id, |root| {
            let path = [NAME, BASE, kind, &date, &chat];
            let first = Folder::open(root, &path[..4]).is_err();
            for depth in 0..path.len() {
                let dir = Folder::open(root, &path[..depth])?;
                if depth == 2 && dir.file(".gitignore")?.is_none() {
                    // Never committed, whatever the project's own rules are.
                    put(&dir, ".gitignore", b"*\n")?;
                }
                if Folder::open(root, &path[..=depth]).is_err() {
                    dir.ensure_child(path[depth])?;
                }
            }
            if first {
                // Old copies that cannot be deleted do not stop new ones.
                let start = now.date() - time::Duration::days(i64::from(DAYS - 1));
                let _ = prune(root, start);
            }
            let dir = Folder::open(root, &path)?;
            if kind == "error" {
                trim(&dir)?;
            }
            files
                .iter()
                .try_for_each(|(name, data)| put(&dir, name, data))
        })
    }
}
