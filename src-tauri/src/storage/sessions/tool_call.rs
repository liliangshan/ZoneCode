//! Arguments and result of one displayed tool call. The CLI already keeps them in the private
//! profile of the area, so nothing is copied into the chat history. Read on request only.
use super::{Result, Session, digest, exists};
use serde::Serialize;
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Longer texts are cut. The window shows far less of them anyway.
const TEXT: usize = 200_000;

#[derive(Debug, Serialize, PartialEq)]
pub struct ToolCall {
    name: String,
    input: Value,
    /// Missing while the call is still running.
    content: Option<Value>,
    failed: bool,
}

fn shorten(value: &mut Value) {
    match value {
        Value::String(text) if text.len() > TEXT => {
            let end = text.floor_char_boundary(TEXT);
            text.truncate(end);
            text.push('…');
        }
        Value::Array(list) => list.iter_mut().for_each(shorten),
        // Encoded images are useless when cut. The reader checks their size.
        Value::Object(map) if map.get("type").is_some_and(|kind| kind == "base64") => {}
        Value::Object(map) => map.values_mut().for_each(shorten),
        _ => {}
    }
}

/// Session files below the projects folder, the one written last first. Links are not followed.
fn sessions(root: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::<(SystemTime, PathBuf)>::new();
    let mut pending = vec![(root.to_owned(), 0)];
    while let Some((folder, depth)) = pending.pop() {
        for row in fs::read_dir(folder)? {
            let row = row?;
            let (kind, path) = (row.file_type()?, row.path());
            if kind.is_dir() && depth < 4 {
                pending.push((path, depth + 1));
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "jsonl") {
                found.push((row.metadata()?.modified()?, path));
            }
        }
    }
    found.sort_by_key(|row| std::cmp::Reverse(row.0));
    Ok(found.into_iter().map(|row| row.1).collect())
}

/// `call` is the ID itself during the turn, and its digest in the saved history.
fn search(path: &Path, call: &str) -> Result<Option<ToolCall>> {
    let mut reader = BufReader::new(fs::File::open(path)?);
    let mut found: Option<(String, ToolCall)> = None;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Ok(found.map(|(_, tool)| tool));
        }
        // The last line may still be being written.
        let Ok(mut row) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let wanted = match row["type"].as_str() {
            Some("assistant") => "tool_use",
            Some("user") => "tool_result",
            _ => continue,
        };
        let Some(parts) = row["message"]["content"].as_array_mut() else {
            continue;
        };
        for part in parts.iter_mut().filter(|part| part["type"] == wanted) {
            if wanted == "tool_use" {
                let Some(id) = part["id"].as_str() else {
                    continue;
                };
                if id == call || digest(id.as_bytes()) == call {
                    let id = id.to_owned();
                    if part["name"] == crate::http_tool::CREATE_NAME
                        || part["name"] == crate::http_tool::UPDATE_NAME
                        || (part["name"] == crate::http_tool::NAME
                            && part["input"].get("credential").is_some())
                    {
                        // Never hydrate a credential form or private HTTP arguments from history.
                        return Ok(None);
                    }
                    let mut input = part["input"].take();
                    shorten(&mut input);
                    let tool = ToolCall {
                        name: part["name"].as_str().unwrap_or_default().to_owned(),
                        input,
                        content: None,
                        failed: false,
                    };
                    found = Some((id, tool));
                }
            } else if let Some((id, tool)) = &mut found
                && part["tool_use_id"] == **id
            {
                let mut content = part["content"].take();
                shorten(&mut content);
                tool.content = Some(content);
                tool.failed = part["is_error"] == true;
                return Ok(found.map(|(_, tool)| tool));
            }
        }
    }
}

impl Session<'_> {
    /// Display only. An unknown call, or a session the CLI has removed, is simply not there.
    pub fn tool_call(&self, call: &str) -> Result<Option<ToolCall>> {
        if call.is_empty() || call.len() > 256 {
            return Ok(None);
        }
        let profile = self.dir()?.join("cli");
        let root = profile.join("projects");
        if !exists(&profile, true)? || !exists(&root, true)? {
            return Ok(None);
        }
        for path in sessions(&root)? {
            if let Some(tool) = search(&path, call)? {
                return Ok(Some(tool));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Area, Store};
    use serde_json::json;

    #[test]
    fn a_call_is_found_by_id_or_digest_in_its_own_area_only() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("data")).unwrap();
        let site = tmp.path().join("site");
        fs::create_dir(&site).unwrap();
        let project = store.register(&site).unwrap().project_id;
        let main = store.session(project, Area::Main).unwrap();
        assert_eq!(main.tool_call("toolu_1").unwrap(), None);
        let folder = main.cli_profile().unwrap().join("projects/-site");
        fs::create_dir_all(&folder).unwrap();
        let long = "数".repeat(TEXT);
        let rows = [
            json!({"type":"api-request-blob","text":"\"tool_use\" toolu_1"}),
            json!({"type":"assistant","message":{"content":[{"type":"text","text":"go"},
                {"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"ls"}},
                {"type":"tool_use","id":"toolu_private","name":crate::http_tool::NAME,"input":{"credential":"local"}},
                {"type":"tool_use","id":"toolu_plain","name":crate::http_tool::NAME,"input":{"url":"https://example.invalid/"}},
                {"type":"tool_use","id":"toolu_update","name":crate::http_tool::UPDATE_NAME,"input":{"reference":"hidden"}},
                {"type":"tool_use","id":"toolu_fill","name":crate::http_tool::CREATE_NAME,"input":{"id":"form"}},
                {"type":"tool_use","id":"toolu_2","name":"Write","input":{"content":long}}]}}),
            json!({"type":"user","message":{"content":"plain"}}),
            json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_1",
                "content":[{"type":"text","text":"README"}],"is_error":true}]}}),
        ];
        let mut text = rows.map(|row| row.to_string()).join("\n");
        text.push_str("\n{\"type\":\"user\",\"mess");
        fs::write(folder.join("one.jsonl"), text).unwrap();
        fs::write(folder.join("two.jsonl"), "not json\n").unwrap();

        let tool = main.tool_call("toolu_1").unwrap().unwrap();
        assert_eq!(
            json!(tool),
            json!({"name":"Bash","input":{"command":"ls"},"content":[{"type":"text","text":"README"}],"failed":true})
        );
        assert_eq!(main.tool_call(&digest(b"toolu_1")).unwrap(), Some(tool));
        // Still running, and cut on a character boundary.
        let running = main.tool_call("toolu_2").unwrap().unwrap();
        assert!(running.content.is_none());
        let kept = running.input["content"].as_str().unwrap();
        assert!(kept.len() < TEXT + 8 && kept.ends_with("数…"));
        assert!(main.tool_call("toolu_plain").unwrap().is_some());
        for call in [
            "toolu_3",
            "",
            "toolu",
            "toolu_update",
            &digest(b"toolu_update"),
            "toolu_fill",
            &digest(b"toolu_fill"),
            "toolu_private",
            &digest(b"toolu_private"),
        ] {
            assert_eq!(main.tool_call(call).unwrap(), None);
        }
        let other = store.session(project, Area::Parallel).unwrap();
        assert_eq!(other.tool_call("toolu_1").unwrap(), None);
    }
}
