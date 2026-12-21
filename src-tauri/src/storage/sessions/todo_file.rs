//! The counter contains no todo text. Reserve a new series before replacing
//! damaged content: an interrupted reservation may skip a number, never reuse one.
use super::*;
use crate::runtime::NativeTodos;
use serde_json::Value;

pub(super) enum Prior {
    Missing,
    Older(u64),
    Current(NativeTodos),
    Damaged,
}

// Parse the outer schema and ownership separately, rejecting duplicate keys
// even if the body cannot be decoded. Unknown owners must never be repaired.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Envelope {
    schema_version: u64,
    snapshot: Scope,
    #[serde(rename = "proof", default)]
    _proof: Option<serde::de::IgnoredAny>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scope {
    format: u64,
    project_id: Uuid,
    queue_id: Uuid,
    context_generation: u64,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Counter {
    schema_version: u32,
    project_id: Uuid,
    queue_id: Uuid,
    rebuild: u64,
    proof: String,
}
fn counter(dir: &Path, project: Uuid, queue: Uuid) -> Result<u64> {
    let path = dir.join("native-todos-counter.json");
    if !exists(&path, false)? {
        return Ok(0);
    }
    if fs::metadata(&path)?.len() > 1024 {
        return Err(Error::InvalidData);
    }
    let n: Counter = read(&path)?;
    if n.queue_id != queue
        || n.project_id != project
        || !(1..=9_007_199_254_740_991).contains(&n.rebuild)
        || n.proof != digest(format!("{project}:{queue}:{}", n.rebuild).as_bytes())
    {
        return Err(Error::InvalidReference);
    }
    Ok(n.rebuild)
}
pub(super) fn reserve(dir: &Path, project: Uuid, queue: Uuid) -> Result<u64> {
    let path = dir.join("native-todos-counter.json");
    let rebuild = counter(dir, project, queue)? + 1;
    if rebuild > 9_007_199_254_740_991 {
        return Err(Error::InvalidData);
    }
    let n = Counter {
        schema_version: SCHEMA,
        project_id: project,
        queue_id: queue,
        rebuild,
        proof: digest(format!("{project}:{queue}:{rebuild}").as_bytes()),
    };
    if rebuild == 1 {
        atomic::json(&path, &n)?.create()?;
    } else {
        write(&path, &n)?;
    }
    Ok(rebuild)
}
pub(super) fn inspect(dir: &Path, project: Uuid, queue: Uuid, context: u64) -> Result<Prior> {
    let path = dir.join("native-todos.json");
    if !exists(&path, false)? {
        return Ok(Prior::Missing);
    }
    if fs::metadata(&path)?.len() > 1024 * 1024 {
        return Err(Error::InvalidData);
    }
    #[cfg(test)]
    if super::super::tests::fault(&path, super::super::tests::Fault::Read) {
        return Err(Error::Io);
    }
    let bytes = fs::read(&path)?;
    let header: Envelope = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)?;
    let scope = header.snapshot;
    if header.schema_version != u64::from(SCHEMA) || scope.format != 1 {
        return Err(Error::UnsupportedVersion);
    }
    if scope.project_id != project || scope.queue_id != queue || scope.context_generation > context
    {
        return Err(Error::InvalidReference);
    }
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidData)?;
    let data = &doc["snapshot"];
    let previous = NativeTodos::deserialize(data)
        .ok()
        .filter(|v| v.valid() && doc["proof"] == digest(data.to_string().as_bytes()));
    let Some(view) = previous else {
        return Ok(Prior::Damaged);
    };
    let epoch = counter(dir, project, queue)?;
    if view.rebuild > epoch {
        return Err(Error::InvalidReference);
    }
    if view.rebuild < epoch {
        return Ok(Prior::Damaged);
    }
    Ok(if view.context_generation == context {
        Prior::Current(view)
    } else {
        Prior::Older(epoch)
    })
}
