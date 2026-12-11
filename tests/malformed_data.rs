//! Negative fixtures and malformed-input tests for specs, traces, request
//! bodies, and injections.
//!
//! Every file under `fixtures/invalid/` must appear in exactly one table below,
//! so a new negative fixture cannot be added without an expected error.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use doppelstate::engine::{Engine, Request};
use doppelstate::replay::replay;
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::Trace;
use serde_json::{Value, json};

const TODO_SPEC: &str = include_str!("../fixtures/todo.simulator.json");

/// Invalid simulator specs and a substring their error message must contain.
const INVALID_SPECS: &[(&str, &str)] = &[
    // JSON syntax and shape.
    ("spec.empty-file.json", "EOF while parsing"),
    ("spec.truncated.json", "EOF while parsing"),
    ("spec.duplicate-field.json", "duplicate field `format`"),
    // Struct positions must be objects, not positional arrays.
    (
        "spec.positional-root.json",
        "the document root must be a JSON object, not an array",
    ),
    (
        "spec.positional-initial-state.json",
        "`/initial_state` must be a JSON object, not an array",
    ),
    (
        "spec.positional-operation.json",
        "`/operations/1` must be a JSON object, not an array",
    ),
    // State maps must not repeat keys; the last occurrence must not win.
    (
        "spec.duplicate-resource-id.json",
        "duplicate resource ID `todo-1` in `/initial_state/resources/todos`",
    ),
    (
        "spec.duplicate-collection.json",
        "duplicate resource collection `todos` in `/initial_state/resources`",
    ),
    // Unknown fields and identifiers.
    (
        "spec.unknown-top-level-field.json",
        "unknown field `version`",
    ),
    (
        "spec.unknown-operation-field.json",
        "unknown field `handler`",
    ),
    ("spec.unknown-state-field.json", "unknown field `sequence`"),
    ("spec.unknown-action.json", "unknown variant `replace`"),
    // Missing or mistyped required fields.
    ("spec.missing-format.json", "missing field `format`"),
    ("spec.missing-operations.json", "missing field `operations`"),
    ("spec.format-not-string.json", "invalid type: integer `1`"),
    ("spec.operations-not-array.json", "invalid type: map"),
    ("spec.collection-not-object.json", "invalid type: sequence"),
    // Format identifiers are exact strings.
    (
        "spec.format-wrong-case.json",
        "unsupported simulator format",
    ),
    ("spec.format-padded.json", "unsupported simulator format"),
    ("spec.format-is-trace.json", "unsupported simulator format"),
    // Semantic validation.
    ("spec.blank-name.json", "name must not be empty"),
    ("spec.empty-resources.json", "at least one collection"),
    (
        "spec.blank-collection-name.json",
        "collection names must not be empty",
    ),
    ("spec.record-not-object.json", "must be a JSON object"),
    ("spec.record-id-missing.json", "matching string `id`"),
    ("spec.record-id-not-string.json", "matching string `id`"),
    ("spec.record-id-mismatch.json", "matching string `id`"),
    (
        "spec.reserved-id-character.json",
        "non-empty single path segment",
    ),
    ("spec.empty-operations.json", "at least one operation"),
    (
        "spec.blank-operation-name.json",
        "operation names must not be empty",
    ),
    (
        "spec.duplicate-operation-name.json",
        "duplicate operation name `list_todos`",
    ),
    (
        "spec.fields-unknown-collection.json",
        "field rules reference unknown resource `missing`",
    ),
    ("spec.field-rule-id.json", "built-in `id` rule"),
    (
        "spec.fields-blank-name.json",
        "field names in resource `todos` must not be empty",
    ),
    (
        "spec.fields-initial-invalid.json",
        "initial resource `todos/todo-1` failed validation at `/title`",
    ),
];

