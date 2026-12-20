//! Validation of tool arguments against a documented subset of JSON Schema.
//!
//! No general JSON Schema validator is used: the ones available pull in a
//! large dependency tree (regex engines, URI resolution, optional network
//! access for remote `$ref`s). Tool schemas only need a small, predictable
//! subset, and a schema that uses anything else is refused when the tool is
//! registered, so a schema can never validate less than it says.
//!
//! Supported keywords:
//!
//! | Keyword | Meaning |
//! |---|---|
//! | `type` | `"null"`, `"boolean"`, `"integer"`, `"number"`, `"string"`, `"array"`, `"object"`, or an array of them |
//! | `properties`, `required` | object members and the ones that must be present |
//! | `additionalProperties` | `true` (default), `false`, or a schema for members not in `properties` |
//! | `items` | one schema every array element must match |
//! | `enum`, `const` | allowed values (numbers compare by value: `1` equals `1.0`) |
//! | `minLength`, `maxLength` | string length in Unicode scalar values |
//! | `minItems`, `maxItems` | array length |
//! | `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum` | numeric bounds (the exclusive ones as numbers) |
//! | `title`, `description`, `default`, `examples`, `$schema`, `$comment` | annotations, not checked |
//!
//! A subschema may also be `true` (anything) or `false` (nothing). An
//! integer is a number without a fractional part, so `2.0` is an integer,
//! and so is a large float such as `1e300` (every finite float that large
//! has no fractional part). Integers beyond 2^53 are compared exactly when
//! both sides are integers (`enum`, `const`, the numeric bounds); a float on
//! either side is compared as a 64-bit float.
//!
//! Validation is linear in the size of the arguments: the JSON pointer of a
//! member is only formatted when a violation is reported there.
//! Unsupported keywords include `$ref`, `anyOf`, `oneOf`, `allOf`, `not`,
//! `pattern`, `format`, `if`/`then`/`else` and `prefixItems`.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use serde_json::{Map, Number, Value};

/// At most this many problems are reported for one set of arguments.
pub const MAX_REPORTED_ERRORS: usize = 8;

/// Keywords that only describe a schema and are never checked.
const ANNOTATIONS: [&str; 6] = [
    "title",
    "description",
    "default",
    "examples",
    "$schema",
    "$comment",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JsonType {
    Null,
    Boolean,
    Integer,
    Number,
    String,
    Array,
    Object,
}

impl JsonType {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "null" => Self::Null,
            "boolean" => Self::Boolean,
            "integer" => Self::Integer,
            "number" => Self::Number,
            "string" => Self::String,
            "array" => Self::Array,
            "object" => Self::Object,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Boolean => "boolean",
            Self::Integer => "integer",
            Self::Number => "number",
            Self::String => "string",
            Self::Array => "array",
            Self::Object => "object",
        }
    }

    fn matches(self, value: &Value) -> bool {
        match (self, value) {
            (Self::Null, Value::Null)
            | (Self::Boolean, Value::Bool(_))
            | (Self::Number, Value::Number(_))
            | (Self::String, Value::String(_))
            | (Self::Array, Value::Array(_))
            | (Self::Object, Value::Object(_)) => true,
            (Self::Integer, Value::Number(n)) => is_integer(n),
            _ => false,
        }
    }
}

/// Whether `n` has no fractional part. Accepts floats such as `1e300`.
fn is_integer(n: &Number) -> bool {
    n.is_i64()
        || n.is_u64()
        || n.as_f64()
            .is_some_and(|f| f.is_finite() && f.fract() == 0.0)
}

/// The JSON type name of `value`, for error messages.
fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if is_integer(n) => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// `n` as an exact integer, if it was written as one that fits `i64` or
/// `u64`.
fn exact_integer(n: &Number) -> Option<i128> {
    n.as_i64()
        .map(i128::from)
        .or_else(|| n.as_u64().map(i128::from))
}

/// Numeric order: exact when both are integers, as 64-bit floats otherwise.
fn compare_numbers(a: &Number, b: &Number) -> Option<Ordering> {
    match (exact_integer(a), exact_integer(b)) {
        (Some(x), Some(y)) => Some(x.cmp(&y)),
        _ => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}

/// JSON equality with numbers compared by value.
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => compare_numbers(x, y) == Some(Ordering::Equal),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| json_eq(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

/// A schema problem found at registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    /// JSON pointer into the schema.
    pub path: String,
    pub message: String,
}

/// One way the arguments do not match the schema.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Violation {
    /// JSON pointer into the arguments (`""` is the whole object). Member
    /// names come from the model, so the pointer is cut after
    /// [`MAX_PATH_CHARS`] characters (marked with `…`) and control
    /// characters are escaped.
    pub path: String,
    pub message: String,
}

