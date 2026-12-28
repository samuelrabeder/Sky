//! Argument schemas of tools Sky did not write.
//!
//! [`crate::schema`] refuses what it cannot check. Servers use more of JSON
//! Schema than that, so [`relax`] rewrites their schemas into the supported
//! subset. The result only ever allows more than the original: the server
//! checks the arguments itself, and what was left out is told to the model
//! in the description.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};
use sky_providers::{json_depth_at_most, json_len, MAX_JSON_DEPTH, MAX_SCHEMA_BYTES};

use crate::schema::Schema;

/// Nesting beyond which a schema allows anything.
const MAX_DEPTH: usize = 12;
/// Subschemas looked at in total; references can multiply them.
const MAX_NODES: usize = 2_000;
const MAX_HINT_CHARS: usize = 300;

/// Keywords passed on as they are.
const KEPT: [&str; 16] = [
    "type",
    "required",
    "enum",
    "const",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "title",
    "description",
    "default",
    "examples",
];
/// Keywords that are dropped but worth telling the model about.
const HINTED: [&str; 4] = ["format", "pattern", "prefixItems", "not"];

/// Rewrites `schema` so that [`crate::ToolRegistry`] accepts it. The root is
/// always an object schema; one that cannot be used at all becomes "any
/// object".
pub fn relax(schema: &Value) -> Value {
    let mut nodes = 0;
    let out = Relaxer {
        root: schema,
        nodes: &mut nodes,
    }
    .at(schema, 0);
    let usable = out.get("type").and_then(Value::as_str) == Some("object")
        && json_depth_at_most(&out, MAX_JSON_DEPTH)
        && json_len(&out) <= MAX_SCHEMA_BYTES
        && Schema::compile(&out).is_ok();
    if usable {
        out
    } else {
        json!({"type": "object"})
    }
}

struct Relaxer<'a> {
    root: &'a Value,
    nodes: &'a mut usize,
}

impl Relaxer<'_> {
    fn at(&mut self, schema: &Value, depth: usize) -> Value {
        *self.nodes += 1;
        let map = match schema {
            Value::Bool(_) => return schema.clone(),
            Value::Object(map) if depth <= MAX_DEPTH && *self.nodes <= MAX_NODES => map,
            _ => return json!({}),
        };
        let mut out = Map::new();
        for key in KEPT {
            if let Some(v) = map.get(key) {
                out.insert(key.to_owned(), v.clone());
            }
        }
        if let Some(Value::Object(properties)) = map.get("properties") {
            let relaxed = properties
                .iter()
                .map(|(name, s)| (name.clone(), self.at(s, depth + 1)))
                .collect();
            out.insert("properties".into(), Value::Object(relaxed));
        }
        // With members this does not know about, "nothing else" would refuse
        // what the server allows.
        let more_members = ["patternProperties", "$ref", "allOf", "anyOf", "oneOf"]
            .iter()
            .any(|k| map.contains_key(*k));
        if let Some(additional) = map.get("additionalProperties").filter(|_| !more_members) {
            out.insert(
                "additionalProperties".into(),
                self.at(additional, depth + 1),
            );
        }
        // An array here is the old form of `prefixItems`.
        if let Some(items) = map.get("items") {
            if !items.is_array() && !map.contains_key("prefixItems") {
                out.insert("items".into(), self.at(items, depth + 1));
            }
        }
        for key in HINTED {
            if let Some(v) = map.get(key) {
                hint(&mut out, key, v);
            }
        }

        if let Some(target) = map
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|r| r.strip_prefix('#'))
            .and_then(|pointer| self.root.pointer(pointer))
        {
            let target = self.at(target, depth + 1);
            both(&mut out, target);
        }
        for part in map
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let part = self.at(part, depth + 1);
            both(&mut out, part);
        }
        for key in ["anyOf", "oneOf"] {
            if let Some(options) = map.get(key).and_then(Value::as_array) {
                let relaxed: Vec<Value> = options.iter().map(|o| self.at(o, depth + 1)).collect();
                match either(&relaxed) {
                    Some(merged) => both(&mut out, merged),
                    None => hint(&mut out, "one of", &map[key]),
                }
            }
        }
        Value::Object(out)
    }
}