/// Invalid traces and a substring their error message must contain.
const INVALID_TRACES: &[(&str, &str)] = &[
    // JSON syntax and shape.
    ("trace.single-quoted.json", "key must be a string"),
    ("trace.trailing-document.json", "trailing characters"),
    // Struct positions must be objects, not positional arrays or scalars.
    (
        "trace.positional-root.json",
        "the document root must be a JSON object, not an array",
    ),
    (
        "trace.positional-request.json",
        "`/requests/0` must be a JSON object, not an array",
    ),
    (
        "trace.positional-expected.json",
        "`/requests/0/expected` must be a JSON object, not an array",
    ),
    (
        "trace.positional-injection.json",
        "`/requests/0/inject` must be a JSON object, not an array",
    ),
    (
        "trace.scalar-injection.json",
        "`/requests/0/inject` must be a JSON object, not a string",
    ),
    (
        "trace.positional-final-state.json",
        "`/expected_final_state` must be a JSON object, not an array",
    ),
    // State maps must not repeat keys; the last occurrence must not win.
    (
        "trace.duplicate-resource-id.json",
        "duplicate resource ID `todo-1` in `/expected_final_state/resources/todos`",
    ),
    (
        "trace.duplicate-collection.json",
        "duplicate resource collection `todos` in `/expected_final_state/resources`",
    ),
    // Unknown fields and identifiers.
    ("trace.unknown-top-level-field.json", "unknown field `seed`"),
    (
        "trace.unknown-request-field.json",
        "unknown field `unexpected`",
    ),
    (
        "trace.unknown-expected-field.json",
        "unknown field `headers`",
    ),
    (
        "trace.unknown-final-state-field.json",
        "unknown field `version`",
    ),
    (
        "trace.unknown-injection-kind.json",
        "unknown variant `timeout`",
    ),
    (
        "trace.unknown-http-429-field.json",
        "unknown field `delay_ms`",
    ),
    (
        "trace.unknown-schema-drift-field.json",
        "unknown field `rename_fields`",
    ),
    // Missing or mistyped fields.
    ("trace.injection-missing-kind.json", "missing field `kind`"),
    (
        "trace.retry-after-not-string.json",
        "invalid type: integer `1`",
    ),
    ("trace.remove-fields-not-array.json", "invalid type: string"),
    ("trace.missing-expected.json", "missing field `expected`"),
    (
        "trace.missing-expected-final-state.json",
        "missing field `expected_final_state`",
    ),
    (
        "trace.status-overflows-u16.json",
        "invalid value: integer `70000`",
    ),
    ("trace.status-negative.json", "invalid value: integer `-1`"),
    ("trace.status-not-integer.json", "invalid type: string"),
    // Format identifiers are exact strings.
    ("trace.format-is-simulator.json", "unsupported trace format"),
    (
        "trace.format-wrong-version.json",
        "unsupported trace format",
    ),
    // Semantic validation.
    ("trace.blank-name.json", "name must not be empty"),
    ("trace.empty-requests.json", "at least one request"),
    (
        "trace.blank-request-id.json",
        "request IDs must not be empty",
    ),
    (
        "trace.blank-method.json",
        "needs a method and an absolute path",
    ),
    (
        "trace.relative-path.json",
        "needs a method and an absolute path",
    ),
    (
        "trace.status-below-range.json",
        "invalid expected HTTP status",
    ),
    (
        "trace.status-above-range.json",
        "invalid expected HTTP status",
    ),
    ("trace.header-not-string.json", "invalid type: integer `1`"),
    (
        "trace.duplicate-header-name.json",
        "repeats header `if-match`",
    ),
    (
        "trace.exact-duplicate-header.json",
        "duplicate header `x-test`",
    ),
    (
        "trace.invalid-header-name.json",
        "invalid header name `bad name`",
    ),
    (
        "trace.header-control-character.json",
        "contains a control character",
    ),
];

fn invalid_fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("invalid")
        .join(name)
}

fn read_invalid(name: &str) -> String {
    fs::read_to_string(invalid_fixture(name))
        .unwrap_or_else(|error| panic!("could not read fixture {name}: {error}"))
}

#[test]
fn every_invalid_fixture_has_exactly_one_expected_error() {
    let on_disk: BTreeSet<String> = fs::read_dir(invalid_fixture(""))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let mut listed = BTreeSet::new();
    for (name, _) in INVALID_SPECS.iter().chain(INVALID_TRACES) {
        assert!(listed.insert(name.to_string()), "{name} is listed twice");
    }
    assert_eq!(
        on_disk, listed,
        "fixtures/invalid and the test tables differ"
    );
}

