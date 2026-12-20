//! Tests of the tool registry: registration rules, definitions for a chat
//! request, and parsing of model tool calls into actions, including hostile
//! input.

use serde_json::{json, Value};
use sky_agent::{
    Action, Effect, PermissionHint, ToolError, ToolRegistry, ToolSpec, MAX_HINT_CAPABILITIES,
    MAX_REPORTED_ERRORS,
};
use sky_providers::{
    ChatMessage, ChatRequest, Role, ToolCall, MAX_JSON_DEPTH, MAX_SCHEMA_BYTES, MAX_TOOLS,
    MAX_TOOL_ARGUMENTS_BYTES,
};

fn open_file() -> ToolSpec {
    ToolSpec {
        name: "open_file".into(),
        description: "Opens a file in its default app.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1, "maxLength": 4096},
                "mode": {"enum": ["view", "edit"]},
                "line": {"type": "integer", "minimum": 1},
                "tags": {"type": "array", "items": {"type": "string"}, "maxItems": 3}
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        permission: PermissionHint {
            effect: Effect::ReadOnly,
            capabilities: vec!["fs.read".into(), "app.launch".into()],
            leaves_device: false,
        },
    }
}

fn registry() -> ToolRegistry {
    let mut r = ToolRegistry::new();
    r.register(open_file()).unwrap();
    r
}

fn call(name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: "call_1".into(),
        name: name.into(),
        arguments,
        signature: None,
    }
}

fn refusal(arguments: Value) -> ToolError {
    registry()
        .parse(&call("open_file", arguments))
        .expect_err("refused")
}

#[test]
fn a_valid_call_becomes_an_action() {
    let action = registry()
        .parse(&call(
            "open_file",
            json!({"path": "/tmp/a.txt", "mode": "edit", "line": 3, "tags": ["x"]}),
        ))
        .unwrap();
    assert_eq!(
        action,
        Action {
            call_id: "call_1".into(),
            tool: "open_file".into(),
            arguments: json!({"path": "/tmp/a.txt", "mode": "edit", "line": 3, "tags": ["x"]})
                .as_object()
                .unwrap()
                .clone(),
        }
    );
    assert_eq!(
        serde_json::to_value(&action).unwrap()["callId"],
        "call_1",
        "camelCase on the wire"
    );
}

#[test]
fn definitions_form_a_valid_chat_request() {
    let r = registry();
    let defs = r.definitions();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].name, "open_file");
    assert_eq!(defs[0].parameters, open_file().parameters);
    let request = ChatRequest {
        model: "m".into(),
        messages: vec![ChatMessage::new(Role::User, "open it")],
        tools: defs,
        ..ChatRequest::default()
    };
    assert!(request.validate().is_ok());
}

#[test]
fn unknown_tools_are_refused() {
    for name in ["open_files", "OPEN_FILE", "", "rm -rf /", "open_file\u{0}"] {
        let err = registry()
            .parse(&call(name, json!({"path": "x"})))
            .unwrap_err();
        assert_eq!(err.code(), "unknownTool", "{name:?}");
    }
    // The message quotes the name shortened and escaped.
    let err = registry()
        .parse(&call(&format!("x\n\"{}", "y".repeat(10_000)), json!({})))
        .unwrap_err()
        .to_string();
    assert!(err.len() < 200, "{err}");
    assert!(err.contains("\\u{a}") && err.contains("\\\""), "{err}");
}

#[test]
fn wrong_types_missing_and_extra_properties_are_refused() {
    let cases = [
        (json!({}), "/path: is required"),
        (json!({"path": 7}), "/path: expected string, got integer"),
        (
            json!({"path": ""}),
            "/path: must be at least 1 characters long",
        ),
        (
            json!({"path": "a", "mode": "delete"}),
            "/mode: is not one of the allowed values",
        ),
        (json!({"path": "a", "line": 0}), "/line: must be at least 1"),
        (
            json!({"path": "a", "line": 1.5}),
            "/line: expected integer, got number",
        ),
        (
            json!({"path": "a", "line": "1"}),
            "/line: expected integer, got string",
        ),
        (
            json!({"path": "a", "tags": "x"}),
            "/tags: expected array, got string",
        ),
        (
            json!({"path": "a", "tags": [1]}),
            "/tags/0: expected string, got integer",
        ),
        (
            json!({"path": "a", "tags": ["a", "b", "c", "d"]}),
            "/tags: allows at most 3 items",
        ),
        (
            json!({"path": "a", "sudo": true}),
            "/sudo: is not an allowed property",
        ),
        (json!({"path": null}), "/path: expected string, got null"),
    ];
    for (args, expected) in cases {
        let err = refusal(args.clone());
        assert_eq!(err.code(), "invalidToolArguments", "{args}");
        let text = err.to_string();
        assert!(text.contains(expected), "{args}: {text}");
    }
}

