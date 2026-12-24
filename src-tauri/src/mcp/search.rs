//! When the enabled tools do not fit a request, the model gets the ones the user marked as
//! common, `find_tools` and `call_tool`. Searching reads the saved lists only. A tool can be
//! called once its definition has been shown in this conversation, and not by guessing.
use super::{
    PREFIX,
    catalog::{Budget, Catalog, Entry, tokens},
    schema::Schema,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    sync::{Arc, LazyLock, Mutex},
};

/// Names of saved tools always contain a service label, so they never collide with these.
pub(crate) const FIND: &str = "find_tools";
pub(crate) const CALL: &str = "call_tool";
const PAGE: usize = 5;
/// Below the size at which the CLI replaces a result by a file reference.
const RESULT: usize = 40_000;

/// Full name to the digest of the list that was shown.
pub(crate) type Found = Arc<Mutex<HashMap<String, String>>>;

/// The third-party tools of one turn.
#[derive(Clone)]
pub(crate) struct Offer {
    pub catalog: Arc<Catalog>,
    /// None: every tool is offered directly.
    search: Option<Search>,
    found: Found,
}

#[derive(Clone, Copy)]
struct Search {
    /// The common tools fit. Otherwise none of them is offered, never just some.
    common: bool,
}

/// What a call of the model means.
pub(crate) enum Wanted<'a> {
    Find,
    Tool(&'a Entry),
    /// `call_tool` with a name that does not exist.
    Nothing,
}

static WRAPPER: LazyLock<Option<Schema>> =
    LazyLock::new(|| Schema::compile(&call_definition()["inputSchema"]).ok());

fn call_definition() -> Value {
    json!({
        "name": CALL,
        "description": "Run a third-party tool that find_tools has returned in this conversation. Use its exact tool_name and pass arguments that match its inputSchema.",
        "inputSchema": {"type":"object","properties":{
            "tool_name":{"type":"string","description":"The tool_name returned by find_tools."},
            "arguments":{"type":"object","description":"The arguments of that tool."}
        },"required":["tool_name","arguments"]}
    })
}

/// Depends on the enabled tools only, never on what was searched before.
fn find_definition(catalog: &Catalog) -> Value {
    let mut services = BTreeMap::<&str, usize>::new();
    for entry in catalog.entries() {
        *services.entry(&entry.target.label).or_default() += 1;
    }
    let services: Vec<_> = services
        .iter()
        .map(|(label, count)| format!("{label} ({count})"))
        .collect();
    json!({
        "name": FIND,
        "description": format!(
            "Search the user's third-party tools and get their definitions. Most of them are not listed directly. Search before saying that something is not possible, then run a result with call_tool. Services and their number of tools: {}.",
            services.join(", ")
        ),
        "inputSchema": {"type":"object","properties":{
            "query":{"type":"string","description":"Words for the task, a tool name or a service name."},
            "page":{"type":"integer","minimum":1,"description":"Next results of the same query."}
        },"required":["query"]}
    })
}

/// Listed to the CLI at all times, so that a turn can switch to searching without a new list.
pub(crate) fn definitions(catalog: &Catalog) -> [Value; 2] {
    let mut find = find_definition(catalog);
    find["annotations"] = json!({"readOnlyHint":true});
    [find, call_definition()]
}

fn cost(catalog: &Catalog) -> u64 {
    let find = tokens(&find_definition(catalog).to_string());
    find + tokens(&call_definition().to_string())
}

/// The common tools and the two search tools together stay within the same limits.
pub(crate) fn common_fits(catalog: &Catalog, budget: Budget) -> bool {
    let (tools, size) = catalog.common();
    tools + 2 <= budget.tools && size + cost(catalog) <= budget.tokens
}

impl Offer {
    pub(crate) fn new(catalog: Arc<Catalog>, budget: Budget, found: Found) -> Option<Self> {
        if catalog.is_empty() {
            return None;
        }
        let search = if catalog.fits(budget) {
            None
        } else if cost(&catalog) <= budget.tokens {
            let common = common_fits(&catalog, budget);
            Some(Search { common })
        } else {
            return None;
        };
        Some(Self {
            catalog,
            search,
            found,
        })
    }