#[test]
fn invalid_spec_fixtures_are_rejected_with_specific_errors() {
    for (name, expected) in INVALID_SPECS {
        let Err(error) = SimulatorSpec::from_json_str(&read_invalid(name)) else {
            panic!("{name} should be rejected");
        };
        assert!(
            error.to_string().contains(expected),
            "{name}: expected an error containing {expected:?}, got: {error}"
        );
    }
}

#[test]
fn invalid_trace_fixtures_are_rejected_with_specific_errors() {
    for (name, expected) in INVALID_TRACES {
        let Err(error) = Trace::from_json_str(&read_invalid(name)) else {
            panic!("{name} should be rejected");
        };
        assert!(
            error.to_string().contains(expected),
            "{name}: expected an error containing {expected:?}, got: {error}"
        );
    }
}

#[test]
fn null_injection_is_still_accepted_as_no_injection() {
    let mut trace: Value =
        serde_json::from_str(include_str!("../fixtures/todo.trace.json")).unwrap();
    trace["requests"][0]["inject"] = Value::Null;
    let trace = Trace::from_json_str(&trace.to_string()).unwrap();
    assert_eq!(trace.requests[0].inject, None);
}

#[test]
fn spec_and_trace_formats_are_not_interchangeable() {
    let error = Trace::from_json_str(TODO_SPEC).unwrap_err();
    assert!(error.to_string().contains("invalid trace JSON"), "{error}");

    let trace = include_str!("../fixtures/todo.trace.json");
    let error = SimulatorSpec::from_json_str(trace).unwrap_err();
    assert!(
        error.to_string().contains("invalid simulator JSON"),
        "{error}"
    );
}

fn cli(args: &[PathBuf]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn cli_exits_2_with_no_stdout_for_invalid_inputs() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures");
    let spec = fixtures.join("todo.simulator.json");
    let trace = fixtures.join("todo.trace.json");
    let cases = [
        vec![
            "validate".into(),
            invalid_fixture("spec.unknown-action.json"),
        ],
        vec!["validate".into(), invalid_fixture("spec.truncated.json")],
        vec![
            "validate".into(),
            invalid_fixture("spec.duplicate-resource-id.json"),
        ],
        vec![
            "compare".into(),
            spec.clone(),
            invalid_fixture("trace.duplicate-resource-id.json"),
        ],
        vec!["validate".into(), invalid_fixture("does-not-exist.json")],
        vec![
            "replay".into(),
            invalid_fixture("spec.format-is-trace.json"),
            trace.clone(),
        ],
        vec![
            "replay".into(),
            spec.clone(),
            invalid_fixture("trace.unknown-injection-kind.json"),
        ],
        vec![
            "compare".into(),
            spec.clone(),
            invalid_fixture("trace.status-above-range.json"),
        ],
        // Arguments swapped: a trace is not a spec.
        vec!["compare".into(), trace, spec],
    ];
    for args in cases {
        let output = cli(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?} printed a report");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.starts_with("doppelstate: "), "{args:?}: {stderr}");
    }
}

