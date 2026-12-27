//! The CLI's own conversation files, read only to decide whether a start can go on from one.
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Messages of one file. A line cut off by a crash is skipped, as the CLI does.
fn messages(file: &Path) -> impl Iterator<Item = Value> + use<> {
    let file = File::open(file).ok();
    file.into_iter()
        .flat_map(|file| BufReader::new(file).split(b'\n').map_while(Result::ok))
        .filter_map(|line| serde_json::from_slice::<Value>(&line).ok())
        .filter(|row| matches!(row["type"].as_str(), Some("user" | "assistant")))
}

fn files(profile: &Path) -> Vec<PathBuf> {
    let rows = |path: &Path| std::fs::read_dir(path).into_iter().flatten().flatten();
    // A link is not followed: file_type describes the entry itself.
    rows(&profile.join("projects"))
        .filter(|row| row.file_type().is_ok_and(|kind| kind.is_dir()))
        .flat_map(|folder| rows(&folder.path()).collect::<Vec<_>>())
        .filter(|row| row.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|row| row.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "jsonl"))
        .collect()
}

/// The CLI looks for a conversation only under the folder in which it was held.
fn held_in(row: &Value, cwd: &Path) -> bool {
    row["cwd"]
        .as_str()
        .is_some_and(|path| Path::new(path) == cwd)
}

pub(super) fn readable(profile: &Path, cwd: &Path, session: Uuid) -> bool {
    let name = format!("{session}.jsonl");
    files(profile)
        .iter()
        .filter(|path| path.file_name().is_some_and(|file| *file == *name))
        .any(|path| messages(path).any(|row| held_in(&row, cwd)))
}

/// The task sent last, whether or not it has a result.
pub(super) fn latest_execution(queue: &crate::storage::Queue) -> Option<Uuid> {
    let rows = queue.items.first().into_iter();
    rows.chain(queue.results.iter().rev())
        .find_map(|row| row["executionId"].as_str())
        .and_then(|id| Uuid::parse_str(id).ok())
}

/// ZoneCode sends every message with the ID of its execution, and the CLI keeps it. So this is
/// the conversation of that very task, not a guess by date.
pub(super) fn with_execution(profile: &Path, cwd: &Path, execution: Uuid) -> Option<Uuid> {
    let id = execution.to_string();
    files(profile).iter().find_map(|path| {
        let session = Uuid::parse_str(path.file_stem()?.to_str()?).ok()?;
        messages(path)
            .any(|row| row["type"] == "user" && row["uuid"] == *id && held_in(&row, cwd))
            .then_some(session)
    })
}
