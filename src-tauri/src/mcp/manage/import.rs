//! Explicit project import. The renderer gets labels and diagnostics, not the source configuration.
use super::{
    Code, Definition, Draft, Failure, Fault, Http, Preset, Problem, Step, Store, Uuid, Value,
    service,
};
pub use crate::storage::files::mcp::Source;
use serde::{Deserialize, Serialize};

const SOURCES: [Source; 3] = [Source::VsCode, Source::Cursor, Source::Root];

#[derive(Serialize)]
pub struct Scan {
    revision: String,
    files: Vec<File>,
}

#[derive(Serialize)]
struct File {
    source: Source,
    stamp: String,
    rows: Vec<Candidate>,
    error: Option<&'static str>,
}

#[derive(Serialize)]
struct Candidate {
    label: String,
    kind: &'static str,
    preset: Option<Preset>,
    failure: Option<Failure>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    source: Source,
    stamp: String,
    label: String,
}

// VS Code writes JSONC. Leave quoted URL slashes and escaped quotes untouched. Replace
// comments with spaces rather than joining tokens, then accept only trailing commas.
fn parse(text: &str) -> Result<serde_json::Map<String, Value>, &'static str> {
    let mut bytes = text.trim_start_matches('\u{feff}').as_bytes().to_owned();
    let mut i = 0;
    let mut comma = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < bytes.len() {
                    match bytes[i] {
                        b'"' => break,
                        b'\\' => i += 1,
                        _ => {}
                    }
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                    bytes[i] = b' ';
                    i += 1;
                }
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = bytes[i + 2..]
                    .windows(2)
                    .position(|w| w == b"*/")
                    .ok_or("json")?
                    + i
                    + 4;
                bytes[i..end].fill(b' ');
                i = end;
                continue;
            }
            b',' => comma = Some(i),
            b']' | b'}' => {
                if let Some(at) = comma.take() {
                    bytes[at] = b' ';
                }
            }
            b' ' | b'\t' | b'\r' | b'\n' => {}
            _ => comma = None,
        }
        i += 1;
    }
    let mut doc = serde_json::from_slice::<Value>(&bytes).map_err(|_| "json")?;
    let root = doc.as_object_mut().ok_or("format")?;
    let map = match (root.remove("servers"), root.remove("mcpServers")) {
        (Some(Value::Object(map)), None) | (None, Some(Value::Object(map))) => map,
        _ => return Err("format"),
    };
    if map.len() > 256 {
        return Err("limit");
    }
    Ok(map)
}

fn preset(value: &Value) -> Option<Preset> {
    if value["command"] != "npx" {
        return None;
    }
    let arg = value["args"]
        .as_array()?
        .iter()
        .find_map(|v| v.as_str().filter(|s| !matches!(*s, "-y" | "--yes")))?;
    match arg
        .strip_prefix("@liangshanli/mcp-server-")?
        .split('@')
        .next()?
    {
        "ssh" => Some(Preset::Ssh),
        "mysql" => Some(Preset::Mysql),
        "mssqlserver" => Some(Preset::Mssql),
        "redis" => Some(Preset::Redis),
        _ => None,
    }
}

fn prepare(label: &str, mut value: Value) -> Result<(Draft, &'static str), Failure> {
    let invalid = |fault| Failure::new(Step::Check, Code::Storage(fault));
    if !service::valid_label(label) {
        return Err(invalid(Fault::Label));
    }
    if let Some(fields) = value.as_object_mut() {
        if fields.get("disabled") == Some(&Value::Bool(true))
            || fields.get("enabled") == Some(&Value::Bool(false))
        {
            return Err(Failure::flow(Step::Check, Problem::Disabled));
        }
        if fields.get("disabled") == Some(&Value::Bool(false)) {
            fields.remove("disabled");
        }
        if fields.get("enabled") == Some(&Value::Bool(true)) {
            fields.remove("enabled");
        }
        // Client-side prompt preferences are not transport options. Never transfer an approval grant.
        for field in ["autoApprove", "alwaysAllow"] {
            fields.remove(field);
        }
    }
    let preset = preset(&value);
    let content = value.to_string();
    if content.contains("${") {
        return Err(Failure::flow(Step::Check, Problem::Placeholder));
    }
    let kind = match Definition::parse(&content, preset)? {
        Definition::Local { runner, .. } => runner.kind(),
        Definition::Remote { url, headers } => {
            Http::new(&url, &headers)
                .map_err(|error| Failure::new(Step::Check, Code::Transport(error)))?;
            "http"
        }
    };
    Ok((
        Draft {
            label: label.into(),
            content,
            preset,
            replace: false,
        },
        kind,
    ))
}

fn stamp(project: Uuid, source: Source, text: &str) -> String {
    service::revision(format!("{project}:{source:?}:{text}").as_bytes())
}