    /// Definition for a request, if this tool is offered directly.
    fn visible(&self, name: &str) -> Option<(usize, Cow<'_, str>, Cow<'_, Value>)> {
        let short = name.strip_prefix(PREFIX)?;
        if let Some(search) = self.search {
            let (at, mut tool) = match short {
                CALL => (usize::MAX - 1, call_definition()),
                FIND => (usize::MAX, find_definition(&self.catalog)),
                _ => {
                    let (at, entry) = self.catalog.position(name)?;
                    return (search.common && entry.common).then(|| entry.parts(at));
                }
            };
            let text = tool["description"].as_str()?.to_owned();
            return Some((at, text.into(), Cow::Owned(tool["inputSchema"].take())));
        }
        let (at, entry) = self.catalog.position(name)?;
        Some(entry.parts(at))
    }

    /// The meaning of a call and its arguments in one comparable form. The CLI converts some
    /// arguments before it calls back, so both sides go through this.
    pub(crate) fn resolve(&self, name: &str, arguments: &Value) -> Option<(Wanted<'_>, Value)> {
        let short = name.strip_prefix(PREFIX)?;
        if self.search.is_none() || !matches!(short, FIND | CALL) {
            let entry = self.catalog.find(name)?;
            return Some((Wanted::Tool(entry), entry.coerce(arguments)));
        }
        if short == FIND {
            return Some((Wanted::Find, arguments.clone()));
        }
        let outer = match &*WRAPPER {
            Some(schema) => schema.coerce(arguments.clone()),
            None => arguments.clone(),
        };
        let entry = self.catalog.find(&real_name(&outer));
        let inner = outer.get("arguments").cloned().unwrap_or_else(|| json!({}));
        Some(match entry {
            Some(entry) => (Wanted::Tool(entry), entry.coerce(&inner)),
            None => (Wanted::Nothing, outer),
        })
    }

    /// A reason not to run it. Direct calls of hidden tools follow the same rule.
    pub(crate) fn known(&self, entry: &Entry) -> Result<(), String> {
        let open = match self.search {
            None => true,
            Some(search) => {
                search.common && entry.common
                    || self
                        .found
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&entry.name)
                        .is_some_and(|saved| *saved == entry.target.saved)
            }
        };
        if open {
            Ok(())
        } else {
            Err("Not run. Its current definition has not been shown in this conversation. Search with find_tools first.".into())
        }
    }

    /// Answer a search from memory. Everything shown completely may be called afterwards.
    pub(crate) fn find(&self, arguments: &Value) -> Result<String, String> {
        let query = arguments["query"].as_str().unwrap_or_default().trim();
        if query.is_empty() || query.chars().count() > 500 {
            return Err("Give a query of up to 500 characters.".into());
        }
        let page = match &arguments["page"] {
            Value::Null => 1,
            Value::String(text) => text.trim().parse().unwrap_or(0),
            value => value.as_u64().unwrap_or(0),
        };
        let page = usize::try_from(page).ok().filter(|page| *page > 0);
        let page = page.ok_or("page starts at 1.")?;
        let words = words(query);
        let mut hits: Vec<_> = self
            .catalog
            .entries()
            .iter()
            .filter_map(|entry| Some((score(entry, &words)?, entry)))
            .collect();
        // Entries are sorted by name and the sort is stable: the same query, the same answer.
        hits.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        let start = (page - 1).saturating_mul(PAGE);
        if start >= hits.len() {
            return Ok(json!({"tools":[],"total":hits.len(),
                "hint":"No more matches. Try other words, English ones, or a service name."})
            .to_string());
        }
        let (mut shown, mut size, mut taken) = (Vec::new(), 0, 0);
        let mut found = self.found.lock().unwrap_or_else(|e| e.into_inner());
        for (_, entry) in hits.iter().skip(start).take(PAGE) {
            let name = &entry.name[PREFIX.len()..];
            let mut tool = json!({"tool_name":name,"description":entry.description,
                "readOnly":entry.read_only,"inputSchema":entry.input_schema});
            let length = tool.to_string().encode_utf16().count();
            if length > RESULT {
                tool = json!({"tool_name":name,"unavailable":"Its definition is too large."});
            } else if size + length > RESULT {
                break;
            } else {
                size += length;
                found.insert(entry.name.clone(), entry.target.saved.clone());
            }
            shown.push(tool);
            taken += 1;
        }
        let mut answer = json!({"tools":shown,"total":hits.len()});
        if taken < PAGE && start + taken < hits.len() {
            // Pages have a fixed size, so the rest of this one needs a narrower query.
            answer["hint"] = "Some matches were left out because of their size. Use a more specific query or a tool name.".into();
        } else if start + taken < hits.len() {
            answer["nextPage"] = json!(page + 1);
        }
        Ok(answer.to_string())
    }

    /// Make one request match the tools fixed for its turn. The CLI keeps offering tools that
    /// were switched off, and shortens long descriptions, so its own list is never forwarded.
    pub(crate) fn refresh(body: &mut Value, offer: Option<&Self>) {
        let Some(rows) = body.get_mut("tools").and_then(Value::as_array_mut) else {
            return;
        };
        let mut ours = Vec::new();
        rows.retain_mut(|tool| {
            let Some(name) = tool["name"].as_str().filter(|n| super::owns(n)) else {
                return true;
            };
            if let Some((at, text, schema)) = offer.and_then(|offer| offer.visible(name)) {
                let mut tool = tool.take();
                tool["description"] = text.into_owned().into();
                tool["input_schema"] = schema.into_owned();
                ours.push((at, tool));
            }
            false
        });
        // After the CLI's own tools: a change here leaves everything before it cacheable.
        ours.sort_by_key(|(at, _)| *at);
        ours.dedup_by_key(|(at, _)| *at);
        rows.extend(ours.into_iter().map(|(_, tool)| tool));
    }
}

