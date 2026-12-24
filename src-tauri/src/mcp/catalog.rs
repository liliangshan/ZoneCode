//! What the model may see: the saved tools of every enabled service in one workspace.
//! Built from local files only. No service is running or started for this.
use super::{
    PREFIX,
    schema::Schema,
    service::{self, Config, Revision, State},
    snapshot::Snapshot,
};
use crate::storage::{Area, Store};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, sync::Arc};
use uuid::Uuid;

/// Model providers slow down and choose worse with more definitions than this.
const TOOLS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    pub tools: usize,
    pub tokens: u64,
}

impl Budget {
    /// Definitions are sent with every request, so they get a tenth of the model's context.
    pub(crate) fn of(context: u32) -> Self {
        Self {
            tools: TOOLS,
            tokens: u64::from(context) / 10,
        }
    }
}

/// Shown beside the list, so the limit is known before it is reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub tools: usize,
    pub tokens: u64,
    pub max_tools: usize,
    pub max_tokens: u64,
    /// Marked as common. Only these are offered directly above the limits.
    pub common: usize,
}

pub(crate) struct Entry {
    /// `mcp__zonecodeMcp__<label>__<alias>`: looked up as a whole, never taken apart.
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub read_only: bool,
    /// Marked by the user: offered directly even if the others have to be searched for.
    pub common: bool,
    pub target: Target,
    /// Compiled once. Both the permission request and the call are compared through it.
    schema: Option<Schema>,
}

/// What a call needs beyond its arguments. Holds nothing secret.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    pub label: String,
    /// The service's own name of the tool.
    pub tool: String,
    /// Digest of the saved list this definition comes from.
    pub saved: String,
}

#[derive(Default)]
pub(crate) struct Catalog {
    /// Sorted by name, so the same tools always give the same request prefix.
    entries: Vec<Entry>,
    revision: Revision,
    digest: String,
    tokens: u64,
}

/// An estimate that errs on the high side for Chinese text.
pub(super) fn tokens(text: &str) -> u64 {
    let wide = text.chars().filter(|c| !c.is_ascii()).count() as u64;
    let plain = text.bytes().filter(u8::is_ascii).count() as u64;
    wide + plain.div_ceil(4)
}