/// Adds the rules of `other` to `out`. Where both have a rule of the same
/// name, `out` keeps its own if they are equal or `other`'s is only text,
/// and drops it otherwise (which allows more).
fn both(out: &mut Map<String, Value>, other: Value) {
    let Value::Object(other) = other else { return };
    for (key, theirs) in other {
        match (key.as_str(), out.get_mut(&key)) {
            (_, None) => {
                out.insert(key, theirs);
            }
            ("title" | "description" | "default" | "examples", Some(_)) => {}
            ("properties", Some(Value::Object(mine))) => {
                for (name, schema) in theirs.as_object().cloned().unwrap_or_default() {
                    match mine.get_mut(&name) {
                        Some(s) if *s != schema => *s = json!({}),
                        Some(_) => {}
                        None => {
                            mine.insert(name, schema);
                        }
                    }
                }
            }
            ("required", Some(Value::Array(mine))) => {
                for name in theirs.as_array().cloned().unwrap_or_default() {
                    if !mine.contains(&name) {
                        mine.push(name);
                    }
                }
            }
            (_, Some(mine)) if *mine == theirs => {}
            _ => {
                out.remove(&key);
            }
        }
    }
    // Each side only knew its own members.
    if out.contains_key("properties") {
        out.remove("additionalProperties");
    }
}

/// One schema for "any of these", or `None` when that would lose rules the
/// model should know about.
fn either(options: &[Value]) -> Option<Value> {
    let is_null = |o: &Value| o == &json!({"type": "null"});
    let real: Vec<&Value> = options.iter().filter(|o| !is_null(o)).collect();
    let nullable = real.len() < options.len();
    if let [only] = real[..] {
        let mut merged = only.as_object()?.clone();
        if nullable {
            if let Some(kind) = merged.get("type") {
                let mut types = type_names(kind)?;
                types.insert("null".into());
                merged.insert("type".into(), json!(types));
            }
            if let Some(Value::Array(allowed)) = merged.get_mut("enum") {
                allowed.push(Value::Null);
            }
            merged.remove("const");
        }
        return Some(Value::Object(merged));
    }
    // Only types: `string | number`.
    let mut types = BTreeSet::new();
    for option in options {
        let option = option.as_object()?;
        if option
            .keys()
            .any(|k| !matches!(k.as_str(), "type" | "title" | "description"))
        {
            return None;
        }
        types.extend(type_names(option.get("type")?)?);
    }
    (!types.is_empty()).then(|| json!({ "type": types }))
}

fn type_names(kind: &Value) -> Option<BTreeSet<String>> {
    match kind {
        Value::String(name) => Some([name.clone()].into()),
        Value::Array(names) => names
            .iter()
            .map(|n| n.as_str().map(str::to_owned))
            .collect(),
        _ => None,
    }
}