#[test]
fn malformed_arguments_are_refused() {
    for args in [
        json!("{\"path\": \"a"),
        json!([]),
        json!(null),
        json!(1),
        json!(true),
    ] {
        assert_eq!(
            refusal(args.clone()).code(),
            "malformedToolArguments",
            "{args}"
        );
    }
    assert!(refusal(json!("{oops"))
        .to_string()
        .contains("not valid JSON"));
}

#[test]
fn huge_and_deep_arguments_are_refused() {
    // A huge string is refused by size before the schema is looked at.
    let huge = refusal(json!({"path": "a".repeat(MAX_TOOL_ARGUMENTS_BYTES)}));
    assert_eq!(huge.code(), "malformedToolArguments");
    // Under the size limit, the schema's maxLength still applies.
    let long = refusal(json!({"path": "a".repeat(100_000)}));
    assert!(long.to_string().contains("at most 4096 characters"));
    // Deep nesting, even in a property the schema does not describe.
    let mut deep = json!(1);
    for _ in 0..MAX_JSON_DEPTH {
        deep = json!([deep]);
    }
    let err = refusal(json!({"path": "a", "tags": deep}));
    assert_eq!(err.code(), "malformedToolArguments");
    assert!(err.to_string().contains("deeper"));
}

#[test]
fn many_problems_are_reported_but_capped() {
    let args: serde_json::Map<String, Value> =
        (0..500).map(|i| (format!("extra{i}"), json!(i))).collect();
    let ToolError::InvalidArguments { violations, .. } = refusal(Value::Object(args)) else {
        panic!("expected invalid arguments")
    };
    assert_eq!(violations.len(), MAX_REPORTED_ERRORS);
    assert_eq!(violations[0].path, "/path");
}

#[test]
fn unusable_call_ids_are_refused() {
    for id in ["", "has space", "ünï", &"x".repeat(257)] {
        let mut c = call("open_file", json!({"path": "a"}));
        c.id = id.into();
        assert_eq!(
            registry().parse(&c).unwrap_err().code(),
            "invalidToolCallId",
            "{id:?}"
        );
    }
}

#[test]
fn parse_all_keeps_order_and_independence() {
    let r = registry();
    let out = r.parse_all(&[
        call("open_file", json!({"path": "a"})),
        call("nope", json!({})),
        call("open_file", json!({"path": 1})),
    ]);
    assert!(out[0].is_ok());
    assert_eq!(out[1].as_ref().unwrap_err().code(), "unknownTool");
    assert_eq!(out[2].as_ref().unwrap_err().code(), "invalidToolArguments");
}

#[test]
fn only_tools_offered_in_the_request_can_be_called() {
    let mut r = registry();
    r.register(ToolSpec {
        name: "delete_file".into(),
        description: "Deletes a file.".into(),
        parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        permission: PermissionHint {
            effect: Effect::Destructive,
            capabilities: vec!["fs.write".into()],
            leaves_device: false,
        },
    })
    .unwrap();
    // This request offered only `open_file`.
    let offered = vec![r.get("open_file").unwrap().definition()];
    let open = call("open_file", json!({"path": "a"}));
    let delete = call("delete_file", json!({"path": "a"}));
    assert!(r.parse_offered(&open, &offered).is_ok());
    // Registered but not offered: refused like an unknown tool.
    let err = r.parse_offered(&delete, &offered).unwrap_err();
    assert_eq!(err.code(), "unknownTool");
    assert!(r.parse(&delete).is_ok());
    // Offered but not registered: still unknown.
    let mut ghost = offered.clone();
    ghost[0].name = "ghost".into();
    let err = r
        .parse_offered(&call("ghost", json!({})), &ghost)
        .unwrap_err();
    assert_eq!(err.code(), "unknownTool");
    // Nothing offered: nothing callable.
    assert_eq!(
        r.parse_offered(&open, &[]).unwrap_err().code(),
        "unknownTool"
    );
    // The registered schema decides, not the offered copy.
    let mut loose = offered.clone();
    loose[0].parameters = json!({"type": "object"});
    assert_eq!(
        r.parse_offered(&call("open_file", json!({"path": 1})), &loose)
            .unwrap_err()
            .code(),
        "invalidToolArguments"
    );
    let all = r.parse_all_offered(&[open, delete], &offered);
    assert!(all[0].is_ok());
    assert_eq!(all[1].as_ref().unwrap_err().code(), "unknownTool");
}