impl Catalog {
    pub(crate) fn build(
        config: &Config,
        revision: &str,
        area: Option<Area>,
        snapshot: impl Fn(&str, &State) -> Option<Snapshot>,
    ) -> Self {
        let mut entries = Vec::new();
        for (label, state) in config.state.iter().filter(|(_, state)| {
            state.enabled && area.is_none_or(|area| !state.off.contains(&area))
        }) {
            let Some(snapshot) = snapshot(label, state) else {
                continue;
            };
            for tool in snapshot.tools {
                if tool.problem.is_some() || state.disabled.contains(&tool.name) {
                    continue;
                }
                entries.push(Entry {
                    common: state.common.contains(&tool.name),
                    schema: Schema::compile(&tool.input_schema).ok(),
                    target: Target {
                        label: label.clone(),
                        tool: tool.name,
                        saved: state.tools.clone(),
                    },
                    name: format!("{PREFIX}{label}__{}", tool.alias),
                    description: tool.description,
                    input_schema: tool.input_schema,
                    read_only: tool.read_only,
                });
            }
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let mut hash = Sha256::new();
        let mut total = 0;
        for entry in &entries {
            let text = entry.definition(&entry.name).to_string();
            total += tokens(&text);
            hash.update(text);
            hash.update([0]);
        }
        Self {
            entries,
            revision: revision.to_owned(),
            digest: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
            tokens: total,
        }
    }

    /// What one area gets, or all tools of the workspace. An unreadable configuration offers no tools and leaves the
    /// chat working. An unchanged one keeps the earlier result.
    pub(crate) fn load(
        store: &Store,
        project: Uuid,
        area: Option<Area>,
        previous: Option<&Arc<Self>>,
    ) -> Arc<Self> {
        let Ok((config, revision)) = service::load(store, project) else {
            return Arc::default();
        };
        if let Some(previous) = previous.filter(|p| !revision.is_empty() && p.revision == revision)
        {
            return previous.clone();
        }
        Arc::new(Self::build(&config, &revision, area, |label, _| {
            service::snapshot(store, project, &config, label)
                .ok()
                .flatten()
        }))
    }

    /// Look up a full name as the model used it.
    pub(crate) fn find(&self, name: &str) -> Option<&Entry> {
        let at = self
            .entries
            .binary_search_by(|e| e.name.as_str().cmp(name))
            .ok()?;
        Some(&self.entries[at])
    }

    pub(super) fn position(&self, name: &str) -> Option<(usize, &Entry)> {
        let at = self
            .entries
            .binary_search_by(|e| e.name.as_str().cmp(name))
            .ok()?;
        Some((at, &self.entries[at]))
    }

    pub(super) fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Number and size of the tools marked as common.
    pub(super) fn common(&self) -> (usize, u64) {
        let common = self.entries.iter().filter(|entry| entry.common);
        let sizes = common.map(|entry| tokens(&entry.definition(&entry.name).to_string()));
        sizes.fold((0, 0), |(count, sum), size| (count + 1, sum + size))
    }

    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn fits(&self, budget: Budget) -> bool {
        self.entries.len() <= budget.tools && self.tokens <= budget.tokens
    }

    pub(crate) fn usage(&self, budget: Budget) -> Usage {
        Usage {
            tools: self.entries.len(),
            tokens: self.tokens,
            max_tools: budget.tools,
            max_tokens: budget.tokens,
            common: self.common().0,
        }
    }

    /// The answer to the CLI's tools/list, by the names inside our own server.
    pub(crate) fn definitions(&self) -> Value {
        self.entries
            .iter()
            .map(|entry| {
                let mut tool = entry.definition(&entry.name[PREFIX.len()..]);
                tool["annotations"] = json!({"readOnlyHint":entry.read_only});
                tool
            })
            .chain(super::search::definitions(self))
            .collect()
    }
}

impl Entry {
    /// The same conversion the CLI applies, so that both sides of a comparison match.
    pub(crate) fn coerce(&self, arguments: &Value) -> Value {
        match &self.schema {
            Some(schema) => schema.coerce(arguments.clone()),
            None => arguments.clone(),
        }
    }

    pub(crate) fn check(&self, arguments: &Value) -> Result<(), String> {
        match &self.schema {
            Some(schema) => schema.check(arguments),
            None => Err("The input schema cannot be checked.".into()),
        }
    }

    pub(super) fn parts(&self, at: usize) -> (usize, Cow<'_, str>, Cow<'_, Value>) {
        (
            at,
            self.description.as_str().into(),
            Cow::Borrowed(&self.input_schema),
        )
    }

    fn definition(&self, name: &str) -> Value {
        json!({"name":name,"description":self.description,"inputSchema":self.input_schema})
    }
}

#[cfg(test)]
mod tests {
    use super::super::search::Offer;
    use super::super::snapshot::tests::{item, snapshot};
    use super::*;
    use serde_json::value::RawValue;

    fn config(services: &[(&str, bool, &[&str])]) -> Config {
        let mut config = Config::default();
        for (label, enabled, disabled) in services {
            let content = RawValue::from_string("{}".into()).unwrap();
            config.servers.insert((*label).into(), content);
            config.state.insert(
                (*label).into(),
                State {
                    enabled: *enabled,
                    preset: None,
                    tools: String::new(),
                    disabled: disabled.iter().map(ToString::to_string).collect(),
                    common: vec![],
                    off: vec![],
                },
            );
        }
        config
    }

    fn names(body: &Value) -> Vec<&str> {
        let tools = body["tools"].as_array().unwrap();
        tools.iter().map(|t| t["name"].as_str().unwrap()).collect()
    }