/// Longest [`Violation::path`] kept, in characters.
pub const MAX_PATH_CHARS: usize = 200;

/// One step of the path to the value being checked. Kept as borrowed parts
/// and only formatted into a pointer when a [`Violation`] is created.
#[derive(Debug, Clone, Copy)]
enum Segment<'a> {
    Key(&'a str),
    Index(usize),
}

/// Formats `path` as a JSON pointer (RFC 6901 escaping), stopping one
/// character after [`MAX_PATH_CHARS`] so a hostile path costs no more than
/// that.
fn pointer<'a>(path: impl IntoIterator<Item = Segment<'a>>) -> String {
    let mut out = String::new();
    let mut chars = 0usize;
    let mut push = |out: &mut String, c: char| {
        if chars > MAX_PATH_CHARS {
            return false;
        }
        out.push(c);
        chars += 1;
        true
    };
    for segment in path {
        if !push(&mut out, '/') {
            break;
        }
        let index;
        let text = match segment {
            Segment::Key(k) => k,
            Segment::Index(i) => {
                index = i.to_string();
                index.as_str()
            }
        };
        for c in text.chars() {
            let ok = match c {
                '~' => push(&mut out, '~') && push(&mut out, '0'),
                '/' => push(&mut out, '~') && push(&mut out, '1'),
                c => push(&mut out, c),
            };
            if !ok {
                return out;
            }
        }
    }
    out
}