fn todo_engine() -> Engine {
    Engine::new(SimulatorSpec::from_json_str(TODO_SPEC).unwrap())
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

#[test]
fn create_rejects_non_object_bodies_without_state_changes() {
    let mut engine = todo_engine();
    let initial = engine.snapshot();
    for body in [
        None,
        Some(Value::Null),
        Some(json!([{"id": "todo-2"}])),
        Some(json!("todo-2")),
        Some(json!(2)),
        Some(json!(true)),
    ] {
        let response = engine.handle(request("POST", "/todos", body.clone()));
        assert_eq!(response.status, 422, "create body {body:?}");
        assert_eq!(response.body["error"]["code"], "invalid_body");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn create_rejects_missing_and_non_string_ids_without_state_changes() {
    let mut engine = todo_engine();
    let initial = engine.snapshot();
    for body in [
        json!({}),
        json!({"title": "No ID"}),
        json!({"id": null}),
        json!({"id": 2}),
        json!({"id": true}),
        json!({"id": ["todo-2"]}),
        json!({"id": {"value": "todo-2"}}),
    ] {
        let response = engine.handle(request("POST", "/todos", Some(body.clone())));
        assert_eq!(response.status, 422, "create body {body}");
        assert_eq!(response.body["error"]["code"], "invalid_id");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn create_rejects_ids_that_cannot_round_trip_through_an_item_route() {
    // Empty and single-slash IDs are covered in state_transitions.rs.
    let mut engine = todo_engine();
    let initial = engine.snapshot();
    for id in ["/", "/todo-2", "todo-2/", "a//b", "todos/todo-1"] {
        let response = engine.handle(request("POST", "/todos", Some(json!({"id": id}))));
        assert_eq!(response.status, 422, "ID {id:?}");
        assert_eq!(response.body["error"]["code"], "invalid_id");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn create_conflict_does_not_overwrite_the_existing_record() {
    let mut engine = todo_engine();
    let initial = engine.snapshot();
    let response = engine.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "todo-1", "title": "Overwrite attempt"})),
    ));
    assert_eq!(response.status, 409);
    assert_eq!(response.body["error"]["code"], "conflict");
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn update_rejects_non_object_bodies_without_state_changes() {
    let mut engine = todo_engine();
    let initial = engine.snapshot();
    for body in [
        None,
        Some(Value::Null),
        Some(json!([{"completed": true}])),
        Some(json!("completed")),
        Some(json!(1)),
    ] {
        let response = engine.handle(request("PATCH", "/todos/todo-1", body.clone()));
        assert_eq!(response.status, 422, "patch body {body:?}");
        assert_eq!(response.body["error"]["code"], "invalid_body");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn update_with_null_id_is_rejected() {
    let mut engine = todo_engine();
    let initial = engine.snapshot();
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"id": null, "title": "Must not be applied"})),
    ));
    assert_eq!(response.status, 422);
    assert_eq!(response.body["error"]["code"], "invalid_id");
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn bodies_on_read_and_delete_routes_are_ignored() {
    let mut engine = todo_engine();
    let body = Some(json!({"id": "todo-9", "title": "Ignored"}));

    let listed = engine.handle(request("GET", "/todos", body.clone()));
    assert_eq!(listed.status, 200);
    assert_eq!(listed.body.as_array().unwrap().len(), 1);
    let fetched = engine.handle(request("GET", "/todos/todo-1", body.clone()));
    assert_eq!(fetched.body["title"], "Write a simulator spec");
    let deleted = engine.handle(request("DELETE", "/todos/todo-1", body));
    assert_eq!(deleted.status, 204);
    assert!(engine.snapshot().resources["todos"].is_empty());
}

fn trace_with_request(request: Value) -> Trace {
    Trace::from_json_str(
        &json!({
            "format": "doppelstate.trace/v1",
            "name": "drift",
            "requests": [request],
            "expected_final_state": {"resources": {"todos": {}}}
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn schema_drift_on_non_object_responses_is_a_replay_error() {
    let spec = SimulatorSpec::from_json_str(TODO_SPEC).unwrap();
    let drift = json!({"kind": "schema_drift", "remove_fields": ["completed"]});
    let cases = [
        // List responses are arrays.
        json!({"id": "drift-list", "method": "GET", "path": "/todos", "inject": drift,
               "expected": {"status": 200, "body": []}}),
        // Delete responses have a null body.
        json!({"id": "drift-delete", "method": "DELETE", "path": "/todos/todo-1", "inject": drift,
               "expected": {"status": 204, "body": null}}),
    ];
    for request in cases {
        let id = request["id"].as_str().unwrap().to_owned();
        let error = replay(&spec, &trace_with_request(request)).unwrap_err();
        assert_eq!(error.request_id, id);
        assert!(
            error.message.contains("JSON object response body"),
            "{id}: {error}"
        );
    }
}

#[test]
fn schema_drift_applies_to_error_objects_but_never_to_state() {
    let spec = SimulatorSpec::from_json_str(TODO_SPEC).unwrap();
    // Error responses are objects, so drift applies; an empty drift is a no-op.
    let trace = trace_with_request(json!({
        "id": "drift-missing",
        "method": "GET",
        "path": "/todos/missing",
        "inject": {"kind": "schema_drift", "remove_fields": ["error", "not-present"], "add_fields": {"legacy": 1}},
        "expected": {"status": 404, "body": {"legacy": 1}}
    }));
    let report = replay(&spec, &trace).unwrap();
    assert!(report.response_differences.is_empty());
    assert_eq!(
        report.final_state,
        SimulatorSpec::from_json_str(TODO_SPEC)
            .unwrap()
            .initial_state
    );

    let noop = trace_with_request(json!({
        "id": "drift-noop",
        "method": "GET",
        "path": "/todos/todo-1",
        "inject": {"kind": "schema_drift"},
        "expected": {"status": 200, "body": {"id": "todo-1", "title": "Write a simulator spec", "completed": false}}
    }));
    assert!(
        replay(&spec, &noop)
            .unwrap()
            .response_differences
            .is_empty()
    );
}

/// Replaces the `todos` collection body in the todo spec's raw text, keeping
/// any repeated keys that a `Value` round-trip would collapse.
fn spec_with_raw_resources(resources: &str) -> String {
    format!(
        r#"{{
  "format": "doppelstate.simulator/v1",
  "name": "duplicates",
  "initial_state": {{ "resources": {resources} }},
  "operations": [
    {{ "name": "list", "method": "GET", "path": "/todos", "resource": "todos", "action": "list" }}
  ]
}}"#
    )
}

#[test]
fn duplicate_resource_id_in_initial_state_is_rejected() {
    let spec = spec_with_raw_resources(
        r#"{ "todos": { "a": { "id": "a" }, "b": { "id": "b" }, "a": { "id": "a" } } }"#,
    );
    let error = SimulatorSpec::from_json_str(&spec).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid simulator spec: duplicate resource ID `a` in `/initial_state/resources/todos`"
    );
}

#[test]
fn duplicate_resource_id_in_expected_final_state_is_rejected() {
    let trace = r#"{
  "format": "doppelstate.trace/v1",
  "name": "duplicates",
  "requests": [
    { "id": "list", "method": "GET", "path": "/todos", "expected": { "status": 200, "body": [] } }
  ],
  "expected_final_state": {
    "resources": { "todos": { "x": { "id": "x" }, "x": { "id": "x", "completed": true } } }
  }
}"#;
    let error = Trace::from_json_str(trace).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid trace: duplicate resource ID `x` in `/expected_final_state/resources/todos`"
    );
}