/// No connection, program, log, snapshot or write is needed to show import candidates.
pub fn scan(store: &Store, project: Uuid) -> Result<Scan, Failure> {
    let (config, revision) = service::load(store, project)?;
    let mut files = Vec::new();
    for source in SOURCES {
        let mut file = File {
            source,
            stamp: String::new(),
            rows: vec![],
            error: None,
        };
        let result = match store.project_mcp_config(project, source) {
            Ok(None) => continue,
            Err(crate::storage::files::Issue::Text) => Err("text"),
            Err(_) => Err("read"),
            Ok(Some(text)) => {
                file.stamp = stamp(project, source, &text);
                parse(&text)
            }
        };
        match result {
            Err(error) => file.error = Some(error),
            Ok(rows) => {
                for (label, value) in rows {
                    let known = config
                        .servers
                        .keys()
                        .any(|existing| existing.eq_ignore_ascii_case(&label));
                    let mut row = Candidate {
                        label,
                        kind: "unknown",
                        preset: preset(&value),
                        failure: None,
                    };
                    match prepare(&row.label, value) {
                        Ok((_, kind)) => row.kind = kind,
                        Err(failure) => row.failure = Some(failure),
                    }
                    if known {
                        row.failure =
                            Some(Failure::new(Step::Check, Code::Storage(Fault::Duplicate)));
                    }
                    file.rows.push(row);
                }
            }
        }
        files.push(file);
    }
    Ok(Scan { revision, files })
}