fn hint(out: &mut Map<String, Value>, name: &str, rule: &Value) {
    let rule = match rule {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let mut text: String = rule.chars().take(MAX_HINT_CHARS).collect();
    if text.len() < rule.len() {
        text.push('…');
    }
    let before = out
        .get("description")
        .and_then(Value::as_str)
        .map(|d| format!("{d} "))
        .unwrap_or_default();
    out.insert(
        "description".into(),
        json!(format!("{before}({name}: {text})")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(schema: &Value, value: Value) -> usize {
        Schema::compile(schema).unwrap().validate(&value).len()
    }

    #[test]
    fn a_supported_schema_stays_as_it_is() {
        let schema = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "lines": {"type": "array", "items": {"type": "integer", "minimum": 1}}
            },
            "required": ["path"],
            "additionalProperties": false
        });
        assert_eq!(relax(&schema), schema);
    }

    #[test]
    fn optional_values_and_unions_of_types() {
        let relaxed = relax(&json!({
            "type": "object",
            "properties": {
                "limit": {"anyOf": [{"type": "integer", "minimum": 1}, {"type": "null"}], "default": null},
                "id": {"oneOf": [{"type": "string"}, {"type": "number"}]},
                "mode": {"anyOf": [{"enum": ["a", "b"], "type": "string"}, {"type": "null"}]}
            }
        }));
        let p = &relaxed["properties"];
        assert_eq!(p["limit"]["type"], json!(["integer", "null"]));
        assert_eq!(p["limit"]["minimum"], 1);
        assert_eq!(p["id"]["type"], json!(["number", "string"]));
        for ok in [
            json!({"limit": null, "id": 3, "mode": null}),
            json!({"limit": 2, "id": "x", "mode": "a"}),
        ] {
            assert_eq!(errors(&relaxed, ok), 0);
        }
        assert_eq!(
            errors(&relaxed, json!({"limit": 0, "id": true, "mode": "c"})),
            3
        );
    }

    #[test]
    fn references_are_put_in_place() {
        let relaxed = relax(&json!({
            "$defs": {
                "Edit": {"type": "object", "properties": {"old": {"type": "string"}}, "required": ["old"]},
                "Tree": {"type": "object", "properties": {"child": {"$ref": "#/$defs/Tree"}}}
            },
            "type": "object",
            "properties": {
                "edits": {"type": "array", "items": {"$ref": "#/$defs/Edit"}},
                "tree": {"$ref": "#/$defs/Tree"},
                "far": {"$ref": "https://example.com/schema.json"}
            }
        }));
        assert!(relaxed.get("$defs").is_none());
        assert_eq!(errors(&relaxed, json!({"edits": [{}]})), 1);
        assert_eq!(
            errors(&relaxed, json!({"edits": [{"old": "x"}], "far": 1})),
            0
        );
        assert_eq!(
            errors(&relaxed, json!({"tree": {"child": {"child": 1}}})),
            1
        );
    }

    #[test]
    fn what_is_left_out_is_told_to_the_model() {
        let relaxed = relax(&json!({
            "type": "object",
            "properties": {
                "day": {"type": "string", "format": "date", "description": "The day."},
                "target": {"anyOf": [
                    {"type": "object", "properties": {"id": {"type": "string"}}},
                    {"type": "array", "items": {"type": "string"}}
                ]}
            }
        }));
        let p = &relaxed["properties"];
        assert_eq!(p["day"]["description"], "The day. (format: date)");
        assert!(p["day"].get("format").is_none());
        assert!(p["target"]["description"]
            .as_str()
            .unwrap()
            .starts_with("(one of: ["));
        assert_eq!(errors(&relaxed, json!({"target": ["a"]})), 0);
    }

    #[test]
    fn combined_schemas_never_refuse_what_the_original_allows() {
        let relaxed = relax(&json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {"a": {"type": "string"}, "b": {"type": "string"}},
            "allOf": [
                {"properties": {"b": {"maxLength": 3}, "c": {"type": "integer"}}, "required": ["c"], "additionalProperties": true}
            ]
        }));
        assert_eq!(
            errors(&relaxed, json!({"a": "x", "b": "y", "c": 1, "d": 1})),
            0
        );
        assert_eq!(errors(&relaxed, json!({"a": "x"})), 1);
    }

    #[test]
    fn hopeless_schemas_allow_any_object() {
        let any = json!({"type": "object"});
        for schema in [
            json!(null),
            json!("text"),
            json!({"type": "string"}),
            json!({"type": "object", "properties": {"a": {"type": "tuple"}}}),
            // The meaning of the old draft: a flag next to `minimum`.
            json!({"type": "object", "properties": {"a": {"minimum": 1, "exclusiveMinimum": true}}}),
        ] {
            assert_eq!(relax(&schema), any, "{schema}");
        }
    }

    #[test]
    fn references_that_multiply_stop() {
        let mut defs = Map::new();
        for i in 0..30 {
            let next = json!({"$ref": format!("#/$defs/d{}", i + 1)});
            let members: Map<String, Value> =
                (0..10).map(|n| (format!("m{n}"), next.clone())).collect();
            defs.insert(
                format!("d{i}"),
                json!({"type": "object", "properties": members}),
            );
        }
        let schema =
            json!({"type": "object", "properties": {"x": {"$ref": "#/$defs/d0"}}, "$defs": defs});
        let relaxed = relax(&schema);
        assert!(json_len(&relaxed) <= MAX_SCHEMA_BYTES);
        assert_eq!(relaxed["type"], "object");
    }
}