#[test]
fn escaped_spellings_of_the_same_id_are_duplicates() {
    // `todo\u002d1` decodes to `todo-1`.
    let spec = spec_with_raw_resources(
        r#"{ "todos": { "todo\u002d1": { "id": "todo-1" }, "todo-1": { "id": "todo-1" } } }"#,
    );
    let error = SimulatorSpec::from_json_str(&spec).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("duplicate resource ID `todo-1` in `/initial_state/resources/todos`"),
        "{error}"
    );
}

#[test]
fn duplicate_errors_escape_collection_names_as_json_pointers() {
    let spec = spec_with_raw_resources(
        r#"{ "todos": {}, "odd/key~1": { "r": { "id": "r" }, "r": { "id": "r" } } }"#,
    );
    let error = SimulatorSpec::from_json_str(&spec).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("duplicate resource ID `r` in `/initial_state/resources/odd~1key~01`"),
        "{error}"
    );
}

#[test]
fn same_id_in_different_collections_and_repeated_keys_elsewhere_are_allowed() {
    // The same ID in two collections is not a duplicate, and repeated keys
    // inside a record are outside the state-map rule.
    let spec = spec_with_raw_resources(
        r#"{ "todos": { "a": { "id": "a", "title": "x", "title": "y" } }, "notes": { "a": { "id": "a" } } }"#,
    );
    let spec = SimulatorSpec::from_json_str(&spec).unwrap();
    assert_eq!(spec.initial_state.resources.len(), 2);
    assert_eq!(
        spec.initial_state.resources["todos"]["a"]["title"],
        json!("y")
    );
}

#[test]
fn cli_names_the_duplicate_id_and_prints_no_report() {
    let output = cli(&[
        "validate".into(),
        invalid_fixture("spec.duplicate-resource-id.json"),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty(), "a report was printed");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("duplicate resource ID `todo-1` in `/initial_state/resources/todos`"),
        "{stderr}"
    );
}