    #[test]
    fn only_enabled_and_usable_tools_are_offered_in_a_fixed_order() {
        let saved = snapshot(vec![
            item("z", json!({})),
            item("a", json!({"x":{"type":"integer"}})),
            item("off", json!({})),
            json!({"name":"broken"}),
        ]);
        let config = config(&[
            ("one", true, &["off"]),
            ("two", false, &[]),
            ("gone", true, &[]),
        ]);
        let read = |label: &str, _: &State| (label != "gone").then(|| saved.clone());
        let catalog = Catalog::build(&config, "r", None, read);
        let listed = catalog.definitions();
        let names: Vec<_> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["one__a", "one__z", "find_tools", "call_tool"]);
        assert_eq!(listed[0]["annotations"]["readOnlyHint"], false);
        assert_eq!(
            catalog.digest(),
            Catalog::build(&config, "s", None, read).digest()
        );
    }

    #[test]
    fn requests_carry_exactly_the_tools_of_their_turn() {
        let long = "说明".repeat(2000);
        let mut first = item("a", json!({"x":{"type":"integer"}}));
        first["description"] = json!(long);
        let saved = snapshot(vec![item("b", json!({})), first]);
        let catalog = Arc::new(Catalog::build(
            &config(&[("db", true, &[])]),
            "r",
            None,
            |_, _| Some(saved.clone()),
        ));
        let offer = Offer::new(catalog, Budget::of(1_000_000), Default::default());
        let refresh = Offer::refresh;
        let ours = |name: &str| json!({"name":format!("{PREFIX}{name}"),"description":"cut","input_schema":{}});
        let source = json!({"tools":[
            ours("db__b"), {"name":"Read"}, ours("db__removed"), ours("db__a"), ours("db__a"),
            {"name":"mcp__other__x"}, {"name":"Bash","cache_control":{"type":"ephemeral"}}
        ]});
        let mut body = source.clone();
        refresh(&mut body, offer.as_ref());
        assert_eq!(
            names(&body),
            [
                "Read",
                "mcp__other__x",
                "Bash",
                "mcp__zonecodeMcp__db__a",
                "mcp__zonecodeMcp__db__b"
            ]
        );
        assert_eq!(body["tools"][3]["description"], json!(long));
        assert_eq!(
            body["tools"][3]["input_schema"]["properties"]["x"]["type"],
            "integer"
        );
        assert_eq!(body["tools"][2]["cache_control"]["type"], "ephemeral");
        // Order in the CLI's list has no influence.
        let mut other = source.clone();
        other["tools"].as_array_mut().unwrap().reverse();
        refresh(&mut other, offer.as_ref());
        assert_eq!(names(&body)[3..], names(&other)[3..]);
        {
            let mut body = source.clone();
            refresh(&mut body, None);
            assert_eq!(names(&body), ["Read", "mcp__other__x", "Bash"]);
        }
        let mut plain = json!({"messages":[]});
        refresh(&mut plain, offer.as_ref());
        assert_eq!(plain, json!({"messages":[]}));
    }

    #[test]
    fn the_budget_counts_tools_and_text() {
        let many = |n: usize| {
            let items = (0..n).map(|i| item(&format!("t{i}"), json!({}))).collect();
            Catalog::build(&config(&[("db", true, &[])]), "r", None, move |_, _| {
                Some(snapshot(Vec::clone(&items)))
            })
        };
        let budget = Budget::of(200_000);
        assert_eq!((budget.tools, budget.tokens), (100, 20_000));
        assert!(many(100).fits(budget) && !many(101).fits(budget));
        assert!(!many(100).fits(Budget::of(8_000)));
        let usage = many(2).usage(budget);
        assert_eq!((usage.tools, usage.max_tools), (2, 100));
        assert!((20..200).contains(&usage.tokens), "{usage:?}");
        assert_eq!((tokens("abcd"), tokens("中文"), tokens("a")), (1, 2, 1));
    }
}
