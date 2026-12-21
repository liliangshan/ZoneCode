//! Only the per-area SDK server can dispatch these tools; no HTTP listener or executable.
use super::*;
pub(crate) const PREFIX: &str = "mcp__llsccaiImage__";
pub(crate) const GENERATE: &str = "openapi_generate_image";
pub(crate) const EDIT: &str = "openapi_edit_image";
const INFO: &str = "openapi_image_generation_info";
const GET: &str = "openapi_get_image_task";
const LIST: &str = "openapi_list_images";
const SEARCH: &str = "openapi_search_images";

// Do not trust a remote MCP server's annotations or default a future tool to read-only.
pub(crate) fn is_query(name: &str) -> bool {
    matches!(name, INFO | GET | LIST | SEARCH)
}

pub(crate) fn definitions(c: &Config) -> Vec<Value> {
    let mut props = json!({"prompt":{"type":"string","minLength":1,"maxLength":10000},"size":{"type":"string","pattern":"^[1-9][0-9]*x[1-9][0-9]*$","description":"Required widthxheight supported by this model. GIF dimensions must be multiples of 16."},"output_format":{"type":"string","enum":c.formats(),"description":"Omit for provider default. GIF only for an explicit animation request. Never substitute a disabled format."}});
    if c.supports_gif {
        props["frame_count"] =
            json!({"type":"integer","minimum":2,"maximum":64,"default":9,"description":"GIF only"});
        props["frame_duration_ms"] = json!({"type":"integer","minimum":20,"maximum":2000,"default":200,"description":"GIF only"});
    }
    let mut edit = props.clone();
    let path = json!({"type":"string","minLength":1});
    edit["image"] = json!({"anyOf":[path,{"type":"array","items":path,"minItems":1,"maxItems":16}],"description":"One or more paths inside the current project, not URLs or image bytes."});
    let page = json!({"offset":{"type":"integer","minimum":0},"limit":{"type":"integer","minimum":1,"maximum":100,"default":20}});
    let mut find = page.clone();
    find["query"] = json!({"type":"string","minLength":1,"maxLength":1000});
    [(GENERATE,"Submit one billable image generation. Returns a task ID, not a completed image. Completion is delivered automatically as a user message. Do not poll or resubmit to wait.",props,json!(["prompt","size"])),
    (EDIT,"Edit approved project image files in one billable request. Source images will be uploaded. Returns a task ID. Completion is delivered automatically as a user message. Do not poll or resubmit to wait.",edit,json!(["prompt","size","image"])),
    (GET,"Look up one image task in this conversation by taskId. Do not use for routine polling.",json!({"taskId":{"type":"string","format":"uuid"}}),json!(["taskId"])),
    (LIST,"List image tasks and relative output paths from this conversation only.",page,json!([])),
    (SEARCH,"Search this conversation's image prompts by literal substring.",find,json!(["query"])),
    (INFO,"Read the active image model and allowed output formats. No credentials or URLs.",json!({}),json!([]))]
    .into_iter().map(|(name,description,properties,required)|json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},"annotations":{"readOnlyHint":is_query(name)}})).collect()
}
/// CLI caches discovery results. Bind the public tool schemas to the same snapshot as this turn.
pub(crate) fn refresh(source: &mut Value, binding: Option<&Binding>) {
    let Some(rows) = source.get_mut("tools").and_then(Value::as_array_mut) else {
        return;
    };
    let available = binding
        .map(|b| definitions(&b.view.config))
        .unwrap_or_default();
    rows.retain_mut(|tool| {
        let Some(name) = tool["name"].as_str().and_then(|s| s.strip_prefix(PREFIX)) else {
            return true;
        };
        let Some(schema) = available.iter().find(|v| v["name"] == name) else {
            return false;
        };
        tool["input_schema"] = schema["inputSchema"].clone();
        tool["description"] = schema["description"].clone();
        true
    });
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Query {
    task_id: Option<Uuid>,
    query: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
}
pub(crate) fn call(store: &Store, binding: &Binding, name: &str, args: Value) -> Result<Value> {
    let scope = binding.scope;
    if matches!(name, GENERATE | EDIT) {
        let input: Input = serde_json::from_value(args).map_err(|_| INVALID)?;
        if input.image.is_some() != (name == EDIT) {
            return Err(INVALID);
        }
        let task = submit(store, binding, Uuid::new_v4(), input)?;
        return Ok(
            json!({"taskId":task.task_id,"status":task.status,"model":task.model,"size":task.size,"directory":".LLSOAI/openapi-image-generation/"}),
        );
    }
    let query: Query = serde_json::from_value(args).map_err(|_| INVALID)?;
    if name == INFO {
        let c = &binding.view.config;
        return Ok(
            json!({"enabled":c.enabled,"model":c.model_id,"formats":c.formats(),"maxFiles":16,"maxFileBytes":MAX}),
        );
    }
    let tasks = list(store, scope)?;
    if name == GET {
        let id = query.task_id.ok_or(INVALID)?;
        return tasks
            .iter()
            .find(|t| t.task_id == id)
            .map(|t| json!(t))
            .ok_or("IMAGE_TASK_NOT_FOUND");
    }
    let term = match name {
        LIST => String::new(),
        SEARCH => query
            .query
            .filter(|v| !v.trim().is_empty() && v.chars().count() <= 1000)
            .ok_or(INVALID)?
            .to_lowercase(),
        _ => return Err(INVALID),
    };
    let limit = query.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(INVALID);
    }
    let hits = tasks
        .iter()
        .filter(|t| t.prompt.to_lowercase().contains(&term))
        .collect::<Vec<_>>();
    let start = query.offset.unwrap_or(0).min(hits.len());
    Ok(json!({"total":hits.len(),"tasks":&hits[start..(start+limit).min(hits.len())]}))
}