/// Read back the exact file that was reviewed. Only this native draft can reach Services::save.
pub fn selected(store: &Store, project: Uuid, selection: Selection) -> Result<Draft, Failure> {
    let changed = || Failure::flow(Step::Check, Problem::SourceChanged);
    let text = store
        .project_mcp_config(project, selection.source)
        .ok()
        .flatten()
        .ok_or_else(changed)?;
    if stamp(project, selection.source, &text) != selection.stamp {
        return Err(changed());
    }
    let value = parse(&text)
        .map_err(|_| changed())?
        .remove(&selection.label)
        .ok_or_else(changed)?;
    prepare(&selection.label, value).map(|(draft, _)| draft)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jsonc_preserves_literals_and_detects_malformed_sources() {
        let text = concat!(
            "\u{feff}",
            r#"{ // config
            "servers": {"one":{"url":"https://demo.invalid/a//b", "headers":{"Key":"a\"/*b*/,}"},},/*end*/},
            "inputs":[],}"#
        );
        let values = parse(text).unwrap();
        assert_eq!(values["one"]["url"], "https://demo.invalid/a//b");
        assert_eq!(values["one"]["headers"]["Key"], "a\"/*b*/,}");
        for bad in [
            "{",
            "[]",
            "{}",
            r#"{"servers":[],}"#,
            r#"{"servers":{} /*}"#,
            r#"{"mcpServers":{},"servers":{}}"#,
        ] {
            assert!(parse(bad).is_err());
        }
        assert!(serde_json::from_str::<Source>(r#""../.mcp.json""#).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn scanning_is_private_and_only_the_reviewed_project_entry_is_tested() {
        use std::fs;
        let d = super::super::tests::desk();
        let root = d.root.join("work");
        assert!(scan(&d.store, d.project).unwrap().files.is_empty());
        for dir in [".vscode", ".cursor", "nested"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        let local = d.content("tools", json!({"DB_PASSWORD":"fixture-secret"}));
        let vscode = format!(
            r#"{{"servers":{{"db":{local},"bad":{{"command":"uvx pkg","args":["pkg"]}}}},}}"#
        );
        fs::write(root.join(".vscode/mcp.json"), &vscode).unwrap();
        fs::write(root.join(".cursor/mcp.json"),r#"{"mcpServers":{"api":{"url":"https://example.invalid/mcp","headers":{"Authorization":"Bearer fixture-header"}}}}"#).unwrap();
        fs::write(
            root.join(".mcp.json"),
            format!(r#"{{"mcpServers":{{"DB":{local}}}}}"#),
        )
        .unwrap();
        fs::write(root.join("nested/.mcp.json"), &vscode).unwrap();
        let preview = scan(&d.store, d.project).unwrap();
        let wire = serde_json::to_string(&preview).unwrap();
        assert!(
            !wire.contains("fixture-")
                && !wire.contains("DB_PASSWORD")
                && !wire.contains("Authorization")
                && !wire.contains("example.invalid")
        );
        assert_eq!(preview.files.len(), 3);
        assert_eq!(preview.files[0].rows.len(), 2);
        assert_eq!(preview.files[1].rows[0].kind, "http");
        assert!(
            preview.files[0]
                .rows
                .iter()
                .any(|r| r.label == "bad" && r.failure.is_some())
        );
        assert!(d.starts().is_empty() && !root.join(".LLSOAI").exists());
        let pick = || Selection {
            source: Source::VsCode,
            stamp: preview.files[0].stamp.clone(),
            label: "db".into(),
        };
        let draft = selected(&d.store, d.project, pick()).unwrap();
        assert!(draft.content.contains("fixture-secret") && !draft.replace);
        let revision = d
            .services
            .save(
                &d.store,
                &d.setting,
                d.project,
                Uuid::new_v4(),
                &preview.revision,
                draft,
                &|_| {},
            )
            .await
            .unwrap();
        assert_eq!(d.starts().len(), 1);
        assert!(d.gone());
        assert_eq!(
            fs::read_to_string(root.join(".vscode/mcp.json")).unwrap(),
            vscode
        );
        let sealed = fs::read(root.join(".LLSOAI/zonecode-mcp/servers.enc")).unwrap();
        assert!(!String::from_utf8_lossy(&sealed).contains("fixture-secret"));
        let again = scan(&d.store, d.project).unwrap();
        assert_eq!(again.revision, revision);
        assert_eq!(
            again.files[2].rows[0].failure.as_ref().unwrap().code,
            Code::Storage(Fault::Duplicate)
        );
        let duplicate = selected(&d.store, d.project, pick()).unwrap();
        let err = d
            .services
            .save(
                &d.store,
                &d.setting,
                d.project,
                Uuid::new_v4(),
                &revision,
                duplicate,
                &|_| {},
            )
            .await
            .unwrap_err();
        assert_eq!(err.code, Code::Storage(Fault::Duplicate));
        fs::write(root.join(".vscode/mcp.json"), format!("{vscode} ")).unwrap();
        assert_eq!(
            selected(&d.store, d.project, pick()).err().unwrap().code,
            Code::Flow(Problem::SourceChanged)
        );
        let other = d.root.join("other");
        fs::create_dir_all(other.join(".vscode")).unwrap();
        fs::write(other.join(".vscode/mcp.json"), &vscode).unwrap();
        let id = d.store.register(&other).unwrap().project_id;
        assert!(selected(&d.store, id, pick()).is_err());
        assert_eq!(d.starts().len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn unsafe_files_fail_independently_without_following_links() {
        use std::{fs, os::unix::fs::symlink};
        let d = super::super::tests::desk();
        let root = d.root.join("work");
        let outside = d.root.join("mcp.json");
        fs::write(
            &outside,
            r#"{"servers":{"outside":{"command":"node","args":["bad.js"]}}}"#,
        )
        .unwrap();
        symlink(&d.root, root.join(".vscode")).unwrap();
        fs::create_dir(root.join(".cursor")).unwrap();
        fs::hard_link(&outside, root.join(".cursor/mcp.json")).unwrap();
        fs::write(root.join(".mcp.json"), "{").unwrap();
        let preview = scan(&d.store, d.project).unwrap();
        assert_eq!(
            preview.files.iter().map(|f| f.error).collect::<Vec<_>>(),
            [Some("read"), Some("read"), Some("json")]
        );
        assert!(preview.files.iter().all(|f| f.rows.is_empty()));
        fs::write(root.join(".mcp.json"), vec![b' '; 1024 * 1024 + 1]).unwrap();
        assert_eq!(
            scan(&d.store, d.project).unwrap().files[2].error,
            Some("text")
        );
        assert!(d.starts().is_empty());
    }

    #[test]
    fn classification_and_local_validation_never_launch_anything() {
        let (draft, kind) = prepare("db",json!({"type":"stdio","command":"npx","args":["-y","@liangshanli/mcp-server-mysql@3"],"env":{"MYSQL_HOST":"db","MYSQL_USER":"x"},"autoApprove":[],"disabled":false})).unwrap();
        assert_eq!(kind, "npx");
        let (custom, kind) = prepare(
            "docs",
            json!({"command":"uvx","args":["fixture-mcp"],"autoApprove":["read"]}),
        )
        .unwrap();
        assert_eq!(kind, "stdio");
        assert!(custom.preset.is_none() && !custom.content.contains("autoApprove"));
        assert_eq!(draft.preset, Some(Preset::Mysql));
        assert!(!draft.replace && !draft.content.contains("autoApprove"));
        for value in [
            json!({"command":"node","args":["${workspaceFolder}/tool.js"]}),
            json!({"url":"http://example.invalid"}),
            json!({"command":"uvx pkg"}),
            json!({"disabled":true,"command":"node","args":["a"]}),
            json!({"url":"https://example.invalid","headers":{"Key":"${input:secret}"}}),
        ] {
            assert!(prepare("server", value).is_err());
        }
    }
}