#[test]
fn registration_rules() {
    let mut r = registry();
    assert_eq!(r.register(open_file()).unwrap_err().code(), "duplicateTool");

    type Change = Box<dyn Fn(&mut ToolSpec)>;
    let bad: Vec<(&str, Change)> = vec![
        ("name", Box::new(|s| s.name = "open file".into())),
        ("long name", Box::new(|s| s.name = "n".repeat(65))),
        ("description", Box::new(|s| s.description = "\n ".into())),
        (
            "long description",
            Box::new(|s| s.description = "d".repeat(4097)),
        ),
        (
            "root not object",
            Box::new(|s| s.parameters = json!({"type": "array"})),
        ),
        (
            "root missing type",
            Box::new(|s| s.parameters = json!({"properties": {}})),
        ),
        (
            "schema not object",
            Box::new(|s| s.parameters = json!(true)),
        ),
        (
            "unsupported keyword",
            Box::new(|s| {
                s.parameters = json!({"type": "object", "properties": {"p": {"type": "string", "pattern": "a"}}})
            }),
        ),
        (
            "ref",
            Box::new(|s| {
                s.parameters = json!({"type": "object", "properties": {"p": {"$ref": "#"}}})
            }),
        ),
        (
            "huge schema",
            Box::new(|s| {
                s.parameters =
                    json!({"type": "object", "description": "d".repeat(MAX_SCHEMA_BYTES)})
            }),
        ),
        (
            "deep schema",
            Box::new(|s| {
                let mut v = json!({"type": "string"});
                for _ in 0..MAX_JSON_DEPTH {
                    v = json!({"type": "object", "properties": {"a": v}});
                }
                s.parameters = v;
            }),
        ),
        (
            "capability name",
            Box::new(|s| s.permission.capabilities = vec!["FS.Read".into()]),
        ),
        (
            "duplicate capability",
            Box::new(|s| s.permission.capabilities = vec!["a".into(), "a".into()]),
        ),
        (
            "too many capabilities",
            Box::new(|s| {
                s.permission.capabilities = (0..=MAX_HINT_CAPABILITIES)
                    .map(|i| format!("c{i}"))
                    .collect()
            }),
        ),
    ];
    for (what, change) in bad {
        let mut spec = open_file();
        spec.name = "other".into();
        change(&mut spec);
        let err = ToolRegistry::new().register(spec).expect_err(what);
        assert_eq!(err.code(), "invalidToolSpec", "{what}: {err}");
    }
    // Nothing was added by the failed attempts.
    assert_eq!(r.len(), 1);
}

#[test]
fn the_registry_has_a_size_limit_and_can_shrink() {
    let mut r = ToolRegistry::new();
    for i in 0..MAX_TOOLS {
        let mut s = open_file();
        s.name = format!("t{i}");
        r.register(s).unwrap();
    }
    let mut extra = open_file();
    extra.name = "extra".into();
    assert_eq!(
        r.register(extra.clone()).unwrap_err().code(),
        "toolRegistryFull"
    );
    assert!(r.unregister("t0").is_some());
    assert!(r.unregister("t0").is_none());
    r.register(extra).unwrap();
    assert_eq!(r.len(), MAX_TOOLS);
    assert_eq!(r.specs().last().unwrap().name, "extra");

    // The byte budget: few, large schemas.
    let mut r = ToolRegistry::new();
    let big = json!({"type": "object", "description": "d".repeat(MAX_SCHEMA_BYTES - 64)});
    let mut full = None;
    for i in 0..32 {
        let mut s = open_file();
        s.name = format!("big{i}");
        s.parameters = big.clone();
        if let Err(e) = r.register(s) {
            full = Some(e);
            break;
        }
    }
    assert_eq!(full.expect("budget reached").code(), "toolRegistryFull");
    let request = ChatRequest {
        model: "m".into(),
        messages: vec![ChatMessage::new(Role::User, "x")],
        tools: r.definitions(),
        ..ChatRequest::default()
    };
    assert!(
        request.validate().is_ok(),
        "what fits the registry fits a request"
    );
}

#[test]
fn specs_and_hints_round_trip_as_camel_case() {
    let json = serde_json::to_value(open_file()).unwrap();
    assert_eq!(json["permission"]["effect"], "readOnly");
    assert_eq!(json["permission"]["leavesDevice"], false);
    let back: ToolSpec = serde_json::from_value(json).unwrap();
    assert_eq!(back, open_file());
    let minimal: PermissionHint = serde_json::from_str(r#"{"effect":"destructive"}"#).unwrap();
    assert_eq!(minimal.effect, Effect::Destructive);
    assert!(minimal.capabilities.is_empty() && !minimal.leaves_device);
    assert_eq!(
        PermissionHint::read_only(&["fs.read"]).capabilities,
        ["fs.read"]
    );
}

#[test]
fn argument_order_and_numeric_forms_do_not_matter() {
    let mut r = ToolRegistry::new();
    r.register(ToolSpec {
        name: "pick".into(),
        description: "Picks a level.".into(),
        parameters: json!({"type": "object", "properties": {
            "level": {"enum": [1, 2, 3]},
            "exact": {"const": 2},
            "nullable": {"type": ["string", "null"]}
        }}),
        permission: PermissionHint::read_only(&[]),
    })
    .unwrap();
    assert!(r
        .parse(&call(
            "pick",
            json!({"nullable": null, "exact": 2.0, "level": 3.0})
        ))
        .is_ok());
    assert!(r.parse(&call("pick", json!({"level": 4}))).is_err());
    assert!(r.parse(&call("pick", json!({"exact": "2"}))).is_err());
}
