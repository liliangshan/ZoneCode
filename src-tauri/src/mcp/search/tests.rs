use super::super::{
    catalog::Catalog,
    service::{Config, State},
    snapshot::tests::{item, snapshot},
};
use super::*;
use serde_json::value::RawValue;

fn catalog(tools: Vec<Value>, common: &[&str]) -> Arc<Catalog> {
    let mut config = Config::default();
    let content = RawValue::from_string("{}".into()).unwrap();
    config.servers.insert("db".into(), content);
    let state = State {
        enabled: true,
        preset: None,
        tools: "v1".into(),
        disabled: vec![],
        common: common.iter().map(ToString::to_string).collect(),
        off: vec![],
    };
    config.state.insert("db".into(), state);
    let saved = snapshot(tools);
    Arc::new(Catalog::build(&config, "r", None, |_, _| {
        Some(saved.clone())
    }))
}

fn many(count: usize) -> Vec<Value> {
    let mut tools: Vec<_> = (0..count)
        .map(|n| item(&format!("extra_{n}"), json!({})))
        .collect();
    let mut table = item("list_tables", json!({"database":{"type":"string"}}));
    table["description"] = json!("Lists every table of a database");
    let mut query = item("sql_query", json!({"limit":{"type":"integer"}}));
    query["description"] = json!("Run one SELECT statement");
    tools.extend([table, query]);
    tools
}

fn offer(catalog: &Arc<Catalog>) -> Offer {
    Offer::new(catalog.clone(), Budget::of(200_000), Found::default()).unwrap()
}

fn sent(offer: &Offer) -> Vec<String> {
    let listed = offer.catalog.definitions();
    let rows: Vec<_> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|t| json!({"name":format!("{PREFIX}{}", t["name"].as_str().unwrap())}))
        .collect();
    let mut body = json!({ "tools": rows });
    Offer::refresh(&mut body, Some(offer));
    let tools = body["tools"].as_array().unwrap().iter();
    tools
        .map(|t| t["name"].as_str().unwrap()[PREFIX.len()..].to_owned())
        .collect()
}

