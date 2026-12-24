use super::*;

pub(crate) fn item(name: &str, properties: Value) -> Value {
    json!({"name":name,"description":"d","inputSchema":{"type":"object","properties":properties}})
}

pub(crate) fn snapshot(items: Vec<Value>) -> Snapshot {
    Snapshot {
        schema_version: VERSION,
        protocol: "2025-06-18".into(),
        server: "s 1".into(),
        read_at: 1,
        tools: tools("mysql", items).unwrap(),
    }
}

#[test]
fn aliases_are_short_unique_and_stable() {
    let long = "query_every_table_in_the_selected_database_and_report";
    let names: Vec<String> = ["list_tables", "db.query", "db/query", "查询", long]
        .map(Into::into)
        .into();
    let made = aliases("mysql", &names);
    assert_eq!(made[0], "list_tables");
    assert_eq!(made.iter().collect::<HashSet<_>>().len(), names.len());
    for alias in &made {
        let full = format!("{PREFIX}mysql__{alias}");
        assert!(full.len() <= NAME, "{full}");
        assert!(
            full.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        );
    }
    assert!(made[4].starts_with("query_every_table"));
    // Neither the order nor the other tools matter.
    let mut reversed = names.clone();
    reversed.reverse();
    let mut again = aliases("mysql", &reversed);
    again.reverse();
    assert_eq!(made, again);
    assert_eq!(aliases("mysql", &names[1..2])[0], made[1]);
    // A service cannot take over another tool's short name.
    let taken = aliases("mysql", &["db.query".into(), made[1].clone()]);
    assert_eq!(taken[1], made[1]);
    assert_ne!(taken[0], taken[1]);
    // The longest allowed label still leaves room for a readable part and the suffix.
    let label = "l".repeat(24);
    let tight = &aliases(&label, &[long.into()])[0];
    assert_eq!(PREFIX.len() + label.len() + 2 + tight.len(), NAME);
}

#[test]
fn one_bad_tool_does_not_affect_the_others() {
    let mut reader = item("read", json!({}));
    reader["annotations"] = json!({"readOnlyHint":true});
    let mut mixed = item("mixed", json!({}));
    mixed["annotations"] = json!({"readOnlyHint":true,"destructiveHint":true});
    let mut wordy = item("wordy", json!({}));
    wordy["description"] = json!("说".repeat(DESCRIPTION));
    let all = snapshot(vec![
        reader,
        mixed,
        wordy,
        item("twice", json!({})),
        item("twice", json!({"x":{}})),
        json!({"name":"none"}),
        item("remote", json!({"x":{"$ref":"https://fixture.invalid/s"}})),
    ]);
    let state: Vec<_> = all
        .tools
        .iter()
        .map(|t| (&*t.name, t.read_only, t.problem.is_some()))
        .collect();
    assert_eq!(
        state,
        [
            ("read", true, false),
            ("mixed", false, false),
            ("wordy", false, false),
            ("twice", false, true),
            ("none", false, true),
            ("remote", false, true),
        ]
    );
    assert!(all.tools[2].description.len() < DESCRIPTION + 32);
    assert!(all.tools[2].description.ends_with("[truncated]"));
    for bad in [json!({}), json!({"name":""}), json!({"name":"a\nb"})] {
        assert_eq!(tools("mysql", vec![bad]), Err(Issue::Protocol));
    }
}

#[test]
fn a_restart_compares_what_decides_the_call() {
    let saved = snapshot(vec![item("q", json!({"a":{"type":"string"},"b":{}}))]);
    let same: Value = serde_json::from_str(
        r#"{"inputSchema":{"properties":{"b":{},"a":{"type":"string"}},"type":"object"},"description":"new words","name":"q"}"#,
    )
    .unwrap();
    assert_eq!(saved.check(&snapshot(vec![same.clone()]), "q"), Check::Same);
    let mut marked = same.clone();
    marked["annotations"] = json!({"readOnlyHint":true});
    for items in [
        vec![item("q", json!({"a":{"type":"integer"},"b":{}}))],
        vec![marked],
        vec![same.clone(), same],
    ] {
        assert_eq!(saved.check(&snapshot(items), "q"), Check::Changed);
    }
    let other = snapshot(vec![item("Q", json!({}))]);
    assert_eq!(saved.check(&other, "q"), Check::Missing);
    assert_eq!(saved.check(&other, "Q"), Check::Changed);
}

#[test]
fn an_edited_file_is_refused() {
    let saved = snapshot(vec![item("q", json!({}))]);
    let (data, digest) = saved.encode();
    assert!(digest.starts_with("sha256-") && digest.len() == 71);
    assert_eq!(Snapshot::decode(&data, &digest), Some(saved.clone()));
    let mut edited = data.clone();
    edited.push(b'\n');
    assert_eq!(Snapshot::decode(&edited, &digest), None);
    let newer = Snapshot {
        schema_version: VERSION + 1,
        ..saved
    };
    let (data, digest) = newer.encode();
    assert_eq!(Snapshot::decode(&data, &digest), None);
}