impl Violation {
    fn at(path: &[Segment<'_>], message: impl Into<String>) -> Self {
        Self::new(&pointer(path.iter().copied()), message)
    }

    fn new(path: &str, message: impl Into<String>) -> Self {
        let mut bounded = String::with_capacity(path.len().min(MAX_PATH_CHARS + 8));
        for c in path.chars().take(MAX_PATH_CHARS) {
            if c.is_control() {
                let _ = write!(bounded, "\\u{{{:x}}}", c as u32);
            } else {
                bounded.push(c);
            }
        }
        if path.chars().nth(MAX_PATH_CHARS).is_some() {
            bounded.push('…');
        }
        Self {
            path: bounded,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = if self.path.is_empty() {
            "/"
        } else {
            &self.path
        };
        write!(f, "{path}: {}", self.message)
    }
}

#[derive(Debug, Clone)]
enum Additional {
    Allowed,
    Forbidden,
    Schema(Box<Schema>),
}

/// A compiled schema.
#[derive(Debug, Clone)]
pub(crate) enum Schema {
    /// `true` or `{}`.
    Any,
    /// `false`.
    Never,
    Rules(Box<Rules>),
}

#[derive(Debug, Clone)]
pub(crate) struct Rules {
    types: Option<Vec<JsonType>>,
    properties: HashMap<String, Schema>,
    required: Vec<String>,
    additional: Additional,
    items: Option<Schema>,
    allowed: Option<Vec<Value>>,
    constant: Option<Value>,
    min_length: Option<u64>,
    max_length: Option<u64>,
    min_items: Option<u64>,
    max_items: Option<u64>,
    minimum: Option<Number>,
    maximum: Option<Number>,
    exclusive_minimum: Option<Number>,
    exclusive_maximum: Option<Number>,
}

/// Appends one JSON-pointer segment (RFC 6901 escaping).
fn push_segment(path: &str, segment: &str) -> String {
    let mut out = String::with_capacity(path.len() + segment.len() + 1);
    out.push_str(path);
    out.push('/');
    for c in segment.chars() {
        match c {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            c => out.push(c),
        }
    }
    out
}

/// Untrusted text for a message: at most 64 characters, quotes and control
/// characters escaped, in quotes.
pub(crate) fn quote(text: &str) -> String {
    const LIMIT: usize = 64;
    let mut out = String::from("\"");
    for c in text.chars().take(LIMIT) {
        match c {
            '"' => out.push_str("\\\""),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    if text.chars().nth(LIMIT).is_some() {
        out.push('…');
    }
    out.push('"');
    out
}

impl Schema {
    /// Compiles `value`, refusing anything outside the supported subset.
    pub(crate) fn compile(value: &Value) -> Result<Self, SchemaError> {
        compile_at(value, "")
    }

    /// Checks `value`; returns at most [`MAX_REPORTED_ERRORS`] violations,
    /// empty when the value matches.
    pub(crate) fn validate(&self, value: &Value) -> Vec<Violation> {
        let mut out = Vec::new();
        let mut path = Vec::new();
        self.check(value, &mut path, &mut out);
        out
    }

    fn check<'v>(&self, value: &'v Value, path: &mut Vec<Segment<'v>>, out: &mut Vec<Violation>) {
        if out.len() >= MAX_REPORTED_ERRORS {
            return;
        }
        match self {
            Self::Any => {}
            Self::Never => out.push(Violation::at(path, "no value is allowed here")),
            Self::Rules(rules) => rules.check(value, path, out),
        }
    }

    /// Checks the child `value` reached through `segment`.
    fn check_child<'v>(
        &self,
        value: &'v Value,
        segment: Segment<'v>,
        path: &mut Vec<Segment<'v>>,
        out: &mut Vec<Violation>,
    ) {
        if matches!(self, Self::Any) {
            return;
        }
        path.push(segment);
        self.check(value, path, out);
        path.pop();
    }
}

impl Rules {
    fn check<'v>(&self, value: &'v Value, path: &mut Vec<Segment<'v>>, out: &mut Vec<Violation>) {
        let at: &[Segment<'v>] = path;
        let mut fail = |message: String| {
            if out.len() < MAX_REPORTED_ERRORS {
                out.push(Violation::at(at, message));
            }
        };
        if let Some(types) = &self.types {
            if !types.iter().any(|t| t.matches(value)) {
                let names: Vec<&str> = types.iter().map(|t| t.name()).collect();
                fail(format!(
                    "expected {}, got {}",
                    names.join(" or "),
                    type_of(value)
                ));
                // Nothing else is meaningful for a value of the wrong type.
                return;
            }
        }
        if let Some(constant) = &self.constant {
            if !json_eq(value, constant) {
                fail("does not equal the required constant".into());
            }
        }
        if let Some(allowed) = &self.allowed {
            if !allowed.iter().any(|a| json_eq(value, a)) {
                fail("is not one of the allowed values".into());
            }
        }
        match value {
            Value::String(s) => self.check_string(s, &mut fail),
            Value::Number(n) => self.check_number(n, &mut fail),
            Value::Array(items) => {
                let len = items.len() as u64;
                if let Some(min) = self.min_items.filter(|m| len < *m) {
                    fail(format!("needs at least {min} items"));
                }
                if let Some(max) = self.max_items.filter(|m| len > *m) {
                    fail(format!("allows at most {max} items"));
                }
                if let Some(schema) = &self.items {
                    for (i, item) in items.iter().enumerate() {
                        if out.len() >= MAX_REPORTED_ERRORS {
                            return;
                        }
                        schema.check_child(item, Segment::Index(i), path, out);
                    }
                }
            }
            Value::Object(map) => self.check_object(map, path, out),
            Value::Null | Value::Bool(_) => {}
        }
    }

    fn check_string(&self, s: &str, fail: &mut impl FnMut(String)) {
        if self.min_length.is_none() && self.max_length.is_none() {
            return;
        }
        // Counting stops one past the largest bound that matters.
        let cap = self.max_length.map_or(u64::MAX, |m| m.saturating_add(1));
        let len = s
            .chars()
            .take(usize::try_from(cap).unwrap_or(usize::MAX))
            .count() as u64;
        if let Some(min) = self.min_length.filter(|m| len < *m) {
            fail(format!("must be at least {min} characters long"));
        }
        if let Some(max) = self.max_length.filter(|m| len > *m) {
            fail(format!("must be at most {max} characters long"));
        }
    }

    fn check_number(&self, n: &Number, fail: &mut impl FnMut(String)) {
        fn order<'b>(n: &Number, bound: &'b Option<Number>) -> Option<(&'b Number, Ordering)> {
            let b = bound.as_ref()?;
            compare_numbers(n, b).map(|o| (b, o))
        }
        if let Some((min, Ordering::Less)) = order(n, &self.minimum) {
            fail(format!("must be at least {min}"));
        }
        if let Some((max, Ordering::Greater)) = order(n, &self.maximum) {
            fail(format!("must be at most {max}"));
        }
        if let Some((min, Ordering::Less | Ordering::Equal)) = order(n, &self.exclusive_minimum) {
            fail(format!("must be greater than {min}"));
        }
        if let Some((max, Ordering::Greater | Ordering::Equal)) = order(n, &self.exclusive_maximum)
        {
            fail(format!("must be less than {max}"));
        }
    }

    fn check_object<'v>(
        &self,
        map: &'v Map<String, Value>,
        path: &mut Vec<Segment<'v>>,
        out: &mut Vec<Violation>,
    ) {
        for name in &self.required {
            if !map.contains_key(name) && out.len() < MAX_REPORTED_ERRORS {
                let at = path.iter().copied().chain([Segment::Key(name.as_str())]);
                out.push(Violation::new(&pointer(at), "is required"));
            }
        }
        for (key, value) in map {
            if out.len() >= MAX_REPORTED_ERRORS {
                return;
            }
            let segment = Segment::Key(key.as_str());
            match self.properties.get(key) {
                Some(schema) => schema.check_child(value, segment, path, out),
                None => match &self.additional {
                    Additional::Allowed => {}
                    Additional::Forbidden => {
                        path.push(segment);
                        out.push(Violation::at(path, "is not an allowed property"));
                        path.pop();
                    }
                    Additional::Schema(schema) => schema.check_child(value, segment, path, out),
                },
            }
        }
    }
}