fn found(offer: &Offer, query: Value) -> Vec<String> {
    let answer: Value = serde_json::from_str(&offer.find(&query).unwrap()).unwrap();
    let tools = answer["tools"].as_array().unwrap().iter();
    tools
        .map(|t| t["tool_name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn only_a_list_above_the_limit_is_searched() {
    let small = offer(&catalog(many(98), &[]));
    assert_eq!(sent(&small).len(), 100);
    assert!(!sent(&small).iter().any(|name| name == FIND || name == CALL));
    // Not offered, so not usable either.
    assert!(
        small
            .resolve("mcp__zonecodeMcp__find_tools", &json!({"query":"x"}))
            .is_none()
    );

    let large = offer(&catalog(many(99), &["sql_query"]));
    assert_eq!(sent(&large), ["db__sql_query", "call_tool", "find_tools"]);
    // Too many common ones: none of them, rather than an arbitrary part.
    let names: Vec<_> = (0..99).map(|n| format!("extra_{n}")).collect();
    let all: Vec<_> = names.iter().map(String::as_str).collect();
    assert_eq!(
        sent(&offer(&catalog(many(99), &all))),
        ["call_tool", "find_tools"]
    );
    // A tiny model cannot even take the search tools.
    let tiny = Budget::of(1_000);
    assert!(Offer::new(catalog(many(99), &[]), tiny, Found::default()).is_none());
    assert!(Offer::new(Arc::default(), Budget::of(200_000), Found::default()).is_none());
}

#[test]
fn searching_ranks_names_first_and_pages_in_a_fixed_order() {
    let offer = offer(&catalog(many(120), &[]));
    assert_eq!(
        found(&offer, json!({"query":"list_tables"}))[0],
        "db__list_tables"
    );
    // Chinese words find English descriptions.
    assert_eq!(
        found(&offer, json!({"query":"有哪些数据库表"}))[0],
        "db__list_tables"
    );
    assert_eq!(
        found(&offer, json!({"query":"查询 SQL"}))[0],
        "db__sql_query"
    );
    let first = offer.find(&json!({"query":"extra"})).unwrap();
    assert_eq!(
        first,
        offer.find(&json!({"query":"extra","page":1})).unwrap()
    );
    let value: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(
        (&value["total"], &value["nextPage"]),
        (&json!(120), &json!(2))
    );
    let second = found(&offer, json!({"query":"extra","page":"2"}));
    assert_eq!(second.len(), PAGE);
    assert!(!first.contains(&format!("\"{}\"", second[0])));
    assert!(found(&offer, json!({"query":"extra","page":99})).is_empty());
    assert!(found(&offer, json!({"query":"zzz"})).is_empty());
    for bad in [
        json!({}),
        json!({"query":" "}),
        json!({"query":"x","page":0}),
        json!({"query":"x".repeat(501)}),
    ] {
        assert!(offer.find(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_tool_is_known_after_its_definition_was_shown_and_until_that_changes() {
    let catalog = catalog(many(120), &["sql_query"]);
    let shared = Found::default();
    let turn = || Offer::new(catalog.clone(), Budget::of(200_000), shared.clone()).unwrap();
    let known = |offer: &Offer, tool: &str| {
        let name = format!("{PREFIX}db__{tool}");
        offer.known(offer.catalog.find(&name).unwrap()).is_ok()
    };
    let offer = turn();
    assert!(known(&offer, "sql_query") && !known(&offer, "list_tables"));
    found(&offer, json!({"query":"list_tables"}));
    // The next turn of the same conversation remembers it, another conversation does not.
    assert!(known(&turn(), "list_tables") && !known(&turn(), "extra_9"));
    let other = Offer::new(catalog.clone(), Budget::of(200_000), Found::default()).unwrap();
    assert!(!known(&other, "list_tables"));
    // The saved list was replaced meanwhile.
    for saved in shared.lock().unwrap().values_mut() {
        *saved = "v0".into();
    }
    assert!(!known(&turn(), "list_tables") && known(&turn(), "sql_query"));
}

#[test]
fn both_spellings_of_a_wrapped_call_compare_equal() {
    let offer = offer(&catalog(many(120), &[]));
    let call = format!("{PREFIX}{CALL}");
    let input = |arguments: Value, name: &str| {
        let (wanted, input) = offer
            .resolve(&call, &json!({"tool_name":name,"arguments":arguments}))
            .unwrap();
        let Wanted::Tool(entry) = wanted else {
            panic!()
        };
        (entry.target.tool.clone(), input)
    };
    let plain = input(json!({"limit":5}), "db__sql_query");
    assert_eq!(plain, ("sql_query".into(), json!({"limit":5})));
    // The CLI turns text into an object and a number before it calls back.
    assert_eq!(
        input(json!(r#"{"limit":"5"}"#), "mcp__zonecodeMcp__db__sql_query"),
        plain
    );
    for arguments in [
        json!({"tool_name":"db__gone","arguments":{}}),
        json!({}),
        json!([]),
    ] {
        let resolved = offer.resolve(&call, &arguments).unwrap();
        assert!(matches!(resolved.0, Wanted::Nothing));
    }
}

#[test]
fn an_oversized_definition_is_named_but_cannot_be_called() {
    let mut tools = many(120);
    let sized = |name: &str, size: usize| {
        item(
            name,
            json!({"x":{"type":"string","description":"x".repeat(size)}}),
        )
    };
    tools.push(sized("huge_one", RESULT));
    for n in 0..3 {
        tools.push(sized(&format!("large_{n}"), RESULT / 2 - 500));
    }
    let offer = offer(&catalog(tools, &[]));
    let answer = offer.find(&json!({"query":"huge_one"})).unwrap();
    assert!(answer.contains("too large") && answer.len() < 1000);
    let huge = offer
        .catalog
        .find("mcp__zonecodeMcp__db__huge_one")
        .unwrap();
    assert!(offer.known(huge).is_err());
    let answer = offer.find(&json!({"query":"large"})).unwrap();
    assert!(answer.len() <= RESULT + 500 && answer.contains("left out"));
    let third = offer.catalog.find("mcp__zonecodeMcp__db__large_2").unwrap();
    assert!(offer.known(third).is_err());
}
