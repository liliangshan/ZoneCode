//! Tool arguments are checked against the complete definition kept in the local snapshot.
use jsonschema::{PatternOptions, Validator};
use serde_json::{Number, Value};

const SCHEMA_LIMIT: usize = 64 * 1024;
const ARGUMENT_LIMIT: usize = 64 * 1024;
const DEPTH: usize = 32;
/// Compiled size of one pattern. The engine runs in linear time, so no pattern can hang a call.
const PATTERN: usize = 1024 * 1024;

pub(crate) struct Schema {
    rules: Validator,
    /// Only declared top-level arguments are ever converted.
    kinds: Vec<(String, Kind)>,
}

/// The one type a string argument may be converted to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Object,
    Array,
    Integer,
    Number,
    Boolean,
    /// The definition says nothing about the type.
    Any,
}

/// Collect type names the way the CLI does: `type`, else `$ref`, else `anyOf` or `oneOf`.
fn types<'a>(root: &'a Value, schema: &'a Value, depth: usize, out: &mut Vec<&'a str>) {
    if depth == 0 {
        return;
    }
    if let Some(kind) = schema.get("type") {
        match kind {
            Value::Array(kinds) => out.extend(kinds.iter().filter_map(Value::as_str)),
            kind => out.extend(kind.as_str()),
        }
    } else if let Some(target) = schema["$ref"].as_str() {
        if let Some(target) = target.strip_prefix('#').and_then(|p| root.pointer(p)) {
            types(root, target, depth - 1, out);
        }
    } else if let Some(options) = schema["anyOf"]
        .as_array()
        .or_else(|| schema["oneOf"].as_array())
    {
        for option in options {
            types(root, option, depth - 1, out);
        }
    }
}

fn kind(root: &Value, schema: &Value) -> Option<Kind> {
    const NOTES: [&str; 8] = [
        "$comment",
        "default",
        "deprecated",
        "description",
        "examples",
        "readOnly",
        "title",
        "writeOnly",
    ];
    if schema
        .as_object()?
        .keys()
        .all(|key| NOTES.contains(&key.as_str()))
    {
        return Some(Kind::Any);
    }
    let mut found = Vec::new();
    types(root, schema, 8, &mut found);
    if found.contains(&"string") {
        return None;
    }
    // Structures come before scalars; otherwise the first one listed decides.
    let name = found
        .iter()
        .find(|name| matches!(**name, "object" | "array"))
        .or_else(|| found.iter().find(|name| **name != "null"))?;
    match *name {
        "object" => Some(Kind::Object),
        "array" => Some(Kind::Array),
        "integer" => Some(Kind::Integer),
        "number" => Some(Kind::Number),
        "boolean" => Some(Kind::Boolean),
        _ => None,
    }
}

/// The CLI keeps numbers as doubles, so 5.0 arrives as 5 and huge integers are rounded.
fn double(value: f64) -> Option<Number> {
    if value.fract() == 0.0 && value.abs() < 9_223_372_036_854_775_808.0 {
        return Some(Number::from(value as i64));
    }
    Number::from_f64(value)
}

fn doubles(value: Value) -> Value {
    match value {
        Value::Number(n) => Value::Number(n.as_f64().and_then(double).unwrap_or(n)),
        Value::Array(items) => items.into_iter().map(doubles).collect(),
        Value::Object(fields) => fields.into_iter().map(|(k, v)| (k, doubles(v))).collect(),
        plain => plain,
    }
}

/// A number is converted only when printing it again gives the same text. This keeps
/// identifiers such as "05" or a 20-digit key intact.
fn number(text: &str) -> Option<Value> {
    let value: f64 = text.parse().ok().filter(|v: &f64| v.is_finite())?;
    let size = value.abs();
    let printed = if value == 0.0 {
        "0".into()
    } else if (1e-6..1e21).contains(&size) {
        value.to_string()
    } else {
        let text = format!("{value:e}");
        if size >= 1.0 {
            text.replace('e', "e+")
        } else {
            text
        }
    };
    (printed == text).then(|| double(value).map(Value::Number))?
}

