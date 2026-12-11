use std::collections::BTreeMap;

use doppelstate::engine::{Engine, Request};
use doppelstate::replay::replay;
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::Trace;
use serde_json::{Value, json};

const SPEC: &str = include_str!("../fixtures/todo.simulator.json");
const TRACE: &str = include_str!("../fixtures/todo.trace.json");

fn engine() -> Engine {
    Engine::new(SimulatorSpec::from_json_str(SPEC).unwrap())
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

fn headers(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(name, value)| ((*name).into(), (*value).into()))
        .collect()
}

fn get(engine: &mut Engine, entries: &[(&str, &str)]) -> doppelstate::engine::Response {
    engine.handle_with_headers(request("GET", "/todos/todo-1", None), &headers(entries))
}

#[test]
fn resource_etags_are_stable_and_have_a_known_canonical_hash() {
    let mut engine = engine();
    let first = get(&mut engine, &[]);
    let second = get(&mut engine, &[]);
    assert_eq!(first.status, 200);
    assert_eq!(first, second);
    let canonical = br#"{"completed":false,"id":"todo-1","title":"Write a simulator spec"}"#;
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in canonical {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    assert_eq!(first.headers["etag"], format!("\"{hash:016x}\""));

    let created = engine.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "todo-2", "title": "New"})),
    ));
    assert_eq!(created.status, 201);
    assert!(created.headers["etag"].starts_with('"'));
    let fetched = engine.handle(request("GET", "/todos/todo-2", None));
    assert_eq!(created.headers["etag"], fetched.headers["etag"]);
}

#[test]
fn get_accepts_matching_and_wildcard_preconditions_but_rejects_stale_values() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let etag = get(&mut engine, &[]).headers["etag"].clone();
    assert_eq!(get(&mut engine, &[("If-Match", &etag)]).status, 200);
    assert_eq!(get(&mut engine, &[("if-match", "*")]).status, 200);

    let stale = get(&mut engine, &[("If-Match", "\"stale\"")]);
    assert_eq!(stale.status, 412);
    assert_eq!(stale.body["error"]["code"], "precondition_failed");
    assert_eq!(stale.headers["etag"], etag);
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn conditional_update_prevents_lost_writes_and_rotates_the_etag() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let etag = get(&mut engine, &[]).headers["etag"].clone();
    let patch = request("PATCH", "/todos/todo-1", Some(json!({"title": "Updated"})));

    let stale = engine.handle_with_headers(patch.clone(), &headers(&[("If-Match", "\"old\"")]));
    assert_eq!(stale.status, 412);
    assert_eq!(engine.snapshot(), initial);

    let updated = engine.handle_with_headers(patch, &headers(&[("IF-MATCH", &etag)]));
    assert_eq!(updated.status, 200);
    assert_eq!(updated.body["title"], "Updated");
    assert_ne!(updated.headers["etag"], etag);
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"]["title"],
        "Updated"
    );

    let replayed = engine.handle_with_headers(
        request(
            "PATCH",
            "/todos/todo-1",
            Some(json!({"title": "Lost write"})),
        ),
        &headers(&[("If-Match", &etag)]),
    );
    assert_eq!(replayed.status, 412);
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"]["title"],
        "Updated"
    );
}

#[test]
fn conditional_delete_is_atomic_and_missing_resources_stay_not_found() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let etag = get(&mut engine, &[]).headers["etag"].clone();
    let delete = request("DELETE", "/todos/todo-1", None);

    let stale = engine.handle_with_headers(delete.clone(), &headers(&[("If-Match", "\"old\"")]));
    assert_eq!(stale.status, 412);
    assert_eq!(engine.snapshot(), initial);

    let missing = engine.handle_with_headers(
        request("DELETE", "/todos/missing", None),
        &headers(&[("If-Match", "\"old\"")]),
    );
    assert_eq!(missing.status, 404);
    assert_eq!(missing.body["error"]["code"], "not_found");

    let deleted = engine.handle_with_headers(delete, &headers(&[("If-Match", &etag)]));
    assert_eq!(deleted.status, 204);
    assert!(engine.snapshot().resources["todos"].is_empty());
}

#[test]
fn duplicate_or_empty_if_match_headers_are_rejected_without_mutation() {
    let mut engine = engine();
    let initial = engine.snapshot();
    for entries in [
        vec![("If-Match", "*"), ("if-match", "*")],
        vec![("If-Match", "  ")],
    ] {
        let headers: BTreeMap<String, String> = entries
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        let response = engine.handle_with_headers(
            request(
                "PATCH",
                "/todos/todo-1",
                Some(json!({"title": "Must not change"})),
            ),
            &headers,
        );
        assert_eq!(response.status, 400);
        assert_eq!(response.body["error"]["code"], "invalid_header");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn unconditional_update_validates_body_and_id_before_not_found() {
    let mut engine = engine();
    for (body, code) in [
        (None, "invalid_body"),
        (Some(json!({"id": "other"})), "invalid_id"),
    ] {
        let response = engine.handle(request("PATCH", "/todos/missing", body));
        assert_eq!(response.status, 422);
        assert_eq!(response.body["error"]["code"], code);
    }

    let conditional = engine.handle_with_headers(
        request("PATCH", "/todos/missing", None),
        &headers(&[("If-Match", "*")]),
    );
    assert_eq!(conditional.status, 404);
    assert_eq!(conditional.body["error"]["code"], "not_found");
}

#[test]
fn replay_passes_trace_headers_to_the_engine() {
    let spec = SimulatorSpec::from_json_str(SPEC).unwrap();
    let trace = Trace::from_json_str(
        &json!({
            "format": "doppelstate.trace/v1",
            "name": "stale-read",
            "requests": [{
                "id": "stale",
                "method": "PATCH",
                "path": "/todos/todo-1",
                "headers": {"If-Match": "\"stale\""},
                "body": {"title": "Must not change"},
                "expected": {"status": 412, "body": {
                    "error": {"code": "precondition_failed", "message": "The resource ETag does not match If-Match"}
                }}
            }],
            "expected_final_state": spec.initial_state
        })
        .to_string(),
    )
    .unwrap();

    let report = replay(&spec, &trace).unwrap();
    assert!(report.response_differences.is_empty());
    assert_eq!(report.final_state, spec.initial_state);
    assert_eq!(report.responses[0].status, 412);
    assert!(report.responses[0].headers.contains_key("etag"));
}

#[test]
fn trace_header_names_and_values_are_validated() {
    let mut value: Value = serde_json::from_str(TRACE).unwrap();
    value["requests"][0]["headers"] = json!({"bad name": "value"});
    let error = Trace::from_json_str(&value.to_string()).unwrap_err();
    assert!(error.to_string().contains("invalid header name"));

    value["requests"][0]["headers"] = json!({"If-Match": "*", "if-match": "*"});
    let error = Trace::from_json_str(&value.to_string()).unwrap_err();
    assert!(error.to_string().contains("repeats header"));

    value["requests"][0]["headers"] = json!({"x-test": "line\nbreak"});
    let error = Trace::from_json_str(&value.to_string()).unwrap_err();
    assert!(error.to_string().contains("control character"));

    value["requests"][0]["headers"] = json!({"x-test": "left\tright"});
    assert!(Trace::from_json_str(&value.to_string()).is_ok());

    value["requests"][0]["headers"] = json!({"x-test": 1});
    assert!(Trace::from_json_str(&value.to_string()).is_err());
}