/// The tool inside a `call_tool` call. The model may write it with or without the prefix.
pub(crate) fn real_name(arguments: &Value) -> String {
    let name = arguments["tool_name"].as_str().unwrap_or_default();
    format!("{PREFIX}{}", name.strip_prefix(PREFIX).unwrap_or(name))
}

/// Tools are mostly described in English, users often write Chinese.
const SAME: [&[&str]; 14] = [
    &["查询", "查找", "query", "select", "search", "find"],
    &["表", "table"],
    &["数据库", "database", "sql"],
    &["执行", "运行", "execute", "exec", "run"],
    &["命令", "command", "shell"],
    &["文件", "file"],
    &["上传", "upload"],
    &["下载", "download"],
    &["删除", "delete", "remove", "drop"],
    &["新增", "插入", "添加", "insert", "add", "create"],
    &["修改", "更新", "update", "alter"],
    &["列表", "列出", "list"],
    &["结构", "schema", "describe", "structure"],
    &["连接", "connection", "connect"],
];

/// Every word with its alternatives. Words found by a Chinese phrase count as extra words.
fn words(query: &str) -> Vec<Vec<String>> {
    let query = query.to_lowercase();
    let mut words: Vec<Vec<String>> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| vec![word.to_owned()])
        .collect();
    for group in SAME {
        let hit = |term: &&str| {
            if term.is_ascii() {
                words.iter().any(|word| word[0] == **term)
            } else {
                query.contains(*term)
            }
        };
        if group.iter().any(hit) {
            words.push(group.iter().map(ToString::to_string).collect());
        }
    }
    words
}

fn score(entry: &Entry, words: &[Vec<String>]) -> Option<u32> {
    let label = entry.target.label.to_lowercase();
    let name = entry.target.tool.to_lowercase();
    let full = entry.name[PREFIX.len()..].to_lowercase();
    let text = entry.description.to_lowercase();
    let total: u32 = words
        .iter()
        .map(|terms| {
            let best = |term: &String| {
                if name == *term || full == *term {
                    20
                } else if label == *term {
                    8
                } else if name.contains(term.as_str()) || full.contains(term.as_str()) {
                    6
                } else {
                    2 * u32::from(text.contains(term.as_str()))
                }
            };
            terms.iter().map(best).max().unwrap_or(0)
        })
        .sum();
    (total > 0).then_some(total)
}

#[cfg(test)]
mod tests;
