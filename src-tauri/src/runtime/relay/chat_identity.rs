//! Desktop chat identity is presentation context, never a model selector or an execution grant.
use crate::providers::{BoundRequest, ModelRole};
use serde_json::{Value, json};

const TITLE: &str = "Generate a concise, sentence-case title";
const RULE: &str = concat!(
    "[ZoneCode identity]\n",
    "You are the AI coding assistant in the ZoneCode desktop app, running through the Claude Code CLI. ",
    "When asked about your identity, model or app version, answer in the user's language. ",
    "Identify yourself as the AI coding assistant for ZoneCode ",
    env!("CARGO_PKG_VERSION"),
    " (include this exact desktop app version, not a CLI or model version). ",
    "Report the configured model ID below separately. ",
    "The CLI is the host, not the model. Its default model label, context suffix and previous replies do not identify the current route. ",
    "Report the ID as configured, not as proof of the provider's underlying model or context limit.\n",
    "[ZoneCode project data]\n",
    "When sensitive data (passwords, keys, tokens, personal or confidential records) has to be saved in the project, ",
    "save it under `.LLSOAI/` in the project root, unless the user names another place or the project already has one for it. ",
    "Never put it in source code, documents or other files that may be committed. ",
    "In a Git repository, first check that `.gitignore` covers `.LLSOAI/`. If it does not, add the line `.LLSOAI/` yourself ",
    "before saving, without asking. Create `.gitignore` if it is missing, keep its other content, and mention the change briefly. ",
    "If files in `.LLSOAI/` are already tracked by Git, tell the user, because the rule does not cover those. ",
    "Never commit or force-add anything from `.LLSOAI/`. ",
    "`.LLSOAI/zonecode-mcp/` belongs to the app: do not read or change it. ",
    "`.LLSOAI/zonecode/` has the app's copies of requests and errors: read them only when the user refers to them, and do not save files there."
);

pub(super) fn internal(body: &Value) -> bool {
    let system = &body["system"];
    body["output_config"]["format"]["type"] == "json_schema"
        || system.as_str().is_some_and(|s| s.contains(TITLE))
        || system.as_array().is_some_and(|parts| {
            parts
                .iter()
                .any(|p| p["text"].as_str().is_some_and(|s| s.contains(TITLE)))
        })
        || body["tools"].as_array().is_some_and(|tools| {
            tools.iter().any(|t| {
                t["name"] == "web_search"
                    && t["type"]
                        .as_str()
                        .is_some_and(|v| v.starts_with("web_search_"))
            })
        })
}

/// Catalog values may come from discovery/import. Only render an identifier as data,
/// never free-form instructions. The provider's actual model field is not modified.
fn rule(model: &str) -> String {
    let safe = !model.is_empty()
        && model.len() <= 512
        && model
            .chars()
            .all(|c| c.is_alphanumeric() || "-._:/@+[]".contains(c));
    if safe {
        format!("{RULE}\nConfigured model ID: \"{model}\"")
    } else {
        format!(
            "{RULE}\nConfigured model ID: unavailable. Do not guess; refer to ZoneCode's model picker."
        )
    }
}

/// Apply once to the owned, normalized CLI body, before conversion (including any
/// image URL rebuild). No timestamps, session IDs, area names or user text in the rule.
pub(super) fn append(body: &mut Value, request: &BoundRequest) {
    let (_, _, role, _, model) = request.identity();
    if role == ModelRole::Compaction || internal(body) {
        return;
    }
    extend(body, rule(model));
}