fn convert(kind: Kind, text: &str) -> Option<Value> {
    let parsed = || serde_json::from_str::<Value>(text).ok().map(doubles);
    match kind {
        Kind::Object => parsed().filter(Value::is_object),
        Kind::Array => parsed().filter(Value::is_array),
        Kind::Boolean => parsed().filter(Value::is_boolean),
        Kind::Number => number(text),
        Kind::Integer => number(text).filter(|v| v.as_f64().is_some_and(|v| v.fract() == 0.0)),
        Kind::Any => number(text)
            .or_else(|| parsed().filter(|v| v.is_object() || v.is_array() || v.is_boolean())),
    }
}

fn within(value: &Value, depth: usize) -> bool {
    depth > 0
        && match value {
            Value::Array(items) => items.iter().all(|v| within(v, depth - 1)),
            Value::Object(fields) => fields.values().all(|v| within(v, depth - 1)),
            _ => true,
        }
}

fn brief(text: impl ToString) -> String {
    text.to_string().chars().take(200).collect()
}

impl Schema {
    /// A definition we cannot check completely makes that one tool unavailable, with a reason
    /// for the user. External references are refused instead of being fetched.
    pub(crate) fn compile(schema: &Value) -> Result<Self, String> {
        if schema["type"] != "object" {
            return Err("The input schema must describe an object.".into());
        }
        if schema.to_string().len() > SCHEMA_LIMIT || !within(schema, DEPTH) {
            return Err("The input schema is too large or too deeply nested.".into());
        }
        jsonschema::options()
            .with_pattern_options(PatternOptions::regex().size_limit(PATTERN))
            .build(schema)
            .map(|rules| Self {
                rules,
                kinds: schema["properties"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(name, rule)| Some((name.clone(), kind(schema, rule)?)))
                    .collect(),
            })
            .map_err(brief)
    }

    /// Convert strings exactly as the CLI does before it calls back. Compare, show and run
    /// only the converted value. Converting twice changes nothing more.
    pub(crate) fn coerce(&self, arguments: Value) -> Value {
        let mut arguments = doubles(arguments);
        for (name, kind) in &self.kinds {
            if let Some(value) = arguments.get_mut(name)
                && let Some(converted) = value.as_str().and_then(|text| convert(*kind, text))
            {
                *value = converted;
            }
        }
        arguments
    }

    /// The arguments to run, or a reason the model can act on.
    pub(crate) fn prepare(&self, arguments: Value) -> Result<Value, String> {
        let arguments = self.coerce(arguments);
        self.check(&arguments).map(|()| arguments)
    }