fn compile_at(value: &Value, path: &str) -> Result<Schema, SchemaError> {
    let err = |at: &str, message: String| SchemaError {
        path: at.to_owned(),
        message,
    };
    let map = match value {
        Value::Bool(true) => return Ok(Schema::Any),
        Value::Bool(false) => return Ok(Schema::Never),
        Value::Object(map) => map,
        _ => return Err(err(path, "a schema must be an object or a boolean".into())),
    };
    let mut rules = Rules {
        types: None,
        properties: HashMap::new(),
        required: Vec::new(),
        additional: Additional::Allowed,
        items: None,
        allowed: None,
        constant: None,
        min_length: None,
        max_length: None,
        min_items: None,
        max_items: None,
        minimum: None,
        maximum: None,
        exclusive_minimum: None,
        exclusive_maximum: None,
    };
    for (key, v) in map {
        let at = push_segment(path, key);
        let count = |v: &Value| {
            v.as_u64()
                .ok_or_else(|| err(&at, "must be a non-negative integer".into()))
        };
        let bound = |v: &Value| {
            v.as_number()
                .filter(|n| n.as_f64().is_some_and(f64::is_finite))
                .cloned()
                .ok_or_else(|| err(&at, "must be a number".into()))
        };
        match key.as_str() {
            "type" => {
                let names: Vec<&Value> = match v {
                    Value::Array(list) if !list.is_empty() => list.iter().collect(),
                    Value::String(_) => vec![v],
                    _ => {
                        return Err(err(
                            &at,
                            "must be a type name or a non-empty array of them".into(),
                        ))
                    }
                };
                let mut types = Vec::with_capacity(names.len());
                for name in names {
                    let t = name
                        .as_str()
                        .and_then(JsonType::parse)
                        .ok_or_else(|| err(&at, format!("unknown type {name}")))?;
                    if !types.contains(&t) {
                        types.push(t);
                    }
                }
                rules.types = Some(types);
            }
            "properties" => {
                let props = v
                    .as_object()
                    .ok_or_else(|| err(&at, "must be an object".into()))?;
                for (name, schema) in props {
                    let compiled = compile_at(schema, &push_segment(&at, name))?;
                    rules.properties.insert(name.clone(), compiled);
                }
            }
            "required" => {
                let list = v
                    .as_array()
                    .ok_or_else(|| err(&at, "must be an array of property names".into()))?;
                let mut seen = HashSet::with_capacity(list.len());
                for name in list {
                    let name = name
                        .as_str()
                        .ok_or_else(|| err(&at, "must be an array of property names".into()))?;
                    if seen.insert(name) {
                        rules.required.push(name.to_owned());
                    }
                }
            }
            "additionalProperties" => {
                rules.additional = match v {
                    Value::Bool(true) => Additional::Allowed,
                    Value::Bool(false) => Additional::Forbidden,
                    other => Additional::Schema(Box::new(compile_at(other, &at)?)),
                };
            }
            "items" => rules.items = Some(compile_at(v, &at)?),
            "enum" => {
                let list = v
                    .as_array()
                    .filter(|l| !l.is_empty())
                    .ok_or_else(|| err(&at, "must be a non-empty array".into()))?;
                rules.allowed = Some(list.clone());
            }
            "const" => rules.constant = Some(v.clone()),
            "minLength" => rules.min_length = Some(count(v)?),
            "maxLength" => rules.max_length = Some(count(v)?),
            "minItems" => rules.min_items = Some(count(v)?),
            "maxItems" => rules.max_items = Some(count(v)?),
            "minimum" => rules.minimum = Some(bound(v)?),
            "maximum" => rules.maximum = Some(bound(v)?),
            "exclusiveMinimum" => rules.exclusive_minimum = Some(bound(v)?),
            "exclusiveMaximum" => rules.exclusive_maximum = Some(bound(v)?),
            k if ANNOTATIONS.contains(&k) => {}
            other => {
                return Err(err(
                    &at,
                    format!("the keyword {} is not supported", quote(other)),
                ))
            }
        }
    }
    let is_empty = rules.types.is_none()
        && rules.properties.is_empty()
        && rules.required.is_empty()
        && matches!(rules.additional, Additional::Allowed)
        && rules.items.is_none()
        && rules.allowed.is_none()
        && rules.constant.is_none()
        && rules.min_length.is_none()
        && rules.max_length.is_none()
        && rules.min_items.is_none()
        && rules.max_items.is_none()
        && rules.minimum.is_none()
        && rules.maximum.is_none()
        && rules.exclusive_minimum.is_none()
        && rules.exclusive_maximum.is_none();
    if is_empty {
        return Ok(Schema::Any);
    }
    Ok(Schema::Rules(Box::new(rules)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn compile(v: Value) -> Schema {
        Schema::compile(&v).unwrap()
    }

    fn errors(schema: &Value, value: Value) -> Vec<String> {
        compile(schema.clone())
            .validate(&value)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn types_including_unions_and_integers() {
        let s = json!({"type": "integer"});
        assert!(errors(&s, json!(3)).is_empty());
        assert!(errors(&s, json!(-3)).is_empty());
        assert!(errors(&s, json!(2.0)).is_empty());
        assert_eq!(errors(&s, json!(2.5)), ["/: expected integer, got number"]);
        assert_eq!(errors(&s, json!("3")), ["/: expected integer, got string"]);
        let n = json!({"type": "number"});
        assert!(errors(&n, json!(3)).is_empty());
        let u = json!({"type": ["string", "null"]});
        assert!(errors(&u, json!(null)).is_empty());
        assert!(errors(&u, json!("x")).is_empty());
        assert_eq!(
            errors(&u, json!(true)),
            ["/: expected string or null, got boolean"]
        );
    }

    #[test]
    fn objects_required_and_additional_properties() {
        let s = json!({
            "type": "object",
            "properties": {"a/b": {"type": "string"}, "n": {"type": "integer"}},
            "required": ["a/b"],
            "additionalProperties": false
        });
        assert!(errors(&s, json!({"a/b": "x"})).is_empty());
        assert_eq!(errors(&s, json!({})), ["/a~1b: is required"]);
        assert_eq!(
            errors(&s, json!({"a/b": "x", "extra~": 1})),
            ["/extra~0: is not an allowed property"]
        );
        assert_eq!(
            errors(&s, json!({"a/b": 1, "n": "x"})),
            [
                "/a~1b: expected string, got integer",
                "/n: expected integer, got string"
            ]
        );
        let typed = json!({"type": "object", "additionalProperties": {"type": "boolean"}});
        assert!(errors(&typed, json!({"x": true})).is_empty());
        assert_eq!(
            errors(&typed, json!({"x": 1})),
            ["/x: expected boolean, got integer"]
        );
        // Without `additionalProperties`, extra members are allowed.
        assert!(errors(&json!({"type": "object"}), json!({"x": 1})).is_empty());
    }

    #[test]
    fn arrays_enums_consts_and_bounds() {
        let s = json!({"type": "array", "items": {"enum": ["a", "b", 1]}, "minItems": 1, "maxItems": 2});
        assert!(errors(&s, json!(["a", 1.0])).is_empty());
        assert_eq!(errors(&s, json!([])), ["/: needs at least 1 items"]);
        assert_eq!(
            errors(&s, json!(["a", "c", "b"])),
            [
                "/: allows at most 2 items",
                "/1: is not one of the allowed values"
            ]
        );
        let c = json!({"const": {"k": [1, 2]}});
        assert!(errors(&c, json!({"k": [1.0, 2]})).is_empty());
        assert_eq!(
            errors(&c, json!({"k": [2, 1]})),
            ["/: does not equal the required constant"]
        );
        let n = json!({"type": "number", "minimum": 0, "maximum": 10, "exclusiveMaximum": 10});
        assert!(errors(&n, json!(0)).is_empty());
        assert_eq!(errors(&n, json!(10)), ["/: must be less than 10"]);
        assert_eq!(errors(&n, json!(-0.5)), ["/: must be at least 0"]);
        let e = json!({"exclusiveMinimum": 1});
        assert_eq!(errors(&e, json!(1)), ["/: must be greater than 1"]);
    }

    #[test]
    fn string_lengths_count_characters_and_stop_early() {
        let s = json!({"type": "string", "minLength": 2, "maxLength": 3});
        assert!(errors(&s, json!("äö")).is_empty());
        assert!(errors(&s, json!("😀😀😀")).is_empty());
        assert_eq!(
            errors(&s, json!("x")),
            ["/: must be at least 2 characters long"]
        );
        assert_eq!(
            errors(&s, json!("x".repeat(1_000_000))),
            ["/: must be at most 3 characters long"]
        );
    }

    #[test]
    fn boolean_and_empty_schemas() {
        assert!(errors(&json!(true), json!([1, {"a": null}])).is_empty());
        assert!(errors(&json!({"description": "anything"}), json!(1)).is_empty());
        let s = json!({"type": "object", "properties": {"never": false}});
        assert_eq!(
            errors(&s, json!({"never": 1})),
            ["/never: no value is allowed here"]
        );
    }

    #[test]
    fn unsupported_keywords_and_malformed_schemas_are_refused() {
        for (schema, at) in [
            (json!({"type": "string", "pattern": "^a"}), "/pattern"),
            (json!({"anyOf": [{"type": "string"}]}), "/anyOf"),
            (json!({"$ref": "#/defs/x"}), "/$ref"),
            (
                json!({"properties": {"a": {"format": "email"}}}),
                "/properties/a/format",
            ),
            (json!({"type": "strings"}), "/type"),
            (json!({"type": []}), "/type"),
            (json!({"properties": []}), "/properties"),
            (json!({"required": ["a", 1]}), "/required"),
            (json!({"enum": []}), "/enum"),
            (json!({"minLength": -1}), "/minLength"),
            (json!({"maxItems": 1.5}), "/maxItems"),
            (json!({"minimum": "0"}), "/minimum"),
            (json!({"items": 3}), "/items"),
            (json!(42), ""),
        ] {
            let e = Schema::compile(&schema).expect_err(&schema.to_string());
            assert_eq!(e.path, at, "{schema}");
        }
        // Unknown keyword names are quoted and shortened in messages.
        let e = Schema::compile(&json!({ "x\n".repeat(50): 1 })).unwrap_err();
        assert!(e.message.contains("\\u{a}"), "{}", e.message);
        assert!(e.message.chars().count() < 400, "{}", e.message);
    }

    #[test]
    fn paths_from_hostile_member_names_are_bounded_and_escaped() {
        let s = json!({"type": "object", "additionalProperties": false});
        let key = format!("a\n{}", "k".repeat(100_000));
        let v = compile(s).validate(&json!({ key: 1 }));
        assert_eq!(v.len(), 1);
        assert!(v[0].path.starts_with("/a\\u{a}k"), "{}", v[0].path);
        assert!(v[0].path.chars().count() <= MAX_PATH_CHARS + 8);
        assert!(v[0].path.ends_with('…'));
    }

    #[test]
    fn integers_beyond_two_to_the_53_compare_exactly() {
        let big = 9_007_199_254_740_993_u64; // 2^53 + 1, not a float.
        let max = json!({"type": "integer", "maximum": 9_007_199_254_740_992_u64});
        assert!(errors(&max, json!(9_007_199_254_740_992_u64)).is_empty());
        assert_eq!(
            errors(&max, json!(big)),
            ["/: must be at most 9007199254740992"]
        );
        let ex = json!({"exclusiveMinimum": big});
        assert_eq!(
            errors(&ex, json!(big)),
            ["/: must be greater than 9007199254740993"]
        );
        assert!(errors(&ex, json!(big + 1)).is_empty());
        let e = json!({"enum": [big]});
        assert!(errors(&e, json!(big)).is_empty());
        assert_eq!(
            errors(&e, json!(big - 1)),
            ["/: is not one of the allowed values"]
        );
        let c = json!({"const": i64::MIN});
        assert!(errors(&c, json!(i64::MIN)).is_empty());
        assert!(!errors(&c, json!(i64::MIN + 1)).is_empty());
        let u = json!({"const": u64::MAX});
        assert!(errors(&u, json!(u64::MAX)).is_empty());
        assert!(!errors(&u, json!(u64::MAX - 1)).is_empty());
        // Mixed integer and float still compare by value.
        assert!(errors(&json!({"const": 2}), json!(2.0)).is_empty());
        assert!(errors(&json!({"minimum": 1.5}), json!(2)).is_empty());
        // A float without a fractional part is an integer, however large.
        assert!(errors(&json!({"type": "integer"}), json!(1e300)).is_empty());
    }

    #[test]
    fn validation_stays_linear_for_deep_paths_and_wide_objects() {
        // 60 levels whose member names are 8 KiB each, then 20,000 members.
        // Formatting the path for every member would copy about 480 KiB
        // per member (several GiB in total).
        const LEVELS: usize = 60;
        const WIDE: usize = 20_000;
        let long = |i: usize| format!("{i}{}", "k".repeat(8 * 1024));
        let mut schema = json!({"type": "object", "additionalProperties": {"type": "integer"}});
        let mut wide = Map::new();
        for i in 0..WIDE {
            wide.insert(format!("m{i}"), json!(i));
        }
        wide.insert("bad/~".into(), json!("x"));
        let mut value = Value::Object(wide);
        for i in 0..LEVELS {
            schema = json!({"type": "object", "properties": { long(i): schema }});
            let mut m = Map::new();
            m.insert(long(i), value);
            value = Value::Object(m);
        }
        let compiled = compile(schema);
        let started = std::time::Instant::now();
        let v = compiled.validate(&value);
        let elapsed = started.elapsed();
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].path.ends_with('…'), "{}", v[0].path);
        assert!(v[0].path.chars().count() <= MAX_PATH_CHARS + 1);
        assert!(
            v[0].path.starts_with(&format!("/{}", 59)),
            "{}",
            &v[0].path[..8]
        );
        // Generous bounds; the quadratic version takes seconds even in an
        // optimized build.
        let limit = if cfg!(debug_assertions) { 1000 } else { 50 };
        assert!(
            elapsed.as_millis() < limit,
            "validation took {elapsed:?} (limit {limit} ms)"
        );
    }

    #[test]
    fn pointers_escape_and_stop_at_the_limit() {
        let path = [Segment::Key("a/b"), Segment::Index(3), Segment::Key("~")];
        assert_eq!(pointer(path), "/a~1b/3/~0");
        let long = "x".repeat(10 * MAX_PATH_CHARS);
        let built = pointer([Segment::Key(long.as_str())]);
        assert_eq!(built.chars().count(), MAX_PATH_CHARS + 1);
        let required = json!({"type": "object", "required": ["a~/b"]});
        assert_eq!(errors(&required, json!({})), ["/a~0~1b: is required"]);
    }

    #[test]
    fn reports_at_most_eight_problems() {
        let s = json!({"type": "array", "items": {"type": "string"}});
        let many: Vec<Value> = (0..100).map(|i| json!(i)).collect();
        assert_eq!(
            compile(s).validate(&Value::Array(many)).len(),
            MAX_REPORTED_ERRORS
        );
        let o = json!({"type": "object", "additionalProperties": false});
        let wide: Map<String, Value> = (0..100).map(|i| (format!("k{i}"), json!(i))).collect();
        assert_eq!(
            compile(o).validate(&Value::Object(wide)).len(),
            MAX_REPORTED_ERRORS
        );
    }
}