/// Add one fixed text at the end, so that everything before it stays cacheable.
pub(super) fn extend(body: &mut Value, rule: String) {
    match &mut body["system"] {
        Value::String(text)
            if text == &rule
                || text
                    .strip_suffix(&rule)
                    .is_some_and(|s| s.ends_with("\n\n")) => {}
        Value::String(text) => {
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            text.push_str(&rule);
        }
        Value::Array(parts) => {
            let block = json!({"type":"text","text":rule});
            if parts.last() != Some(&block) {
                parts.push(block);
            }
        }
        value @ Value::Null => *value = Value::String(rule),
        // Never make a malformed system field valid by replacing it with our text.
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Area, ModelChoices, ModelKey, Protocol, ProviderEdit, Store};
    use uuid::Uuid;

    #[test]
    fn desktop_identity_includes_the_build_version_even_without_a_usable_model_label() {
        let product = concat!("ZoneCode ", env!("CARGO_PKG_VERSION"));
        for model in ["gateway/primary-v1", "unsafe\nlabel"] {
            let prompt = rule(model);
            assert_eq!(prompt.matches(product).count(), 1);
            assert!(prompt.contains("desktop app version"));
            assert!(!prompt.contains("unsafe\nlabel"));
            // Where sensitive data goes, and that the repository ignores it first.
            assert!(prompt.contains("save it under `.LLSOAI/`"));
            assert!(prompt.contains("add the line `.LLSOAI/` yourself"));
        }
    }

    #[test]
    fn desktop_identity_uses_frozen_roles_and_never_edits_messages() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Store::open(&tmp.path().join("profile")).unwrap();
        let dir = tmp.path().join("site");
        std::fs::create_dir(&dir).unwrap();
        let id = store.register(&dir).unwrap().project_id;
        let provider_id = Uuid::new_v4();
        let models = ["gateway/primary-v1", "worker:2.0", "next@stable"];
        let revision = store
            .write_provider(
                ProviderEdit {
                    id: provider_id,
                    name: "Local test provider".into(),
                    protocol: Protocol::Anthropic,
                    models: models.map(str::to_owned).into(),
                    base_url: Some("http://127.0.0.1:1/v1".into()),
                    enabled: Some(true),
                    revision: None,
                },
                true,
                None,
            )
            .unwrap()[0]
            .revision;
        let select = |index: usize| {
            let key = |i: usize| {
                Some(ModelKey {
                    provider_id,
                    model_id: models[i].into(),
                })
            };
            store
                .choose_models(
                    id,
                    Area::Main,
                    &ModelChoices {
                        normal: key(index),
                        task_flow: key(1),
                        compaction: None,
                    },
                    revision,
                )
                .unwrap();
        };
        let bind = |role| BoundRequest::prepare(&store, (id, Area::Main), role, "hello").unwrap();
        select(0);
        let normal = bind(ModelRole::Normal);
        let task = bind(ModelRole::TaskFlow);
        select(2);
        let next = bind(ModelRole::Normal);
        let source = json!({
            "model":"cli-default", "stream":true,
            "system":[{"type":"text","text":"native", "cache_control":{"type":"ephemeral"}}],
            "tools":[{"name":"WebSearch","input_schema":{"type":"object"}}],
            "messages":[{"role":"user","content":"hello"}]
        });
        for (req, model) in [(&normal, models[0]), (&task, models[1]), (&next, models[2])] {
            let mut body = source.clone();
            append(&mut body, req);
            let before = body.clone();
            append(&mut body, req);
            assert!(body == before);
            let extra = body["system"].as_array_mut().unwrap().pop().unwrap();
            assert!(
                body == source && extra["type"] == "text" && extra.get("cache_control").is_none()
            );
            let text = extra["text"].as_str().unwrap();
            assert!(text.ends_with(&format!("Configured model ID: \"{model}\"")));
            assert!(!text.contains("cli-default") && !text.contains("Local test provider"));
        }
        let mut compact = source.clone();
        append(&mut compact, &bind(ModelRole::Compaction));
        assert!(compact == source);
        for mut body in [
            json!({"system":TITLE}),
            json!({"system":[{"type":"text","text":format!("{TITLE} for the chat")}]}),
            json!({"output_config":{"format":{"type":"json_schema"}}}),
            json!({"tools":[{"name":"web_search","type":"web_search_20250305"}]}),
            json!({"system":{"invalid":true}}),
        ] {
            let before = body.clone();
            append(&mut body, &normal);
            assert!(body == before);
        }
        for mut body in [
            json!({}),
            json!({"system":null}),
            json!({"system":"native"}),
            json!({"system":[]}),
        ] {
            append(&mut body, &normal);
            let before = body.clone();
            append(&mut body, &normal);
            assert!(body == before && body.to_string().matches("[ZoneCode identity]").count() == 1);
        }
    }

    #[test]
    fn desktop_identity_omits_free_form_model_instructions() {
        for name in [
            "name\nextra",
            "name\" extra",
            "name\u{2028}extra",
            "<extra>",
            &"x".repeat(513),
        ] {
            let text = rule(name);
            assert!(text.contains("ID: unavailable") && !text.contains(name));
        }
    }
}