    /// Name the failing field and rule for the model. Argument values are never repeated.
    pub(crate) fn check(&self, arguments: &Value) -> Result<(), String> {
        if !arguments.is_object() {
            return Err("The arguments must be an object.".into());
        }
        if arguments.to_string().len() > ARGUMENT_LIMIT || !within(arguments, DEPTH) {
            return Err("The arguments are too large or too deeply nested.".into());
        }
        let Err(error) = self.rules.validate(arguments) else {
            return Ok(());
        };
        let path = error.instance_path().to_string();
        let field = if path.is_empty() { "/" } else { &path };
        Err(brief(format!("{field}: {}", error.masked())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema(properties: Value) -> Value {
        json!({"type":"object","properties":properties})
    }

    #[test]
    fn nested_arguments_are_checked_and_values_are_not_repeated() {
        let mut source = schema(json!({
            "filter":{"type":"object","required":["id"],"additionalProperties":false,
                "properties":{"id":{"type":"integer","minimum":1}}},
            "mode":{"anyOf":[{"$ref":"#/$defs/mode"},{"type":"null"}]},
            "tags":{"type":"array","maxItems":2,"items":{"type":"string","pattern":"^[a-z]+$"}}
        }));
        source["$defs"] = json!({"mode":{"enum":["fast","full"]}});
        source["required"] = json!(["filter"]);
        source["additionalProperties"] = json!(false);
        let rules = Schema::compile(&source).unwrap();
        for good in [
            json!({"filter":{"id":1}}),
            json!({"filter":{"id":2},"mode":null,"tags":["a","b"]}),
        ] {
            assert_eq!(rules.check(&good), Ok(()));
        }
        for (bad, field) in [
            (json!({}), "/: "),
            (json!({"filter":{"id":0}}), "/filter/id: "),
            (json!({"filter":{"id":"PRIVATE"}}), "/filter/id: "),
            (json!({"filter":{"id":1},"mode":"PRIVATE"}), "/mode: "),
            (json!({"filter":{"id":1},"tags":["PRIVATE"]}), "/tags/0: "),
            (json!({"filter":{"id":1},"tags":["a","b","c"]}), "/tags: "),
            (json!({"filter":{"id":1},"other":1}), "/: "),
        ] {
            let message = rules.check(&bad).unwrap_err();
            assert!(message.starts_with(field), "{message}");
            assert!(!message.contains("PRIVATE"), "{message}");
        }
        assert!(rules.check(&json!([])).is_err());
    }

    #[test]
    fn unsupported_definitions_are_refused_without_io() {
        let mut deep = json!({"type":"string"});
        for _ in 0..40 {
            deep = json!({"type":"array","items":deep});
        }
        for source in [
            json!({"type":"string"}),
            json!({"type":"object","required":"id"}),
            schema(json!({"x":{"type":"objekt"}})),
            schema(json!({"x":{"$ref":"https://fixture.invalid/schema.json"}})),
            schema(json!({"x":{"$ref":"file:///etc/hosts"}})),
            schema(json!({"x":{"$ref":"#/$defs/missing"}})),
            schema(json!({"x":{"type":"string","pattern":"^(?=a)a"}})),
            schema(json!({"x":{"type":"string","pattern":"(a{1000}){1000}"}})),
            schema(json!({"x":deep})),
            schema(json!({"x":{"description":"D".repeat(SCHEMA_LIMIT)}})),
        ] {
            assert!(Schema::compile(&source).is_err());
        }
    }

    #[test]
    fn older_drafts_and_costly_patterns_are_handled() {
        let mut source =
            schema(json!({"pair":{"type":"array","items":[{"type":"integer"},{"type":"string"}]}}));
        source["$schema"] = json!("http://json-schema.org/draft-07/schema#");
        let rules = Schema::compile(&source).unwrap();
        assert!(rules.check(&json!({"pair":[1,"a"]})).is_ok());
        assert!(rules.check(&json!({"pair":["a",1]})).is_err());

        let rules = Schema::compile(&schema(json!({"x":{"pattern":"^(a+)+$"}}))).unwrap();
        let started = std::time::Instant::now();
        assert!(
            rules
                .check(&json!({"x":format!("{}!", "a".repeat(30_000))}))
                .is_err()
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert!(
            rules
                .check(&json!({"x":"a".repeat(ARGUMENT_LIMIT)}))
                .is_err()
        );
    }

    #[test]
    fn strings_are_converted_exactly_like_the_cli_does() {
        let table: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/mcp-coercion.json"))
                .unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(cases.len() > 30);
        for case in cases {
            let mut source = schema(json!({"x":case["schema"]}));
            source["$defs"] = table["$defs"].clone();
            let rules = Schema::compile(&source).unwrap();
            let change = case["change"].as_array().unwrap().iter();
            let keep = case["keep"].as_array().unwrap().iter();
            for (sent, expected) in change
                .map(|pair| (&pair[0], &pair[1]))
                .chain(keep.map(|value| (value, value)))
            {
                let once = rules.coerce(json!({"x":sent}));
                assert_eq!(once, json!({"x":doubles(expected.clone())}), "{case}");
            }
        }
    }

    #[test]
    fn only_converted_arguments_are_checked_and_run() {
        let mut source = schema(json!({"limit":{"type":"integer","maximum":10}}));
        source["required"] = json!(["limit"]);
        let rules = Schema::compile(&source).unwrap();
        assert_eq!(rules.prepare(json!({"limit":"5"})), Ok(json!({"limit":5})));
        assert_eq!(
            rules.prepare(json!({"limit":5.0,"other":"6"})),
            Ok(json!({"limit":5,"other":"6"}))
        );
        for bad in [
            json!({"limit":"50"}),
            json!({"limit":"5.0"}),
            json!({}),
            json!("5"),
        ] {
            assert!(rules.prepare(bad).is_err());
        }
        // A definition that refers to itself has no type, and must not loop.
        let looped = schema(json!({"x":{"$ref":"#/properties/x"}}));
        if let Ok(rules) = Schema::compile(&looped) {
            assert_eq!(rules.coerce(json!({"x":"5"})), json!({"x":"5"}));
        }
    }
}
